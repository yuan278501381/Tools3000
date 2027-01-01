//! 剪贴板变更去抖、格式嗅探策略、同底图 `append`/`replace_base` 策略与 `t3k-system::safe_path` 云占位符防误水化护栏。

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use t3k_system::safe_path::{
    PathMediaClass, ProbeStatus, SafePathProbeResult, SafeProbeOptions, classify_path_media,
    is_cloud_placeholder_attributes, probe_path_safe,
};

use crate::constants::{
    CF_DIB_ID, CF_DIBV5_ID, CF_HDROP_ID, CF_TEXT_ID, CF_UNICODETEXT_ID, CLIPBOARD_DEBOUNCE_MS,
    SAFE_PATH_PROBE_TIMEOUT_MS,
};

/// 同底图再标注图片入库策略（单一事实源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SameBaseImagePolicy {
    /// 追加为新历史条目（保留旧版本底图与新标注版本）。
    Append,
    /// 按 `source_group_key` 原位覆盖未置顶的同底图旧条（默认精简历史）。
    #[default]
    ReplaceBase,
}

impl SameBaseImagePolicy {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "append" => Self::Append,
            _ => Self::ReplaceBase,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Append => "append",
            Self::ReplaceBase => "replace_base",
        }
    }

    #[inline]
    pub const fn should_replace_same_group(self) -> bool {
        matches!(self, Self::ReplaceBase)
    }
}

/// 剪贴板监听采集决策（零延迟渲染副作用分流）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardCaptureDecision {
    CaptureImage,
    CaptureFiles,
    CaptureRichText,
    CapturePlainTextOnly,
}

/// 剪贴板格式枚举摘要（仅基于格式 ID 与格式名判定，0 次 `GetClipboardData` 调用）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipboardFormatSummary {
    pub has_unicode_text: bool,
    pub has_plain_text: bool,
    pub has_files: bool,
    pub has_png: bool,
    pub has_dib: bool,
    pub has_pin_meta: bool,
    pub has_spreadsheet_format: bool,
}

/// 进程名归一化（去路径/引号转小写）。
pub fn normalize_process_key(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = s[pos + 1..].trim();
    }
    s.to_ascii_lowercase()
}

/// 判定来源进程是否命中逗号/分号/换行分隔的排除进程 CSV。
pub fn is_excluded_process_name(process_exe_name: &str, excluded_apps_csv: &str) -> bool {
    let target = normalize_process_key(process_exe_name);
    if target.is_empty() {
        return false;
    }
    excluded_apps_csv
        .split([',', ';', '\n', '\r'])
        .map(normalize_process_key)
        .any(|entry| !entry.is_empty() && entry == target)
}

/// 判定是否为已知电子表格独立进程（`et.exe` / `excel.exe` / `scalc.exe`）。
pub fn is_spreadsheet_process_name(process_exe_name: &str) -> bool {
    matches!(
        normalize_process_key(process_exe_name).as_str(),
        "et.exe" | "excel.exe" | "scalc.exe"
    )
}

/// 判定注册格式名是否属于电子表格单元格特征。
pub fn is_spreadsheet_format_name(format_name: &str) -> bool {
    let low = format_name.trim().to_ascii_lowercase();
    low.contains("biff8")
        || low.contains("biff12")
        || low.contains("biff5")
        || low.contains("xml spreadsheet")
        || low == "csv"
        || low.contains("wps spread")
        || low.contains("et sheet")
}

/// 判断是否应优先按文本采集，避免对 Office/网页选字强拉延迟渲染 DIB 位图。
pub fn should_prefer_text_over_delayed_dib(
    format_order: &[u32],
    fmt_png: u32,
    fmt_pin_meta: u32,
) -> bool {
    let mut first_text_pos = None;
    let mut first_dib_pos = None;
    for (idx, &fmt) in format_order.iter().enumerate() {
        if fmt_pin_meta != 0 && fmt == fmt_pin_meta {
            return false;
        }
        if fmt_png != 0 && fmt == fmt_png {
            return false;
        }
        if matches!(fmt, CF_UNICODETEXT_ID | CF_TEXT_ID) && first_text_pos.is_none() {
            first_text_pos = Some(idx);
        }
        if matches!(fmt, CF_DIB_ID | CF_DIBV5_ID) && first_dib_pos.is_none() {
            first_dib_pos = Some(idx);
        }
    }
    matches!((first_text_pos, first_dib_pos), (Some(t), Some(d)) if t < d)
}

