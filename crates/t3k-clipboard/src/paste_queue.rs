//! 粘贴队列引擎 (`PasteQueueEngine`) — 顺序接力粘贴 / 录制 / 跳过 / 回退 / 循环 / 自动 Tab 填充 / 拆行入队。
//!
//! 1:1 对照原 C++ `src/clipboard/PasteQueueEngine.{h,cpp}`：
//! - 零 UI 反向依赖，纯内存线程安全状态机；
//! - 1ns 无锁原子快路径标志供底层钩子直接短路；
//! - 支持引用历史条目与按行拆分出的内联纯文本，容量硬上限 `200` 条防内存膨胀。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::default_monotonic_clock_ms;

use crate::constants::{
    DEFAULT_PASTE_QUEUE_TAB_DELAY_MS, MAX_PASTE_QUEUE_ITEMS, MAX_PASTE_QUEUE_PREVIEW_BYTES,
    MAX_PASTE_QUEUE_TAB_DELAY_MS, MIN_PASTE_QUEUE_TAB_DELAY_MS, RAPID_RECORD_MERGE_WINDOW_MS,
};

/// 单条粘贴队列排队项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PasteQueueItem {
    pub queue_item_id: u64,
    pub history_id: u64,
    pub kind: String,
    pub preview: String,
    pub inline_text: String,
    pub color_hex: String,
    pub image_width: u32,
    pub image_height: u32,
}

impl Default for PasteQueueItem {
    fn default() -> Self {
        Self {
            queue_item_id: 0,
            history_id: 0,
            kind: "text".to_string(),
            preview: String::new(),
            inline_text: String::new(),
            color_hex: String::new(),
            image_width: 0,
            image_height: 0,
        }
    }
}

impl PasteQueueItem {
    #[inline]
    pub const fn is_inline_text(&self) -> bool {
        self.history_id == 0
    }
}

/// 粘贴队列不可变快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PasteQueueSnapshot {
    pub active: bool,
    pub recording: bool,
    pub loop_mode: bool,
    pub auto_filling: bool,
    pub current_index: usize,
    pub consumed_count: usize,
    pub items: Vec<PasteQueueItem>,
}

impl PasteQueueSnapshot {
    #[inline]
    pub fn has_pending(&self) -> bool {
        !self.items.is_empty() && self.current_index < self.items.size_len()
    }

    #[inline]
    pub fn remaining_count(&self) -> usize {
        self.items.len().saturating_sub(self.current_index)
    }

    pub fn current_item(&self) -> Option<&PasteQueueItem> {
        self.items.get(self.current_index)
    }
}

trait VecLenExt {
    fn size_len(&self) -> usize;
}
impl<T> VecLenExt for Vec<T> {
    #[inline]
    fn size_len(&self) -> usize {
        self.len()
    }
}

/// 自动 Tab 连填单步计划（供宿主异步执行器按步序粘贴并发送 Tab）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoFillStep {
    pub item: PasteQueueItem,
    pub send_tab_after: bool,
    pub tab_delay_ms: u32,
}

type QueueObserver = Arc<dyn Fn(&PasteQueueSnapshot) + Send + Sync>;

struct QueueInner {
    items: Vec<PasteQueueItem>,
    current_index: usize,
    consumed_count: usize,
    next_item_id: u64,
    recording: bool,
    loop_mode: bool,
    auto_filling: bool,
    last_recorded_history_id: u64,
    last_recorded_tick_ms: u64,
}

/// 线程安全粘贴队列引擎。
pub struct PasteQueueEngine {
    inner: Mutex<QueueInner>,
    active_fast: AtomicBool,
    recording_fast: AtomicBool,
    has_pending_fast: AtomicBool,
    auto_filling_fast: AtomicBool,
    observer: Mutex<Option<QueueObserver>>,
}

