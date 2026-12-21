use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// Reusable response template with placeholder substitution (SPEC.md §11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplyTemplate {
    pub id: String,
    pub name: String,
    pub account_id: Option<String>,
    pub subject_prefix: Option<String>,
    pub to_recipients: String,
    pub cc_recipients: String,
    pub body_html: String,
    pub body_plain: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Request DTO for creating or updating a reply template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveReplyTemplate {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub subject_prefix: Option<String>,
    #[serde(default)]
    pub to_recipients: String,
    #[serde(default)]
    pub cc_recipients: String,
    #[serde(default)]
    pub body_html: String,
    #[serde(default)]
    pub body_plain: String,
}

/// Per-account email signature with separate defaults for new messages vs replies/forwards (SPEC.md §12).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub body_html: String,
    pub body_plain: String,
    pub is_default_new: bool,
    pub is_default_reply: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Request DTO for creating or updating an email signature.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveSignature {
    #[serde(default)]
    pub id: Option<String>,
    pub account_id: String,
    pub name: String,
    #[serde(default)]
    pub body_html: String,
    #[serde(default)]
    pub body_plain: String,
    #[serde(default)]
    pub is_default_new: bool,
    #[serde(default)]
    pub is_default_reply: bool,
}

/// Context values for expanding `{{...}}` template placeholders.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateContext {
    pub name: String,
    pub email: String,
    pub subject: String,
    pub account_name: String,
    pub account_email: String,
    pub date: String,
}

fn map_reply_template(row: &rusqlite::Row<'_>) -> rusqlite::Result<ReplyTemplate> {
    Ok(ReplyTemplate {
        id: row.get(0)?,
        name: row.get(1)?,
        account_id: row.get(2)?,
        subject_prefix: row.get(3)?,
        to_recipients: row.get(8)?,
        cc_recipients: row.get(9)?,
        body_html: row.get(4)?,
        body_plain: row.get(5)?,
        created_at: row.get(6)?,
        updated_at: row.get(7)?,
    })
}

fn map_signature(row: &rusqlite::Row<'_>) -> rusqlite::Result<Signature> {
    Ok(Signature {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: row.get(2)?,
        body_html: row.get(3)?,
        body_plain: row.get(4)?,
        is_default_new: row.get::<_, i64>(5)? != 0,
        is_default_reply: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub fn list_reply_templates(
    conn: &Connection,
    account_id: Option<&str>,
) -> CoreResult<Vec<ReplyTemplate>> {
    let mut templates = Vec::new();
    if let Some(acc_id) = account_id {
        let mut stmt = conn.prepare(
            "SELECT id, name, account_id, subject_prefix, body_html, body_plain, created_at, updated_at, to_recipients, cc_recipients
             FROM reply_templates
             WHERE account_id IS NULL OR account_id = ?1
             ORDER BY name COLLATE NOCASE ASC, created_at ASC",
        )?;
        let rows = stmt.query_map(params![acc_id], map_reply_template)?;
        for row in rows {
            templates.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, name, account_id, subject_prefix, body_html, body_plain, created_at, updated_at, to_recipients, cc_recipients
             FROM reply_templates
             ORDER BY name COLLATE NOCASE ASC, created_at ASC",
        )?;
        let rows = stmt.query_map([], map_reply_template)?;
        for row in rows {
            templates.push(row?);
        }
    }
    Ok(templates)
}

pub fn get_reply_template(conn: &Connection, id: &str) -> CoreResult<Option<ReplyTemplate>> {
    let item = conn
        .query_row(
            "SELECT id, name, account_id, subject_prefix, body_html, body_plain, created_at, updated_at, to_recipients, cc_recipients
             FROM reply_templates
             WHERE id = ?1",
            params![id],
            map_reply_template,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_reply_template(
    conn: &Connection,
    req: &SaveReplyTemplate,
) -> CoreResult<ReplyTemplate> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(CoreError::InvalidInput(
            "reply template name cannot be empty".into(),
        ));
    }
    if req.body_plain.trim().is_empty() && req.body_html.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "reply template body cannot be empty".into(),
        ));
    }

    let now = now_unix_secs();
    let subject_prefix = req
        .subject_prefix
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let existing = get_reply_template(conn, id)?;
        if let Some(prev) = existing {
            conn.execute(
                "UPDATE reply_templates
                 SET name = ?1, account_id = ?2, subject_prefix = ?3, body_html = ?4, body_plain = ?5, updated_at = ?6,
                     to_recipients = ?8, cc_recipients = ?9
                 WHERE id = ?7",
                params![
                    name,
                    req.account_id,
                    subject_prefix,
                    req.body_html,
                    req.body_plain,
                    now,
                    id,
                    req.to_recipients,
                    req.cc_recipients,
                ],
            )?;
            return Ok(ReplyTemplate {
                id: prev.id,
                to_recipients: req.to_recipients.clone(),
                cc_recipients: req.cc_recipients.clone(),
                name: name.to_owned(),
                account_id: req.account_id.clone(),
                subject_prefix,
                body_html: req.body_html.clone(),
                body_plain: req.body_plain.clone(),
                created_at: prev.created_at,
                updated_at: now,
            });
        }
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO reply_templates (id, name, account_id, subject_prefix, body_html, body_plain, created_at, updated_at, to_recipients, cc_recipients)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id,
            name,
            req.account_id,
            subject_prefix,
            req.body_html,
            req.body_plain,
            now,
            now,
            req.to_recipients,
            req.cc_recipients,
        ],
    )?;

    Ok(ReplyTemplate {
        id,
        to_recipients: req.to_recipients.clone(),
        cc_recipients: req.cc_recipients.clone(),
        name: name.to_owned(),
        account_id: req.account_id.clone(),
        subject_prefix,
        body_html: req.body_html.clone(),
        body_plain: req.body_plain.clone(),
        created_at: now,
        updated_at: now,
    })
}