/// 判断当剪贴板同时包含图片格式（PNG/DIB）与 `CF_HDROP` 时，是否应优先识别为图片而非文件列表。
///
/// 典型场景：截图工具/贴图工具开启 `copyAsDropFile` 时，会先写入 `PNG` / `Tools3000_PinMetadata`，
/// 再附加临时 `.png` 的 `CF_HDROP` 供微信/浏览器直接拖放；而从资源管理器复制真实图片文件时
/// 剪贴板仅含 `CF_HDROP`（无 `PNG`/`DIB`），仍归类为 `CaptureFiles`。
pub fn should_prefer_image_over_drop_files(
    format_order: &[u32],
    summary: &ClipboardFormatSummary,
    capture_images: bool,
    fmt_png: u32,
    fmt_pin_meta: u32,
) -> bool {
    if !capture_images || !(summary.has_png || summary.has_dib) {
        return false;
    }
    if summary.has_pin_meta {
        return true;
    }
    if fmt_pin_meta != 0 && format_order.contains(&fmt_pin_meta) {
        return true;
    }
    if summary.has_png && fmt_png != 0 {
        let png_pos = format_order.iter().position(|&f| f == fmt_png);
        let hdrop_pos = format_order.iter().position(|&f| f == CF_HDROP_ID);
        if matches!((png_pos, hdrop_pos), (Some(p), Some(h)) if p < h) {
            return true;
        }
    }
    false
}

/// 综合格式枚举顺序与来源进程决定零侵入采集策略。
pub fn decide_clipboard_capture_policy(
    format_order: &[u32],
    summary: &ClipboardFormatSummary,
    source_process: &str,
    capture_images: bool,
    capture_files: bool,
    fmt_png: u32,
    fmt_pin_meta: u32,
) -> ClipboardCaptureDecision {
    let has_text = summary.has_unicode_text || summary.has_plain_text;
    let is_spreadsheet = summary.has_spreadsheet_format || is_spreadsheet_process_name(source_process);

    if is_spreadsheet && has_text && !summary.has_pin_meta {
        return ClipboardCaptureDecision::CapturePlainTextOnly;
    }
    if should_prefer_image_over_drop_files(
        format_order,
        summary,
        capture_images,
        fmt_png,
        fmt_pin_meta,
    ) {
        return ClipboardCaptureDecision::CaptureImage;
    }
    if capture_files && summary.has_files && format_order.contains(&CF_HDROP_ID) {
        return ClipboardCaptureDecision::CaptureFiles;
    }
    if capture_images && (summary.has_png || summary.has_dib) {
        let prefer_text = has_text
            && !summary.has_png
            && !summary.has_pin_meta
            && should_prefer_text_over_delayed_dib(format_order, fmt_png, fmt_pin_meta);
        if !prefer_text {
            return ClipboardCaptureDecision::CaptureImage;
        }
    }
    if has_text {
        ClipboardCaptureDecision::CaptureRichText
    } else if capture_files && summary.has_files {
        ClipboardCaptureDecision::CaptureFiles
    } else if capture_images && (summary.has_png || summary.has_dib) {
        ClipboardCaptureDecision::CaptureImage
    } else {
        ClipboardCaptureDecision::CapturePlainTextOnly
    }
}

