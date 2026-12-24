//! Cross-platform cryptographic engine for PGP and S/MIME.
//!
//! This module provides the [`CryptoEngine`] implementation of the [`CryptoProvider`] trait
//! for Unix-like platforms (Linux, macOS). It uses:
//! - **OpenPGP**: [`sequoia-openpgp`] with the `crypto-rust` backend (pure Rust, no system dependencies)
//! - **S/MIME**: [`openssl`] crate for PKCS#7/CMS operations (requires system OpenSSL)
//!
//! # Features
//!
//! This module is only compiled with the `crypto-unix` feature flag.
//!
//! # Key Management
//!
//! - **PGP keys**: Loaded from GPG keyring directory (via `sequoia-openpgp` keystore)
//! - **S/MIME certificates**: Loaded from PKCS#12 files (`.p12`, `.pfx`) or system stores
//!
//! # Example
//!
//! ```rust,no_run
//! use am_client_lib::core::crypto::{CryptoEngine, EngineConfig, CryptoProvider};
//!
//! #[tokio::main]
//! async fn main() -> anyhow::Result<()> {
//!     let config = EngineConfig {
//!         pgp_keystore_path: Some("/home/user/.gnupg".into()),
//!         smime_extra_cas: vec![],
//!         strict_validation: true,
//!     };
//!     let engine = CryptoEngine::new(config)?;
//!     engine.initialize().await?;
//!
//!     // Encrypt a message
//!     let encrypted = engine.encrypt_payload(
//!         am_client_lib::core::crypto::CryptoScheme::Smime,
//!         &["recipient@example.com".to_string()],
//!         b"Hello, world!",
//!     ).await?;
//!     Ok(())
//! }
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::{anyhow, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use tokio::sync::Mutex;
use tracing::{debug, warn};

#[cfg(feature = "crypto-unix")]
use der::{Decode, Encode};
#[cfg(feature = "crypto-unix")]
use openssl::cms::{CmsContentInfo, CmsOptions, DetachedContent};
#[cfg(feature = "crypto-unix")]
use openssl::nid::Nid;
#[cfg(feature = "crypto-unix")]
use openssl::pkcs7::Pkcs7;
#[cfg(feature = "crypto-unix")]
use openssl::pkey::PKey;
#[cfg(feature = "crypto-unix")]
use openssl::sign::{Signer, Verifier};
#[cfg(feature = "crypto-unix")]
use openssl::stack::Stack;
#[cfg(feature = "crypto-unix")]
use openssl::x509::store::X509StoreBuilder;
#[cfg(feature = "crypto-unix")]
use openssl::x509::verify::X509VerifyFlags;
#[cfg(feature = "crypto-unix")]
use openssl::x509::{X509, X509StoreContext, X509VerificationResult};
#[cfg(feature = "crypto-unix")]
use pem::{parse, encode_config, EncodeConfig, Pem};
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::armor::{ArmoredWriter, ArmorFormat};
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::cert::prelude::*;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::crypto::hash::HashAlgorithm;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::crypto::PublicKeyAlgorithm;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::fmt::hex;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::packet::prelude::*;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::policy::StandardPolicy;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::serialize::stream::{Message, Signer as PgpSigner, Encryptor, LiteralWriter};
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::serialize::SerializeInto;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::types::KeyFlags;
#[cfg(feature = "crypto-unix")]
use sequoia_openpgp::Cert;
#[cfg(feature = "crypto-unix")]
use x509_parser::prelude::*;

use crate::core::db::models::MessageDetail;
use crate::core::error::{CoreError, CoreResult};

/// Policy for OpenPGP operations.
#[cfg(feature = "crypto-unix")]
const POLICY: StandardPolicy = StandardPolicy::new();

/// S/MIME certificate with associated private key.
#[cfg(feature = "crypto-unix")]
#[derive(Debug, Clone)]
pub struct SmimeIdentity {
    pub cert: X509,
    pub pkey: PKey<openssl::pkey::Private>,
    pub email: String,
    pub thumbprint: String,
    pub not_after: SystemTime,
    pub has_private_key: bool,
}

/// PGP certificate (public key) with optional secret key.
#[cfg(feature = "crypto-unix")]
#[derive(Debug, Clone)]
pub struct PgpIdentity {
    pub cert: Cert,
    pub email: String,
    pub fingerprint: String,
    pub has_secret_key: bool,
    pub can_sign: bool,
    pub can_encrypt: bool,
    pub expires: Option<SystemTime>,
}

/// Unified identity for either PGP or S/MIME.
#[cfg(feature = "crypto-unix")]
#[derive(Debug, Clone)]
pub enum Identity {
    Smime(SmimeIdentity),
    Pgp(PgpIdentity),
}

#[cfg(feature = "crypto-unix")]
impl Identity {
    pub fn email(&self) -> &str {
        match self {
            Identity::Smime(s) => &s.email,
            Identity::Pgp(p) => &p.email,
        }
    }

    pub fn has_private_key(&self) -> bool {
        match self {
            Identity::Smime(s) => s.has_private_key,
            Identity::Pgp(p) => p.has_secret_key,
        }
    }

    pub fn can_sign(&self) -> bool {
        match self {
            Identity::Smime(s) => s.has_private_key,
            Identity::Pgp(p) => p.can_sign,
        }
    }

    pub fn can_encrypt(&self) -> bool {
        match self {
            Identity::Smime(_) => true,
            Identity::Pgp(p) => p.can_encrypt,
        }
    }
}

/// Configuration for the crypto engine.
#[derive(Debug, Clone, Default)]
pub struct EngineConfig {
    /// Path to PGP key store (GPG home directory or keyring files).
    pub pgp_keystore_path: Option<PathBuf>,
    /// Additional CA certificates for S/MIME chain validation (PEM format).
    pub smime_extra_cas: Vec<String>,
    /// Whether to enforce strict certificate validation (revocation, expiry).
    pub strict_validation: bool,
}

/// Cross-platform cryptographic engine implementing `CryptoProvider`.
pub struct CryptoEngine {
    config: EngineConfig,
    #[cfg(feature = "crypto-unix")]
    smime_identities: Arc<Mutex<Vec<SmimeIdentity>>>,
    #[cfg(feature = "crypto-unix")]
    pgp_identities: Arc<Mutex<Vec<PgpIdentity>>>,
    #[cfg(feature = "crypto-unix")]
    smime_store: Arc<Mutex<Option<openssl::x509::store::X509Store>>>,
}

impl CryptoEngine {
    /// Creates a new crypto engine with the given configuration.
    pub fn new(config: EngineConfig) -> Result<Self> {
        let engine = Self {
            config,
            #[cfg(feature = "crypto-unix")]
            smime_identities: Arc::new(Mutex::new(Vec::new())),
            #[cfg(feature = "crypto-unix")]
            pgp_identities: Arc::new(Mutex::new(Vec::new())),
            #[cfg(feature = "crypto-unix")]
            smime_store: Arc::new(Mutex::new(None)),
        };
        Ok(engine)
    }

    /// Initializes the engine: loads PGP keys and builds S/MIME trust store.
    pub async fn initialize(&self) -> Result<()> {
        #[cfg(feature = "crypto-unix")]
        {
            self.load_pgp_identities().await?;
            self.build_smime_store().await?;
            self.load_smime_identities().await?;
        }
        #[cfg(not(feature = "crypto-unix"))]
        {
            debug!("Crypto engine initialized (stub - no crypto features enabled)");
        }
        Ok(())
    }

    #[cfg(feature = "crypto-unix")]
    /// Loads PGP identities from the configured keystore.
    async fn load_pgp_identities(&self) -> Result<()> {
        let mut identities = self.pgp_identities.lock().await;
        identities.clear();

        if let Some(path) = &self.config.pgp_keystore_path {
            let cert_store = sequoia_openpgp::keystore::KeyStore::new(path.clone())?;
            for cert in cert_store.certs() {
                if let Ok(cert) = cert {
                    if let Some(identity) = self.parse_pgp_cert(&cert).await? {
                        identities.push(identity);
                    }
                }
            }
        }
        debug!("Loaded {} PGP identities", identities.len());
        Ok(())
    }

    #[cfg(feature = "crypto-unix")]
    /// Parses a PGP certificate into a PgpIdentity.
    async fn parse_pgp_cert(&self, cert: &Cert) -> Result<Option<PgpIdentity>> {
        let primary_key = cert.primary_key();
        let key_flags = primary_key.key_flags().unwrap_or(KeyFlags::empty());
        let can_sign = key_flags.intersects(KeyFlags::SIGN_DATA | KeyFlags::CERTIFY);
        let can_encrypt = key_flags.intersects(KeyFlags::ENCRYPT_COMMS | KeyFlags::ENCRYPT_STORAGE);

        let has_secret_key = cert.primary_key().has_secret().is_ok();

        let email = cert.userids()
            .filter_map(|uid| {
                let uid_str = String::from_utf8_lossy(uid.userid());
                if let Some(start) = uid_str.find('<') {
                    if let Some(end) = uid_str[start..].find('>') {
                        return Some(uid_str[start+1..start+end].to_string());
                    }
                }
                None
            })
            .next()
            .unwrap_or_else(|| "unknown@example.com".to_string());

        let fingerprint = cert.fingerprint().to_hex();
        let expires = cert.expiration_time().map(|t| {
            SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(t)
        });

        Ok(Some(PgpIdentity {
            cert: cert.clone(),
            email,
            fingerprint,
            has_secret_key,
            can_sign,
            can_encrypt,
            expires,
        }))
    }

    #[cfg(feature = "crypto-unix")]
    /// Builds the X509 trust store for S/MIME validation.
    async fn build_smime_store(&self) -> Result<()> {
        let mut builder = X509StoreBuilder::new()?;

        for ca_pem in &self.config.smime_extra_cas {
            let cert = X509::from_pem(ca_pem.as_bytes())?;
            builder.add_cert(cert)?;
        }

        let store = builder.build();
        let mut guard = self.smime_store.lock().await;
        *guard = Some(store);
        Ok(())
    }

    #[cfg(feature = "crypto-unix")]
    /// Loads S/MIME identities from platform certificate stores or files.
    async fn load_smime_identities(&self) -> Result<()> {
        let mut identities = self.smime_identities.lock().await;
        identities.clear();
        debug!("Loaded {} S/MIME identities", identities.len());
        Ok(())
    }

    #[cfg(feature = "crypto-unix")]
    /// Adds an S/MIME identity from a PKCS#12 file.
    pub async fn add_smime_from_pkcs12(&self, path: &std::path::Path, password: &str) -> Result<()> {
        let data = std::fs::read(path)?;
        let pkcs12 = openssl::pkcs12::Pkcs12::from_der(&data)?;
        let parsed = pkcs12.parse2(password)?;

        let cert = parsed.cert.context("No certificate in PKCS#12")?;
        let pkey = parsed.pkey.context("No private key in PKCS#12")?;

        let email = Self::extract_email_from_cert(&cert)?;

        let thumbprint = cert.digest(openssl::hash::MessageDigest::sha1())?.to_string();
        let not_after: SystemTime = cert.not_after().try_into()?;

        let identity = SmimeIdentity {
            cert,
            pkey,
            email,
            thumbprint,
            not_after,
            has_private_key: true,
        };

        let mut identities = self.smime_identities.lock().await;
        identities.push(identity);

        self.build_smime_store().await?;
        Ok(())
    }

    #[cfg(feature = "crypto-unix")]
    /// Extracts email address from X509 certificate.
    fn extract_email_from_cert(cert: &X509) -> Result<String> {
        for san in cert.subject_alt_names().unwrap_or_default() {
            if san.0 == openssl::x509::extension::SubjectAlternativeName::Email {
                return Ok(san.1.to_string());
            }
        }

        let subject = cert.subject_name();
        for entry in subject.entries() {
            let nid = entry.object().nid();
            if nid == Nid::EMAILADDRESS || nid == Nid::COMMONNAME {
                let data = entry.data().as_utf8()?;
                if data.contains('@') {
                    return Ok(data.to_string());
                }
            }
        }

        Err(anyhow!("No email address found in certificate"))
    }

    #[cfg(feature = "crypto-unix")]
    /// Finds an S/MIME identity for the given email (for signing).
    async fn find_smime_signer(&self, email: &str) -> Option<SmimeIdentity> {
        let identities = self.smime_identities.lock().await;
        identities.iter()
            .filter(|id| id.email.eq_ignore_ascii_case(email) && id.has_private_key)
            .max_by_key(|id| id.not_after)
            .cloned()
    }

    #[cfg(feature = "crypto-unix")]
    /// Finds S/MIME identities for the given emails (for encryption).
    async fn find_smime_recipients(&self, emails: &[String]) -> Vec<SmimeIdentity> {
        let identities = self.smime_identities.lock().await;
        emails.iter()
            .filter_map(|email| {
                identities.iter()
                    .filter(|id| id.email.eq_ignore_ascii_case(email))
                    .max_by_key(|id| id.not_after)
                    .cloned()
            })
            .collect()
    }

    #[cfg(feature = "crypto-unix")]
    /// Finds a PGP identity for the given email (for signing).
    async fn find_pgp_signer(&self, email: &str) -> Option<PgpIdentity> {
        let identities = self.pgp_identities.lock().await;
        identities.iter()
            .filter(|id| id.email.eq_ignore_ascii_case(email) && id.can_sign)
            .max_by_key(|id| id.expires.unwrap_or(SystemTime::UNIX_EPOCH))
            .cloned()
    }

    #[cfg(feature = "crypto-unix")]
    /// Finds PGP identities for the given emails (for encryption).
    async fn find_pgp_recipients(&self, emails: &[String]) -> Vec<PgpIdentity> {
        let identities = self.pgp_identities.lock().await;
        emails.iter()
            .filter_map(|email| {
                identities.iter()
                    .filter(|id| id.email.eq_ignore_ascii_case(email) && id.can_encrypt)
                    .max_by_key(|id| id.expires.unwrap_or(SystemTime::UNIX_EPOCH))
                    .cloned()
            })
            .collect()
    }

    // ==================== S/MIME Operations ====================

    #[cfg(feature = "crypto-unix")]
    /// Signs data using S/MIME (detached signature).
    pub async fn smime_sign(&self, data: &[u8], signer_email: &str) -> Result<Vec<u8>> {
        let identity = self.find_smime_signer(signer_email).await
            .ok_or_else(|| anyhow!("No S/MIME signing certificate for {}", signer_email))?;

        let cert = identity.cert;
        let pkey = identity.pkey;

        let mut builder = Pkcs7::signer()?;
        builder.set_detached(true);
        builder.set_cert(&cert);
        builder.set_pkey(&pkey);
        builder.set_data(data);
        builder.set_flags(openssl::pkcs7::Pkcs7Flags::BINARY | openssl::pkcs7::Pkcs7Flags::NOATTR);
        builder.set_digest(openssl::hash::MessageDigest::sha256())?;

        let pkcs7 = builder.build()?;
        let der = pkcs7.to_der()?;
        Ok(der)
    }

    #[cfg(feature = "crypto-unix")]
    /// Verifies an S/MIME detached signature.
    pub async fn smime_verify(&self, data: &[u8], signature: &[u8], expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        let pkcs7 = Pkcs7::from_der(signature)?;
        
        let certs = pkcs7.certificates()?;
        if certs.is_empty() {
            return Ok(SignatureVerificationResult {
                state: SignatureState::Invalid,
                signer_email: None,
                signer_cert_thumbprint: None,
                error: Some("No certificates in signature".to_string()),
            });
        }

        let signer_cert = &certs[0];
        let signer_email = Self::extract_email_from_cert(signer_cert).ok();
        let thumbprint = signer_cert.digest(openssl::hash::MessageDigest::sha1())?.to_string();

        let mut store = self.smime_store.lock().await;
        let store = store.as_mut().context("S/MIME store not initialized")?;

        let mut store_ctx = X509StoreContext::new()?;
        store_ctx.init(store, signer_cert, &certs[1..], None)?;

        if self.config.strict_validation {
            store_ctx.set_flags(X509VerifyFlags::CRL_CHECK | X509VerifyFlags::CRL_CHECK_ALL);
        }

        let verify_result = store_ctx.verify()?;
        let chain_valid = verify_result == X509VerificationResult::OK;

        let mut verifier = Verifier::new()?;
        verifier.set_detached(true);
        verifier.set_data(data);
        verifier.set_pkey(&signer_cert.public_key()?)?;

        let pkcs7_content = pkcs7.to_der()?;
        let signature_valid = verifier.verify(&pkcs7_content)?;

        let state = if signature_valid && chain_valid {
            if let Some(expected) = expected_sender {
                if signer_email.as_deref() == Some(expected) {
                    SignatureState::Valid
                } else {
                    SignatureState::Invalid
                }
            } else {
                SignatureState::Valid
            }
        } else if !signature_valid {
            SignatureState::Invalid
        } else {
            SignatureState::Unverified
        };

        Ok(SignatureVerificationResult {
            state,
            signer_email,
            signer_cert_thumbprint: Some(thumbprint),
            error: if state == SignatureState::Invalid { Some("Signature verification failed".to_string()) } else { None },
        })
    }

    #[cfg(feature = "crypto-unix")]
    /// Encrypts data using S/MIME for the given recipients.
    pub async fn smime_encrypt(&self, data: &[u8], recipients: &[String]) -> Result<Vec<u8>> {
        let recip_identities = self.find_smime_recipients(recipients).await;
        if recip_identities.is_empty() {
            return Err(anyhow!("No valid S/MIME encryption certificates for recipients"));
        }

        let mut cert_stack = Stack::new()?;
        for id in &recip_identities {
            cert_stack.push(id.cert.clone())?;
        }

        let pkcs7 = Pkcs7::encrypt(&cert_stack, data, openssl::hash::MessageDigest::sha256(), openssl::pkcs7::PkcsFlags::BINARY)?;
        let der = pkcs7.to_der()?;
        Ok(der)
    }

    #[cfg(feature = "crypto-unix")]
    /// Decrypts S/MIME encrypted data using the recipient's private key.
    pub async fn smime_decrypt(&self, encrypted_data: &[u8], recipient_email: &str) -> Result<Vec<u8>> {
        let identity = self.find_smime_signer(recipient_email).await
            .ok_or_else(|| anyhow!("No S/MIME decryption certificate for {}", recipient_email))?;

        let pkcs7 = Pkcs7::from_der(encrypted_data)?;
        let decrypted = pkcs7.decrypt(&identity.pkey, &identity.cert, openssl::pkcs7::PkcsFlags::BINARY)?;
        Ok(decrypted)
    }

    // ==================== PGP Operations ====================

    #[cfg(feature = "crypto-unix")]
    /// Signs data using PGP (detached signature, armored).
    pub async fn pgp_sign(&self, data: &[u8], signer_email: &str) -> Result<String> {
        let identity = self.find_pgp_signer(signer_email).await
            .ok_or_else(|| anyhow!("No PGP signing key for {}", signer_email))?;

        let cert = identity.cert;
        let signing_key = cert.primary_key().key().clone()
            .take_secret().ok_or_else(|| anyhow!("No secret key available"))?;

        let signer = PgpSigner::new(signing_key, POLICY.clone(), None, HashAlgorithm::SHA256)?;

        let mut armored = Vec::new();
        {
            let mut writer = ArmoredWriter::new(&mut armored, ArmorFormat::Signature)?;
            let mut message = Message::new(&mut writer);
            let mut signer = signer.into_message(&mut message)?;
            signer.write_all(data)?;
            signer.finalize()?;
            writer.finalize()?;
        }

        Ok(String::from_utf8(armored)?)
    }

    #[cfg(feature = "crypto-unix")]
    /// Verifies a PGP detached signature.
    pub async fn pgp_verify(&self, data: &[u8], armored_signature: &str, expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        let signature_bytes = sequoia_openpgp::armor::decode(armored_signature.as_bytes())?;
        let signature_packet = Packet::from_bytes(&signature_bytes)?;

        let key_id = match &signature_packet {
            Packet::Signature(sig) => sig.issuer_key_id().ok_or_else(|| anyhow!("No issuer key ID in signature"))?,
            _ => return Err(anyhow!("Not a signature packet")),
        };

        let identities = self.pgp_identities.lock().await;
        let cert = identities.iter()
            .find(|id| id.cert.fingerprint().keyid() == key_id)
            .map(|id| id.cert.clone())
            .ok_or_else(|| anyhow!("Signer's public key not found in keystore"))?;

        let verifier = cert.primary_key().key();
        let sig = match signature_packet {
            Packet::Signature(sig) => sig,
            _ => return Err(anyhow!("Not a signature packet")),
        };

        let verification_result = sig.verify_message(POLICY, &verifier, data);
        
        let state = match verification_result {
            Ok(_) => {
                if let Some(expected) = expected_sender {
                    let signer_email = identities.iter()
                        .find(|id| id.cert.fingerprint().keyid() == key_id)
                        .map(|id| id.email.as_str());
                    if signer_email == Some(expected) {
                        SignatureState::Valid
                    } else {
                        SignatureState::Invalid
                    }
                } else {
                    SignatureState::Valid
                }
            }
            Err(_) => SignatureState::Invalid,
        };

        Ok(SignatureVerificationResult {
            state,
            signer_email: identities.iter()
                .find(|id| id.cert.fingerprint().keyid() == key_id)
                .map(|id| id.email.clone()),
            signer_cert_thumbprint: Some(key_id.to_hex()),
            error: if state == SignatureState::Invalid { Some("PGP signature verification failed".to_string()) } else { None },
        })
    }

    #[cfg(feature = "crypto-unix")]
    /// Encrypts data using PGP for the given recipients.
    pub async fn pgp_encrypt(&self, data: &[u8], recipients: &[String]) -> Result<String> {
        let recip_identities = self.find_pgp_recipients(recipients).await;
        if recip_identities.is_empty() {
            return Err(anyhow!("No valid PGP encryption keys for recipients"));
        }

        let certs: Vec<Cert> = recip_identities.iter().map(|id| id.cert.clone()).collect();
        
        let encryptor = Encryptor::new(certs, POLICY, None)?;

        let mut armored = Vec::new();
        {
            let mut writer = ArmoredWriter::new(&mut armored, ArmorFormat::Message)?;
            let mut message = encryptor.into_message(&mut writer)?;
            let mut literal = LiteralWriter::new(&mut message)?;
            literal.write_all(data)?;
            literal.finalize()?;
            writer.finalize()?;
        }

        Ok(String::from_utf8(armored)?)
    }

    #[cfg(feature = "crypto-unix")]
    /// Decrypts PGP encrypted data.
    pub async fn pgp_decrypt(&self, armored_data: &str, recipient_email: &str) -> Result<Vec<u8>> {
        let identity = self.find_pgp_signer(recipient_email).await
            .ok_or_else(|| anyhow!("No PGP decryption key for {}", recipient_email))?;

        let cert = identity.cert;
        let decryption_key = cert.primary_key().key().clone()
            .take_secret().ok_or_else(|| anyhow!("No secret key for decryption"))?;

        let data = sequoia_openpgp::armor::decode(armored_data.as_bytes())?;
        let message = Message::from_bytes(&data)?;
        
        let mut decrypted = Vec::new();
        let mut verifier = message.decrypt(&decryption_key, POLICY, None)?;
        std::io::copy(&mut verifier, &mut decrypted)?;

        Ok(decrypted)
    }

    /// Lists all available identities (for UI).
    pub async fn list_identities(&self) -> Vec<Identity> {
        #[cfg(feature = "crypto-unix")]
        {
            let mut result = Vec::new();
            
            let smime_ids = self.smime_identities.lock().await;
            for id in smime_ids.iter() {
                result.push(Identity::Smime(id.clone()));
            }

            let pgp_ids = self.pgp_identities.lock().await;
            for id in pgp_ids.iter() {
                result.push(Identity::Pgp(id.clone()));
            }

            result
        }
        #[cfg(not(feature = "crypto-unix"))]
        {
            Vec::new()
        }
    }
}

/// Result of a signature verification operation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignatureVerificationResult {
    pub state: SignatureState,
    pub signer_email: Option<String>,
    pub signer_cert_thumbprint: Option<String>,
    pub error: Option<String>,
}

