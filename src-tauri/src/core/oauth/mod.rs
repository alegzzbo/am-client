pub mod http_client;

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::time::timeout;
use uuid::Uuid;

use crate::core::error::{CoreError, CoreResult};
use crate::core::providers::{ProviderId, detect_provider_for_account};
use crate::core::secrets::{SecretStore, get_secret_async, oauth_app_secret_key, set_secret_async};

use self::http_client::{percent_decode, percent_encode, post_form};

const DEFAULT_TOKEN_TIMEOUT_SECS: u64 = 20;
const TOKEN_REFRESH_SKEW_SECS: i64 = 60;

// -----------------------------------------------------------------------------
// Pure Rust RFC 6234 SHA-256 + RFC 4648 Base64 / Base64URL
// -----------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

/// Computes the SHA-256 digest of `data` according to RFC 6234.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut state: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).saturating_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (chunks, _) = padded.as_chunks::<64>();
    for chunk in chunks {
        let mut w = [0u32; 64];
        for (idx, word) in w.iter_mut().take(16).enumerate() {
            let off = idx * 4;
            *word = u32::from_be_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        let vars = [a, b, c, d, e, f, g, h];
        for (slot, val) in state.iter_mut().zip(vars) {
            *slot = slot.wrapping_add(val);
        }
    }

    let mut out = [0u8; 32];
    for (idx, word) in state.iter().enumerate() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn encode_base64_with_alphabet(input: &[u8], alphabet: &[u8; 64], pad: bool) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = *chunk.get(1).unwrap_or(&0) as usize;
        let b2 = *chunk.get(2).unwrap_or(&0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;

        out.push(alphabet[(triple >> 18) & 0x3F] as char);
        out.push(alphabet[(triple >> 12) & 0x3F] as char);

        if chunk.len() > 1 {
            out.push(alphabet[(triple >> 6) & 0x3F] as char);
        } else if pad {
            out.push('=');
        }

        if chunk.len() > 2 {
            out.push(alphabet[triple & 0x3F] as char);
        } else if pad {
            out.push('=');
        }
    }
    out
}

/// Standard RFC 4648 Base64 encoding with `=` padding (used for XOAUTH2 SASL inspection/tests).
pub fn base64_encode(input: &[u8]) -> String {
    const STD_ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    encode_base64_with_alphabet(input, STD_ALPHABET, true)
}

/// RFC 4648 §5 Base64URL encoding without padding (required by RFC 7636 PKCE).
pub fn base64url_encode(input: &[u8]) -> String {
    const URL_ALPHABET: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    encode_base64_with_alphabet(input, URL_ALPHABET, false)
}

/// Decodes unpadded/padded Base64URL bytes (used to decode OIDC `id_token` JWT payloads).
pub fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    let trimmed = input.trim().trim_end_matches('=');
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    let mut out = Vec::with_capacity(trimmed.len() * 3 / 4);
    for byte in trimmed.bytes() {
        let val = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Extracts `email` or `preferred_username` claim from an OIDC `id_token` JWT without verification.
pub fn extract_email_from_id_token(id_token: &str) -> Option<String> {
    let payload_b64 = id_token.trim().split('.').nth(1)?;
    let decoded = base64url_decode(payload_b64)?;
    let json: serde_json::Value = serde_json::from_slice(&decoded).ok()?;
    for key in ["email", "preferred_username"] {
        if let Some(val) = json.get(key).and_then(|v| v.as_str()) {
            let trimmed = val.trim();
            if !trimmed.is_empty() && trimmed.contains('@') {
                return Some(trimmed.to_owned());
            }
        }
    }
    None
}

// -----------------------------------------------------------------------------
// PKCE & Authorization URL
// -----------------------------------------------------------------------------

/// RFC 7636 PKCE verifier/challenge pair plus CSRF `state` token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PkceChallenge {
    pub code_verifier: String,
    pub code_challenge: String,
    pub code_challenge_method: String,
    pub state: String,
}

/// Computes `BASE64URL-ENCODE(SHA256(ASCII(code_verifier)))` per RFC 7636 §4.2.
pub fn compute_s256_challenge(code_verifier: &str) -> String {
    base64url_encode(&sha256(code_verifier.as_bytes()))
}