impl Default for PasteQueueEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PasteQueueEngine {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(QueueInner {
                items: Vec::new(),
                current_index: 0,
                consumed_count: 0,
                next_item_id: 1,
                recording: false,
                loop_mode: false,
                auto_filling: false,
                last_recorded_history_id: 0,
                last_recorded_tick_ms: 0,
            }),
            active_fast: AtomicBool::new(false),
            recording_fast: AtomicBool::new(false),
            has_pending_fast: AtomicBool::new(false),
            auto_filling_fast: AtomicBool::new(false),
            observer: Mutex::new(None),
        }
    }

    pub fn set_state_observer(&self, obs: Option<QueueObserver>) {
        *self.observer.lock().unwrap_or_else(|p| p.into_inner()) = obs;
    }

    #[inline]
    pub fn is_active_fast(&self) -> bool {
        self.active_fast.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_recording_fast(&self) -> bool {
        self.recording_fast.load(Ordering::Acquire)
    }

    #[inline]
    pub fn has_pending_fast(&self) -> bool {
        self.has_pending_fast.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_auto_filling_fast(&self) -> bool {
        self.auto_filling_fast.load(Ordering::Acquire)
    }

    fn sync_fast_flags_locked(&self, g: &QueueInner) {
        let has_pending = !g.items.is_empty() && g.current_index < g.items.len();
        let active = g.recording || has_pending || g.auto_filling;
        self.active_fast.store(active, Ordering::Release);
        self.recording_fast.store(g.recording, Ordering::Release);
        self.has_pending_fast.store(has_pending, Ordering::Release);
        self.auto_filling_fast
            .store(g.auto_filling, Ordering::Release);
    }

    fn build_snapshot_locked(g: &QueueInner) -> PasteQueueSnapshot {
        let has_pending = !g.items.is_empty() && g.current_index < g.items.len();
        PasteQueueSnapshot {
            active: g.recording || has_pending || g.auto_filling,
            recording: g.recording,
            loop_mode: g.loop_mode,
            auto_filling: g.auto_filling,
            current_index: g.current_index,
            consumed_count: g.consumed_count,
            items: g.items.clone(),
        }
    }

    fn notify(&self, snap: &PasteQueueSnapshot) {
        let obs = self
            .observer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(cb) = obs {
            cb(snap);
        }
    }

    pub fn snapshot(&self) -> PasteQueueSnapshot {
        let g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Self::build_snapshot_locked(&g)
    }

    pub fn to_json(&self) -> Value {
        snapshot_to_json(&self.snapshot())
    }

    /// 批量加载或追加排队项（`append = false` 时清空旧队列并从第 1 条开始）。
    pub fn enqueue_items(&self, items: Vec<PasteQueueItem>, append: bool) -> usize {
        if items.is_empty() {
            return 0;
        }
        let (added, snap) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if !append {
                g.items.clear();
                g.current_index = 0;
                g.consumed_count = 0;
                g.recording = false;
                g.auto_filling = false;
            }
            let mut added = 0usize;
            for mut item in items {
                if g.items.len() >= MAX_PASTE_QUEUE_ITEMS {
                    break;
                }
                if item.kind.is_empty() {
                    item.kind = "text".to_string();
                }
                item.preview = if item.preview.is_empty() {
                    make_single_line_preview(&item.inline_text, MAX_PASTE_QUEUE_PREVIEW_BYTES)
                } else {
                    make_single_line_preview(&item.preview, MAX_PASTE_QUEUE_PREVIEW_BYTES)
                };
                item.queue_item_id = g.next_item_id;
                g.next_item_id = g.next_item_id.saturating_add(1);
                g.items.push(item);
                added += 1;
            }
            if g.current_index > g.items.len() {
                g.current_index = g.items.len();
            }
            self.sync_fast_flags_locked(&g);
            (added, Self::build_snapshot_locked(&g))
        };
        if added > 0 {
            self.notify(&snap);
        }
        added
    }

    /// 追加单条排队项（录制态 650ms 内同 `history_id` 合并就地刷新队尾预览，防上游清洗二次写回重复装弹）。
    pub fn append_item_at(&self, item: PasteQueueItem, now_ms: u64) -> bool {
        let mut pending = Some(item);
        let updated_snap = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let can_merge = pending.as_ref().is_some_and(|it| {
                g.recording
                    && it.history_id != 0
                    && g.last_recorded_history_id == it.history_id
                    && now_ms >= g.last_recorded_tick_ms
                    && (now_ms - g.last_recorded_tick_ms) <= RAPID_RECORD_MERGE_WINDOW_MS
                    && g.items.last().is_some_and(|tail| tail.history_id == it.history_id)
            });
            if can_merge
                && let Some(it) = pending.take()
                && let Some(tail) = g.items.last_mut()
            {
                tail.kind = if it.kind.is_empty() {
                    "text".to_string()
                } else {
                    it.kind
                };
                tail.preview = if it.preview.is_empty() {
                    make_single_line_preview(&it.inline_text, MAX_PASTE_QUEUE_PREVIEW_BYTES)
                } else {
                    make_single_line_preview(&it.preview, MAX_PASTE_QUEUE_PREVIEW_BYTES)
                };
                tail.color_hex = it.color_hex;
                tail.image_width = it.image_width;
                tail.image_height = it.image_height;
                g.last_recorded_tick_ms = now_ms;
                Some(Self::build_snapshot_locked(&g))
            } else {
                None
            }
        };
        if let Some(snap) = updated_snap {
            self.notify(&snap);
            return true;
        }

        let Some(item) = pending else {
            return false;
        };
        let hist_id = item.history_id;
        let ok = self.enqueue_items(vec![item], true) > 0;
        if ok && hist_id != 0 {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.recording {
                g.last_recorded_history_id = hist_id;
                g.last_recorded_tick_ms = now_ms;
            }
        }
        ok
    }

    pub fn append_item(&self, item: PasteQueueItem) -> bool {
        self.append_item_at(item, default_monotonic_clock_ms())
    }

    /// 将多行纯文本按非空行拆分为独立队列条目（过滤纯空白行并自动裁剪首尾空白）。
    pub fn enqueue_split_lines(&self, raw_text: &str, append: bool) -> usize {
        let lines = split_non_empty_lines(raw_text, MAX_PASTE_QUEUE_ITEMS);
        if lines.is_empty() {
            return 0;
        }
        let batch: Vec<PasteQueueItem> = lines
            .into_iter()
            .map(|line| PasteQueueItem {
                history_id: 0,
                kind: "text".to_string(),
                preview: make_single_line_preview(&line, MAX_PASTE_QUEUE_PREVIEW_BYTES),
                inline_text: line,
                ..Default::default()
            })
            .collect();
        self.enqueue_items(batch, append)
    }

    pub fn start_recording(&self, clear_existing: bool) -> bool {
        let snap = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if clear_existing {
                g.items.clear();
                g.current_index = 0;
                g.consumed_count = 0;
                g.auto_filling = false;
            }
            g.recording = true;
            self.sync_fast_flags_locked(&g);
            Self::build_snapshot_locked(&g)
        };
        self.notify(&snap);
        true
    }

    pub fn stop_recording(&self) {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.recording {
                g.recording = false;
                self.sync_fast_flags_locked(&g);
                Some(Self::build_snapshot_locked(&g))
            } else {
                None
            }
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
    }

    pub fn toggle_recording(&self) -> bool {
        let (now_rec, snap) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.recording {
                g.recording = false;
            } else {
                if g.items.is_empty() || g.current_index >= g.items.len() {
                    g.items.clear();
                    g.current_index = 0;
                    g.consumed_count = 0;
                }
                g.auto_filling = false;
                g.recording = true;
            }
            self.sync_fast_flags_locked(&g);
            (g.recording, Self::build_snapshot_locked(&g))
        };
        self.notify(&snap);
        now_rec
    }

    /// 顺序消费下一条待粘贴项，返回 `(Option<item>, completed_queue)`。
    pub fn consume_next(&self) -> (Option<PasteQueueItem>, bool) {
        let (popped, completed, snap_opt) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.items.is_empty() || g.current_index >= g.items.len() {
                return (None, false);
            }
            // 一旦开始消费粘贴，自动结束“连复制录制”态
            g.recording = false;
            let item = g.items[g.current_index].clone();
            g.current_index += 1;
            g.consumed_count += 1;

            let mut completed = false;
            if g.current_index >= g.items.len() {
                if g.loop_mode && !g.items.is_empty() {
                    g.current_index = 0;
                } else {
                    g.items.clear();
                    g.current_index = 0;
                    g.consumed_count = 0;
                    g.auto_filling = false;
                    completed = true;
                }
            }
            self.sync_fast_flags_locked(&g);
            (Some(item), completed, Some(Self::build_snapshot_locked(&g)))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
        (popped, completed)
    }

    /// 跳过当前待粘贴项，返回 `(skipped, completed_queue)`。
    pub fn skip_next(&self) -> (bool, bool) {
        let (skipped, completed, snap_opt) = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.items.is_empty() || g.current_index >= g.items.len() {
                return (false, false);
            }
            g.current_index += 1;
            let mut completed = false;
            if g.current_index >= g.items.len() {
                if g.loop_mode && !g.items.is_empty() {
                    g.current_index = 0;
                } else {
                    g.items.clear();
                    g.current_index = 0;
                    g.consumed_count = 0;
                    g.recording = false;
                    g.auto_filling = false;
                    completed = true;
                }
            }
            self.sync_fast_flags_locked(&g);
            (true, completed, Some(Self::build_snapshot_locked(&g)))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
        (skipped, completed)
    }

    /// 回退到上一条（循环模式在首项回退会环绕至末尾）。
    pub fn step_back(&self) -> bool {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.items.is_empty() {
                return false;
            }
            if g.current_index > 0 {
                g.current_index -= 1;
            } else if g.loop_mode && g.items.len() > 1 {
                g.current_index = g.items.len() - 1;
            } else {
                return false;
            }
            self.sync_fast_flags_locked(&g);
            Some(Self::build_snapshot_locked(&g))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
            true
        } else {
            false
        }
    }

    pub fn jump_to(&self, index: usize) -> bool {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if index >= g.items.len() || index == g.current_index {
                return false;
            }
            g.current_index = index;
            self.sync_fast_flags_locked(&g);
            Some(Self::build_snapshot_locked(&g))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
            true
        } else {
            false
        }
    }

    pub fn remove_by_queue_item_id(&self, queue_item_id: u64) -> bool {
        if queue_item_id == 0 {
            return false;
        }
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let Some(pos) = g
                .items
                .iter()
                .position(|it| it.queue_item_id == queue_item_id)
            else {
                return false;
            };
            g.items.remove(pos);
            if g.items.is_empty() {
                g.current_index = 0;
                g.consumed_count = 0;
                g.auto_filling = false;
            } else if pos < g.current_index {
                g.current_index -= 1;
            } else if g.current_index >= g.items.len() {
                if g.loop_mode {
                    g.current_index = 0;
                } else {
                    g.items.clear();
                    g.current_index = 0;
                    g.consumed_count = 0;
                    g.recording = false;
                    g.auto_filling = false;
                }
            }
            self.sync_fast_flags_locked(&g);
            Some(Self::build_snapshot_locked(&g))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
            true
        } else {
            false
        }
    }

    pub fn move_item(&self, from_index: usize, to_index: usize) -> bool {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if from_index >= g.items.len() || to_index >= g.items.len() || from_index == to_index {
                return false;
            }
            let moved = g.items.remove(from_index);
            g.items.insert(to_index, moved);
            if from_index < g.current_index && to_index >= g.current_index {
                g.current_index -= 1;
            } else if from_index >= g.current_index && to_index < g.current_index {
                g.current_index += 1;
            }
            self.sync_fast_flags_locked(&g);
            Some(Self::build_snapshot_locked(&g))
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
            true
        } else {
            false
        }
    }

    pub fn set_loop_mode(&self, loop_mode: bool) {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.loop_mode == loop_mode {
                None
            } else {
                g.loop_mode = loop_mode;
                self.sync_fast_flags_locked(&g);
                Some(Self::build_snapshot_locked(&g))
            }
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
    }

    pub fn set_auto_filling(&self, running: bool) {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            if g.auto_filling == running {
                None
            } else {
                g.auto_filling = running;
                self.sync_fast_flags_locked(&g);
                Some(Self::build_snapshot_locked(&g))
            }
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
    }

    /// 构造自动 Tab 连续填表步骤序列（除最后一条外，其余每条后自动附带 Tab 切格，延时安全夹紧）。
    pub fn drain_auto_fill_tab_plan(&self, tab_delay_ms: u32) -> Vec<AutoFillStep> {
        let delay = if tab_delay_ms == 0 {
            DEFAULT_PASTE_QUEUE_TAB_DELAY_MS
        } else {
            tab_delay_ms.clamp(MIN_PASTE_QUEUE_TAB_DELAY_MS, MAX_PASTE_QUEUE_TAB_DELAY_MS)
        };
        self.set_auto_filling(true);
        let snap = self.snapshot();
        if !snap.has_pending() {
            self.set_auto_filling(false);
            return Vec::new();
        }
        let remaining = snap.remaining_count();
        let mut steps = Vec::with_capacity(remaining);
        for i in 0..remaining {
            let (Some(item), _) = self.consume_next() else {
                break;
            };
            steps.push(AutoFillStep {
                item,
                send_tab_after: i + 1 < remaining,
                tab_delay_ms: delay,
            });
        }
        self.set_auto_filling(false);
        steps
    }

    pub fn clear(&self) {
        let snap_opt = {
            let mut g = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let had_state = !g.items.is_empty()
                || g.recording
                || g.auto_filling
                || g.current_index != 0
                || g.consumed_count != 0;
            if !had_state {
                None
            } else {
                g.items.clear();
                g.current_index = 0;
                g.consumed_count = 0;
                g.recording = false;
                g.auto_filling = false;
                self.sync_fast_flags_locked(&g);
                Some(Self::build_snapshot_locked(&g))
            }
        };
        if let Some(snap) = snap_opt {
            self.notify(&snap);
        }
    }
}