/// Re-export SignatureState for convenience
pub use crate::core::crypto::SignatureState;

#[async_trait]
impl crate::core::crypto::CryptoProvider for CryptoEngine {
    async fn inspect_message(&self, detail: &MessageDetail) -> CoreResult<crate::core::crypto::MessageCryptoStatus> {
        let passive = crate::core::crypto::PassiveCryptoProvider::inspect_sync(detail);
        
        if passive.scheme != crate::core::crypto::CryptoScheme::None {
            // TODO: Implement active inspection when crypto features are enabled
        }
        
        Ok(passive)
    }

    async fn encrypt_payload(
        &self,
        scheme: crate::core::crypto::CryptoScheme,
        recipients: &[String],
        plaintext: &[u8],
    ) -> CoreResult<Vec<u8>> {
        #[cfg(feature = "crypto-unix")]
        {
            match scheme {
                crate::core::crypto::CryptoScheme::Smime => {
                    let encrypted = self.smime_encrypt(plaintext, recipients).await?;
                    Ok(encrypted)
                }
                crate::core::crypto::CryptoScheme::Pgp => {
                    let armored = self.pgp_encrypt(plaintext, recipients).await?;
                    Ok(armored.into_bytes())
                }
                crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
            }
        }
        #[cfg(not(feature = "crypto-unix"))]
        {
            Err(CoreError::InvalidInput("Crypto not enabled - compile with crypto-unix feature".to_string()))
        }
    }
}