/// Generates a fresh 64-character PKCE `code_verifier`, its `S256` challenge, and a random `state`.
pub fn generate_pkce() -> PkceChallenge {
    let mut entropy = [0u8; 48];
    let (chunks_mut, _) = entropy.as_chunks_mut::<16>();
    for chunk in chunks_mut {
        chunk.copy_from_slice(Uuid::new_v4().as_bytes());
    }
    let code_verifier = base64url_encode(&entropy);
    let code_challenge = compute_s256_challenge(&code_verifier);

    let mut state_bytes = [0u8; 24];
    state_bytes[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    let tail = Uuid::new_v4();
    state_bytes[16..].copy_from_slice(&tail.as_bytes()[..8]);
    let state = base64url_encode(&state_bytes);

    PkceChallenge {
        code_verifier,
        code_challenge,
        code_challenge_method: "S256".to_owned(),
        state,
    }
}

/// Client parameters needed to execute an Authorization Code + PKCE OAuth2 flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthClientConfig {
    pub provider_id: ProviderId,
    pub auth_url: String,
    pub token_url: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub redirect_uri: String,
    pub scopes: Vec<String>,
    pub login_hint: Option<String>,
    pub extra_auth_params: Vec<(String, String)>,
}

/// Constructs the full OAuth2 authorization URL with PKCE `S256` and `state` parameters.
pub fn build_authorization_url(
    config: &OAuthClientConfig,
    pkce: &PkceChallenge,
) -> CoreResult<String> {
    if config.auth_url.trim().is_empty() {
        return Err(CoreError::OAuth("OAuth authorization URL cannot be empty".into()));
    }
    if config.client_id.trim().is_empty() {
        return Err(CoreError::OAuth("OAuth client_id cannot be empty".into()));
    }
    if config.redirect_uri.trim().is_empty() {
        return Err(CoreError::OAuth("OAuth redirect_uri cannot be empty".into()));
    }

    let scope_str = config.scopes.join(" ");
    let mut params: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        ("client_id", config.client_id.trim()),
        ("redirect_uri", config.redirect_uri.trim()),
        ("state", pkce.state.as_str()),
        ("code_challenge", pkce.code_challenge.as_str()),
        ("code_challenge_method", pkce.code_challenge_method.as_str()),
    ];
    if !scope_str.trim().is_empty() {
        params.push(("scope", scope_str.trim()));
    }
    if let Some(hint) = config
        .login_hint
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        params.push(("login_hint", hint));
    }
    for (k, v) in &config.extra_auth_params {
        if !k.trim().is_empty() && !v.trim().is_empty() {
            params.push((k.trim(), v.trim()));
        }
    }

    let encoded_query = params
        .into_iter()
        .map(|(k, v)| format!("{}={}", percent_encode(k), percent_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let sep = if config.auth_url.contains('?') { "&" } else { "?" };
    Ok(format!("{}{sep}{encoded_query}", config.auth_url.trim()))
}

// -----------------------------------------------------------------------------
// Loopback Callback Server (127.0.0.1)
// -----------------------------------------------------------------------------

/// Result captured from the local OAuth2 loopback redirect callback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthCallbackResult {
    pub code: String,
    pub state: String,
}

/// Ephemeral TCP HTTP server on `127.0.0.1` receiving the browser's OAuth2 authorization code.
pub struct OAuthCallbackServer {
    listener: TcpListener,
    port: u16,
    expected_path: String,
    expected_state: String,
}

impl OAuthCallbackServer {
    /// Binds to an ephemeral port on `127.0.0.1:0`.
    pub async fn bind(expected_path: &str, expected_state: String) -> CoreResult<Self> {
        Self::bind_on_port(0, expected_path, expected_state).await
    }

    /// Binds to a specific local port (`0` selects an ephemeral port) on `127.0.0.1`.
    pub async fn bind_on_port(
        port: u16,
        expected_path: &str,
        expected_state: String,
    ) -> CoreResult<Self> {
        let listener = TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|err| CoreError::OAuth(format!("failed to bind OAuth callback port {port}: {err}")))?;
        let local_port = listener.local_addr()?.port();
        let normalized_path = if expected_path.trim().starts_with('/') {
            expected_path.trim().to_owned()
        } else if expected_path.trim().is_empty() {
            "/oauth/callback".to_owned()
        } else {
            format!("/{}", expected_path.trim())
        };

