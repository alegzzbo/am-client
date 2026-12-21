use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::insights::normalize_email_address;
use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// Local address book contact (SPEC.md §5 Stage 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contact {
    pub id: String,
    pub email: String,
    pub display_name: String,
    pub company: String,
    pub phone: String,
    pub notes: String,
    pub is_vip: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Request DTO for creating or updating a contact.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveContact {
    #[serde(default)]
    pub id: Option<String>,
    pub email: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub is_vip: bool,
}

/// Source of an autocomplete contact suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactSuggestionSource {
    AddressBook,
    History,
}

/// Autocomplete suggestion merging saved contacts and frequent message correspondents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContactSuggestion {
    pub email: String,
    pub display_name: String,
    pub source: ContactSuggestionSource,
    pub message_count: usize,
    pub last_seen_ts: i64,
    pub is_vip: bool,
}

/// Summary of importing correspondents from message history into the local address book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportContactsReport {
    pub imported: usize,
    pub skipped_existing: usize,
}

fn map_contact(row: &rusqlite::Row<'_>) -> rusqlite::Result<Contact> {
    Ok(Contact {
        id: row.get(0)?,
        email: row.get(1)?,
        display_name: row.get(2)?,
        company: row.get(3)?,
        phone: row.get(4)?,
        notes: row.get(5)?,
        is_vip: row.get::<_, i64>(6)? != 0,
        created_at: row.get(7)?,
        updated_at: row.get(8)?,
    })
}

pub fn list_contacts(conn: &Connection, query: Option<&str>) -> CoreResult<Vec<Contact>> {
    let mut stmt = conn.prepare(
        "SELECT id, email, display_name, company, phone, notes, is_vip, created_at, updated_at
         FROM contacts
         ORDER BY is_vip DESC, display_name COLLATE NOCASE ASC, email COLLATE NOCASE ASC",
    )?;
    let rows = stmt.query_map([], map_contact)?;
    let q_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let mut contacts = Vec::new();
    for row in rows {
        let contact = row?;
        if let Some(ref q) = q_lower {
            let matches = contact.email.to_lowercase().contains(q)
                || contact.display_name.to_lowercase().contains(q)
                || contact.company.to_lowercase().contains(q)
                || contact.phone.to_lowercase().contains(q);
            if !matches {
                continue;
            }
        }
        contacts.push(contact);
    }
    Ok(contacts)
}

