use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::core::db::now_unix_secs;
use crate::core::error::{CoreError, CoreResult};

/// Calendar event status per RFC 5545.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarEventStatus {
    Confirmed,
    Tentative,
    Cancelled,
}

impl CalendarEventStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Confirmed => "confirmed",
            Self::Tentative => "tentative",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tentative" => Self::Tentative,
            "cancelled" | "canceled" => Self::Cancelled,
            _ => Self::Confirmed,
        }
    }
}

/// User's RSVP response status for an invitation or event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RsvpStatus {
    NeedsAction,
    Accepted,
    Tentative,
    Declined,
}

impl RsvpStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::NeedsAction => "needs_action",
            Self::Accepted => "accepted",
            Self::Tentative => "tentative",
            Self::Declined => "declined",
        }
    }

    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "accepted" => Self::Accepted,
            "tentative" => Self::Tentative,
            "declined" => Self::Declined,
            _ => Self::NeedsAction,
        }
    }
}

/// Persisted calendar event stored in SQLite (`calendar_events`, SPEC.md §5 Stage 4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub id: String,
    pub account_id: Option<String>,
    pub uid: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub organizer: String,
    pub attendees: Vec<String>,
    pub start_ts: i64,
    pub end_ts: i64,
    pub all_day: bool,
    pub status: CalendarEventStatus,
    pub rsvp_status: RsvpStatus,
    pub source_message_id: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Request DTO for creating or updating a calendar event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveCalendarEvent {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub uid: Option<String>,
    pub summary: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub organizer: String,
    #[serde(default)]
    pub attendees: Vec<String>,
    pub start_ts: i64,
    pub end_ts: i64,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub status: Option<CalendarEventStatus>,
    #[serde(default)]
    pub rsvp_status: Option<RsvpStatus>,
    #[serde(default)]
    pub source_message_id: Option<String>,
}

/// Parsed preview of a single RFC 5545 `VEVENT` extracted from an `.ics` attachment or body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedIcsEvent {
    pub uid: String,
    pub summary: String,
    pub description: String,
    pub location: String,
    pub organizer: String,
    pub attendees: Vec<String>,
    pub start_ts: i64,
    pub end_ts: i64,
    pub all_day: bool,
    pub status: CalendarEventStatus,
    pub method: Option<String>,
}

/// Unfolds RFC 5545 folded lines (`CRLF` / `LF` followed by a single space or tab).
fn unfold_ics_lines(raw: &str) -> Vec<String> {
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

/// Unescapes RFC 5545 TEXT property sequences (`\n`, `\N`, `\,`, `\;`, `\\`).
fn unescape_ics_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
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

/// Converts civil calendar date `(year, month 1..=12, day 1..=31)` to days since 1970-01-01
/// using Howard Hinnant's Gregorian algorithm (no external timezone/date crates needed).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + (doe as i64) - 719_468)
}

/// Parses RFC 5545 date/datetime values: `YYYYMMDD`, `YYYYMMDDTHHMMSS`, `YYYYMMDDTHHMMSSZ`.
/// Returns `(unix_timestamp_secs, is_all_day)`.
pub fn parse_ics_datetime(value: &str, params_str: &str) -> Option<(i64, bool)> {
    let trimmed = value.trim();
    let is_date_param = params_str.to_ascii_uppercase().contains("VALUE=DATE")
        && !params_str.to_ascii_uppercase().contains("VALUE=DATE-TIME");

    if trimmed.len() == 8 && trimmed.chars().all(|c| c.is_ascii_digit()) {
        let year: i64 = trimmed[0..4].parse().ok()?;
        let month: u32 = trimmed[4..6].parse().ok()?;
        let day: u32 = trimmed[6..8].parse().ok()?;
        let days = days_from_civil(year, month, day)?;
        return Some((days * 86_400, true));
    }

    let clean = trimmed.strip_suffix('Z').unwrap_or(trimmed);
    if clean.len() >= 15 && clean.as_bytes().get(8) == Some(&b'T') {
        let year: i64 = clean[0..4].parse().ok()?;
        let month: u32 = clean[4..6].parse().ok()?;
        let day: u32 = clean[6..8].parse().ok()?;
        let hour: i64 = clean[9..11].parse().ok()?;
        let minute: i64 = clean[11..13].parse().ok()?;
        let second: i64 = clean[13..15].parse().ok()?;
        if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) || !(0..=60).contains(&second) {
            return None;
        }
        let days = days_from_civil(year, month, day)?;
        let ts = days * 86_400 + hour * 3600 + minute * 60 + second.min(59);
        return Some((ts, is_date_param));
    }

    None
}