        Ok(Self {
            listener,
            port: local_port,
            expected_path: normalized_path,
            expected_state,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{}", self.port, self.expected_path)
    }

    /// Waits up to `timeout_dur` for a valid callback matching `expected_path` and `expected_state`.
    pub async fn wait_for_code(self, timeout_dur: Duration) -> CoreResult<OAuthCallbackResult> {
        timeout(timeout_dur, self.accept_loop())
            .await
            .map_err(|_| {
                CoreError::OAuth(format!(
                    "OAuth login timed out after {}s waiting for browser callback",
                    timeout_dur.as_secs()
                ))
            })?
    }

    async fn accept_loop(self) -> CoreResult<OAuthCallbackResult> {
        loop {
            let (mut stream, _) = self.listener.accept().await?;
            let mut buf = vec![0u8; 8192];
            let read_res = timeout(Duration::from_secs(5), stream.read(&mut buf)).await;
            let n = match read_res {
                Ok(Ok(n)) if n > 0 => n,
                _ => continue,
            };

            let req_text = String::from_utf8_lossy(&buf[..n]);
            let first_line = req_text.lines().next().unwrap_or("");
            let target = first_line.split_whitespace().nth(1).unwrap_or("");
            let (path, query) = target.split_once('?').unwrap_or((target, ""));

            if path != self.expected_path {
                let _ = write_html_response(&mut stream, 404, "Not Found", "Маршрут не найден.").await;
                continue;
            }

            let params = parse_query_params(query);
            if let Some(oauth_err) = params.iter().find(|(k, _)| k == "error").map(|(_, v)| v.as_str())
            {
                let desc = params
                    .iter()
                    .find(|(k, _)| k == "error_description")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");
                let detail = if desc.is_empty() {
                    oauth_err.to_owned()
                } else {
                    format!("{oauth_err}: {desc}")
                };
                let _ = write_html_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "Авторизация отклонена или завершилась ошибкой. Вы можете закрыть эту вкладку.",
                )
                .await;
                return Err(CoreError::OAuth(format!(
                    "provider returned OAuth error: {detail}"
                )));
            }

            let received_state = params
                .iter()
                .find(|(k, _)| k == "state")
                .map(|(_, v)| v.as_str())
                .unwrap_or("");
            if received_state != self.expected_state {
                let _ = write_html_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "Некорректный параметр безопасности state. Повторите вход из приложения.",
                )
                .await;
                return Err(CoreError::OAuth(
                    "OAuth callback CSRF state mismatch".into(),
                ));
            }

            let Some(code) = params
                .iter()
                .find(|(k, _)| k == "code")
                .map(|(_, v)| v.clone())
                .filter(|c| !c.trim().is_empty())
            else {
                let _ = write_html_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    "В ответе провайдера отсутствует authorization code.",
                )
                .await;
                return Err(CoreError::OAuth(
                    "OAuth callback missing authorization code".into(),
                ));
            };

            let _ = write_html_response(
                &mut stream,
                200,
                "OK",
                "Вход выполнен успешно! Вернитесь в AM Client — это окно можно закрыть.",
            )
            .await;

            return Ok(OAuthCallbackResult {
                code,
                state: received_state.to_owned(),
            });
        }
    }
}

fn parse_query_params(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (percent_decode(k), percent_decode(v))
        })
        .collect()
}

async fn write_html_response(
    stream: &mut tokio::net::TcpStream,
    status_code: u16,
    reason: &str,
    message: &str,
) -> CoreResult<()> {
    let body = format!(
        "<!DOCTYPE html><html lang=\"ru\"><head><meta charset=\"utf-8\"><title>AM Client OAuth2</title>\
        <style>body{{font-family:system-ui,sans-serif;background:#0f172a;color:#e2e8f0;display:flex;align-items:center;justify-content:center;min-height:100vh;margin:0}}\
        .card{{background:#1e293b;border:1px solid #334155;border-radius:12px;padding:24px 28px;max-width:440px;text-align:center}}\
        h1{{font-size:18px;margin:0 0 8px}}p{{font-size:14px;color:#cbd5e1;margin:0}}</style></head>\
        <body><div class=\"card\"><h1>AM Client</h1><p>{message}</p></div></body></html>"
    );
    let resp = format!(
        "HTTP/1.1 {status_code} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await?;
    Ok(())
}

// -----------------------------------------------------------------------------
// Token Set, Exchange, Refresh & Keyring Persistence
// -----------------------------------------------------------------------------

/// Persisted OAuth2 token bundle stored in JSON inside `SecretStore` (`keyring`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthTokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub expires_at_ts: Option<i64>,
    #[serde(default = "default_bearer_type")]
    pub token_type: String,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub provider_id: Option<ProviderId>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub token_url: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
}

