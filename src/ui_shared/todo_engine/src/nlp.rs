// ─────────────────────────────────────────────────────────────────────────────
// nlp.rs — 0ms 纯离线中英文自然语言待办解析器（对标 Todoist / Things 3 Quick Add）
//
// 职责:
//   - 零网络、零外部依赖，亚毫秒解析中英文混合自然语言输入：
//     日期（今天/明天/后天/N天后/本周X/下周X/M月D日/YYYY-MM-DD/today/tomorrow/next mon）
//     时刻（上午/下午/晚上/今晚 + 9点半/15:30/3pm）与相对提醒（30分钟后/2小时后/in 30m/in 2h）
//     循环（每天/工作日/每周一/每月/每年/daily/weekdays/weekly/monthly/yearly）
//     重要标记（! / ！ / 重要 / 紧急 / urgent / important / p0 / p1）
//     标签（#tag）与目标清单路由（@清单名）
//   - 精准剥离已解析指令令牌，输出干净标题与可视化解析胶囊列表（NlpPreviewChip）
//   - 若用户输入以 `#ai ` / `#AI ` / `/ai ` 开头，标记为 `is_ai_command = true` 交由 LLM 增强引擎处理
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{days_in_month, RecurrenceRule};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Timelike};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NlpChipKind {
    DueDate,
    Reminder,
    Recurrence,
    Important,
    List,
    Tag,
    AiCommand,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NlpPreviewChip {
    pub kind: NlpChipKind,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NlpParseResult {
    pub clean_title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub recurrence: RecurrenceRule,
    pub recurrence_interval: u32,
    pub recurrence_weekdays: Vec<u8>,
    pub important: bool,
    pub in_my_day: bool,
    pub target_list_name: Option<String>,
    pub tags: Vec<String>,
    pub is_ai_command: bool,
    pub ai_prompt: String,
    pub chips: Vec<NlpPreviewChip>,
}

impl NlpParseResult {
    pub fn has_extracted_metadata(&self) -> bool {
        !self.due_date.is_empty()
            || !self.reminder_at.is_empty()
            || self.recurrence != RecurrenceRule::None
            || self.important
            || self.target_list_name.is_some()
            || !self.tags.is_empty()
            || self.is_ai_command
    }
}

/// 入口：基于当前本地时间解析自然语言待办输入
pub fn parse_natural_todo_now(raw: &str, known_list_names: &[String]) -> NlpParseResult {
    parse_natural_todo_at(raw, Local::now(), known_list_names)
}

/// 确定性纯函数入口（给定参考时间 `now`，便于单元测试 100% 稳定断言）
pub fn parse_natural_todo_at(
    raw: &str,
    now: DateTime<Local>,
    known_list_names: &[String],
) -> NlpParseResult {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return NlpParseResult::default();
    }

    // 1. 识别 #AI / /ai 指令前缀（触发 LLM 批量解析/拆解模式）
    for prefix in ["#ai ", "#AI ", "#Ai ", "/ai ", "/AI ", "ai: ", "AI: "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            let prompt = rest.trim().to_string();
            return NlpParseResult {
                clean_title: prompt.clone(),
                is_ai_command: true,
                ai_prompt: prompt,
                recurrence_interval: 1,
                chips: vec![NlpPreviewChip {
                    kind: NlpChipKind::AiCommand,
                    label: "AI 智能拆解".to_string(),
                }],
                ..Default::default()
            };
        }
    }

    let mut res = NlpParseResult {
        recurrence_interval: 1,
        ..Default::default()
    };
    let mut work = trimmed.to_string();
    let today = now.date_naive();
    let mut parsed_date: Option<NaiveDate> = None;
    let mut parsed_time: Option<(u32, u32)> = None;
    let mut explicit_reminder_dt: Option<DateTime<Local>> = None;

    // 2. 提取 @清单名（匹配已有清单或任意紧跟非空白短词）
    if let Some((list_name, updated)) = extract_at_list(&work, known_list_names) {
        res.target_list_name = Some(list_name);
        work = updated;
    }

    // 3. 提取 #标签（剥离进 tags，避免标题残留过多标签符号）
    let (tags, updated_after_tags) = extract_inline_tags(&work);
    if !tags.is_empty() {
        res.tags = tags;
        work = updated_after_tags;
    }

    // 4. 提取重要星标（! / ！ / 重要 / 紧急 / urgent / important / p0 / p1）
    if let Some(updated) = extract_importance(&work) {
        res.important = true;
        work = updated;
    }

    // 5. 提取相对倒计时提醒（30分钟后 / 半小时后 / 2小时后 / in 30m / in 2h）
    if let Some((dt, updated)) = extract_relative_countdown(&work, now) {
        explicit_reminder_dt = Some(dt);
        parsed_date = Some(dt.date_naive());
        parsed_time = Some((dt.hour(), dt.minute()));
        work = updated;
    }

    // 6. 提取循环规则（每天 / 每个工作日 / 每周一 / 每月 / 每年 / daily / weekdays / weekly / monthly / yearly）
    if let Some((rule, wd, updated)) = extract_recurrence(&work) {
        res.recurrence = rule;
        if let Some(w) = wd {
            res.recurrence_weekdays = vec![w];
            if parsed_date.is_none() {
                parsed_date = Some(next_weekday_on_or_after(today, w, false));
            }
        }
        work = updated;
    }

    // 7. 提取日期（YYYY-MM-DD / M月D日 / 今天 / 明天 / 后天 / 大后天 / N天后 / 本周X / 下周X / today / tomorrow / next mon）
    if parsed_date.is_none() {
        if let Some((d, is_today_word, updated)) = extract_date(&work, today) {
            parsed_date = Some(d);
            if is_today_word {
                res.in_my_day = true;
            }
            work = updated;
        }
    }

    // 8. 提取时刻（下午3点半 / 晚上8点 / 今晚9点 / 15:30 / 3pm / 9:30am）
    if parsed_time.is_none() {
        if let Some((hm, implied_today, updated)) = extract_time_of_day(&work) {
            parsed_time = Some(hm);
            if implied_today && parsed_date.is_none() {
                parsed_date = Some(today);
                res.in_my_day = true;
            }
            work = updated;
        }
    }

    // 9. 组装日期与提醒字段
    if let Some(dt) = explicit_reminder_dt {
        res.due_date = dt.date_naive().format("%Y-%m-%d").to_string();
        res.reminder_at = dt.format("%Y-%m-%d %H:%M").to_string();
        if dt.date_naive() == today {
            res.in_my_day = true;
        }
    } else {
        if let Some((h, m)) = parsed_time {
            let target_day = parsed_date.unwrap_or_else(|| {
                let candidate = today.and_hms_opt(h, m, 0);
                if let Some(ndt) = candidate {
                    if let Some(dt) = Local.from_local_datetime(&ndt).earliest() {
                        if dt <= now {
                            return today + Duration::days(1);
                        }
                    }
                }
                today
            });
            parsed_date = Some(target_day);
            res.reminder_at = format!("{} {:02}:{:02}", target_day.format("%Y-%m-%d"), h, m);
        }
        if let Some(d) = parsed_date {
            res.due_date = d.format("%Y-%m-%d").to_string();
            if d == today {
                res.in_my_day = true;
            }
        }
    }

    // 10. 清理多余空白与孤立标点，兜底若剥空则保留原始输入
    let cleaned = cleanup_title(&work);
    res.clean_title = if cleaned.is_empty() {
        trimmed.to_string()
    } else {
        cleaned
    };

    // 11. 构建可视化解析预览胶囊
    if !res.due_date.is_empty() {
        let lbl = format_due_chip(&res.due_date, today);
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::DueDate,
            label: lbl,
        });
    }
    if !res.reminder_at.is_empty() {
        let time_part = res
            .reminder_at
            .split_whitespace()
            .nth(1)
            .unwrap_or(&res.reminder_at);
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::Reminder,
            label: format!("提醒 {time_part}"),
        });
    }
    if res.recurrence != RecurrenceRule::None {
        let lbl = match res.recurrence {
            RecurrenceRule::Daily => "每天".to_string(),
            RecurrenceRule::Weekdays => "每个工作日".to_string(),
            RecurrenceRule::Weekly => {
                if let Some(&wd) = res.recurrence_weekdays.first() {
                    format!("每{}", weekday_zh(wd))
                } else {
                    "每周".to_string()
                }
            }
            RecurrenceRule::Monthly => "每月".to_string(),
            RecurrenceRule::Yearly => "每年".to_string(),
            RecurrenceRule::None => String::new(),
        };
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::Recurrence,
            label: lbl,
        });
    }
    if res.important {
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::Important,
            label: "重要".to_string(),
        });
    }
    if let Some(ref list_name) = res.target_list_name {
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::List,
            label: format!("@{list_name}"),
        });
    }
    for tag in &res.tags {
        res.chips.push(NlpPreviewChip {
            kind: NlpChipKind::Tag,
            label: format!("#{tag}"),
        });
    }

    res
}

