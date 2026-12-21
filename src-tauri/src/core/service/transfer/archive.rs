//! v1: authenticated magic/version, random salt, nonce, AES-GCM ciphertext and tag.
//! KDF parameters are fixed by version, never supplied by an untrusted file.
use std::num::NonZeroU32;

use base64::{engine::general_purpose::STANDARD, Engine};
use ring::{
    aead, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};
use serde::{de::DeserializeOwned, Serialize};
use zeroize::Zeroizing;

use crate::core::error::{CoreError, CoreResult};

const MAGIC: &[u8] = b"AM-Client-backup-v1";
const SALT_LEN: usize = 16;
const HEADER_LEN: usize = MAGIC.len() + SALT_LEN + aead::NONCE_LEN;
const MAX_SIZE: usize = 96 * 1024 * 1024;

fn invalid() -> CoreError {
    CoreError::InvalidInput("Неверный мастер-пароль или повреждённый архив AM Client.".into())
}

pub(super) fn validate_password(password: &str) -> CoreResult<()> {
    if password.trim().chars().count() < 12 {
        return Err(CoreError::InvalidInput(
            "Введите мастер-пароль длиной от 12 символов.".into(),
        ));
    }
    Ok(())
}

fn derive(password: &str, header: &[u8]) -> CoreResult<(aead::LessSafeKey, aead::Nonce)> {
    let (salt, nonce) = header[MAGIC.len()..].split_at(SALT_LEN);
    let mut key = Zeroizing::new([0u8; 32]);
    pbkdf2::derive(
        pbkdf2::PBKDF2_HMAC_SHA256,
        NonZeroU32::new(600_000).ok_or_else(invalid)?,
        salt,
        password.as_bytes(),
        &mut key[..],
    );
    let key = aead::UnboundKey::new(&aead::AES_256_GCM, &key[..]).map_err(|_| invalid())?;
    let nonce = aead::Nonce::try_assume_unique_for_key(nonce).map_err(|_| invalid())?;
    Ok((aead::LessSafeKey::new(key), nonce))
}

pub(super) fn seal(password: &str, payload: &impl Serialize) -> CoreResult<String> {
    validate_password(password)?;
    let mut header = [0u8; HEADER_LEN];
    header[..MAGIC.len()].copy_from_slice(MAGIC);
    SystemRandom::new()
        .fill(&mut header[MAGIC.len()..])
        .map_err(|_| CoreError::Credentials("Не удалось создать защищённый архив.".into()))?;
    let (key, nonce) = derive(password, &header)?;
    let mut body = Zeroizing::new(serde_json::to_vec(payload)?);
    let size = HEADER_LEN + body.len() + aead::AES_256_GCM.tag_len();
    if size.div_ceil(3) * 4 > MAX_SIZE {
        return Err(CoreError::InvalidInput(
            "Архив больше 96 МБ. Уменьшите число звуков.".into(),
        ));
    }
    key.seal_in_place_append_tag(nonce, aead::Aad::from(&header[..]), &mut *body)
        .map_err(|_| CoreError::Credentials("Не удалось зашифровать архив.".into()))?;
    let mut bytes = Vec::with_capacity(size);
    bytes.extend_from_slice(&header);
    bytes.extend_from_slice(&body);
    Ok(STANDARD.encode(bytes))
}

pub(super) fn open<T: DeserializeOwned>(password: &str, encoded: &str) -> CoreResult<T> {
    if encoded.len() > MAX_SIZE {
        return Err(invalid());
    }
    let mut bytes = Zeroizing::new(STANDARD.decode(encoded).map_err(|_| invalid())?);
    if !bytes.starts_with(MAGIC) || bytes.len() < HEADER_LEN + aead::AES_256_GCM.tag_len() {
        return Err(invalid());
    }
    let (header, body) = bytes.split_at_mut(HEADER_LEN);
    let (key, nonce) = derive(password, header)?;
    let plain = key
        .open_in_place(nonce, aead::Aad::from(&header[..]), body)
        .map_err(|_| invalid())?;
    serde_json::from_slice(plain).map_err(|_| invalid())
}
