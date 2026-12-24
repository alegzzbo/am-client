use super::*;
use crate::core::{
    db::{models::FolderType, Database},
    secrets::{InMemorySecretStore, SecretStore},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::sync::Arc;

const MASTER: &str = "отдельная фраза 123";
const SECRET: &str = "test-password-123";
const TOKEN: &str = r#"{"access_token":"discard-me","refresh_token":"refresh-me","token_type":"Bearer","client_id":"test-app","provider_id":"outlook","token_url":"https://login.microsoftonline.com/common/oauth2/v2.0/token"}"#;

fn service() -> MailService {
    MailService::new(
        Database::open_in_memory().unwrap(),
        Arc::new(InMemorySecretStore::new()),
        Default::default(),
    )
}

fn add(
    service: &MailService,
    email: &str,
    auth_type: AuthType,
    secret: &str,
) -> CoreResult<String> {
    let id = Uuid::new_v4().to_string();
    let key = credential_key(&id);
    service.secrets.set_secret(&key, secret)?;
    service.db.with_tx(|tx| {
        accounts::create_account(
            tx,
            &NewAccount {
                id: Some(id.clone()),
                email: email.to_owned(),
                display_name: "Тест".into(),
                imap_host: "outlook.office365.com".into(),
                imap_port: 993,
                smtp_host: "smtp.office365.com".into(),
                smtp_port: 587,
                auth_type,
                credential_ref: key,
                created_at: None,
                crypto_scheme: Some(0),
                auto_sign: Some(false),
                auto_encrypt: Some(false),
                sign_cert_thumbprint: None,
                auto_decrypt: Some(false),
                auto_verify: Some(false),
            },
        )?;
        folders::upsert_folder(
            tx,
            &NewFolder {
                id: None,
                account_id: id.clone(),
                name: "Входящие".into(),
                remote_name: "INBOX".into(),
                folder_type: FolderType::Inbox,
                unread_count: 7,
                uid_validity: Some(28),
                last_synced_uid: 17401,
            },
        )?;
        Ok(id)
    })
}

#[test]
fn encrypted_roundtrip_restores_credentials_and_fresh_folders() -> CoreResult<()> {
    let src = service();
    let old = add(&src, "user@example.org", AuthType::Password, SECRET)?;
    add(&src, "test@outlook.com", AuthType::Oauth2, TOKEN)?;
    let backup = src.export_backup(MASTER, true, |_| {})?;
    assert!(backup.requires_login.is_empty());
    let bytes = STANDARD.decode(&backup.archive).unwrap();
    let text = String::from_utf8_lossy(&bytes);
    for marker in [SECRET, MASTER, "user@example.org", "refresh-me"] {
        assert!(!text.contains(marker));
    }
    let payload: Payload<Value> = archive::open(MASTER, &backup.archive)?;
    assert!(!serde_json::to_string(&payload)?.contains("discard-me"));
    let dst = service();
    let report = dst.import_backup(MASTER, &backup.archive, |_| Ok(()))?;
    assert_eq!((report.added, report.existing), (2, 0));
    assert!(report.requires_login.is_empty());
    let user = dst
        .db
        .with_conn(|c| accounts::get_account_by_email(c, "user@example.org"))?
        .unwrap();
    assert_ne!(user.id, old);
    assert_eq!(
        dst.secrets.get_secret(&user.credential_ref)?.as_deref(),
        Some(SECRET)
    );
    let inbox = dst
        .db
        .with_conn(|c| folders::list_folders(c, &user.id))?
        .remove(0);
    assert_eq!(
        (
            inbox.last_synced_uid,
            inbox.uid_validity,
            inbox.unread_count
        ),
        (0, None, 0)
    );
    let oauth = dst
        .db
        .with_conn(|c| accounts::get_account_by_email(c, "test@outlook.com"))?
        .unwrap();
    let stored = dst.secrets.get_secret(&oauth.credential_ref)?.unwrap();
    let tokens = OAuthTokenSet::from_secret_str(&stored).unwrap();
    assert!(tokens.access_token.is_empty() && tokens.is_expired(1, 0));
    assert_eq!(tokens.refresh_token.as_deref(), Some("refresh-me"));
    dst.secrets.set_secret(&user.credential_ref, "changed")?;
    let report = dst.import_backup(MASTER, &backup.archive, |_| Ok(()))?;
    assert_eq!((report.added, report.existing), (0, 2));
    assert_eq!(
        dst.secrets.get_secret(&user.credential_ref)?.as_deref(),
        Some("changed")
    );
    Ok(())
}

#[test]
fn wrong_password_or_corrupt_file_never_writes() -> CoreResult<()> {
    let src = service();
    add(&src, "user@example.org", AuthType::Password, SECRET)?;
    assert!(src.export_backup("short", true, |_| {}).is_err());
    let backup = src.export_backup(MASTER, true, |_| {})?;
    assert_ne!(
        backup.archive,
        src.export_backup(MASTER, true, |_| {})?.archive
    );
    let dst = service();
    let mut broken = STANDARD.decode(&backup.archive).unwrap();
    *broken.last_mut().unwrap() ^= 1;
    for (password, data) in [
        ("другая фраза 123", backup.archive),
        (MASTER, STANDARD.encode(broken)),
        (MASTER, "abc".into()),
    ] {
        assert!(dst
            .import_backup(password, &data, |_| panic!("unauthenticated write"))
            .is_err());
    }
    assert!(dst.db.with_conn(accounts::list_accounts)?.is_empty());
    Ok(())
}

#[test]
fn oauth_requires_opt_in_and_matching_bearer_provider() -> CoreResult<()> {
    let src = service();
    add(&src, "test@outlook.com", AuthType::Oauth2, TOKEN)?;
    let excluded = src.export_backup(MASTER, false, |_| {})?;
    assert_eq!(excluded.requires_login, ["test@outlook.com"]);
    let dst = service();
    let report = dst.import_backup(MASTER, &excluded.archive, |_| Ok(()))?;
    assert_eq!(report.requires_login, excluded.requires_login);
    let account = dst.db.with_conn(accounts::list_accounts)?.remove(0);
    assert!(dst.secrets.get_secret(&account.credential_ref)?.is_none());
    let settings = src.db.with_conn(settings::export)?;
    let profile = serde_json::from_value(settings["accounts"][0].clone())?;
    for value in [
        TOKEN.replace("Bearer", "DPoP"),
        TOKEN.replace("{", r#"{"cnf":{"jkt":"bound"},"#),
        TOKEN.replace("refresh-me", ""),
        TOKEN.replace("login.microsoftonline.com", "example.org"),
        "only-access".into(),
    ] {
        assert!(portable_login(
            &profile,
            Login {
                kind: AuthType::Oauth2,
                value
            },
            &[]
        )
        .is_none());
    }
    Ok(())
}

#[test]
fn failed_database_import_removes_staged_credentials() -> CoreResult<()> {
    use std::sync::Mutex;
    #[derive(Default)]
    struct RecordingStore(Mutex<HashSet<String>>);
    impl SecretStore for RecordingStore {
        fn set_secret(&self, key: &str, _: &str) -> CoreResult<()> {
            self.0.lock().unwrap().insert(key.into());
            Ok(())
        }
        fn delete_secret(&self, key: &str) -> CoreResult<()> {
            assert!(self.0.lock().unwrap().remove(key));
            Ok(())
        }
        fn get_secret(&self, _: &str) -> CoreResult<Option<String>> {
            Ok(None)
        }
    }
    let src = service();
    add(&src, "user@example.org", AuthType::Password, SECRET)?;
    let backup = src.export_backup(MASTER, false, |file| file["format"] = "bad-version".into())?;
    let store = Arc::new(RecordingStore::default());
    let dst = MailService::new(
        Database::open_in_memory()?,
        store.clone(),
        Default::default(),
    );
    assert!(dst
        .import_backup(MASTER, &backup.archive, |_| Ok(()))
        .is_err());
    assert!(dst.db.with_conn(accounts::list_accounts)?.is_empty());
    assert!(store.0.lock().unwrap().is_empty());
    Ok(())
}
