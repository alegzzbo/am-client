//! User-initiated mailbox migration. Only authenticated ciphertext crosses IPC.
mod archive;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

use super::MailService;
use crate::core::{
    db::{
        accounts::{self, OAuthProviderAppRecord},
        folders,
        models::{AuthType, NewAccount, NewFolder},
    },
    error::{CoreError, CoreResult},
    oauth::OAuthTokenSet,
    providers::get_provider_by_id,
    secrets::credential_key,
    settings::{self, Profile, Settings},
};

#[derive(Serialize, Deserialize)]
struct Login {
    kind: AuthType,
    value: String,
}

impl Drop for Login {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[derive(Serialize, Deserialize)]
struct Payload<T> {
    settings: T,
    logins: HashMap<String, Login>,
}

#[derive(Serialize)]
pub(crate) struct Exported {
    archive: String,
    requires_login: Vec<String>,
}

#[derive(Default, Serialize)]
pub(crate) struct Restored {
    added: usize,
    existing: usize,
    requires_login: Vec<String>,
}

// Only public-client refresh tokens for the original built-in provider.
// Never move developer secrets, live access tokens or user-specified token URLs.
fn portable_login(
    profile: &Profile,
    login: Login,
    apps: &[OAuthProviderAppRecord],
) -> Option<Login> {
    if login.kind != profile.auth_type || login.value.is_empty() {
        return None;
    }
    if login.kind == AuthType::Password {
        return Some(login);
    }
    // A manually pasted token set may carry extra binding information which
    // the regular OAuthTokenSet compatibility parser ignores.
    #[derive(Deserialize)]
    struct Constraints {
        token_type: String,
        cnf: Option<serde::de::IgnoredAny>,
    }
    let constraints: Constraints = serde_json::from_str(&login.value).ok()?;
    if constraints.cnf.is_some() || !constraints.token_type.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let mut tokens = OAuthTokenSet::from_secret_str(&login.value)?;
    tokens.access_token.zeroize();
    let refresh = Zeroizing::new(tokens.refresh_token.take()?);
    let provider = get_provider_by_id(tokens.provider_id?)?;
    let oauth = provider.oauth?;
    let client = tokens.client_id.as_deref()?;
    if refresh.trim().is_empty()
        || client.trim().is_empty()
        || tokens.token_url.as_deref() != Some(oauth.token_url.as_str())
        || tokens
            .email
            .as_deref()
            .is_some_and(|email| !email.eq_ignore_ascii_case(&profile.email))
        || !provider.imap_host.eq_ignore_ascii_case(&profile.imap_host)
        || !provider.smtp_host.eq_ignore_ascii_case(&profile.smtp_host)
        || provider.imap_port != profile.imap_port
        || provider.smtp_port != profile.smtp_port
        || oauth.has_client_secret
        || apps.iter().any(|a| {
            a.provider_id == provider.id.as_str() && (a.has_client_secret || a.client_id != client)
        })
    {
        return None;
    }
    tokens.expires_at_ts = Some(0); // resolve_valid_access_token refreshes on first use
    tokens.refresh_token = Some((*refresh).clone());
    let serialized = tokens.to_secret_json();
    tokens.refresh_token.zeroize();
    Some(Login {
        kind: AuthType::Oauth2,
        value: serialized.ok()?,
    })
}

fn invalid() -> CoreError {
    CoreError::InvalidInput("Некорректные данные ящиков в архиве.".into())
}

impl MailService {
    pub(crate) fn export_backup(
        &self,
        password: &str,
        include_oauth: bool,
        add_sounds: impl FnOnce(&mut Value),
    ) -> CoreResult<Exported> {
        archive::validate_password(password)?;
        let (mut settings, apps) = self.db.with_conn(|conn| {
            Ok((
                settings::export(conn)?,
                accounts::list_oauth_provider_apps(conn)?,
            ))
        })?;
        add_sounds(&mut settings);
        let profiles: Vec<Profile> = serde_json::from_value(settings["accounts"].clone())?;
        let mut requires_login = Vec::new();
        let mut logins = HashMap::new();
        for p in profiles {
            let login = if p.auth_type == AuthType::Oauth2 && !include_oauth {
                None
            } else {
                self.secrets
                    .get_secret(&credential_key(&p.id))?
                    .and_then(|value| {
                        portable_login(
                            &p,
                            Login {
                                kind: p.auth_type,
                                value,
                            },
                            &apps,
                        )
                    })
            };
            if let Some(login) = login {
                logins.insert(p.id, login);
            } else {
                requires_login.push(p.email);
            }
        }
        let archive = archive::seal(password, &Payload { settings, logins })?;
        Ok(Exported {
            archive,
            requires_login,
        })
    }

