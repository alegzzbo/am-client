//! Use the Windows certificate store and GnuPG without maintaining a private key store in the application.
use super::{
    CryptoProvider, CryptoProviderExt, CryptoScheme, MessageCryptoStatus, PassiveCryptoProvider,
    SignatureState, SignatureVerificationResult,
};
use crate::core::{
    db::models::MessageDetail,
    error::{CoreError, CoreResult},
};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::{io::AsyncWriteExt, process::Command};

pub struct SystemCrypto;

fn invalid(message: impl Into<String>) -> CoreError {
    CoreError::InvalidInput(message.into())
}

async fn run(mut cmd: Command, input: &[u8]) -> CoreResult<Output> {
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| invalid("Не удалось запустить GnuPG или Windows PowerShell. Проверьте установку и разрешения."))?;
    let mut pipe = child
        .stdin
        .take()
        .ok_or_else(|| invalid("Не открыт канал криптопровайдера"))?;
    let write = async move {
        pipe.write_all(input).await?;
        drop(pipe);
        Ok::<_, std::io::Error>(())
    };
    let (_, output) = tokio::time::timeout(Duration::from_secs(120), async {
        tokio::try_join!(write, child.wait_with_output())
    })
    .await
    .map_err(|_| invalid("Время ожидания криптопровайдера истекло"))??;
    Ok(output)
}

