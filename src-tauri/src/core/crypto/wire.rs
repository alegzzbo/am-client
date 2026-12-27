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

use crate::core::crypto::{CryptoProviderExt, CryptoScheme, MessageCryptoStatus, SignatureState};
use crate::core::smtp::{build_lettre_message, OutgoingEmail};
use anyhow::{anyhow, Result};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use std::{collections::BTreeMap, sync::Arc};

/// S/MIME protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct SmimeOptions {
    /// Whether to sign the message.
    pub sign: bool,
    /// Whether to encrypt the message.
    pub encrypt: bool,
    /// Specific certificate thumbprint for signing (optional, auto-selects by email).
    #[serde(default)]
    pub sign_cert_thumbprint: Option<String>,
    /// Recipient certificates for encryption (optional).
    #[serde(default)]
    pub recipient_certs: Option<BTreeMap<String, String>>,
}

/// PGP protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct PgpOptions {
    /// Whether to sign the message.
    pub sign: bool,
    /// Whether to encrypt the message.
    pub encrypt: bool,
    /// Specific key fingerprint for signing (optional).
    #[serde(default)]
    pub sign_key_fingerprint: Option<String>,
}

/// Unified protection options.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "scheme",
    content = "options",
    deny_unknown_fields,
    rename_all = "snake_case"
)]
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

impl ProtectionOptions {
    pub fn account_default(account: &crate::core::db::models::Account) -> Self {
        match account.crypto_scheme {
            1 => Self::Pgp(PgpOptions {
                sign: account.auto_sign,
                encrypt: account.auto_encrypt,
                sign_key_fingerprint: account.sign_cert_thumbprint.clone(),
            }),
            2 => Self::Smime(SmimeOptions {
                sign: account.auto_sign,
                encrypt: account.auto_encrypt,
                sign_cert_thumbprint: account.sign_cert_thumbprint.clone(),
                recipient_certs: None,
            }),
            _ => Self::None,
        }
    }

    pub fn scheme(&self) -> CryptoScheme {
        match self {
            Self::None => CryptoScheme::None,
            Self::Smime(_) => CryptoScheme::Smime,
            Self::Pgp(_) => CryptoScheme::Pgp,
        }
    }

    pub fn signed(&self) -> bool {
        match self {
            Self::None => false,
            Self::Smime(o) => o.sign,
            Self::Pgp(o) => o.sign,
        }
    }

    pub fn active(&self) -> bool {
        self.signed() || self.encrypted()
    }

    pub fn encrypted(&self) -> bool {
        match self {
            Self::None => false,
            Self::Smime(o) => o.encrypt,
            Self::Pgp(o) => o.encrypt,
        }
    }
}

impl WireEngine {
    pub fn new(crypto: Arc<dyn CryptoProviderExt>) -> Self {
        Self { crypto }
    }

    pub async fn protect(
        &self,
        email: &OutgoingEmail,
        _sender: &str,
        options: ProtectionOptions,
    ) -> Result<ProtectedEmail> {
        let message = build_lettre_message(email)?;
        let formatted = message.formatted();
        if !options.active() {
            return Ok(ProtectedEmail {
                rfc822_bytes: formatted,
                signed: false,
                encrypted: false,
                scheme: CryptoScheme::None,
            });
        }
        let sender = message
            .envelope()
            .from()
            .ok_or_else(|| anyhow!("Нет адреса отправителя"))?
            .to_string();
        let mut recipients = message
            .envelope()
            .to()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !recipients.iter().any(|r| r.eq_ignore_ascii_case(&sender)) {
            recipients.push(sender.clone());
        }
        let mut certs = BTreeMap::new();
        let (scheme, signed, encrypted, key) = match options {
            ProtectionOptions::Smime(o) => {
                certs = o.recipient_certs.unwrap_or_default();
                (
                    CryptoScheme::Smime,
                    o.sign,
                    o.encrypt,
                    o.sign_cert_thumbprint,
                )
            }
            ProtectionOptions::Pgp(o) => {
                (CryptoScheme::Pgp, o.sign, o.encrypt, o.sign_key_fingerprint)
            }
            ProtectionOptions::None => return Err(anyhow!("Не выбрана схема защиты")),
        };
        let (mut outer, mut entity) = split_message(&formatted)?;
        if signed {
            let signature = self
                .crypto
                .sign_detached(scheme, &entity, &sender, key.as_deref())
                .await?;
            entity = wrap_signed(scheme, &entity, &signature)?;
        }
        if encrypted {
            let cipher = self
                .crypto
                .encrypt_for(scheme, &recipients, &entity, &sender, &certs)
                .await?;
            entity = wrap_encrypted(scheme, &cipher)?;
        }
        outer.extend(entity);
        Ok(ProtectedEmail {
            rfc822_bytes: outer,
            signed,
            encrypted,
            scheme,
        })
    }
}

