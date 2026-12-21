use serde::{Deserialize, Serialize};

use crate::core::db::models::AuthType;
use crate::core::imap::ImapSecurity;
use crate::core::smtp::SmtpSecurity;

/// Canonical identifier for built-in email providers supporting autoconfig and/or OAuth2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Gmail,
    Yandex,
    MailRu,
    Outlook,
    Custom,
}

impl ProviderId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Yandex => "yandex",
            Self::MailRu => "mail_ru",
            Self::Outlook => "outlook",
            Self::Custom => "custom",
        }
    }
}

/// OAuth2 / OIDC endpoint and client configuration associated with a mail provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthProviderConfig {
    pub auth_url: String,
    pub token_url: String,
    pub scopes: Vec<String>,
    pub client_id: Option<String>,
    #[serde(default, skip_serializing)]
    pub client_secret: Option<String>,
    pub has_client_secret: bool,
    pub redirect_port: Option<u16>,
    pub client_id_env: String,
    pub default_redirect_path: String,
    pub extra_auth_params: Vec<(String, String)>,
    pub console_url: String,
    pub console_hint: String,
}

/// Autoconfig profile for a popular email provider (IMAP/SMTP settings, TLS modes, OAuth2, app-password help).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderProfile {
    pub id: ProviderId,
    pub display_name: String,
    pub domains: Vec<String>,
    pub imap_host: String,
    pub imap_port: u16,
    pub imap_security: ImapSecurity,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub smtp_security: SmtpSecurity,
    pub supports_oauth2: bool,
    pub recommended_auth: AuthType,
    pub app_password_url: Option<String>,
    pub app_password_hint: Option<String>,
    pub oauth: Option<OAuthProviderConfig>,
}

fn resolve_env_or_baked(name: &str, baked: Option<&str>) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|val| val.trim().to_owned())
        .filter(|val| !val.is_empty())
        .or_else(|| {
            baked
                .map(|val| val.trim().to_owned())
                .filter(|val| !val.is_empty())
        })
}

fn gmail_profile() -> ProviderProfile {
    let client_id = resolve_env_or_baked(
        "AM_CLIENT_GMAIL_OAUTH_CLIENT_ID",
        option_env!("AM_CLIENT_GMAIL_OAUTH_CLIENT_ID"),
    );
    let client_secret = resolve_env_or_baked(
        "AM_CLIENT_GMAIL_OAUTH_CLIENT_SECRET",
        option_env!("AM_CLIENT_GMAIL_OAUTH_CLIENT_SECRET"),
    );
    let has_client_secret = client_secret.is_some();
    ProviderProfile {
        id: ProviderId::Gmail,
        display_name: "Gmail / Google Workspace".to_owned(),
        domains: vec!["gmail.com".to_owned(), "googlemail.com".to_owned()],
        imap_host: "imap.gmail.com".to_owned(),
        imap_port: 993,
        imap_security: ImapSecurity::Tls,
        smtp_host: "smtp.gmail.com".to_owned(),
        smtp_port: 465,
        smtp_security: SmtpSecurity::Tls,
        supports_oauth2: true,
        recommended_auth: AuthType::Oauth2,
        app_password_url: Some("https://myaccount.google.com/apppasswords".to_owned()),
        app_password_hint: Some(
            "Включите двухфакторную аутентификацию Google и создайте 16-значный пароль приложения."
                .to_owned(),
        ),
        oauth: Some(OAuthProviderConfig {
            auth_url: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
            token_url: "https://oauth2.googleapis.com/token".to_owned(),
            scopes: vec![
                "https://mail.google.com/".to_owned(),
                "openid".to_owned(),
                "email".to_owned(),
                "profile".to_owned(),
            ],
            client_id,
            client_secret,
            has_client_secret,
            redirect_port: None,
            client_id_env: "AM_CLIENT_GMAIL_OAUTH_CLIENT_ID".to_owned(),
            default_redirect_path: "/oauth/callback".to_owned(),
            extra_auth_params: vec![
                ("access_type".to_owned(), "offline".to_owned()),
                ("prompt".to_owned(), "consent".to_owned()),
            ],
            console_url: "https://console.cloud.google.com/apis/credentials".to_owned(),
            console_hint: "Создайте OAuth Client ID с типом «Desktop app» (или «Приложение для ПК») и добавьте в тестовые пользователи свой Gmail."
                .to_owned(),
        }),
    }
}

