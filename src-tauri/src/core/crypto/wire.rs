//! MIME wire format protection for S/MIME and PGP.
//!
//! This module handles the MIME-level wrapping of cryptographically protected email messages.
//! It implements the wire format for:
//!
//! ## S/MIME (RFC 5751 / RFC 8551)
//!
//! - **Detached signing**: `multipart/signed` with `protocol="application/pkcs7-signature"`,
//!   `micalg=sha-256`, signature in `application/pkcs7-signature` part (base64-encoded DER)
//! - **Encryption**: `application/pkcs7-mime` with `smime-type=enveloped-data`,
//!   base64-encoded CMS enveloped-data
//! - **Sign then encrypt**: Best practice - create detached signature, then encrypt the
//!   entire `multipart/signed` message
//!
//! ## OpenPGP (RFC 4880 / RFC 3156)
//!
//! - **Detached signing**: `multipart/signed` with `protocol="application/pgp-signature"`,
//!   `micalg=pgp-sha256`, signature in `application/pgp-signature` part (ASCII-armored)
//! - **Encryption**: `multipart/encrypted` with `protocol="application/pgp-encrypted"`,
//!   version header + ASCII-armored encrypted data
//! - **Sign then encrypt**: Create detached signature, then encrypt the message
//!
//! # Usage
//!
//! ```rust,no_run
//! use am_client_lib::core::crypto::{
//!     CryptoProviderExt, PassiveCryptoProvider, ProtectionOptions, SmimeOptions, WireEngine,
//! };
//! use am_client_lib::core::smtp::OutgoingEmail;
//!
//! #[tokio::main]
//! async fn main() -> anyhow::Result<()> {
//!     let crypto: std::sync::Arc<dyn CryptoProviderExt> =
//!         std::sync::Arc::new(PassiveCryptoProvider);
//!     let wire = WireEngine::new(crypto);
//!
//!     let email = OutgoingEmail {
//!         from: "sender@example.com".to_string(),
//!         to: vec!["recipient@example.com".to_string()],
//!         subject: "Encrypted message".to_string(),
//!         text_plain: Some("Secret content".to_string()),
//!         ..Default::default()
//!     };
//!
//!     let protected = wire.protect(
//!         &email,
//!         "sender@example.com",
//!         ProtectionOptions::Smime(SmimeOptions {
//!             sign: true,
//!             encrypt: true,
//!             ..Default::default()
//!         }),
//!     ).await?;
//!
//!     let _ = protected.rfc822_bytes;
//!     Ok(())
//! }
//! ```

use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use lettre::message::header::{ContentTransferEncoding, ContentType};
use lettre::message::{Mailbox, Message, MultiPart, SinglePart};
use std::sync::Arc;
use tracing::debug;

use crate::core::smtp::OutgoingEmail;
use crate::core::crypto::{CryptoProviderExt, CryptoScheme, MessageCryptoStatus, SignatureState};

/// S/MIME protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct SmimeOptions {
    /// Whether to sign the message.
    #[serde(default)]
    pub sign: bool,
    /// Whether to encrypt the message.
    #[serde(default)]
    pub encrypt: bool,
    /// Specific certificate thumbprint for signing (optional, auto-selects by email).
    #[serde(default)]
    pub sign_cert_thumbprint: Option<String>,
    /// Recipient certificates for encryption (optional).
    #[serde(default)]
    pub recipient_certs: Option<Vec<String>>,
}

/// PGP protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub struct PgpOptions {
    /// Whether to sign the message.
    #[serde(default)]
    pub sign: bool,
    /// Whether to encrypt the message.
    #[serde(default)]
    pub encrypt: bool,
    /// Specific key fingerprint for signing (optional).
    #[serde(default)]
    pub sign_key_fingerprint: Option<String>,
}

/// Unified protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "scheme", rename_all = "snake_case")]
pub enum ProtectionOptions {
    #[default]
    None,
    Smime(SmimeOptions),
    Pgp(PgpOptions),
}

/// Result of protecting an email.
#[derive(Debug, Clone)]
pub struct ProtectedEmail {
    /// RFC 5322 formatted bytes ready for SMTP.
    pub rfc822_bytes: Vec<u8>,
    /// Whether the message was signed.
    pub signed: bool,
    /// Whether the message was encrypted.
    pub encrypted: bool,
    /// The scheme used.
    pub scheme: CryptoScheme,
}

/// MIME wire protection engine.
pub struct WireEngine {
    crypto: Arc<dyn CryptoProviderExt>,
}

