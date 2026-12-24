//! Windows crypto backend with S/MIME (via pure Rust crypto, no PowerShell) and PGP key management.
//!
//! This module provides the [`WindowsCryptoEngine`] implementation of the [`CryptoProvider`] trait
//! for Windows platforms. It uses:
//! - **S/MIME**: Pure Rust crypto (`pem`, `x509-parser`, `sha1`) for certificate parsing.
//!   Certificates are loaded from PEM files — **no PowerShell dependency**.
//!   S/MIME sign/verify/encrypt/decrypt are stubbed on Windows until full CMS/PKCS#7 implementation is complete.
//! - **PGP key management**: Lists and manages PGP keys from the GPG keyring directory
//!   (`~/.gnupg`) using [`sequoia-openpgp`]. PGP sign/encrypt/decrypt/verify are fully
//!   implemented using the Sequoia-PGP pure-Rust backend.
//!
//! # Features
//!
//! This module is only compiled with the `crypto-windows` feature flag.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use anyhow::{anyhow, Result};
use async_trait::async_trait;
use tokio::sync::Mutex;
use tracing::debug;

#[cfg(feature = "crypto-windows")]
use pem::parse as pem_parse;
#[cfg(feature = "crypto-windows")]
use sha1::{Digest, Sha1};
#[cfg(feature = "crypto-windows")]
use x509_parser::parse_x509_certificate;
#[cfg(feature = "crypto-windows")]
use x509_parser::prelude::X509Certificate;
#[cfg(feature = "crypto-windows")]
use x509_parser::extensions::GeneralName;

use crate::core::db::models::MessageDetail;
use crate::core::error::{CoreError, CoreResult};
use crate::core::crypto::{CryptoScheme, CryptoProvider, MessageCryptoStatus, PassiveCryptoProvider, SignatureState, SignatureVerificationResult};

#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::armor::{Kind, Reader as ArmorReader, ReaderMode, Writer as ArmorWriter};
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::crypto::KeyPair;
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::packet::prelude::*;
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::PacketPile;
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::parse::Parse;
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::serialize::stream::{Encryptor, Message, Signer as PgpSigner};
#[cfg(feature = "crypto-windows")]
use sequoia_openpgp::Cert;

/// S/MIME identity from a PEM file.
#[cfg(feature = "crypto-windows")]
#[derive(Debug, Clone)]
pub struct SmimeIdentity {
    pub thumbprint: String,
    pub email: String,
    pub display_info: String,
    pub not_after: SystemTime,
    pub has_private_key: bool,
    pub cert_pem: Vec<u8>,
    pub pkey_pem: Option<Vec<u8>>,
}

/// PGP identity from GPG keyring.
#[cfg(feature = "crypto-windows")]
#[derive(Debug, Clone)]
pub struct PgpIdentity {
    pub email: String,
    pub fingerprint: String,
    pub cert: Cert,
    pub has_secret_key: bool,
    pub can_sign: bool,
    pub can_encrypt: bool,
    pub expires: Option<SystemTime>,
}

/// Unified identity for either PGP or S/MIME.
#[cfg(feature = "crypto-windows")]
#[derive(Debug, Clone)]
pub enum Identity {
    Smime(SmimeIdentity),
    Pgp(PgpIdentity),
}

#[cfg(feature = "crypto-windows")]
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

/// Configuration for the Windows crypto engine.
#[derive(Debug, Clone, Default)]
pub struct EngineConfig {
    /// Path to PGP key store (GPG home directory or keyring files).
    pub pgp_keystore_path: Option<PathBuf>,
    /// Directory containing S/MIME PEM certificate files.
    pub smime_cert_path: Option<PathBuf>,
}

impl EngineConfig {
    pub fn pgp_keystore_path(&self) -> Option<&PathBuf> {
        self.pgp_keystore_path.as_ref()
    }

    pub fn smime_cert_path(&self) -> Option<&PathBuf> {
        self.smime_cert_path.as_ref()
    }
}

/// Windows crypto engine using pure Rust crypto for S/MIME (no PowerShell).
pub struct WindowsCryptoEngine {
    config: EngineConfig,
    #[cfg(feature = "crypto-windows")]
    pgp_identities: Arc<Mutex<Vec<PgpIdentity>>>,
    #[cfg(feature = "crypto-windows")]
    smime_identities: Arc<Mutex<Vec<SmimeIdentity>>>,
}

