import { useCallback, useEffect, useId, useRef, useState } from "react";
import { readSettings, type Profile } from "../lib/settingsFile";
import {
  CheckCircle2,
  ExternalLink,
  Eye,
  EyeOff,
  FileUp,
  Globe,
  KeyRound,
  Loader2,
  Shield,
  ShieldCheck,
  Sparkles,
  Trash2,
  X,
} from "lucide-react";

import {
  FALLBACK_PROVIDERS,
  buildRedirectUriPreview,
  extractEmailDomain,
  formatOAuthResultSummary,
  formatProviderSecuritySummary,
  hasOAuthClientId,
  isProviderOAuthReady,
  shortProviderLabel,
} from "../lib/providerHelpers";
import { formatCommandError, isTauriRuntime, mailApi } from "../lib/tauriApi";
import type {
  Account,
  AuthType,
  CreateAccountRequest,
  ImapSecurity,
  OAuthLoginResult,
  OAuthLoginStartResponse,
  ProviderProfile,
  SmtpSecurity,
  UpdateAccountRequest,
} from "../types/mail";

interface AccountModalProps {
  open: boolean;
  editingAccount: Account | null;
  isSubmitting: boolean;
  onCreate: (req: CreateAccountRequest) => Promise<void>;
  onUpdate: (req: UpdateAccountRequest) => Promise<void>;
  onDelete: (accountId: string) => Promise<void>;
  onRestore: (file: File) => void;
  onClose: () => void;
}