#[derive(Serialize, Deserialize)]
pub struct SmimeCertInfo {
    thumbprint: String,
    email: String,
    display_name: String,
    expiry: String,
    has_private_key: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CmsResult {
    error: Option<String>,
    keys: Vec<SmimeCertInfo>,
    data: Option<String>,
    state: Option<SignatureState>,
    key: Option<String>,
}

impl CmsResult {
    fn bytes(&self) -> CoreResult<Vec<u8>> {
        B64.decode(
            self.data
                .as_deref()
                .ok_or_else(|| invalid("Нет данных S/MIME"))?,
        )
        .map_err(|_| invalid("Ошибка декодирования S/MIME"))
    }
}

async fn cms(request: Value) -> CoreResult<CmsResult> {
    if !cfg!(windows) {
        return Err(invalid(
            "Системное хранилище S/MIME доступно только в Windows",
        ));
    }
    let path = std::env::var_os("SystemRoot")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| invalid("Нет каталога Windows"))?
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let script: Vec<u8> = include_str!("smime.ps1")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut cmd = Command::new(path);
    cmd.args(["-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(B64.encode(script));
    let input = zeroize::Zeroizing::new(B64.encode(serde_json::to_vec(&request)?));
    let output = run(cmd, input.as_bytes()).await?;
    let response: CmsResult = serde_json::from_slice(&output.stdout).map_err(|_| {
        invalid("Обработчик S/MIME недоступен. Проверьте политику Windows PowerShell.")
    })?;
    if let Some(err) = response.error {
        return Err(invalid(err));
    }
    Ok(response)
}

pub async fn list_smime() -> CoreResult<Vec<SmimeCertInfo>> {
    Ok(cms(json!({"op":"list","data":""})).await?.keys)
}

pub async fn import_smime(data: &[u8], password: &str) -> CoreResult<()> {
    cms(json!({"op":"import","data":B64.encode(data),"password":password})).await?;
    Ok(())
}

#[derive(Serialize, Clone, Default)]
pub struct PgpKeyInfo {
    fingerprint: String,
    email: String,
    display_name: String,
    expiry: String,
    can_sign: bool,
    can_encrypt: bool,
    has_secret_key: bool,
    #[serde(skip)]
    trusted: bool,
}

fn gpg() -> CoreResult<Command> {
    #[cfg(windows)]
    let path = ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|p| std::path::PathBuf::from(p).join(r"GnuPG\bin\gpg.exe"))
        .find(|p| p.is_file())
        .ok_or_else(|| invalid("Установите Gpg4win для работы с OpenPGP"))?;
    #[cfg(not(windows))]
    let path = "gpg";
    let mut cmd = Command::new(path);
    cmd.args([
        "--no-options",
        "--batch",
        "--no-tty",
        "--no-auto-key-retrieve",
        "--no-auto-key-locate",
        "--status-fd",
        "2",
        "--max-output",
        "104857600",
    ]);
    Ok(cmd)
}

async fn gpg_checked(args: &[&str], input: &[u8]) -> CoreResult<Vec<u8>> {
    let mut cmd = gpg()?;
    cmd.args(args);
    let output = run(cmd, input).await?;
    if !output.status.success() {
        return Err(invalid(
            "Ошибка OpenPGP. Проверьте ключ, доверие и доступ к закрытому ключу в Kleopatra.",
        ));
    }
    Ok(output.stdout)
}

fn parse_keys(data: &[u8]) -> Vec<PgpKeyInfo> {
    let mut keys = Vec::new();
    let mut key = PgpKeyInfo::default();
    let mut usable = false;
    for line in String::from_utf8_lossy(data).lines() {
        let fields: Vec<_> = line.split(':').collect();
        if fields.len() < 10 {
            continue;
        }
        let active = !matches!(fields[1], "r" | "e" | "d" | "i");
        match fields[0] {
            "pub" | "sec" => {
                let caps = fields.get(11).copied().unwrap_or_default();
                usable = active && !caps.contains('D');
                key = PgpKeyInfo {
                    expiry: fields[6]
                        .parse::<i64>()
                        .ok()
                        .and_then(|v| chrono::DateTime::from_timestamp(v, 0))
                        .map(|v| v.format("%Y-%m-%d").to_string())
                        .unwrap_or_else(|| "без срока".into()),
                    can_sign: caps.contains('S'),
                    can_encrypt: caps.contains('E'),
                    has_secret_key: fields[0] == "sec",
                    ..Default::default()
                };
            }
            "fpr" if key.fingerprint.is_empty() => key.fingerprint = fields[9].to_owned(),
            "uid" if usable && active && !key.fingerprint.is_empty() => {
                let uid = fields[9];
                let email = match uid.rsplit_once('<') {
                    Some((name, addr)) if !name.contains(['<', '>']) => {
                        addr.strip_suffix('>').unwrap_or_default()
                    }
                    None => uid,
                    _ => continue,
                };
                if email.parse::<lettre::Address>().is_err() {
                    continue;
                }
                keys.push(PgpKeyInfo {
                    email: email.into(),
                    display_name: uid.into(),
                    trusted: matches!(fields[1], "u" | "f"),
                    ..key.clone()
                });
            }
            _ => {}
        }
    }
    keys
}

pub async fn list_pgp() -> CoreResult<Vec<PgpKeyInfo>> {
    let mut keys = parse_keys(&gpg_checked(&["--with-colons", "--list-keys"], &[]).await?);
    let secret = parse_keys(&gpg_checked(&["--with-colons", "--list-secret-keys"], &[]).await?);
    for key in &mut keys {
        key.has_secret_key = secret.iter().any(|k| k.fingerprint == key.fingerprint);
        key.can_sign &= key.has_secret_key;
    }
    Ok(keys)
}

pub async fn import_pgp(data: &[u8]) -> CoreResult<()> {
    gpg_checked(&["--import"], data).await?;
    Ok(())
}

pub async fn export_pgp(id: &str) -> CoreResult<String> {
    if !list_pgp().await?.iter().any(|key| key.fingerprint == id) {
        return Err(invalid("Ключ не найден"));
    }
    let data = gpg_checked(&["--armor", "--export", id], &[]).await?;
    let text = String::from_utf8(data).map_err(|_| invalid("Неверный формат ключа"))?;
    if !text.starts_with("-----BEGIN PGP PUBLIC KEY BLOCK-----") {
        return Err(invalid("Не удалось экспортировать открытый ключ"));
    }
    Ok(text)
}

fn choose_key<'a>(
    keys: &'a [PgpKeyInfo],
    email: &str,
    sign: bool,
    id: Option<&str>,
) -> CoreResult<&'a str> {
    let mut candidates = keys.iter().filter(|k| {
        k.email.eq_ignore_ascii_case(email)
            && id.is_none_or(|v| k.fingerprint.eq_ignore_ascii_case(v))
            && if sign {
                k.can_sign
            } else {
                k.can_encrypt && k.trusted
            }
    });
    let key = candidates.next().ok_or_else(|| {
        invalid(format!(
            "Нет подходящего ключа OpenPGP для {email}. Проверьте срок и доверие в Kleopatra."
        ))
    })?;
    if candidates.any(|k| k.fingerprint != key.fingerprint) {
        return Err(invalid(format!(
            "Несколько подходящих ключей OpenPGP для {email}"
        )));
    }
    Ok(&key.fingerprint)
}

