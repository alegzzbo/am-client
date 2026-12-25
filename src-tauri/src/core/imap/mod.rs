use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::NameAttribute;
use async_imap::types::Flag;
use async_imap::{Authenticator, Client, Session};
use async_trait::async_trait;
use base64::{alphabet, engine::general_purpose, Engine as _};
use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tracing::{debug, warn};

use crate::core::db::models::FolderType;
use crate::core::error::{CoreError, CoreResult};

/// Custom IMAP keyword used to persist pinned messages when the server supports custom keywords.
pub const IMAP_PINNED_KEYWORD: &str = "$Pinned";

/// Transport encryption mode for IMAP connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImapSecurity {
    /// Implicit TLS (typically port 993).
    Tls,
    /// Plaintext TCP upgraded via `STARTTLS` (typically port 143).
    StartTls,
    /// Unencrypted TCP (intended only for loopback/local test servers).
    Plain,
}

/// Authentication credentials for an IMAP session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImapAuth {
    Password {
        username: String,
        password: String,
    },
    OAuth2 {
        username: String,
        access_token: String,
    },
}

/// Connection configuration for [`AsyncImapClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImapConfig {
    pub host: String,
    pub port: u16,
    pub security: ImapSecurity,
    pub auth: ImapAuth,
    pub connect_timeout_secs: u64,
}

impl ImapConfig {
    pub fn with_password(
        host: impl Into<String>,
        port: u16,
        security: ImapSecurity,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            security,
            auth: ImapAuth::Password {
                username: username.into(),
                password: password.into(),
            },
            connect_timeout_secs: 30,
        }
    }

    pub fn with_oauth2(
        host: impl Into<String>,
        port: u16,
        security: ImapSecurity,
        username: impl Into<String>,
        access_token: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            security,
            auth: ImapAuth::OAuth2 {
                username: username.into(),
                access_token: access_token.into(),
            },
            connect_timeout_secs: 30,
        }
    }
}

/// Remote IMAP mailbox metadata discovered via `LIST`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteFolder {
    pub name: String,
    pub remote_name: String,
    pub folder_type: FolderType,
    pub delimiter: Option<String>,
    pub selectable: bool,
    #[serde(default)]
    pub has_special_use: bool,
}

/// Selected IMAP mailbox state returned by `SELECT`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailboxState {
    pub uid_validity: Option<u32>,
    pub exists: u32,
    pub uid_next: Option<u32>,
}

/// Fetched IMAP message payload and flags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteMessage {
    pub uid: u32,
    pub is_read: bool,
    pub is_flagged: bool,
    pub is_pinned: bool,
    pub internal_date_ts: Option<i64>,
    pub raw_size: i64,
    pub raw_rfc822: Vec<u8>,
}

/// Result of waiting for a single IMAP IDLE cycle (RFC 2177).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleOutcome {
    /// Server pushed unilateral mailbox data (e.g., new `EXISTS` count).
    NewData,
    /// RFC 2177 keepalive timeout elapsed cleanly; caller should re-issue IDLE.
    Timeout,
    /// Shutdown signal interrupted IDLE gracefully.
    Interrupted,
    /// Server does not advertise `IDLE` capability; caller should use polling fallback.
    Unsupported,
}

/// Async IMAP client abstraction enabling unit and integration testing without external servers.
#[async_trait]
pub trait ImapClient: Send {
    async fn test_connection(&mut self) -> CoreResult<()>;
    async fn list_folders(&mut self) -> CoreResult<Vec<RemoteFolder>>;
    async fn select_folder(&mut self, remote_name: &str) -> CoreResult<MailboxState>;
    /// Fetch only server Seen flags, without downloading bodies or changing status.
    async fn read_flags(&mut self, _remote_name: &str, _uids: &[u32]) -> CoreResult<Vec<(u32, bool)>> {
        Ok(Vec::new())
    }
    async fn list_uids_after(
        &mut self,
        remote_name: &str,
        after_uid: u32,
        limit: usize,
    ) -> CoreResult<Vec<u32>>;
    async fn fetch_messages(
        &mut self,
        remote_name: &str,
        uids: &[u32],
    ) -> CoreResult<Vec<RemoteMessage>>;
    async fn set_flags(
        &mut self,
        remote_name: &str,
        uid: u32,
        seen: Option<bool>,
        flagged: Option<bool>,
        pinned: Option<bool>,
    ) -> CoreResult<()>;
    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> CoreResult<()>;
    async fn copy_message(
        &mut self,
        _from_folder: &str,
        _uid: u32,
        _to_folder: &str,
    ) -> CoreResult<()> {
        Ok(())
    }
    async fn delete_message(&mut self, remote_name: &str, uid: u32) -> CoreResult<()>;
    async fn append_message(
        &mut self,
        remote_name: &str,
        flags: Option<&str>,
        raw_rfc822: &[u8],
    ) -> CoreResult<()>;
    async fn logout(&mut self) -> CoreResult<()>;
}