// Preserve folded headers and the exact encoded MIME entity, including attachments.
fn split_message(raw: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| anyhow!("Нет заголовков MIME"))?;
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    let mut content = false;
    for line in raw[..end + 2].split_inclusive(|&b| b == b'\n') {
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            content = line
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"content-"));
        }
        if content {
            inner.extend_from_slice(line);
        } else {
            outer.extend_from_slice(line);
        }
    }
    inner.extend_from_slice(&raw[end + 2..]);
    Ok((outer, inner))
}

fn boundary() -> String {
    format!("=_am_{}", uuid::Uuid::new_v4().simple())
}

fn encoded(data: &[u8]) -> String {
    let mut result = String::new();
    for line in BASE64.encode(data).as_bytes().chunks(76) {
        result.push_str(&String::from_utf8_lossy(line));
        result.push_str("\r\n");
    }
    result
}

fn armor(data: &[u8]) -> Result<String> {
    Ok(std::str::from_utf8(data)?
        .replace("\r\n", "\n")
        .replace('\n', "\r\n"))
}

fn wrap_signed(scheme: CryptoScheme, entity: &[u8], signature: &[u8]) -> Result<Vec<u8>> {
    let b = boundary();
    let (protocol, hash, name, encoding, body) = if scheme == CryptoScheme::Smime {
        (
            "application/pkcs7-signature",
            "sha-256",
            "smime.p7s",
            "base64",
            encoded(signature),
        )
    } else {
        (
            "application/pgp-signature",
            "pgp-sha256",
            "signature.asc",
            "7bit",
            armor(signature)?,
        )
    };
    let mut out = format!("Content-Type: multipart/signed; protocol=\"{protocol}\";\r\n micalg={hash}; boundary=\"{b}\"\r\n\r\n--{b}\r\n").into_bytes();
    out.extend_from_slice(entity);
    // The CRLF before a delimiter belongs to that delimiter, never to the signed bytes.
    out.extend(format!("\r\n--{b}\r\nContent-Type: {protocol}; name=\"{name}\"\r\nContent-Transfer-Encoding: {encoding}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\n\r\n{body}\r\n--{b}--\r\n").as_bytes());
    Ok(out)
}

fn wrap_encrypted(scheme: CryptoScheme, cipher: &[u8]) -> Result<Vec<u8>> {
    if scheme == CryptoScheme::Smime {
        return Ok(format!("Content-Type: application/pkcs7-mime; smime-type=enveloped-data; name=\"smime.p7m\"\r\nContent-Transfer-Encoding: base64\r\nContent-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n{}", encoded(cipher)).into_bytes());
    }
    let b = boundary();
    Ok(format!("Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\";\r\n boundary=\"{b}\"\r\n\r\n--{b}\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--{b}\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\nContent-Transfer-Encoding: 7bit\r\n\r\n{}\r\n--{b}--\r\n", armor(cipher)?).into_bytes())
}

#[derive(Debug, Clone)]
pub struct UnprotectedEmail {
    pub parsed: crate::core::mime::ParsedEmail,
    pub crypto_status: Option<MessageCryptoStatus>,
}

fn is_cms(part: &mail_parser::MessagePart<'_>) -> bool {
    part.is_content_type("application", "pkcs7-mime")
        || part.is_content_type("application", "x-pkcs7-mime")
}

fn status(scheme: CryptoScheme, encrypted: bool, signed: bool) -> MessageCryptoStatus {
    MessageCryptoStatus {
        scheme,
        is_encrypted: encrypted,
        is_signed: signed,
        signature_state: if signed {
            SignatureState::Unverified
        } else {
            SignatureState::NotSigned
        },
        summary: String::new(),
    }
}

pub fn detect(raw: &[u8]) -> Option<MessageCryptoStatus> {
    let msg = mail_parser::MessageParser::default().parse(raw)?;
    let root = msg.root_part();
    if is_cms(&root) {
        let signed = root
            .content_type()?
            .attribute("smime-type")
            .is_some_and(|v| v.eq_ignore_ascii_case("signed-data"));
        return Some(status(CryptoScheme::Smime, !signed, signed));
    }
    if root.is_content_type("multipart", "encrypted")
        && root
            .children()
            .next()?
            .is_content_type("application", "pgp-encrypted")
    {
        return Some(status(CryptoScheme::Pgp, true, false));
    }
    if root.is_content_type("multipart", "signed") {
        let sig = root.children().nth(1)?;
        let scheme = if sig.is_content_type("application", "pgp-signature") {
            CryptoScheme::Pgp
        } else if sig.is_content_type("application", "pkcs7-signature")
            || sig.is_content_type("application", "x-pkcs7-signature")
        {
            CryptoScheme::Smime
        } else {
            return None;
        };
        return Some(status(scheme, false, true));
    }
    if root.is_content_type("text", "plain") || root.content_type().is_none() {
        let body = root.decoded();
        if body.starts_with(b"-----BEGIN PGP MESSAGE-----") {
            return Some(status(CryptoScheme::Pgp, true, false));
        }
        if body.starts_with(b"-----BEGIN PGP SIGNED MESSAGE-----") {
            return Some(status(CryptoScheme::Pgp, false, true));
        }
    }
    None
}

