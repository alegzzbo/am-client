use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::core::error::{CoreError, CoreResult};

/// Default OS keyring service identifier for AM Client.
pub const KEYRING_SERVICE_NAME: &str = "com.amclient.desktop";

/// Builds the deterministic credential lookup key stored in `accounts.credential_ref`.
pub fn credential_key(account_id: &str) -> String {
    format!("account:{account_id}")
}

/// Builds the deterministic keyring lookup key for a saved OAuth2 app's optional client secret.
pub fn oauth_app_secret_key(provider_id: &str) -> String {
    format!("oauth_app_secret:{provider_id}")
}

/// Thread-safe abstraction over OS credential storage (`keyring`) and in-memory test doubles.
pub trait SecretStore: Send + Sync {
    fn set_secret(&self, key: &str, secret: &str) -> CoreResult<()>;
    fn get_secret(&self, key: &str) -> CoreResult<Option<String>>;
    fn delete_secret(&self, key: &str) -> CoreResult<()>;
}

/// Async wrappers running blocking OS keyring calls on Tokio's blocking thread pool.
pub async fn set_secret_async(
    store: Arc<dyn SecretStore>,
    key: String,
    secret: String,
) -> CoreResult<()> {
    tokio::task::spawn_blocking(move || store.set_secret(&key, &secret)).await?
}

pub async fn get_secret_async(
    store: Arc<dyn SecretStore>,
    key: String,
) -> CoreResult<Option<String>> {
    tokio::task::spawn_blocking(move || store.get_secret(&key)).await?
}

pub async fn delete_secret_async(store: Arc<dyn SecretStore>, key: String) -> CoreResult<()> {
    tokio::task::spawn_blocking(move || store.delete_secret(&key)).await?
}

/// OS-native keyring storage backed by `keyring` (Windows Credential Manager, macOS Keychain, Secret Service).
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new(KEYRING_SERVICE_NAME)
    }
}

impl KeyringSecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, key: &str) -> CoreResult<keyring::Entry> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "credential key cannot be empty".into(),
            ));
        }
        keyring::Entry::new(&self.service, trimmed)
            .map_err(|err| CoreError::Credentials(format!("failed to open keyring entry: {err}")))
    }
}

impl SecretStore for KeyringSecretStore {
    fn set_secret(&self, key: &str, secret: &str) -> CoreResult<()> {
        if secret.is_empty() {
            return Err(CoreError::InvalidInput("secret cannot be empty".into()));
        }
        let entry = self.entry(key)?;
        entry
            .set_password(secret)
            .map_err(|err| CoreError::Credentials(format!("failed to store credential: {err}")))
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<String>> {
        let entry = self.entry(key)?;
        match entry.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(err) => Err(CoreError::Credentials(format!(
                "failed to retrieve credential: {err}"
            ))),
        }
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        let entry = self.entry(key)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(CoreError::Credentials(format!(
                "failed to delete credential: {err}"
            ))),
        }
    }
}

/// Isolated in-memory secret store for deterministic unit tests without mutating OS credentials.
#[derive(Debug, Default)]
pub struct InMemorySecretStore {
    entries: Mutex<HashMap<String, String>>,
}

impl InMemorySecretStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for InMemorySecretStore {
    fn set_secret(&self, key: &str, secret: &str) -> CoreResult<()> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "credential key cannot be empty".into(),
            ));
        }
        if secret.is_empty() {
            return Err(CoreError::InvalidInput("secret cannot be empty".into()));
        }
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| CoreError::Credentials("secret store mutex poisoned".into()))?;
        guard.insert(trimmed.to_owned(), secret.to_owned());
        Ok(())
    }

    fn get_secret(&self, key: &str) -> CoreResult<Option<String>> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "credential key cannot be empty".into(),
            ));
        }
        let guard = self
            .entries
            .lock()
            .map_err(|_| CoreError::Credentials("secret store mutex poisoned".into()))?;
        Ok(guard.get(trimmed).cloned())
    }

    fn delete_secret(&self, key: &str) -> CoreResult<()> {
        let trimmed = key.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "credential key cannot be empty".into(),
            ));
        }
        let mut guard = self
            .entries
            .lock()
            .map_err(|_| CoreError::Credentials("secret store mutex poisoned".into()))?;
        guard.remove(trimmed);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        InMemorySecretStore, SecretStore, credential_key, delete_secret_async, get_secret_async,
        set_secret_async,
    };
    use crate::core::error::CoreError;

    #[test]
    fn in_memory_secret_store_crud_and_validation() {
        let store = InMemorySecretStore::new();
        let key = credential_key("acc-1");
        assert_eq!(key, "account:acc-1");

        assert_eq!(store.get_secret(&key).expect("get missing"), None);
        assert!(matches!(
            store.set_secret("", "pass"),
            Err(CoreError::InvalidInput(_))
        ));
        assert!(matches!(
            store.set_secret(&key, ""),
            Err(CoreError::InvalidInput(_))
        ));

        store.set_secret(&key, "s3cr3t").expect("set");
        assert_eq!(
            store.get_secret(&key).expect("get"),
            Some("s3cr3t".to_owned())
        );

        store.set_secret(&key, "rotated").expect("overwrite");
        assert_eq!(
            store.get_secret(&key).expect("get rotated"),
            Some("rotated".to_owned())
        );

        store.delete_secret(&key).expect("delete");
        assert_eq!(store.get_secret(&key).expect("after delete"), None);
        // Deleting again must remain idempotent.
        store.delete_secret(&key).expect("idempotent delete");
    }

    #[tokio::test]
    async fn async_secret_wrappers_work() {
        let store: Arc<dyn SecretStore> = Arc::new(InMemorySecretStore::new());
        let key = credential_key("acc-async");
        set_secret_async(Arc::clone(&store), key.clone(), "tok-123".to_owned())
            .await
            .expect("set async");
        let fetched = get_secret_async(Arc::clone(&store), key.clone())
            .await
            .expect("get async");
        assert_eq!(fetched.as_deref(), Some("tok-123"));
        delete_secret_async(Arc::clone(&store), key.clone())
            .await
            .expect("delete async");
        assert_eq!(
            get_secret_async(store, key).await.expect("after delete"),
            None
        );
    }
}