/// Unified Tokio stream supporting both TLS-wrapped and plain TCP IMAP transports.
#[derive(Debug)]
pub enum ImapStream {
    Tls(Box<TlsStream<TcpStream>>),
    Plain(TcpStream),
}

impl AsyncRead for ImapStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for ImapStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match &mut *self {
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

/// Builds the raw SASL `XOAUTH2` response string: `user=<email>\x01auth=Bearer <token>\x01\x01`.
pub fn build_xoauth2_string(username: &str, access_token: &str) -> String {
    format!("user={username}\x01auth=Bearer {access_token}\x01\x01")
}

/// Returns Base64-encoded SASL `XOAUTH2` payload suitable for IMAP/SMTP `AUTHENTICATE XOAUTH2`.
pub fn build_xoauth2_sasl_b64(username: &str, access_token: &str) -> String {
    crate::core::oauth::base64_encode(build_xoauth2_string(username, access_token).as_bytes())
}

struct XOAuth2Authenticator {
    payload: Vec<u8>,
    sent: bool,
}

impl XOAuth2Authenticator {
    fn new(username: &str, access_token: &str) -> Self {
        Self {
            payload: build_xoauth2_string(username, access_token).into_bytes(),
            sent: false,
        }
    }
}

impl Authenticator for XOAuth2Authenticator {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        if self.sent {
            // Returning empty bytes terminates Gmail/Outlook SASL error challenges cleanly.
            Vec::new()
        } else {
            self.sent = true;
            self.payload.clone()
        }
    }
}

/// Real async IMAP client powered by `async-imap` and `tokio-rustls`.
pub struct AsyncImapClient {
    session: Option<Session<ImapStream>>,
    supports_move: bool,
    supports_uidplus: bool,
    supports_idle: bool,
}

impl AsyncImapClient {
    fn session_mut(&mut self) -> CoreResult<&mut Session<ImapStream>> {
        self.session
            .as_mut()
            .ok_or_else(|| CoreError::Imap("IMAP session is no longer active".into()))
    }

    pub fn supports_idle(&self) -> bool {
        self.supports_idle
    }

    /// Connects and authenticates against an IMAP server using the supplied [`ImapConfig`].
    pub async fn connect(config: &ImapConfig) -> CoreResult<Self> {
        timeout(
            Duration::from_secs(config.connect_timeout_secs.max(1)),
            Self::connect_and_login(config),
        ).await.map_err(|_| CoreError::Imap("Истекло время подключения и входа на сервер".into()))?
    }