fn format_ics_address(params_str: &str, raw_value: &str) -> String {
    let email = raw_value
        .trim()
        .strip_prefix("mailto:")
        .or_else(|| raw_value.trim().strip_prefix("MAILTO:"))
        .unwrap_or(raw_value.trim())
        .trim();

    let mut cn: Option<String> = None;
    for part in params_str.split(';') {
        if let Some((k, v)) = part.split_once('=') {
            if k.trim().eq_ignore_ascii_case("CN") {
                let cleaned = v.trim().trim_matches('"').trim();
                if !cleaned.is_empty() {
                    cn = Some(unescape_ics_text(cleaned));
                }
            }
        }
    }

    match cn {
        Some(name) if !email.is_empty() => format!("{name} <{email}>"),
        Some(name) => name,
        None => email.to_owned(),
    }
}

/// Parses all `VEVENT` entries from an RFC 5545 `.ics` string.
pub fn parse_ics_events(raw_ics: &str) -> CoreResult<Vec<ParsedIcsEvent>> {
    let lines = unfold_ics_lines(raw_ics);
    let mut events: Vec<ParsedIcsEvent> = Vec::new();
    let mut method: Option<String> = None;

    let mut in_event = false;
    let mut uid = String::new();
    let mut summary = String::new();
    let mut description = String::new();
    let mut location = String::new();
    let mut organizer = String::new();
    let mut attendees: Vec<String> = Vec::new();
    let mut start: Option<(i64, bool)> = None;
    let mut end: Option<(i64, bool)> = None;
    let mut status = CalendarEventStatus::Confirmed;

    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.eq_ignore_ascii_case("BEGIN:VEVENT") {
            in_event = true;
            uid.clear();
            summary.clear();
            description.clear();
            location.clear();
            organizer.clear();
            attendees.clear();
            start = None;
            end = None;
            status = CalendarEventStatus::Confirmed;
            continue;
        }

        if trimmed.eq_ignore_ascii_case("END:VEVENT") {
            if in_event {
                if let Some((start_ts, all_day)) = start {
                    let default_duration = if all_day { 86_400 } else { 3600 };
                    let end_ts = end
                        .map(|(ts, _)| ts.max(start_ts))
                        .unwrap_or(start_ts + default_duration);
                    let final_uid = if uid.trim().is_empty() {
                        format!("ics-{}-{}", start_ts, Uuid::new_v4())
                    } else {
                        uid.trim().to_owned()
                    };
                    let final_summary = if summary.trim().is_empty() {
                        "(Без названия)".to_owned()
                    } else {
                        summary.trim().to_owned()
                    };

                    events.push(ParsedIcsEvent {
                        uid: final_uid,
                        summary: final_summary,
                        description: description.clone(),
                        location: location.clone(),
                        organizer: organizer.clone(),
                        attendees: attendees.clone(),
                        start_ts,
                        end_ts,
                        all_day,
                        status,
                        method: method.clone(),
                    });
                }
            }
            in_event = false;
            continue;
        }

        let Some((lhs, value)) = trimmed.split_once(':') else {
            continue;
        };
        let (prop_name, params_str) = lhs.split_once(';').unwrap_or((lhs, ""));
        let prop_upper = prop_name.trim().to_ascii_uppercase();

        if !in_event {
            if prop_upper == "METHOD" {
                let m = value.trim();
                if !m.is_empty() {
                    method = Some(m.to_ascii_uppercase());
                }
            }
            continue;
        }

        match prop_upper.as_str() {
            "UID" => uid = value.trim().to_owned(),
            "SUMMARY" => summary = unescape_ics_text(value),
            "DESCRIPTION" => description = unescape_ics_text(value),
            "LOCATION" => location = unescape_ics_text(value),
            "ORGANIZER" => organizer = format_ics_address(params_str, value),
            "ATTENDEE" => {
                let formatted = format_ics_address(params_str, value);
                if !formatted.is_empty() && !attendees.contains(&formatted) {
                    attendees.push(formatted);
                }
            }
            "DTSTART" => start = parse_ics_datetime(value, params_str),
            "DTEND" => end = parse_ics_datetime(value, params_str),
            "STATUS" => status = CalendarEventStatus::parse_str(value),
            _ => {}
        }
    }

    Ok(events)
}

