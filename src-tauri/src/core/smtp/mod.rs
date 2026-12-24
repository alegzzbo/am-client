use std::time::Duration;

use async_trait::async_trait;
use lettre::message::header::{ContentTransferEncoding, ContentType, Header, HeaderName, HeaderValue};
use lettre::message::{Attachment, Body, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use tracing::debug;

use crate::core::error::{CoreError, CoreResult};

/// Transport encryption mode for SMTP connections.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmtpSecurity {
    /// Implicit TLS / SMTPS (typically port 465).
    Tls,
    /// Required STARTTLS upgrade (typically port 587).
    StartTls,
    /// Unencrypted TCP (intended only for loopback/local test servers).
    Plain,
}

/// Configuration for connecting to an SMTP submission server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpConfig {
    pub host: String,
    pub port: u16,
    pub security: SmtpSecurity,
    pub username: Option<String>,
    pub password: Option<String>,
    /// When `true`, authenticate via RFC 7628 `XOAUTH2` using `password` as the OAuth2 access token.
    pub use_xoauth2: bool,
    pub timeout_secs: u64,
}

impl SmtpConfig {
    pub fn with_credentials(
        host: impl Into<String>,
        port: u16,
        security: SmtpSecurity,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            security,
            username: Some(username.into()),
            password: Some(password.into()),
            use_xoauth2: false,
            timeout_secs: 30,
        }
    }

    pub fn with_oauth2(
        host: impl Into<String>,
        port: u16,
        security: SmtpSecurity,
        username: impl Into<String>,
        access_token: impl Into<String>,
    ) -> Self {
        Self {
            host: host.into(),
            port,
            security,
            username: Some(username.into()),
            password: Some(access_token.into()),
            use_xoauth2: true,
            timeout_secs: 30,
        }
    }
}

/// Owned outgoing file attachment for SMTP messages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutgoingAttachment {
    pub filename: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// Owned outgoing email payload serializable into `sync_queue.payload_json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct OutgoingEmail {
    pub from: String,
    pub to: Vec<String>,
    #[serde(default)]
    pub cc: Vec<String>,
    #[serde(default)]
    pub bcc: Vec<String>,
    #[serde(default)]
    pub reply_to: Option<String>,
    #[serde(default)]
    pub in_reply_to: Option<String>,
    #[serde(default)]
    pub references: Option<String>,
    pub subject: String,
    #[serde(default)]
    pub text_plain: Option<String>,
    #[serde(default)]
    pub text_html: Option<String>,
    #[serde(default)]
    pub attachments: Vec<OutgoingAttachment>,
    /// Optional address for `Disposition-Notification-To` read receipt header (SPEC.md §12).
    #[serde(default)]
    pub read_receipt_to: Option<String>,
}

/// Custom RFC 8098 `Disposition-Notification-To` header for read receipt requests.
#[derive(Debug, Clone)]
struct DispositionNotificationTo(Mailbox);

impl Header for DispositionNotificationTo {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Disposition-Notification-To")
    }

    fn parse(s: &str) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Ok(Self(s.parse()?))
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), self.0.to_string())
    }
}

/// Async SMTP client abstraction enabling offline/mock tests alongside real `lettre` transport.
#[async_trait]
pub trait SmtpClient: Send + Sync {
    async fn test_connection(&self) -> CoreResult<()>;
    /// Sends an email and returns its formatted RFC 5322 bytes (useful for IMAP `APPEND` to Sent).
    async fn send_email(&self, email: &OutgoingEmail) -> CoreResult<Vec<u8>>;
    /// Sends pre-formatted RFC 5322 bytes (for crypto-protected messages).
    async fn send_email_raw(&self, rfc822_bytes: &[u8]) -> CoreResult<Vec<u8>>;
}

pub(crate) fn file_part(
    filename: &str,
    mime: &str,
    cid: Option<&str>,
    data: &[u8],
) -> CoreResult<SinglePart> {
    let file = match cid.map(|s| s.trim().trim_matches(['<', '>'])).filter(|s| !s.is_empty()) {
        Some(id) => Attachment::new_inline_with_name(id.to_owned(), filename.to_owned()),
        None => Attachment::new(filename.to_owned()),
    };
    let generic = ContentType::parse("application/octet-stream")
        .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
    let kind = mime.split(';').next().unwrap_or_default().trim();
    if kind.eq_ignore_ascii_case("message/rfc822") || filename.to_ascii_lowercase().ends_with(".eml") {
        // RFC 2046 §5.2.1: base64 is not a valid encoding for message/rfc822.
        // Keep arbitrary binary .eml files intact as ordinary downloadable files.
        // Lettre's automatic text encoding rewraps even valid long header lines.
        // Only bypass it for valid SMTP lines (998 octets plus CRLF at most).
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
            let body = Body::dangerous_pre_encoded(data.to_vec(), encoding);
            let ct = ContentType::parse("message/rfc822")
                .map_err(|e| CoreError::InvalidInput(e.to_string()))?;
            return Ok(file.body(body, ct));
        }
        return Ok(file.body(data.to_vec(), generic));
    }
    Ok(file.body(data.to_vec(), ContentType::parse(mime).unwrap_or(generic)))
}

