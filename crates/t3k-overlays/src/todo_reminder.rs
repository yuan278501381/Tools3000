//! 零轮询后台待办提醒调度器 (`TodoReminderScheduler`) 与右下角提醒浮卡跨虚拟桌面迁移策略。
//!
//! 职责：
//! 1. 解析 `todo.db.json` + 增量回放 `todo.wal.jsonl`（支持 `upsert_task`/`delete_task`/`delete_list_with_tasks`/`replace_all`），
//!    精准筛选到期未确认提醒并计算下一次唤醒毫秒间隔；
//! 2. 右下角浮卡堆叠几何计算（联动 DPI、`TextScaleFactor` 与任务栏安全避让，支持负坐标副屏）；
//! 3. 跨虚拟桌面迁移策略：监测当前活跃 Windows 虚拟桌面 GUID 变化，对仍在显示的到期浮卡下发
//!    `MoveToCurrentDesktop` 迁移指令，防止切桌面后遗漏重要待办提醒。

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_graphics::RectI;
use t3k_system::clamp_text_scale_factor;

/// 单条到期未确认待办提醒条目。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoDueReminder {
    pub task_id: String,
    pub list_id: String,
    pub title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub assignee: String,
    pub fire_epoch_ms: i64,
}

/// 右下角提醒浮卡几何布局。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoReminderCardPlacement {
    pub task_id: String,
    pub rect: RectI,
}

/// 跨虚拟桌面迁移指令。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VirtualDesktopMigrationPlan {
    pub should_migrate: bool,
    pub target_desktop_id: String,
    pub card_task_ids: Vec<String>,
}

/// Howard Hinnant 无平台依赖公历转 Unix 天数算法（x64 / ARM64 100% 确定性，零 `mktime` UB）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let d = day as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn parse_u32_digits(s: &str) -> Option<u32> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u32>().ok()
}

/// 解析 `"YYYY-MM-DD HH:MM[:SS]"` 或 RFC3339 (`Z` / `+HH:MM` / `-HH:MM`) 为 Unix 毫秒。
///
/// 对于不带显式时区后缀的本地墙钟字符串，通过 `local_utc_offset_sec` 注入本地时区偏移
/// （默认由调用方传入本地偏移，单元测试可确定性注入 `0` 或 `8 * 3600`）。
pub fn parse_reminder_epoch_ms_with_offset(raw: &str, local_utc_offset_sec: i64) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 16 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || bytes[13] != b':' {
        return None;
    }
    let year = parse_u32_digits(&s[0..4])?;
    let month = parse_u32_digits(&s[5..7])?;
    let day = parse_u32_digits(&s[8..10])?;
    let hour = parse_u32_digits(&s[11..13])?;
    let minute = parse_u32_digits(&s[14..16])?;

    let mut pos = 16usize;
    let second = if s.len() >= 19 && bytes[16] == b':' {
        pos = 19;
        parse_u32_digits(&s[17..19])?
    } else {
        0
    };

    if !(2000..=2100).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }

    // 跳过可选小数秒（如 `.123`）
    if pos < s.len() && bytes[pos] == b'.' {
        pos += 1;
        while pos < s.len() && bytes[pos].is_ascii_digit() {
            pos += 1;
        }
    }

    let days = days_from_civil(year as i64, month, day);
    let wall_sec = days
        .checked_mul(86_400)?
        .checked_add((hour as i64) * 3600 + (minute as i64) * 60 + (second as i64))?;

    let tail = s[pos..].trim();
    let utc_sec = if tail.eq_ignore_ascii_case("z") {
        wall_sec
    } else if tail.len() >= 6 && (tail.starts_with('+') || tail.starts_with('-')) {
        let sign = if tail.starts_with('-') { -1i64 } else { 1i64 };
        if tail.as_bytes()[3] != b':' {
            return None;
        }
        let tz_h = parse_u32_digits(&tail[1..3])? as i64;
        let tz_m = parse_u32_digits(&tail[4..6])? as i64;
        if tz_h > 23 || tz_m > 59 {
            return None;
        }
        wall_sec - sign * (tz_h * 3600 + tz_m * 60)
    } else if tail.is_empty() {
        wall_sec - local_utc_offset_sec
    } else {
        return None;
    };

    if utc_sec <= 0 {
        return None;
    }
    utc_sec.checked_mul(1_000)
}