pub fn delete_reply_template(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM reply_templates WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

pub fn list_signatures(conn: &Connection, account_id: Option<&str>) -> CoreResult<Vec<Signature>> {
    let mut items = Vec::new();
    if let Some(acc_id) = account_id {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, name, body_html, body_plain, is_default_new, is_default_reply, created_at, updated_at
             FROM signatures
             WHERE account_id = ?1
             ORDER BY is_default_new DESC, is_default_reply DESC, name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map(params![acc_id], map_signature)?;
        for row in rows {
            items.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT id, account_id, name, body_html, body_plain, is_default_new, is_default_reply, created_at, updated_at
             FROM signatures
             ORDER BY account_id ASC, is_default_new DESC, name COLLATE NOCASE ASC",
        )?;
        let rows = stmt.query_map([], map_signature)?;
        for row in rows {
            items.push(row?);
        }
    }
    Ok(items)
}

pub fn get_signature(conn: &Connection, id: &str) -> CoreResult<Option<Signature>> {
    let item = conn
        .query_row(
            "SELECT id, account_id, name, body_html, body_plain, is_default_new, is_default_reply, created_at, updated_at
             FROM signatures
             WHERE id = ?1",
            params![id],
            map_signature,
        )
        .optional()?;
    Ok(item)
}

/// Inserts or updates a signature, enforcing at most one `is_default_new` and one
/// `is_default_reply` signature per account (call inside a transaction).
pub fn upsert_signature(conn: &Connection, req: &SaveSignature) -> CoreResult<Signature> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(CoreError::InvalidInput(
            "signature name cannot be empty".into(),
        ));
    }
    if req.account_id.trim().is_empty() {
        return Err(CoreError::InvalidInput(
            "signature account_id cannot be empty".into(),
        ));
    }

    if req.is_default_new {
        conn.execute(
            "UPDATE signatures SET is_default_new = 0 WHERE account_id = ?1",
            params![req.account_id],
        )?;
    }
    if req.is_default_reply {
        conn.execute(
            "UPDATE signatures SET is_default_reply = 0 WHERE account_id = ?1",
            params![req.account_id],
        )?;
    }

    let now = now_unix_secs();
    let default_new_i = i64::from(req.is_default_new);
    let default_reply_i = i64::from(req.is_default_reply);

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(prev) = get_signature(conn, id)? {
            conn.execute(
                "UPDATE signatures
                 SET account_id = ?1, name = ?2, body_html = ?3, body_plain = ?4,
                     is_default_new = ?5, is_default_reply = ?6, updated_at = ?7
                 WHERE id = ?8",
                params![
                    req.account_id,
                    name,
                    req.body_html,
                    req.body_plain,
                    default_new_i,
                    default_reply_i,
                    now,
                    id,
                ],
            )?;
            return Ok(Signature {
                id: prev.id,
                account_id: req.account_id.clone(),
                name: name.to_owned(),
                body_html: req.body_html.clone(),
                body_plain: req.body_plain.clone(),
                is_default_new: req.is_default_new,
                is_default_reply: req.is_default_reply,
                created_at: prev.created_at,
                updated_at: now,
            });
        }
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO signatures
         (id, account_id, name, body_html, body_plain, is_default_new, is_default_reply, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            req.account_id,
            name,
            req.body_html,
            req.body_plain,
            default_new_i,
            default_reply_i,
            now,
            now,
        ],
    )?;

    Ok(Signature {
        id,
        account_id: req.account_id.clone(),
        name: name.to_owned(),
        body_html: req.body_html.clone(),
        body_plain: req.body_plain.clone(),
        is_default_new: req.is_default_new,
        is_default_reply: req.is_default_reply,
        created_at: now,
        updated_at: now,
    })
}

pub fn delete_signature(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM signatures WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

/// Expands `{{name}}`, `{{email}}`, `{{subject}}`, `{{account_name}}`, `{{account_email}}`,
/// and `{{date}}` placeholders in plain text or HTML (escaping HTML metacharacters when `escape_html` is true).
pub fn render_template_placeholders(
    template: &str,
    ctx: &TemplateContext,
    escape_html: bool,
) -> String {
    let fmt = |val: &str| {
        if escape_html {
            escape_html_text(val)
        } else {
            val.to_owned()
        }
    };

    template
        .replace("{{name}}", &fmt(&ctx.name))
        .replace("{{email}}", &fmt(&ctx.email))
        .replace("{{subject}}", &fmt(&ctx.subject))
        .replace("{{account_name}}", &fmt(&ctx.account_name))
        .replace("{{account_email}}", &fmt(&ctx.account_email))
        .replace("{{date}}", &fmt(&ctx.date))
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}
