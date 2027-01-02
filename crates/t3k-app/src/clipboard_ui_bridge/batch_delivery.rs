//! 多选保序批量投递引擎 (`batch_delivery.rs`) — 剪贴板「批量有序拖放」与「合并粘贴」单一事实源 (SSOT)。
//!
//! 领域架构（世界级剪贴板工具策略分发）：
//! 1. 严格保留用户勾选顺序 `selected_ids` (`① -> ② -> ③ -> ④`)，绝不打乱或丢弃任意项；
//! 2. 依据目标宿主能力多态分流 (`BatchTargetProfile`)：
//!    - `SingleLineAddressOrRename`（Chrome/Edge/Firefox 地址栏 Omnibox、F2 内联重命名、单行 Edit）：
//!      剥离图片占位文本（绝不吐出 `"Image 2331x1611"` 垃圾字），将文本项严格按顺序以单空格扁平化，
//!      避免换行符在地址栏引发截断或误触发回车导航；
//!    - `PlainTextOnly`（记事本 `.txt`、终端、纯文本编辑框）：
//!      严格按序拼接全部文本与文件路径（跳过二进制图片占位文本），一次落入；
//!    - `MultimodalRich`（Antigravity 聊天窗、Chrome Google AI / 网页富文本、微信、Notion、Word）：
//!      对相邻文本项做游程合并 (`Run-Length Coalescing`)，跨类型严格保序拆分为多步串行步骤
//!      （例：`① Image -> ② cw1234 -> ③ 8804 -> ④ file.png` => `[Image(①), Text("cw1234\n8804"), Files([④])]`），
//!      由高权限 P1 一次激活聚焦后按步无污染 (`InternalClipboardBypassGuard`) 精准串行投递。

use std::path::{Path, PathBuf};

use serde_json::Value;
use t3k_clipboard::{ClipboardManager, normalize_process_key};

use crate::clipboard_win32::{
    resolve_blob_path, write_files_to_os_clipboard, write_image_png_to_os_clipboard,
    write_text_and_rich_to_os_clipboard,
};

use super::smart_drop_paste::TerminalPasteKind;

/// 浏览器地址栏 (Omnibox) 距窗口顶边的典型逻辑高度区间 (DIP)：
/// 0..34 DIP 为标签页栏与窗控按钮；34..96 DIP 为地址栏工具带；>96 DIP 为书签栏与网页正文。
pub const BROWSER_OMNIBOX_MIN_TOP_DIP: f32 = 34.0;
pub const BROWSER_OMNIBOX_MAX_BOTTOM_DIP: f32 = 96.0;

/// 目标宿主的多模态接收能力画像（策略分发枚举，消除面条 if-else）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatchTargetProfile {
    /// 浏览器地址栏 Omnibox / F2 内联重命名 / 单行输入框：强制单行扁平化、跳过纯图二进制
    SingleLineAddressOrRename,
    /// 纯文本编辑器（记事本 `.txt`）或命令行终端：合并文本与路径、跳过纯图二进制占位文本
    PlainTextOnly,
    /// 现代多模态 / 富文本宿主（Antigravity、Chrome 网页/Google AI、微信、Word、Notion 等）：保序混合投递
    MultimodalRich,
}

/// 规范化后的单条历史剪贴板强类型载荷（已剥离 UI 摘要伪文本）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedBatchItem {
    Text {
        id: u64,
        text: String,
        html_path: Option<PathBuf>,
        rtf_path: Option<PathBuf>,
    },
    Image {
        id: u64,
        png_path: PathBuf,
    },
    Files {
        id: u64,
        paths: Vec<String>,
    },
}

/// 游程合并后的保序投递原子步（严格保持用户勾选先后顺序）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchDeliveryStep {
    Text {
        text: String,
        html_path: Option<PathBuf>,
        rtf_path: Option<PathBuf>,
    },
    ImagePng {
        png_path: PathBuf,
    },
    Files {
        paths: Vec<String>,
    },
}

impl BatchDeliveryStep {
    /// 多步连续投递时，每一步完成 `Ctrl+V` 后应留给目标应用 UI 线程出队消费解码的安全沉降时间 (ms)，
    /// 防止下一步提前覆写系统剪贴板导致忙碌的 Electron / WinForms / Office 窗口漏收上一步内容。
    pub const fn post_paste_settle_ms(&self, is_web_host: bool) -> u64 {
        match self {
            Self::ImagePng { .. } => {
                if is_web_host {
                    320
                } else {
                    200
                }
            }
            Self::Files { .. } => {
                if is_web_host {
                    280
                } else {
                    180
                }
            }
            Self::Text { .. } => {
                if is_web_host {
                    180
                } else {
                    140
                }
            }
        }
    }
}