/// 便捷解析入口（无时区后缀按 UTC+0 基准解析，RFC3339 带偏移严格还原 UTC 毫秒）。
pub fn parse_reminder_epoch_ms(raw: &str) -> Option<i64> {
    parse_reminder_epoch_ms_with_offset(raw, 0)
}

fn json_str(obj: &Value, key: &str) -> String {
    obj.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn json_bool(obj: &Value, key: &str) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// 解析 `todo.db.json` 并重放 `todo.wal.jsonl`，返回 `(已到期提醒列表, 最近未来提醒毫秒)`。
pub fn scan_due_reminders(
    data_dir: &Path,
    now_ms: i64,
    local_utc_offset_sec: i64,
) -> (Vec<TodoDueReminder>, Option<i64>) {
    let mut tasks_by_id: HashMap<String, Value> = HashMap::new();

    let snapshot_path = data_dir.join("todo.db.json");
    if let Ok(raw) = fs::read_to_string(&snapshot_path)
        && let Ok(root) = serde_json::from_str::<Value>(&raw)
        && let Some(tasks) = root.get("tasks").and_then(Value::as_array)
    {
        for t in tasks {
            let id = json_str(t, "id");
            if !id.is_empty() {
                tasks_by_id.insert(id, t.clone());
            }
        }
    }

    let wal_path = data_dir.join("todo.wal.jsonl");
    if let Ok(wal_raw) = fs::read_to_string(&wal_path) {
        for line in wal_raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            let op = json_str(&rec, "op");
            match op.as_str() {
                "upsert_task" => {
                    if let Some(task) = rec.get("task").filter(|v| v.is_object()) {
                        let id = json_str(task, "id");
                        if !id.is_empty() {
                            tasks_by_id.insert(id, task.clone());
                        }
                    }
                }
                "delete_task" => {
                    let id = json_str(&rec, "task_id");
                    if !id.is_empty() {
                        tasks_by_id.remove(&id);
                    }
                }
                "delete_list_with_tasks" => {
                    if json_bool(&rec, "delete_tasks") {
                        let list_id = json_str(&rec, "list_id");
                        if !list_id.is_empty() {
                            tasks_by_id.retain(|_, v| json_str(v, "list_id") != list_id);
                        }
                    }
                }
                "replace_all" => {
                    if let Some(db) = rec.get("db").filter(|v| v.is_object()) {
                        tasks_by_id.clear();
                        if let Some(tasks) = db.get("tasks").and_then(Value::as_array) {
                            for t in tasks {
                                let id = json_str(t, "id");
                                if !id.is_empty() {
                                    tasks_by_id.insert(id, t.clone());
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let mut due = Vec::new();
    let mut earliest_future: Option<i64> = None;

    for (id, task) in tasks_by_id {
        if json_bool(&task, "completed") {
            continue;
        }
        let reminder_at = json_str(&task, "reminder_at");
        if reminder_at.is_empty() {
            continue;
        }
        let dismissed_at = json_str(&task, "reminder_dismissed_at");
        if !dismissed_at.is_empty() && dismissed_at == reminder_at {
            continue;
        }
        let Some(fire_ms) =
            parse_reminder_epoch_ms_with_offset(&reminder_at, local_utc_offset_sec)
        else {
            continue;
        };
        if fire_ms <= now_ms {
            due.push(TodoDueReminder {
                task_id: id,
                list_id: json_str(&task, "list_id"),
                title: json_str(&task, "title"),
                due_date: json_str(&task, "due_date"),
                reminder_at,
                assignee: json_str(&task, "assignee"),
                fire_epoch_ms: fire_ms,
            });
        } else {
            earliest_future = Some(match earliest_future {
                Some(prev) => prev.min(fire_ms),
                None => fire_ms,
            });
        }
    }

    due.sort_by_key(|r| (r.fire_epoch_ms, r.task_id.clone()));
    (due, earliest_future)
}

/// 右下角待办提醒浮卡调度器（支持已触发去重、精准休眠时长与跨虚拟桌面迁移）。
#[derive(Debug, Clone, Default)]
pub struct TodoReminderScheduler {
    fired_task_reminders: HashMap<String, String>,
    active_cards: Vec<TodoDueReminder>,
    current_desktop_id: String,
    max_visible_cards: usize,
}

impl TodoReminderScheduler {
    pub const DEFAULT_MAX_VISIBLE_CARDS: usize = 3;
    pub const CARD_WIDTH_DIP: f32 = 340.0;
    pub const CARD_HEIGHT_DIP: f32 = 96.0;
    pub const CARD_GAP_DIP: f32 = 12.0;
    pub const SCREEN_MARGIN_DIP: f32 = 16.0;

    pub fn new() -> Self {
        Self {
            fired_task_reminders: HashMap::new(),
            active_cards: Vec::new(),
            current_desktop_id: String::new(),
            max_visible_cards: Self::DEFAULT_MAX_VISIBLE_CARDS,
        }
    }

    /// 吸收最新到期提醒（按 `(task_id, reminder_at)` 严格去重），返回本轮新触发的提醒。
    pub fn ingest_due_reminders(&mut self, due: Vec<TodoDueReminder>) -> Vec<TodoDueReminder> {
        let mut newly_fired = Vec::new();
        for item in due {
            let already_fired = self
                .fired_task_reminders
                .get(&item.task_id)
                .is_some_and(|prev| prev == &item.reminder_at);
            if already_fired {
                continue;
            }
            self.fired_task_reminders
                .insert(item.task_id.clone(), item.reminder_at.clone());
            self.active_cards.push(item.clone());
            newly_fired.push(item);
        }
        if self.active_cards.len() > self.max_visible_cards {
            let excess = self.active_cards.len() - self.max_visible_cards;
            self.active_cards.drain(0..excess);
        }
        newly_fired
    }

    /// 确认/稍后关闭单张提醒浮卡。
    pub fn dismiss_card(&mut self, task_id: &str) -> bool {
        let before = self.active_cards.len();
        self.active_cards.retain(|c| c.task_id != task_id);
        self.active_cards.len() != before
    }

    pub fn active_cards(&self) -> &[TodoDueReminder] {
        &self.active_cards
    }

    /// 计算零轮询精确休眠等待毫秒数（无未来提醒返回 `None`，表示纯目录事件休眠 0% CPU）。
    pub fn compute_next_sleep_ms(now_ms: i64, earliest_future_ms: Option<i64>) -> Option<u64> {
        let next = earliest_future_ms?;
        let delta = next.saturating_sub(now_ms).max(0) as u64;
        Some(delta.min(3_600_000))
    }

    /// 计算右下角垂直堆叠浮卡矩形（避让任务栏，支持 DPI 与 `TextScaleFactor` 自适应）。
    pub fn compute_card_placements(
        &self,
        work_area: RectI,
        dpi_scale: f32,
        text_scale_factor: f32,
    ) -> Vec<TodoReminderCardPlacement> {
        let s = dpi_scale.clamp(0.75, 4.0);
        let ts = clamp_text_scale_factor(text_scale_factor);
        let margin = (Self::SCREEN_MARGIN_DIP * s).round() as i32;
        let gap = (Self::CARD_GAP_DIP * s).round() as i32;
        let card_w = ((Self::CARD_WIDTH_DIP * s).round() as i32)
            .min((work_area.width() - margin * 2).max(220));
        let card_h = ((Self::CARD_HEIGHT_DIP * s * (1.0 + (ts - 1.0) * 0.45)).round() as i32)
            .max(72);

        let x = (work_area.right - margin - card_w).max(work_area.left + margin);
        let mut cursor_bottom = work_area.bottom - margin;
        let mut out = Vec::with_capacity(self.active_cards.len());
        for card in self.active_cards.iter().rev() {
            let top = (cursor_bottom - card_h).max(work_area.top + margin);
            out.push(TodoReminderCardPlacement {
                task_id: card.task_id.clone(),
                rect: RectI::from_xywh(x, top, card_w, card_h),
            });
            cursor_bottom = top - gap;
        }
        out
    }

    /// 跨虚拟桌面迁移策略：活跃虚拟桌面 GUID 变化且仍有可见提醒浮卡时生成迁移计划。
    pub fn on_virtual_desktop_changed(
        &mut self,
        new_desktop_id: &str,
    ) -> VirtualDesktopMigrationPlan {
        let trimmed = new_desktop_id.trim();
        let changed = !trimmed.is_empty() && trimmed != self.current_desktop_id;
        if !trimmed.is_empty() {
            self.current_desktop_id = trimmed.to_string();
        }
        if !changed || self.active_cards.is_empty() {
            return VirtualDesktopMigrationPlan {
                should_migrate: false,
                target_desktop_id: self.current_desktop_id.clone(),
                card_task_ids: Vec::new(),
            };
        }
        VirtualDesktopMigrationPlan {
            should_migrate: true,
            target_desktop_id: self.current_desktop_id.clone(),
            card_task_ids: self.active_cards.iter().map(|c| c.task_id.clone()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_epoch_parsing_and_wal_replay() {
        let utc_ms = parse_reminder_epoch_ms("2026-10-15T08:30:00Z").expect("valid RFC3339 Z");
        let plus8_ms =
            parse_reminder_epoch_ms("2026-10-15T16:30:00+08:00").expect("valid +08:00");
        assert_eq!(utc_ms, plus8_ms);

        let dir = std::env::temp_dir().join("t3k_todo_reminder_test");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("todo.db.json"),
            r#"{"tasks":[
                {"id":"t1","list_id":"inbox","title":"Standup","reminder_at":"2026-10-15T08:00:00Z","completed":false},
                {"id":"t2","list_id":"inbox","title":"Done","reminder_at":"2026-10-15T08:00:00Z","completed":true}
            ]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("todo.wal.jsonl"),
            "{\"op\":\"upsert_task\",\"task\":{\"id\":\"t3\",\"list_id\":\"work\",\"title\":\"Future\",\"reminder_at\":\"2026-10-15T10:00:00Z\",\"completed\":false}}\n",
        )
        .unwrap();

        let (due, next_future) = scan_due_reminders(&dir, utc_ms, 0);
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].task_id, "t1");
        assert!(next_future.unwrap() > utc_ms);
    }

    #[test]
    fn reminder_scheduler_bottom_right_stack_and_virtual_desktop_migration() {
        let mut sched = TodoReminderScheduler::new();
        let d1 = TodoDueReminder {
            task_id: "a1".into(),
            title: "Ship release".into(),
            reminder_at: "2026-10-15T08:00:00Z".into(),
            fire_epoch_ms: 1000,
            ..Default::default()
        };
        let d2 = TodoDueReminder {
            task_id: "a2".into(),
            title: "Review PR".into(),
            reminder_at: "2026-10-15T08:05:00Z".into(),
            fire_epoch_ms: 2000,
            ..Default::default()
        };
        assert_eq!(sched.ingest_due_reminders(vec![d1.clone(), d2]).len(), 2);
        // 相同 (task_id, reminder_at) 严格去重不重复弹窗
        assert!(sched.ingest_due_reminders(vec![d1]).is_empty());

        let work = RectI::new(0, 0, 1920, 1040);
        let cards = sched.compute_card_placements(work, 1.25, 1.2);
        assert_eq!(cards.len(), 2);
        assert!(cards[0].rect.bottom <= work.bottom);
        assert!(cards[1].rect.bottom < cards[0].rect.top);

        let _ = sched.on_virtual_desktop_changed("{DESKTOP-1}");
        let mig = sched.on_virtual_desktop_changed("{DESKTOP-2}");
        assert!(mig.should_migrate);
        assert_eq!(mig.target_desktop_id, "{DESKTOP-2}");
        assert_eq!(mig.card_task_ids, vec!["a1", "a2"]);
    }
}