fn default_bearer_type() -> String {
    "Bearer".to_owned()
}

impl OAuthTokenSet {
    /// Returns `true` if `expires_at_ts` is set and falls within `now_ts + skew_secs`.
    pub fn is_expired(&self, now_ts: i64, skew_secs: i64) -> bool {
        self.expires_at_ts
            .map(|exp| now_ts.saturating_add(skew_secs.max(0)) >= exp)
            .unwrap_or(false)
    }

    pub fn to_secret_json(&self) -> CoreResult<String> {
        Ok(serde_json::to_string(self)?)
    }

    pub fn from_secret_str(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if !trimmed.starts_with('{') {
            return None;
        }
        serde_json::from_str::<Self>(trimmed).ok()
    }
}

#[derive(Debug, Deserialize)]
struct OAuthTokenEndpointResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    expires_in: Option<i64>,
    token_type: Option<String>,
    scope: Option<String>,
    id_token: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

struct TokenResponseContext<'a> {
    provider_id: Option<ProviderId>,
    client_id: Option<&'a str>,
    token_url: Option<&'a str>,
    fallback_refresh_token: Option<&'a str>,
    fallback_email: Option<&'a str>,
}

fn parse_token_response(
    status: u16,
    body: &str,
    now_ts: i64,
    ctx: TokenResponseContext<'_>,
) -> CoreResult<OAuthTokenSet> {
    let parsed: OAuthTokenEndpointResponse = serde_json::from_str(body).map_err(|err| {
        CoreError::OAuth(format!(
            "failed to parse OAuth token endpoint JSON (HTTP {status}): {err}"
        ))
    })?;

    if let Some(err_code) = parsed.error {
        if ctx.fallback_refresh_token.is_some()
            && matches!(
                err_code.as_str(),
                "invalid_grant" | "invalid_client" | "interaction_required" | "login_required"
            )
        {
            return Err(CoreError::SignInRequired(
                ctx.fallback_email.unwrap_or_default().to_owned(),
            ));
        }
        let desc = parsed.error_description.unwrap_or_default();
        let detail = if desc.is_empty() {
            err_code
        } else {
            format!("{err_code}: {desc}")
        };
        return Err(CoreError::OAuth(format!(
            "OAuth token endpoint returned error (HTTP {status}): {detail}"
        )));
    }

    if !(200..300).contains(&status) {
        return Err(CoreError::OAuth(format!(
            "OAuth token endpoint failed with HTTP {status}"
        )));
    }

    let access_token = parsed
        .access_token
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::OAuth("OAuth token endpoint did not return access_token".into()))?;

    let refresh_token = parsed
        .refresh_token
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| ctx.fallback_refresh_token.map(str::to_owned));

    let expires_at_ts = parsed
        .expires_in
        .filter(|&secs| secs > 0)
        .map(|secs| now_ts.saturating_add(secs));

    let email = parsed
        .id_token
        .as_deref()
        .and_then(extract_email_from_id_token)
        .or_else(|| ctx.fallback_email.map(str::to_owned));

    Ok(OAuthTokenSet {
        access_token,
        refresh_token,
        expires_at_ts,
        token_type: parsed.token_type.unwrap_or_else(default_bearer_type),
        scope: parsed.scope,
        provider_id: ctx.provider_id,
        client_id: ctx.client_id.map(str::to_owned),
        token_url: ctx.token_url.map(str::to_owned),
        email,
    })
}