/// 完整批量投递计划（含保序步骤列表、实际纳入的条目 ID 与跳过的纯图数量）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BatchDeliveryPlan {
    pub steps: Vec<BatchDeliveryStep>,
    pub included_ids: Vec<u64>,
    pub skipped_image_count: usize,
}

impl BatchDeliveryPlan {
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }
}

/// 纯函数：判定可执行文件名是否为现代浏览器（与 `drop_target_safety::is_browser_process_name` 1:1 对齐）。
pub fn is_browser_exe(exe_name_or_path: &str) -> bool {
    matches!(
        normalize_process_key(exe_name_or_path).as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "arc.exe"
            | "opera.exe"
            | "firefox.exe"
            | "zen.exe"
            | "waterfox.exe"
    )
}

/// 纯函数：判定落点是否命中浏览器地址栏 (Omnibox) 垂直逻辑带 (`34..=96 DIP`)。
pub fn is_browser_omnibox_drop_point(
    exe_name_or_path: &str,
    drop_y: i32,
    window_top: i32,
    dpi_scale: f32,
) -> bool {
    if !is_browser_exe(exe_name_or_path) {
        return false;
    }
    let scale = dpi_scale.clamp(1.0, 4.0);
    let rel_y_dip = (drop_y - window_top) as f32 / scale;
    (BROWSER_OMNIBOX_MIN_TOP_DIP..=BROWSER_OMNIBOX_MAX_BOTTOM_DIP).contains(&rel_y_dip)
}

/// 纯函数：判定目标宿主是否为纯文本多行编辑器（记事本 / Notepad++ / Sublime 等），
/// 此类编辑器绝不应被 UIA 单行框启发式误降级为 `SingleLineAddressOrRename`（避免吃掉换行符或文件路径）。
#[inline]
pub fn is_plain_text_editor_target(exe_name_or_path: &str, root_class: &str) -> bool {
    let exe_key = normalize_process_key(exe_name_or_path);
    matches!(
        exe_key.as_str(),
        "notepad.exe"
            | "notepad++.exe"
            | "sublime_text.exe"
            | "emeditor.exe"
            | "editplus.exe"
            | "ultraedit.exe"
            | "uedit64.exe"
    ) || root_class.eq_ignore_ascii_case("Notepad")
}

/// 纯函数：依据目标进程名、顶层类名、终端类型与几何落点判定投递目标画像。
pub fn classify_batch_target_profile(
    exe_name_or_path: &str,
    root_class: &str,
    terminal_kind: TerminalPasteKind,
    preserve_inline_edit: bool,
    in_browser_omnibox: bool,
) -> BatchTargetProfile {
    if in_browser_omnibox {
        return BatchTargetProfile::SingleLineAddressOrRename;
    }
    if terminal_kind.is_terminal() || is_plain_text_editor_target(exe_name_or_path, root_class) {
        return BatchTargetProfile::PlainTextOnly;
    }
    if preserve_inline_edit {
        return BatchTargetProfile::SingleLineAddressOrRename;
    }
    if root_class.eq_ignore_ascii_case("Edit") {
        return BatchTargetProfile::PlainTextOnly;
    }
    BatchTargetProfile::MultimodalRich
}

/// 将多行或含制表/连续换行的文本安全压平为单行空格分隔文本（专供地址栏/单行重命名框）。
pub fn flatten_text_for_single_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut pending_space = false;
    for ch in raw.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !out.is_empty() {
                pending_space = true;
            }
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(ch);
        }
    }
    out
}

/// 从单条历史剪贴板 JSON 解析出强类型 `ResolvedBatchItem`（统一走 256 桶分片 + 旧平铺 SSOT 寻址）。
pub fn resolve_batch_item_from_json(
    item: &Value,
    blobs_dir: &Path,
    plain_text_only: bool,
) -> Option<ResolvedBatchItem> {
    let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("text");
    match kind {
        "image" => {
            let rel = item
                .get("imageFile")
                .or_else(|| item.get("imagePath"))
                .or_else(|| item.get("blobFile"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if rel.is_empty() {
                return None;
            }
            let full = resolve_blob_path(blobs_dir, rel);
            Some(ResolvedBatchItem::Image { id, png_path: full })
        }
        "files" => {
            let raw = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
                .unwrap_or("");
            let paths: Vec<String> = raw
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if paths.is_empty() {
                return None;
            }
            Some(ResolvedBatchItem::Files { id, paths })
        }
        _ => {
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
                .or_else(|| item.get("colorHex").and_then(Value::as_str))
                .unwrap_or("");
            if text.is_empty() {
                return None;
            }
            let html_path = if !plain_text_only {
                item.get("htmlFile")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|rel| resolve_blob_path(blobs_dir, rel))
            } else {
                None
            };
            let rtf_path = if !plain_text_only {
                item.get("rtfFile")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|rel| resolve_blob_path(blobs_dir, rel))
            } else {
                None
            };
            Some(ResolvedBatchItem::Text {
                id,
                text: text.to_string(),
                html_path,
                rtf_path,
            })
        }
    }
}

