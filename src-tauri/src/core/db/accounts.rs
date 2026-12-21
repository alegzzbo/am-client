use std::str::FromStr;

use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::models::{Account, AuthType, NewAccount};
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

const ACCOUNT_COLUMNS: &str =
    "id, email, display_name, imap_host, imap_port, smtp_host, smtp_port, auth_type, credential_ref, created_at";

fn map_account(row: &Row<'_>) -> rusqlite::Result<Account> {
    let auth_raw: String = row.get(7)?;
    let auth_type = AuthType::from_str(&auth_raw).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let imap_port_i64: i64 = row.get(4)?;
    let smtp_port_i64: i64 = row.get(6)?;
    let imap_port = u16::try_from(imap_port_i64).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Integer, Box::new(err))
    })?;
    let smtp_port = u16::try_from(smtp_port_i64).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(6, rusqlite::types::Type::Integer, Box::new(err))
    })?;

    Ok(Account {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        imap_host: row.get(3)?,
        imap_port,
        smtp_host: row.get(5)?,
        smtp_port,
        auth_type,
        credential_ref: row.get(8)?,
        created_at: row.get(9)?,
    })
}

pub fn create_account(conn: &Connection, input: &NewAccount) -> CoreResult<Account> {
    let email = input.email.trim();
    if email.is_empty() {
        return Err(CoreError::InvalidInput("email cannot be empty".into()));
    }
    if input.imap_host.trim().is_empty() || input.smtp_host.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "imap_host and smtp_host cannot be empty".into(),
        ));
    }

    let id = input
        .id
        .clone()
        .unwrap_or_else(|| Uuid::new_v4().to_string());
    let created_at = input.created_at.unwrap_or_else(now_unix_secs);

    conn.execute(
        "INSERT INTO accounts (id, email, display_name, imap_host, imap_port, smtp_host, smtp_port, auth_type, credential_ref, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            email,
            input.display_name.trim(),
            input.imap_host.trim(),
            i64::from(input.imap_port),
            input.smtp_host.trim(),
            i64::from(input.smtp_port),
            input.auth_type.as_str(),
            input.credential_ref.trim(),
            created_at,
        ],
    )?;

    get_account(conn, &id)
}

pub fn get_account(conn: &Connection, id: &str) -> CoreResult<Account> {
    let sql = format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE id = ?1");
    conn.query_row(&sql, params![id], map_account)
        .optional()?
        .ok_or_else(|| CoreError::NotFound(format!("account {id}")))
}

pub fn get_account_by_email(conn: &Connection, email: &str) -> CoreResult<Option<Account>> {
    let sql = format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE email = ?1");
    Ok(conn
        .query_row(&sql, params![email.trim()], map_account)
        .optional()?)
}

pub fn list_accounts(conn: &Connection) -> CoreResult<Vec<Account>> {
    let sql = format!("SELECT {ACCOUNT_COLUMNS} FROM accounts ORDER BY created_at ASC, email ASC");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], map_account)?;
    let mut accounts = Vec::new();
    for row in rows {
        accounts.push(row?);
    }
    Ok(accounts)
}

pub fn update_account(conn: &Connection, account: &Account) -> CoreResult<Account> {
    if account.email.trim().is_empty() {
        return Err(CoreError::InvalidInput("email cannot be empty".into()));
    }
    if account.imap_host.trim().is_empty() || account.smtp_host.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "imap_host and smtp_host cannot be empty".into(),
        ));
    }
    let affected = conn.execute(
        "UPDATE accounts
         SET email = ?2, display_name = ?3, imap_host = ?4, imap_port = ?5,
             smtp_host = ?6, smtp_port = ?7, auth_type = ?8, credential_ref = ?9
         WHERE id = ?1",
        params![
            account.id,
            account.email.trim(),
            account.display_name.trim(),
            account.imap_host.trim(),
            i64::from(account.imap_port),
            account.smtp_host.trim(),
            i64::from(account.smtp_port),
            account.auth_type.as_str(),
            account.credential_ref.trim(),
        ],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("account {}", account.id)));
    }
    get_account(conn, &account.id)
}