export function AccountModal({
  open,
  editingAccount,
  isSubmitting,
  onCreate,
  onUpdate,
  onDelete,
  onRestore,
  onClose,
}: AccountModalProps) {
  const dialogRef = useRef<HTMLDialogElement | null>(null);
  const headingId = useId();

  const [providers, setProviders] = useState<ProviderProfile[]>(FALLBACK_PROVIDERS);
  const [detectedProvider, setDetectedProvider] = useState<ProviderProfile | null>(null);
  const [hostsManuallyEdited, setHostsManuallyEdited] = useState(false);

  const [email, setEmail] = useState("");
  const [profiles, setProfiles] = useState<Profile[]>([]);
  const [displayName, setDisplayName] = useState("");
  const [imapHost, setImapHost] = useState("");
  const [imapPort, setImapPort] = useState("993");
  const [imapSecurity, setImapSecurity] = useState<ImapSecurity | null>(null);
  const [smtpHost, setSmtpHost] = useState("");
  const [smtpPort, setSmtpPort] = useState("465");
  const [smtpSecurity, setSmtpSecurity] = useState<SmtpSecurity | null>(null);
  const [authType, setAuthType] = useState<AuthType>("password");
  const [secret, setSecret] = useState("");
  const [showSecret, setShowSecret] = useState(false);
  const [verifyConnection, setVerifyConnection] = useState(true);

  const [oauthClientId, setOauthClientId] = useState("");
  const [oauthClientSecret, setOauthClientSecret] = useState("");
  const [oauthRedirectPort, setOauthRedirectPort] = useState("");
  const [oauthSession, setOauthSession] = useState<OAuthLoginStartResponse | null>(null);
  const [oauthResult, setOauthResult] = useState<OAuthLoginResult | null>(null);
  const [oauthPending, setOauthPending] = useState(false);

  const [error, setError] = useState<string | null>(null);

  // S/MIME / PGP crypto settings
  const [smimeCertificates, setSmimeCertificates] = useState<Array<{
    thumbprint: string;
    email: string;
    display_name: string;
    expiry: string;
    has_private_key: boolean;
  }>>([]);
  const [smimeSelectedThumbprint, setSmimeSelectedThumbprint] = useState<string | null>(null);
  const [pfxPassword, setPfxPassword] = useState("");
  const [smimeLoading, setSmimeLoading] = useState(false);
  const [smimeError, setSmimeError] = useState<string | null>(null);

  // PGP keys
  const [pgpKeys, setPgpKeys] = useState<Array<{
    fingerprint: string;
    email: string;
    display_name: string;
    expiry: string;
    can_sign: boolean;
    can_encrypt: boolean;
    has_secret_key: boolean;
  }>>([]);
  const [pgpSelectedFingerprint, setPgpSelectedFingerprint] = useState<string | null>(null);
  const [pgpLoading, setPgpLoading] = useState(false);
  const [pgpError, setPgpError] = useState<string | null>(null);

  const [showCryptoSection, setShowCryptoSection] = useState(false);

  useEffect(() => {
    if (!open || !showCryptoSection) return;
    let cancelled = false;
    setSmimeError(null);
    setPgpError(null);
    void mailApi.listSmimeCertificates().then(
      items => { if (!cancelled) setSmimeCertificates(items); },
      err => { if (!cancelled) setSmimeError(formatCommandError(err)); },
    );
    void mailApi.listPgpKeys().then(
      items => { if (!cancelled) setPgpKeys(items); },
      err => { if (!cancelled) setPgpError(formatCommandError(err)); },
    );
    return () => { cancelled = true; };
  }, [open, showCryptoSection]);

  // Crypto defaults (per-account)
  const [cryptoScheme, setCryptoScheme] = useState<number>(0); // 0=none, 1=pgp, 2=smime
  const [autoSign, setAutoSign] = useState(false);
  const [autoEncrypt, setAutoEncrypt] = useState(false);
  const [autoDecrypt, setAutoDecrypt] = useState(true);
  const [autoVerify, setAutoVerify] = useState(true);

  const openInSystemBrowser = useCallback(async (url: string) => {
    if (isTauriRuntime()) {
      try {
        await mailApi.openExternalUrl(url);
        return;
      } catch (err) {
        setError(formatCommandError(err));
        return;
      }
    }
    window.open(url, "_blank", "noopener,noreferrer");
  }, []);

  const syncOAuthFieldsFromProvider = useCallback((profile: ProviderProfile | null) => {
    if (!profile?.oauth) return;
    setOauthClientId(profile.oauth.client_id ?? "");
    setOauthRedirectPort(
      profile.oauth.redirect_port ? String(profile.oauth.redirect_port) : "",
    );
    setOauthClientSecret("");
  }, []);

  const applyProviderProfile = useCallback(
    (profile: ProviderProfile, manual = false) => {
      if (manual) {
        setSecret("");
        setOauthResult(null);
        setAuthType("password");
      }
      setDetectedProvider(profile);
      setImapHost(profile.imap_host);
      setImapPort(String(profile.imap_port));
      setImapSecurity(profile.imap_security);
      setSmtpHost(profile.smtp_host);
      setSmtpPort(String(profile.smtp_port));
      setSmtpSecurity(profile.smtp_security);
      setHostsManuallyEdited(manual);
      syncOAuthFieldsFromProvider(profile);
    },
    [syncOAuthFieldsFromProvider],
  );

  // Cancel any in-flight local OAuth callback listener when closing or resetting.
  const abortOAuthSession = useCallback(async (session: OAuthLoginStartResponse | null) => {
    if (!session || !isTauriRuntime()) return;
    try {
      await mailApi.cancelOAuthLogin(session.session_id);
    } catch {
      // Ignore already-completed sessions.
    }
  }, []);

  const reloadProviders = useCallback(async (): Promise<ProviderProfile[]> => {
    if (!isTauriRuntime()) return providers;
    try {
      const list = await mailApi.listMailProviders();
      if (list.length > 0) {
        setProviders(list);
        setDetectedProvider((prev) => {
          if (!prev) return null;
          const updated = list.find((p) => p.id === prev.id) ?? prev;
          syncOAuthFieldsFromProvider(updated);
          return updated;
        });
        return list;
      }
    } catch {
      // Keep current list if backend is unavailable.
    }
    return providers;
  }, [providers, syncOAuthFieldsFromProvider]);

  // Load backend provider registry once on open.
  useEffect(() => {
    if (!open || !isTauriRuntime()) return;
    let active = true;
    mailApi
      .listMailProviders()
      .then((list) => {
        if (active && list.length > 0) {
          setProviders(list);
        }
      })
      .catch(() => {
        // Keep FALLBACK_PROVIDERS if unavailable.
      });
    return () => {
      active = false;
    };
  }, [open]);

  // Synchronize native <dialog> showModal()/close() with `open`.
  useEffect(() => {
    const dialog = dialogRef.current;
    if (!dialog) return;
    if (open) {
      if (editingAccount) {
        setEmail(editingAccount.email);
        setDisplayName(editingAccount.display_name);
        setImapHost(editingAccount.imap_host);
        setImapPort(String(editingAccount.imap_port));
        setImapSecurity(null);
        setSmtpHost(editingAccount.smtp_host);
        setSmtpPort(String(editingAccount.smtp_port));
        setSmtpSecurity(null);
        setAuthType(editingAccount.auth_type);
        setSecret("");
        setVerifyConnection(false);
        setHostsManuallyEdited(true);
        // Load crypto settings
        setCryptoScheme(editingAccount.crypto_scheme ?? 0);
        setAutoSign(editingAccount.auto_sign ?? false);
        setAutoEncrypt(editingAccount.auto_encrypt ?? false);
        setAutoDecrypt(editingAccount.auto_decrypt ?? true);
        setAutoVerify(editingAccount.auto_verify ?? true);
        setSmimeSelectedThumbprint(editingAccount.crypto_scheme === 2 ? editingAccount.sign_cert_thumbprint ?? null : null);
        setPgpSelectedFingerprint(editingAccount.crypto_scheme === 1 ? editingAccount.sign_cert_thumbprint ?? null : null);
      } else {
        setEmail("");
        setDisplayName("");
        setImapHost("");
        setImapPort("993");
        setImapSecurity(null);
        setSmtpHost("");
        setSmtpPort("465");
        setSmtpSecurity(null);
        setAuthType("password");
        setSecret("");
        setVerifyConnection(true);
        setHostsManuallyEdited(false);
        // Reset crypto settings for new account
        setCryptoScheme(0);
        setAutoSign(false);
        setAutoEncrypt(false);
        setAutoDecrypt(true);
        setAutoVerify(true);
        setSmimeSelectedThumbprint(null);
        setPgpSelectedFingerprint(null);
      }
      setDetectedProvider(null);
      setOauthClientId("");
      setOauthClientSecret("");
      setOauthRedirectPort("");
      setOauthSession(null);
      setOauthResult(null);
      setOauthPending(false);
      setShowSecret(false);
      setError(null);
      if (!dialog.open) {
        dialog.showModal();
      }
    } else if (dialog.open) {
      dialog.close();
    }
  }, [open, editingAccount]);

  // Auto-detect mail provider from typed email domain.
  useEffect(() => {
    if (!open) return;
    const domain = extractEmailDomain(email);
    if (!domain) {
      if (!editingAccount && !hostsManuallyEdited) {
        setDetectedProvider(null);
      }
      return;
    }

    let active = true;
    const timer = window.setTimeout(async () => {
      let profile: ProviderProfile | null = null;
      if (isTauriRuntime()) {
        try {
          profile = await mailApi.detectMailProvider(email);
        } catch {
          profile = null;
        }
      }
      if (!profile) {
        profile =
          providers.find((p) =>
            domain.endsWith(".onmicrosoft.com")
              ? p.id === "outlook"
              : p.domains.includes(domain),
          ) ?? null;
      }

      if (!active || (hostsManuallyEdited && !editingAccount)) return;
      if (profile) {
        const changedProvider = detectedProvider?.id !== profile.id;
        setDetectedProvider(profile);
        if (!editingAccount && !hostsManuallyEdited) {
          applyProviderProfile(profile);
        } else if (changedProvider) {
          syncOAuthFieldsFromProvider(profile);
        }
      } else if (!editingAccount && detectedProvider) {
        setDetectedProvider(null);
        setImapHost("");
        setSmtpHost("");
        setImapSecurity(null);
        setSmtpSecurity(null);
        setAuthType("password");
        setSecret("");
      }
    }, 180);

    return () => { active = false; window.clearTimeout(timer); };
  }, [
    open,
    email,
    editingAccount,
    hostsManuallyEdited,
    providers,
    detectedProvider?.id,
    applyProviderProfile,
    syncOAuthFieldsFromProvider,
  ]);

  const handleClose = useCallback(() => {
    if (oauthSession) {
      void abortOAuthSession(oauthSession);
      setOauthSession(null);
      setOauthPending(false);
    }
    onClose();
  }, [oauthSession, abortOAuthSession, onClose]);

  const parseOptionalPort = (raw: string): number | null | "invalid" => {
    const trimmed = raw.trim();
    if (!trimmed) return null;
    const num = Number.parseInt(trimmed, 10);
    if (Number.isNaN(num) || num < 1 || num > 65535) return "invalid";
    return num;
  };

  const handleSaveOAuthAppOnly = async () => {
    if (!detectedProvider || detectedProvider.id === "custom") return;
    setError(null);
    const trimmedId = oauthClientId.trim();
    if (!trimmedId) {
      setError("Укажите OAuth2 Client ID для сохранения.");
      return;
    }
    const parsedPort = parseOptionalPort(oauthRedirectPort);
    if (parsedPort === "invalid") {
      setError("Порт callback должен быть в диапазоне 1–65535.");
      return;
    }

    try {
      const updated = await mailApi.saveOAuthProviderApp({
        provider_id: detectedProvider.id,
        client_id: trimmedId,
        client_secret: oauthClientSecret.trim() || null,
        redirect_port: parsedPort,
      });
      setDetectedProvider(updated);
      syncOAuthFieldsFromProvider(updated);
      setProviders((prev) => prev.map((p) => (p.id === updated.id ? updated : p)));
    } catch (err) {
      setError(formatCommandError(err));
    }
  };

  const handleClearOAuthApp = async () => {
    if (!detectedProvider || detectedProvider.id === "custom") return;
    setError(null);
    try {
      await mailApi.clearOAuthProviderApp(detectedProvider.id);
      await reloadProviders();
      setOauthClientId("");
      setOauthClientSecret("");
      setOauthRedirectPort("");
    } catch (err) {
      setError(formatCommandError(err));
    }
  };

  const handleStartOAuth = async () => {
    setError(null);
    setOauthResult(null);

    const providerForOAuth = detectedProvider;
    if (!hasOAuthClientId(providerForOAuth, oauthClientId)) {
      const envHint = providerForOAuth?.oauth?.client_id_env;
      setError(
        envHint
          ? `Укажите OAuth2 Client ID (достаточно один раз — он сохранится локально, либо задайте ${envHint}).`
          : "Укажите OAuth2 Client ID для запуска входа через браузер.",
      );
      return;
    }

    const parsedPort = parseOptionalPort(oauthRedirectPort);
    if (parsedPort === "invalid") {
      setError("Порт callback должен быть в диапазоне 1–65535.");
      return;
    }

    setOauthPending(true);
    try {
      const started = await mailApi.startOAuthLogin({
        email: email.trim() || null,
        provider_id: providerForOAuth?.id ?? null,
        client_id: oauthClientId.trim() || null,
        client_secret: oauthClientSecret.trim() || null,
        redirect_port: parsedPort,
        open_browser: true,
        timeout_secs: 180,
        save_client_config: true,
      });
      setOauthSession(started);

      const result = await mailApi.completeOAuthLogin(started.session_id, 190);
      setOauthSession(null);
      setOauthResult(result);
      setSecret(result.token_json);
      if (!email.trim() && result.email) {
        setEmail(result.email);
      }
      await reloadProviders();
    } catch (err) {
      setOauthSession(null);
      setError(formatCommandError(err));
    } finally {
      setOauthPending(false);
    }
  };

  const handleCancelOAuth = async () => {
    if (oauthSession) {
      await abortOAuthSession(oauthSession);
      setOauthSession(null);
    }
    setOauthPending(false);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);

    if (editingAccount && editingAccount.auth_type !== authType && !secret) {
      setError("При смене способа входа нужно заново войти в ящик.");
      return;
    }
    const parsedImapPort = Number(imapPort);
    const parsedSmtpPort = Number(smtpPort);
    if (
      !Number.isInteger(parsedImapPort) ||
      parsedImapPort < 1 ||
      parsedImapPort > 65535 ||
      !Number.isInteger(parsedSmtpPort) ||
      parsedSmtpPort < 1 ||
      parsedSmtpPort > 65535
    ) {
      setError("Порты IMAP и SMTP должны быть в диапазоне 1–65535.");
      return;
    }

    try {
      if (editingAccount) {
        await onUpdate({
          id: editingAccount.id,
          email: email.trim(),
          display_name: displayName.trim() || email.trim(),
          imap_host: imapHost.trim(),
          imap_port: parsedImapPort,
          smtp_host: smtpHost.trim(),
          smtp_port: parsedSmtpPort,
          auth_type: authType,
          secret: secret.length > 0 ? secret : null,
          imap_security: imapSecurity,
          smtp_security: smtpSecurity,
          verify_connection: verifyConnection,
          // Crypto settings
          crypto_scheme: cryptoScheme,
          auto_sign: cryptoScheme !== 0 && autoSign,
          auto_encrypt: cryptoScheme !== 0 && autoEncrypt,
          sign_cert_thumbprint: cryptoScheme === 1 ? pgpSelectedFingerprint : cryptoScheme === 2 ? smimeSelectedThumbprint : null,
          auto_decrypt: autoDecrypt,
          auto_verify: autoVerify,
        });
      } else {
        if (!secret) {
          setError(
            authType === "oauth2"
              ? "Нажмите «Войти через браузер» для авторизации или вставьте Access Token."
              : "Введите пароль или пароль приложения.",
          );
          return;
        }
        await onCreate({
          email: email.trim(),
          display_name: displayName.trim() || email.trim(),
          imap_host: imapHost.trim(),
          imap_port: parsedImapPort,
          smtp_host: smtpHost.trim(),
          smtp_port: parsedSmtpPort,
          auth_type: authType,
          secret,
          imap_security: imapSecurity,
          smtp_security: smtpSecurity,
          verify_connection: verifyConnection,
          // Crypto settings
          crypto_scheme: cryptoScheme,
          auto_sign: cryptoScheme !== 0 && autoSign,
          auto_encrypt: cryptoScheme !== 0 && autoEncrypt,
          sign_cert_thumbprint: cryptoScheme === 1 ? pgpSelectedFingerprint : cryptoScheme === 2 ? smimeSelectedThumbprint : null,
          auto_decrypt: autoDecrypt,
          auto_verify: autoVerify,
        });
      }
      handleClose();
    } catch (err) {
      setError(formatCommandError(err));
    }
  };

  const handleDelete = async () => {
    if (!editingAccount) return;
    setError(null);
    try {
      await onDelete(editingAccount.id);
      handleClose();
    } catch (err) {
      setError(formatCommandError(err));
    }
  };

  const exportPgpKey = async (fingerprint: string) => {
    try {
      const armoredKey = await mailApi.exportPgpKey(fingerprint);
      // Create download
      const blob = new Blob([armoredKey], { type: "application/pgp-keys" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `pgp-key-${fingerprint.slice(0, 16)}.asc`;
      document.body.appendChild(a);
      a.click();
      document.body.removeChild(a);
      URL.revokeObjectURL(url);
    } catch (err) {
      setError("Ошибка экспорта ключа: " + formatCommandError(err));
    }
  };

  const providerOAuthReady = isProviderOAuthReady(detectedProvider);
  const providerBadge = detectedProvider ? shortProviderLabel(detectedProvider.id) : null;
  const redirectUriPreview = buildRedirectUriPreview(detectedProvider, oauthRedirectPort);

  return (
    <dialog
      ref={dialogRef}
      onCancel={(e) => {
        e.preventDefault();
        handleClose();
      }}
      onClick={(e) => {
        if (e.target === dialogRef.current) {
          handleClose();
        }
      }}
      aria-labelledby={headingId}
      className="m-auto w-full max-w-xl rounded-xl border border-slate-700 bg-slate-900 p-0 text-slate-100 shadow-2xl"
    >
      <div className="flex items-center justify-between border-b border-slate-800 px-5 py-3.5">
        <h2 id={headingId} className="text-sm font-semibold text-slate-50">
          {editingAccount ? "Настройки ящика" : "Подключить почтовый ящик"}
        </h2>
        <button
          type="button"
          onClick={handleClose}
          aria-label="Закрыть окно"
          className="rounded-md p-1 text-slate-400 hover:bg-slate-800 hover:text-slate-100"
        >
          <X className="h-4 w-4" aria-hidden="true" />
        </button>
      </div>

      <form onSubmit={handleSubmit} className="space-y-3.5 px-5 py-4 text-xs">
        {!editingAccount && <div className="space-y-2">
          <label className="block cursor-pointer text-blue-300 hover:underline">
            Восстановить ящики и пароли из архива…
            <input hidden disabled={oauthPending || isSubmitting} type="file" accept=".ambackup" onChange={event => {
              const file = event.target.files?.[0];
              if (!file) return;
              handleClose();
              onRestore(file);
            }}/>
          </label>
          <label className="cursor-pointer text-blue-300 hover:underline">Заполнить из JSON без паролей…
            <input hidden type="file" accept=".json,application/json" onChange={async event => {
              const file = event.target.files?.[0];
              event.target.value = "";
              if (!file) return;
              try {
                const imported = await readSettings(file);
                setProfiles(imported.accounts);
                setError(imported.accounts.length ? null : "В файле нет почтовых ящиков");
              } catch (err) { setError(formatCommandError(err)); }
            }}/>
          </label>
          {profiles.length > 0 && <>
            <p className="text-amber-200">Проверьте адреса серверов перед вводом пароля. Для каждого ящика нужно войти заново.</p>
            {profiles.map(p => <button key={p.id} type="button" disabled={oauthPending}
              className="block rounded border border-slate-700 px-2 py-1 text-left hover:bg-slate-800"
              onClick={() => {
                setHostsManuallyEdited(true);
                setSecret(""); setOauthResult(null); setDetectedProvider(null);
                setEmail(p.email); setDisplayName(p.display_name); setAuthType(p.auth_type);
                setImapHost(p.imap_host); setImapPort(String(p.imap_port)); setImapSecurity(null);
                setSmtpHost(p.smtp_host); setSmtpPort(String(p.smtp_port)); setSmtpSecurity(null);
                setVerifyConnection(true);
              }}>{p.email} · {p.imap_host} / {p.smtp_host}</button>)}
          </>}
        </div>}
        <div className="flex flex-wrap items-center gap-1.5">
          <button type="button" className={`rounded-md border px-2.5 py-1 ${!detectedProvider ? "border-blue-500 bg-blue-500/15 text-blue-200" : "border-slate-700 text-slate-300"}`}
            onClick={() => {
              setHostsManuallyEdited(true);
              setDetectedProvider(null);
              setAuthType("password");
              setSecret("");
              setImapSecurity(null);
              setSmtpSecurity(null);
              setImapHost(""); setSmtpHost("");
              setImapPort("993"); setSmtpPort("465");
            }}>Свой сервер</button>
          {providers.map((provider) => {
            const selected = detectedProvider?.id === provider.id;
            return (
              <button
                key={provider.id}
                type="button"
                onClick={() => applyProviderProfile(provider, true)}
                className={`rounded-md border px-2.5 py-1 text-[11px] transition ${
                  selected
                    ? "border-blue-500 bg-blue-500/15 font-medium text-blue-200"
                    : "border-slate-700 bg-slate-950 text-slate-300 hover:border-blue-500 hover:text-blue-300"
                }`}
              >
                {shortProviderLabel(provider.id)}
              </button>
            );
          })}
        </div>

        <div className="grid grid-cols-2 gap-3">
          <div className="flex flex-col gap-1">
            <label htmlFor="acc-email" className="text-slate-300">
              Адрес почты <span aria-hidden="true">*</span>
            </label>
            <input
              id="acc-email"
              type="email"
              inputMode="email"
              autoComplete="email"
              autoCorrect="off"
              autoCapitalize="none"
              spellCheck={false}
              required
              value={email}
              onChange={(e) => {
                if (!editingAccount && !hostsManuallyEdited && extractEmailDomain(e.target.value) !== extractEmailDomain(email)) {
                  setDetectedProvider(null);
                  setImapHost(""); setSmtpHost("");
                  setImapSecurity(null); setSmtpSecurity(null);
                  setAuthType("password"); setSecret("");
                  setOauthResult(null);
                }
                setEmail(e.target.value);
              }}
              placeholder="name@company.ru"
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>

          <div className="flex flex-col gap-1">
            <label htmlFor="acc-name" className="text-slate-300">
              Отображаемое имя
            </label>
            <input
              id="acc-name"
              type="text"
              autoComplete="name"
              value={displayName}
              onChange={(e) => setDisplayName(e.target.value)}
              placeholder="Иван Петров"
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>
        </div>

        {detectedProvider && (
          <div className="flex items-start justify-between gap-2 rounded-lg border border-blue-500/30 bg-blue-950/30 px-3 py-2 text-[11px] text-blue-100">
            <div className="flex items-start gap-2">
              <Sparkles
                className="mt-0.5 h-3.5 w-3.5 shrink-0 text-blue-400"
                aria-hidden="true"
              />
              <div>
                <div className="font-medium text-blue-200">
                  Автонастройка: {detectedProvider.display_name}
                </div>
                <div className="text-slate-300">
                  {formatProviderSecuritySummary(detectedProvider)}
                </div>
              </div>
            </div>
            {(imapHost !== detectedProvider.imap_host ||
              smtpHost !== detectedProvider.smtp_host) && (
              <button
                type="button"
                onClick={() => applyProviderProfile(detectedProvider, true)}
                className="shrink-0 rounded border border-blue-400/50 bg-blue-500/20 px-2 py-0.5 text-[11px] font-medium text-blue-200 hover:bg-blue-500/30"
              >
                Применить
              </button>
            )}
          </div>
        )}

        {!detectedProvider && (
          <p className="text-slate-400">Для рабочей почты укажите серверы вашей организации. Обычно для входа нужен адрес почты и обычный пароль от ящика.</p>
        )}
        <div className="grid grid-cols-[1fr_96px] gap-3">
          <div className="flex flex-col gap-1">
            <label htmlFor="acc-imap-host" className="text-slate-300">
              Входящая почта (IMAP) <span aria-hidden="true">*</span>
            </label>
            <input
              id="acc-imap-host"
              type="text"
              autoCorrect="off"
              autoCapitalize="none"
              spellCheck={false}
              required
              value={imapHost}
              onChange={(e) => {
                setHostsManuallyEdited(true);
                setImapHost(e.target.value);
              }}
              placeholder="imap.example.com"
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>
          <div className="flex flex-col gap-1">
            <label htmlFor="acc-imap-port" className="text-slate-300">
              Порт
            </label>
            <input
              id="acc-imap-port"
              type="text"
              inputMode="numeric"
              required
              value={imapPort}
              onChange={(e) => {
                setHostsManuallyEdited(true);
                setImapPort(e.target.value);
                setImapSecurity(null);
              }}
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>
        </div>

        <div className="grid grid-cols-[1fr_96px] gap-3">
          <div className="flex flex-col gap-1">
            <label htmlFor="acc-smtp-host" className="text-slate-300">
              Исходящая почта (SMTP) <span aria-hidden="true">*</span>
            </label>
            <input
              id="acc-smtp-host"
              type="text"
              autoCorrect="off"
              autoCapitalize="none"
              spellCheck={false}
              required
              value={smtpHost}
              onChange={(e) => {
                setHostsManuallyEdited(true);
                setSmtpHost(e.target.value);
              }}
              placeholder="smtp.example.com"
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>
          <div className="flex flex-col gap-1">
            <label htmlFor="acc-smtp-port" className="text-slate-300">
              Порт
            </label>
            <input
              id="acc-smtp-port"
              type="text"
              inputMode="numeric"
              required
              value={smtpPort}
              onChange={(e) => {
                setHostsManuallyEdited(true);
                setSmtpPort(e.target.value);
                setSmtpSecurity(null);
              }}
              className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-2 text-slate-100 focus:border-blue-500 focus:outline-none"
            />
          </div>
        </div>

        {(detectedProvider?.supports_oauth2 || editingAccount?.auth_type === "oauth2") && (
          <div className="flex items-center gap-2">
            {(["password", "oauth2"] as const).map((method) => (
              <button key={method} type="button" disabled={oauthPending}
                aria-pressed={authType === method}
                onClick={() => {
                  if (authType === method) return;
                  setAuthType(method);
                  setSecret("");
                  setOauthResult(null);
                  setShowSecret(false);
                  setError(null);
                }}
                className="inline-flex items-center gap-1.5 rounded-md border border-slate-700 px-3 py-2 text-slate-300 aria-pressed:border-blue-500 aria-pressed:bg-blue-600/20 aria-pressed:text-blue-100">
                {method === "password" ? <KeyRound className="h-3.5 w-3.5" /> : <Globe className="h-3.5 w-3.5" />}
                {method === "password" ? "Пароль от почты" : "Войти через браузер"}
              </button>
            ))}
          </div>
        )}

        {authType === "oauth2" ? (
          <div className="space-y-2.5 rounded-lg border border-slate-800 bg-slate-950/70 p-3">
            {providerOAuthReady ? (
              <>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={oauthPending || isSubmitting}
                    onClick={() => void handleStartOAuth()}
                    className="inline-flex items-center gap-2 rounded-md bg-emerald-600 px-3.5 py-2 font-medium text-white transition hover:bg-emerald-500 disabled:opacity-50"
                  >
                    {oauthPending ? (
                      <Loader2 className="h-4 w-4 animate-spin" aria-hidden="true" />
                    ) : (
                      <Globe className="h-4 w-4" aria-hidden="true" />
                    )}
                    <span>
                      {oauthPending
                        ? "Ожидание входа в браузере..."
                        : providerBadge
                          ? `Войти через браузер (${providerBadge})`
                          : "Войти через браузер"}
                    </span>
                  </button>

                  {oauthPending && oauthSession && (
                    <button
                      type="button"
                      onClick={() => void handleCancelOAuth()}
                      className="rounded-md border border-slate-600 px-2.5 py-1.5 text-slate-300 hover:bg-slate-800"
                    >
                      Отменить вход
                    </button>
                  )}
                </div>

                <details className="text-[11px] text-slate-400">
                  <summary className="cursor-pointer select-none hover:text-slate-200">
                    Настройки OAuth-приложения — сохранены ({detectedProvider?.oauth?.client_id?.slice(0, 18)}…)
                  </summary>
                  <div className="mt-2 space-y-2 rounded border border-slate-800 bg-slate-900/70 p-2.5">
                    <div className="grid grid-cols-[1fr_1fr_92px] gap-2">
                      <div className="flex flex-col gap-1">
                        <label htmlFor="acc-oauth-client-id" className="text-slate-300">
                          OAuth2 Client ID
                        </label>
                        <input
                          id="acc-oauth-client-id"
                          type="text"
                          autoCorrect="off"
                          autoCapitalize="none"
                          spellCheck={false}
                          value={oauthClientId}
                          onChange={(e) => setOauthClientId(e.target.value)}
                          className="rounded border border-slate-700 bg-slate-950 px-2 py-1 text-slate-100 focus:border-blue-500 focus:outline-none"
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <label htmlFor="acc-oauth-client-secret" className="text-slate-300">
                          {detectedProvider?.oauth?.has_client_secret
                            ? "Client Secret (сохранён)"
                            : "Client Secret (опц.)"}
                        </label>
                        <input
                          id="acc-oauth-client-secret"
                          type="password"
                          value={oauthClientSecret}
                          onChange={(e) => setOauthClientSecret(e.target.value)}
                          placeholder={
                            detectedProvider?.oauth?.has_client_secret ? "••••••" : "Необязательно"
                          }
                          className="rounded border border-slate-700 bg-slate-950 px-2 py-1 text-slate-100 focus:border-blue-500 focus:outline-none"
                        />
                      </div>
                      <div className="flex flex-col gap-1">
                        <label htmlFor="acc-oauth-port" className="text-slate-300">
                          Порт (опц.)
                        </label>
                        <input
                          id="acc-oauth-port"
                          type="text"
                          inputMode="numeric"
                          value={oauthRedirectPort}
                          onChange={(e) => setOauthRedirectPort(e.target.value)}
                          placeholder="auto"
                          className="rounded border border-slate-700 bg-slate-950 px-2 py-1 text-slate-100 focus:border-blue-500 focus:outline-none"
                        />
                      </div>
                    </div>
                    <div className="flex items-center justify-between">
                      <span className="text-[10px] text-slate-400">
                        Redirect URI: <code>{redirectUriPreview}</code>
                      </span>
                      <div className="flex items-center gap-2">
                        <button
                          type="button"
                          onClick={() => void handleSaveOAuthAppOnly()}
                          className="rounded border border-slate-600 px-2 py-1 text-[11px] text-slate-200 hover:bg-slate-800"
                        >
                          Обновить
                        </button>
                        <button
                          type="button"
                          onClick={() => void handleClearOAuthApp()}
                          className="rounded border border-rose-500/40 px-2 py-1 text-[11px] text-rose-300 hover:bg-rose-950/60"
                        >
                          Сбросить
                        </button>
                      </div>
                    </div>
                  </div>
                </details>
              </>
            ) : (
              <>
                <div className="space-y-1 text-[11px] text-slate-300">
                  <div className="font-medium text-slate-100">
                    Однократная настройка OAuth2 для браузерного входа
                  </div>
                  <p className="text-slate-400">
                    Провайдер требует зарегистрированный <code className="text-slate-300">Client ID</code> (вводится один раз и сохраняется в приложении).{" "}
                    {detectedProvider?.oauth?.console_hint ??
                      "Укажите Client ID и при необходимости фиксированный порт callback."}
                  </p>
                  {detectedProvider?.oauth?.console_url && (
                    <div className="flex flex-wrap items-center gap-3 pt-0.5">
                      <button
                        type="button"
                        onClick={() =>
                          void openInSystemBrowser(detectedProvider.oauth!.console_url)
                        }
                        className="inline-flex items-center gap-1 font-medium text-blue-400 underline hover:text-blue-300"
                      >
                        <span>Открыть консоль разработчика ({providerBadge})</span>
                        <ExternalLink className="h-3 w-3" aria-hidden="true" />
                      </button>
                      <span className="text-[10px] text-slate-400">
                        Redirect URI: <code className="text-slate-300">{redirectUriPreview}</code>
                      </span>
                    </div>
                  )}
                </div>

                <div className="grid grid-cols-[1fr_1fr_92px] gap-2">
                  <div className="flex flex-col gap-1">
                    <label htmlFor="acc-oauth-client-id" className="text-slate-300">
                      OAuth2 Client ID *
                    </label>
                    <input
                      id="acc-oauth-client-id"
                      type="text"
                      autoCorrect="off"
                      autoCapitalize="none"
                      spellCheck={false}
                      value={oauthClientId}
                      onChange={(e) => setOauthClientId(e.target.value)}
                      placeholder={
                        detectedProvider?.oauth?.client_id_env ?? "Client ID приложения"
                      }
                      className="rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <label htmlFor="acc-oauth-client-secret" className="text-slate-300">
                      Client Secret (опц.)
                    </label>
                    <input
                      id="acc-oauth-client-secret"
                      type="password"
                      value={oauthClientSecret}
                      onChange={(e) => setOauthClientSecret(e.target.value)}
                      placeholder="Если требуется"
                      className="rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                  <div className="flex flex-col gap-1">
                    <label htmlFor="acc-oauth-port" className="text-slate-300">
                      Порт (опц.)
                    </label>
                    <input
                      id="acc-oauth-port"
                      type="text"
                      inputMode="numeric"
                      value={oauthRedirectPort}
                      onChange={(e) => setOauthRedirectPort(e.target.value)}
                      placeholder="auto"
                      className="rounded-md border border-slate-700 bg-slate-900 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                    />
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    disabled={oauthPending || isSubmitting}
                    onClick={() => void handleStartOAuth()}
                    className="inline-flex items-center gap-1.5 rounded-md bg-emerald-600 px-3 py-1.5 font-medium text-white transition hover:bg-emerald-500 disabled:opacity-50"
                  >
                    {oauthPending ? (
                      <Loader2 className="h-3.5 w-3.5 animate-spin" aria-hidden="true" />
                    ) : (
                      <ShieldCheck className="h-3.5 w-3.5" aria-hidden="true" />
                    )}
                    <span>
                      {oauthPending
                        ? "Ожидание браузера..."
                        : "Сохранить и войти через браузер"}
                    </span>
                  </button>

                  {oauthPending && oauthSession && (
                    <button
                      type="button"
                      onClick={() => void handleCancelOAuth()}
                      className="rounded-md border border-slate-600 px-2.5 py-1.5 text-slate-300 hover:bg-slate-800"
                    >
                      Отменить вход
                    </button>
                  )}
                </div>
              </>
            )}

            {oauthPending && oauthSession && (
              <div className="space-y-1 rounded border border-amber-500/30 bg-amber-950/30 px-2.5 py-2 text-[11px] text-amber-100">
                <div>
                  Завершите вход в открывшемся окне браузера (callback{" "}
                  <code className="text-amber-200">{oauthSession.redirect_uri}</code>).
                </div>
                <button
                  type="button"
                  onClick={() => void openInSystemBrowser(oauthSession.auth_url)}
                  className="inline-flex items-center gap-1 text-blue-300 underline hover:text-blue-200"
                >
                  <span>Открыть ссылку авторизации повторно в браузере</span>
                  <ExternalLink className="h-3 w-3" aria-hidden="true" />
                </button>
              </div>
            )}

            {oauthResult && (
              <div className="flex items-center gap-1.5 rounded border border-emerald-500/40 bg-emerald-950/40 px-2.5 py-1.5 text-[11px] text-emerald-200">
                <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" aria-hidden="true" />
                <span>{formatOAuthResultSummary(oauthResult)}</span>
              </div>
            )}

            <details className="text-[11px] text-slate-400">
              <summary className="cursor-pointer select-none hover:text-slate-200">
                Или вставить Access Token / JSON-токен вручную
              </summary>
              <div className="relative mt-2">
                <input
                  id="acc-secret"
                  type={showSecret ? "text" : "password"}
                  value={secret}
                  onChange={(e) => setSecret(e.target.value)}
                  placeholder="Access Token или OAuthTokenSet JSON (сохраняется в Keyring ОС)"
                  className="w-full rounded-md border border-slate-700 bg-slate-900 py-1.5 pr-9 pl-2.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
                <button
                  type="button"
                  onClick={() => setShowSecret((v) => !v)}
                  aria-pressed={showSecret}
                  aria-label={showSecret ? "Скрыть токен" : "Показать токен"}
                  className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-1 text-slate-400 hover:text-slate-100"
                >
                  {showSecret ? (
                    <EyeOff className="h-3.5 w-3.5" aria-hidden="true" />
                  ) : (
                    <Eye className="h-3.5 w-3.5" aria-hidden="true" />
                  )}
                </button>
              </div>
            </details>
          </div>
        ) : (
          <div className="space-y-2">
            <div className="flex flex-col gap-1">
              <label htmlFor="acc-secret" className="text-slate-300">
                {editingAccount
                  ? "Новый пароль (оставьте поле пустым, чтобы сохранить текущий)"
                  : "Пароль от почты *"}
              </label>
              <div className="relative">
                <input
                  id="acc-secret"
                  type={showSecret ? "text" : "password"}
                  autoComplete="current-password"
                  required={!editingAccount}
                  value={secret}
                  onChange={(e) => setSecret(e.target.value)}
                  placeholder="Введите пароль от ящика"
                  className="w-full rounded-md border border-slate-700 bg-slate-950 py-2 pr-9 pl-2.5 text-slate-100 focus:border-blue-500 focus:outline-none"
                />
                <button
                  type="button"
                  onClick={() => setShowSecret((v) => !v)}
                  aria-pressed={showSecret}
                  aria-label={showSecret ? "Скрыть пароль" : "Показать пароль"}
                  className="absolute top-1/2 right-2 -translate-y-1/2 rounded p-1 text-slate-400 hover:text-slate-100"
                >
                  {showSecret ? (
                    <EyeOff className="h-4 w-4" aria-hidden="true" />
                  ) : (
                    <Eye className="h-4 w-4" aria-hidden="true" />
                  )}
                </button>
              </div>
            </div>

            {detectedProvider?.app_password_url && (
              <details className="rounded-md border border-slate-800 bg-slate-950/70 px-3 py-2 text-[11px] text-slate-300">
                <summary className="cursor-pointer">Если сервис требует отдельный пароль приложения</summary>
                {detectedProvider.app_password_hint && (
                  <p className="mb-1">{detectedProvider.app_password_hint}</p>
                )}
                <button
                  type="button"
                  onClick={() => void openInSystemBrowser(detectedProvider.app_password_url!)}
                  className="inline-flex items-center gap-1 font-medium text-blue-400 underline hover:text-blue-300"
                >
                  <span>Создать пароль приложения ({providerBadge})</span>
                  <ExternalLink className="h-3 w-3" aria-hidden="true" />
                </button>
              </details>
            )}
          </div>
        )}

        {/* S/MIME / PGP Certificates & Keys Section */}
        <details
          className="group rounded-lg border border-slate-800 bg-slate-950/50 px-3 py-2.5"
          open={showCryptoSection}
          onToggle={event => setShowCryptoSection(event.currentTarget.open)}
        >
          <summary className="flex items-center justify-between cursor-pointer select-none text-slate-100 hover:text-slate-50">
            <div className="flex items-center gap-2">
              <Shield className="h-4.5 w-4.5 text-slate-400 group-open:text-blue-400 transition-colors" aria-hidden="true" />
              <span className="font-medium">Сертификаты и ключи (S/MIME, PGP)</span>
            </div>
            <span className="text-[10px] text-slate-400 group-open:hidden">Развернуть</span>
            <span className="hidden text-[10px] text-slate-400 group-open:inline">Свернуть</span>
          </summary>

          <div className="mt-3 space-y-3">
            {/* S/MIME Section */}
            <div className="rounded-lg border border-slate-800 bg-slate-900/50 p-3 space-y-2">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-1.5">
                  <FileUp className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
                  <span className="font-medium text-slate-100">S/MIME сертификаты</span>
                </div>
              </div>

              <div className="space-y-2 text-[11px] text-slate-300">
                <p>Личный сертификат с ключом (.p12 или .pfx) будет добавлен в «Личное», сертификат получателя (.cer или .crt) — в «Другие пользователи» текущей учётной записи Windows.</p>
                <input type="password" autoComplete="new-password" placeholder="Пароль PFX перед выбором файла"
                  aria-label="Пароль сертификата PFX" value={pfxPassword}
                  onChange={event => setPfxPassword(event.target.value)}
                  className="w-full rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5" />
                <input
                  type="file"
                  accept=".p12,.pfx,.cer,.crt"
                  disabled={smimeLoading || isSubmitting}
                  onChange={async (e) => {
                    const file = e.target.files?.[0];
                    if (!file) return;
                    e.target.value = "";
                    setSmimeLoading(true);
                    setSmimeError(null);
                    try {
                      const arrayBuffer = await file.arrayBuffer();
                      const uint8Array = new Uint8Array(arrayBuffer);
                      await mailApi.importSmimeCertificate(uint8Array, pfxPassword);
                      // Refresh certificate list
                      const certs = await mailApi.listSmimeCertificates();
                      setSmimeCertificates(certs);
                    } catch (err) {
                      setSmimeError(formatCommandError(err));
                    } finally {
                      setPfxPassword("");
                      setSmimeLoading(false);
                    }
                  }}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none disabled:opacity-50 cursor-pointer"
                />

                {smimeError && (
                  <p className="text-rose-300">{smimeError}</p>
                )}

                {smimeCertificates.length > 0 && (
                  <div className="space-y-1.5">
                    <p className="font-medium text-slate-100">Сертификат для подписи</p>
                    <button type="button" onClick={() => setSmimeSelectedThumbprint(null)}>Выбирать автоматически</button>
                    <div className="space-y-1 max-h-48 overflow-y-auto pr-1">
                      {smimeCertificates.map((cert) => (
                        <label
                          key={cert.thumbprint}
                          className={`flex items-center gap-2 rounded-md border px-2 py-1.5 transition cursor-pointer ${
                            smimeSelectedThumbprint === cert.thumbprint
                              ? "border-blue-500 bg-blue-500/15"
                              : "border-slate-700 hover:border-slate-600"
                          }`}
                        >
                          <input
                            type="radio"
                            name="smime-cert"
                            disabled={!cert.has_private_key || cert.email.toLowerCase() !== email.trim().toLowerCase()}
                            checked={smimeSelectedThumbprint === cert.thumbprint}
                            onChange={() => setSmimeSelectedThumbprint(cert.thumbprint)}
                            className="h-3.5 w-3.5 accent-blue-500"
                          />
                          <div className="flex-1 min-w-0 text-left">
                            <p className="text-slate-100 truncate">{cert.email}</p>
                            <p className="text-[10px] text-slate-400 truncate">
                              {cert.display_name} · истекает {cert.expiry}
                              <span className="block whitespace-normal break-all font-mono">{cert.thumbprint}</span>
                              {cert.has_private_key ? " · с ключом" : " · только публичный"}
                            </p>
                          </div>
                        </label>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            </div>

            {/* PGP Section */}
            <div className="rounded-lg border border-slate-800 bg-slate-900/50 p-3 space-y-2">
              <div className="flex items-center justify-between">
                <div className="flex items-center gap-1.5">
                  <KeyRound className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
                  <span className="font-medium text-slate-100">PGP ключи (OpenPGP)</span>
                </div>
              </div>

              <div className="space-y-2 text-[11px] text-slate-300">
                <p>Для OpenPGP установите Gpg4win. Сверьте отпечатки и подтвердите доверие в Kleopatra. Импортируйте публичный или секретный ключ из файла <code className="text-slate-200">.asc</code>, <code className="text-slate-200">.gpg</code> или <code className="text-slate-200">.pgp</code> (ASCII-armored или бинарный).</p>

                <input
                  type="file"
                  accept=".asc,.gpg,.pgp"
                  disabled={pgpLoading || isSubmitting}
                  onChange={async (e) => {
                    const file = e.target.files?.[0];
                    if (!file) return;
                    e.target.value = "";
                    setPgpLoading(true);
                    setPgpError(null);
                    try {
                      const arrayBuffer = await file.arrayBuffer();
                      const uint8Array = new Uint8Array(arrayBuffer);
                      await mailApi.importPgpKey(uint8Array);
                      // Refresh key list
                      const keys = await mailApi.listPgpKeys();
                      setPgpKeys(keys);
                    } catch (err) {
                      setPgpError(formatCommandError(err));
                    } finally {
                      setPgpLoading(false);
                    }
                  }}
                  className="rounded-md border border-slate-700 bg-slate-950 px-2.5 py-1.5 text-slate-100 focus:border-blue-500 focus:outline-none disabled:opacity-50 cursor-pointer"
                />

                {pgpError && (
                  <p className="text-rose-300">{pgpError}</p>
                )}

                {pgpKeys.length > 0 && (
                  <div className="space-y-1.5">
                    <p className="font-medium text-slate-100">Ключ для подписи</p>
                    <button type="button" onClick={() => setPgpSelectedFingerprint(null)}>Выбирать автоматически</button>
                    <div className="space-y-1 max-h-48 overflow-y-auto pr-1">
                      {pgpKeys.map((key) => (
                        <label
                          key={key.fingerprint + key.email}
                          className={`flex items-center gap-2 rounded-md border px-2 py-1.5 transition cursor-pointer ${
                            pgpSelectedFingerprint === key.fingerprint
                              ? "border-blue-500 bg-blue-500/15"
                              : "border-slate-700 hover:border-slate-600"
                          }`}
                        >
                          <input
                            type="radio"
                            name="pgp-key"
                            disabled={!key.can_sign || key.email.toLowerCase() !== email.trim().toLowerCase()}
                            checked={pgpSelectedFingerprint === key.fingerprint}
                            onChange={() => setPgpSelectedFingerprint(key.fingerprint)}
                            className="h-3.5 w-3.5 accent-blue-500"
                          />
                          <div className="flex-1 min-w-0 text-left">
                            <p className="text-slate-100 truncate">{key.email}</p>
                            <p className="text-[10px] text-slate-400 truncate">
                              {key.display_name}
                              <span className="block whitespace-normal break-all font-mono">{key.fingerprint.toUpperCase()}</span>
                              {key.has_secret_key ? " · секретный" : " · публичный"}
                              {key.can_sign ? " · подпись" : ""}
                              {key.can_encrypt ? " · шифрование" : ""}
                              {key.expiry && ` · истекает ${key.expiry}`}
                            </p>
                          </div>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.preventDefault();
                              e.stopPropagation();
                              exportPgpKey(key.fingerprint);
                            }}
                            className="text-slate-400 hover:text-blue-300 text-[10px]"
                            title="Экспортировать публичный ключ"
                          >
                            Экспорт
                          </button>
                        </label>
                      ))}
                    </div>
                  </div>
                )}
              </div>
            </div>

            {/* Crypto Defaults Section */}
            <div className="rounded-lg border border-slate-800 bg-slate-900/50 p-3 space-y-3">
              <div className="flex items-center gap-1.5">
                <Shield className="h-3.5 w-3.5 text-slate-400" aria-hidden="true" />
                <span className="font-medium text-slate-100">Настройки шифрования и подписи по умолчанию</span>
              </div>

              <div className="space-y-3 text-[11px] text-slate-300">
                {/* Default crypto scheme */}
                <div className="space-y-1.5">
                  <label className="block text-slate-100 font-medium">Стандарт криптозащиты по умолчанию</label>
                  <div className="flex flex-wrap gap-2">
                    {[
                      { value: 0, label: "Нет", desc: "Обычная почта без шифрования" },
                      { value: 2, label: "S/MIME", desc: "Стандарт корпоративной почты" },
                      { value: 1, label: "PGP", desc: "OpenPGP (импорт ключей)" },
                    ].map((opt) => (
                      <label
                        key={opt.value}
                        className={`inline-flex items-center gap-1.5 rounded-md border px-2.5 py-1.5 cursor-pointer transition ${
                          cryptoScheme === opt.value
                            ? "border-blue-500 bg-blue-500/15 text-blue-100"
                            : "border-slate-700 hover:border-slate-600 text-slate-200"
                        }`}
                      >
                        <input
                          type="radio"
                          name="crypto-scheme"
                          value={opt.value}
                          checked={cryptoScheme === opt.value}
                          onChange={() => setCryptoScheme(opt.value)}
                          className="h-3.5 w-3.5 accent-blue-500"
                        />
                        <div className="flex flex-col">
                          <span className="font-medium">{opt.label}</span>
                          <span className="text-[10px] text-slate-400">{opt.desc}</span>
                        </div>
                      </label>
                    ))}
                  </div>
                </div>

                {/* Auto-sign */}
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={cryptoScheme === 0}
                    checked={cryptoScheme !== 0 && autoSign}
                    onChange={(e) => setAutoSign(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                  />
                  <span className="text-slate-100">Автоматически подписывать исходящие письма</span>
                </label>

                {/* Auto-encrypt */}
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    disabled={cryptoScheme === 0}
                    checked={cryptoScheme !== 0 && autoEncrypt}
                    onChange={(e) => setAutoEncrypt(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                  />
                  <span className="text-slate-100">Автоматически шифровать исходящие письма (без подходящих ключей отправка остановится)</span>
                </label>

                {/* Auto-decrypt */}
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={autoDecrypt}
                    onChange={(e) => setAutoDecrypt(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                  />
                  <span className="text-slate-100">Автоматически расшифровывать входящие зашифрованные письма</span>
                </label>

                {/* Auto-verify */}
                <label className="inline-flex items-center gap-1.5 cursor-pointer">
                  <input
                    type="checkbox"
                    checked={autoVerify}
                    onChange={(e) => setAutoVerify(e.target.checked)}
                    className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
                  />
                  <span className="text-slate-100">Автоматически проверять цифровые подписи входящих писем</span>
                </label>
              </div>
            </div>
          </div>
        </details>

        <div className="flex items-center gap-2 pt-1">
          <input
            id="acc-verify"
            type="checkbox"
            checked={verifyConnection}
            onChange={(e) => setVerifyConnection(e.target.checked)}
            className="h-3.5 w-3.5 rounded border-slate-600 accent-blue-500"
          />
          <label htmlFor="acc-verify" className="text-slate-300">
            Проверить IMAP и SMTP подключение перед сохранением
          </label>
        </div>

        {error && (
          <div
            role="alert"
            className="rounded-md border border-rose-500/40 bg-rose-950/60 px-3 py-2 text-rose-200"
          >
            {error}
          </div>
        )}

        <div className="flex items-center justify-between border-t border-slate-800 pt-3">
          {editingAccount ? (
            <button
              type="button"
              onClick={() => void handleDelete()}
              disabled={isSubmitting || oauthPending}
              className="inline-flex items-center gap-1.5 rounded-md border border-rose-500/40 px-3 py-1.5 font-medium text-rose-300 transition hover:bg-rose-950/60 disabled:opacity-50"
            >
              <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Удалить аккаунт</span>
            </button>
          ) : (
            <span />
          )}

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={handleClose}
              className="rounded-md border border-slate-700 px-3 py-1.5 font-medium text-slate-300 hover:bg-slate-800"
            >
              Отмена
            </button>
            <button
              type="submit"
              disabled={isSubmitting || oauthPending}
              className="rounded-md bg-blue-600 px-4 py-1.5 font-medium text-white transition hover:bg-blue-500 disabled:opacity-50"
            >
              {isSubmitting
                ? "Проверка..."
                : editingAccount
                  ? "Сохранить"
                  : "Подключить"}
            </button>
          </div>
        </div>
      </form>
    </dialog>
  );
}