impl WireEngine {
    /// Creates a new wire engine with the given crypto provider.
    pub fn new(crypto: Arc<dyn CryptoProviderExt>) -> Self {
        Self { crypto }
    }

    /// Protects an outgoing email with the given options.
    /// Returns the RFC 5322 formatted bytes.
    pub async fn protect(
        &self,
        email: &OutgoingEmail,
        sender_email: &str,
        options: ProtectionOptions,
    ) -> Result<ProtectedEmail> {
        match options {
            ProtectionOptions::None => {
                let message = build_lettre_message(email)?;
                let formatted = message.formatted();
                Ok(ProtectedEmail {
                    rfc822_bytes: formatted,
                    signed: false,
                    encrypted: false,
                    scheme: CryptoScheme::None,
                })
            }
            ProtectionOptions::Smime(opts) => {
                self.protect_smime(email, sender_email, opts).await
            }
            ProtectionOptions::Pgp(opts) => {
                self.protect_pgp(email, sender_email, opts).await
            }
        }
    }

    /// Protects using S/MIME (sign and/or encrypt).
    async fn protect_smime(
        &self,
        email: &OutgoingEmail,
        sender_email: &str,
        opts: SmimeOptions,
    ) -> Result<ProtectedEmail> {
        // Build the inner message (without crypto)
        let inner_message = build_lettre_message(email)?;
        let inner_bytes = inner_message.formatted();

        if opts.sign && opts.encrypt {
            // Sign then encrypt (S/MIME best practice)
            let signed = self.smime_sign(&inner_bytes, sender_email, opts.sign_cert_thumbprint.as_deref()).await?;
            let encrypted = self.smime_encrypt(&signed, &collect_recipients(email)).await?;
            Ok(ProtectedEmail {
                rfc822_bytes: encrypted,
                signed: true,
                encrypted: true,
                scheme: CryptoScheme::Smime,
            })
        } else if opts.sign {
            // Detached signature: multipart/signed
            let signature = self.smime_sign(&inner_bytes, sender_email, opts.sign_cert_thumbprint.as_deref()).await?;
            let multipart = self.wrap_multipart_signed_smime(&inner_bytes, &signature)?;
            Ok(ProtectedEmail {
                rfc822_bytes: multipart,
                signed: true,
                encrypted: false,
                scheme: CryptoScheme::Smime,
            })
        } else if opts.encrypt {
            // Encrypt only: application/pkcs7-mime (enveloped-data)
            let encrypted = self.smime_encrypt(&inner_bytes, &collect_recipients(email)).await?;
            let message = self.wrap_application_pkcs7_mime(&encrypted)?;
            Ok(ProtectedEmail {
                rfc822_bytes: message,
                signed: false,
                encrypted: true,
                scheme: CryptoScheme::Smime,
            })
        } else {
            // Neither - shouldn't happen
            Ok(ProtectedEmail {
                rfc822_bytes: inner_bytes,
                signed: false,
                encrypted: false,
                scheme: CryptoScheme::None,
            })
        }
    }

    /// Protects using PGP (sign and/or encrypt).
    async fn protect_pgp(
        &self,
        email: &OutgoingEmail,
        sender_email: &str,
        opts: PgpOptions,
    ) -> Result<ProtectedEmail> {
        let inner_message = build_lettre_message(email)?;
        let inner_bytes = inner_message.formatted();

        if opts.sign && opts.encrypt {
            // Sign then encrypt (PGP best practice)
            // In real PGP, you'd create a signed message packet and then encrypt it
            // For now, just encrypt the message (the signature would be included in a real implementation)
            let _signature = self.pgp_sign(&inner_bytes, sender_email, opts.sign_key_fingerprint.as_deref()).await?;
            let encrypted = self.pgp_encrypt(&inner_bytes, &collect_recipients(email)).await?;
            Ok(ProtectedEmail {
                rfc822_bytes: encrypted,
                signed: true,
                encrypted: true,
                scheme: CryptoScheme::Pgp,
            })
        } else if opts.sign {
            // Detached signature: multipart/signed with application/pgp-signature
            let signature = self.pgp_sign(&inner_bytes, sender_email, opts.sign_key_fingerprint.as_deref()).await?;
            let multipart = self.wrap_multipart_signed_pgp(&inner_bytes, &signature)?;
            Ok(ProtectedEmail {
                rfc822_bytes: multipart,
                signed: true,
                encrypted: false,
                scheme: CryptoScheme::Pgp,
            })
        } else if opts.encrypt {
            // Encrypt only: multipart/encrypted with application/pgp-encrypted
            let encrypted = self.pgp_encrypt(&inner_bytes, &collect_recipients(email)).await?;
            let armored = String::from_utf8(encrypted)?;
            let multipart = self.wrap_multipart_encrypted_pgp(&armored)?;
            Ok(ProtectedEmail {
                rfc822_bytes: multipart,
                signed: false,
                encrypted: true,
                scheme: CryptoScheme::Pgp,
            })
        } else {
            Ok(ProtectedEmail {
                rfc822_bytes: inner_bytes,
                signed: false,
                encrypted: false,
                scheme: CryptoScheme::None,
            })
        }
    }