fn yandex_profile() -> ProviderProfile {
    let client_id = resolve_env_or_baked(
        "AM_CLIENT_YANDEX_OAUTH_CLIENT_ID",
        option_env!("AM_CLIENT_YANDEX_OAUTH_CLIENT_ID"),
    );
    let client_secret = resolve_env_or_baked(
        "AM_CLIENT_YANDEX_OAUTH_CLIENT_SECRET",
        option_env!("AM_CLIENT_YANDEX_OAUTH_CLIENT_SECRET"),
    );
    let has_client_secret = client_secret.is_some();
    ProviderProfile {
        id: ProviderId::Yandex,
        display_name: "Яндекс Почта".to_owned(),
        domains: vec![
            "yandex.ru".to_owned(),
            "yandex.com".to_owned(),
            "yandex.by".to_owned(),
            "yandex.kz".to_owned(),
            "yandex.ua".to_owned(),
            "ya.ru".to_owned(),
        ],
        imap_host: "imap.yandex.ru".to_owned(),
        imap_port: 993,
        imap_security: ImapSecurity::Tls,
        smtp_host: "smtp.yandex.ru".to_owned(),
        smtp_port: 465,
        smtp_security: SmtpSecurity::Tls,
        supports_oauth2: true,
        recommended_auth: AuthType::Password,
        app_password_url: Some("https://id.yandex.ru/security/app-passwords".to_owned()),
        app_password_hint: Some(
            "Включите IMAP в настройках Яндекс Почты (Почтовые программы) и создайте пароль приложения «Почта»."
                .to_owned(),
        ),
        oauth: Some(OAuthProviderConfig {
            auth_url: "https://oauth.yandex.ru/authorize".to_owned(),
            token_url: "https://oauth.yandex.ru/token".to_owned(),
            scopes: vec!["mail:imap_full".to_owned(), "mail:smtp".to_owned()],
            client_id,
            client_secret,
            has_client_secret,
            redirect_port: None,
            client_id_env: "AM_CLIENT_YANDEX_OAUTH_CLIENT_ID".to_owned(),
            default_redirect_path: "/oauth/callback".to_owned(),
            extra_auth_params: vec![("force_confirm".to_owned(), "yes".to_owned())],
            console_url: "https://oauth.yandex.ru/client/new".to_owned(),
            console_hint: "Создайте приложение Яндекс ID с правами mail:imap_full и mail:smtp; укажите Redirect URI http://127.0.0.1:<порт>/oauth/callback и фиксированный порт."
                .to_owned(),
        }),
    }
}

fn mailru_profile() -> ProviderProfile {
    let client_id = resolve_env_or_baked(
        "AM_CLIENT_MAILRU_OAUTH_CLIENT_ID",
        option_env!("AM_CLIENT_MAILRU_OAUTH_CLIENT_ID"),
    );
    let client_secret = resolve_env_or_baked(
        "AM_CLIENT_MAILRU_OAUTH_CLIENT_SECRET",
        option_env!("AM_CLIENT_MAILRU_OAUTH_CLIENT_SECRET"),
    );
    let has_client_secret = client_secret.is_some();
    ProviderProfile {
        id: ProviderId::MailRu,
        display_name: "Mail.ru".to_owned(),
        domains: vec![
            "mail.ru".to_owned(),
            "bk.ru".to_owned(),
            "inbox.ru".to_owned(),
            "list.ru".to_owned(),
            "internet.ru".to_owned(),
        ],
        imap_host: "imap.mail.ru".to_owned(),
        imap_port: 993,
        imap_security: ImapSecurity::Tls,
        smtp_host: "smtp.mail.ru".to_owned(),
        smtp_port: 465,
        smtp_security: SmtpSecurity::Tls,
        supports_oauth2: true,
        recommended_auth: AuthType::Password,
        app_password_url: Some("https://account.mail.ru/user/2-step-auth/passwords/".to_owned()),
        app_password_hint: Some(
            "Создайте пароль для внешнего приложения в настройках безопасности Mail.ru."
                .to_owned(),
        ),
        oauth: Some(OAuthProviderConfig {
            auth_url: "https://oauth.mail.ru/login".to_owned(),
            token_url: "https://oauth.mail.ru/token".to_owned(),
            scopes: vec!["userinfo".to_owned(), "mail.imap".to_owned()],
            client_id,
            client_secret,
            has_client_secret,
            redirect_port: None,
            client_id_env: "AM_CLIENT_MAILRU_OAUTH_CLIENT_ID".to_owned(),
            default_redirect_path: "/oauth/callback".to_owned(),
            extra_auth_params: Vec::new(),
            console_url: "https://o2.mail.ru/app/".to_owned(),
            console_hint: "Зарегистрируйте приложение Mail.ru O2 и укажите Redirect URI http://127.0.0.1:<порт>/oauth/callback с фиксированным портом."
                .to_owned(),
        }),
    }
}