/// 校验 Windows `CF_HTML`（HTML Format）字节流头偏移完整性，拦截残缺/错位 HTML 污染。
pub fn is_valid_cf_html_payload(raw_bytes: &str) -> bool {
    if raw_bytes.len() < 32 {
        return false;
    }
    let parse_header_num = |key: &str| -> Option<usize> {
        let pos = raw_bytes.find(key)?;
        let tail = &raw_bytes[pos + key.len()..];
        let digits: String = tail
            .chars()
            .skip_while(|c| *c == ' ' || *c == '\t')
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse::<usize>().ok()
    };
    let Some(start_frag) = parse_header_num("StartFragment:") else {
        return false;
    };
    let Some(end_frag) = parse_header_num("EndFragment:") else {
        return false;
    };
    start_frag < end_frag && end_frag <= raw_bytes.len()
}

pub fn normalize_list_density(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "standard" => "standard".to_string(),
        "compact" => "compact".to_string(),
        _ => "comfortable".to_string(),
    }
}

pub fn normalize_density_category(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "all" => Some("all"),
        "pinned" => Some("pinned"),
        "text" => Some("text"),
        "image" => Some("image"),
        "files" => Some("files"),
        "color" => Some("color"),
        _ => None,
    }
}

pub fn normalize_hover_preview_mode(raw: &str) -> String {
    match raw.trim() {
        "off" => "off".to_string(),
        "always" => "always".to_string(),
        _ => "single_only".to_string(),
    }
}

pub fn normalize_window_position_mode(raw: &str) -> String {
    match raw.trim() {
        "center" => "center".to_string(),
        "remember_last" => "remember_last".to_string(),
        "fixed" => "fixed".to_string(),
        _ => "follow_mouse".to_string(),
    }
}

pub fn normalize_density_by_category(raw: &HashMap<String, String>) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for (k, v) in raw {
        if let Some(canon) = normalize_density_category(k) {
            out.insert(canon.to_string(), normalize_list_density(v));
        }
    }
    out
}

/// 剪贴板变更去抖与进程内静默旁路闸门（85ms 去抖 + 序列号去重 + 嵌套旁路深度计数）。
#[derive(Debug, Default)]
pub struct ClipboardDebounceGate {
    internal_bypass_depth: AtomicI32,
    suppressed_seq: AtomicU32,
    last_processed_seq: AtomicU32,
    last_event_tick_ms: AtomicU64,
    debounce_ms: u64,
}

impl ClipboardDebounceGate {
    pub fn new(debounce_ms: u64) -> Self {
        Self {
            internal_bypass_depth: AtomicI32::new(0),
            suppressed_seq: AtomicU32::new(0),
            last_processed_seq: AtomicU32::new(0),
            last_event_tick_ms: AtomicU64::new(0),
            debounce_ms: if debounce_ms == 0 {
                CLIPBOARD_DEBOUNCE_MS
            } else {
                debounce_ms
            },
        }
    }

    pub fn begin_internal_bypass(&self) {
        self.internal_bypass_depth.fetch_add(1, Ordering::AcqRel);
    }

    pub fn end_internal_bypass(&self, final_seq_to_suppress: u32) {
        if final_seq_to_suppress != 0 {
            self.suppressed_seq
                .store(final_seq_to_suppress, Ordering::Release);
        }
        let prev = self.internal_bypass_depth.fetch_sub(1, Ordering::AcqRel);
        if prev <= 0 {
            self.internal_bypass_depth.store(0, Ordering::Release);
        }
    }

    #[inline]
    pub fn is_bypass_active(&self) -> bool {
        self.internal_bypass_depth.load(Ordering::Acquire) > 0
    }

