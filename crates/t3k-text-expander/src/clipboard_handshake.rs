//! `#522` 非阻塞异步 `WM_RENDERFORMAT` 剪贴板握手与原快照无损还原状态机。
//!
//! 关键防回退不变量（1:1 对照原 C++ `TextExpanderClipboardPolicy.h` 与 `DeferredClipboardOwner`）：
//! 1. 发完粘贴后无论是否提前收到回执，至少守护 `450ms` 下限，防第三方剪贴板工具抢先预读触发抢跑还原；
//! 2. 收到目标应用 `WM_RENDERFORMAT` 消费回执后，截止时间刷新为 `max(paste + 450ms, consumed + 220ms)`；
//! 3. 若极慢应用未触发回执，最长守护至 `1200ms` 兜底还原（硬封顶 `1200 + 220 = 1420ms`）；
//! 4. 收到外部 `Ctrl+C` 触发的 `WM_DESTROYCLIPBOARD` 时立即中止挂起还原，绝不覆盖用户新复制内容；
//! 5. 连发多条短语时若前一次挂起还原仍有效且 Nonce 仍在系统剪贴板，直接继承最原始用户快照 `S0`，
//!    彻底防抢跑误把上一条短语当成用户原剪贴板！

use serde::{Deserialize, Serialize};

use crate::constants::{
    CF_BITMAP_ID, CF_DSPENHMETAFILE_ID, CF_DSPTEXT_ID, CF_ENHMETAFILE_ID, CF_GDIOBJFIRST_ID,
    CF_GDIOBJLAST_ID, CF_LOCALE_ID, CF_METAFILEPICT_ID, CF_OEMTEXT_ID, CF_OWNERDISPLAY_ID,
    CF_PALETTE_ID, CF_PRIVATEFIRST_ID, CF_PRIVATELAST_ID, CF_TEXT_ID, CF_UNICODETEXT_ID,
    MIN_RESTORE_FLOOR_AFTER_PASTE_MS, POST_BACKSPACE_BASE_DELAY_MS, POST_BACKSPACE_MAX_DELAY_MS,
    POST_BACKSPACE_PER_CHAR_DELAY_MS, POST_CONSUME_GRACE_MS, UNCONSUMED_FALLBACK_RESTORE_MS,
};

/// 计算退格落地自适应延时（ms）：`erase_count == 0` 返回 `0`，否则 `clamp(24 + erase_count * 4, 24, 72)`。
#[inline]
pub const fn compute_post_backspace_delay_ms(erase_count: usize) -> u32 {
    if erase_count == 0 {
        return 0;
    }
    let max_useful = ((POST_BACKSPACE_MAX_DELAY_MS - POST_BACKSPACE_BASE_DELAY_MS)
        / POST_BACKSPACE_PER_CHAR_DELAY_MS) as usize;
    if erase_count >= max_useful {
        return POST_BACKSPACE_MAX_DELAY_MS;
    }
    let delay = POST_BACKSPACE_BASE_DELAY_MS
        + (erase_count as u32) * POST_BACKSPACE_PER_CHAR_DELAY_MS;
    if delay < POST_BACKSPACE_BASE_DELAY_MS {
        POST_BACKSPACE_BASE_DELAY_MS
    } else if delay > POST_BACKSPACE_MAX_DELAY_MS {
        POST_BACKSPACE_MAX_DELAY_MS
    } else {
        delay
    }
}

/// 计算目标剪贴板还原截止时间戳（ms）：
/// - 未消费：`paste_dispatched_ms + 1200`；
/// - 已消费：`min(max(paste + 450, max(consumed, paste) + 220), paste + 1200 + 220)`。
#[inline]
pub const fn compute_target_restore_deadline_ms(
    paste_dispatched_ms: u64,
    consumed: bool,
    consumed_at_ms: u64,
) -> u64 {
    if !consumed {
        return paste_dispatched_ms.saturating_add(UNCONSUMED_FALLBACK_RESTORE_MS);
    }
    let effective_consumed = if consumed_at_ms < paste_dispatched_ms {
        paste_dispatched_ms
    } else {
        consumed_at_ms
    };
    let floor_deadline = paste_dispatched_ms.saturating_add(MIN_RESTORE_FLOOR_AFTER_PASTE_MS);
    let grace_deadline = effective_consumed.saturating_add(POST_CONSUME_GRACE_MS);
    let hard_cap = paste_dispatched_ms
        .saturating_add(UNCONSUMED_FALLBACK_RESTORE_MS)
        .saturating_add(POST_CONSUME_GRACE_MS);
    let candidate = if grace_deadline > floor_deadline {
        grace_deadline
    } else {
        floor_deadline
    };
    if candidate < hard_cap {
        candidate
    } else {
        hard_cap
    }
}