/// 纯函数：根据保序条目与目标宿主画像，构建最优且严格保序的 `BatchDeliveryPlan`。
pub fn build_batch_delivery_plan(
    items: &[ResolvedBatchItem],
    separator: &str,
    profile: BatchTargetProfile,
) -> BatchDeliveryPlan {
    let mut plan = BatchDeliveryPlan::default();
    if items.is_empty() {
        return plan;
    }

    match profile {
        BatchTargetProfile::SingleLineAddressOrRename => {
            let mut text_parts: Vec<String> = Vec::new();
            let mut file_fallback_parts: Vec<String> = Vec::new();
            let mut file_fallback_ids: Vec<u64> = Vec::new();
            for item in items {
                match item {
                    ResolvedBatchItem::Text { id, text, .. } => {
                        let flat = flatten_text_for_single_line(text);
                        if !flat.is_empty() {
                            text_parts.push(flat);
                            plan.included_ids.push(*id);
                        }
                    }
                    ResolvedBatchItem::Files { id, paths } => {
                        for p in paths {
                            let flat = flatten_text_for_single_line(p);
                            if !flat.is_empty() {
                                file_fallback_parts.push(flat);
                            }
                        }
                        file_fallback_ids.push(*id);
                    }
                    ResolvedBatchItem::Image { .. } => {
                        plan.skipped_image_count += 1;
                    }
                }
            }
            if !text_parts.is_empty() {
                // 地址栏/单行框对多选文本一律以单空格连接（绝不带换行），严格保持勾选顺序
                let merged = text_parts.join(" ");
                plan.steps.push(BatchDeliveryStep::Text {
                    text: merged,
                    html_path: None,
                    rtf_path: None,
                });
            } else if !file_fallback_parts.is_empty() {
                plan.included_ids.extend(file_fallback_ids);
                plan.steps.push(BatchDeliveryStep::Text {
                    text: file_fallback_parts.join(" "),
                    html_path: None,
                    rtf_path: None,
                });
            }
        }
        BatchTargetProfile::PlainTextOnly => {
            let mut parts: Vec<String> = Vec::new();
            for item in items {
                match item {
                    ResolvedBatchItem::Text { id, text, .. } => {
                        if !text.is_empty() {
                            parts.push(text.clone());
                            plan.included_ids.push(*id);
                        }
                    }
                    ResolvedBatchItem::Files { id, paths } => {
                        let joined = paths.join(separator);
                        if !joined.is_empty() {
                            parts.push(joined);
                            plan.included_ids.push(*id);
                        }
                    }
                    ResolvedBatchItem::Image { .. } => {
                        // 纯文本编辑器严禁粘贴伪文本 "Image 2331x1611"
                        plan.skipped_image_count += 1;
                    }
                }
            }
            if !parts.is_empty() {
                plan.steps.push(BatchDeliveryStep::Text {
                    text: parts.join(separator),
                    html_path: None,
                    rtf_path: None,
                });
            }
        }
        BatchTargetProfile::MultimodalRich => {
            let mut pending_text: Vec<String> = Vec::new();
            let mut pending_single_rich: Option<(Option<PathBuf>, Option<PathBuf>)> = None;
            let mut pending_files: Vec<String> = Vec::new();

            let flush_text = |steps: &mut Vec<BatchDeliveryStep>,
                              buf: &mut Vec<String>,
                              rich: &mut Option<(Option<PathBuf>, Option<PathBuf>)>| {
                if buf.is_empty() {
                    *rich = None;
                    return;
                }
                let (html_path, rtf_path) = if buf.len() == 1 {
                    rich.take().unwrap_or((None, None))
                } else {
                    *rich = None;
                    (None, None)
                };
                steps.push(BatchDeliveryStep::Text {
                    text: buf.join(separator),
                    html_path,
                    rtf_path,
                });
                buf.clear();
            };

            let flush_files = |steps: &mut Vec<BatchDeliveryStep>, buf: &mut Vec<String>| {
                if buf.is_empty() {
                    return;
                }
                steps.push(BatchDeliveryStep::Files {
                    paths: std::mem::take(buf),
                });
            };

            for item in items {
                match item {
                    ResolvedBatchItem::Text {
                        id,
                        text,
                        html_path,
                        rtf_path,
                    } => {
                        flush_files(&mut plan.steps, &mut pending_files);
                        if pending_text.is_empty() {
                            pending_single_rich = Some((html_path.clone(), rtf_path.clone()));
                        } else {
                            pending_single_rich = None;
                        }
                        pending_text.push(text.clone());
                        plan.included_ids.push(*id);
                    }
                    ResolvedBatchItem::Image { id, png_path } => {
                        flush_text(&mut plan.steps, &mut pending_text, &mut pending_single_rich);
                        flush_files(&mut plan.steps, &mut pending_files);
                        plan.steps.push(BatchDeliveryStep::ImagePng {
                            png_path: png_path.clone(),
                        });
                        plan.included_ids.push(*id);
                    }
                    ResolvedBatchItem::Files { id, paths } => {
                        flush_text(&mut plan.steps, &mut pending_text, &mut pending_single_rich);
                        pending_files.extend(paths.iter().cloned());
                        plan.included_ids.push(*id);
                    }
                }
            }
            flush_text(&mut plan.steps, &mut pending_text, &mut pending_single_rich);
            flush_files(&mut plan.steps, &mut pending_files);
        }
    }

    plan
}