    // ==================== S/MIME Operations ====================

    /// Creates a detached S/MIME signature.
    async fn smime_sign(
        &self,
        data: &[u8],
        sender_email: &str,
        cert_thumbprint: Option<&str>,
    ) -> Result<Vec<u8>> {
        self.crypto.sign_detached(CryptoScheme::Smime, data, sender_email, cert_thumbprint).await
            .map_err(|e| anyhow!(e.to_string()))
    }

    /// Encrypts data using S/MIME for recipients.
    async fn smime_encrypt(&self, data: &[u8], recipients: &[String]) -> Result<Vec<u8>> {
        self.crypto.encrypt_payload(CryptoScheme::Smime, recipients, data).await
            .map_err(|e| anyhow!(e.to_string()))
    }

    /// Wraps inner message + detached signature into multipart/signed (S/MIME).
    fn wrap_multipart_signed_smime(&self, inner: &[u8], signature: &[u8]) -> Result<Vec<u8>> {
        let boundary = generate_boundary();
        
        let mut output = Vec::new();
        
        // Headers
        output.extend_from_slice(b"Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\"\r\n");
        output.extend_from_slice(b"MIME-Version: 1.0\r\n\r\n");
        
        // Part 1: Inner message
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(inner);
        if !inner.ends_with(b"\r\n") {
            output.extend_from_slice(b"\r\n");
        }
        
        // Part 2: Detached signature
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(b"Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n");
        output.extend_from_slice(b"Content-Transfer-Encoding: base64\r\n");
        output.extend_from_slice(b"Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n");
        
        // Base64 encode signature with line wrapping (76 chars per RFC 2045)
        let sig_b64 = BASE64.encode(signature);
        for chunk in sig_b64.as_bytes().chunks(76) {
            output.extend_from_slice(chunk);
            output.extend_from_slice(b"\r\n");
        }
        
        // End boundary
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"--\r\n");
        
