// ─────────────────────────────────────────────────────────────────────────────
// todo_store/datetime.rs — 日期时间算法、本地时区与文本/重复规则解析工具
// ─────────────────────────────────────────────────────────────────────────────

use super::types::TodoStoreError;
use std::time::{SystemTime, UNIX_EPOCH};

// ─────────────────────────────────────────────────────────────────────────────
// 日期时间算法（零第三方依赖，支持 x64/ARM64 Windows 本地时区）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct SimpleDate {
    pub year: i32,
    pub month: u32,
    pub day: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl LocalDateTime {
    pub fn date(self) -> SimpleDate {
        SimpleDate {
            year: self.year,
            month: self.month,
            day: self.day,
        }
    }

    pub fn format_hm(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

impl SimpleDate {
    pub fn from_ymd(year: i32, month: u32, day: u32) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day < 1 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    pub fn parse_ymd(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let mut parts = s.split('-');
        let y_str = parts.next()?;
        let m_str = parts.next()?;
        let d_str = parts.next()?;
        if parts.next().is_some() || y_str.len() != 4 || m_str.len() != 2 || d_str.len() != 2 {
            return None;
        }
        let year = y_str.parse::<i32>().ok()?;
        let month = m_str.parse::<u32>().ok()?;
        let day = d_str.parse::<u32>().ok()?;
        Self::from_ymd(year, month, day)
    }

    pub fn format_ymd(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Howard Hinnant civil-to-days 算法：返回相对 1970-01-01 的有符号天数
    pub fn to_days_since_epoch(self) -> i64 {
        let y = self.year as i64 - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = (y - era * 400) as u64;
        let m = self.month as u64;
        let d = self.day as u64;
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe as i64 - 719_468
    }

    /// Howard Hinnant days-to-civil 算法：从 Unix 天数反解公历日期
    pub fn from_days_since_epoch(days: i64) -> Self {
        let z = days + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe as i64 + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        Self {
            year,
            month: m as u32,
            day: d as u32,
        }
    }

    pub fn add_days(self, delta: i64) -> Self {
        Self::from_days_since_epoch(self.to_days_since_epoch() + delta)
    }

    /// ISO 8601 星期几：1 = 周一 .. 7 = 周日
    pub fn weekday_iso(self) -> u8 {
        ((self.to_days_since_epoch() + 3).rem_euclid(7) + 1) as u8
    }
}

pub fn now_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn now_utc_rfc3339() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let total_secs = dur.as_secs() as i64;
    let millis = dur.subsec_millis();
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400) as u32;
    let date = SimpleDate::from_days_since_epoch(days);
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        date.year, date.month, date.day, hour, minute, second, millis
    )
}

#[cfg(windows)]
#[repr(C)]
struct SystemTimeWin {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

#[cfg(windows)]
unsafe extern "system" {
    fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
}

pub fn local_now() -> LocalDateTime {
    #[cfg(windows)]
    {
        let mut st = SystemTimeWin {
            year: 0,
            month: 0,
            day_of_week: 0,
            day: 0,
            hour: 0,
            minute: 0,
            second: 0,
            milliseconds: 0,
        };
        // SAFETY: GetLocalTime 是 Windows kernel32 标准线程安全 API，写入传入的有效栈结构体。
        unsafe {
            GetLocalTime(&mut st);
        }
        LocalDateTime {
            year: st.year as i32,
            month: st.month as u32,
            day: st.day as u32,
            hour: st.hour as u32,
            minute: st.minute as u32,
            second: st.second as u32,
        }
    }
    #[cfg(not(windows))]
    {
        let dur = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let total_secs = dur.as_secs() as i64;
        let days = total_secs.div_euclid(86_400);
        let secs_of_day = total_secs.rem_euclid(86_400) as u32;
        let date = SimpleDate::from_days_since_epoch(days);
        LocalDateTime {
            year: date.year,
            month: date.month,
            day: date.day,
            hour: secs_of_day / 3600,
            minute: (secs_of_day % 3600) / 60,
            second: secs_of_day % 60,
        }
    }
}

pub fn parse_due_expr(raw: &str, today: SimpleDate) -> Result<String, TodoStoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TodoStoreError::InvalidInput(
            "due date cannot be empty (use YYYY-MM-DD, today, tomorrow, +Nd, or clear)".into(),
        ));
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "today" {
        return Ok(today.format_ymd());
    }
    if lower == "tomorrow" {
        return Ok(today.add_days(1).format_ymd());
    }
    if lower == "yesterday" {
        return Ok(today.add_days(-1).format_ymd());
    }
    if let Some(rest) = lower.strip_prefix('+') {
        let digits = rest.strip_suffix('d').unwrap_or(rest);
        if !digits.is_empty() {
            if let Ok(days) = digits.parse::<i64>() {
                if (0..=36500).contains(&days) {
                    return Ok(today.add_days(days).format_ymd());
                }
            }
        }
        return Err(TodoStoreError::InvalidInput(format!(
            "invalid relative due date '{}' (expected +Nd such as +3d)",
            trimmed
        )));
    }
    if let Some(d) = SimpleDate::parse_ymd(trimmed) {
        return Ok(d.format_ymd());
    }
    Err(TodoStoreError::InvalidInput(format!(
        "invalid due date '{}' (expected YYYY-MM-DD, today, tomorrow, or +Nd)",
        trimmed
    )))
}