    async fn connect_and_login(config: &ImapConfig) -> CoreResult<Self> {
        let host = config.host.trim();
        if host.is_empty() {
            return Err(CoreError::InvalidInput("imap host cannot be empty".into()));
        }

        let connect_dur = Duration::from_secs(config.connect_timeout_secs.max(1));
        let tcp = timeout(connect_dur, TcpStream::connect((host, config.port)))
            .await
            .map_err(|_| {
                CoreError::Imap(format!(
                    "connection to {host}:{} timed out after {}s",
                    config.port,
                    connect_dur.as_secs()
                ))
            })??;

        let client: Client<ImapStream> = match config.security {
            ImapSecurity::Tls => {
                let connector = build_tls_connector()?;
                let server_name = ServerName::try_from(host.to_owned())
                    .map_err(|err| CoreError::Tls(format!("invalid TLS server name {host}: {err}")))?;
                let tls_stream = timeout(connect_dur, connector.connect(server_name, tcp))
                    .await
                    .map_err(|_| CoreError::Tls(format!("TLS handshake with {host} timed out")))?
                    .map_err(|err| CoreError::Tls(format!("TLS handshake failed: {err}")))?;

                let mut client = Client::new(ImapStream::Tls(Box::new(tls_stream)));
                read_greeting(&mut client).await?;
                client
            }
            ImapSecurity::StartTls => {
                let mut plain_client = Client::new(tcp);
                read_greeting(&mut plain_client).await?;
                plain_client
                    .run_command_and_check_ok("STARTTLS", None)
                    .await
                    .map_err(|err| CoreError::Imap(format!("STARTTLS failed: {err}")))?;
                let tcp = plain_client.into_inner();

                let connector = build_tls_connector()?;
                let server_name = ServerName::try_from(host.to_owned())
                    .map_err(|err| CoreError::Tls(format!("invalid TLS server name {host}: {err}")))?;
                let tls_stream = timeout(connect_dur, connector.connect(server_name, tcp))
                    .await
                    .map_err(|_| {
                        CoreError::Tls(format!("STARTTLS handshake with {host} timed out"))
                    })?
                    .map_err(|err| CoreError::Tls(format!("STARTTLS handshake failed: {err}")))?;

                // RFC 3501: no server greeting is sent after STARTTLS upgrade.
                Client::new(ImapStream::Tls(Box::new(tls_stream)))
            }
            ImapSecurity::Plain => {
                let mut client = Client::new(ImapStream::Plain(tcp));
                read_greeting(&mut client).await?;
                client
            }
        };

        let mut session = match &config.auth {
            ImapAuth::Password { username, password } => client
                .login(username, password)
                .await
                .map_err(|(err, _)| CoreError::Imap(format!("IMAP login failed: {err}")))?,
            ImapAuth::OAuth2 {
                username,
                access_token,
            } => client
                .authenticate("XOAUTH2", XOAuth2Authenticator::new(username, access_token))
                .await
                .map_err(|(err, _)| {
                    CoreError::Imap(format!("IMAP XOAUTH2 authentication failed: {err}"))
                })?,
        };

        let (supports_move, supports_idle, supports_uidplus) = match session.capabilities().await {
            Ok(caps) => (caps.has_str("MOVE"), caps.has_str("IDLE"), caps.has_str("UIDPLUS")),
            Err(err) => {
                warn!("failed to query IMAP capabilities: {err}");
                (false, false, false)
            }
        };
        debug!(
            host,
            port = config.port,
            supports_move,
            supports_idle,
            "connected to IMAP server"
        );

        Ok(Self {
            session: Some(session),
            supports_uidplus,
            supports_move,
            supports_idle,
        })
    }

    /// Enters RFC 2177 `IDLE` on `folder` until server pushes mailbox changes, `idle_timeout`
    /// elapses, or `shutdown` flips to `true`.
    pub async fn idle_once(
        &mut self,
        folder: &str,
        idle_timeout: Duration,
        shutdown: &mut watch::Receiver<bool>,
    ) -> CoreResult<IdleOutcome> {
        if !self.supports_idle {
            return Ok(IdleOutcome::Unsupported);
        }
        if *shutdown.borrow() {
            return Ok(IdleOutcome::Interrupted);
        }

        self.select_folder(folder).await?;
        let session = self
            .session
            .take()
            .ok_or_else(|| CoreError::Imap("IMAP session is no longer active".into()))?;

        let mut handle = session.idle();
        handle
            .init()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP IDLE init failed: {err}")))?;

        let outcome = {
            let (wait_fut, stop_source) = handle.wait_with_timeout(idle_timeout);
            tokio::pin!(wait_fut);

            tokio::select! {
                res = &mut wait_fut => {
                    match res {
                        Ok(IdleResponse::NewData(_)) => IdleOutcome::NewData,
                        Ok(IdleResponse::Timeout) => IdleOutcome::Timeout,
                        Ok(IdleResponse::ManualInterrupt) => IdleOutcome::Interrupted,
                        Err(err) => return Err(CoreError::Imap(format!("IMAP IDLE wait error: {err}"))),
                    }
                }
                _ = shutdown.changed() => {
                    drop(stop_source);
                    let _ = wait_fut.await;
                    IdleOutcome::Interrupted
                }
            }
        };

        let restored = handle
            .done()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP IDLE DONE failed: {err}")))?;
        self.session = Some(restored);
        Ok(outcome)
    }

