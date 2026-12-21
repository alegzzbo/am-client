use thiserror::Error;

/// Core domain and persistence errors independent of Tauri transport types.
#[derive(Debug, Error)]
pub enum CoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),

    #[error("serialization error: {0}")]
    Serialization(#[from] serde_json::Error),

    #[error("async task join error: {0}")]
    TaskJoin(#[from] tokio::task::JoinError),

    #[error("entity not found: {0}")]
    NotFound(String),

    #[error("invalid input: {0}")]
    InvalidInput(String),

    #[error("migration error: {0}")]
    Migration(String),

    #[error("mime parse error: {0}")]
    MimeParse(String),

    #[error("imap error: {0}")]
    Imap(String),

    #[error("smtp error: {0}")]
    Smtp(String),

    #[error("Письмо отправлено. Не удалось подтвердить сохранение в «Отправленных» — {0}")]
    SentCopy(String),

    #[error("{0}")]
    DeliveryUnknown(String),

    #[error("tls error: {0}")]
    Tls(String),

    #[error("sync error: {0}")]
    Sync(String),

    #[error("credentials store error: {0}")]
    Credentials(String),

    #[error("Откройте настройки ящика {0} и войдите заново.")]
    SignInRequired(String),

    #[error("oauth error: {0}")]
    OAuth(String),

    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type CoreResult<T> = Result<T, CoreError>;