async fn pgp_state(output: &Output, sender: Option<&str>) -> CoreResult<Option<SignatureState>> {
    let log = String::from_utf8_lossy(&output.stderr);
    let status: Vec<_> = log
        .lines()
        .filter_map(|s| s.strip_prefix("[GNUPG:] "))
        .collect();
    if status.iter().any(|s| s.starts_with("BADSIG ")) {
        return Ok(Some(SignatureState::Invalid));
    }
    let Some(valid) = status.iter().find_map(|s| s.strip_prefix("VALIDSIG ")) else {
        return Ok(status
            .iter()
            .any(|s| s.starts_with("NEWSIG") || s.starts_with("ERRSIG "))
            .then_some(SignatureState::Unverified));
    };
    let fields: Vec<_> = valid.split_whitespace().collect();
    if !output.status.success()
        || status.iter().filter(|s| s.starts_with("NEWSIG")).count() != 1
        || status.iter().any(|s| {
            s.starts_with("REVKEYSIG ") || s.starts_with("EXPKEYSIG ") || s.starts_with("EXPSIG ")
        })
        || !matches!(fields.get(7).copied(), Some("8" | "9" | "10"))
    {
        return Ok(Some(SignatureState::Unverified));
    }
    let id = fields
        .get(9)
        .or_else(|| fields.first())
        .copied()
        .unwrap_or_default();
    if !status
        .iter()
        .any(|s| s.starts_with("TRUST_FULLY") || s.starts_with("TRUST_ULTIMATE"))
    {
        return Ok(Some(SignatureState::Unverified));
    }
    let trusted = list_pgp().await?.iter().any(|k| {
        k.trusted && k.fingerprint == id && sender.is_some_and(|s| k.email.eq_ignore_ascii_case(s))
    });
    Ok(Some(if trusted {
        SignatureState::Valid
    } else {
        SignatureState::Unverified
    }))
}

#[async_trait]
impl CryptoProvider for SystemCrypto {
    async fn inspect_message(&self, detail: &MessageDetail) -> CoreResult<MessageCryptoStatus> {
        Ok(PassiveCryptoProvider::inspect_sync(detail))
    }

    async fn encrypt_payload(
        &self,
        scheme: CryptoScheme,
        recipients: &[String],
        data: &[u8],
    ) -> CoreResult<Vec<u8>> {
        self.encrypt_for(scheme, recipients, data, "", &BTreeMap::new())
            .await
    }
}

#[async_trait]
impl CryptoProviderExt for SystemCrypto {
    async fn encrypt_for(
        &self,
        scheme: CryptoScheme,
        recipients: &[String],
        data: &[u8],
        sender: &str,
        certs: &BTreeMap<String, String>,
    ) -> CoreResult<Vec<u8>> {
        if recipients.is_empty() {
            return Err(invalid("Не указаны адресаты"));
        }
        match scheme {
            CryptoScheme::Smime => {
                let request = json!({
                    "op": "encrypt", "data": B64.encode(data), "sender": sender,
                    "recipients": recipients, "certs": certs
                });
                cms(request).await?.bytes()
            }
            CryptoScheme::Pgp => {
                let keys = list_pgp().await?;
                let mut args = vec!["--armor", "--encrypt"];
                for email in recipients {
                    let id = choose_key(&keys, email, false, None)?;
                    if email.eq_ignore_ascii_case(sender)
                        && !keys.iter().any(|k| k.fingerprint == id && k.has_secret_key)
                    {
                        return Err(invalid(
                            "Нужен закрытый ключ OpenPGP для чтения отправленной копии",
                        ));
                    }
                    args.extend(["--recipient", id]);
                }
                gpg_checked(&args, data).await
            }
            CryptoScheme::None => Err(invalid("Нет схемы шифрования")),
        }
    }

    async fn sign_detached(
        &self,
        scheme: CryptoScheme,
        data: &[u8],
        sender: &str,
        id: Option<&str>,
    ) -> CoreResult<Vec<u8>> {
        match scheme {
            CryptoScheme::Smime => {
                cms(json!({"op":"sign","data":B64.encode(data),"sender":sender,"key":id}))
                    .await?
                    .bytes()
            }
            CryptoScheme::Pgp => {
                let keys = list_pgp().await?;
                let key = choose_key(&keys, sender, true, id)?;
                gpg_checked(
                    &[
                        "--armor",
                        "--digest-algo",
                        "SHA256",
                        "--local-user",
                        key,
                        "--detach-sign",
                    ],
                    data,
                )
                .await
            }
            CryptoScheme::None => Err(invalid("Нет схемы подписи")),
        }
    }