    async fn store_flag(&mut self, uid: u32, add: bool, flag: &str) -> CoreResult<()> {
        let op = if add { "+FLAGS.SILENT" } else { "-FLAGS.SILENT" };
        let query = format!("{op} ({flag})");
        let stream = self
            .session_mut()?
            .uid_store(uid.to_string(), &query)
            .await
            .map_err(|err| CoreError::Imap(format!("UID STORE {uid} {query} failed: {err}")))?;
        let _: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|err| CoreError::Imap(format!("UID STORE stream error: {err}")))?;
        Ok(())
    }
}

#[async_trait]
impl ImapClient for AsyncImapClient {
    async fn test_connection(&mut self) -> CoreResult<()> {
        self.session_mut()?
            .noop()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP NOOP failed: {err}")))
    }

    async fn list_folders(&mut self) -> CoreResult<Vec<RemoteFolder>> {
        let stream = self
            .session_mut()?
            .list(Some(""), Some("*"))
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP LIST failed: {err}")))?;
        let names: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP LIST stream error: {err}")))?;

        let mut folders = Vec::with_capacity(names.len());
        for item in names {
            let remote_name = item.name().to_owned();
            let delimiter = item.delimiter().map(str::to_owned);
            let selectable = !item
                .attributes()
                .iter()
                .any(|attr| matches!(attr, NameAttribute::NoSelect));
            let folder_type = classify_folder(item.attributes(), &remote_name);
            let has_special_use = has_special_use_attribute(item.attributes());
            let name = display_folder_name(&remote_name, delimiter.as_deref());
            folders.push(RemoteFolder {
                name,
                remote_name,
                folder_type,
                delimiter,
                selectable,
                has_special_use,
            });
        }
        Ok(folders)
    }

    async fn select_folder(&mut self, remote_name: &str) -> CoreResult<MailboxState> {
        let mb = self
            .session_mut()?
            .select(remote_name)
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP SELECT {remote_name} failed: {err}")))?;
        Ok(MailboxState {
            uid_validity: mb.uid_validity,
            exists: mb.exists,
            uid_next: mb.uid_next,
        })
    }

    async fn list_uids_after(
        &mut self,
        remote_name: &str,
        after_uid: u32,
        limit: usize,
    ) -> CoreResult<Vec<u32>> {
        let mb = self.select_folder(remote_name).await?;
        if mb.exists == 0 {
            return Ok(Vec::new());
        }

        let start_uid = after_uid.saturating_add(1);
        let query = if after_uid == 0 {
            "UNDELETED".to_owned()
        } else {
            format!("UNDELETED UID {start_uid}:*")
        };

        let found = self
            .session_mut()?
            .uid_search(&query)
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP UID SEARCH {query} failed: {err}")))?;

        let mut uids: Vec<u32> = found
            .into_iter()
            .filter(|&uid| uid > after_uid)
            .collect();
        uids.sort_unstable();

        if limit > 0 && uids.len() > limit {
            if after_uid == 0 {
                // Open a new mailbox at the most recent messages.
                uids = uids.split_off(uids.len() - limit);
            } else {
                // Incremental sync advances the cursor to the highest fetched UID.
                // Fetch the oldest unseen batch first so the next run cannot skip a gap.
                uids.truncate(limit);
            }
        }
        Ok(uids)
    }

    async fn read_flags(&mut self, remote_name: &str, uids: &[u32]) -> CoreResult<Vec<(u32, bool)>> {
        self.select_folder(remote_name).await?;
        let mut flags = Vec::with_capacity(uids.len());
        for batch in uids.chunks(500) {
            let mut rows = self.session_mut()?
                .uid_fetch(format_uid_set(batch), "(UID FLAGS)").await
                .map_err(|e| CoreError::Imap(format!("UID FETCH FLAGS: {e}")))?;
            while let Some(row) = rows.try_next().await
                .map_err(|e| CoreError::Imap(format!("UID FETCH FLAGS: {e}")))?
            {
                if let Some(uid) = row.uid {
                    flags.push((uid, row.flags().any(|flag| matches!(flag, Flag::Seen))));
                }
            }
        }
        Ok(flags)
    }

