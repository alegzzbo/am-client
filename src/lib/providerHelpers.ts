import type {
  ImapSecurity,
  OAuthLoginResult,
  ProviderId,
  ProviderProfile,
  SmtpSecurity,
} from "../types/mail";

export const FALLBACK_PROVIDERS: ProviderProfile[] = [
  {
    id: "gmail",
    display_name: "Gmail / Google Workspace",
    domains: ["gmail.com", "googlemail.com"],
    imap_host: "imap.gmail.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.gmail.com",
    smtp_port: 465,
    smtp_security: "tls",
    supports_oauth2: true,
    recommended_auth: "oauth2",
    app_password_url: "https://myaccount.google.com/apppasswords",
    app_password_hint:
      "Включите двухфакторную аутентификацию Google и создайте 16-значный пароль приложения.",
    oauth: {
      auth_url: "https://accounts.google.com/o/oauth2/v2/auth",
      token_url: "https://oauth2.googleapis.com/token",
      scopes: ["https://mail.google.com/", "openid", "email", "profile"],
      client_id: null,
      has_client_secret: false,
      redirect_port: null,
      client_id_env: "AM_CLIENT_GMAIL_OAUTH_CLIENT_ID",
      default_redirect_path: "/oauth/callback",
      extra_auth_params: [
        ["access_type", "offline"],
        ["prompt", "consent"],
      ],
      console_url: "https://console.cloud.google.com/apis/credentials",
      console_hint:
        "Создайте OAuth Client ID с типом «Desktop app» (или «Приложение для ПК») и добавьте в тестовые пользователи свой Gmail.",
    },
  },
  {
    id: "yandex",
    display_name: "Яндекс Почта",
    domains: ["yandex.ru", "yandex.com", "yandex.by", "yandex.kz", "yandex.ua", "ya.ru"],
    imap_host: "imap.yandex.ru",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.yandex.ru",
    smtp_port: 465,
    smtp_security: "tls",
    supports_oauth2: true,
    recommended_auth: "password",
    app_password_url: "https://id.yandex.ru/security/app-passwords",
    app_password_hint:
      "Включите IMAP в настройках Яндекс Почты и создайте пароль приложения «Почта».",
    oauth: {
      auth_url: "https://oauth.yandex.ru/authorize",
      token_url: "https://oauth.yandex.ru/token",
      scopes: ["mail:imap_full", "mail:smtp"],
      client_id: null,
      has_client_secret: false,
      redirect_port: null,
      client_id_env: "AM_CLIENT_YANDEX_OAUTH_CLIENT_ID",
      default_redirect_path: "/oauth/callback",
      extra_auth_params: [["force_confirm", "yes"]],
      console_url: "https://oauth.yandex.ru/client/new",
      console_hint:
        "Создайте приложение Яндекс ID с правами mail:imap_full и mail:smtp; укажите Redirect URI http://127.0.0.1:<порт>/oauth/callback и фиксированный порт.",
    },
  },
  {
    id: "mail_ru",
    display_name: "Mail.ru",
    domains: ["mail.ru", "bk.ru", "inbox.ru", "list.ru", "internet.ru"],
    imap_host: "imap.mail.ru",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.mail.ru",
    smtp_port: 465,
    smtp_security: "tls",
    supports_oauth2: true,
    recommended_auth: "password",
    app_password_url: "https://account.mail.ru/user/2-step-auth/passwords/",
    app_password_hint:
      "Создайте пароль для внешнего приложения в настройках безопасности Mail.ru.",
    oauth: {
      auth_url: "https://oauth.mail.ru/login",
      token_url: "https://oauth.mail.ru/token",
      scopes: ["userinfo", "mail.imap"],
      client_id: null,
      has_client_secret: false,
      redirect_port: null,
      client_id_env: "AM_CLIENT_MAILRU_OAUTH_CLIENT_ID",
      default_redirect_path: "/oauth/callback",
      extra_auth_params: [],
      console_url: "https://o2.mail.ru/app/",
      console_hint:
        "Зарегистрируйте приложение Mail.ru O2 и укажите Redirect URI http://127.0.0.1:<порт>/oauth/callback с фиксированным портом.",
    },
  },
  {
    id: "outlook",
    display_name: "Outlook / Microsoft 365",
    domains: [
      "outlook.com",
      "hotmail.com",
      "live.com",
      "msn.com",
      "outlook.ru",
      "hotmail.ru",
      "office365.com",
    ],
    imap_host: "outlook.office365.com",
    imap_port: 993,
    imap_security: "tls",
    smtp_host: "smtp.office365.com",
    smtp_port: 587,
    smtp_security: "start_tls",
    supports_oauth2: true,
    recommended_auth: "oauth2",
    app_password_url: "https://account.live.com/proofs/manage/additional",
    app_password_hint:
      "Для личных и корпоративных аккаунтов Microsoft 365 рекомендуется вход через OAuth2 (XOAUTH2).",
    oauth: {
      auth_url: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize",
      token_url: "https://login.microsoftonline.com/common/oauth2/v2.0/token",
      scopes: [
        "offline_access",
        "https://outlook.office.com/IMAP.AccessAsUser.All",
        "https://outlook.office.com/SMTP.Send",
      ],
      client_id: null,
      has_client_secret: false,
      redirect_port: null,
      client_id_env: "AM_CLIENT_OUTLOOK_OAUTH_CLIENT_ID",
      default_redirect_path: "/oauth/callback",
      extra_auth_params: [["prompt", "select_account"]],
      console_url:
        "https://portal.azure.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
      console_hint:
        "В Microsoft Entra создайте регистрацию приложения (Public client / Native), добавьте Redirect URI http://127.0.0.1/oauth/callback.",
    },
  },
];