    async fn verify(
        &self,
        scheme: CryptoScheme,
        data: &[u8],
        signature: &[u8],
        sender: Option<&str>,
    ) -> CoreResult<SignatureVerificationResult> {
        let (state, key) = match scheme {
            CryptoScheme::Smime => {
                let result = cms(json!({"op":"verify","data":B64.encode(data),"signature":B64.encode(signature),"sender":sender})).await?;
                (
                    result.state.unwrap_or(SignatureState::Unverified),
                    result.key,
                )
            }
            CryptoScheme::Pgp => {
                // Only the detached signature is written to a temporary file.
                let sig = tempfile::NamedTempFile::new()?;
                tokio::fs::write(sig.path(), signature).await?;
                let mut cmd = gpg()?;
                cmd.arg("--verify").arg(sig.path()).arg("-");
                let output = run(cmd, data).await?;
                (
                    pgp_state(&output, sender)
                        .await?
                        .unwrap_or(SignatureState::Unverified),
                    None,
                )
            }
            CryptoScheme::None => return Err(invalid("Нет схемы подписи")),
        };
        Ok(SignatureVerificationResult {
            state,
            signer_email: sender
                .filter(|_| state == SignatureState::Valid)
                .map(str::to_string),
            signer_cert_thumbprint: key,
            error: None,
        })
    }

    async fn decrypt(
        &self,
        scheme: CryptoScheme,
        data: &[u8],
        recipient: &str,
    ) -> CoreResult<Vec<u8>> {
        Ok(self
            .open_payload(scheme, data, recipient, None, true)
            .await?
            .0)
    }

    async fn open_payload(
        &self,
        scheme: CryptoScheme,
        data: &[u8],
        _recipient: &str,
        sender: Option<&str>,
        encrypted: bool,
    ) -> CoreResult<(Vec<u8>, Option<SignatureState>)> {
        match scheme {
            CryptoScheme::Smime => {
                let result = cms(json!({
                    "op":"open", "data":B64.encode(data), "sender":sender,
                    "allow_decrypt":encrypted
                }))
                .await?;
                Ok((result.bytes()?, result.state))
            }
            CryptoScheme::Pgp => {
                let clear = data.starts_with(b"-----BEGIN PGP SIGNED MESSAGE-----");
                if !encrypted && !clear {
                    return Err(invalid("Не найдена открытая подпись OpenPGP"));
                }
                let mut cmd = gpg()?;
                cmd.arg("--decrypt");
                let output = run(cmd, data).await?;
                let log = String::from_utf8_lossy(&output.stderr);
                let ok = log.lines().any(|line| line == "[GNUPG:] DECRYPTION_OKAY");
                if (!ok && !clear)
                    || log.contains("[GNUPG:] BADMDC")
                    || log.contains("[GNUPG:] DECRYPTION_FAILED")
                    || log.contains("[GNUPG:] FAILURE ")
                {
                    return Err(invalid("Не удалось открыть OpenPGP. Проверьте целостность письма и наличие закрытого ключа."));
                }
                let state = pgp_state(&output, sender).await?;
                if clear && state.is_none() {
                    return Err(invalid("Не найдена подпись OpenPGP"));
                }
                Ok((output.stdout, state))
            }
            CryptoScheme::None => Err(invalid("Нет схемы шифрования")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipient_must_have_a_unique_trusted_active_key_bound_to_the_address() {
        let data = b"pub:u:2048:1:A:1::::::scESC:\nfpr:::::::::A:\nuid:f::::::::User <user@example.org>:\nuid:q::::::::Alias <alias@example.org>:\npub:r:2048:1:B:1::::::scESC:\nfpr:::::::::B:\nuid:f::::::::User <user@example.org>:\n";
        let mut keys = parse_keys(data);
        assert_eq!(
            choose_key(&keys, "USER@example.org", false, None).unwrap(),
            "A"
        );
        assert!(choose_key(&keys, "alias@example.org", false, None).is_err());
        assert!(choose_key(&keys, "user@example.org", false, Some("B")).is_err());
        keys.push(PgpKeyInfo {
            fingerprint: "C".into(),
            ..keys[0].clone()
        });
        assert!(choose_key(&keys, "user@example.org", false, None).is_err());
    }
}
