use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};

use crate::core::error::{CoreError, CoreResult};

/// Lightweight HTTP response returned by [`post_form`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedUrl {
    is_https: bool,
    host: String,
    port: u16,
    path_and_query: String,
}

fn parse_http_url(url: &str) -> CoreResult<ParsedUrl> {
    let trimmed = url.trim();
    let (is_https, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(CoreError::OAuth(format!(
            "unsupported OAuth URL scheme (expected http:// or https://): {trimmed}"
        )));
    };

    let (authority, path_and_query) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };

    if authority.is_empty() {
        return Err(CoreError::OAuth(format!("missing host in URL: {trimmed}")));
    }

    let default_port = if is_https { 443 } else { 80 };
    let (host, port) = if let Some(stripped) = authority.strip_prefix('[') {
        let end_bracket = stripped
            .find(']')
            .ok_or_else(|| CoreError::OAuth(format!("invalid IPv6 host in URL: {trimmed}")))?;
        let host_part = &stripped[..end_bracket];
        let after_bracket = &stripped[end_bracket + 1..];
        let port = if let Some(port_str) = after_bracket.strip_prefix(':') {
            port_str
                .parse::<u16>()
                .map_err(|err| CoreError::OAuth(format!("invalid port in URL: {err}")))?
        } else {
            default_port
        };
        (host_part.to_owned(), port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p
            .parse::<u16>()
            .map_err(|err| CoreError::OAuth(format!("invalid port in URL: {err}")))?;
        (h.to_owned(), port)
    } else {
        (authority.to_owned(), default_port)
    };

    if host.is_empty() {
        return Err(CoreError::OAuth(format!("empty host in URL: {trimmed}")));
    }

    Ok(ParsedUrl {
        is_https,
        host,
        port,
        path_and_query: path_and_query.to_owned(),
    })
}

/// Percent-encodes a component according to `application/x-www-form-urlencoded` / RFC 3986 unreserved rules.
pub fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Decodes a `application/x-www-form-urlencoded` string (`+` -> space and `%XX` UTF-8 bytes).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(bytes[i]);
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn encode_form_body(fields: &[(&str, &str)]) -> String {
    let mut parts = Vec::with_capacity(fields.len());
    for (k, v) in fields {
        parts.push(format!("{}={}", percent_encode(k), percent_encode(v)));
    }
    parts.join("&")
}

fn build_tls_connector() -> CoreResult<TlsConnector> {
    let mut root_store = RootCertStore::empty();
    root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());

    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let tls_config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| CoreError::Tls(format!("TLS protocol version config error: {err}")))?
        .with_root_certificates(root_store)
        .with_no_client_auth();

    Ok(TlsConnector::from(Arc::new(tls_config)))
}

async fn send_raw_http<S>(
    mut stream: S,
    request_bytes: &[u8],
    timeout_dur: Duration,
) -> CoreResult<Vec<u8>>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    timeout(timeout_dur, stream.write_all(request_bytes))
        .await
        .map_err(|_| CoreError::OAuth("OAuth HTTP request write timed out".into()))??;
    timeout(timeout_dur, stream.flush())
        .await
        .map_err(|_| CoreError::OAuth("OAuth HTTP flush timed out".into()))??;

    let mut raw_response = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = timeout(timeout_dur, stream.read(&mut buf))
            .await
            .map_err(|_| CoreError::OAuth("OAuth HTTP response read timed out".into()))??;
        if n == 0 {
            break;
        }
        raw_response.extend_from_slice(&buf[..n]);
        if raw_response.len() > 2 * 1024 * 1024 {
            return Err(CoreError::OAuth(
                "OAuth token endpoint response exceeded 2 MiB limit".into(),
            ));
        }
    }
    Ok(raw_response)
}