export function extractEmailDomain(email: string): string | null {
  const trimmed = email.trim();
  const at = trimmed.lastIndexOf("@");
  if (at < 0 || at === trimmed.length - 1) return null;
  const domain = trimmed.slice(at + 1).replace(/\.+$/, "").toLowerCase();
  if (!domain || /\s/.test(domain)) return null;
  return domain;
}

export function matchProviderFromList(
  email: string,
  providers: ProviderProfile[],
): ProviderProfile | null {
  const domain = extractEmailDomain(email);
  if (!domain) return null;
  if (domain.endsWith(".onmicrosoft.com")) {
    return providers.find((p) => p.id === "outlook") ?? null;
  }
  return providers.find((p) => p.domains.includes(domain)) ?? null;
}

export function formatSecurityLabel(sec: ImapSecurity | SmtpSecurity): string {
  switch (sec) {
    case "tls":
      return "TLS";
    case "start_tls":
      return "STARTTLS";
    case "plain":
      return "Без шифрования";
  }
}

export function formatProviderSecuritySummary(provider: ProviderProfile): string {
  return `IMAP ${provider.imap_host}:${provider.imap_port} (${formatSecurityLabel(provider.imap_security)}) · SMTP ${provider.smtp_host}:${provider.smtp_port} (${formatSecurityLabel(provider.smtp_security)})`;
}

export function isProviderOAuthReady(provider: ProviderProfile | null): boolean {
  return Boolean(provider?.oauth?.client_id && provider.oauth.client_id.trim().length > 0);
}

export function hasOAuthClientId(
  provider: ProviderProfile | null,
  customClientId: string,
): boolean {
  if (customClientId.trim().length > 0) return true;
  return isProviderOAuthReady(provider);
}

export function buildRedirectUriPreview(
  provider: ProviderProfile | null,
  portStr: string,
): string {
  const path = provider?.oauth?.default_redirect_path || "/oauth/callback";
  const parsed = Number.parseInt(portStr.trim(), 10);
  if (!Number.isNaN(parsed) && parsed >= 1 && parsed <= 65535) {
    return `http://127.0.0.1:${parsed}${path}`;
  }
  if (provider?.oauth?.redirect_port) {
    return `http://127.0.0.1:${provider.oauth.redirect_port}${path}`;
  }
  return `http://127.0.0.1${path}`;
}

export function shortProviderLabel(id: ProviderId): string {
  switch (id) {
    case "gmail":
      return "Gmail";
    case "yandex":
      return "Яндекс";
    case "mail_ru":
      return "Mail.ru";
    case "outlook":
      return "Outlook";
    case "custom":
      return "Custom";
  }
}

export function formatOAuthResultSummary(result: OAuthLoginResult): string {
  const refreshNote = result.has_refresh_token
    ? "с автообновлением (refresh_token)"
    : "без refresh_token";
  if (!result.expires_at_ts) {
    return `Токен OAuth2 получен (${refreshNote})`;
  }
  const dt = new Date(result.expires_at_ts * 1000);
  const hh = String(dt.getHours()).padStart(2, "0");
  const mm = String(dt.getMinutes()).padStart(2, "0");
  return `Токен OAuth2 получен (${refreshNote}, действует до ${hh}:${mm})`;
}