fn outlook_profile() -> ProviderProfile {
    let client_id = resolve_env_or_baked(
        "AM_CLIENT_OUTLOOK_OAUTH_CLIENT_ID",
        option_env!("AM_CLIENT_OUTLOOK_OAUTH_CLIENT_ID"),
    );
    let client_secret = resolve_env_or_baked(
        "AM_CLIENT_OUTLOOK_OAUTH_CLIENT_SECRET",
        option_env!("AM_CLIENT_OUTLOOK_OAUTH_CLIENT_SECRET"),
    );
    let has_client_secret = client_secret.is_some();
    ProviderProfile {
        id: ProviderId::Outlook,
        display_name: "Outlook / Microsoft 365".to_owned(),
        domains: vec![
            "outlook.com".to_owned(),
            "hotmail.com".to_owned(),
            "live.com".to_owned(),
            "msn.com".to_owned(),
            "outlook.ru".to_owned(),
            "hotmail.ru".to_owned(),
            "office365.com".to_owned(),
        ],
        imap_host: "outlook.office365.com".to_owned(),
        imap_port: 993,
        imap_security: ImapSecurity::Tls,
        smtp_host: "smtp.office365.com".to_owned(),
        smtp_port: 587,
        smtp_security: SmtpSecurity::StartTls,
        supports_oauth2: true,
        recommended_auth: AuthType::Oauth2,
        app_password_url: Some("https://account.live.com/proofs/manage/additional".to_owned()),
        app_password_hint: Some(
            "Для личных и корпоративных аккаунтов Microsoft 365 рекомендуется вход через OAuth2 (XOAUTH2)."
                .to_owned(),
        ),
        oauth: Some(OAuthProviderConfig {
            auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize".to_owned(),
            token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token".to_owned(),
            scopes: vec![
                "offline_access".to_owned(),
                "https://outlook.office.com/IMAP.AccessAsUser.All".to_owned(),
                "https://outlook.office.com/SMTP.Send".to_owned(),
            ],
            client_id,
            client_secret,
            has_client_secret,
            redirect_port: None,
            client_id_env: "AM_CLIENT_OUTLOOK_OAUTH_CLIENT_ID".to_owned(),
            default_redirect_path: "/oauth/callback".to_owned(),
            extra_auth_params: vec![("prompt".to_owned(), "select_account".to_owned())],
            console_url: "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade".to_owned(),
            console_hint: "В Microsoft Entra создайте регистрацию приложения (Public client / Native), добавьте Redirect URI http://127.0.0.1/oauth/callback."
                .to_owned(),
        }),
    }
}

/// Returns all built-in mail provider profiles in display order.
pub fn list_providers() -> Vec<ProviderProfile> {
    vec![
        gmail_profile(),
        yandex_profile(),
        mailru_profile(),
        outlook_profile(),
    ]
}

/// Looks up a built-in provider profile by its [`ProviderId`].
pub fn get_provider_by_id(id: ProviderId) -> Option<ProviderProfile> {
    match id {
        ProviderId::Gmail => Some(gmail_profile()),
        ProviderId::Yandex => Some(yandex_profile()),
        ProviderId::MailRu => Some(mailru_profile()),
        ProviderId::Outlook => Some(outlook_profile()),
        ProviderId::Custom => None,
    }
}

/// Extracts and lowercases the domain part from an email address (handles `Name <user@domain>` too).
pub fn extract_email_domain(email: &str) -> Option<String> {
    let trimmed = email.trim();
    let candidate = match (trimmed.rfind('<'), trimmed.rfind('>')) {
        (Some(open), Some(close)) if open < close => &trimmed[open + 1..close],
        _ => trimmed,
    };
    let (_, domain) = candidate.trim().rsplit_once('@')?;
    let normalized = domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() || normalized.contains(char::is_whitespace) {
        None
    } else {
        Some(normalized)
    }
}

/// Autodetects a provider profile from the recipient/sender email domain.
pub fn detect_provider_by_email(email: &str) -> Option<ProviderProfile> {
    let domain = extract_email_domain(email)?;
    if domain.ends_with(".onmicrosoft.com") {
        return Some(outlook_profile());
    }
    list_providers()
        .into_iter()
        .find(|profile| profile.domains.iter().any(|d| d == &domain))
}

/// Fallback provider detection by IMAP server hostname (useful for custom Google Workspace,
/// Microsoft 365, Yandex 360, or Mail.ru for Business domains).
pub fn detect_provider_by_host(imap_host: &str) -> Option<ProviderProfile> {
    let normalized = imap_host.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if normalized.contains("gmail.com") || normalized.contains("googlemail.com") {
        return Some(gmail_profile());
    }
    if normalized.contains("yandex.") {
        return Some(yandex_profile());
    }
    if normalized.contains("mail.ru") {
        return Some(mailru_profile());
    }
    if normalized.contains("office365.com")
        || normalized.contains("outlook.com")
        || normalized.contains("live.com")
    {
        return Some(outlook_profile());
    }
    None
}