/// 计算距离截止时间还需等待的毫秒数（已到期返回 `0`）。
#[inline]
pub const fn compute_remaining_wait_ms(now_ms: u64, deadline_ms: u64) -> u64 {
    deadline_ms.saturating_sub(now_ms)
}

/// 异步剪贴板还原撤销/终结原因（纯 ASCII 日志标签来源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreCancelReason {
    #[default]
    None,
    ExternalClipboardOverwrite,
    NonceMismatchAtRestore,
    WorkerStopping,
    SupersededByNewExpansion,
    RestoreWriteFailed,
}

impl RestoreCancelReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::ExternalClipboardOverwrite => "external_overwrite",
            Self::NonceMismatchAtRestore => "nonce_mismatch",
            Self::WorkerStopping => "worker_stopping",
            Self::SupersededByNewExpansion => "superseded",
            Self::RestoreWriteFailed => "restore_write_failed",
        }
    }
}

/// 剪贴板单格式原始字节块。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardFormatBlob {
    pub format: u32,
    pub bytes: Vec<u8>,
}

/// 全格式无损剪贴板快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipboardSnapshot {
    pub captured: bool,
    pub was_empty: bool,
    pub truncated_by_size_limit: bool,
    pub plain_text: String,
    pub blobs: Vec<ClipboardFormatBlob>,
}

impl ClipboardSnapshot {
    pub fn from_plain_text(text: impl Into<String>) -> Self {
        let plain_text = text.into();
        let mut utf16_bytes = Vec::with_capacity((plain_text.len() + 1) * 2);
        for unit in plain_text.encode_utf16().chain(std::iter::once(0u16)) {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        Self {
            captured: true,
            was_empty: false,
            truncated_by_size_limit: false,
            plain_text,
            blobs: vec![ClipboardFormatBlob {
                format: CF_UNICODETEXT_ID,
                bytes: utf16_bytes,
            }],
        }
    }

    pub fn empty_captured() -> Self {
        Self {
            captured: true,
            was_empty: true,
            truncated_by_size_limit: false,
            plain_text: String::new(),
            blobs: Vec::new(),
        }
    }
}

/// 纯算法：判定剪贴板格式是否适合安全深拷贝与无损还原（排除 GDI/显示/私有句柄与 Nonce 临时格式）。
pub const fn is_safe_restorable_clipboard_format(
    format: u32,
    has_unicode_text: bool,
    nonce_format: u32,
) -> bool {
    if format == 0 || (nonce_format != 0 && format == nonce_format) {
        return false;
    }
    if matches!(
        format,
        CF_BITMAP_ID
            | CF_METAFILEPICT_ID
            | CF_PALETTE_ID
            | CF_ENHMETAFILE_ID
            | CF_OWNERDISPLAY_ID
    ) || (format >= CF_DSPTEXT_ID && format <= CF_DSPENHMETAFILE_ID)
        || (format >= CF_PRIVATEFIRST_ID && format <= CF_PRIVATELAST_ID)
        || (format >= CF_GDIOBJFIRST_ID && format <= CF_GDIOBJLAST_ID)
    {
        return false;
    }
    if has_unicode_text && matches!(format, CF_TEXT_ID | CF_OEMTEXT_ID | CF_LOCALE_ID) {
        return false;
    }
    true
}

/// 挂起还原调度状态机（纯算法、无 Win32 依赖）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PendingRestoreSchedule {
    pub active: bool,
    pub rule_id: String,
    pub nonce: u64,
    pub paste_dispatched_ms: u64,
    pub consumed_by_target: bool,
    pub consumed_at_ms: u64,
    pub target_restore_deadline_ms: u64,
    pub has_inherited_original_snapshot: bool,
}