/// Cleans a raw address string for lettre's Mailbox parser.
///
/// Handles:
/// - Quoted emails: `'user@host'` or `"user@host"` → `user@host`
/// - Display name format: `Name <user@host>` → `user@host`
/// - Bare email: `user@host` → `user@host`
fn clean_address(raw: &str) -> String {
    let s = raw.trim();

    // Extract content inside <...> if present (e.g. "Name <user@host>" or "user@host <user@host>")
    if let Some(start) = s.find('<') {
        if let Some(end) = s[start + 1..].find('>') {
            return s[start + 1..start + 1 + end].trim().to_string();
        }
    }

    // Strip surrounding quotes (single or double)
    let s = s.trim_matches(|c| c == '\'' || c == '"' || c == '‘' || c == '’' || c == '"' || c == '"');

    // If it still contains spaces, take the last token (likely the email)
    let parts: Vec<&str> = s.split_whitespace().collect();
    if let Some(last) = parts.last() {
        last.to_string()
    } else {
        s.to_string()
    }
}

/// Builds a `lettre::Message` from an owned [`OutgoingEmail`].
pub fn build_lettre_message(email: &OutgoingEmail) -> CoreResult<Message> {
    if email.to.is_empty() && email.cc.is_empty() && email.bcc.is_empty() {
        return Err(CoreError::InvalidInput(
            "outgoing email must have at least one recipient".into(),
        ));
    }

    let from_clean = clean_address(&email.from);
    let from_mb: Mailbox = from_clean
        .parse()
        .map_err(|err| CoreError::InvalidInput(format!("invalid From address '{}': {err}", from_clean)))?;

    let mut builder = Message::builder().from(from_mb).subject(&email.subject);

    for addr in &email.to {
        let clean = clean_address(addr);
        let mb: Mailbox = clean
            .parse()
            .map_err(|err| CoreError::InvalidInput(format!("invalid To address '{addr}' -> '{clean}': {err}")))?;
        builder = builder.to(mb);
    }
    for addr in &email.cc {
        let clean = clean_address(addr);
        let mb: Mailbox = clean
            .parse()
            .map_err(|err| CoreError::InvalidInput(format!("invalid Cc address '{addr}' -> '{clean}': {err}")))?;
        builder = builder.cc(mb);
    }
    for addr in &email.bcc {
        let clean = clean_address(addr);
        let mb: Mailbox = clean
            .parse()
            .map_err(|err| CoreError::InvalidInput(format!("invalid Bcc address '{addr}' -> '{clean}': {err}")))?;
        builder = builder.bcc(mb);
    }
    if let Some(reply_to) = email.reply_to.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let clean = clean_address(reply_to);
        let mb: Mailbox = clean
            .parse()
            .map_err(|err| CoreError::InvalidInput(format!("invalid Reply-To '{reply_to}' -> '{clean}': {err}")))?;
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
        let mb: Mailbox = receipt_addr.parse().map_err(|err| {
            CoreError::InvalidInput(format!(
                "invalid Disposition-Notification-To '{receipt_addr}': {err}"
            ))
        })?;
        builder = builder.header(DispositionNotificationTo(mb));
    }

    let plain = email.text_plain.as_deref().filter(|s| !s.is_empty());
    let html = email.text_html.as_deref().filter(|s| !s.is_empty());

    let message = if email.attachments.is_empty() {
        match (plain, html) {
            (Some(p), Some(h)) => builder
                .multipart(MultiPart::alternative_plain_html(p.to_owned(), h.to_owned()))
                .map_err(|err| CoreError::Smtp(format!("failed to build multipart email: {err}")))?,
            (Some(p), None) => builder
                .header(ContentType::TEXT_PLAIN)
                .body(p.to_owned())
                .map_err(|err| CoreError::Smtp(format!("failed to build plain email: {err}")))?,
            (None, Some(h)) => builder
                .header(ContentType::TEXT_HTML)
                .body(h.to_owned())
                .map_err(|err| CoreError::Smtp(format!("failed to build html email: {err}")))?,
            (None, None) => builder
                .header(ContentType::TEXT_PLAIN)
                .body(String::new())
                .map_err(|err| CoreError::Smtp(format!("failed to build empty email: {err}")))?,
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
            .map_err(|err| CoreError::Smtp(format!("failed to build email with attachments: {err}")))?
    };

    Ok(message)
}

/// Real async SMTP client powered by `lettre` (`tokio1-rustls-tls`).
pub struct LettreSmtpClient {
    transport: AsyncSmtpTransport<Tokio1Executor>,
}