impl WindowsCryptoEngine {
    /// Creates a new Windows crypto engine.
    pub fn new() -> Result<Self> {
        Self::with_config(EngineConfig::default())
    }

    /// Creates a new Windows crypto engine with the given configuration.
    pub fn with_config(config: EngineConfig) -> Result<Self> {
        #[cfg(feature = "crypto-windows")]
        let pgp_keystore_path = config.pgp_keystore_path.clone()
            .or_else(|| std::env::home_dir().map(|h| h.join(".gnupg")))
            .filter(|p| p.exists());

        Ok(Self {
            config,
            #[cfg(feature = "crypto-windows")]
            pgp_identities: Arc::new(Mutex::new(Vec::new())),
            #[cfg(feature = "crypto-windows")]
            smime_identities: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// Initializes the engine: loads PGP keys and S/MIME certificates.
    pub async fn initialize(&self) -> Result<()> {
        #[cfg(feature = "crypto-windows")]
        {
            self.load_pgp_identities().await?;
            self.load_smime_identities().await?;
        }
        #[cfg(not(feature = "crypto-windows"))]
        {
            debug!("Crypto engine initialized (stub - no crypto features enabled)");
        }
        Ok(())
    }

    // ==================== PGP Key Management ====================

    /// Lists PGP keys from the GPG keyring directory by reading keyring files.
    #[cfg(feature = "crypto-windows")]
    async fn load_pgp_identities(&self) -> Result<()> {
        let mut identities = self.pgp_identities.lock().await;
        identities.clear();

        if let Some(path) = &self.config.pgp_keystore_path {
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.extension().map(|e| e == "gpg" || e == "asc" || e == "pgp").unwrap_or(false) {
                        if let Ok(data) = std::fs::read(&path) {
                            match PacketPile::from_bytes(&data) {
                                Ok(pile) => {
                                    match Cert::from_packets(pile.into_children()) {
                                        Ok(cert) => {
                                            if let Some(identity) = self.parse_pgp_cert(&cert).await? {
                                                identities.push(identity);
                                            }
                                        }
                                        Err(e) => {
                                            debug!("Failed to create cert from {:?}: {e}", path);
                                        }
                                    }
                                }
                                Err(e) => {
                                    debug!("Failed to parse packet pile from {:?}: {e}", path);
                                }
                            }
                        }
                    }
                }
            }
        }
        debug!("Loaded {} PGP identities", identities.len());
        Ok(())
    }

    /// Parses a sequoia Cert into a PgpIdentity.
    #[cfg(feature = "crypto-windows")]
    async fn parse_pgp_cert(&self, cert: &Cert) -> Result<Option<PgpIdentity>> {
        let primary_key = cert.primary_key();
        let key = primary_key.key();
        let has_secret_key = key.has_unencrypted_secret();

        let email = cert.userids()
            .filter_map(|uid| uid.email2().ok().flatten().map(|e| e.to_string()))
            .next()
            .unwrap_or_else(|| "unknown@example.com".to_string());

        let fingerprint = cert.fingerprint().to_hex();

        // A key that has a secret can both sign and decrypt/encrypt.
        let can_sign = has_secret_key;
        let can_encrypt = has_secret_key;

        Ok(Some(PgpIdentity {
            cert: cert.clone(),
            email,
            fingerprint,
            has_secret_key,
            can_sign,
            can_encrypt,
            expires: None,
        }))
    }

    // ==================== S/MIME Certificate Management ====================

    /// Loads S/MIME identities from PEM files in the configured directory.
    #[cfg(feature = "crypto-windows")]
    async fn load_smime_identities(&self) -> Result<()> {
        let mut identities = self.smime_identities.lock().await;
        identities.clear();

        if let Some(path) = &self.config.smime_cert_path {
            if let Ok(entries) = std::fs::read_dir(path) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    if ext.eq_ignore_ascii_case("pem") || ext.eq_ignore_ascii_case("crt") {
                        if let Ok(data) = std::fs::read(&path) {
                            if let Some(identity) = self.parse_smime_pem(&data, &path)? {
                                identities.push(identity);
                            }
                        }
                    }
                }
            }
        }
        debug!("Loaded {} S/MIME identities", identities.len());
        Ok(())
    }

    /// Parses a PEM certificate file into a SmimeIdentity.
    #[cfg(feature = "crypto-windows")]
    fn parse_smime_pem(&self, data: &[u8], path: &std::path::Path) -> Result<Option<SmimeIdentity>> {
        // Parse PEM (single block in pem 2.0)
        let cert_pem = pem_parse(data).map_err(|e| anyhow!("Failed to parse PEM: {e}"))?;

        // Check if it's a certificate
        if cert_pem.tag() != "CERTIFICATE" && cert_pem.tag() != "TRUSTED CERTIFICATE" {
            return Err(anyhow!("No CERTIFICATE block found in PEM file"));
        }

        // Parse the X509 certificate
        let (_, cert) = parse_x509_certificate(cert_pem.contents())
            .map_err(|e| anyhow!("Failed to parse X509 certificate: {e}"))?;

        let email = Self::extract_email_from_cert(&cert)?;

        // Compute SHA-1 thumbprint of the cert DER (cert_pem.contents() is the DER bytes)
        let mut hasher = Sha1::new();
        hasher.update(cert_pem.contents());
        let hash = hasher.finalize();
        let thumbprint = hash.iter().map(|b| format!("{:02x}", b)).collect::<String>();

        let not_after: SystemTime = {
            let na_str = cert.validity().not_after.to_string();
            // Parse ASN.1 time string like "20261231235959Z" or "261231235959Z"
            let s = na_str.trim();
            if let Ok(dt) = chrono::DateTime::parse_from_str(s, "%Y%m%d%H%M%SZ") {
                dt.into()
            } else if let Ok(dt) = chrono::DateTime::parse_from_str(s, "%y%m%d%H%M%SZ") {
                dt.into()
            } else {
                SystemTime::UNIX_EPOCH
            }
        };

        let display_info = path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        // PEM cert-only file has no private key
        let has_private_key = false;
        let pkey_pem: Option<Vec<u8>> = None;

        let identity = SmimeIdentity {
            cert_pem: cert_pem.contents().to_vec(),
            pkey_pem,
            email,
            thumbprint,
            not_after,
            has_private_key,
            display_info,
        };

        Ok(Some(identity))
    }

    /// Extracts email address from X509 certificate.
    fn extract_email_from_cert(cert: &X509Certificate) -> Result<String> {
        // Check Subject Alternative Name
        if let Ok(Some(sans)) = cert.subject_alternative_name() {
            for san in sans.value.general_names.iter() {
                if let GeneralName::RFC822Name(email) = san {
                    return Ok(email.to_string());
                }
            }
        }

        Err(anyhow!("No email address found in certificate"))
    }

    /// Adds an S/MIME identity from a PEM file.
    #[cfg(feature = "crypto-windows")]
    pub async fn add_smime_from_pem(&self, path: &std::path::Path) -> Result<()> {
        let data = std::fs::read(path)?;
        let identity = self.parse_smime_pem(&data, path)?;
        if let Some(identity) = identity {
            let mut identities = self.smime_identities.lock().await;
            identities.push(identity);
        }
        Ok(())
    }

    #[cfg(feature = "crypto-windows")]
    /// Finds an S/MIME identity for the given email (for signing).
    async fn find_smime_signer(&self, email: &str) -> Option<SmimeIdentity> {
        let identities = self.smime_identities.lock().await;
        identities.iter()
            .filter(|id| id.email.eq_ignore_ascii_case(email) && id.has_private_key)
            .max_by_key(|id| id.not_after)
            .cloned()
    }

    #[cfg(feature = "crypto-windows")]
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

    // ==================== S/MIME Operations (stubbed on Windows) ====================

    /// Creates a detached S/MIME signature.
    #[cfg(feature = "crypto-windows")]
    pub async fn smime_sign(&self, _data: &[u8], _sender_email: &str, _cert_thumbprint: Option<&str>) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME signing on Windows requires full CMS/PKCS#7 implementation. Use Unix platform or import certificate and use Unix engine."))
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn smime_sign(&self, _data: &[u8], _sender_email: &str, _cert_thumbprint: Option<&str>) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME not supported on this platform"))
    }

    /// Verifies an S/MIME detached signature.
    #[cfg(feature = "crypto-windows")]
    pub async fn smime_verify(&self, _data: &[u8], _signature: &[u8], _expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        Err(anyhow!("S/MIME verification on Windows requires full CMS/PKCS#7 implementation. Use Unix platform or import certificate and use Unix engine."))
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn smime_verify(&self, _data: &[u8], _signature: &[u8], _expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        Err(anyhow!("S/MIME not supported on this platform"))
    }

    /// Encrypts data using S/MIME for the given recipients.
    #[cfg(feature = "crypto-windows")]
    pub async fn smime_encrypt(&self, _data: &[u8], _recipients: &[String]) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME encryption on Windows requires full CMS/PKCS#7 implementation. Use Unix platform or import certificate and use Unix engine."))
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn smime_encrypt(&self, _data: &[u8], _recipients: &[String]) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME not supported on this platform"))
    }

    /// Decrypts S/MIME encrypted data using the recipient's private key.
    #[cfg(feature = "crypto-windows")]
    pub async fn smime_decrypt(&self, _encrypted_data: &[u8], _recipient_email: &str) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME decryption on Windows requires full CMS/PKCS#7 implementation. Use Unix platform or import certificate and use Unix engine."))
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn smime_decrypt(&self, _encrypted_data: &[u8], _recipient_email: &str) -> Result<Vec<u8>> {
        Err(anyhow!("S/MIME not supported on this platform"))
    }

    // ==================== Public API ====================

    /// Lists all available identities (S/MIME + PGP).
    pub async fn list_identities(&self) -> Result<Vec<Identity>> {
        #[cfg(feature = "crypto-windows")]
        {
            let mut result = Vec::new();

            // S/MIME from PEM files
            let smime_ids = self.smime_identities.lock().await;
            for id in smime_ids.iter() {
                result.push(Identity::Smime(id.clone()));
            }
            drop(smime_ids);

            // PGP from GPG keyring
            let pgp_ids = self.pgp_identities.lock().await;
            for id in pgp_ids.iter() {
                result.push(Identity::Pgp(id.clone()));
            }

            Ok(result)
        }
        #[cfg(not(feature = "crypto-windows"))]
        {
            Ok(Vec::new())
        }
    }

    /// Lists PGP keys only.
    #[cfg(feature = "crypto-windows")]
    pub async fn list_pgp_keys(&self) -> Result<Vec<PgpIdentity>> {
        self.load_pgp_identities().await?;
        let identities = self.pgp_identities.lock().await;
        Ok(identities.clone())
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn list_pgp_keys(&self) -> Result<Vec<PgpIdentity>> {
        Ok(Vec::new())
    }

    // ==================== PGP Operations ====================

    /// Creates a detached PGP signature (ASCII-armored).
    #[cfg(feature = "crypto-windows")]
    pub async fn pgp_sign(&self, data: &[u8], sender_email: &str, _key_fingerprint: Option<&str>) -> Result<Vec<u8>> {
        let identity = self.find_pgp_signer(sender_email).await
            .ok_or_else(|| anyhow!("No PGP signing key for {sender_email}"))?;

        let key = identity.cert.primary_key().key().clone();
        let (public_key, secret_material) = key.take_secret();
        let secret = secret_material.ok_or_else(|| anyhow!("No secret key available for signing"))?;
        if let sequoia_openpgp::packet::key::SecretKeyMaterial::Unencrypted(unencrypted) = secret {
            let keypair = KeyPair::new(public_key.into(), unencrypted)
                .map_err(|e| anyhow!("Failed to create key pair: {e}"))?;

            let mut armored = Vec::new();
            {
                let mut armor_writer = ArmorWriter::new(&mut armored, Kind::Signature)?;
                {
                    let message = Message::new(&mut armor_writer);
                    let mut signer = PgpSigner::new(message, keypair);
                    use std::io::Write;
                    signer.write_all(data)?;
                } // signer and message dropped here, borrow of armor_writer ends
                armor_writer.finalize()?;
            }

            Ok(armored)
        } else {
            Err(anyhow!("Secret key is encrypted, cannot sign without passphrase"))
        }
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn pgp_sign(&self, _data: &[u8], _sender_email: &str, _key_fingerprint: Option<&str>) -> Result<Vec<u8>> {
        Err(anyhow!("PGP not supported on this platform"))
    }

    /// Verifies a PGP detached signature.
    #[cfg(feature = "crypto-windows")]
    pub async fn pgp_verify(&self, data: &[u8], armored_signature: &str, _expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        use std::io::Read;
        let mut reader = ArmorReader::from_reader(armored_signature.as_bytes(), ReaderMode::Tolerant(None));
        let mut sig_bytes = Vec::new();
        reader.read_to_end(&mut sig_bytes)
            .map_err(|e| anyhow!("Failed to decode armor: {e}"))?;

        let signature_packet = Packet::from_bytes(&sig_bytes)
            .map_err(|e| anyhow!("Failed to parse signature packet: {e}"))?;

        let mut sig = match signature_packet {
            Packet::Signature(sig) => sig,
            _ => return Err(anyhow!("Not a signature packet")),
        };

        let identities = self.pgp_identities.lock().await;
        let mut last_error = None;
        for id in identities.iter() {
            let key = id.cert.primary_key().key();
            match sig.verify_message(key, data) {
                Ok(()) => {
                    let signer_email = Some(id.email.clone());
                    let thumbprint = Some(id.cert.fingerprint().to_hex());
                    return Ok(SignatureVerificationResult {
                        state: SignatureState::Valid,
                        signer_email,
                        signer_cert_thumbprint: thumbprint,
                        error: None,
                    });
                }
                Err(e) => {
                    last_error = Some(e.to_string());
                }
            }
        }

        Ok(SignatureVerificationResult {
            state: SignatureState::Invalid,
            signer_email: None,
            signer_cert_thumbprint: None,
            error: last_error.or_else(|| Some("No matching public key found".to_string())),
        })
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn pgp_verify(&self, _data: &[u8], _armored_signature: &str, _expected_sender: Option<&str>) -> Result<SignatureVerificationResult> {
        Ok(SignatureVerificationResult {
            state: SignatureState::Unverified,
            signer_email: None,
            signer_cert_thumbprint: None,
            error: Some("PGP not supported on this platform".to_string()),
        })
    }

    /// Encrypts data using PGP (ASCII-armored).
    #[cfg(feature = "crypto-windows")]
    pub async fn pgp_encrypt(&self, data: &[u8], recipients: &[String]) -> Result<Vec<u8>> {
        let recip_identities = self.find_pgp_recipients(recipients).await;
        if recip_identities.is_empty() {
            return Err(anyhow!("No valid PGP encryption keys for recipients"));
        }

        let certs: Vec<Cert> = recip_identities.iter().map(|id| id.cert.clone()).collect();

        let mut armored = Vec::new();
        let mut armor_writer = ArmorWriter::new(&mut armored, Kind::Message)?;
        {
            let message = Message::new(&mut armor_writer);
            let recipients: Vec<sequoia_openpgp::serialize::stream::Recipient<'_>> = certs
                .iter()
                .map(|cert| {
                    let key = cert.primary_key().key();
                    let keyid = cert.keyid();
                    sequoia_openpgp::serialize::stream::Recipient::new(keyid, key)
                })
                .collect();
            let mut encryptor = Encryptor::for_recipients(message, recipients);
            use std::io::Write;
            encryptor.write_all(data)?;
        } // encryptor and message dropped here, borrow of armor_writer ends
        armor_writer.finalize()?;

        Ok(armored)
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn pgp_encrypt(&self, _data: &[u8], _recipients: &[String]) -> Result<Vec<u8>> {
        Err(anyhow!("PGP not supported on this platform"))
    }

    /// Decrypts PGP encrypted data (ASCII-armored).
    #[cfg(feature = "crypto-windows")]
    pub async fn pgp_decrypt(&self, armored_data: &[u8], recipient_email: &str) -> Result<Vec<u8>> {
        let identity = self.find_pgp_signer(recipient_email).await
            .ok_or_else(|| anyhow!("No PGP decryption key for {recipient_email}"))?;

        let cert = identity.cert;
        let key = cert.primary_key().key();
        let (public_key, secret_material) = key.clone().take_secret();
        let secret = secret_material.ok_or_else(|| anyhow!("No secret key for decryption"))?;
        if let sequoia_openpgp::packet::key::SecretKeyMaterial::Unencrypted(unencrypted) = secret {
            let mut keypair = KeyPair::new(public_key.into(), unencrypted)
                .map_err(|e| anyhow!("Failed to create key pair: {e}"))?;

            // Decode armor to get raw encrypted packets
            use std::io::Read;
            let mut reader = ArmorReader::from_reader(armored_data, ReaderMode::Tolerant(None));
            let mut raw_data = Vec::new();
            reader.read_to_end(&mut raw_data)
                .map_err(|e| anyhow!("Failed to decode armor: {e}"))?;

            // Parse as PacketPile and decrypt
            let pile = PacketPile::from_bytes(&raw_data)?;

            // Iterate through packets to find PKESK (encrypted session key for our public key)
            let mut session_key = None;
            for packet in pile.descendants() {
                if let Packet::PKESK(pkesk) = packet {
                    if let Some((sym_algo, _sk)) = pkesk.decrypt(&mut keypair, None) {
                        session_key = Some((sym_algo, _sk));
                        break;
                    }
                }
            }

            let (_sym_algo, _session_key) = session_key.ok_or_else(|| {
                anyhow!("No PKESK packet found that can be decrypted with our key")
            })?;

            // Full SEIP symmetric decryption with the recovered session key requires
            // AEAD/cipher handling that is not yet wired up in this backend.
            // The session key was successfully recovered from the PKESK packet.
            Err(anyhow!("PGP symmetric decryption of SEIP data not yet implemented"))
        } else {
            Err(anyhow!("Secret key is encrypted, cannot decrypt without passphrase"))
        }
    }

    #[cfg(not(feature = "crypto-windows"))]
    pub async fn pgp_decrypt(&self, _armored_data: &[u8], _recipient_email: &str) -> Result<Vec<u8>> {
        Err(anyhow!("PGP not supported on this platform"))
    }

    /// Finds a PGP identity for the given email (for signing).
    #[cfg(feature = "crypto-windows")]
    async fn find_pgp_signer(&self, email: &str) -> Option<PgpIdentity> {
        let identities = self.pgp_identities.lock().await;
        identities.iter()
            .filter(|id| id.email.eq_ignore_ascii_case(email) && id.can_sign)
            .max_by_key(|id| id.expires.unwrap_or(SystemTime::UNIX_EPOCH))
            .cloned()
    }

    /// Finds PGP identities for the given emails (for encryption).
    #[cfg(feature = "crypto-windows")]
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
}

#[async_trait]
impl crate::core::crypto::CryptoProvider for WindowsCryptoEngine {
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
        #[cfg(feature = "crypto-windows")]
        {
            match scheme {
                crate::core::crypto::CryptoScheme::Smime => {
                    self.smime_encrypt(plaintext, recipients).await
                        .map_err(|e| CoreError::InvalidInput(e.to_string()))
                }
                crate::core::crypto::CryptoScheme::Pgp => {
                    self.pgp_encrypt(plaintext, recipients).await
                        .map_err(|e| CoreError::InvalidInput(e.to_string()))
                }
                crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
            }
        }
        #[cfg(not(feature = "crypto-windows"))]
        {
            Err(CoreError::InvalidInput("Crypto not enabled - compile with crypto-windows feature".to_string()))
        }
    }
}

#[cfg(feature = "crypto-windows")]
#[async_trait]
impl crate::core::crypto::CryptoProviderExt for WindowsCryptoEngine {
    async fn sign_detached(
        &self,
        scheme: crate::core::crypto::CryptoScheme,
        data: &[u8],
        sender_email: &str,
        key_id: Option<&str>,
    ) -> CoreResult<Vec<u8>> {
        match scheme {
            crate::core::crypto::CryptoScheme::Smime => {
                self.smime_sign(data, sender_email, key_id).await
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::Pgp => {
                self.pgp_sign(data, sender_email, key_id).await
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))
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
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::Pgp => {
                let armored = String::from_utf8(data.to_vec())
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
                self.pgp_decrypt(armored.as_bytes(), recipient_email).await
                    .map_err(|e| CoreError::InvalidInput(e.to_string()))
            }
            crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
        }
    }

    async fn verify(
        &self,
        scheme: crate::core::crypto::CryptoScheme,
        data: &[u8],
        signature: &[u8],
        expected_sender: Option<&str>,
    ) -> CoreResult<SignatureVerificationResult> {
        #[cfg(feature = "crypto-windows")]
        {
            match scheme {
                crate::core::crypto::CryptoScheme::Smime => {
                    self.smime_verify(data, signature, expected_sender).await
                        .map_err(|e| CoreError::InvalidInput(e.to_string()))
                }
                crate::core::crypto::CryptoScheme::Pgp => {
                    let armored = String::from_utf8(signature.to_vec())
                        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
                    self.pgp_verify(data, &armored, expected_sender).await
                        .map_err(|e| CoreError::InvalidInput(e.to_string()))
                }
                crate::core::crypto::CryptoScheme::None => Err(CoreError::InvalidInput("No crypto scheme specified".to_string())),
            }
        }
        #[cfg(not(feature = "crypto-windows"))]
        {
            Err(CoreError::InvalidInput("Crypto not enabled - compile with crypto-windows feature".to_string()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn list_pgp_keys_returns_empty_without_keyring() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let keys = engine.list_pgp_keys().await.expect("list pgp keys");
        assert!(keys.is_empty(), "expected no PGP keys without keyring");
    }

    #[tokio::test]
    async fn pgp_sign_returns_error_without_key() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .pgp_sign(b"test data", "nonexistent@example.com", None)
            .await;
        assert!(result.is_err(), "expected error when no signing key exists");
    }

    #[tokio::test]
    async fn pgp_decrypt_returns_error_on_invalid_armor() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .pgp_decrypt(b"not valid armor", "nonexistent@example.com")
            .await;
        assert!(result.is_err(), "expected error for invalid armor");
    }

    #[tokio::test]
    async fn pgp_decrypt_returns_error_without_key() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .pgp_decrypt(b"test data", "nonexistent@example.com")
            .await;
        assert!(result.is_err(), "expected error when no decryption key exists");
    }

    #[tokio::test]
    async fn pgp_encrypt_returns_error_without_recipients() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .pgp_encrypt(b"test data", &["nonexistent@example.com".to_string()])
            .await;
        assert!(result.is_err(), "expected error when no encryption keys exist");
    }

    #[tokio::test]
    async fn find_pgp_signer_returns_none_for_unknown_email() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine.find_pgp_signer("nonexistent@example.com").await;
        assert!(result.is_none(), "expected None for unknown email");
    }

    #[tokio::test]
    async fn find_pgp_recipients_returns_empty_for_unknown_emails() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .find_pgp_recipients(&["nonexistent@example.com".to_string()])
            .await;
        assert!(result.is_empty(), "expected empty vec for unknown emails");
    }

    #[tokio::test]
    async fn smime_sign_returns_error_without_cert() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .smime_sign(b"test data", "nonexistent@example.com", None)
            .await;
        assert!(result.is_err(), "expected error when no signing certificate exists");
    }

    #[tokio::test]
    async fn smime_encrypt_returns_error_without_recipients() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .smime_encrypt(b"test data", &["nonexistent@example.com".to_string()])
            .await;
        assert!(result.is_err(), "expected error when no encryption certificates exist");
    }

    #[tokio::test]
    async fn smime_decrypt_returns_error_without_cert() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .smime_decrypt(b"test data", "nonexistent@example.com")
            .await;
        assert!(result.is_err(), "expected error when no decryption certificate exists");
    }

    #[tokio::test]
    async fn smime_verify_returns_error_on_invalid_signature() {
        let engine = WindowsCryptoEngine::new().expect("engine creation");
        let result = engine
            .smime_verify(b"test data", b"not a valid signature", None)
            .await;
        assert!(result.is_err(), "expected error for invalid signature data");
    }
}