impl PendingRestoreSchedule {
    /// 判定连发新短语时是否应直接继承已挂起的最原始用户剪贴板快照 `S0`。
    #[inline]
    pub const fn should_inherit_original_snapshot(
        has_active_pending: bool,
        previous_nonce_still_on_clipboard: bool,
    ) -> bool {
        has_active_pending && previous_nonce_still_on_clipboard
    }

    pub fn arm(
        &mut self,
        next_rule_id: impl Into<String>,
        next_paste_seq: u64,
        now_ms: u64,
        already_consumed: bool,
        already_consumed_at_ms: u64,
        inherited_original_snapshot: bool,
    ) {
        self.active = true;
        self.rule_id = next_rule_id.into();
        self.nonce = next_paste_seq;
        self.paste_dispatched_ms = now_ms;
        self.consumed_by_target = already_consumed;
        self.consumed_at_ms = if already_consumed {
            already_consumed_at_ms
        } else {
            0
        };
        self.has_inherited_original_snapshot = inherited_original_snapshot;
        self.target_restore_deadline_ms = compute_target_restore_deadline_ms(
            self.paste_dispatched_ms,
            self.consumed_by_target,
            self.consumed_at_ms,
        );
    }

    /// 首次收到目标应用 `WM_RENDERFORMAT` 消费回执时推进状态并重算截止时间。
    pub fn mark_consumed(&mut self, now_ms: u64) -> bool {
        if !self.active || self.consumed_by_target {
            return false;
        }
        self.consumed_by_target = true;
        self.consumed_at_ms = now_ms;
        self.target_restore_deadline_ms =
            compute_target_restore_deadline_ms(self.paste_dispatched_ms, true, self.consumed_at_ms);
        true
    }

    /// 收到外部 `Ctrl+C` 触发的 `WM_DESTROYCLIPBOARD` 时立即撤销挂起还原。
    pub fn cancel_by_external_overwrite(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.reset();
        true
    }

    #[inline]
    pub const fn is_ready_to_restore(&self, now_ms: u64) -> bool {
        self.active && now_ms >= self.target_restore_deadline_ms
    }

    #[inline]
    pub const fn remaining_wait_ms(&self, now_ms: u64) -> u64 {
        if !self.active {
            return 0;
        }
        compute_remaining_wait_ms(now_ms, self.target_restore_deadline_ms)
    }

    #[inline]
    pub const fn consume_latency_ms(&self) -> u64 {
        if !self.consumed_by_target || self.consumed_at_ms < self.paste_dispatched_ms {
            return 0;
        }
        self.consumed_at_ms - self.paste_dispatched_ms
    }

    pub fn reset(&mut self) {
        self.active = false;
        self.rule_id.clear();
        self.nonce = 0;
        self.paste_dispatched_ms = 0;
        self.consumed_by_target = false;
        self.consumed_at_ms = 0;
        self.target_restore_deadline_ms = 0;
        self.has_inherited_original_snapshot = false;
    }
}

/// 非阻塞异步还原轮询动作。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandshakeRestoreAction {
    Idle,
    Wait { remaining_ms: u64 },
    RestoreSnapshot {
        snapshot: ClipboardSnapshot,
        expected_nonce: u64,
        inherited_original: bool,
    },
    Cancelled(RestoreCancelReason),
}

/// `#522` 非阻塞 `WM_RENDERFORMAT` / `WM_DESTROYCLIPBOARD` 全流程握手状态机（零 Win32 副作用，支持确定性离线全路径单测）。
#[derive(Debug, Default)]
pub struct DeferredClipboardHandshake {
    next_paste_seq: u64,
    deferred_text: Option<String>,
    paste_dispatched_for_current: bool,
    consumed_after_paste: bool,
    rendered_before_paste: bool,
    consumed_at_ms: u64,
    render_format_count: u32,
    self_emptying_clipboard: bool,
    external_overwrite_detected: bool,
    schedule: PendingRestoreSchedule,
    original_snapshot: Option<ClipboardSnapshot>,
}