/// Exchanges an authorization `code` + PKCE `code_verifier` for an [`OAuthTokenSet`].
pub async fn exchange_code_for_tokens(
    config: &OAuthClientConfig,
    code: &str,
    code_verifier: &str,
    now_ts: i64,
) -> CoreResult<OAuthTokenSet> {
    if code.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "authorization code cannot be empty".into(),
        ));
    }

    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code.trim()),
        ("redirect_uri", config.redirect_uri.trim()),
        ("client_id", config.client_id.trim()),
        ("code_verifier", code_verifier.trim()),
    ];
    if let Some(secret) = config
        .client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        form.push(("client_secret", secret));
    }

    let resp = post_form(
        &config.token_url,
        &form,
        Duration::from_secs(DEFAULT_TOKEN_TIMEOUT_SECS),
    )
    .await?;

    parse_token_response(
        resp.status,
        &resp.body,
        now_ts,
        TokenResponseContext {
            provider_id: Some(config.provider_id),
            client_id: Some(config.client_id.trim()),
            token_url: Some(config.token_url.trim()),
            fallback_refresh_token: None,
            fallback_email: config.login_hint.as_deref(),
        },
    )
}

/// Uses a `refresh_token` to obtain a fresh `access_token`, preserving `existing.refresh_token`
/// when the provider omits rotation.
pub async fn refresh_access_token(
    token_url: &str,
    client_id: &str,
    client_secret: Option<&str>,
    refresh_token: &str,
    existing: &OAuthTokenSet,
    now_ts: i64,
) -> CoreResult<OAuthTokenSet> {
    if token_url.trim().is_empty() || client_id.trim().is_empty() || refresh_token.trim().is_empty()
    {
        return Err(CoreError::OAuth(
            "missing token_url, client_id, or refresh_token for OAuth token refresh".into(),
        ));
    }

    let mut form: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token.trim()),
        ("client_id", client_id.trim()),
    ];
    if let Some(secret) = client_secret.map(str::trim).filter(|s| !s.is_empty()) {
        form.push(("client_secret", secret));
    }

    let resp = post_form(
        token_url.trim(),
        &form,
        Duration::from_secs(DEFAULT_TOKEN_TIMEOUT_SECS),
    )
    .await?;

    parse_token_response(
        resp.status,
        &resp.body,
        now_ts,
        TokenResponseContext {
            provider_id: existing.provider_id,
            client_id: Some(client_id.trim()),
            token_url: Some(token_url.trim()),
            fallback_refresh_token: Some(refresh_token.trim()),
            fallback_email: existing.email.as_deref(),
        },
    )
}

/// Serializes and saves `tokens` in `SecretStore` (`keyring`) under `cred_ref`.
pub async fn store_oauth_tokens(
    secrets: Arc<dyn SecretStore>,
    cred_ref: &str,
    tokens: &OAuthTokenSet,
) -> CoreResult<()> {
    let payload = tokens.to_secret_json()?;
    set_secret_async(secrets, cred_ref.to_owned(), payload).await
}

/// Loads and deserializes [`OAuthTokenSet`] from `SecretStore` if stored as JSON.
pub async fn load_oauth_tokens(
    secrets: Arc<dyn SecretStore>,
    cred_ref: &str,
) -> CoreResult<Option<OAuthTokenSet>> {
    let raw = get_secret_async(secrets, cred_ref.to_owned()).await?;
    Ok(raw.and_then(|value| OAuthTokenSet::from_secret_str(&value)))
}

/// Extracts the usable access token from either an [`OAuthTokenSet`] JSON secret or a raw string.
pub fn extract_access_token_from_secret(raw_secret: &str) -> String {
    OAuthTokenSet::from_secret_str(raw_secret)
        .map(|tokens| tokens.access_token)
        .unwrap_or_else(|| raw_secret.to_owned())
}