fn format_due_chip(iso: &str, today: NaiveDate) -> String {
    if let Ok(d) = NaiveDate::parse_from_str(iso, "%Y-%m-%d") {
        let diff = (d - today).num_days();
        return match diff {
            0 => "今天".to_string(),
            1 => "明天".to_string(),
            2 => "后天".to_string(),
            _ if d.year() == today.year() => format!("{}月{}日", d.month(), d.day()),
            _ => iso.to_string(),
        };
    }
    iso.to_string()
}

fn weekday_zh(wd: u8) -> &'static str {
    match wd {
        1 => "周一",
        2 => "周二",
        3 => "周三",
        4 => "周四",
        5 => "周五",
        6 => "周六",
        7 => "周日",
        _ => "周",
    }
}

fn cleanup_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | '，' | ';' | '；' | ':' | '：' | '-')
    })
    .trim()
    .to_string()
}

fn strip_span(s: &str, start: usize, end: usize) -> String {
    let mut out = String::with_capacity(s.len());
    out.push_str(&s[..start]);
    out.push(' ');
    out.push_str(&s[end..]);
    out
}

fn extract_at_list(input: &str, known_list_names: &[String]) -> Option<(String, String)> {
    // 优先匹配已知清单完整名（支持含空格的清单名，如 @Q4 交付）
    for name in known_list_names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let needle = format!("@{trimmed}");
        if let Some(pos) = input.find(&needle) {
            let end = pos + needle.len();
            let before_ok = pos == 0 || input[..pos].chars().last().map(|c| c.is_whitespace()).unwrap_or(true);
            let after_ok = end == input.len() || input[end..].chars().next().map(|c| c.is_whitespace()).unwrap_or(true);
            if before_ok && after_ok {
                return Some((trimmed.to_string(), strip_span(input, pos, end)));
            }
        }
    }
    // 通用单令牌 @清单名（排除邮箱 xxx@yyy.com）
    for (idx, ch) in input.char_indices() {
        if ch != '@' {
            continue;
        }
        let before_ok = idx == 0 || input[..idx].chars().last().map(|c| c.is_whitespace()).unwrap_or(true);
        if !before_ok {
            continue;
        }
        let rest = &input[idx + 1..];
        let token_len = rest
            .char_indices()
            .find(|&(_, c)| c.is_whitespace() || matches!(c, ',' | '，' | '。' | ';'))
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let token = &rest[..token_len];
        if !token.is_empty() && !token.contains('.') {
            return Some((token.to_string(), strip_span(input, idx, idx + 1 + token_len)));
        }
    }
    None
}