    async fn fetch_messages(
        &mut self,
        remote_name: &str,
        uids: &[u32],
    ) -> CoreResult<Vec<RemoteMessage>> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }

        self.select_folder(remote_name).await?;

        let uid_set = format_uid_set(uids);
        let stream = self
            .session_mut()?
            .uid_fetch(&uid_set, "(UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[])")
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP UID FETCH {uid_set} failed: {err}")))?;
        let fetched: Vec<_> = stream
            .try_collect()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP UID FETCH stream error: {err}")))?;

        let mut messages = Vec::with_capacity(fetched.len());
        for item in fetched {
            let Some(uid) = item.uid else {
                continue;
            };
            let mut is_read = false;
            let mut is_flagged = false;
            let mut is_pinned = false;
            for flag in item.flags() {
                match flag {
                    Flag::Seen => is_read = true,
                    Flag::Flagged => is_flagged = true,
                    Flag::Custom(custom) if custom.eq_ignore_ascii_case(IMAP_PINNED_KEYWORD) => {
                        is_pinned = true;
                    }
                    _ => {}
                }
            }

            let raw_rfc822 = item.body().unwrap_or_default().to_vec();
            let raw_size = item
                .size
                .map(i64::from)
                .unwrap_or_else(|| i64::try_from(raw_rfc822.len()).unwrap_or(i64::MAX));
            let internal_date_ts = item.internal_date().map(|dt| dt.timestamp());

            messages.push(RemoteMessage {
                uid,
                is_read,
                is_flagged,
                is_pinned,
                internal_date_ts,
                raw_size,
                raw_rfc822,
            });
        }

        messages.sort_by_key(|m| m.uid);
        Ok(messages)
    }

    async fn set_flags(
        &mut self,
        remote_name: &str,
        uid: u32,
        seen: Option<bool>,
        flagged: Option<bool>,
        pinned: Option<bool>,
    ) -> CoreResult<()> {
        self.select_folder(remote_name).await?;
        if let Some(is_seen) = seen {
            self.store_flag(uid, is_seen, "\\Seen").await?;
        }
        if let Some(is_flagged) = flagged {
            self.store_flag(uid, is_flagged, "\\Flagged").await?;
        }
        if let Some(is_pinned) = pinned {
            self.store_flag(uid, is_pinned, IMAP_PINNED_KEYWORD).await?;
        }
        Ok(())
    }

    async fn move_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> CoreResult<()> {
        self.select_folder(from_folder).await?;
        let uid_str = uid.to_string();
        if self.supports_move {
            self.session_mut()?
                .uid_mv(&uid_str, to_folder)
                .await
                .map_err(|err| CoreError::Imap(format!("IMAP UID MOVE failed: {err}")))?;
        } else {
            self.session_mut()?
                .uid_copy(&uid_str, to_folder)
                .await
                .map_err(|err| CoreError::Imap(format!("IMAP UID COPY failed: {err}")))?;
            self.store_flag(uid, true, "\\Deleted").await?;
            // Never expunge unrelated messages marked by another client.
            if !self.supports_uidplus {
                return Ok(());
            }
            let expunge_stream = self
                .session_mut()?
                .uid_expunge(&uid_str)
                .await
                .map_err(|err| CoreError::Imap(format!("IMAP EXPUNGE failed: {err}")))?;
            let _: Vec<_> = expunge_stream
                .try_collect()
                .await
                .map_err(|err| CoreError::Imap(format!("IMAP EXPUNGE stream error: {err}")))?;
        }
        Ok(())
    }

    async fn copy_message(
        &mut self,
        from_folder: &str,
        uid: u32,
        to_folder: &str,
    ) -> CoreResult<()> {
        self.select_folder(from_folder).await?;
        let uid_str = uid.to_string();
        self.session_mut()?
            .uid_copy(&uid_str, to_folder)
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP UID COPY failed: {err}")))
    }

    async fn delete_message(&mut self, remote_name: &str, uid: u32) -> CoreResult<()> {
        self.select_folder(remote_name).await?;
        self.store_flag(uid, true, "\\Deleted").await?;
        let expunge_stream = self
            .session_mut()?
            .expunge()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP EXPUNGE failed: {err}")))?;
        let _: Vec<_> = expunge_stream
            .try_collect()
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP EXPUNGE stream error: {err}")))?;
        Ok(())
    }

    async fn append_message(
        &mut self,
        remote_name: &str,
        flags: Option<&str>,
        raw_rfc822: &[u8],
    ) -> CoreResult<()> {
        let normalized = ensure_crlf(raw_rfc822);
        self.session_mut()?
            .append(remote_name, flags, None, normalized.as_ref())
            .await
            .map_err(|err| CoreError::Imap(format!("IMAP APPEND {remote_name} failed: {err}")))
    }

    async fn logout(&mut self) -> CoreResult<()> {
        if let Some(mut session) = self.session.take() {
            timeout(Duration::from_secs(3), session.logout())
                .await.map_err(|_| CoreError::Imap("Истекло время завершения соединения".into()))?
                .map_err(|err| CoreError::Imap(format!("IMAP LOGOUT failed: {err}")))?;
        }
        Ok(())
    }
}