#[cfg(feature = "crypto-unix")]
#[async_trait]
impl crate::core::crypto::CryptoProviderExt for CryptoEngine {
    async fn sign_detached(
        &self,
        scheme: crate::core::crypto::CryptoScheme,
        data: &[u8],
        sender_email: &str,
        _key_id: Option<&str>,
    ) -> CoreResult<Vec<u8>> {
        match scheme {
            crate::core::crypto::CryptoScheme::Smime => {
                self.smime_sign(data, sender_email).await
                    .map_err(|e| CoreError::Internal(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::Pgp => {
                let armored = self.pgp_sign(data, sender_email).await
                    .map_err(|e| CoreError::Internal(e.to_string()))?;
                Ok(armored.into_bytes())
            }
            crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
        }
    }

    async fn decrypt(
        &self,
        scheme: crate::core::crypto::CryptoScheme,
        data: &[u8],
        recipient_email: &str,
    ) -> CoreResult<Vec<u8>> {
        match scheme {
            crate::core::crypto::CryptoScheme::Smime => {
                self.smime_decrypt(data, recipient_email).await
                    .map_err(|e| CoreError::Internal(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::Pgp => {
                // PGP encrypted data is ASCII-armored
                let armored = String::from_utf8(data.to_vec())
                    .map_err(|e| CoreError::Internal(e.to_string()))?;
                self.pgp_decrypt(&armored, recipient_email).await
                    .map_err(|e| CoreError::Internal(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
        }
    }
}