pub fn delete_account(conn: &Connection, id: &str) -> CoreResult<()> {
    let affected = conn.execute("DELETE FROM accounts WHERE id = ?1", params![id])?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("account {id}")));
    }
    Ok(())
}

/// Saved per-provider OAuth2 app registration metadata (`client_id` & optional local port).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthProviderAppRecord {
    pub provider_id: String,
    pub client_id: String,
    pub has_client_secret: bool,
    pub redirect_port: Option<u16>,
    pub updated_at: i64,
}

fn map_oauth_provider_app(row: &Row<'_>) -> rusqlite::Result<OAuthProviderAppRecord> {
    let has_secret_i64: i64 = row.get(2)?;
    let port_i64: Option<i64> = row.get(3)?;
    let redirect_port = match port_i64 {
        Some(val) => Some(u16::try_from(val).map_err(|err| {
            rusqlite::Error::FromSqlConversionFailure(
                3,
                rusqlite::types::Type::Integer,
                Box::new(err),
            )
        })?),
        None => None,
    };
    Ok(OAuthProviderAppRecord {
        provider_id: row.get(0)?,
        client_id: row.get(1)?,
        has_client_secret: has_secret_i64 != 0,
        redirect_port,
        updated_at: row.get(4)?,
    })
}

pub fn list_oauth_provider_apps(conn: &Connection) -> CoreResult<Vec<OAuthProviderAppRecord>> {
    let mut stmt = conn.prepare(
        "SELECT provider_id, client_id, has_client_secret, redirect_port, updated_at
         FROM oauth_provider_apps
         ORDER BY provider_id ASC",
    )?;
    let rows = stmt.query_map([], map_oauth_provider_app)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn get_oauth_provider_app(
    conn: &Connection,
    provider_id: &str,
) -> CoreResult<Option<OAuthProviderAppRecord>> {
    Ok(conn
        .query_row(
            "SELECT provider_id, client_id, has_client_secret, redirect_port, updated_at
             FROM oauth_provider_apps
             WHERE provider_id = ?1",
            params![provider_id.trim()],
            map_oauth_provider_app,
        )
        .optional()?)
}

pub fn upsert_oauth_provider_app(
    tx: &Transaction<'_>,
    provider_id: &str,
    client_id: &str,
    has_client_secret: bool,
    redirect_port: Option<u16>,
) -> CoreResult<OAuthProviderAppRecord> {
    let pid = provider_id.trim();
    let cid = client_id.trim();
    if pid.is_empty() {
        return Err(CoreError::InvalidInput("provider_id cannot be empty".into()));
    }
    if cid.is_empty() {
        return Err(CoreError::InvalidInput("client_id cannot be empty".into()));
    }
    if redirect_port == Some(0) {
        return Err(CoreError::InvalidInput(
            "redirect_port must be between 1 and 65535".into(),
        ));
    }

    let updated_at = now_unix_secs();
    tx.execute(
        "INSERT INTO oauth_provider_apps (provider_id, client_id, has_client_secret, redirect_port, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(provider_id) DO UPDATE SET
             client_id = excluded.client_id,
             has_client_secret = excluded.has_client_secret,
             redirect_port = excluded.redirect_port,
             updated_at = excluded.updated_at",
        params![
            pid,
            cid,
            if has_client_secret { 1i64 } else { 0i64 },
            redirect_port.map(i64::from),
            updated_at,
        ],
    )?;

    get_oauth_provider_app(tx, pid)?.ok_or_else(|| {
        CoreError::NotFound(format!("oauth_provider_app {pid} after upsert"))
    })
}

pub fn delete_oauth_provider_app(tx: &Transaction<'_>, provider_id: &str) -> CoreResult<()> {
    tx.execute(
        "DELETE FROM oauth_provider_apps WHERE provider_id = ?1",
        params![provider_id.trim()],
    )?;
    Ok(())
}