async fn read_greeting<T>(client: &mut Client<T>) -> CoreResult<()>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let greeting = client
        .read_response()
        .await
        .map_err(|err| CoreError::Imap(format!("failed reading IMAP greeting: {err}")))?;
    if greeting.is_none() {
        return Err(CoreError::Imap(
            "unexpected EOF while reading IMAP server greeting".into(),
        ));
    }
    Ok(())
}

fn build_tls_connector() -> CoreResult<TlsConnector> {
    let mut root_store = RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    // `tokio-rustls` is pinned to the `ring` feature in Cargo.toml (cross-platform without aws-lc build deps).
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let tls_config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS protocol version config error: {err}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();

    Ok(TlsConnector::from(Arc::new(tls_config)))
}

/// Returns `true` when the server advertises an RFC 6154 special-use attribute.
pub fn has_special_use_attribute(attrs: &[NameAttribute<'_>]) -> bool {
    attrs.iter().any(|attr| {
        matches!(
            attr,
            NameAttribute::Sent | NameAttribute::Drafts | NameAttribute::Trash | NameAttribute::Junk
        )
    })
}

pub(crate) fn is_sent_leaf_name(leaf_lower: &str) -> bool {
    sent_leaf_priority(leaf_lower) > 0
}

pub(crate) fn is_drafts_leaf_name(leaf_lower: &str) -> bool {
    drafts_leaf_priority(leaf_lower) > 0
}

pub(crate) fn drafts_leaf_priority(leaf_lower: &str) -> u8 {
    match leaf_lower {
        "черновики" | "черновик" => 3,
        "drafts" | "draft" => 2,
        _ => 0,
    }
}

pub(crate) fn sent_leaf_priority(leaf_lower: &str) -> u8 {
    match leaf_lower {
        "отправленные"
        | "отправленные элементы"
        | "отправленная почта"
        | "отправленные сообщения" => 3,
        "sent items" | "sent mail" | "sent messages" => 2,
        "sent" => 1,
        _ => 0,
    }
}

pub(crate) fn split_decoded_mailbox_path(remote_name: &str) -> (Option<String>, String) {
    let decoded = decode_mailbox_name(remote_name);
    match decoded.rsplit_once(['/', '.', '\\']) {
        Some((parent, leaf)) => {
            let parent = parent.trim();
            let parent_opt = (!parent.is_empty()).then(|| parent.to_owned());
            (parent_opt, leaf.trim().to_owned())
        }
        None => (None, decoded.trim().to_owned()),
    }
}

pub(crate) fn ensure_crlf(bytes: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let mut needs_fix = false;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' && (idx == 0 || bytes[idx - 1] != b'\r') {
            needs_fix = true;
            break;
        }
    }
    if !needs_fix {
        return std::borrow::Cow::Borrowed(bytes);
    }
    let mut out = Vec::with_capacity(bytes.len() + 16);
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' && (idx == 0 || bytes[idx - 1] != b'\r') {
            out.push(b'\r');
        }
        out.push(b);
    }
    std::borrow::Cow::Owned(out)
}

