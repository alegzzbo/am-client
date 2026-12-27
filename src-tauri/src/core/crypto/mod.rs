use async_trait::async_trait;
use serde::{Deserialize, Serialize};

use crate::core::db::models::MessageDetail;
use crate::core::error::{CoreError, CoreResult};

/// Cryptographic standard detected or applied on a message (SPEC.md §12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CryptoScheme {
    None,
    Pgp,
    Smime,
}

/// Cryptographic signature verification outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignatureState {
    NotSigned,
    Unverified,
    Valid,
    Invalid,
}

/// Structured cryptographic inspection summary displayed in the message reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageCryptoStatus {
    pub scheme: CryptoScheme,
    pub is_signed: bool,
    pub is_encrypted: bool,
    pub signature_state: SignatureState,
    pub summary: String,
}

impl Default for MessageCryptoStatus {
    fn default() -> Self {
        Self {
            scheme: CryptoScheme::None,
            is_signed: false,
            is_encrypted: false,
            signature_state: SignatureState::NotSigned,
            summary: String::new(),
        }
    }
}

/// Pluggable PGP / S/MIME provider interface (SPEC.md §12: architecture ready for GPG/Sequoia/OpenSSL backends).
#[async_trait]
pub trait CryptoProvider: Send + Sync {
    /// Inspects a cached message for PGP or S/MIME signatures and encrypted payloads.
    async fn inspect_message(&self, detail: &MessageDetail) -> CoreResult<MessageCryptoStatus>;

    /// Encrypts an outgoing payload for the given recipient emails (requires an active key backend).
    async fn encrypt_payload(
        &self,
        scheme: CryptoScheme,
        recipients: &[String],
        plaintext: &[u8],
    ) -> CoreResult<Vec<u8>>;
}

/// Built-in passive detector recognizing PGP (inline & PGP/MIME) and S/MIME (`p7s`/`p7m`) messages
/// without external native keyrings, ready to be swapped with a full Sequoia-PGP or OpenSSL provider.
#[derive(Debug, Default, Clone)]
pub struct PassiveCryptoProvider;

impl PassiveCryptoProvider {
    pub fn inspect_sync(detail: &MessageDetail) -> MessageCryptoStatus {
        let plain = detail
            .body
            .as_ref()
            .and_then(|b| b.text_plain.as_deref())
            .unwrap_or("");

        let has_pgp_sig_att = detail.attachments.iter().any(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            let name = a.filename.to_ascii_lowercase();
            ct == "application/pgp-signature" || name == "signature.asc" || name.ends_with(".sig")
        });
        let has_pgp_enc_att = detail.attachments.iter().any(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            let name = a.filename.to_ascii_lowercase();
            ct == "application/pgp-encrypted"
                || name.ends_with(".pgp")
                || name.ends_with(".gpg")
        });
        let has_inline_pgp_signed = plain.contains("-----BEGIN PGP SIGNED MESSAGE-----");
        let has_inline_pgp_enc = plain.contains("-----BEGIN PGP MESSAGE-----");

        if has_pgp_sig_att || has_pgp_enc_att || has_inline_pgp_signed || has_inline_pgp_enc {
            let is_signed = has_pgp_sig_att || has_inline_pgp_signed;
            let is_encrypted = has_pgp_enc_att || has_inline_pgp_enc;
            let summary = match (is_encrypted, is_signed) {
                (true, true) => "Обнаружены шифрование и подпись OpenPGP (требуется ключ для проверки)".to_owned(),
                (true, false) => "Зашифровано OpenPGP (PGP/MIME или inline PGP)".to_owned(),
                (false, true) => "Цифровая подпись OpenPGP (ключ отправителя не импортирован)".to_owned(),
                (false, false) => String::new(),
            };
            return MessageCryptoStatus {
                scheme: CryptoScheme::Pgp,
                is_signed,
                is_encrypted,
                signature_state: if is_signed {
                    SignatureState::Unverified
                } else {
                    SignatureState::NotSigned
                },
                summary,
            };
        }

        let has_smime_sig = detail.attachments.iter().any(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            let name = a.filename.to_ascii_lowercase();
            ct == "application/pkcs7-signature"
                || ct == "application/x-pkcs7-signature"
                || name.ends_with(".p7s")
        });
        let has_smime_enc = detail.attachments.iter().any(|a| {
            let ct = a.content_type.to_ascii_lowercase();
            let name = a.filename.to_ascii_lowercase();
            ct == "application/pkcs7-mime"
                || ct == "application/x-pkcs7-mime"
                || name.ends_with(".p7m")
        });

        if has_smime_sig || has_smime_enc {
            let summary = match (has_smime_enc, has_smime_sig) {
                (true, true) => "S/MIME шифрование и подпись (PKCS#7)".to_owned(),
                (true, false) => "Зашифровано S/MIME (PKCS#7 / .p7m)".to_owned(),
                (false, true) => "Подписано S/MIME (PKCS#7 / .p7s, требуется сертификат CA)".to_owned(),
                (false, false) => String::new(),
            };
            return MessageCryptoStatus {
                scheme: CryptoScheme::Smime,
                is_signed: has_smime_sig,
                is_encrypted: has_smime_enc,
                signature_state: if has_smime_sig {
                    SignatureState::Unverified
                } else {
                    SignatureState::NotSigned
                },
                summary,
            };
        }

        MessageCryptoStatus::default()
    }
}