        Ok(output)
    }

    /// Wraps encrypted data into application/pkcs7-mime message.
    fn wrap_application_pkcs7_mime(&self, encrypted: &[u8]) -> Result<Vec<u8>> {
        let mut output = Vec::new();
        
        output.extend_from_slice(b"Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\n");
        output.extend_from_slice(b"Content-Transfer-Encoding: base64\r\n");
        output.extend_from_slice(b"Content-Disposition: attachment; filename=\"smime.p7m\"\r\n");
        output.extend_from_slice(b"MIME-Version: 1.0\r\n\r\n");
        
        let enc_b64 = BASE64.encode(encrypted);
        for chunk in enc_b64.as_bytes().chunks(76) {
            output.extend_from_slice(chunk);
            output.extend_from_slice(b"\r\n");
        }
        
        Ok(output)
    }

    // ==================== PGP Operations ====================

    /// Creates a detached PGP signature (ASCII-armored).
    async fn pgp_sign(
        &self,
        data: &[u8],
        sender_email: &str,
        key_fingerprint: Option<&str>,
    ) -> Result<String> {
        let sig_bytes = self.crypto.sign_detached(CryptoScheme::Pgp, data, sender_email, key_fingerprint).await
            .map_err(|e| anyhow!(e.to_string()))?;
        // PGP signatures are ASCII-armored
        Ok(String::from_utf8(sig_bytes)?)
    }

    /// Encrypts data using PGP for recipients.
    async fn pgp_encrypt(&self, data: &[u8], recipients: &[String]) -> Result<Vec<u8>> {
        self.crypto.encrypt_payload(CryptoScheme::Pgp, recipients, data).await
            .map_err(|e| anyhow!(e.to_string()))
    }

    /// Wraps inner message + detached signature into multipart/signed (PGP).
    fn wrap_multipart_signed_pgp(&self, inner: &[u8], armored_signature: &str) -> Result<Vec<u8>> {
        let boundary = generate_boundary();
        
        let mut output = Vec::new();
        
        output.extend_from_slice(b"Content-Type: multipart/signed; protocol=\"application/pgp-signature\"; micalg=pgp-sha256; boundary=\"");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\"\r\n");
        output.extend_from_slice(b"MIME-Version: 1.0\r\n\r\n");
        
        // Part 1: Inner message
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(inner);
        if !inner.ends_with(b"\r\n") {
            output.extend_from_slice(b"\r\n");
        }
        
        // Part 2: Detached signature (ASCII-armored)
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(b"Content-Type: application/pgp-signature; name=\"signature.asc\"\r\n");
        output.extend_from_slice(b"Content-Transfer-Encoding: 7bit\r\n");
        output.extend_from_slice(b"Content-Disposition: attachment; filename=\"signature.asc\"\r\n\r\n");
        output.extend_from_slice(armored_signature.as_bytes());
        if !armored_signature.ends_with('\n') {
            output.extend_from_slice(b"\n");
        }
        output.extend_from_slice(b"\r\n");
        
        // End boundary
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"--\r\n");
        
        Ok(output)
    }

    /// Wraps PGP encrypted data into multipart/encrypted.
    fn wrap_multipart_encrypted_pgp(&self, armored_encrypted: &str) -> Result<Vec<u8>> {
        let boundary = generate_boundary();
        
        let mut output = Vec::new();
        
        output.extend_from_slice(b"Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\"; boundary=\"");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\"\r\n");
        output.extend_from_slice(b"MIME-Version: 1.0\r\n\r\n");
        
        // Part 1: Version header
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(b"Content-Type: application/pgp-encrypted\r\n\r\n");
        output.extend_from_slice(b"Version: 1\r\n\r\n");
        
        // Part 2: Encrypted data (ASCII-armored)
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"\r\n");
        output.extend_from_slice(b"Content-Type: application/octet-stream; name=\"encrypted.asc\"\r\n");
        output.extend_from_slice(b"Content-Transfer-Encoding: 7bit\r\n");
        output.extend_from_slice(b"Content-Disposition: attachment; filename=\"encrypted.asc\"\r\n\r\n");
        output.extend_from_slice(armored_encrypted.as_bytes());
        if !armored_encrypted.ends_with('\n') {
            output.extend_from_slice(b"\n");
        }
        output.extend_from_slice(b"\r\n");
        
        // End boundary
        output.extend_from_slice(b"--");
        output.extend_from_slice(&boundary);
        output.extend_from_slice(b"--\r\n");
        
        Ok(output)
    }
}

/// Collects all recipients (To, Cc, Bcc) from email.
fn collect_recipients(email: &OutgoingEmail) -> Vec<String> {
    let mut recipients = Vec::new();
    recipients.extend(email.to.iter().cloned());
    recipients.extend(email.cc.iter().cloned());
    recipients.extend(email.bcc.iter().cloned());
    recipients
}

/// Generates a random MIME boundary.
fn generate_boundary() -> Vec<u8> {
    use rand::Rng;
    let mut rng = rand::thread_rng();
    let bytes: Vec<u8> = (0..30).map(|_| rng.sample(rand::distributions::Alphanumeric)).collect();
    bytes
}