    /// 评估本次剪贴板更新通知是否应受理采集：
    /// - 内部旁路激活中或命中待抑制序列号 -> 拒绝；
    /// - 同序列号重复通知 -> 拒绝；
    /// - 距上次受理不足 `debounce_ms` (85ms) -> 返回 `Debounced` 提示延后合并；
    /// - 通过所有守卫 -> 推进状态并返回 `Accept`。
    pub fn evaluate_update(&self, seq: u32, now_ms: u64) -> DebounceDecision {
        if self.is_bypass_active() {
            return DebounceDecision::SuppressedInternal;
        }
        if seq != 0 && self.suppressed_seq.load(Ordering::Acquire) == seq {
            return DebounceDecision::SuppressedInternal;
        }
        if seq != 0 && self.last_processed_seq.load(Ordering::Acquire) == seq {
            return DebounceDecision::DuplicateSequence;
        }
        let prev_tick = self.last_event_tick_ms.load(Ordering::Acquire);
        if prev_tick != 0
            && now_ms >= prev_tick
            && (now_ms - prev_tick) < self.debounce_ms
        {
            return DebounceDecision::Debounced {
                retry_after_ms: self.debounce_ms - (now_ms - prev_tick),
            };
        }
        self.last_processed_seq.store(seq, Ordering::Release);
        self.last_event_tick_ms.store(now_ms, Ordering::Release);
        DebounceDecision::Accept
    }

    /// 当 `OpenClipboard` 因被外部进程瞬时占用返回 `BusyRetryNeeded` 时，
    /// 必须回滚本次刚写入的序列号与时间戳，确保后续 5 级退避定时重试 (`{45,90,160,260,420}ms`)
    /// 既不被 `DuplicateSequence` 误吞，也不被 `85ms` 去抖窗口再次弹回，彻底防止用户剪贴板条目静默丢失。
    pub fn rollback_busy_retry(&self, seq: u32) {
        if seq != 0 {
            let _ = self.last_processed_seq.compare_exchange(
                seq,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
        self.last_event_tick_ms.store(0, Ordering::Release);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebounceDecision {
    Accept,
    SuppressedInternal,
    DuplicateSequence,
    Debounced { retry_after_ms: u64 },
}

/// 文件路径云盘安全探测分类报告（对接 `t3k-system::safe_path`，严防触发 OneDrive/iCloud 占位符水化）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeFileSniffReport {
    pub path: String,
    pub media_class: PathMediaClass,
    pub status: ProbeStatus,
    pub safe_to_read_content: bool,
    pub blocked_cloud_placeholder: bool,
}

/// 批量安全嗅探剪贴板 `CF_HDROP` 文件路径：
/// 强制开启 `block_cloud_placeholder = true` 与 `timeout_ms = 150ms`，
/// 确保绝不对云端按需占位符发起文件内容读取导致自动下载水化或离线 NAS 卡顿。
pub fn sniff_clipboard_file_paths_safe(paths: &[String]) -> Vec<SafeFileSniffReport> {
    let opts = SafeProbeOptions {
        timeout_ms: SAFE_PATH_PROBE_TIMEOUT_MS,
        block_cloud_placeholder: true,
        allow_elevated_mapped_drive_fallback: true,
        use_circuit_breaker: true,
        ..Default::default()
    };
    paths
        .iter()
        .map(|p| {
            let trimmed = p.trim();
            let media_class = classify_path_media(trimmed);
            let res: SafePathProbeResult = probe_path_safe(std::path::Path::new(trimmed), &opts);
            let blocked_cloud = res.status == ProbeStatus::CloudPlaceholderBlocked
                || res.is_cloud_placeholder
                || is_cloud_placeholder_attributes(res.attributes);
            SafeFileSniffReport {
                path: trimmed.to_string(),
                media_class,
                status: res.status,
                safe_to_read_content: res.status == ProbeStatus::Ok && !blocked_cloud,
                blocked_cloud_placeholder: blocked_cloud,
            }
        })
        .collect()
}

/// 基于属性位图的零 I/O 云占位符拦截辅助（供离线单元测试确定性断言）。
#[inline]
pub const fn is_file_attrs_blocked_by_cloud_guard(win32_file_attributes: u32) -> bool {
    is_cloud_placeholder_attributes(win32_file_attributes)
}

/// 剪贴板热键 Toggle 显隐裁决结果（1:1 复刻 `main:ClipboardPopupPolicy::shouldHideOnToggle`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipboardToggleAction {
    /// 窗口当前真正处于最前可交互态或无遮挡置顶悬停态 -> 本次 Toggle 执行隐藏。
    Hide,
    /// 窗口隐藏、最小化、非当前虚拟桌面、或虽可见但被其他前置窗口遮挡/失焦 -> 抬升并前置显示。
    RaiseAndShow,
}

/// 剪贴板热键 Toggle 判定输入快照（纯数据，零 Win32 HWND 依赖）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClipboardToggleState {
    pub visible: bool,
    pub minimized: bool,
    pub pending_reveal: bool,
    pub on_current_virtual_desktop: bool,
    pub foreground_active: bool,
    pub top_z_order_or_unoccluded: bool,
    pub focus_preserving: bool,
}

/// 1:1 复刻并增强 `main:ClipboardPopupPolicy::shouldHideOnToggle`：
/// 仅当窗口真正可见、未最小化、不处于冷启等待、位于当前虚拟桌面、
/// 且处于前台激活（未被遮挡）或未遮挡的无焦点悬停态时，`Toggle` 才隐藏；
/// 若可见但被其他窗口遮挡、最小化、或停留在其他虚拟桌面，必须返回 `false`（重新抬升前置）。
#[inline]
pub const fn should_hide_on_toggle(state: ClipboardToggleState) -> bool {
    state.visible
        && !state.minimized
        && !state.pending_reveal
        && state.on_current_virtual_desktop
        && ((state.foreground_active && state.top_z_order_or_unoccluded)
            || (state.focus_preserving && state.top_z_order_or_unoccluded))
}

/// 剪贴板热键 Toggle 纯函数策略裁决入口。
#[inline]
pub const fn decide_clipboard_toggle_action(state: ClipboardToggleState) -> ClipboardToggleAction {
    if should_hide_on_toggle(state) {
        ClipboardToggleAction::Hide
    } else {
        ClipboardToggleAction::RaiseAndShow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_toggle_policy_covers_full_state_matrix() {
        // 1. 隐藏态 -> RaiseAndShow
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: false,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: false,
                top_z_order_or_unoccluded: false,
                focus_preserving: false,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 2. 最小化态（即便 Win32 仍标 visible）-> RaiseAndShow
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: true,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: true,
                top_z_order_or_unoccluded: true,
                focus_preserving: true,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 3. 冷启等待挂起 -> RaiseAndShow
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: true,
                on_current_virtual_desktop: true,
                foreground_active: true,
                top_z_order_or_unoccluded: true,
                focus_preserving: false,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 4. 不在当前虚拟桌面 -> RaiseAndShow（避免跨桌面隐藏错觉）
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: false,
                foreground_active: true,
                top_z_order_or_unoccluded: true,
                focus_preserving: true,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 5. 可见、未最小化、当前桌面且在前台未遮挡 -> Hide
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: true,
                top_z_order_or_unoccluded: true,
                focus_preserving: false,
            }),
            ClipboardToggleAction::Hide
        );