pub fn get_contact(conn: &Connection, id: &str) -> CoreResult<Option<Contact>> {
    let item = conn
        .query_row(
            "SELECT id, email, display_name, company, phone, notes, is_vip, created_at, updated_at
             FROM contacts
             WHERE id = ?1",
            params![id],
            map_contact,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_contact(conn: &Connection, req: &SaveContact) -> CoreResult<Contact> {
    let email = normalize_email_address(&req.email);
    if email.is_empty() || !email.contains('@') {
        return Err(CoreError::InvalidInput(
            "contact email must be a valid email address".into(),
        ));
    }

    let display_name = req.display_name.trim().to_owned();
    let company = req.company.trim().to_owned();
    let phone = req.phone.trim().to_owned();
    let notes = req.notes.trim().to_owned();
    let is_vip_i = i64::from(req.is_vip);
    let now = now_unix_secs();

    if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(prev) = get_contact(conn, id)? {
            conn.execute(
                "UPDATE contacts
                 SET email = ?1, display_name = ?2, company = ?3, phone = ?4,
                     notes = ?5, is_vip = ?6, updated_at = ?7
                 WHERE id = ?8",
                params![email, display_name, company, phone, notes, is_vip_i, now, id],
            )?;
            return Ok(Contact {
                id: prev.id,
                email,
                display_name,
                company,
                phone,
                notes,
                is_vip: req.is_vip,
                created_at: prev.created_at,
                updated_at: now,
            });
        }
    }

    // Upsert cleanly by email if a contact with this email already exists.
    let existing_by_email: Option<Contact> = conn
        .query_row(
            "SELECT id, email, display_name, company, phone, notes, is_vip, created_at, updated_at
             FROM contacts
             WHERE email = ?1 COLLATE NOCASE",
            params![email],
            map_contact,
        )
        .optional()?;

    if let Some(prev) = existing_by_email {
        conn.execute(
            "UPDATE contacts
             SET display_name = ?1, company = ?2, phone = ?3, notes = ?4, is_vip = ?5, updated_at = ?6
             WHERE id = ?7",
            params![display_name, company, phone, notes, is_vip_i, now, prev.id],
        )?;
        return Ok(Contact {
            id: prev.id,
            email: prev.email,
            display_name,
            company,
            phone,
            notes,
            is_vip: req.is_vip,
            created_at: prev.created_at,
            updated_at: now,
        });
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO contacts
         (id, email, display_name, company, phone, notes, is_vip, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            id,
            email,
            display_name,
            company,
            phone,
            notes,
            is_vip_i,
            now,
            now,
        ],
    )?;

    Ok(Contact {
        id,
        email,
        display_name,
        company,
        phone,
        notes,
        is_vip: req.is_vip,
        created_at: now,
        updated_at: now,
    })
}

pub fn delete_contact(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM contacts WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

/// Parses `"Display Name <user@host>"` or `"user@host"` into `(email_lower, display_name)`.
pub fn parse_mailbox_display(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let (Some(start), Some(end)) = (trimmed.find('<'), trimmed.rfind('>')) {
        if end > start + 1 {
            let email = trimmed[start + 1..end].trim().to_lowercase();
            if email.contains('@') {
                let name = trimmed[..start].trim().trim_matches('"').trim().to_owned();
                return Some((email, name));
            }
        }
    }
    let email = trimmed.to_lowercase();
    if email.contains('@') && !email.contains(' ') {
        return Some((email, String::new()));
    }
    None
}

fn harvest_address_json(raw_json: &str, out: &mut Vec<(String, String)>) {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_json) else {
        return;
    };
    let Some(arr) = val.as_array() else {
        return;
    };
    for item in arr {
        if let Some(s) = item.as_str() {
            if let Some(pair) = parse_mailbox_display(s) {
                out.push(pair);
            }
        } else if let Some(obj) = item.as_object() {
            if let Some(email) = obj.get("email").and_then(|v| v.as_str()) {
                let clean_email = normalize_email_address(email);
                if clean_email.contains('@') {
                    let name = obj
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(str::trim)
                        .unwrap_or("")
                        .to_owned();
                    out.push((clean_email, name));
                }
            }
        }
    }
}

/// Merges saved address-book contacts with correspondents harvested from message history,
/// filtered by Unicode case-insensitive substring and ranked by VIP, prefix match, and frequency.
pub fn suggest_contacts(
    conn: &Connection,
    account_id: Option<&str>,
    query: Option<&str>,
    limit: usize,
) -> CoreResult<Vec<ContactSuggestion>> {
    let mut by_email: HashMap<String, ContactSuggestion> = HashMap::new();

    // 1. Seed from saved address book.
    for c in list_contacts(conn, None)? {
        let key = c.email.to_lowercase();
        by_email.insert(
            key.clone(),
            ContactSuggestion {
                email: key,
                display_name: c.display_name,
                source: ContactSuggestionSource::AddressBook,
                message_count: 0,
                last_seen_ts: c.updated_at,
                is_vip: c.is_vip,
            },
        );
    }

    // 2. Harvest from recent messages (bounded scan for fast responsiveness on 20k+ rows).
    let mut rows_data: Vec<(String, String, String, i64)> = Vec::new();
    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let mut stmt = conn.prepare(
            "SELECT from_addr, to_addrs_json, cc_addrs_json, date_ts
             FROM messages
             WHERE account_id = ?1
             ORDER BY date_ts DESC
             LIMIT 3000",
        )?;
        let rows = stmt.query_map(params![acc_id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })?;
        for row in rows {
            rows_data.push(row?);
        }
    } else {
        let mut stmt = conn.prepare(
            "SELECT from_addr, to_addrs_json, cc_addrs_json, date_ts
             FROM messages
             ORDER BY date_ts DESC
             LIMIT 3000",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        for row in rows {
            rows_data.push(row?);
        }
    }

    let mut pairs = Vec::new();
    for (from_addr, to_json, cc_json, date_ts) in rows_data {
        pairs.clear();
        if let Some(p) = parse_mailbox_display(&from_addr) {
            pairs.push(p);
        }
        harvest_address_json(&to_json, &mut pairs);
        harvest_address_json(&cc_json, &mut pairs);

        for (email, name) in &pairs {
            by_email
                .entry(email.clone())
                .and_modify(|entry| {
                    entry.message_count += 1;
                    if date_ts > entry.last_seen_ts {
                        entry.last_seen_ts = date_ts;
                    }
                    if entry.display_name.is_empty() && !name.is_empty() {
                        entry.display_name = name.clone();
                    }
                })
                .or_insert_with(|| ContactSuggestion {
                    email: email.clone(),
                    display_name: name.clone(),
                    source: ContactSuggestionSource::History,
                    message_count: 1,
                    last_seen_ts: date_ts,
                    is_vip: false,
                });
        }
    }

    let q_lower = query
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase);

    let mut scored: Vec<(i64, ContactSuggestion)> = Vec::new();
    for item in by_email.into_values() {
        let mut score: i64 = 0;
        if let Some(ref q) = q_lower {
            let email_l = item.email.to_lowercase();
            let name_l = item.display_name.to_lowercase();
            if email_l.starts_with(q) || name_l.starts_with(q) {
                score += 1000;
            } else if email_l.contains(q) || name_l.contains(q) {
                score += 400;
            } else {
                continue;
            }
        }
        if item.is_vip {
            score += 500;
        }
        if item.source == ContactSuggestionSource::AddressBook {
            score += 200;
        }
        score += (item.message_count.min(500) as i64) * 2;
        scored.push((score, item));
    }

    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.last_seen_ts.cmp(&a.1.last_seen_ts))
            .then_with(|| a.1.email.cmp(&b.1.email))
    });

    let cap = limit.clamp(1, 200);
    Ok(scored.into_iter().take(cap).map(|(_, s)| s).collect())
}