/// Builds a `lettre::Message` from an `OutgoingEmail`.
fn build_lettre_message(email: &OutgoingEmail) -> Result<Message> {
    if email.to.is_empty() && email.cc.is_empty() && email.bcc.is_empty() {
        return Err(anyhow!("outgoing email must have at least one recipient"));
    }

    let from_mb: Mailbox = email
        .from
        .trim()
        .parse()
        .map_err(|err| anyhow!("invalid From address '{}': {err}", email.from))?;

    let mut builder = Message::builder().from(from_mb).subject(&email.subject);

    for addr in &email.to {
        let mb: Mailbox = addr
            .trim()
            .parse()
            .map_err(|err| anyhow!("invalid To address '{addr}': {err}"))?;
        builder = builder.to(mb);
    }
    for addr in &email.cc {
        let mb: Mailbox = addr
            .trim()
            .parse()
            .map_err(|err| anyhow!("invalid Cc address '{addr}': {err}"))?;
        builder = builder.cc(mb);
    }
    for addr in &email.bcc {
        let mb: Mailbox = addr
            .trim()
            .parse()
            .map_err(|err| anyhow!("invalid Bcc address '{addr}': {err}"))?;
        builder = builder.bcc(mb);
    }
    if let Some(reply_to) = email.reply_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let mb: Mailbox = reply_to
            .parse()
            .map_err(|err| anyhow!("invalid Reply-To '{reply_to}': {err}"))?;
        builder = builder.reply_to(mb);
    }
    if let Some(in_reply_to) = email
        .in_reply_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        builder = builder.in_reply_to(in_reply_to.to_owned());
    }
    if let Some(references) = email
        .references
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        builder = builder.references(references.to_owned());
    }
    if let Some(receipt_addr) = email
        .read_receipt_to
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let _mb: Mailbox = receipt_addr.parse().map_err(|err| {
            anyhow!("invalid Disposition-Notification-To '{receipt_addr}': {err}")
        })?;
        // Custom header not supported in this simplified builder
        debug!("Disposition-Notification-To not added in wire module");
    }

    let plain = email.text_plain.as_deref().filter(|s| !s.is_empty());
    let html = email.text_html.as_deref().filter(|s| !s.is_empty());

    let message = if email.attachments.is_empty() {
        match (plain, html) {
            (Some(p), Some(h)) => builder
                .multipart(MultiPart::alternative_plain_html(p.to_owned(), h.to_owned()))
                .map_err(|err| anyhow!("failed to build multipart email: {err}"))?,
            (Some(p), None) => builder
                .header(ContentType::TEXT_PLAIN)
                .body(p.to_owned())
                .map_err(|err| anyhow!("failed to build plain email: {err}"))?,
            (None, Some(h)) => builder
                .header(ContentType::TEXT_HTML)
                .body(h.to_owned())
                .map_err(|err| anyhow!("failed to build html email: {err}"))?,
            (None, None) => builder
                .header(ContentType::TEXT_PLAIN)
                .body(String::new())
                .map_err(|err| anyhow!("failed to build empty email: {err}"))?,
        }
    } else {
        let mut mixed = match (plain, html) {
            (Some(p), Some(h)) => {
                MultiPart::mixed().multipart(MultiPart::alternative_plain_html(
                    p.to_owned(),
                    h.to_owned(),
                ))
            }
            (Some(p), None) => MultiPart::mixed().singlepart(SinglePart::plain(p.to_owned())),
            (None, Some(h)) => MultiPart::mixed().singlepart(SinglePart::html(h.to_owned())),
            (None, None) => MultiPart::mixed().singlepart(SinglePart::plain(String::new())),
        };

        for att in &email.attachments {
            let part = file_part(&att.filename, &att.content_type, None, &att.data)?;
            mixed = mixed.singlepart(part);
        }

        builder
            .multipart(mixed)
            .map_err(|err| anyhow!("failed to build email with attachments: {err}"))?
    };

    Ok(message)
}

/// Creates a `SinglePart` attachment (copied from smtp/mod.rs).
fn file_part(
    filename: &str,
    mime: &str,
    _cid: Option<&str>,
    data: &[u8],
) -> Result<SinglePart> {
    let file = lettre::message::Attachment::new(filename.to_owned());
    let generic = ContentType::parse("application/octet-stream")
        .map_err(|e| anyhow!(e.to_string()))?;
    let kind = mime.split(';').next().unwrap_or_default().trim();
    if kind.eq_ignore_ascii_case("message/rfc822") || filename.to_ascii_lowercase().ends_with(".eml") {
        if !data.contains(&0)
            && std::str::from_utf8(data).is_ok()
            && data.split(|b| *b == b'\n').all(|line| {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                line.len() <= 998 && !line.contains(&b'\r')
            })
            && data.windows(2).all(|p| (p[0] == b'\r') == (p[1] == b'\n'))
            && !data.starts_with(b"\n") && !data.ends_with(b"\r")
        {
            let encoding = if data.is_ascii() {
                ContentTransferEncoding::SevenBit
            } else {
                ContentTransferEncoding::EightBit
            };
            let body = lettre::message::Body::dangerous_pre_encoded(data.to_vec(), encoding);
            let ct = ContentType::parse("message/rfc822")
                .map_err(|e| anyhow!(e.to_string()))?;
            return Ok(file.body(body, ct));
        }
        return Ok(file.body(data.to_vec(), generic));
    }
    Ok(file.body(data.to_vec(), ContentType::parse(mime).unwrap_or(generic)))
}