/// 从 `ClipboardManager` 严格按 `ids` 顺序加载并构造 `BatchDeliveryPlan`。
pub fn build_batch_delivery_plan_for_ids(
    mgr: &ClipboardManager,
    ids: &[u64],
    separator: &str,
    plain_text_only: bool,
    profile: BatchTargetProfile,
) -> BatchDeliveryPlan {
    let blobs_dir = mgr.blobs_dir();
    let mut resolved = Vec::with_capacity(ids.len());
    for &id in ids {
        if id == 0 {
            continue;
        }
        if let Some(item_json) = mgr.get_item_json(id)
            && let Some(item) = resolve_batch_item_from_json(&item_json, &blobs_dir, plain_text_only)
        {
            resolved.push(item);
        }
    }
    build_batch_delivery_plan(&resolved, separator, profile)
}

/// 将单个 `BatchDeliveryStep` 写入 OS 剪贴板（全程受 `InternalClipboardBypassGuard` 保护防自重采集）。
pub fn write_batch_delivery_step_to_os_clipboard(
    mgr: &ClipboardManager,
    step: &BatchDeliveryStep,
    force_plain_text: bool,
) -> bool {
    match step {
        BatchDeliveryStep::Text {
            text,
            html_path,
            rtf_path,
        } => {
            if text.is_empty() {
                return false;
            }
            let html = if !force_plain_text {
                html_path.as_deref().and_then(|p| std::fs::read(p).ok())
            } else {
                None
            };
            let rtf = if !force_plain_text {
                rtf_path.as_deref().and_then(|p| std::fs::read(p).ok())
            } else {
                None
            };
            write_text_and_rich_to_os_clipboard(mgr, text, html.as_deref(), rtf.as_deref())
        }
        BatchDeliveryStep::ImagePng { png_path } => {
            let Ok(bytes) = std::fs::read(png_path) else {
                return false;
            };
            write_image_png_to_os_clipboard(mgr, &bytes)
        }
        BatchDeliveryStep::Files { paths } => {
            if paths.is_empty() {
                return false;
            }
            if force_plain_text {
                write_text_and_rich_to_os_clipboard(mgr, &paths.join("\n"), None, None)
            } else {
                write_files_to_os_clipboard(mgr, paths)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mixed_4_items() -> Vec<ResolvedBatchItem> {
        vec![
            ResolvedBatchItem::Image {
                id: 101,
                png_path: PathBuf::from(r"C:\blobs\a1\img1.png"),
            },
            ResolvedBatchItem::Text {
                id: 102,
                text: "cw1234".to_string(),
                html_path: None,
                rtf_path: None,
            },
            ResolvedBatchItem::Text {
                id: 103,
                text: "8804".to_string(),
                html_path: None,
                rtf_path: None,
            },
            ResolvedBatchItem::Files {
                id: 104,
                paths: vec![r"C:\tmp\00342d8516f23a0a3aeae7691e069f46.png".to_string()],
            },
        ]
    }

    #[test]
    fn multimodal_mixed_batch_preserves_exact_1_2_3_4_order_and_coalesces_adjacent_text() {
        let items = sample_mixed_4_items();
        let plan = build_batch_delivery_plan(&items, "\n", BatchTargetProfile::MultimodalRich);
        assert_eq!(plan.included_ids, vec![101, 102, 103, 104]);
        assert_eq!(plan.skipped_image_count, 0);
        assert_eq!(plan.steps.len(), 3);
        assert_eq!(
            plan.steps[0],
            BatchDeliveryStep::ImagePng {
                png_path: PathBuf::from(r"C:\blobs\a1\img1.png"),
            }
        );
        assert_eq!(
            plan.steps[1],
            BatchDeliveryStep::Text {
                text: "cw1234\n8804".to_string(),
                html_path: None,
                rtf_path: None,
            }
        );
        assert_eq!(
            plan.steps[2],
            BatchDeliveryStep::Files {
                paths: vec![r"C:\tmp\00342d8516f23a0a3aeae7691e069f46.png".to_string()],
            }
        );
    }

    #[test]
    fn plain_text_notepad_skips_binary_image_placeholder_and_keeps_exact_text_and_path_order() {
        let items = sample_mixed_4_items();
        let plan = build_batch_delivery_plan(&items, "\n", BatchTargetProfile::PlainTextOnly);
        assert_eq!(plan.skipped_image_count, 1);
        assert_eq!(plan.included_ids, vec![102, 103, 104]);
        assert_eq!(
            plan.steps,
            vec![BatchDeliveryStep::Text {
                text: "cw1234\n8804\nC:\\tmp\\00342d8516f23a0a3aeae7691e069f46.png".to_string(),
                html_path: None,
                rtf_path: None,
            }]
        );
    }

    #[test]
    fn chrome_omnibox_flattens_ordered_text_batch_to_single_line_without_newlines() {
        let items = vec![
            ResolvedBatchItem::Image {
                id: 1,
                png_path: PathBuf::from(r"C:\blobs\img.png"),
            },
            ResolvedBatchItem::Text {
                id: 2,
                text: "cw1234\r\nline2".to_string(),
                html_path: None,
                rtf_path: None,
            },
            ResolvedBatchItem::Text {
                id: 3,
                text: "8804".to_string(),
                html_path: None,
                rtf_path: None,
            },
        ];
        let plan =
            build_batch_delivery_plan(&items, "\n", BatchTargetProfile::SingleLineAddressOrRename);
        assert_eq!(plan.skipped_image_count, 1);
        assert_eq!(plan.included_ids, vec![2, 3]);
        assert_eq!(
            plan.steps,
            vec![BatchDeliveryStep::Text {
                text: "cw1234 line2 8804".to_string(),
                html_path: None,
                rtf_path: None,
            }]
        );
    }

    #[test]
    fn target_profile_and_omnibox_zone_detection_match_windows_dpi_geometry() {
        // Chrome @ 150% DPI: window top=100, Omnibox at y=100 + 60*1.5 = 190 -> rel_y_dip = 60 -> Omnibox!
        assert!(is_browser_omnibox_drop_point(r"C:\...\chrome.exe", 190, 100, 1.5));
        // Tab strip at y=100 + 20*1.5 = 130 -> rel_y_dip = 20 -> NOT Omnibox
        assert!(!is_browser_omnibox_drop_point("chrome.exe", 130, 100, 1.5));
        // Webpage search box at y=100 + 260*1.5 = 490 -> rel_y_dip = 260 -> NOT Omnibox (MultimodalRich!)
        assert!(!is_browser_omnibox_drop_point("chrome.exe", 490, 100, 1.5));

        assert_eq!(
            classify_batch_target_profile("notepad.exe", "Notepad", TerminalPasteKind::NotTerminal, false, false),
            BatchTargetProfile::PlainTextOnly
        );
        // Win11 记事本即便触发 UIA 单行框启发式也必须维持 PlainTextOnly（保留换行与文件路径，绝不误扁平）
        assert_eq!(
            classify_batch_target_profile("notepad.exe", "Notepad", TerminalPasteKind::NotTerminal, true, false),
            BatchTargetProfile::PlainTextOnly
        );
        assert_eq!(
            classify_batch_target_profile("chrome.exe", "Chrome_WidgetWin_1", TerminalPasteKind::NotTerminal, false, true),
            BatchTargetProfile::SingleLineAddressOrRename
        );
        assert_eq!(
            classify_batch_target_profile("chrome.exe", "Chrome_WidgetWin_1", TerminalPasteKind::NotTerminal, false, false),
            BatchTargetProfile::MultimodalRich
        );
        assert_eq!(
            classify_batch_target_profile("antigravity.exe", "Chrome_WidgetWin_1", TerminalPasteKind::NotTerminal, false, false),
            BatchTargetProfile::MultimodalRich
        );
    }
}