pub async fn inspect_and_unprotect(
    crypto: &dyn CryptoProviderExt,
    raw: &[u8],
) -> Result<UnprotectedEmail> {
    open_message(crypto, raw, "", true).await
}

pub async fn open_message(
    crypto: &dyn CryptoProviderExt,
    raw: &[u8],
    recipient: &str,
    verify: bool,
) -> Result<UnprotectedEmail> {
    let Some(mut info) = detect(raw) else {
        return Ok(UnprotectedEmail {
            parsed: crate::core::mime::parse_eml(raw)?,
            crypto_status: None,
        });
    };
    // Never assign a verified status to an ambiguous From field.
    let msg = mail_parser::MessageParser::new()
        .parse(raw)
        .ok_or_else(|| anyhow!("Нет заголовков письма"))?;
    let sender = msg
        .from()
        .filter(|addresses| {
            msg.headers().all_from().count() == 1 && addresses.mailboxes().count() == 1
        })
        .and_then(|addresses| addresses.first())
        .and_then(|mb| mb.address())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut entity = raw.to_vec();
    for _ in 0..4 {
        let Some(layer) = detect(&entity) else { break };
        let msg = mail_parser::MessageParser::default()
            .parse(&entity)
            .ok_or_else(|| anyhow!("Некорректный MIME"))?;
        let root = msg.root_part();
        if root.is_content_type("multipart", "signed") {
            let [first, sig] = pair(&root)?;
            info.is_signed = true;
            info.signature_state = if verify && sender.is_some() {
                crypto
                    .verify(layer.scheme, first.raw(), &sig.decoded(), sender)
                    .await?
                    .state
            } else {
                SignatureState::Unverified
            };
            entity = first.raw().to_vec();
            break;
        }
        let inline = root.is_content_type("text", "plain") || root.content_type().is_none();
        let data = if root.is_content_type("multipart", "encrypted") {
            let [_, payload] = pair(&root)?;
            payload.decoded().into_owned()
        } else {
            root.decoded().into_owned()
        };
        let (plain, signature) = crypto
            .open_payload(
                layer.scheme,
                &data,
                recipient,
                if verify { sender } else { None },
                layer.is_encrypted,
            )
            .await?;
        if layer.is_encrypted && (!is_cms(&root) || signature.is_none()) {
            info.is_encrypted = true;
        }
        if let Some(state) = signature {
            if is_cms(&root) && entity == raw {
                info.is_encrypted = false;
            }
            info.is_signed = true;
            info.signature_state = if verify && sender.is_some() {
                state
            } else {
                SignatureState::Unverified
            };
        }
        if inline {
            entity = b"Content-Type: text/plain; charset=utf-8\r\n\r\n".to_vec();
            entity.extend(plain);
            break;
        }
        entity = plain;
        if signature.is_some() {
            break;
        }
    }
    let parsed = crate::core::mime::parse_eml_async(entity).await?;
    Ok(UnprotectedEmail {
        parsed,
        crypto_status: Some(info),
    })
}