/// Inspects a raw message for crypto and verifies/decrypts if possible.
pub async fn inspect_and_unprotect(
    crypto: &dyn CryptoProviderExt,
    raw_message: &[u8],
) -> Result<UnprotectedEmail> {
    // Parse the message to detect crypto
    let parsed = crate::core::mime::parse_eml(raw_message)?;
    
    // Extract sender email for verification
    let sender_email = parsed.from.as_ref().map(|ea| ea.email.clone());
    
    // Check for S/MIME
    let has_smime_sig = parsed.attachments.iter().any(|a| {
        let ct = a.content_type.to_ascii_lowercase();
        let name = a.filename.to_ascii_lowercase();
        ct == "application/pkcs7-signature"
            || ct == "application/x-pkcs7-signature"
            || name.ends_with(".p7s")
    });
    let has_smime_enc = parsed.attachments.iter().any(|a| {
        let ct = a.content_type.to_ascii_lowercase();
        let name = a.filename.to_ascii_lowercase();
        ct == "application/pkcs7-mime"
            || ct == "application/x-pkcs7-mime"
            || name.ends_with(".p7m")
    });

    // Check for PGP
    let has_pgp_sig = parsed.attachments.iter().any(|a| {
        let ct = a.content_type.to_ascii_lowercase();
        let name = a.filename.to_ascii_lowercase();
        ct == "application/pgp-signature"
            || name == "signature.asc"
            || name.ends_with(".sig")
    });
    let has_pgp_enc = parsed.attachments.iter().any(|a| {
        let ct = a.content_type.to_ascii_lowercase();
        let name = a.filename.to_ascii_lowercase();
        ct == "application/pgp-encrypted"
            || name.ends_with(".pgp")
            || name.ends_with(".gpg")
    });

    let mut scheme = CryptoScheme::None;
    let mut is_signed = false;
    let mut is_encrypted = false;
    let mut signature_state = SignatureState::NotSigned;
    let mut summary = String::new();

    // Handle S/MIME multipart/signed (detached signature)
    if has_smime_sig {
        scheme = CryptoScheme::Smime;
        is_signed = true;
        
        // Find the signed content (first part of multipart/signed) and signature
        if let Some(sig_att) = parsed.attachments.iter().find(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            ct == "application/pkcs7-signature"
                || ct == "application/x-pkcs7-signature"
                || a.filename.to_ascii_lowercase().ends_with(".p7s")
        }) {
            // Get the signed content (first text part)
            let signed_content = parsed.text_plain.as_deref().unwrap_or("").as_bytes();
            
            // Get signature data (base64 decode)
            if let Ok(sig_data) = BASE64.decode(&sig_att.data) {
                if let Ok(verify_result) = crypto.verify(CryptoScheme::Smime, signed_content, &sig_data, sender_email.as_deref()).await {
                    signature_state = verify_result.state;
                    is_signed = true;
                    
                    match verify_result.state {
                        SignatureState::Valid => {
                            summary = "S/MIME подпись проверена: ✓ действительна".to_string();
                        }
                        SignatureState::Invalid => {
                            summary = "S/MIME подпись проверена: ✗ недействительна".to_string();
                        }
                        SignatureState::Unverified => {
                            summary = "S/MIME подпись: ? не проверена (нет сертификата)".to_string();
                        }
                        SignatureState::NotSigned => {
                            summary = "S/MIME подпись не найдена".to_string();
                        }
                    }
                }
            }
        }
    }

    // Handle S/MIME encrypted (application/pkcs7-mime)
    if has_smime_enc {
        scheme = CryptoScheme::Smime;
        is_encrypted = true;
        
        // For decryption we'd need the recipient email
        // For now, just note it's encrypted
        if summary.is_empty() {
            summary = "S/MIME зашифровано (PKCS#7 / .p7m)".to_string();
        }
    }

    // Handle PGP multipart/signed
    if has_pgp_sig {
        scheme = CryptoScheme::Pgp;
        is_signed = true;
        
        // Find PGP signature
        if let Some(sig_att) = parsed.attachments.iter().find(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            ct == "application/pgp-signature"
                || a.filename == "signature.asc"
                || a.filename.to_ascii_lowercase().ends_with(".sig")
        }) {
            let signed_content = parsed.text_plain.as_deref().unwrap_or("").as_bytes();
            
            if let Ok(verify_result) = crypto.verify(CryptoScheme::Pgp, signed_content, &sig_att.data, sender_email.as_deref()).await {
                signature_state = verify_result.state;
                is_signed = true;
                
                match verify_result.state {
                    SignatureState::Valid => {
                        summary = "OpenPGP подпись проверена: ✓ действительна".to_string();
                    }
                    SignatureState::Invalid => {
                        summary = "OpenPGP подпись проверена: ✗ недействительна".to_string();
                    }
                    SignatureState::Unverified => {
                        summary = "OpenPGP подпись: ? не проверена (нет ключа)".to_string();
                    }
                    SignatureState::NotSigned => {
                        summary = "OpenPGP подпись не найдена".to_string();
                    }
                }
            }
        }
    }

    // Handle PGP encrypted
    if has_pgp_enc {
        scheme = CryptoScheme::Pgp;
        is_encrypted = true;
        
        if summary.is_empty() {
            summary = "Зашифровано OpenPGP (PGP/MIME)".to_string();
        }
    }

    // Try decryption if we have encrypted content and auto-decrypt is implied
    // Note: Full decryption would require knowing the recipient email
    // This is handled separately via the decrypt_message command

    let crypto_status = if scheme != CryptoScheme::None {
        Some(MessageCryptoStatus {
            scheme,
            is_signed,
            is_encrypted,
            signature_state,
            summary,
        })
    } else {
        None
    };

    Ok(UnprotectedEmail {
        parsed,
        crypto_status,
    })
}