impl DeferredClipboardHandshake {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn schedule(&self) -> &PendingRestoreSchedule {
        &self.schedule
    }

    pub fn has_deferred_payload(&self) -> bool {
        self.deferred_text.is_some()
    }

    pub fn was_rendered_before_paste(&self) -> bool {
        self.rendered_before_paste
    }

    pub fn is_consumed_after_paste(&self) -> bool {
        self.consumed_after_paste
    }

    pub fn is_external_overwrite_detected(&self) -> bool {
        self.external_overwrite_detected
    }

    pub fn render_format_count(&self) -> u32 {
        self.render_format_count
    }

    /// 开始一轮新短语剪贴板展开：
    /// - 若存在未过期的上一轮挂起还原且系统剪贴板仍携带上一轮 Nonce，直接继承最原始快照 `S0`（返回 `inherited = true`）；
    /// - 否则通过 `capture_snapshot` 采集当前真实用户剪贴板作为新 `S0`；
    /// - 挂载延迟渲染载荷并分配单调递增 Nonce。
    pub fn begin_deferred_expansion<FProbe, FCapture>(
        &mut self,
        expanded_text: impl Into<String>,
        probe_nonce_on_clipboard: FProbe,
        capture_snapshot: FCapture,
    ) -> (u64, bool)
    where
        FProbe: FnOnce(u64) -> bool,
        FCapture: FnOnce() -> ClipboardSnapshot,
    {
        let mut inherited = false;
        let snapshot = if self.schedule.active
            && !self.external_overwrite_detected
            && probe_nonce_on_clipboard(self.schedule.nonce)
            && PendingRestoreSchedule::should_inherit_original_snapshot(self.schedule.active, true)
        {
            inherited = true;
            self.original_snapshot
                .clone()
                .unwrap_or_else(capture_snapshot)
        } else {
            self.schedule.reset();
            self.original_snapshot = None;
            capture_snapshot()
        };

        self.original_snapshot = snapshot.captured.then_some(snapshot);
        self.self_emptying_clipboard = true;
        // 内部 EmptyClipboard 期间触发的 WM_DESTROYCLIPBOARD 绝不误判为外部覆盖
        self.on_wm_destroy_clipboard();
        self.self_emptying_clipboard = false;

        self.external_overwrite_detected = false;
        self.consumed_after_paste = false;
        self.rendered_before_paste = false;
        self.paste_dispatched_for_current = false;
        self.consumed_at_ms = 0;
        self.render_format_count = 0;
        self.deferred_text = Some(expanded_text.into());

        let mut seq = self.next_paste_seq.wrapping_add(1);
        if seq == 0 {
            seq = 1;
        }
        self.next_paste_seq = seq;
        (seq, inherited)
    }

    /// 标记粘贴热键已发出并武装非阻塞异步还原调度。
    pub fn on_paste_dispatched(
        &mut self,
        rule_id: impl Into<String>,
        nonce: u64,
        now_ms: u64,
        inherited_original: bool,
    ) {
        self.paste_dispatched_for_current = true;
        if self.external_overwrite_detected {
            self.schedule.reset();
            self.original_snapshot = None;
            return;
        }
        self.schedule.arm(
            rule_id,
            nonce,
            now_ms,
            self.consumed_after_paste,
            self.consumed_at_ms,
            inherited_original,
        );
    }

    /// 响应系统 `WM_RENDERFORMAT` 回调：
    /// - 返回实体化文本供宿主写入 `SetClipboardData(CF_UNICODETEXT, ...)`；
    /// - 若粘贴已发出则推进消费回执并按 `max(paste + 450ms, consumed + 220ms)` 重算截止时间；
    /// - 若粘贴前被第三方监控软件预读，则仅记 `rendered_before_paste = true`，绝不降低 `450ms` 安全下限！
    pub fn on_wm_render_format(&mut self, format: u32, now_ms: u64) -> Option<String> {
        if format != CF_UNICODETEXT_ID {
            return None;
        }
        let text = self.deferred_text.take()?;
        self.render_format_count = self.render_format_count.saturating_add(1);
        if self.paste_dispatched_for_current {
            if !self.consumed_after_paste {
                self.consumed_after_paste = true;
                self.consumed_at_ms = now_ms;
                let _ = self.schedule.mark_consumed(now_ms);
            }
        } else {
            self.rendered_before_paste = true;
        }
        Some(text)
    }