/// Imports discovered correspondents from message history into the local `contacts` table.
pub fn import_contacts_from_history(
    conn: &Connection,
    account_id: Option<&str>,
) -> CoreResult<ImportContactsReport> {
    let suggestions = suggest_contacts(conn, account_id, None, 200)?;
    let mut imported = 0usize;
    let mut skipped_existing = 0usize;
    let now = now_unix_secs();

    for s in suggestions {
        if s.source == ContactSuggestionSource::AddressBook {
            skipped_existing += 1;
            continue;
        }
        let id = Uuid::new_v4().to_string();
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO contacts
             (id, email, display_name, company, phone, notes, is_vip, created_at, updated_at)
             VALUES (?1, ?2, ?3, '', '', '', 0, ?4, ?4)",
            params![id, s.email, s.display_name, now],
        )?;
        if inserted > 0 {
            imported += 1;
        } else {
            skipped_existing += 1;
        }
    }

    Ok(ImportContactsReport {
        imported,
        skipped_existing,
    })
}

fn unfold_vcard_lines(raw: &str) -> Vec<String> {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for line in normalized.split('\n') {
        if let Some(rest) = line.strip_prefix(' ').or_else(|| line.strip_prefix('\t')) {
            if let Some(last) = lines.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        lines.push(line.to_owned());
    }
    lines
}

fn split_first_unescaped_semicolon(input: &str) -> &str {
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
        } else if ch == ';' {
            return &input[..idx];
        }
    }
    input
}