fn pair<'a>(part: &mail_parser::MessagePart<'a>) -> Result<[mail_parser::MessagePart<'a>; 2]> {
    part.children()
        .collect::<Vec<_>>()
        .try_into()
        .map_err(|_| anyhow!("Ожидались две части защищённого письма"))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::core::crypto::{CryptoProvider, SignatureVerificationResult};
    use crate::core::error::CoreResult;

    // In-memory transport double: exercises MIME boundaries and exact signed bytes
    // without requiring access to the user's keys or changing the OS trust store.
    struct TestProvider;

    #[async_trait::async_trait]
    impl CryptoProvider for TestProvider {
        async fn inspect_message(
            &self,
            _: &crate::core::db::models::MessageDetail,
        ) -> CoreResult<MessageCryptoStatus> {
            Ok(MessageCryptoStatus::default())
        }

        async fn encrypt_payload(
            &self,
            _: CryptoScheme,
            recipients: &[String],
            data: &[u8],
        ) -> CoreResult<Vec<u8>> {
            for addr in [
                "a@example.org",
                "b@example.org",
                "c@example.org",
                "hidden@example.org",
            ] {
                assert!(recipients.iter().any(|r| r == addr));
            }
            Ok(BASE64.encode(data).into_bytes())
        }
    }

    fn digest(data: &[u8]) -> Vec<u8> {
        BASE64
            .encode(ring::digest::digest(&ring::digest::SHA256, data).as_ref())
            .into_bytes()
    }

    #[async_trait::async_trait]
    impl CryptoProviderExt for TestProvider {
        async fn sign_detached(
            &self,
            _: CryptoScheme,
            data: &[u8],
            sender: &str,
            _: Option<&str>,
        ) -> CoreResult<Vec<u8>> {
            assert_eq!(sender, "a@example.org");
            Ok(digest(data))
        }

        async fn decrypt(&self, _: CryptoScheme, data: &[u8], _: &str) -> CoreResult<Vec<u8>> {
            Ok(BASE64.decode(data).expect("mock envelope"))
        }

        async fn verify(
            &self,
            _: CryptoScheme,
            data: &[u8],
            signature: &[u8],
            sender: Option<&str>,
        ) -> CoreResult<SignatureVerificationResult> {
            let state = if digest(data) == signature && sender == Some("a@example.org") {
                SignatureState::Valid
            } else {
                SignatureState::Invalid
            };
            Ok(SignatureVerificationResult {
                state,
                signer_email: None,
                signer_cert_thumbprint: None,
                error: None,
            })
        }
    }

    #[tokio::test]
    async fn mime_roundtrip_preserves_body_headers_attachments_and_signature() {
        let engine = WireEngine::new(Arc::new(TestProvider));
        let email = OutgoingEmail {
            from: "Alice <a@example.org>".into(),
            to: vec!["Bob <b@example.org>".into()],
            cc: vec!["c@example.org".into()],
            bcc: vec!["hidden@example.org".into()],
            subject: "Example".into(),
            text_plain: Some("Secret".into()),
            text_html: Some("<b>Secret</b>".into()),
            attachments: vec![crate::core::smtp::OutgoingAttachment {
                filename: "test.bin".into(),
                content_type: "application/octet-stream".into(),
                data: vec![0, 255, 42],
            }],
            ..Default::default()
        };
        for scheme in ["smime", "pgp"] {
            for (sign, encrypt) in [(true, false), (false, true), (true, true)] {
                let opts: ProtectionOptions = serde_json::from_value(serde_json::json!({
                    "scheme":scheme,"options":{"sign":sign,"encrypt":encrypt}
                }))
                .unwrap();
                let bytes = engine
                    .protect(&email, &email.from, opts)
                    .await
                    .unwrap()
                    .rfc822_bytes;
                let wire = String::from_utf8_lossy(&bytes);
                assert!(wire.contains("From: a@example.org"));
                assert!(wire.contains("Subject: Example"));
                assert!(!wire.contains("hidden@example.org"));
                if encrypt {
                    assert!(!wire.contains("Secret"));
                }
                let opened = inspect_and_unprotect(&TestProvider, &bytes).await.unwrap();
                let status = opened.crypto_status.unwrap();
                assert_eq!((status.is_signed, status.is_encrypted), (sign, encrypt));
                assert_eq!(
                    status.signature_state,
                    if sign {
                        SignatureState::Valid
                    } else {
                        SignatureState::NotSigned
                    }
                );
                assert_eq!(opened.parsed.text_plain.unwrap().trim(), "Secret");
                assert!(opened.parsed.text_html.unwrap().contains("<b>Secret</b>"));
                assert_eq!(opened.parsed.attachments[0].data, [0, 255, 42]);
                if !encrypt {
                    let tampered = wire.replacen("Secret", "Edited", 1);
                    let opened = inspect_and_unprotect(&TestProvider, tampered.as_bytes())
                        .await
                        .unwrap();
                    assert_eq!(
                        opened.crypto_status.unwrap().signature_state,
                        SignatureState::Invalid
                    );
                    let skipped = open_message(&TestProvider, &bytes, "", false)
                        .await
                        .unwrap();
                    assert_eq!(
                        skipped.crypto_status.unwrap().signature_state,
                        SignatureState::Unverified
                    );
                }
            }
        }
    }

    #[test]
    fn malformed_options_never_downgrade_to_plaintext() {
        for json in [
            r#"{"scheme":"pgp","encrypt":true}"#,
            r#"{"scheme":"smime","options":{"sign":false,"encript":true}}"#,
            r#"{"scheme":"pgp","options":{}}"#,
        ] {
            assert!(serde_json::from_str::<ProtectionOptions>(json).is_err());
        }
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
            draft_protection: None,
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
            draft_protection: None,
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
            draft_protection: None,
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
            draft_protection: None,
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
            draft_protection: None,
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