    /// 响应系统 `WM_DESTROYCLIPBOARD` 回调：外部 `Ctrl+C` 即刻中止挂起还原，严防覆盖用户新内容。
    pub fn on_wm_destroy_clipboard(&mut self) -> bool {
        if self.self_emptying_clipboard {
            return false;
        }
        self.external_overwrite_detected = true;
        self.deferred_text = None;
        self.original_snapshot = None;
        self.schedule.cancel_by_external_overwrite()
    }

    /// 非阻塞轮询是否到期执行无损还原。
    pub fn poll_restore<FProbe>(
        &mut self,
        now_ms: u64,
        probe_nonce_on_clipboard: FProbe,
    ) -> HandshakeRestoreAction
    where
        FProbe: FnOnce(u64) -> bool,
    {
        if !self.schedule.active {
            if self.external_overwrite_detected {
                self.external_overwrite_detected = false;
                return HandshakeRestoreAction::Cancelled(
                    RestoreCancelReason::ExternalClipboardOverwrite,
                );
            }
            return HandshakeRestoreAction::Idle;
        }

        if self.external_overwrite_detected {
            self.schedule.reset();
            self.original_snapshot = None;
            return HandshakeRestoreAction::Cancelled(
                RestoreCancelReason::ExternalClipboardOverwrite,
            );
        }

        if self.consumed_after_paste {
            let _ = self.schedule.mark_consumed(self.consumed_at_ms);
        }

        if !self.schedule.is_ready_to_restore(now_ms) {
            return HandshakeRestoreAction::Wait {
                remaining_ms: self.schedule.remaining_wait_ms(now_ms),
            };
        }

        let expected_nonce = self.schedule.nonce;
        let inherited = self.schedule.has_inherited_original_snapshot;
        if !probe_nonce_on_clipboard(expected_nonce) {
            self.schedule.reset();
            self.original_snapshot = None;
            return HandshakeRestoreAction::Cancelled(RestoreCancelReason::NonceMismatchAtRestore);
        }

        let Some(snapshot) = self.original_snapshot.take() else {
            self.schedule.reset();
            return HandshakeRestoreAction::Cancelled(RestoreCancelReason::RestoreWriteFailed);
        };
        self.schedule.reset();
        self.deferred_text = None;
        HandshakeRestoreAction::RestoreSnapshot {
            snapshot,
            expected_nonce,
            inherited_original: inherited,
        }
    }
}

/// Windows 平台官方隐私剪贴板格式 ID 缓存（按需注册，0 启动期副作用）。
#[cfg(windows)]
#[derive(Debug, Clone, Copy)]
pub struct Win32PrivateClipboardFormats {
    pub exclude_monitor: u32,
    pub can_include_history: u32,
    pub viewer_ignore: u32,
    pub text_expander_nonce: u32,
}

#[cfg(windows)]
impl Win32PrivateClipboardFormats {
    pub fn register_or_get() -> Self {
        use std::sync::OnceLock;
        use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
        use windows::core::PCWSTR;

        use crate::constants::{
            FMT_CAN_INCLUDE_HISTORY, FMT_EXCLUDE_MONITOR, FMT_TEXT_EXPANDER_NONCE,
            FMT_VIEWER_IGNORE,
        };

        static FORMATS: OnceLock<Win32PrivateClipboardFormats> = OnceLock::new();
        *FORMATS.get_or_init(|| {
            let reg = |name: &str| -> u32 {
                let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                // SAFETY: wide 为 NUL 结尾有效 UTF-16 字符串。
                unsafe { RegisterClipboardFormatW(PCWSTR(wide.as_ptr())) }
            };
            Win32PrivateClipboardFormats {
                exclude_monitor: reg(FMT_EXCLUDE_MONITOR),
                can_include_history: reg(FMT_CAN_INCLUDE_HISTORY),
                viewer_ignore: reg(FMT_VIEWER_IGNORE),
                text_expander_nonce: reg(FMT_TEXT_EXPANDER_NONCE),
            }
        })
    }
}