/// 折叠多行空白为单行预览并按 UTF-8 字符边界安全截断。
pub fn make_single_line_preview(raw: &str, max_bytes: usize) -> String {
    let mut normalized = String::with_capacity(raw.len().min(max_bytes + 16));
    let mut prev_space = true;
    for ch in raw.chars() {
        let is_ws = matches!(ch, '\r' | '\n' | '\t' | ' ');
        if is_ws {
            if !prev_space {
                normalized.push(' ');
                prev_space = true;
            }
        } else {
            normalized.push(ch);
            prev_space = false;
        }
        if normalized.len() > max_bytes + 8 {
            break;
        }
    }
    while normalized.ends_with(' ') {
        normalized.pop();
    }
    if normalized.len() <= max_bytes {
        return normalized;
    }
    if max_bytes <= 3 {
        let mut cut = max_bytes;
        while cut > 0 && !normalized.is_char_boundary(cut) {
            cut -= 1;
        }
        return normalized[..cut].to_string();
    }
    let mut cut = max_bytes - 3;
    while cut > 0 && !normalized.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}...", &normalized[..cut])
}

/// 按非空行拆分多行纯文本（自动去首尾空白并限制最大条数）。
pub fn split_non_empty_lines(raw_text: &str, max_lines: usize) -> Vec<String> {
    if raw_text.is_empty() || max_lines == 0 {
        return Vec::new();
    }
    raw_text
        .split('\n')
        .map(|seg| seg.trim_matches([' ', '\t', '\r', '\n']))
        .filter(|s| !s.is_empty())
        .take(max_lines)
        .map(ToString::to_string)
        .collect()
}