fn map_calendar_event(row: &rusqlite::Row<'_>) -> rusqlite::Result<CalendarEvent> {
    let attendees_raw: String = row.get(7)?;
    let attendees: Vec<String> = serde_json::from_str(&attendees_raw).unwrap_or_default();
    let status_str: String = row.get(11)?;
    let rsvp_str: String = row.get(12)?;

    Ok(CalendarEvent {
        id: row.get(0)?,
        account_id: row.get(1)?,
        uid: row.get(2)?,
        summary: row.get(3)?,
        description: row.get(4)?,
        location: row.get(5)?,
        organizer: row.get(6)?,
        attendees,
        start_ts: row.get(8)?,
        end_ts: row.get(9)?,
        all_day: row.get::<_, i64>(10)? != 0,
        status: CalendarEventStatus::parse_str(&status_str),
        rsvp_status: RsvpStatus::parse_str(&rsvp_str),
        source_message_id: row.get(13)?,
        created_at: row.get(14)?,
        updated_at: row.get(15)?,
    })
}

pub fn list_calendar_events(
    conn: &Connection,
    account_id: Option<&str>,
    from_ts: Option<i64>,
    to_ts: Option<i64>,
) -> CoreResult<Vec<CalendarEvent>> {
    let mut clauses: Vec<String> = Vec::new();
    let mut params: Vec<SqlValue> = Vec::new();

    if let Some(acc_id) = account_id.map(str::trim).filter(|s| !s.is_empty()) {
        params.push(SqlValue::Text(acc_id.to_owned()));
        clauses.push(format!("(account_id IS NULL OR account_id = ?{})", params.len()));
    }
    if let Some(from) = from_ts {
        params.push(SqlValue::Integer(from));
        clauses.push(format!("end_ts >= ?{}", params.len()));
    }
    if let Some(to) = to_ts {
        params.push(SqlValue::Integer(to));
        clauses.push(format!("start_ts <= ?{}", params.len()));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let sql = format!(
        "SELECT id, account_id, uid, summary, description, location, organizer, attendees_json,
                start_ts, end_ts, all_day, status, rsvp_status, source_message_id, created_at, updated_at
         FROM calendar_events
         {where_sql}
         ORDER BY start_ts ASC, end_ts ASC"
    );

    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(params.iter()), map_calendar_event)?;
    let mut items = Vec::new();
    for row in rows {
        items.push(row?);
    }
    Ok(items)
}

pub fn get_calendar_event(conn: &Connection, id: &str) -> CoreResult<Option<CalendarEvent>> {
    let item = conn
        .query_row(
            "SELECT id, account_id, uid, summary, description, location, organizer, attendees_json,
                    start_ts, end_ts, all_day, status, rsvp_status, source_message_id, created_at, updated_at
             FROM calendar_events
             WHERE id = ?1",
            params![id],
            map_calendar_event,
        )
        .optional()?;
    Ok(item)
}

pub fn upsert_calendar_event(
    conn: &Connection,
    req: &SaveCalendarEvent,
) -> CoreResult<CalendarEvent> {
    let summary = req.summary.trim();
    if summary.is_empty() {
        return Err(CoreError::InvalidInput(
            "calendar event summary cannot be empty".into(),
        ));
    }
    if req.end_ts < req.start_ts {
        return Err(CoreError::InvalidInput(
            "calendar event end_ts cannot precede start_ts".into(),
        ));
    }

    let now = now_unix_secs();
    let status = req.status.unwrap_or(CalendarEventStatus::Confirmed);
    let rsvp = req.rsvp_status.unwrap_or(RsvpStatus::NeedsAction);
    let attendees_json = serde_json::to_string(&req.attendees)?;
    let uid = req
        .uid
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{}@am-client.local", Uuid::new_v4()));

    // Update by explicit id or by matching RFC 5545 UID.
    let existing = if let Some(id) = req
        .id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        get_calendar_event(conn, id)?
    } else {
        conn.query_row(
            "SELECT id, account_id, uid, summary, description, location, organizer, attendees_json,
                    start_ts, end_ts, all_day, status, rsvp_status, source_message_id, created_at, updated_at
             FROM calendar_events
             WHERE uid = ?1",
            params![uid],
            map_calendar_event,
        )
        .optional()?
    };

    if let Some(prev) = existing {
        conn.execute(
            "UPDATE calendar_events
             SET account_id = ?1, summary = ?2, description = ?3, location = ?4, organizer = ?5,
                 attendees_json = ?6, start_ts = ?7, end_ts = ?8, all_day = ?9,
                 status = ?10, rsvp_status = ?11, source_message_id = COALESCE(?12, source_message_id),
                 updated_at = ?13
             WHERE id = ?14",
            params![
                req.account_id,
                summary,
                req.description.trim(),
                req.location.trim(),
                req.organizer.trim(),
                attendees_json,
                req.start_ts,
                req.end_ts,
                i64::from(req.all_day),
                status.as_str(),
                rsvp.as_str(),
                req.source_message_id,
                now,
                prev.id,
            ],
        )?;
        return get_calendar_event(conn, &prev.id)?
            .ok_or_else(|| CoreError::NotFound(format!("calendar event {}", prev.id)));
    }

    let id = Uuid::new_v4().to_string();
    conn.execute(
        "INSERT INTO calendar_events
         (id, account_id, uid, summary, description, location, organizer, attendees_json,
          start_ts, end_ts, all_day, status, rsvp_status, source_message_id, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
        params![
            id,
            req.account_id,
            uid,
            summary,
            req.description.trim(),
            req.location.trim(),
            req.organizer.trim(),
            attendees_json,
            req.start_ts,
            req.end_ts,
            i64::from(req.all_day),
            status.as_str(),
            rsvp.as_str(),
            req.source_message_id,
            now,
            now,
        ],
    )?;

    get_calendar_event(conn, &id)?
        .ok_or_else(|| CoreError::NotFound(format!("calendar event {id}")))
}