#[async_trait]
impl CryptoProvider for PassiveCryptoProvider {
    async fn inspect_message(&self, detail: &MessageDetail) -> CoreResult<MessageCryptoStatus> {
        Ok(Self::inspect_sync(detail))
    }

    async fn encrypt_payload(
        &self,
        scheme: CryptoScheme,
        _recipients: &[String],
        _plaintext: &[u8],
    ) -> CoreResult<Vec<u8>> {
        Err(CoreError::InvalidInput(format!(
            "encryption backend for {scheme:?} is not configured; install a PGP/S/MIME key provider"
        )))
    }
}

/// Result of a signature verification operation (always available).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct SignatureVerificationResult {
    pub state: SignatureState,
    pub signer_email: Option<String>,
    pub signer_cert_thumbprint: Option<String>,
    pub error: Option<String>,
}

/// Extension trait for crypto providers that support signing/decryption.
///
/// Default implementations return "not supported" errors.
/// Providers that support these operations should override the methods.
#[async_trait]
pub trait CryptoProviderExt: CryptoProvider {
    async fn encrypt_for(
        &self, scheme: CryptoScheme, recipients: &[String], data: &[u8], _sender: &str,
        _certs: &std::collections::BTreeMap<String, String>,
    ) -> CoreResult<Vec<u8>> {
        self.encrypt_payload(scheme, recipients, data).await
    }

    async fn open_payload(
        &self, scheme: CryptoScheme, data: &[u8], recipient: &str,
        _sender: Option<&str>, _encrypted: bool,
    ) -> CoreResult<(Vec<u8>, Option<SignatureState>)> {
        Ok((self.decrypt(scheme, data, recipient).await?, None))
    }

    /// Creates a detached signature.
    async fn sign_detached(
        &self,
        scheme: CryptoScheme,
        _data: &[u8],
        _sender_email: &str,
        _key_id: Option<&str>,
    ) -> CoreResult<Vec<u8>> {
        Err(CoreError::InvalidInput(format!("signing not supported for scheme {:?} by this provider", scheme)))
    }

    /// Decrypts data.
    async fn decrypt(
        &self,
        scheme: CryptoScheme,
        _data: &[u8],
        _recipient_email: &str,
    ) -> CoreResult<Vec<u8>> {
        Err(CoreError::InvalidInput(format!("decryption not supported for scheme {:?} by this provider", scheme)))
    }

    /// Verifies a detached signature.
    async fn verify(
        &self,
        scheme: CryptoScheme,
        _data: &[u8],
        _signature: &[u8],
        _expected_sender: Option<&str>,
    ) -> CoreResult<SignatureVerificationResult> {
        Err(CoreError::InvalidInput(format!("verification not supported for scheme {:?} by this provider", scheme)))
    }
}

impl CryptoProviderExt for PassiveCryptoProvider {}

/// Active crypto engine with PGP/S/MIME support (enabled via `crypto-unix` or `crypto-windows` features).
#[cfg(feature = "crypto-unix")]
pub mod engine;

#[cfg(feature = "crypto-unix")]
pub use engine::{CryptoEngine, EngineConfig};

/// Optional file-based engine. The desktop application uses the system provider.
#[cfg(feature = "crypto-windows")]
pub mod engine_windows;

#[cfg(feature = "crypto-windows")]
pub use engine_windows::{WindowsCryptoEngine, Identity, PgpIdentity};

/// MIME wire format protection (sign/encrypt/verify/decrypt).
pub mod wire;

pub use wire::{ProtectionOptions, ProtectedEmail, SmimeOptions, PgpOptions, WireEngine, inspect_and_unprotect, UnprotectedEmail};

/// System certificate store and GnuPG used by the desktop application.
pub mod system;