fn decode_chunked_body(raw: &[u8]) -> CoreResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < raw.len() {
        let line_rel_end = raw[pos..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| CoreError::OAuth("malformed chunked HTTP response".into()))?;
        let size_line = std::str::from_utf8(&raw[pos..pos + line_rel_end])
            .map_err(|_| CoreError::OAuth("invalid UTF-8 in HTTP chunk header".into()))?;
        let hex_part = size_line
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(hex_part, 16)
            .map_err(|err| CoreError::OAuth(format!("invalid HTTP chunk size '{hex_part}': {err}")))?;
        pos += line_rel_end + 2;
        if chunk_len == 0 {
            break;
        }
        if pos + chunk_len > raw.len() {
            return Err(CoreError::OAuth("truncated HTTP chunk body".into()));
        }
        out.extend_from_slice(&raw[pos..pos + chunk_len]);
        pos += chunk_len;
        if raw.get(pos..pos + 2) == Some(b"\r\n") {
            pos += 2;
        }
    }
    Ok(out)
}

fn parse_http_response(raw: &[u8]) -> CoreResult<HttpResponse> {
    let header_end = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| CoreError::OAuth("malformed HTTP response: missing header terminator".into()))?;

    let header_str = std::str::from_utf8(&raw[..header_end])
        .map_err(|_| CoreError::OAuth("OAuth HTTP response headers are not valid UTF-8".into()))?;
    let mut lines = header_str.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| CoreError::OAuth("empty HTTP response".into()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| {
            CoreError::OAuth(format!("invalid HTTP response status line: {status_line}"))
        })?;

    let mut is_chunked = false;
    for line in lines {
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("transfer-encoding")
                && val.to_ascii_lowercase().contains("chunked")
            {
                is_chunked = true;
            }
        }
    }

    let body_slice = &raw[header_end + 4..];
    let body_bytes = if is_chunked {
        decode_chunked_body(body_slice)?
    } else {
        body_slice.to_vec()
    };
    let body = String::from_utf8_lossy(&body_bytes).into_owned();
    Ok(HttpResponse { status, body })
}

/// Sends an HTTP/1.1 `POST` with `application/x-www-form-urlencoded` body over HTTP or HTTPS.
pub async fn post_form(
    url: &str,
    form_fields: &[(&str, &str)],
    timeout_dur: Duration,
) -> CoreResult<HttpResponse> {
    let parsed = parse_http_url(url)?;
    let form_body = encode_form_body(form_fields);
    let host_header = if (parsed.is_https && parsed.port == 443)
        || (!parsed.is_https && parsed.port == 80)
    {
        if parsed.host.contains(':') {
            format!("[{}]", parsed.host)
        } else {
            parsed.host.clone()
        }
    } else if parsed.host.contains(':') {
        format!("[{}]:{}", parsed.host, parsed.port)
    } else {
        format!("{}:{}", parsed.host, parsed.port)
    };

    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: am-client/0.1\r\nAccept: application/json\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        parsed.path_and_query,
        host_header,
        form_body.len(),
        form_body
    );

    let tcp = timeout(timeout_dur, TcpStream::connect((parsed.host.as_str(), parsed.port)))
        .await
        .map_err(|_| {
            CoreError::OAuth(format!(
                "OAuth connection to {}:{} timed out",
                parsed.host, parsed.port
            ))
        })??;

    let raw_response = if parsed.is_https {
        let connector = build_tls_connector()?;
        let server_name = ServerName::try_from(parsed.host.clone()).map_err(|err| {
            CoreError::Tls(format!(
                "invalid TLS server name {}: {err}",
                parsed.host
            ))
        })?;
        let tls_stream = timeout(timeout_dur, connector.connect(server_name, tcp))
            .await
            .map_err(|_| CoreError::Tls(format!("TLS handshake with {} timed out", parsed.host)))?
            .map_err(|err| CoreError::Tls(format!("OAuth TLS handshake failed: {err}")))?;
        send_raw_http(tls_stream, request.as_bytes(), timeout_dur).await?
    } else {
        send_raw_http(tcp, request.as_bytes(), timeout_dur).await?
    };

    parse_http_response(&raw_response)
}