pub fn set_event_rsvp(
    conn: &Connection,
    id: &str,
    rsvp_status: RsvpStatus,
) -> CoreResult<CalendarEvent> {
    let now = now_unix_secs();
    let affected = conn.execute(
        "UPDATE calendar_events SET rsvp_status = ?1, updated_at = ?2 WHERE id = ?3",
        params![rsvp_status.as_str(), now, id],
    )?;
    if affected == 0 {
        return Err(CoreError::NotFound(format!("calendar event {id}")));
    }
    get_calendar_event(conn, id)?.ok_or_else(|| CoreError::NotFound(format!("calendar event {id}")))
}

pub fn delete_calendar_event(conn: &Connection, id: &str) -> CoreResult<bool> {
    let affected = conn.execute("DELETE FROM calendar_events WHERE id = ?1", params![id])?;
    Ok(affected > 0)
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

fn format_ics_datetime(unix_secs: i64, all_day: bool) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    if all_day {
        format!("{year:04}{month:02}{day:02}")
    } else {
        let hour = rem / 3600;
        let minute = (rem % 3600) / 60;
        let second = rem % 60;
        format!("{year:04}{month:02}{day:02}T{hour:02}{minute:02}{second:02}Z")
    }
}

fn escape_ics_text(input: &str) -> String {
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

/// Serializes calendar events into a standard RFC 5545 `VCALENDAR` `.ics` string (SPEC.md §5 Stage 4).
pub fn export_calendar_to_ics(events: &[CalendarEvent]) -> String {
    let mut out = String::from(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//AM Client//Calendar//RU\r\nCALSCALE:GREGORIAN\r\n",
    );

    for ev in events {
        out.push_str("BEGIN:VEVENT\r\n");
        out.push_str(&format!("UID:{}\r\n", ev.uid.trim()));
        if ev.all_day {
            out.push_str(&format!(
                "DTSTART;VALUE=DATE:{}\r\n",
                format_ics_datetime(ev.start_ts, true)
            ));
            out.push_str(&format!(
                "DTEND;VALUE=DATE:{}\r\n",
                format_ics_datetime(ev.end_ts, true)
            ));
        } else {
            out.push_str(&format!(
                "DTSTART:{}\r\n",
                format_ics_datetime(ev.start_ts, false)
            ));
            out.push_str(&format!(
                "DTEND:{}\r\n",
                format_ics_datetime(ev.end_ts, false)
            ));
        }
        out.push_str(&format!("SUMMARY:{}\r\n", escape_ics_text(&ev.summary)));
        if !ev.description.trim().is_empty() {
            out.push_str(&format!(
                "DESCRIPTION:{}\r\n",
                escape_ics_text(&ev.description)
            ));
        }
        if !ev.location.trim().is_empty() {
            out.push_str(&format!("LOCATION:{}\r\n", escape_ics_text(&ev.location)));
        }
        let status_upper = match ev.status {
            CalendarEventStatus::Confirmed => "CONFIRMED",
            CalendarEventStatus::Tentative => "TENTATIVE",
            CalendarEventStatus::Cancelled => "CANCELLED",
        };
        out.push_str(&format!("STATUS:{status_upper}\r\n"));
        out.push_str("END:VEVENT\r\n");
    }

    out.push_str("END:VCALENDAR\r\n");
    out
}
