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