/// 序列化粘贴队列快照为标准 JSON 契约。
pub fn snapshot_to_json(snap: &PasteQueueSnapshot) -> Value {
    let items: Vec<Value> = snap
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            json!({
                "queueItemId": it.queue_item_id,
                "historyId": it.history_id,
                "kind": it.kind,
                "preview": it.preview,
                "colorHex": it.color_hex,
                "imageWidth": it.image_width,
                "imageHeight": it.image_height,
                "isInlineText": it.is_inline_text(),
                "index": i,
                "isCurrent": snap.has_pending() && i == snap.current_index,
                "isDone": i < snap.current_index,
            })
        })
        .collect();
    let next_preview_text = snap
        .current_item()
        .map(|cur| cur.preview.as_str())
        .unwrap_or("");
    let next_item = snap.current_item().map(|cur| {
        json!({
            "queueItemId": cur.queue_item_id,
            "historyId": cur.history_id,
            "kind": cur.kind,
            "preview": cur.preview,
            "colorHex": cur.color_hex,
            "imageWidth": cur.image_width,
            "imageHeight": cur.image_height,
            "isInlineText": cur.is_inline_text(),
        })
    });
    json!({
        "active": snap.active,
        "recording": snap.recording,
        "loopMode": snap.loop_mode,
        "autoFilling": snap.auto_filling,
        "currentIndex": snap.current_index,
        "consumedCount": snap.consumed_count,
        "totalCount": snap.items.len(),
        "remainingCount": snap.remaining_count(),
        "hasPending": snap.has_pending(),
        "nextPreviewText": next_preview_text,
        "nextItem": next_item,
        "items": items,
    })
}