pub fn parse_reminder_expr(raw: &str) -> Result<String, TodoStoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TodoStoreError::InvalidInput(
            "reminder timestamp cannot be empty (expected \"YYYY-MM-DD HH:MM\")".into(),
        ));
    }
    let (date_part, time_part) = if let Some((d, t)) = trimmed.split_once(' ') {
        (d.trim(), t.trim())
    } else if let Some((d, t)) = trimmed.split_once('T') {
        (d.trim(), t.trim())
    } else {
        return Err(TodoStoreError::InvalidInput(format!(
            "invalid reminder '{}' (expected \"YYYY-MM-DD HH:MM\")",
            trimmed
        )));
    };
    let date = SimpleDate::parse_ymd(date_part).ok_or_else(|| {
        TodoStoreError::InvalidInput(format!(
            "invalid date in reminder '{}' (expected \"YYYY-MM-DD HH:MM\")",
            trimmed
        ))
    })?;
    let time_clean = time_part.trim_end_matches('Z');
    let mut tparts = time_clean.split(':');
    let h_str = tparts.next().unwrap_or("");
    let m_str = tparts.next().unwrap_or("");
    let s_opt = tparts.next();
    if tparts.next().is_some() || h_str.len() != 2 || m_str.len() != 2 {
        return Err(TodoStoreError::InvalidInput(format!(
            "invalid time in reminder '{}' (expected \"YYYY-MM-DD HH:MM\")",
            trimmed
        )));
    }
    let hour = h_str.parse::<u32>().map_err(|_| {
        TodoStoreError::InvalidInput(format!("invalid hour in reminder '{}'", trimmed))
    })?;
    let minute = m_str.parse::<u32>().map_err(|_| {
        TodoStoreError::InvalidInput(format!("invalid minute in reminder '{}'", trimmed))
    })?;
    if hour > 23 || minute > 59 {
        return Err(TodoStoreError::InvalidInput(format!(
            "time out of range in reminder '{}'",
            trimmed
        )));
    }
    if let Some(s_str) = s_opt {
        let sec_digits = s_str.split('.').next().unwrap_or("");
        let sec = sec_digits.parse::<u32>().map_err(|_| {
            TodoStoreError::InvalidInput(format!("invalid second in reminder '{}'", trimmed))
        })?;
        if sec > 59 {
            return Err(TodoStoreError::InvalidInput(format!(
                "second out of range in reminder '{}'",
                trimmed
            )));
        }
    }
    Ok(format!("{} {:02}:{:02}", date.format_ymd(), hour, minute))
}

fn extract_hm_from_reminder(raw: &str) -> Option<(u32, u32)> {
    let trimmed = raw.trim();
    let (_, time_part) = trimmed
        .split_once(' ')
        .or_else(|| trimmed.split_once('T'))?;
    let mut parts = time_part.trim().split(':');
    let h = parts.next()?.parse::<u32>().ok()?;
    let m = parts.next()?.get(0..2)?.parse::<u32>().ok()?;
    if h <= 23 && m <= 59 {
        Some((h, m))
    } else {
        None
    }
}