    pub(crate) fn import_backup(
        &self,
        password: &str,
        encoded: &str,
        restore_sounds: impl FnOnce(&mut Settings) -> CoreResult<()>,
    ) -> CoreResult<Restored> {
        let Payload {
            mut settings,
            mut logins,
        }: Payload<Settings> = archive::open(password, encoded)?;
        let (existing, apps) = self.db.with_conn(|conn| {
            Ok((
                accounts::list_accounts(conn)?,
                accounts::list_oauth_provider_apps(conn)?,
            ))
        })?;
        let mut emails = HashSet::new();
        let mut ids = HashSet::new();
        let mut report = Restored::default();
        let mut additions = Vec::new();
        for p in &settings.accounts {
            if !ids.insert(p.id.clone())
                || !emails.insert(p.email.to_ascii_lowercase())
                || p.email.trim() != p.email
                || !p.email.contains('@')
                || p.imap_port == 0
                || p.smtp_port == 0
            {
                return Err(invalid());
            }
            if existing
                .iter()
                .any(|a| a.email.eq_ignore_ascii_case(&p.email))
            {
                report.existing += 1;
                continue;
            }
            let login = logins
                .remove(&p.id)
                .and_then(|l| portable_login(p, l, &apps));
            if login.is_none() {
                report.requires_login.push(p.email.clone());
            }
            let id = Uuid::new_v4().to_string();
            additions.push((
                p.id.clone(),
                NewAccount {
                    credential_ref: credential_key(&id),
                    id: Some(id),
                    email: p.email.clone(),
                    display_name: p.display_name.clone(),
                    imap_host: p.imap_host.clone(),
                    imap_port: p.imap_port,
                    smtp_host: p.smtp_host.clone(),
                    smtp_port: p.smtp_port,
                    auth_type: p.auth_type,
                    created_at: None,
                    crypto_scheme: None,
                    auto_sign: None,
                    auto_encrypt: None,
                    sign_cert_thumbprint: None,
                    auto_decrypt: None,
                    auto_verify: None,
                },
                login,
            ));
        }
        report.added = additions.len();
        restore_sounds(&mut settings)?;
        // Use fresh keyring entries only. Stage outside the SQLite lock and undo
        // all successful writes if another write, a rule or the commit fails.
        let mut staged = Vec::new();
        let restore = || {
            for (_, new, login) in &additions {
                if let Some(login) = login {
                    self.secrets.set_secret(&new.credential_ref, &login.value)?;
                    staged.push(new.credential_ref.clone());
                }
            }
            self.db.with_tx(|tx| {
                for (source, new, _) in &additions {
                    let account = accounts::create_account(tx, new)?;
                    for folder in settings.folders.iter().filter(|f| f.account_id == *source) {
                        folders::upsert_folder(
                            tx,
                            &NewFolder {
                                id: None,
                                account_id: account.id.clone(),
                                name: folder.name.clone().ok_or_else(invalid)?,
                                remote_name: folder.remote_name.clone(),
                                folder_type: folder.folder_type.ok_or_else(invalid)?,
                                unread_count: 0,
                                uid_validity: None,
                                last_synced_uid: 0,
                            },
                        )?;
                    }
                }
                settings::import(tx, settings)
            })
        };
        if let Err(error) = restore() {
            for key in staged {
                if self.secrets.delete_secret(&key).is_err() {
                    tracing::warn!("Failed to clean up a staged backup credential");
                }
            }
            return Err(error);
        }
        self.schedule_changed.send_replace(());
        self.outbox_changed.send_replace(());
        Ok(report)
    }
}

#[cfg(test)]
mod tests;