        // 6. 可见但失焦/被其他窗口压在下面（非 preserve_focus）-> RaiseAndShow 重新抬升前置
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: false,
                top_z_order_or_unoccluded: false,
                focus_preserving: false,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 7. 可见且未遮挡但已切到其他应用（例如固定置顶或失焦保持，foreground_active=false, focus_preserving=false）
        // 再次按热键应抬升并激活剪贴板而非误隐藏
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: false,
                top_z_order_or_unoccluded: true,
                focus_preserving: false,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 8. preserve_focus 悬停态且未遮挡 -> Hide
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: false,
                top_z_order_or_unoccluded: true,
                focus_preserving: true,
            }),
            ClipboardToggleAction::Hide
        );

        // 9. preserve_focus 悬停态但被前置/置顶窗口遮挡 -> RaiseAndShow
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: false,
                top_z_order_or_unoccluded: false,
                focus_preserving: true,
            }),
            ClipboardToggleAction::RaiseAndShow
        );

        // 10. 即使有 foreground_active 但被更高 Z-Order 窗口遮挡 -> RaiseAndShow
        assert_eq!(
            decide_clipboard_toggle_action(ClipboardToggleState {
                visible: true,
                minimized: false,
                pending_reveal: false,
                on_current_virtual_desktop: true,
                foreground_active: true,
                top_z_order_or_unoccluded: false,
                focus_preserving: false,
            }),
            ClipboardToggleAction::RaiseAndShow
        );
    }

    #[test]
    fn debounce_gate_rollback_busy_retry_allows_45ms_retry_of_same_seq() {
        let gate = ClipboardDebounceGate::new(CLIPBOARD_DEBOUNCE_MS);
        // 首次收到 seq=42 放行采集
        assert_eq!(gate.evaluate_update(42, 1000), DebounceDecision::Accept);
        // 若未回滚，45ms 后同一 seq=42 会被 DuplicateSequence 永久吞掉
        assert_eq!(
            gate.evaluate_update(42, 1045),
            DebounceDecision::DuplicateSequence
        );
        // OpenClipboard 占锁返回 BusyRetryNeeded 时回滚，45ms 后同一 seq 必须立刻再次 Accept
        gate.rollback_busy_retry(42);
        assert_eq!(gate.evaluate_update(42, 1045), DebounceDecision::Accept);
        // 真正采集成功后不再回滚，后续同 seq 正常去重
        assert_eq!(
            gate.evaluate_update(42, 1200),
            DebounceDecision::DuplicateSequence
        );
    }

    #[test]
    fn screenshot_copy_as_drop_file_prefers_image_while_explorer_file_copy_stays_files() {
        const FMT_PNG: u32 = 49160;
        const FMT_PIN_META: u32 = 49200;

        // 1. 截图/贴图带 pin_meta + CF_HDROP + PNG -> 优先 CaptureImage（保留缩略图与大图预览）
        let pin_summary = ClipboardFormatSummary {
            has_png: true,
            has_dib: true,
            has_files: true,
            has_pin_meta: true,
            ..Default::default()
        };
        assert_eq!(
            decide_clipboard_capture_policy(
                &[CF_HDROP_ID, FMT_PNG, CF_DIB_ID, FMT_PIN_META],
                &pin_summary,
                "Tools3000_Overlay.exe",
                true,
                true,
                FMT_PNG,
                FMT_PIN_META,
            ),
            ClipboardCaptureDecision::CaptureImage
        );

        // 2. 第三方截图软件先写 PNG 再附带临时 CF_HDROP（无 pin_meta）-> 优先 CaptureImage
        let png_first_summary = ClipboardFormatSummary {
            has_png: true,
            has_dib: true,
            has_files: true,
            ..Default::default()
        };
        assert_eq!(
            decide_clipboard_capture_policy(
                &[FMT_PNG, CF_DIB_ID, CF_HDROP_ID],
                &png_first_summary,
                "snipaste.exe",
                true,
                true,
                FMT_PNG,
                FMT_PIN_META,
            ),
            ClipboardCaptureDecision::CaptureImage
        );

        // 3. 资源管理器复制真实 PNG 文件（仅 CF_HDROP，无 PNG/DIB）-> 仍归类 CaptureFiles
        let explorer_summary = ClipboardFormatSummary {
            has_files: true,
            ..Default::default()
        };
        assert_eq!(
            decide_clipboard_capture_policy(
                &[CF_HDROP_ID],
                &explorer_summary,
                "explorer.exe",
                true,
                true,
                FMT_PNG,
                FMT_PIN_META,
            ),
            ClipboardCaptureDecision::CaptureFiles
        );

        // 4. 若用户关闭了 capture_images，即使 PNG 在前也应回落 CaptureFiles
        assert_eq!(
            decide_clipboard_capture_policy(
                &[FMT_PNG, CF_HDROP_ID],
                &png_first_summary,
                "snipaste.exe",
                false,
                true,
                FMT_PNG,
                FMT_PIN_META,
            ),
            ClipboardCaptureDecision::CaptureFiles
        );
    }
}