impl LettreSmtpClient {
    /// Creates a configured `LettreSmtpClient` without blocking the runtime.
    pub fn new(config: &SmtpConfig) -> CoreResult<Self> {
        let host = config.host.trim();
        if host.is_empty() {
            return Err(CoreError::InvalidInput("smtp host cannot be empty".into()));
        }

        // Ensure rustls has a default crypto provider installed (idempotent).
        #[allow(deprecated)]
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();

        let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(host)
            .port(config.port)
            .timeout(Some(Duration::from_secs(config.timeout_secs.max(1))));

        builder = match config.security {
            SmtpSecurity::Tls => {
                let tls_params = TlsParameters::new(host.to_owned())
                    .map_err(|err| CoreError::Tls(format!("SMTP TLS config error: {err}")))?;
                builder.tls(Tls::Wrapper(tls_params))
            }
            SmtpSecurity::StartTls => {
                let tls_params = TlsParameters::new(host.to_owned())
                    .map_err(|err| CoreError::Tls(format!("SMTP STARTTLS config error: {err}")))?;
                builder.tls(Tls::Required(tls_params))
            }
            SmtpSecurity::Plain => builder.tls(Tls::None),
        };

        if let (Some(username), Some(password)) =
            (config.username.as_deref(), config.password.as_deref())
        {
            if !username.is_empty() {
                builder = builder.credentials(Credentials::new(
                    username.to_owned(),
                    password.to_owned(),
                ));
                if config.use_xoauth2 {
                    builder = builder.authentication(vec![Mechanism::Xoauth2]);
                }
            }
        }

        Ok(Self {
            transport: builder.build(),
        })
    }

    /// Gracefully closes pooled SMTP connections.
    pub async fn shutdown(&self) {
        let _ = tokio::time::timeout(Duration::from_secs(3), self.transport.shutdown()).await;
    }
}

#[async_trait]
impl SmtpClient for LettreSmtpClient {
    async fn test_connection(&self) -> CoreResult<()> {
        let ok = self
            .transport
            .test_connection()
            .await
            .map_err(|err| CoreError::Smtp(format!("SMTP connection test failed: {err}")))?;
        if !ok {
            return Err(CoreError::Smtp(
                "SMTP server rejected connection check".into(),
            ));
        }
        Ok(())
    }

    async fn send_email(&self, email: &OutgoingEmail) -> CoreResult<Vec<u8>> {
        let message = build_lettre_message(email)?;
        let formatted = message.formatted();
        let response = self
            .transport
            .send(message)
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    CoreError::DeliveryUnknown("SMTP не подтвердил отправку. Проверьте доставку перед повторной отправкой.".into())
                } else {
                    CoreError::Smtp(format!("SMTP send failed: {err}"))
                }
            })?;
        debug!(code = ?response.code(), "SMTP message accepted");
        Ok(formatted)
    }

    async fn send_email_raw(&self, rfc822_bytes: &[u8]) -> CoreResult<Vec<u8>> {
        // Parse envelope (sender/recipients) from raw message using mail_parser
        let parsed = mail_parser::MessageParser::default()
            .parse(rfc822_bytes)
            .ok_or_else(|| CoreError::Smtp("Failed to parse raw message for envelope".into()))?;
        
        // Extract sender - need to match Address::Mailbox variant
        let from: String = parsed.from()
            .and_then(|addrs| addrs.iter().next())
            .and_then(|a| match a {
                mail_parser::Address::Mailbox(mb) => mb.address(),
                mail_parser::Address::Group(_) => None,
            })
            .map(|s| s.to_string())
            .ok_or_else(|| CoreError::Smtp("No sender address in raw message".into()))?;
        
        // Extract recipients (to, cc, bcc)
        let mut recipients = Vec::new();
        for list in [parsed.to(), parsed.cc(), parsed.bcc()] {
            if let Some(addrs) = list {
                for addr in addrs.iter() {
                    if let mail_parser::Address::Mailbox(mb) = addr {
                        if let Some(a) = mb.address() {
                            recipients.push(a.to_string());
                        }
                    }
                }
            }
        }
        
        if recipients.is_empty() {
            return Err(CoreError::Smtp("No recipients in raw message".into()));
        }
        
        // Build envelope
        let sender_addr: lettre::address::Address = from.parse()
            .map_err(|e| CoreError::Smtp(format!("Invalid sender: {e}")))?;
        let recip_addrs: Vec<lettre::address::Address> = recipients.iter()
            .map(|r| r.parse())
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| CoreError::Smtp(format!("Invalid recipient: {e}")))?;
        let envelope = lettre::address::Envelope::new(Some(sender_addr), recip_addrs)
            .map_err(|e| CoreError::Smtp(format!("Invalid envelope: {e}")))?;
        
        // Send using send_raw with envelope
        let response = self
            .transport
            .send_raw(&envelope, rfc822_bytes)
            .await
            .map_err(|err| {
                if err.is_timeout() {
                    CoreError::DeliveryUnknown("SMTP не подтвердил отправку. Проверьте доставку перед повторной отправкой.".into())
                } else {
                    CoreError::Smtp(format!("SMTP send failed: {err}"))
                }
            })?;
        debug!(code = ?response.code(), "SMTP message accepted (raw)");
        Ok(rfc822_bytes.to_vec())
    }
}