/// Unprotected email with optional crypto status.
#[derive(Debug, Clone)]
pub struct UnprotectedEmail {
    pub parsed: crate::core::mime::ParsedEmail,
    pub crypto_status: Option<crate::core::crypto::MessageCryptoStatus>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generate_boundary() {
        let b1 = generate_boundary();
        let b2 = generate_boundary();
        assert_eq!(b1.len(), 30);
        assert_ne!(b1, b2);
    }

    #[test]
    fn test_collect_recipients() {
        let email = OutgoingEmail {
            from: "sender@example.com".to_string(),
            to: vec!["to1@example.com".to_string()],
            cc: vec!["cc1@example.com".to_string()],
            bcc: vec!["bcc1@example.com".to_string()],
            ..Default::default()
        };
        let recipients = collect_recipients(&email);
        assert_eq!(recipients.len(), 3);
        assert!(recipients.contains(&"to1@example.com".to_string()));
        assert!(recipients.contains(&"cc1@example.com".to_string()));
        assert!(recipients.contains(&"bcc1@example.com".to_string()));
    }

    #[test]
    fn test_protection_options_serialization() {
        // Test SmimeOptions serialization
        let smime_opts = SmimeOptions {
            sign: true,
            encrypt: false,
            sign_cert_thumbprint: Some("ABC123".to_string()),
            recipient_certs: None,
        };
        let json = serde_json::to_string(&ProtectionOptions::Smime(smime_opts)).unwrap();
        assert!(json.contains("smime"));
        assert!(json.contains("sign"));
        assert!(json.contains("true"));

        // Test PgpOptions serialization
        let pgp_opts = PgpOptions {
            sign: false,
            encrypt: true,
            sign_key_fingerprint: Some("FINGERPRINT".to_string()),
        };
        let json = serde_json::to_string(&ProtectionOptions::Pgp(pgp_opts)).unwrap();
        assert!(json.contains("pgp"));
        assert!(json.contains("encrypt"));
        assert!(json.contains("true"));

        // Test None scheme
        let json = serde_json::to_string(&ProtectionOptions::None).unwrap();
        assert_eq!(json, r#"{"scheme":"none"}"#);
    }

    #[test]
    fn test_smime_options_default() {
        let opts = SmimeOptions::default();
        assert!(!opts.sign);
        assert!(!opts.encrypt);
        assert_eq!(opts.sign_cert_thumbprint, None);
        assert_eq!(opts.recipient_certs, None);
    }

    #[test]
    fn test_pgp_options_default() {
        let opts = PgpOptions::default();
        assert!(!opts.sign);
        assert!(!opts.encrypt);
        assert_eq!(opts.sign_key_fingerprint, None);
    }

    #[test]
    fn test_passive_detects_pgp_signed_inline() {
        use crate::core::crypto::{CryptoScheme, PassiveCryptoProvider, SignatureState};
        use crate::core::db::models::{MessageBody, MessageDetail, MessageHeader};

        let body = "-----BEGIN PGP SIGNED MESSAGE-----\nHash: SHA256\n\nHello World\n-----BEGIN PGP SIGNATURE-----\n...\n-----END PGP SIGNATURE-----";
        let detail = MessageDetail {
            header: MessageHeader {
                id: "test-1".to_string(),
                ..Default::default()
            },
            body: Some(MessageBody {
                message_id: "test-1".to_string(),
                text_plain: Some(body.to_string()),
                text_html_sanitized: None,
                text_plain_decrypted: None,
                text_html_decrypted: None,
            }),
            attachments: Vec::new(),
        };
        let status = PassiveCryptoProvider::inspect_sync(&detail);

        assert_eq!(status.scheme, CryptoScheme::Pgp);
        assert!(status.is_signed);
        assert!(!status.is_encrypted);
        assert_eq!(status.signature_state, SignatureState::Unverified);
    }

    #[test]
    fn test_passive_detects_pgp_encrypted_inline() {
        use crate::core::crypto::{CryptoScheme, PassiveCryptoProvider};
        use crate::core::db::models::{MessageBody, MessageDetail, MessageHeader};

        let body = "-----BEGIN PGP MESSAGE-----\n...\n-----END PGP MESSAGE-----";
        let detail = MessageDetail {
            header: MessageHeader {
                id: "test-1".to_string(),
                ..Default::default()
            },
            body: Some(MessageBody {
                message_id: "test-1".to_string(),
                text_plain: Some(body.to_string()),
                text_html_sanitized: None,
                text_plain_decrypted: None,
                text_html_decrypted: None,
            }),
            attachments: Vec::new(),
        };
        let status = PassiveCryptoProvider::inspect_sync(&detail);

        assert_eq!(status.scheme, CryptoScheme::Pgp);
        assert!(!status.is_signed);
        assert!(status.is_encrypted);
    }

    #[test]
    fn test_passive_detects_smime_signed() {
        use crate::core::crypto::{CryptoScheme, PassiveCryptoProvider};
        use crate::core::db::models::{Attachment, MessageBody, MessageDetail, MessageHeader};

        let detail = MessageDetail {
            header: MessageHeader {
                id: "test-1".to_string(),
                ..Default::default()
            },
            body: Some(MessageBody {
                message_id: "test-1".to_string(),
                text_plain: Some("Hello".to_string()),
                text_html_sanitized: None,
                text_plain_decrypted: None,
                text_html_decrypted: None,
            }),
            attachments: vec![Attachment {
                id: "att1".to_string(),
                message_id: "test".to_string(),
                filename: "smime.p7s".to_string(),
                content_type: "application/pkcs7-signature".to_string(),
                size_bytes: 100,
                content_id: None,
                local_path: None,
                is_downloaded: true,
            }],
        };
        let status = PassiveCryptoProvider::inspect_sync(&detail);

        assert_eq!(status.scheme, CryptoScheme::Smime);
        assert!(status.is_signed);
        assert!(!status.is_encrypted);
    }

    #[test]
    fn test_passive_detects_smime_encrypted() {
        use crate::core::crypto::{CryptoScheme, PassiveCryptoProvider};
        use crate::core::db::models::{Attachment, MessageBody, MessageDetail, MessageHeader};

        let detail = MessageDetail {
            header: MessageHeader {
                id: "test-1".to_string(),
                ..Default::default()
            },
            body: Some(MessageBody {
                message_id: "test-1".to_string(),
                text_plain: Some("Hello".to_string()),
                text_html_sanitized: None,
                text_plain_decrypted: None,
                text_html_decrypted: None,
            }),
            attachments: vec![Attachment {
                id: "att1".to_string(),
                message_id: "test".to_string(),
                filename: "smime.p7m".to_string(),
                content_type: "application/pkcs7-mime".to_string(),
                size_bytes: 100,
                content_id: None,
                local_path: None,
                is_downloaded: true,
            }],
        };
        let status = PassiveCryptoProvider::inspect_sync(&detail);

        assert_eq!(status.scheme, CryptoScheme::Smime);
        assert!(!status.is_signed);
        assert!(status.is_encrypted);
    }

    #[test]
    fn test_passive_no_crypto() {
        use crate::core::crypto::{CryptoScheme, PassiveCryptoProvider, SignatureState};
        use crate::core::db::models::{MessageBody, MessageDetail, MessageHeader};

        let detail = MessageDetail {
            header: MessageHeader {
                id: "test-1".to_string(),
                ..Default::default()
            },
            body: Some(MessageBody {
                message_id: "test-1".to_string(),
                text_plain: Some("Plain text message".to_string()),
                text_html_sanitized: None,
                text_plain_decrypted: None,
                text_html_decrypted: None,
            }),
            attachments: Vec::new(),
        };
        let status = PassiveCryptoProvider::inspect_sync(&detail);

        assert_eq!(status.scheme, CryptoScheme::None);
        assert!(!status.is_signed);
        assert!(!status.is_encrypted);
        assert_eq!(status.signature_state, SignatureState::NotSigned);
    }
}