fn unescape_vcard_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('n') | Some('N') => out.push('\n'),
                Some(',') => out.push(','),
                Some(';') => out.push(';'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn escape_vcard_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ';' => out.push_str("\\;"),
            ',' => out.push_str("\\,"),
            '\r' => {}
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

/// Parses RFC 6350 / vCard 3.0 & 4.0 blocks into [`SaveContact`] entries (SPEC.md §11).
pub fn parse_vcards(raw_vcf: &str) -> Vec<SaveContact> {
    let lines = unfold_vcard_lines(raw_vcf);
    let mut cards: Vec<SaveContact> = Vec::new();

    let mut in_card = false;
    let mut email = String::new();
    let mut display_name = String::new();
    let mut company = String::new();
    let mut phone = String::new();
    let mut notes = String::new();
    let mut is_vip = false;

    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.eq_ignore_ascii_case("BEGIN:VCARD") {
            in_card = true;
            email.clear();
            display_name.clear();
            company.clear();
            phone.clear();
            notes.clear();
            is_vip = false;
            continue;
        }
        if trimmed.eq_ignore_ascii_case("END:VCARD") {
            if in_card && email.contains('@') {
                cards.push(SaveContact {
                    id: None,
                    email: email.clone(),
                    display_name: display_name.clone(),
                    company: company.clone(),
                    phone: phone.clone(),
                    notes: notes.clone(),
                    is_vip,
                });
            }
            in_card = false;
            continue;
        }
        if !in_card {
            continue;
        }

        let Some((lhs, value)) = trimmed.split_once(':') else {
            continue;
        };
        let prop = lhs.split(';').next().unwrap_or(lhs).trim();
        // Handle grouped vCard properties such as `item1.EMAIL`.
        let prop_clean = prop.rsplit('.').next().unwrap_or(prop).to_ascii_uppercase();

        match prop_clean.as_str() {
            "EMAIL" => {
                if email.is_empty() {
                    let candidate = normalize_email_address(value);
                    if candidate.contains('@') {
                        email = candidate;
                    }
                }
            }
            "FN" => display_name = unescape_vcard_text(value).trim().to_owned(),
            "N" if display_name.is_empty() => {
                // Structured N: Last;First;Middle;Prefix;Suffix
                let parts: Vec<&str> = value
                    .split(';')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect();
                if !parts.is_empty() {
                    let joined = match parts.as_slice() {
                        [last, first, ..] => format!("{first} {last}"),
                        [single] => (*single).to_owned(),
                        [] => String::new(),
                    };
                    display_name = unescape_vcard_text(&joined);
                }
            }
            "ORG" => {
                let first_org = split_first_unescaped_semicolon(value).trim();
                company = unescape_vcard_text(first_org);
            }
            "TEL" => {
                if phone.is_empty() {
                    let cleaned = value.trim().strip_prefix("tel:").unwrap_or(value.trim());
                    phone = cleaned.trim().to_owned();
                }
            }
            "NOTE" => notes = unescape_vcard_text(value).trim().to_owned(),
            "CATEGORIES"
                if value
                    .split(',')
                    .any(|cat| cat.trim().eq_ignore_ascii_case("VIP")) =>
            {
                is_vip = true;
            }
            _ => {}
        }
    }

    cards
}

/// Serializes saved contacts into an RFC 2426 (vCard 3.0) document.
pub fn export_vcards(contacts: &[Contact]) -> String {
    let mut out = String::new();
    for c in contacts {
        out.push_str("BEGIN:VCARD\r\n");
        out.push_str("VERSION:3.0\r\n");
        let fn_val = if c.display_name.trim().is_empty() {
            c.email.as_str()
        } else {
            c.display_name.trim()
        };
        out.push_str(&format!("FN:{}\r\n", escape_vcard_text(fn_val)));
        out.push_str(&format!("EMAIL;TYPE=INTERNET:{}\r\n", c.email.trim()));
        if !c.company.trim().is_empty() {
            out.push_str(&format!("ORG:{}\r\n", escape_vcard_text(c.company.trim())));
        }
        if !c.phone.trim().is_empty() {
            out.push_str(&format!("TEL;TYPE=CELL:{}\r\n", c.phone.trim()));
        }
        if !c.notes.trim().is_empty() {
            out.push_str(&format!("NOTE:{}\r\n", escape_vcard_text(c.notes.trim())));
        }
        if c.is_vip {
            out.push_str("CATEGORIES:VIP\r\n");
        }
        out.push_str("END:VCARD\r\n");
    }
    out
}

/// Imports contacts from raw `.vcf` vCard text, returning counts of added/updated vs skipped.
pub fn import_vcards(conn: &Connection, raw_vcf: &str) -> CoreResult<ImportContactsReport> {
    let parsed = parse_vcards(raw_vcf);
    if parsed.is_empty() {
        return Err(CoreError::InvalidInput(
            "no valid vCard contacts with an EMAIL field found".into(),
        ));
    }

    let mut imported = 0usize;
    let mut skipped_existing = 0usize;
    for card in parsed {
        let already_exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM contacts WHERE email = ?1 COLLATE NOCASE)",
                params![card.email],
                |r| r.get(0),
            )?;
        let _ = upsert_contact(conn, &card)?;
        if already_exists {
            skipped_existing += 1;
        } else {
            imported += 1;
        }
    }

    Ok(ImportContactsReport {
        imported,
        skipped_existing,
    })
}