fn extract_inline_tags(input: &str) -> (Vec<String>, String) {
    let mut tags = Vec::new();
    let mut kept = Vec::new();
    for tok in input.split_whitespace() {
        if let Some(raw) = tok.strip_prefix('#') {
            let clean = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-' && !is_cjk(c));
            if !clean.is_empty() && !clean.eq_ignore_ascii_case("ai") {
                if !tags.iter().any(|t: &String| t.eq_ignore_ascii_case(clean)) {
                    tags.push(clean.to_string());
                }
                continue;
            }
        }
        kept.push(tok);
    }
    (tags, kept.join(" "))
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

fn extract_importance(input: &str) -> Option<String> {
    // 尾部/独立感叹号或关键词
    for kw in ["【重要】", "[重要]", "【紧急】", "[紧急]", "重要", "紧急", "高优"] {
        if let Some(pos) = input.find(kw) {
            return Some(strip_span(input, pos, pos + kw.len()));
        }
    }
    let tokens: Vec<&str> = input.split_whitespace().collect();
    for (idx, &tok) in tokens.iter().enumerate() {
        let lower = tok.to_ascii_lowercase();
        if matches!(lower.as_str(), "!" | "！" | "!!" | "urgent" | "important" | "p0" | "p1" | "!important") {
            let mut rebuilt = Vec::with_capacity(tokens.len().saturating_sub(1));
            for (i, &t) in tokens.iter().enumerate() {
                if i != idx {
                    rebuilt.push(t);
                }
            }
            return Some(rebuilt.join(" "));
        }
    }
    if let Some(stripped) = input.trim_end().strip_suffix('!').or_else(|| input.trim_end().strip_suffix('！')) {
        if !stripped.trim().is_empty() {
            return Some(stripped.to_string());
        }
    }
    None
}

fn extract_relative_countdown(input: &str, now: DateTime<Local>) -> Option<(DateTime<Local>, String)> {
    if let Some(pos) = input.find("半小时后") {
        return Some((now + Duration::minutes(30), strip_span(input, pos, pos + "半小时后".len())));
    }
    if let Some(pos) = input.find("半个小时后") {
        return Some((now + Duration::minutes(30), strip_span(input, pos, pos + "半个小时后".len())));
    }
    // 中文 "<数字>分钟后" / "<数字>小时后" / "<数字>个小时后"
    for (unit, mult_mins) in [("分钟后", 1i64), ("小时后", 60i64), ("个小时后", 60i64)] {
        if let Some(u_pos) = input.find(unit) {
            let before = &input[..u_pos];
            let digit_start = before
                .char_indices()
                .rev()
                .take_while(|&(_, c)| c.is_ascii_digit())
                .last()
                .map(|(i, _)| i);
            if let Some(ds) = digit_start {
                if let Ok(n) = before[ds..].parse::<i64>() {
                    if n > 0 && n <= 720 {
                        return Some((
                            now + Duration::minutes(n * mult_mins),
                            strip_span(input, ds, u_pos + unit.len()),
                        ));
                    }
                }
            }
        }
    }
    // 英文 "in 30m" / "in 30 min" / "in 2h" / "in 2 hours"
    let lower = input.to_ascii_lowercase();
    if let Some(in_pos) = find_word_ci(&lower, "in") {
        let rest = &lower[in_pos + 2..];
        let trimmed_ws = rest.len() - rest.trim_start().len();
        let num_start = in_pos + 2 + trimmed_ws;
        let num_slice = &lower[num_start..];
        let num_len = num_slice.bytes().take_while(|b| b.is_ascii_digit()).count();
        if num_len > 0 {
            if let Ok(n) = num_slice[..num_len].parse::<i64>() {
                let after_num = &num_slice[num_len..];
                let ws2 = after_num.len() - after_num.trim_start().len();
                let unit_slice = &after_num[ws2..];
                for (u, mult) in [
                    ("minutes", 1i64),
                    ("minute", 1),
                    ("mins", 1),
                    ("min", 1),
                    ("m", 1),
                    ("hours", 60),
                    ("hour", 60),
                    ("hrs", 60),
                    ("hr", 60),
                    ("h", 60),
                ] {
                    if let Some(tail) = unit_slice.strip_prefix(u) {
                        let boundary_ok = tail.is_empty()
                            || !tail.chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
                        if boundary_ok && n > 0 && n <= 720 {
                            let end = num_start + num_len + ws2 + u.len();
                            return Some((
                                now + Duration::minutes(n * mult),
                                strip_span(input, in_pos, end),
                            ));
                        }
                    }
                }
            }
        }
    }
    None
}

fn find_word_ci(lower: &str, word: &str) -> Option<usize> {
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find(word) {
        let pos = search_from + rel;
        let end = pos + word.len();
        let before_ok = pos == 0
            || !lower[..pos].chars().last().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
        let after_ok = end == lower.len()
            || !lower[end..].chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
        if before_ok && after_ok {
            return Some(pos);
        }
        search_from = end;
    }
    None
}

fn extract_recurrence(input: &str) -> Option<(RecurrenceRule, Option<u8>, String)> {
    // 中文每周指定星期几：每周一..每周日 / 每星期一..每星期日
    for (pat, wd) in [
        ("每周一", 1u8), ("每周二", 2), ("每周三", 3), ("每周四", 4), ("每周五", 5), ("每周六", 6), ("每周日", 7), ("每周天", 7),
        ("每星期一", 1), ("每星期二", 2), ("每星期三", 3), ("每星期四", 4), ("每星期五", 5), ("每星期六", 6), ("每星期日", 7), ("每星期天", 7),
    ] {
        if let Some(pos) = input.find(pat) {
            return Some((RecurrenceRule::Weekly, Some(wd), strip_span(input, pos, pos + pat.len())));
        }
    }
    for (pat, rule) in [
        ("每个工作日", RecurrenceRule::Weekdays),
        ("工作日", RecurrenceRule::Weekdays),
        ("每天", RecurrenceRule::Daily),
        ("每日", RecurrenceRule::Daily),
        ("每周", RecurrenceRule::Weekly),
        ("每星期", RecurrenceRule::Weekly),
        ("每月", RecurrenceRule::Monthly),
        ("每年", RecurrenceRule::Yearly),
    ] {
        if let Some(pos) = input.find(pat) {
            return Some((rule, None, strip_span(input, pos, pos + pat.len())));
        }
    }
    let lower = input.to_ascii_lowercase();
    for (pat, rule) in [
        ("every weekday", RecurrenceRule::Weekdays),
        ("every day", RecurrenceRule::Daily),
        ("weekdays", RecurrenceRule::Weekdays),
        ("daily", RecurrenceRule::Daily),
        ("weekly", RecurrenceRule::Weekly),
        ("monthly", RecurrenceRule::Monthly),
        ("yearly", RecurrenceRule::Yearly),
    ] {
        if let Some(pos) = find_word_ci(&lower, pat) {
            return Some((rule, None, strip_span(input, pos, pos + pat.len())));
        }
    }
    None
}

fn next_weekday_on_or_after(today: NaiveDate, target_wd: u8, force_next_week: bool) -> NaiveDate {
    let cur = today.weekday().number_from_monday() as i64;
    let tgt = target_wd as i64;
    let delta = if force_next_week {
        (8 - cur) + (tgt - 1)
    } else if tgt >= cur {
        tgt - cur
    } else {
        7 - (cur - tgt)
    };
    today + Duration::days(delta)
}

fn extract_date(input: &str, today: NaiveDate) -> Option<(NaiveDate, bool, String)> {
    // 1. ISO YYYY-MM-DD
    for (idx, _) in input.match_indices('-') {
        if idx >= 4 && input.len() >= idx + 6 {
            let cand_start = idx - 4;
            let cand_end = idx + 6;
            if input.is_char_boundary(cand_start) && input.is_char_boundary(cand_end) {
                let slice = &input[cand_start..cand_end];
                if let Ok(d) = NaiveDate::parse_from_str(slice, "%Y-%m-%d") {
                    return Some((d, d == today, strip_span(input, cand_start, cand_end)));
                }
            }
        }
    }

    // 2. 中文相对日
    for (pat, offset) in [
        ("大后天", 3i64),
        ("后天", 2),
        ("明天", 1),
        ("明日", 1),
        ("今天", 0),
        ("今日", 0),
    ] {
        if let Some(pos) = input.find(pat) {
            let d = today + Duration::days(offset);
            return Some((d, offset == 0, strip_span(input, pos, pos + pat.len())));
        }
    }

    // 3. 中文 N天后
    if let Some(u_pos) = input.find("天后") {
        let before = &input[..u_pos];
        if let Some(ds) = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_ascii_digit())
            .last()
            .map(|(i, _)| i)
        {
            if let Ok(n) = before[ds..].parse::<i64>() {
                if (1..=3650).contains(&n) {
                    let d = today + Duration::days(n);
                    return Some((d, false, strip_span(input, ds, u_pos + "天后".len())));
                }
            }
        }
    }

    // 4. 中文下周X / 本周X / 周X / 星期X
    let zh_days = [
        ("一", 1u8), ("二", 2), ("三", 3), ("四", 4), ("五", 5), ("六", 6), ("日", 7), ("天", 7),
    ];
    for (prefix, force_next) in [
        ("下星期", true),
        ("下周", true),
        ("本星期", false),
        ("本周", false),
        ("星期", false),
        ("周", false),
    ] {
        for (d_zh, wd) in zh_days {
            let pat = format!("{prefix}{d_zh}");
            if let Some(pos) = input.find(&pat) {
                let d = next_weekday_on_or_after(today, wd, force_next);
                return Some((d, d == today, strip_span(input, pos, pos + pat.len())));
            }
        }
    }

    // 5. 中文 M月D日 / M月D号
    if let Some(m_pos) = input.find('月') {
        let before = &input[..m_pos];
        if let Some(ms) = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_ascii_digit())
            .last()
            .map(|(i, _)| i)
        {
            if let Ok(month) = before[ms..].parse::<u32>() {
                if (1..=12).contains(&month) {
                    let after_m = &input[m_pos + '月'.len_utf8()..];
                    let d_len = after_m.bytes().take_while(|b| b.is_ascii_digit()).count();
                    if d_len > 0 {
                        if let Ok(day) = after_m[..d_len].parse::<u32>() {
                            let tail = &after_m[d_len..];
                            let suffix_len = if tail.starts_with('日') {
                                '日'.len_utf8()
                            } else if tail.starts_with('号') {
                                '号'.len_utf8()
                            } else {
                                0
                            };
                            if suffix_len > 0 {
                                let mut year = today.year();
                                let clamped_day = day.min(days_in_month(year, month));
                                if let Some(mut d) = NaiveDate::from_ymd_opt(year, month, clamped_day) {
                                    if d < today {
                                        year += 1;
                                        let c2 = day.min(days_in_month(year, month));
                                        if let Some(next_y) = NaiveDate::from_ymd_opt(year, month, c2) {
                                            d = next_y;
                                        }
                                    }
                                    let end = m_pos + '月'.len_utf8() + d_len + suffix_len;
                                    return Some((d, d == today, strip_span(input, ms, end)));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // 6. 英文 today / tomorrow / next mon..sun
    let lower = input.to_ascii_lowercase();
    for (pat, offset) in [("tomorrow", 1i64), ("tmr", 1), ("today", 0)] {
        if let Some(pos) = find_word_ci(&lower, pat) {
            let d = today + Duration::days(offset);
            return Some((d, offset == 0, strip_span(input, pos, pos + pat.len())));
        }
    }
    for (en_wd, wd) in [
        ("monday", 1u8), ("mon", 1), ("tuesday", 2), ("tue", 2),
        ("wednesday", 3), ("wed", 3), ("thursday", 4), ("thu", 4),
        ("friday", 5), ("fri", 5), ("saturday", 6), ("sat", 6),
        ("sunday", 7), ("sun", 7),
    ] {
        let next_pat = format!("next {en_wd}");
        if let Some(pos) = find_word_ci(&lower, &next_pat) {
            let d = next_weekday_on_or_after(today, wd, true);
            return Some((d, false, strip_span(input, pos, pos + next_pat.len())));
        }
    }
    None
}

fn extract_time_of_day(input: &str) -> Option<((u32, u32), bool, String)> {
    // 1. 中文时段 + X点(半/Y分) 或 HH:MM
    let periods = [
        ("今晚", 12u32, true),
        ("明早", 0u32, false),
        ("晚上", 12u32, false),
        ("傍晚", 12u32, false),
        ("下午", 12u32, false),
        ("中午", 0u32, false),
        ("上午", 0u32, false),
        ("早上", 0u32, false),
        ("凌晨", 0u32, false),
    ];

    for (p_zh, pm_shift, implied_today) in periods {
        if let Some(p_pos) = input.find(p_zh) {
            let after_p = &input[p_pos + p_zh.len()..];
            let ws = after_p.len() - after_p.trim_start().len();
            let sub = &after_p[ws..];
            if let Some((mut h, m, consumed)) = parse_clock_prefix(sub) {
                if pm_shift == 12 && (1..=11).contains(&h) {
                    h += 12;
                }
                if h <= 23 && m <= 59 {
                    let end = p_pos + p_zh.len() + ws + consumed;
                    return Some(((h, m), implied_today, strip_span(input, p_pos, end)));
                }
            }
        }
    }

    // 2. 独立中文 X点半 / X点Y分 / X点
    if let Some(dot_pos) = input.find('点') {
        let before = &input[..dot_pos];
        if let Some(hs) = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_ascii_digit())
            .last()
            .map(|(i, _)| i)
        {
            if let Some((h, m, consumed)) = parse_clock_prefix(&input[hs..]) {
                if h <= 23 && m <= 59 {
                    return Some(((h, m), false, strip_span(input, hs, hs + consumed)));
                }
            }
        }
    }

    // 3. 独立 HH:MM (带可选 am/pm) 或 3pm / 9am
    for (idx, _) in input.match_indices(':') {
        let before = &input[..idx];
        let h_start = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| c.is_ascii_digit())
            .last()
            .map(|(i, _)| i);
        if let Some(hs) = h_start {
            let before_ok = hs == 0
                || !input[..hs].chars().last().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
            if before_ok {
                if let Some((h, m, consumed)) = parse_clock_prefix(&input[hs..]) {
                    if h <= 23 && m <= 59 {
                        return Some(((h, m), false, strip_span(input, hs, hs + consumed)));
                    }
                }
            }
        }
    }

    // 4. 英文 3pm / 9am
    let lower = input.to_ascii_lowercase();
    for suffix in ["pm", "am"] {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(suffix) {
            let s_pos = from + rel;
            let end = s_pos + 2;
            let after_ok = end == lower.len()
                || !lower[end..].chars().next().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
            if after_ok {
                let before = &lower[..s_pos];
                if let Some(hs) = before
                    .char_indices()
                    .rev()
                    .take_while(|&(_, c)| c.is_ascii_digit())
                    .last()
                    .map(|(i, _)| i)
                {
                    let before_ok = hs == 0
                        || !lower[..hs].chars().last().map(|c| c.is_ascii_alphanumeric()).unwrap_or(false);
                    if before_ok {
                        if let Ok(mut h) = before[hs..].parse::<u32>() {
                            if (1..=12).contains(&h) {
                                if suffix == "pm" && h < 12 {
                                    h += 12;
                                } else if suffix == "am" && h == 12 {
                                    h = 0;
                                }
                                return Some(((h, 0), false, strip_span(input, hs, end)));
                            }
                        }
                    }
                }
            }
            from = end;
        }
    }

    None
}

/// 解析位于字符串开头的时钟表达：`15:30` / `3:30pm` / `3点半` / `9点15分` / `9点`
fn parse_clock_prefix(s: &str) -> Option<(u32, u32, usize)> {
    let h_len = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if h_len == 0 || h_len > 2 {
        return None;
    }
    let mut h: u32 = s[..h_len].parse().ok()?;
    let rest = &s[h_len..];

    // 格式 A: HH:MM[am|pm]
    if let Some(after_colon) = rest.strip_prefix(':') {
        let m_len = after_colon.bytes().take_while(|b| b.is_ascii_digit()).count();
        if m_len == 2 {
            let m: u32 = after_colon[..2].parse().ok()?;
            let mut consumed = h_len + 1 + 2;
            let tail_bytes = after_colon[2..].as_bytes();
            if tail_bytes.len() >= 2 && tail_bytes[..2].eq_ignore_ascii_case(b"pm") {
                if (1..=11).contains(&h) {
                    h += 12;
                }
                consumed += 2;
            } else if tail_bytes.len() >= 2 && tail_bytes[..2].eq_ignore_ascii_case(b"am") {
                if h == 12 {
                    h = 0;
                }
                consumed += 2;
            }
            return Some((h, m, consumed));
        }
    }

    // 格式 B: X点半 / X点Y分 / X点整 / X点
    if let Some(after_dot) = rest.strip_prefix('点') {
        let dot_len = '点'.len_utf8();
        if after_dot.starts_with('半') {
            return Some((h, 30, h_len + dot_len + '半'.len_utf8()));
        }
        if after_dot.starts_with('整') {
            return Some((h, 0, h_len + dot_len + '整'.len_utf8()));
        }
        let m_len = after_dot.bytes().take_while(|b| b.is_ascii_digit()).count();
        if m_len > 0 && m_len <= 2 {
            let m: u32 = after_dot[..m_len].parse().ok()?;
            let mut consumed = h_len + dot_len + m_len;
            if after_dot[m_len..].starts_with('分') {
                consumed += '分'.len_utf8();
            }
            return Some((h, m, consumed));
        }
        return Some((h, 0, h_len + dot_len));
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;

    fn fixed_now() -> DateTime<Local> {
        // 2026-12-21 周一 10:00
        let ndt = NaiveDateTime::parse_from_str("2026-12-21 10:00:00", "%Y-%m-%d %H:%M:%S").unwrap();
        Local.from_local_datetime(&ndt).earliest().unwrap()
    }

    #[test]
    fn parses_chinese_date_time_recurrence_importance_tags_and_list() {
        let lists = vec!["研发交付".to_string(), "生活".to_string()];
        let r = parse_natural_todo_at(
            "明天下午3点半 提交季度财务报表 #财务 @研发交付 !",
            fixed_now(),
            &lists,
        );
        assert_eq!(r.clean_title, "提交季度财务报表");
        assert_eq!(r.due_date, "2026-12-22");
        assert_eq!(r.reminder_at, "2026-12-22 15:30");
        assert!(r.important);
        assert_eq!(r.tags, vec!["财务"]);
        assert_eq!(r.target_list_name.as_deref(), Some("研发交付"));
        assert!(!r.is_ai_command);
    }

    #[test]
    fn parses_weekly_chinese_weekday_and_countdown() {
        let r1 = parse_natural_todo_at("每周三上午9点15分 参加项目例会", fixed_now(), &[]);
        assert_eq!(r1.clean_title, "参加项目例会");
        assert_eq!(r1.recurrence, RecurrenceRule::Weekly);
        assert_eq!(r1.recurrence_weekdays, vec![3]);
        assert_eq!(r1.due_date, "2026-12-23");
        assert_eq!(r1.reminder_at, "2026-12-23 09:15");

        let r2 = parse_natural_todo_at("30分钟后 检查构建流水线", fixed_now(), &[]);
        assert_eq!(r2.clean_title, "检查构建流水线");
        assert_eq!(r2.due_date, "2026-12-21");
        assert_eq!(r2.reminder_at, "2026-12-21 10:30");
        assert!(r2.in_my_day);
    }

    #[test]
    fn parses_english_natural_language_and_ai_prefix() {
        let r1 = parse_natural_todo_at("tomorrow 3pm Review PR #backend urgent", fixed_now(), &[]);
        assert_eq!(r1.clean_title, "Review PR");
        assert_eq!(r1.due_date, "2026-12-22");
        assert_eq!(r1.reminder_at, "2026-12-22 15:00");
        assert!(r1.important);
        assert_eq!(r1.tags, vec!["backend"]);

        let r2 = parse_natural_todo_at("#AI 帮我把下周五上线拆成5个检查步骤", fixed_now(), &[]);
        assert!(r2.is_ai_command);
        assert_eq!(r2.ai_prompt, "帮我把下周五上线拆成5个检查步骤");
    }

    #[test]
    fn handles_next_week_and_explicit_dates_without_breaking_plain_titles() {
        let r1 = parse_natural_todo_at("下周五 18:00 发送发版公告", fixed_now(), &[]);
        // 2026-12-21 周一 -> 下周五为 2027-01-01
        assert_eq!(r1.due_date, "2027-01-01");
        assert_eq!(r1.reminder_at, "2027-01-01 18:00");
        assert_eq!(r1.clean_title, "发送发版公告");

        let r2 = parse_natural_todo_at("重构剪贴板虚拟池", fixed_now(), &[]);
        assert_eq!(r2.clean_title, "重构剪贴板虚拟池");
        assert!(!r2.has_extracted_metadata());
    }
}