/// Returns a non-expired OAuth2 access token for `cred_ref`, transparently refreshing and
/// persisting rotated tokens into `SecretStore` when expired (with a 60s clock-skew buffer).
pub async fn resolve_valid_access_token(
    secrets: Arc<dyn SecretStore>,
    cred_ref: &str,
    email: &str,
    imap_host: &str,
    now_ts: i64,
) -> CoreResult<String> {
    let raw = get_secret_async(Arc::clone(&secrets), cred_ref.to_owned())
        .await?
        .ok_or_else(|| CoreError::SignInRequired(email.to_owned()))?;

    let Some(tokens) = OAuthTokenSet::from_secret_str(&raw) else {
        // Plain manually-pasted access token string (no refresh metadata available).
        return Ok(raw);
    };

    if !tokens.is_expired(now_ts, TOKEN_REFRESH_SKEW_SECS) {
        return Ok(tokens.access_token);
    }

    let refresh_token = tokens
        .refresh_token
        .as_deref()
        .ok_or_else(|| CoreError::SignInRequired(email.to_owned()))?;

    let provider_oauth = tokens
        .provider_id
        .and_then(crate::core::providers::get_provider_by_id)
        .or_else(|| detect_provider_for_account(email, imap_host))
        .and_then(|p| p.oauth);

    let token_url = tokens
        .token_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| provider_oauth.as_ref().map(|o| o.token_url.clone()))
        .ok_or_else(|| {
            CoreError::OAuth(format!(
                "unable to determine OAuth token_url to refresh token for {email}"
            ))
        })?;

    let client_id = tokens
        .client_id
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(str::to_owned)
        .or_else(|| provider_oauth.as_ref().and_then(|o| o.client_id.clone()))
        .ok_or_else(|| {
            CoreError::OAuth(format!(
                "unable to determine OAuth client_id to refresh token for {email}"
            ))
        })?;

    let stored_app_secret = if let Some(pid) = tokens.provider_id {
        get_secret_async(
            Arc::clone(&secrets),
            oauth_app_secret_key(pid.as_str()),
        )
        .await?
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    } else {
        None
    };
    let client_secret = stored_app_secret.or_else(|| provider_oauth.and_then(|o| o.client_secret));

    let refreshed = refresh_access_token(
        &token_url,
        &client_id,
        client_secret.as_deref(),
        refresh_token,
        &tokens,
        now_ts,
    )
    .await
    .map_err(|err| match err {
        CoreError::SignInRequired(_) => CoreError::SignInRequired(email.to_owned()),
        other => other,
    })?;

    store_oauth_tokens(secrets, cred_ref, &refreshed).await?;
    Ok(refreshed.access_token)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    use super::http_client::percent_decode;
    use super::{
        OAuthCallbackServer, OAuthClientConfig, base64_encode, base64url_encode,
        build_authorization_url, compute_s256_challenge, exchange_code_for_tokens,
        extract_access_token_from_secret, generate_pkce, load_oauth_tokens, refresh_access_token,
        resolve_valid_access_token, sha256, store_oauth_tokens,
    };
    use crate::core::error::CoreError;
    use crate::core::providers::ProviderId;
    use crate::core::secrets::InMemorySecretStore;

    #[test]
    fn rejected_refresh_requests_sign_in_without_echoing_provider_details() {
        let result = super::parse_token_response(
            400,
            r#"{"error":"invalid_grant","error_description":"private details"}"#,
            100,
            super::TokenResponseContext {
                provider_id: Some(ProviderId::Outlook),
                client_id: Some("example"),
                token_url: None,
                fallback_refresh_token: Some("expired"),
                fallback_email: Some("user@example.org"),
            },
        );
        assert!(matches!(result, Err(CoreError::SignInRequired(email)) if email == "user@example.org"));
    }

    #[test]
    fn pkce_rfc7636_appendix_b_vector_and_randomness() {
        // Exact verifier & expected S256 challenge from RFC 7636 Appendix B.
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected_challenge = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(compute_s256_challenge(verifier), expected_challenge);

        // RFC 4648 base64 sanity check.
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64url_encode(&sha256(verifier.as_bytes())), expected_challenge);

        let p1 = generate_pkce();
        let p2 = generate_pkce();
        assert_ne!(p1.code_verifier, p2.code_verifier);
        assert_ne!(p1.state, p2.state);
        assert_eq!(p1.code_challenge_method, "S256");
        assert!(p1.code_verifier.len() >= 43 && p1.code_verifier.len() <= 128);
        assert_eq!(p1.code_challenge, compute_s256_challenge(&p1.code_verifier));
    }

    #[test]
    fn decodes_oidc_id_token_email_claims() {
        use super::{base64url_decode, extract_email_from_id_token};

        let header = base64url_encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let payload = base64url_encode(br#"{"sub":"123","email":"ivan@gmail.com"}"#);
        let jwt = format!("{header}.{payload}.sig");
        assert_eq!(
            extract_email_from_id_token(&jwt).as_deref(),
            Some("ivan@gmail.com")
        );

        let ms_payload = base64url_encode(br#"{"preferred_username":"elena@outlook.com"}"#);
        let ms_jwt = format!("{header}.{ms_payload}.sig");
        assert_eq!(
            extract_email_from_id_token(&ms_jwt).as_deref(),
            Some("elena@outlook.com")
        );

        assert_eq!(
            base64url_decode(&payload).as_deref(),
            Some(&br#"{"sub":"123","email":"ivan@gmail.com"}"#[..])
        );
        assert!(extract_email_from_id_token("not.a-jwt").is_none());
    }

    #[test]
    fn builds_authorization_url_with_pkce_and_extra_params() {
        let pkce = generate_pkce();
        let cfg = OAuthClientConfig {
            provider_id: ProviderId::Gmail,
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            token_url: "https://oauth2.googleapis.com/token".to_owned(),
            client_id: "client-123.apps.googleusercontent.com".to_owned(),
            client_secret: None,
            redirect_uri: "http://127.0.0.1:41234/oauth/callback".to_owned(),
            scopes: vec!["https://mail.google.com/".to_owned(), "email".to_owned()],
            login_hint: Some("alice@gmail.com".to_owned()),
            extra_auth_params: vec![("access_type".to_owned(), "offline".to_owned())],
        };

        let url = build_authorization_url(&cfg, &pkce).expect("auth url");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=client-123.apps.googleusercontent.com"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A41234%2Foauth%2Fcallback"));
        assert!(url.contains(&format!("code_challenge={}", pkce.code_challenge)));
        assert!(url.contains("code_challenge_method=S256"));
        assert!(url.contains(&format!("state={}", pkce.state)));
        assert!(url.contains("login_hint=alice%40gmail.com"));
        assert!(url.contains("access_type=offline"));
        assert!(url.contains("scope=https%3A%2F%2Fmail.google.com%2F%20email"));
    }

    #[tokio::test]
    async fn callback_server_captures_code_ignores_favicon_and_rejects_bad_state() {
        let server = OAuthCallbackServer::bind("/oauth/callback", "expected-state-42".to_owned())
            .await
            .expect("bind");
        let port = server.port();
        assert_eq!(
            server.redirect_uri(),
            format!("http://127.0.0.1:{port}/oauth/callback")
        );

        let waiter = tokio::spawn(server.wait_for_code(Duration::from_secs(5)));

        // Noise request to /favicon.ico should receive 404 and not terminate callback wait.
        let mut fav = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect favicon");
        fav.write_all(b"GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n")
            .await
            .expect("write favicon");
        let mut fav_buf = vec![0u8; 1024];
        let n = fav.read(&mut fav_buf).await.expect("read favicon");
        assert!(String::from_utf8_lossy(&fav_buf[..n]).contains("404 Not Found"));

        // Actual OAuth callback with expected state.
        let mut cb = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect callback");
        cb.write_all(
            b"GET /oauth/callback?code=auth-code-999&state=expected-state-42 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await
        .expect("write callback");
        let mut cb_buf = vec![0u8; 2048];
        let n = cb.read(&mut cb_buf).await.expect("read callback");
        assert!(String::from_utf8_lossy(&cb_buf[..n]).contains("200 OK"));

        let res = waiter
            .await
            .expect("join")
            .expect("callback result");
        assert_eq!(res.code, "auth-code-999");
        assert_eq!(res.state, "expected-state-42");

        // State mismatch must fail cleanly.
        let server2 = OAuthCallbackServer::bind("/oauth/callback", "good-state".to_owned())
            .await
            .expect("bind 2");
        let port2 = server2.port();
        let waiter2 = tokio::spawn(server2.wait_for_code(Duration::from_secs(5)));
        let mut bad = TcpStream::connect(("127.0.0.1", port2))
            .await
            .expect("connect bad");
        bad.write_all(
            b"GET /oauth/callback?code=x&state=tampered HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
        )
        .await
        .expect("write bad");
        let mut bad_buf = vec![0u8; 2048];
        let n = bad.read(&mut bad_buf).await.expect("read bad");
        assert!(String::from_utf8_lossy(&bad_buf[..n]).contains("400 Bad Request"));
        let err = waiter2.await.expect("join 2").expect_err("must reject mismatch");
        assert!(matches!(err, CoreError::OAuth(_)));
    }

    #[tokio::test]
    async fn loopback_token_exchange_refresh_and_keyring_resolution() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind token server");
        let token_port = listener.local_addr().expect("addr").port();
        let seen_requests = Arc::new(Mutex::new(Vec::<HashMap<String, String>>::new()));
        let seen_clone = Arc::clone(&seen_requests);

        tokio::spawn(async move {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().await.expect("accept token");
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.expect("read req");
                let raw = String::from_utf8_lossy(&buf[..n]);
                let body = raw.split("\r\n\r\n").nth(1).unwrap_or("");
                let mut form = HashMap::new();
                for pair in body.split('&').filter(|s| !s.is_empty()) {
                    let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                    form.insert(percent_decode(k), percent_decode(v));
                }
                seen_clone.lock().expect("lock").push(form);

                let json = if idx == 0 {
                    r#"{"access_token":"access-initial-1","refresh_token":"refresh-keep-1","expires_in":3600,"token_type":"Bearer","scope":"mail.imap"}"#
                } else {
                    // Omit refresh_token intentionally to verify existing refresh_token preservation.
                    r#"{"access_token":"access-refreshed-2","expires_in":3600,"token_type":"Bearer"}"#
                };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    json.len(),
                    json
                );
                stream.write_all(resp.as_bytes()).await.expect("write json");
            }
        });

        let token_url = format!("http://127.0.0.1:{token_port}/token");
        let pkce = generate_pkce();
        let cfg = OAuthClientConfig {
            provider_id: ProviderId::Gmail,
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            token_url: token_url.clone(),
            client_id: "test-client-id".to_owned(),
            client_secret: None,
            redirect_uri: "http://127.0.0.1:45555/oauth/callback".to_owned(),
            scopes: vec!["https://mail.google.com/".to_owned()],
            login_hint: Some("alice@gmail.com".to_owned()),
            extra_auth_params: Vec::new(),
        };

        let mut exchanged = exchange_code_for_tokens(&cfg, "code-xyz", &pkce.code_verifier, 1_000)
            .await
            .expect("exchange code");
        assert_eq!(exchanged.access_token, "access-initial-1");
        assert_eq!(exchanged.refresh_token.as_deref(), Some("refresh-keep-1"));
        assert_eq!(exchanged.expires_at_ts, Some(4_600));
        assert!(!exchanged.is_expired(2_000, 60));

        // Store in SecretStore and verify extraction before expiry.
        let secrets = Arc::new(InMemorySecretStore::new());
        let cred_ref = "account:oauth-test";
        store_oauth_tokens(secrets.clone(), cred_ref, &exchanged)
            .await
            .expect("store");
        assert_eq!(
            extract_access_token_from_secret(&exchanged.to_secret_json().expect("json")),
            "access-initial-1"
        );
        assert_eq!(
            resolve_valid_access_token(
                secrets.clone(),
                cred_ref,
                "alice@gmail.com",
                "imap.gmail.com",
                2_000
            )
            .await
            .expect("valid token"),
            "access-initial-1"
        );

        // Simulate clock past expiry (4_600 - 60 <= 4_550) -> automatic refresh_token flow.
        let refreshed = resolve_valid_access_token(
            secrets.clone(),
            cred_ref,
            "alice@gmail.com",
            "imap.gmail.com",
            4_550,
        )
        .await
        .expect("refreshed token");
        assert_eq!(refreshed, "access-refreshed-2");

        // Verify persisted SecretStore entry now carries refreshed token & preserved refresh_token.
        let persisted = load_oauth_tokens(secrets.clone(), cred_ref)
            .await
            .expect("load")
            .expect("some");
        assert_eq!(persisted.access_token, "access-refreshed-2");
        assert_eq!(persisted.refresh_token.as_deref(), Some("refresh-keep-1"));
        assert_eq!(persisted.expires_at_ts, Some(4_550 + 3_600));

        // Direct helper check for error cases on missing inputs.
        exchanged.expires_at_ts = Some(100);
        let err = refresh_access_token("", "cid", None, "rt", &exchanged, 200)
            .await
            .expect_err("empty token url");
        assert!(matches!(err, CoreError::OAuth(_)));

        let requests = seen_requests.lock().expect("lock");
        assert_eq!(requests.len(), 2);
        assert_eq!(
            requests[0].get("grant_type").map(String::as_str),
            Some("authorization_code")
        );
        assert_eq!(requests[0].get("code").map(String::as_str), Some("code-xyz"));
        assert_eq!(
            requests[0].get("code_verifier").map(String::as_str),
            Some(pkce.code_verifier.as_str())
        );
        assert_eq!(
            requests[1].get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            requests[1].get("refresh_token").map(String::as_str),
            Some("refresh-keep-1")
        );
    }
}