pub fn shift_reminder_for_next_due(old_reminder_at: &str, next_due: SimpleDate) -> String {
    let Some((hour, minute)) = extract_hm_from_reminder(old_reminder_at) else {
        return String::new();
    };
    format!("{} {:02}:{:02}", next_due.format_ymd(), hour, minute)
}

pub fn normalize_line_breaks(raw: &str) -> String {
    if !raw.contains(['\r', '\u{000B}', '\u{0085}', '\u{2028}', '\u{2029}']) {
        return raw.to_string();
    }
    raw.replace("\r\n", "\n")
        .replace(['\r', '\u{000B}', '\u{0085}', '\u{2028}', '\u{2029}'], "\n")
}

pub fn parse_repeat_days(raw: &str) -> Result<Vec<u8>, TodoStoreError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TodoStoreError::InvalidInput(
            "repeat days cannot be empty (expected comma-separated 1..7, e.g. 1,3,5)".into(),
        ));
    }
    let mut days = Vec::new();
    for token in trimmed.split(|c| c == ',' || c == ';' || c == ' ') {
        let t = token.trim();
        if t.is_empty() {
            continue;
        }
        let d = match t.to_ascii_lowercase().as_str() {
            "1" | "mon" | "monday" => 1,
            "2" | "tue" | "tuesday" => 2,
            "3" | "wed" | "wednesday" => 3,
            "4" | "thu" | "thursday" => 4,
            "5" | "fri" | "friday" => 5,
            "6" | "sat" | "saturday" => 6,
            "7" | "sun" | "sunday" => 7,
            other => {
                return Err(TodoStoreError::InvalidInput(format!(
                    "invalid weekday '{}' in --repeat-days (expected 1..7 or mon..sun)",
                    other
                )))
            }
        };
        days.push(d);
    }
    if days.is_empty() {
        return Err(TodoStoreError::InvalidInput(
            "repeat days cannot be empty (expected 1..7, e.g. 1,3,5)".into(),
        ));
    }
    days.sort_unstable();
    days.dedup();
    Ok(days)
}

pub fn normalize_tag_token(raw: &str) -> Result<String, TodoStoreError> {
    let stripped = raw.trim().strip_prefix('#').unwrap_or(raw.trim()).trim();
    if stripped.is_empty() {
        return Err(TodoStoreError::InvalidInput("tag cannot be empty".into()));
    }
    if stripped.chars().any(char::is_whitespace) {
        return Err(TodoStoreError::InvalidInput(format!(
            "tag '{}' cannot contain whitespace",
            stripped
        )));
    }
    Ok(stripped.to_string())
}

pub fn extract_hashtags(title: &str) -> Vec<String> {
    let mut tags = Vec::new();
    for token in title.split_whitespace() {
        if let Some(rest) = token.strip_prefix('#') {
            let clean: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '-')
                .collect();
            if !clean.is_empty() && !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(&clean)) {
                tags.push(clean);
            }
        }
    }
    tags
}

pub fn format_appended_note(
    existing: &str,
    addition: &str,
    timestamp_hm: &str,
    agent: Option<&str>,
) -> String {
    let norm_add = normalize_line_breaks(addition);
    let body = norm_add.trim();
    if body.is_empty() {
        return normalize_line_breaks(existing);
    }
    let header = match agent.map(str::trim).filter(|s| !s.is_empty()) {
        Some(a) => format!("[{timestamp_hm} · {a}]"),
        None => format!("[{timestamp_hm}]"),
    };
    let entry = if body.contains('\n') {
        format!("{header}\n{body}")
    } else {
        format!("{header} {body}")
    };

    let norm_existing = normalize_line_breaks(existing);
    let existing_trimmed = norm_existing.trim_end();
    if existing_trimmed.is_empty() {
        entry
    } else {
        format!("{existing_trimmed}\n\n{entry}")
    }
}

pub fn truncate_single_line(raw: &str, max_chars: usize) -> String {
    let collapsed: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = String::new();
    let mut count = 0usize;
    for ch in collapsed.chars() {
        if count >= max_chars {
            out.push_str("...");
            return out;
        }
        out.push(ch);
        count += 1;
    }
    out
}