/// Detects the provider profile using email domain first, then falling back to IMAP host.
pub fn detect_provider_for_account(email: &str, imap_host: &str) -> Option<ProviderProfile> {
    detect_provider_by_email(email).or_else(|| detect_provider_by_host(imap_host))
}

#[cfg(test)]
mod tests {
    use super::{
        ProviderId, detect_provider_by_email, detect_provider_by_host,
        detect_provider_for_account, extract_email_domain, get_provider_by_id, list_providers,
    };
    use crate::core::db::models::AuthType;
    use crate::core::imap::ImapSecurity;
    use crate::core::smtp::SmtpSecurity;

    #[test]
    fn lists_four_builtin_providers_with_expected_endpoints() {
        let providers = list_providers();
        assert_eq!(providers.len(), 4);

        let gmail = get_provider_by_id(ProviderId::Gmail).expect("gmail");
        assert_eq!(gmail.imap_host, "imap.gmail.com");
        assert_eq!(gmail.imap_port, 993);
        assert_eq!(gmail.imap_security, ImapSecurity::Tls);
        assert_eq!(gmail.smtp_host, "smtp.gmail.com");
        assert_eq!(gmail.smtp_port, 465);
        assert_eq!(gmail.smtp_security, SmtpSecurity::Tls);
        assert_eq!(gmail.recommended_auth, AuthType::Oauth2);
        assert!(gmail.supports_oauth2);

        let outlook = get_provider_by_id(ProviderId::Outlook).expect("outlook");
        assert_eq!(outlook.imap_host, "outlook.office365.com");
        assert_eq!(outlook.smtp_host, "smtp.office365.com");
        assert_eq!(outlook.smtp_port, 587);
        assert_eq!(outlook.smtp_security, SmtpSecurity::StartTls);
        assert_eq!(outlook.recommended_auth, AuthType::Oauth2);

        let yandex = get_provider_by_id(ProviderId::Yandex).expect("yandex");
        assert_eq!(yandex.imap_host, "imap.yandex.ru");
        assert_eq!(yandex.smtp_host, "smtp.yandex.ru");
        assert!(yandex.app_password_url.is_some());

        let mailru = get_provider_by_id(ProviderId::MailRu).expect("mailru");
        assert_eq!(mailru.imap_host, "imap.mail.ru");
        assert_eq!(mailru.smtp_host, "smtp.mail.ru");
        assert!(get_provider_by_id(ProviderId::Custom).is_none());
    }

    #[test]
    fn detects_provider_by_email_domains_and_aliases() {
        assert_eq!(
            extract_email_domain("Alice <Alice@YA.RU>").as_deref(),
            Some("ya.ru")
        );
        assert_eq!(
            detect_provider_by_email("user@gmail.com").map(|p| p.id),
            Some(ProviderId::Gmail)
        );
        assert_eq!(
            detect_provider_by_email("USER@GOOGLEMAIL.COM").map(|p| p.id),
            Some(ProviderId::Gmail)
        );
        assert_eq!(
            detect_provider_by_email("ivan@ya.ru").map(|p| p.id),
            Some(ProviderId::Yandex)
        );
        assert_eq!(
            detect_provider_by_email("petr@yandex.kz").map(|p| p.id),
            Some(ProviderId::Yandex)
        );
        assert_eq!(
            detect_provider_by_email("elena@bk.ru").map(|p| p.id),
            Some(ProviderId::MailRu)
        );
        assert_eq!(
            detect_provider_by_email("team@inbox.ru").map(|p| p.id),
            Some(ProviderId::MailRu)
        );
        assert_eq!(
            detect_provider_by_email("bob@hotmail.com").map(|p| p.id),
            Some(ProviderId::Outlook)
        );
        assert_eq!(
            detect_provider_by_email("cto@contoso.onmicrosoft.com").map(|p| p.id),
            Some(ProviderId::Outlook)
        );
        assert!(detect_provider_by_email("ceo@custom-company.org").is_none());
        assert!(detect_provider_by_email("not-an-email").is_none());
    }

    #[test]
    fn detects_provider_by_host_fallback_for_custom_domains() {
        assert_eq!(
            detect_provider_by_host("imap.gmail.com").map(|p| p.id),
            Some(ProviderId::Gmail)
        );
        assert_eq!(
            detect_provider_for_account("ceo@acme-corp.com", "outlook.office365.com")
                .map(|p| p.id),
            Some(ProviderId::Outlook)
        );
        assert_eq!(
            detect_provider_for_account("info@acme.ru", "imap.yandex.ru").map(|p| p.id),
            Some(ProviderId::Yandex)
        );
        assert_eq!(
            detect_provider_for_account("info@acme.ru", "imap.mail.ru").map(|p| p.id),
            Some(ProviderId::MailRu)
        );
        assert!(detect_provider_for_account("info@acme.ru", "mail.acme.ru").is_none());
    }
}