/// Classifies an IMAP mailbox into [`FolderType`] using RFC 6154 attributes and name heuristics.
pub fn classify_folder(attrs: &[NameAttribute<'_>], remote_name: &str) -> FolderType {
    for attr in attrs {
        match attr {
            NameAttribute::Sent => return FolderType::Sent,
            NameAttribute::Drafts => return FolderType::Drafts,
            NameAttribute::Trash => return FolderType::Trash,
            NameAttribute::Junk => return FolderType::Spam,
            _ => {}
        }
    }

    let raw_leaf = remote_name
        .rsplit(['/', '.', '\\'])
        .next()
        .unwrap_or(remote_name);
    let leaf = decode_mailbox_name(raw_leaf)
        .trim()
        .to_lowercase();

    if is_sent_leaf_name(&leaf) {
        return FolderType::Sent;
    }
    if is_drafts_leaf_name(&leaf) {
        return FolderType::Drafts;
    }

    match leaf.as_str() {
        "inbox" | "входящие" => FolderType::Inbox,
        "trash" | "deleted" | "deleted items" | "bin" | "корзина"
        | "удаленные" | "удалённые" | "удаленные элементы" => FolderType::Trash,
        "spam" | "junk" | "junk e-mail" | "junk email" | "спам" | "нежелательная почта" => FolderType::Spam,
        _ => FolderType::Custom,
    }
}

fn display_folder_name(remote_name: &str, delimiter: Option<&str>) -> String {
    let leaf = delimiter
        .filter(|d| !d.is_empty())
        .and_then(|d| remote_name.rsplit(d).next())
        .filter(|s| !s.is_empty())
        .unwrap_or(remote_name);
    decode_mailbox_name(leaf)
}

/// RFC 3501 modified UTF-7 is for display only. IMAP commands use the original path.
pub(crate) fn decode_mailbox_name(mut raw: &str) -> String {
    let mut name = String::with_capacity(raw.len());
    while let Some((prefix, tail)) = raw.split_once('&') {
        name.push_str(prefix);
        let Some((encoded, rest)) = tail.split_once('-') else {
            name.push('&');
            name.push_str(tail);
            return name;
        };
        if encoded.is_empty() {
            name.push('&');
        } else if let Some(decoded) = decode_shifted(encoded) {
            name.push_str(&decoded);
        } else {
            // Preserve malformed runs and literal ampersands in UTF-8 mailboxes.
            name.push('&');
            name.push_str(encoded);
            name.push('-');
        }
        raw = rest;
    }
    name.push_str(raw);
    name
}

fn decode_shifted(encoded: &str) -> Option<String> {
    const ENGINE: general_purpose::GeneralPurpose =
        general_purpose::GeneralPurpose::new(&alphabet::IMAP_MUTF7, general_purpose::NO_PAD);
    let bytes = ENGINE.decode(encoded).ok()?;
    let (pairs, remainder) = bytes.as_chunks::<2>();
    if !remainder.is_empty() {
        return None;
    }
    let units = pairs.iter().copied().map(u16::from_be_bytes);
    let text = char::decode_utf16(units).collect::<Result<String, _>>().ok()?;
    // Printable ASCII must be represented directly, not as a shifted sequence.
    (!text.chars().any(|c| c.is_ascii() || c.is_control())).then_some(text)
}

/// Compacts sorted UIDs into RFC 3501 sequence set notation (e.g. `1:3,7,10:12`).
pub fn format_uid_set(uids: &[u32]) -> String {
    if uids.is_empty() {
        return String::new();
    }
    let mut sorted = uids.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut ranges = Vec::new();
    let mut start = sorted[0];
    let mut prev = sorted[0];

    for &uid in &sorted[1..] {
        if uid == prev.saturating_add(1) {
            prev = uid;
        } else {
            if start == prev {
                ranges.push(start.to_string());
            } else {
                ranges.push(format!("{start}:{prev}"));
            }
            start = uid;
            prev = uid;
        }
    }

    if start == prev {
        ranges.push(start.to_string());
    } else {
        ranges.push(format!("{start}:{prev}"));
    }

    ranges.join(",")
}

#[cfg(test)]
mod tests {
    use async_imap::Authenticator;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    use super::{
        AsyncImapClient, ImapClient, ImapConfig, ImapSecurity, XOAuth2Authenticator,
        build_xoauth2_sasl_b64, build_xoauth2_string,
    };

    #[test]
    fn decodes_imap_mailbox_names_without_corrupting_literal_text() {
        use super::{decode_mailbox_name, display_folder_name};
        assert_eq!(decode_mailbox_name("&BBAEQARFBDgEMg-"), "Архив");
        assert_eq!(decode_mailbox_name("R&-D &BB8EMAQ,BDoEMA- &2D3c7A-"), "R&D Папка 📬");
        assert_eq!(display_folder_name("INBOX.&BB4EQgRHBFEEQgRL-", Some(".")), "Отчёты");
        for raw in ["Счета 2026", "R&D", "&QQ-", "&2AA-", "&AAE-", "&!bad-", "&BC8"] {
            assert_eq!(decode_mailbox_name(raw), raw);
        }
    }

    #[test]
    fn formats_xoauth2_sasl_string_and_stops_on_second_challenge() {
        let raw = build_xoauth2_string("alice@gmail.com", "ya29.secret-token");
        assert_eq!(raw, "user=alice@gmail.com\x01auth=Bearer ya29.secret-token\x01\x01");
        assert_eq!(
            build_xoauth2_sasl_b64("alice@gmail.com", "ya29.secret-token"),
            "dXNlcj1hbGljZUBnbWFpbC5jb20BYXV0aD1CZWFyZXIgeWEyOS5zZWNyZXQtdG9rZW4BAQ=="
        );

        let mut auth = XOAuth2Authenticator::new("alice@gmail.com", "ya29.secret-token");
        assert_eq!(auth.process(b""), raw.as_bytes());
        assert!(auth.process(b"{\"status\":\"400\"}").is_empty());
    }

    #[tokio::test]
    async fn imap_client_authenticates_with_xoauth2_over_loopback() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock imap");
        let port = listener.local_addr().expect("addr").port();
        let expected_b64 = build_xoauth2_sasl_b64("alice@gmail.com", "ya29.loopback-token");

        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.expect("accept");
            let (reader, mut writer) = socket.into_split();
            let mut lines = BufReader::new(reader).lines();

            writer
                .write_all(b"* OK [CAPABILITY IMAP4rev1 AUTH=XOAUTH2 IDLE MOVE] Mock IMAP ready\r\n")
                .await
                .expect("greeting");

            let mut authenticated = false;
            while let Ok(Some(line)) = lines.next_line().await {
                let mut parts = line.splitn(2, ' ');
                let tag = parts.next().unwrap_or("");
                let rest = parts.next().unwrap_or("");

                if rest.starts_with("AUTHENTICATE XOAUTH2") {
                    writer.write_all(b"+ \r\n").await.expect("continuation");
                    let auth_line = lines.next_line().await.expect("auth payload line").expect("line");
                    assert_eq!(auth_line.trim(), expected_b64);
                    authenticated = true;
                    writer
                        .write_all(format!("{tag} OK AUTHENTICATE XOAUTH2 completed\r\n").as_bytes())
                        .await
                        .expect("auth ok");
                } else if rest.eq_ignore_ascii_case("CAPABILITY") {
                    writer
                        .write_all(b"* CAPABILITY IMAP4rev1 AUTH=XOAUTH2 IDLE MOVE\r\n")
                        .await
                        .expect("cap line");
                    writer
                        .write_all(format!("{tag} OK CAPABILITY completed\r\n").as_bytes())
                        .await
                        .expect("cap ok");
                } else if rest.eq_ignore_ascii_case("NOOP") {
                    writer
                        .write_all(format!("{tag} OK NOOP completed\r\n").as_bytes())
                        .await
                        .expect("noop ok");
                } else if rest.eq_ignore_ascii_case("LOGOUT") {
                    writer
                        .write_all(b"* BYE Mock IMAP logging out\r\n")
                        .await
                        .expect("bye");
                    writer
                        .write_all(format!("{tag} OK LOGOUT completed\r\n").as_bytes())
                        .await
                        .expect("logout ok");
                    break;
                }
            }
            assert!(authenticated);
        });

        let cfg = ImapConfig::with_oauth2(
            "127.0.0.1",
            port,
            ImapSecurity::Plain,
            "alice@gmail.com",
            "ya29.loopback-token",
        );
        let mut client = AsyncImapClient::connect(&cfg)
            .await
            .expect("xoauth2 imap connect");
        client.test_connection().await.expect("noop");
        client.logout().await.expect("logout");

        server.await.expect("mock imap server task");
    }
}
