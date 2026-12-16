// settings_pages_media.rs — 视觉捕获与文本工具 7 页专属工作台
// 覆盖页面：
//   1. todo          (待办清单本地数据库工作台)
//   2. capture       (截图与标注 / 贴图 32 组与固定选区 / 3 模式录屏与双路音频 / 演播室运镜与双水印)
//   3. history       (截图历史真实缩略图网格 + QuickLook 直呼大图 + 因果引导 + 完整动作)
//   4. ocr           (文字识别健康态 / 3 场景渐进式翻译通道 + BYOK 5 预设 / 离线模型预警 + 4 小语种 + 380ms 进度轮询)
//   5. clipboard     (双页签高定工作台：behavior 极简单行概览+可折叠粘贴队列指引+固定锚点 / privacy 存储维护+实体标签排除名单)
//   6. text_expander (快捷短语 15 真实宏 + 多行编辑器 + 蓝色光标预览 + 导入 + 体验沙盒 + 11 敏感进程联动 + 原生抓窗排除)
//   7. picasa_viewer (缺失告警 + UserChoice 冲突提示 + 动态真实格式总数 + 视图分级展开 + 真实快捷键)
//
// 视觉与工程铁律：
//   - 100% 严禁原生 Unicode Emoji，全量官方 Lucide 矢量 SVG 并显式 .text_color(...)；
//   - Quiet Precision 纯中性暖纸/石墨纸美学，1px 极细分层，克制信号色预算；
//   - 100% 真实 C++ IPC 闭环，零截断、零假宏、零假格式、零枚举错位。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputState, Textarea};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, img, px, relative, rgb, AnyElement, AppContext as _, ClipboardItem, Context, Div,
    ElementId, FontWeight, Hsla, Image, ImageFormat, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, ParentElement as _,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::{
    write_dotted_value, SettingDef, SettingsViewMode, REAL_PICASA_FORMAT_GROUPS,
    REAL_TEXT_EXPANDER_MACROS,
};
use tools3000_todo_engine::{LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED};
use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

use super::{
    fmt_bilingual, format_bytes_human, icon_button, metric_tile, parse_hex_color, selectable_chip,
    std_button, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::typography::TypographyExt as _;
use crate::ui_primitives::{
    app_icon_badge, elevated_card, entity_chip_remove_btn, find_offline_pack_spec, flat_divider,
    floating_shadows, get_cached_process_icon, gradient_hero_card, kbd_cap, kbd_combo,
    kbd_combo_compact, micro_tag, notice_banner, offline_model_manifest_panel, pill_shadows,
    pulsing_status_pill, removable_entity_chip_custom_icon, removable_entity_chip_with_icon,
    section_heading, segmented_item, segmented_track, status_pill, t3k_btn_icon,
    truncated_text_with_tooltip, OfflineModelPackSpec, OfflineModelPanelActions, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL,
};

/// 支持动态多语言 Tooltip 的扁平删除按钮
fn media_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

// ═════════════════════════════════════════════════════════════════════════════
// 静态权威常量表（100% 对齐 C++ 后端与权威配置）
// ═════════════════════════════════════════════════════════════════════════════

/// 截图自动保存默认文件名模板与 6 枚支持占位符（1:1 对齐 C++ 后端命名模板引擎）
pub(super) const DEFAULT_CAPTURE_FILENAME_TEMPLATE: &str = "Tools3000_{datetime}";

const CAPTURE_FILENAME_TOKENS: &[(&str, &str, &str)] = &[
    ("{datetime}", "日期时间", "Date & Time"),
    ("{date}", "日期", "Date"),
    ("{time}", "时间", "Time"),
    ("{app}", "来源应用", "Source App"),
    ("{window}", "窗口标题", "Window Title"),
    ("{seq}", "序号", "Sequence"),
];

/// 智能向文件名模板末尾追加占位符（按需自动补 `_` 分隔，避免黏连或多余下划线）
pub(super) fn append_capture_filename_token(current: &str, token: &str) -> String {
    let trimmed = current.trim_end();
    if trimmed.is_empty() {
        return token.to_string();
    }
    if trimmed.ends_with(['_', '-', ' ', '.', '/']) {
        format!("{trimmed}{token}")
    } else {
        format!("{trimmed}_{token}")
    }
}

/// 清洗 Windows 非法文件名字符并防范保留设备名与超长主干
fn sanitize_capture_filename_stem(raw: &str) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        let forbidden = matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            || (ch as u32) < 0x20
            || ch == '\x7F';
        cleaned.push(if forbidden { '_' } else { ch });
    }
    let mut stem: String = cleaned
        .trim()
        .trim_end_matches(|c| c == '.' || c == ' ')
        .chars()
        .take(120)
        .collect();
    while stem.ends_with(['.', ' ']) {
        stem.pop();
    }
    if stem.is_empty() || stem.chars().all(|c| c == '_' || c == '.') {
        return "Tools3000_20261216_193045".to_string();
    }
    let upper_base = stem
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let is_reserved = matches!(
        upper_base.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    );
    if is_reserved {
        stem.push_str("_capture");
    }
    stem
}

/// 实时渲染截图自动保存文件名模板预览（模拟 20261216_193045 / Code / main.cpp / 001 并按 Windows 规则清洗非法字符）
pub(super) fn preview_capture_filename_template(tmpl: &str, ext: &str) -> String {
    let source = if tmpl.trim().is_empty() {
        DEFAULT_CAPTURE_FILENAME_TEMPLATE
    } else {
        tmpl.trim()
    };

    let mut expanded = String::with_capacity(source.len() + 32);
    let bytes = source.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            if let Some(rel_end) = source[i + 1..].find('}') {
                if rel_end > 0 && rel_end <= 16 {
                    let key = &source[i + 1..i + 1 + rel_end];
                    let replacement = match key.to_ascii_lowercase().as_str() {
                        "datetime" => Some("20261216_193045"),
                        "date" => Some("20261216"),
                        "time" => Some("193045"),
                        "app" => Some("Code"),
                        "window" => Some("main.cpp"),
                        "seq" => Some("001"),
                        _ => None,
                    };
                    if let Some(val) = replacement {
                        expanded.push_str(val);
                        i = i + 1 + rel_end + 1;
                        continue;
                    }
                }
            }
        }
        let ch = source[i..].chars().next().unwrap_or('_');
        expanded.push(ch);
        i += ch.len_utf8();
    }

    let norm_ext: String = ext
        .trim()
        .trim_start_matches('.')
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let final_ext = if norm_ext.is_empty() {
        "png".to_string()
    } else {
        norm_ext
    };

    let stem = sanitize_capture_filename_stem(&expanded);
    let dot_ext = format!(".{final_ext}");
    if stem.to_ascii_lowercase().ends_with(&dot_ext) {
        stem
    } else {
        format!("{stem}{dot_ext}")
    }
}

/// 截图历史条目元数据视图（统一解析 id / 尺寸 / 路径 / 来源应用 / 窗口标题 / 收藏态）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct HistoryEntryMeta {
    pub id: u64,
    pub index: i64,
    pub width: i64,
    pub height: i64,
    pub timestamp: String,
    pub file_path: String,
    pub source_app: String,
    pub window_title: String,
    pub starred: bool,
}

pub(super) fn parse_history_entry_meta(item: &Value, orig_pos: usize) -> HistoryEntryMeta {
    let id = item.get("id").and_then(Value::as_u64).unwrap_or(0);
    let index = item
        .get("index")
        .and_then(Value::as_i64)
        .unwrap_or(orig_pos as i64);
    let width = item.get("width").and_then(Value::as_i64).unwrap_or(0);
    let height = item.get("height").and_then(Value::as_i64).unwrap_or(0);
    let timestamp = item
        .get("timestamp")
        .or_else(|| item.get("createdAt"))
        .and_then(Value::as_str)
        .map(|s| s.replace('T', " "))
        .unwrap_or_default();
    let file_path = item
        .get("filePath")
        .or_else(|| item.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let source_app = item
        .get("sourceApp")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let window_title = item
        .get("windowTitle")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let starred = item
        .get("starred")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    HistoryEntryMeta {
        id,
        index,
        width,
        height,
        timestamp,
        file_path,
        source_app,
        window_title,
        starred,
    }
}

/// 统计截图历史中所有非空来源应用（忽略大小写去重并保留首个规范大小写，按频次降序/名称升序稳定排列）
pub(super) fn collect_history_source_apps(items: &[Value]) -> Vec<(String, usize)> {
    let mut buckets: HashMap<String, (String, usize)> = HashMap::new();
    for (pos, it) in items.iter().enumerate() {
        let meta = parse_history_entry_meta(it, pos);
        if meta.source_app.is_empty() {
            continue;
        }
        let key = meta.source_app.to_ascii_lowercase();
        buckets
            .entry(key)
            .and_modify(|e| e.1 += 1)
            .or_insert((meta.source_app, 1));
    }
    let mut list: Vec<(String, usize)> = buckets.into_values().collect();
    list.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()))
    });
    list
}

/// 截图历史多维复合过滤：支持仅看收藏 + 来源应用精确筛选 + 关键字模糊匹配（路径/时间/来源应用/窗口标题）
pub(super) fn filter_history_indices(
    items: &[Value],
    query: &str,
    starred_only: bool,
    source_app_filter: &str,
) -> Vec<usize> {
    let q = query.trim().to_ascii_lowercase();
    let app_q = source_app_filter.trim().to_ascii_lowercase();
    items
        .iter()
        .enumerate()
        .filter(|(pos, it)| {
            let meta = parse_history_entry_meta(it, *pos);
            if starred_only && !meta.starred {
                return false;
            }
            if !app_q.is_empty() && !meta.source_app.eq_ignore_ascii_case(&app_q) {
                return false;
            }
            if q.is_empty() {
                return true;
            }
            meta.file_path.to_ascii_lowercase().contains(&q)
                || meta.timestamp.to_ascii_lowercase().contains(&q)
                || meta.source_app.to_ascii_lowercase().contains(&q)
                || meta.window_title.to_ascii_lowercase().contains(&q)
        })
        .map(|(pos, _)| pos)
        .collect()
}

/// 截图界面内 5 项动作默认快捷键（对齐 src/capture/CaptureShortcutPolicy.h）
const DEFAULT_CAPTURE_ACTION_SHORTCUTS: &[(&str, &str, &str, &str)] = &[
    ("shortcutPin", "cap-sc-pin", "贴图到屏幕", "Ctrl+T"),
    ("shortcutOcr", "cap-sc-ocr", "提取文字 (OCR)", "Ctrl+O"),
    ("shortcutTranslate", "cap-sc-translate", "原位翻译", "Ctrl+Shift+T"),
    ("shortcutQrCode", "cap-sc-qrcode", "识别二维码", "Ctrl+Q"),
    ("shortcutScrollCapture", "cap-sc-scroll", "滚动长截图", "Ctrl+L"),
];

// ─────────────────────────────────────────────────────────────────────────────
// 截图工具栏「可视化所见即所得定制工作台」单一事实源（1:1 对齐后端 toolbarOrder / toolbarHidden）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureToolbarGroup {
    Annotate,
    History,
    Tools,
    Deliver,
}

impl CaptureToolbarGroup {
    fn localized_label(self) -> SharedString {
        match self {
            Self::Annotate => i18n::t_or("capture.toolbarCustomizer.groupAnnotate", "标注", "Annotate"),
            Self::History => i18n::t_or("capture.toolbarCustomizer.groupHistory", "操作", "Edit"),
            Self::Tools => i18n::t_or("capture.toolbarCustomizer.groupTools", "能力", "Tools"),
            Self::Deliver => i18n::t_or("capture.toolbarCustomizer.groupDeliver", "交付", "Deliver"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct CaptureToolbarItemSpec {
    pub id: &'static str,
    pub icon: &'static str,
    pub group: CaptureToolbarGroup,
    pub i18n_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
}

impl CaptureToolbarItemSpec {
    pub(super) fn localized_label(&self) -> String {
        i18n::t_or_str(self.i18n_key, self.label_zh, self.label_en)
    }
}

/// 权威 20 项截图悬浮工具栏按钮清单（与 C++ 后端 `toolbarOrder` / `toolbarHidden` 1:1 逐字一致，全部图标已校验内嵌于 assets_icons.rs）
pub(super) const CAPTURE_TOOLBAR_ITEMS: &[CaptureToolbarItemSpec] = &[
    CaptureToolbarItemSpec {
        id: "shape",
        icon: "box",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.shape",
        label_zh: "形状（矩形/椭圆/直线/聚光灯）",
        label_en: "Shapes (Rect/Ellipse/Line/Spotlight)",
    },
    CaptureToolbarItemSpec {
        id: "pen",
        icon: "pencil",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.pen",
        label_zh: "画笔 / 荧光笔",
        label_en: "Pen / Highlighter",
    },
    CaptureToolbarItemSpec {
        id: "arrow",
        icon: "arrow-up-right",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.arrow",
        label_zh: "箭头",
        label_en: "Arrow",
    },
    CaptureToolbarItemSpec {
        id: "text",
        icon: "type",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.text",
        label_zh: "文字",
        label_en: "Text",
    },
    CaptureToolbarItemSpec {
        id: "number",
        icon: "list-ordered",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.number",
        label_zh: "序号",
        label_en: "Step Number",
    },
    CaptureToolbarItemSpec {
        id: "magnifier",
        icon: "search",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.magnifier",
        label_zh: "放大镜",
        label_en: "Magnifier",
    },
    CaptureToolbarItemSpec {
        id: "mosaic",
        icon: "grid-2x2",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.mosaic",
        label_zh: "马赛克 / 高斯模糊",
        label_en: "Mosaic / Blur",
    },
    CaptureToolbarItemSpec {
        id: "inpaint",
        icon: "sparkles",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.inpaint",
        label_zh: "AI 智能消除",
        label_en: "AI Inpaint",
    },
    CaptureToolbarItemSpec {
        id: "eraser",
        icon: "scissors",
        group: CaptureToolbarGroup::Annotate,
        i18n_key: "capture.toolbarCustomizer.items.eraser",
        label_zh: "标注橡皮擦",
        label_en: "Eraser",
    },
    CaptureToolbarItemSpec {
        id: "undo",
        icon: "undo-2",
        group: CaptureToolbarGroup::History,
        i18n_key: "capture.toolbarCustomizer.items.undo",
        label_zh: "撤销",
        label_en: "Undo",
    },
    CaptureToolbarItemSpec {
        id: "redo",
        icon: "rotate-cw",
        group: CaptureToolbarGroup::History,
        i18n_key: "capture.toolbarCustomizer.items.redo",
        label_zh: "重做",
        label_en: "Redo",
    },
    CaptureToolbarItemSpec {
        id: "ocr",
        icon: "scan-text",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.ocr",
        label_zh: "提取文字 (OCR)",
        label_en: "Extract Text (OCR)",
    },
    CaptureToolbarItemSpec {
        id: "translate",
        icon: "globe",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.translate",
        label_zh: "原位翻译",
        label_en: "In-Place Translate",
    },
    CaptureToolbarItemSpec {
        id: "qrcode",
        icon: "layout-grid",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.qrcode",
        label_zh: "识别二维码",
        label_en: "QR Code Scanner",
    },
    CaptureToolbarItemSpec {
        id: "pin",
        icon: "pin",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.pin",
        label_zh: "贴图置顶",
        label_en: "Pin to Screen",
    },
    CaptureToolbarItemSpec {
        id: "scroll",
        icon: "arrow-up-down",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.scroll",
        label_zh: "滚动长截图",
        label_en: "Scrolling Capture",
    },
    CaptureToolbarItemSpec {
        id: "record",
        icon: "video",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.record",
        label_zh: "录制区域",
        label_en: "Record Region",
    },
    CaptureToolbarItemSpec {
        id: "beauty",
        icon: "palette",
        group: CaptureToolbarGroup::Tools,
        i18n_key: "capture.toolbarCustomizer.items.beauty",
        label_zh: "美化外壳",
        label_en: "Beautify Frame",
    },
    CaptureToolbarItemSpec {
        id: "copy",
        icon: "copy",
        group: CaptureToolbarGroup::Deliver,
        i18n_key: "capture.toolbarCustomizer.items.copy",
        label_zh: "复制",
        label_en: "Copy",
    },
    CaptureToolbarItemSpec {
        id: "save",
        icon: "download",
        group: CaptureToolbarGroup::Deliver,
        i18n_key: "capture.toolbarCustomizer.items.save",
        label_zh: "另存为",
        label_en: "Save As",
    },
];

#[derive(Debug, Clone, Copy)]
pub(super) struct CaptureToolbarPreset {
    pub id: &'static str,
    pub i18n_key: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub hidden: &'static [&'static str],
}

impl CaptureToolbarPreset {
    fn localized_label(&self) -> String {
        i18n::t_or_str(self.i18n_key, self.label_zh, self.label_en)
    }
}

/// 3 套一键场景预设
pub(super) const CAPTURE_TOOLBAR_PRESETS: &[CaptureToolbarPreset] = &[
    CaptureToolbarPreset {
        id: "full",
        i18n_key: "capture.toolbarCustomizer.presetFull",
        label_zh: "全功能（默认）",
        label_en: "Full (Default)",
        hidden: &[],
    },
    CaptureToolbarPreset {
        id: "annotate_lite",
        i18n_key: "capture.toolbarCustomizer.presetAnnotateLite",
        label_zh: "标注精简",
        label_en: "Clean Annotate",
        hidden: &["magnifier", "inpaint", "qrcode", "scroll", "record", "beauty"],
    },
    CaptureToolbarPreset {
        id: "minimal",
        i18n_key: "capture.toolbarCustomizer.presetMinimal",
        label_zh: "极简快截",
        label_en: "Minimal Fast",
        hidden: &[
            "number",
            "magnifier",
            "inpaint",
            "eraser",
            "redo",
            "translate",
            "qrcode",
            "scroll",
            "record",
            "beauty",
        ],
    },
];

pub(super) const CAPTURE_TOOLBAR_ROW_H: f32 = 38.0;
const CAPTURE_TOOLBAR_DRAG_THRESHOLD_PX: f32 = 4.0;

pub(super) fn find_capture_toolbar_item(id: &str) -> Option<&'static CaptureToolbarItemSpec> {
    CAPTURE_TOOLBAR_ITEMS.iter().find(|it| it.id == id)
}

pub(super) fn default_capture_toolbar_order() -> Vec<String> {
    CAPTURE_TOOLBAR_ITEMS.iter().map(|it| it.id.to_string()).collect()
}

/// 归一化工具栏顺序：去除重复与未知 ID，保留用户顺序并自动按默认顺序补齐新增项（长度恒等于 20）
pub(super) fn normalize_capture_toolbar_order(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(CAPTURE_TOOLBAR_ITEMS.len());
    let mut seen = HashSet::with_capacity(CAPTURE_TOOLBAR_ITEMS.len());
    for item in raw {
        let trimmed = item.trim();
        if find_capture_toolbar_item(trimmed).is_some() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    for spec in CAPTURE_TOOLBAR_ITEMS {
        if seen.insert(spec.id.to_string()) {
            out.push(spec.id.to_string());
        }
    }
    out
}

/// 归一化隐藏工具列表：去重、过滤未知 ID，保持确定性顺序
pub(super) fn normalize_capture_toolbar_hidden(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for item in raw {
        let trimmed = item.trim();
        if find_capture_toolbar_item(trimmed).is_some() && seen.insert(trimmed.to_string()) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// 从 `self.domains["capture"]` 安全读取并归一化 `(toolbarOrder, toolbarHidden)`
pub(super) fn extract_capture_toolbar_config(cap_dom: Option<&Value>) -> (Vec<String>, Vec<String>) {
    let raw_order: Vec<String> = cap_dom
        .and_then(|v| v.get("toolbarOrder"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let raw_hidden: Vec<String> = cap_dom
        .and_then(|v| v.get("toolbarHidden"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    (
        normalize_capture_toolbar_order(&raw_order),
        normalize_capture_toolbar_hidden(&raw_hidden),
    )
}

/// 精确匹配当前顺序 + 隐藏集是否命中 3 套一键预设
pub(super) fn active_capture_toolbar_preset(
    order: &[String],
    hidden: &[String],
) -> Option<&'static str> {
    let norm_order = normalize_capture_toolbar_order(order);
    let default_order = default_capture_toolbar_order();
    if norm_order != default_order {
        return None;
    }
    let cur_hidden: HashSet<&str> = hidden.iter().map(String::as_str).collect();
    CAPTURE_TOOLBAR_PRESETS.iter().find_map(|preset| {
        let target: HashSet<&str> = preset.hidden.iter().copied().collect();
        if cur_hidden == target {
            Some(preset.id)
        } else {
            None
        }
    })
}

/// 截图工具栏 20 项原生指针拖拽排序状态机（4px 死区、插入光学亮线、悬浮跟随行，彻底零 `.occlude()` 失焦卡死）
#[derive(Debug, Clone)]
pub(super) struct CaptureToolbarDrag {
    pub item_id: String,
    pub src_idx: usize,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
    pub drop_idx: usize,
}

impl CaptureToolbarDrag {
    pub(super) fn start(item_id: String, src_idx: usize, start_x: f32, start_y: f32) -> Self {
        Self {
            item_id,
            src_idx,
            start_y,
            cur_x: start_x,
            cur_y: start_y,
            active: false,
            drop_idx: src_idx,
        }
    }

    pub(super) fn update_pointer(&mut self, cur_x: f32, cur_y: f32, list_len: usize) -> bool {
        let prev_active = self.active;
        let prev_drop = self.drop_idx;
        let moved = (cur_x - self.cur_x).abs() >= 0.01 || (cur_y - self.cur_y).abs() >= 0.01;
        self.cur_x = cur_x;
        self.cur_y = cur_y;
        if !self.active && (cur_y - self.start_y).abs() >= CAPTURE_TOOLBAR_DRAG_THRESHOLD_PX {
            self.active = true;
        }
        if self.active {
            self.drop_idx =
                compute_capture_toolbar_drop_index(self.src_idx, list_len, self.start_y, cur_y);
        }
        self.active != prev_active || self.drop_idx != prev_drop || (self.active && moved)
    }

    pub(super) fn finish(self, order: &[String]) -> Option<Vec<String>> {
        if !self.active {
            return None;
        }
        reorder_capture_toolbar_slice(order, self.src_idx, self.drop_idx)
    }
}

/// 纯函数：根据起始行索引与指针相对位移计算精确插入槽位 (`0..=len`)，与滚动容器偏移完全解耦零漂移
pub(super) fn compute_capture_toolbar_drop_index(
    src_idx: usize,
    len: usize,
    start_y: f32,
    cur_y: f32,
) -> usize {
    if len == 0 {
        return 0;
    }
    let rel_y = (src_idx as f32 + 0.5) * CAPTURE_TOOLBAR_ROW_H + (cur_y - start_y);
    let slot = (rel_y / CAPTURE_TOOLBAR_ROW_H).round() as isize;
    slot.clamp(0, len as isize) as usize
}

/// 纯函数：将 `src_idx` 移动到插入槽位 `drop_idx` (`0..=len`)；未实质改变顺序返回 `None`
pub(super) fn reorder_capture_toolbar_slice(
    order: &[String],
    src_idx: usize,
    drop_idx: usize,
) -> Option<Vec<String>> {
    let len = order.len();
    if src_idx >= len || drop_idx > len || drop_idx == src_idx || drop_idx == src_idx + 1 {
        return None;
    }
    let mut next = order.to_vec();
    let item = next.remove(src_idx);
    let insert_at = if drop_idx > src_idx {
        drop_idx - 1
    } else {
        drop_idx
    };
    next.insert(insert_at, item);
    Some(next)
}

/// 固定选区 4 档快速居中尺寸预设
const REGION_QUICK_PRESETS: &[(&str, i64, i64)] = &[
    ("1280×720", 1280, 720),
    ("1920×1080", 1920, 1080),
    ("1080×1080", 1080, 1080),
    ("800×600", 800, 600),
];

/// 贴图分组 12 色官方调色盘预设（对齐 ui/src/tray/trayRegistry.ts）
const PIN_GROUP_PRESET_COLORS: &[(&str, &str, u32)] = &[
    ("#0EA5E9", "天青蓝", 0x0EA5E9),
    ("#10B981", "翡翠绿", 0x10B981),
    ("#F59E0B", "琥珀黄", 0xF59E0B),
    ("#EC4899", "玫瑰粉", 0xEC4899),
    ("#8B5CF6", "极光紫", 0x8B5CF6),
    ("#06B6D4", "冰川青", 0x06B6D4),
    ("#F97316", "珊瑚橙", 0xF97316),
    ("#84CC16", "青柠绿", 0x84CC16),
    ("#6366F1", "靛青蓝", 0x6366F1),
    ("#EF4444", "绯红", 0xEF4444),
    ("#14B8A6", "青瓷绿", 0x14B8A6),
    ("#D946EF", "品红紫", 0xD946EF),
];

/// 录屏音频增益 8 档预设 (0% ..= 200%, 步进 25%)
const AUDIO_VOLUME_STEPS: &[i64] = &[0, 25, 50, 75, 100, 125, 150, 200];

/// 历史剪贴板常见密码管理器一键补全预设（仅展示尚未加入名单的条目）
const CLIPBOARD_PASSWORD_MANAGER_PRESETS: &[&str] = &[
    "KeePass.exe",
    "1Password.exe",
    "Bitwarden.exe",
    "Enpass.exe",
    "LastPass.exe",
];

/// 演播室运镜 3 档联动预设（对齐 CapturePage.tsx:1840-1874）
#[derive(Clone, Copy)]
struct StudioZoomPreset {
    id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    factor: f64,
    pacing: f64,
    sensitivity: f64,
    spotlight_dim: f64,
    lock_hold: bool,
}

const STUDIO_ZOOM_PRESETS: &[StudioZoomPreset] = &[
    StudioZoomPreset {
        id: "gentle",
        title: "轻柔舒缓 (Gentle)",
        subtitle: "1.32x 轻推进 · 柔和聚光暗角 · 稳态锁镜",
        factor: 1.32,
        pacing: 0.32,
        sensitivity: 0.32,
        spotlight_dim: 0.18,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "balanced",
        title: "均衡自然 (Balanced)",
        subtitle: "1.60x 标准推进 · 轻量聚光 · 日常讲解推荐",
        factor: 1.60,
        pacing: 0.55,
        sensitivity: 0.60,
        spotlight_dim: 0.10,
        lock_hold: true,
    },
    StudioZoomPreset {
        id: "dynamic",
        title: "动感聚焦 (Dynamic)",
        subtitle: "1.95x 强放大 · 灵敏跟随 · 全画幅高亮",
        factor: 1.95,
        pacing: 0.82,
        sensitivity: 0.88,
        spotlight_dim: 0.0,
        lock_hold: false,
    },
];

/// 截图与演播室视频水印 6 枚动态变量令牌
const WATERMARK_TOKENS: &[(&str, &str)] = &[
    ("{user}", "用户名"),
    ("{host}", "主机名"),
    ("{ip}", "本机 IP"),
    ("{date}", "日期"),
    ("{time}", "时间"),
    ("\\n", "换行"),
];

/// Bilibili Index-Translate 免费 AI 翻译默认地址与 3 档模型
const INDEX_TRANSLATE_BASE_URL: &str = "https://index-translate.bilibili.com/v1";

const INDEX_TRANSLATE_MODELS: &[(&str, &str, &str)] = &[
    ("Index-Translate-2B", "极速 2B", "毫秒低延迟，适合高频划词速查"),
    ("Index-Translate-9B", "均衡 9B (推荐)", "速度与译文自然度最佳平衡"),
    ("Index-Translate-35B-A3B", "旗舰 35B-A3B", "长句语境与技术术语更精准"),
];

/// BYOK 6 大一键预设（含原生 Anthropic Claude）
#[derive(Clone, Copy)]
struct TranslateByokPreset {
    id: &'static str,
    label_zh: &'static str,
    label_en: &'static str,
    kind: &'static str, // "openai" | "deepl" | "claude"
    base_url: &'static str,
    model: &'static str,
}

const DEFAULT_CLAUDE_BASE_URL: &str = "https://api.anthropic.com/v1";
const DEFAULT_CLAUDE_MODEL: &str = "claude-3-5-haiku-latest";

const CLAUDE_MODEL_PRESETS: &[(&str, &str, &str)] = &[
    ("claude-3-5-haiku-latest", "Claude 3.5 Haiku（极速）", "Claude 3.5 Haiku (Fast)"),
    ("claude-sonnet-4-20250514", "Claude Sonnet 4（旗舰）", "Claude Sonnet 4 (Flagship)"),
];

const TRANSLATE_PROMPT_PRESETS: &[(&str, &str, &str)] = &[
    ("accurate", "精准忠实", "Accurate"),
    ("academic", "学术论文", "Academic"),
    ("natural", "自然口语", "Natural"),
    ("code", "代码技术", "Code & Tech"),
    ("polish", "润色改写", "Polish"),
    ("custom", "自定义", "Custom"),
];

const TRANSLATE_BYOK_PRESETS: &[TranslateByokPreset] = &[
    TranslateByokPreset {
        id: "openai",
        label_zh: "OpenAI",
        label_en: "OpenAI",
        kind: "openai",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4o-mini",
    },
    TranslateByokPreset {
        id: "claude",
        label_zh: "Claude",
        label_en: "Claude",
        kind: "claude",
        base_url: DEFAULT_CLAUDE_BASE_URL,
        model: DEFAULT_CLAUDE_MODEL,
    },
    TranslateByokPreset {
        id: "deepseek",
        label_zh: "DeepSeek",
        label_en: "DeepSeek",
        kind: "openai",
        base_url: "https://api.deepseek.com/v1",
        model: "deepseek-chat",
    },
    TranslateByokPreset {
        id: "gemini",
        label_zh: "Gemini",
        label_en: "Gemini",
        kind: "openai",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-2.5-flash",
    },
    TranslateByokPreset {
        id: "deepl",
        label_zh: "DeepL",
        label_en: "DeepL",
        kind: "deepl",
        base_url: "",
        model: "",
    },
    TranslateByokPreset {
        id: "ollama",
        label_zh: "Ollama 本地",
        label_en: "Ollama Local",
        kind: "openai",
        base_url: "http://127.0.0.1:11434/v1",
        model: "qwen2.5:7b",
    },
];

/// DeepOCR 4 个额外小语种识别包元数据
struct ScriptPackMeta {
    id: &'static str,
    name: &'static str,
    desc: &'static str,
    est_bytes: u64,
}

const OCR_SCRIPT_PACK_CATALOG: &[ScriptPackMeta] = &[
    ScriptPackMeta {
        id: "korean",
        name: "韩语扩展包 (Korean)",
        desc: "韩文 Hangul 与韩英混排高精度离线识别",
        est_bytes: 13_485_000,
    },
    ScriptPackMeta {
        id: "cyrillic",
        name: "俄语 / 西里尔文 (Cyrillic)",
        desc: "覆盖俄语、乌克兰语、保加利亚语等西里尔字母",
        est_bytes: 8_075_000,
    },
    ScriptPackMeta {
        id: "arabic",
        name: "阿拉伯语 (Arabic)",
        desc: "覆盖阿拉伯语、波斯语等从右至左连写文字",
        est_bytes: 8_022_000,
    },
    ScriptPackMeta {
        id: "thai",
        name: "泰语 (Thai)",
        desc: "泰文无空格连写与多层音调符号精准切分",
        est_bytes: 7_917_000,
    },
];

/// 快捷短语 11 个内置受保护敏感进程（1:1 对齐 src/text_expander/TextExpanderTypes.h）
const DEFAULT_SENSITIVE_PROCESSES: &[&str] = &[
    "keepass.exe",
    "keepassxc.exe",
    "1password.exe",
    "bitwarden.exe",
    "enpass.exe",
    "lastpass.exe",
    "roboform.exe",
    "dashlane.exe",
    "mstsc.exe",
    "credentialuibroker.exe",
    "consent.exe",
];

/// Picasa 看图器真实快捷键速查表（100% 对齐 src/viewer/src/app.rs）
const PICASA_REAL_SHORTCUTS: &[(&str, &str)] = &[
    ("鼠标滚轮", "以光标为中心无级缩放"),
    ("双击 / 0 / 1", "适配窗口与 1:1 原始像素切换"),
    ("← / →", "切换同目录上 / 下一张图片"),
    ("F5", "启动 / 暂停幻灯片自动放映"),
    ("Q / E · Ctrl+Shift+R / Ctrl+R", "逆时针 / 顺时针旋转 90°"),
    ("Enter", "切换全屏浏览模式"),
    ("P", "一键贴图置顶到屏幕"),
    ("3", "切换 360° 全景漫游模式"),
    ("Esc", "极速退出看图器"),
];

// ═════════════════════════════════════════════════════════════════════════════
// 零依赖轻量工具函数：主屏分辨率、Base64 缩略图解码缓存、本地时间宏展开
// ═════════════════════════════════════════════════════════════════════════════

fn primary_screen_size() -> (i64, i64) {
    let w = unsafe { GetSystemMetrics(SM_CXSCREEN) } as i64;
    let h = unsafe { GetSystemMetrics(SM_CYSCREEN) } as i64;
    (if w >= 320 { w } else { 1920 }, if h >= 240 { h } else { 1080 })
}

fn centered_region_rect(w: i64, h: i64) -> (i64, i64, i64, i64) {
    let (pw, ph) = primary_screen_size();
    let safe_w = w.clamp(4, pw.max(400));
    let safe_h = h.clamp(4, ph.max(300));
    let x = ((pw - safe_w) / 2).max(0);
    let y = ((ph - safe_h) / 2).max(0);
    (x, y, safe_w, safe_h)
}

/// 零依赖标准 Base64 解码器（自动忽略空白与 data:image/...;base64, 头）
fn decode_base64_image_bytes(raw: &str) -> Option<(ImageFormat, Vec<u8>)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let payload = if let Some(idx) = trimmed.find("base64,") {
        &trimmed[idx + 7..]
    } else {
        trimmed
    };

    let mut out = Vec::with_capacity((payload.len() / 4) * 3);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;
    for b in payload.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.len() < 12 {
        return None;
    }
    let fmt = if out.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        ImageFormat::Png
    } else if out.starts_with(&[0xFF, 0xD8, 0xFF]) {
        ImageFormat::Jpeg
    } else if out.starts_with(b"RIFF") && &out[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else if out.starts_with(b"GIF8") {
        ImageFormat::Gif
    } else if out.starts_with(b"BM") {
        ImageFormat::Bmp
    } else {
        ImageFormat::Png
    };
    Some((fmt, out))
}

const HISTORY_THUMB_LRU_CAP: usize = 48;

#[derive(Default)]
struct HistoryThumbLru {
    entries: HashMap<String, Arc<Image>>,
    order: VecDeque<String>,
}

impl HistoryThumbLru {
    fn get(&mut self, key: &str) -> Option<Arc<Image>> {
        let hit = self.entries.get(key)?.clone();
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
        Some(hit)
    }

    fn insert(&mut self, key: String, img: Arc<Image>) {
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else {
            while self.entries.len() >= HISTORY_THUMB_LRU_CAP {
                let Some(evict) = self.order.pop_front() else {
                    break;
                };
                self.entries.remove(&evict);
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, img);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.order.clear();
        self.order.shrink_to_fit();
    }
}

fn history_thumbnail_cache() -> &'static Mutex<HistoryThumbLru> {
    static CACHE: OnceLock<Mutex<HistoryThumbLru>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HistoryThumbLru::default()))
}

/// 离开截图历史页或触发显式内存修剪时释放缩略图 LRU，防止历史 Base64 位图永久滞留堆内存
pub(super) fn clear_history_thumbnail_cache() {
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        guard.clear();
    }
}

fn decode_cached_thumbnail(cache_key: &str, raw_b64: &str) -> Option<Arc<Image>> {
    if raw_b64.trim().is_empty() {
        return None;
    }
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        if let Some(hit) = guard.get(cache_key) {
            return Some(hit);
        }
    }
    let (fmt, bytes) = decode_base64_image_bytes(raw_b64)?;
    let arc = Arc::new(Image::from_bytes(fmt, bytes));
    if let Ok(mut guard) = history_thumbnail_cache().lock() {
        guard.insert(cache_key.to_string(), arc.clone());
    }
    Some(arc)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

extern "system" {
    fn GetLocalTime(lp_system_time: *mut WinSystemTime);
}

fn local_now() -> WinSystemTime {
    let mut st = WinSystemTime::default();
    unsafe {
        GetLocalTime(&mut st);
    }
    st
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    (y + if m <= 2 { 1 } else { 0 }, m as u32, d as u32)
}

/// 将快捷短语正文展开为实时预览（返回 `(光标前文本, 是否含 {{cursor}}, 光标后文本)`）
fn expand_text_expander_preview(template: &str) -> (String, bool, String) {
    let st = local_now();
    let base_days = days_from_civil(st.year as i64, st.month as i64, st.day as i64);
    let date_std = format!("{:04}-{:02}-{:02}", st.year, st.month, st.day);
    let date_compact = format!("{:04}{:02}{:02}", st.year, st.month, st.day);
    let date_slash = format!("{:04}/{:02}/{:02}", st.year, st.month, st.day);
    let time_hm = format!("{:02}:{:02}", st.hour, st.minute);
    let time_hms = format!("{:02}:{:02}:{:02}", st.hour, st.minute, st.second);
    let datetime = format!("{date_std} {time_hm}");
    let weekday = match st.day_of_week {
        0 => i18n::tr_zh_str("星期日"),
        1 => i18n::tr_zh_str("星期一"),
        2 => i18n::tr_zh_str("星期二"),
        3 => i18n::tr_zh_str("星期三"),
        4 => i18n::tr_zh_str("星期四"),
        5 => i18n::tr_zh_str("星期五"),
        6 => i18n::tr_zh_str("星期六"),
        _ => i18n::tr_zh_str("星期一"),
    };
    let unix_ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "1797184943".into());
    let win_user = std::env::var("USERNAME").unwrap_or_else(|_| "User".into());

    let mut before = String::new();
    let mut after = String::new();
    let mut has_cursor = false;
    let bytes = template.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'{' && bytes[i + 1] == b'{' {
            if let Some(rel_end) = template[i + 2..].find("}}") {
                if rel_end <= 28 {
                    let token = &template[i + 2..i + 2 + rel_end];
                    let target = if has_cursor { &mut after } else { &mut before };
                    let mut consumed = true;
                    match token {
                        "date" => target.push_str(&date_std),
                        "date_compact" => target.push_str(&date_compact),
                        "date_slash" => target.push_str(&date_slash),
                        "time" => target.push_str(&time_hm),
                        "time_sec" => target.push_str(&time_hms),
                        "datetime" => target.push_str(&datetime),
                        "weekday" => target.push_str(&weekday),
                        "clipboard" => target.push_str(&i18n::tr_zh_str("[剪贴板文本]")),
                        "clipboard_trim" => target.push_str(&i18n::tr_zh_str("[去空格剪贴板]")),
                        "uuid" => target.push_str("550e8400-e29b-41d4-a716-446655440000"),
                        "timestamp" => target.push_str(&unix_ts),
                        "user" => target.push_str(&win_user),
                        "cursor" => {
                            if !has_cursor {
                                has_cursor = true;
                            }
                        }
                        other => {
                            if let Some(rest) = other
                                .strip_prefix("date")
                                .or_else(|| other.strip_prefix("DATE"))
                            {
                                let rest_trim = rest.trim();
                                if let Some(num_part) =
                                    rest_trim.strip_suffix('d').or_else(|| rest_trim.strip_suffix('D'))
                                {
                                    if (num_part.starts_with('+') || num_part.starts_with('-'))
                                        && num_part.len() >= 2
                                    {
                                        if let Ok(delta) = num_part.parse::<i64>() {
                                            if delta.abs() <= 36_500 {
                                                let (sy, sm, sd) = civil_from_days(base_days + delta);
                                                target.push_str(&format!("{sy:04}-{sm:02}-{sd:02}"));
                                            } else {
                                                consumed = false;
                                            }
                                        } else {
                                            consumed = false;
                                        }
                                    } else {
                                        consumed = false;
                                    }
                                } else {
                                    consumed = false;
                                }
                            } else {
                                consumed = false;
                            }
                        }
                    }
                    if consumed {
                        i = i + 2 + rel_end + 2;
                        continue;
                    }
                }
            }
        }
        let ch = template[i..].chars().next().unwrap_or(' ');
        if has_cursor {
            after.push(ch);
        } else {
            before.push(ch);
        }
        i += ch.len_utf8();
    }

    (before, has_cursor, after)
}

fn append_watermark_token(current: &str, token: &str) -> String {
    let cur = current.trim_end();
    if token == "\\n" {
        return if cur.is_empty() {
            "\\n".to_string()
        } else {
            format!("{cur}\\n")
        };
    }
    if cur.is_empty() {
        return token.to_string();
    }
    if cur.ends_with("\\n") || cur.ends_with('\n') {
        return format!("{cur}{token}");
    }
    if cur.ends_with("{date}") && token == "{time}" {
        return format!("{cur} {token}");
    }
    format!("{cur} · {token}")
}

fn is_bilibili_index_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u == "https://index-translate.bilibili.com"
        || u.starts_with("https://index-translate.bilibili.com/")
}

fn is_local_ollama_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("http://127.0.0.1")
        || u.starts_with("https://127.0.0.1")
        || u.starts_with("http://localhost")
        || u.starts_with("https://localhost")
        || u.starts_with("http://[::1]")
        || u.starts_with("https://[::1]")
}

fn format_monitor_device_label(device: &str) -> String {
    let trimmed = device.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let upper = trimmed.to_ascii_uppercase();
    if let Some(pos) = upper.rfind("DISPLAY") {
        let digits = &trimmed[pos + 7..];
        if !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return format!("Display {digits}");
        }
    }
    trimmed.trim_start_matches(r"\\.\").to_string()
}

fn format_download_speed(bytes_per_sec: u64) -> String {
    if bytes_per_sec <= 1024 {
        return String::new();
    }
    if bytes_per_sec >= 1024 * 1024 {
        format!("{:.1} MB/s", bytes_per_sec as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB/s", (bytes_per_sec as f64 / 1024.0).round() as u64)
    }
}

fn format_transferred_mb(downloaded: u64, total: u64) -> String {
    let dl_mb = downloaded as f64 / (1024.0 * 1024.0);
    if total > 0 && total >= downloaded {
        let total_mb = total as f64 / (1024.0 * 1024.0);
        format!("{dl_mb:.1} / {total_mb:.1} MB")
    } else {
        format!("{dl_mb:.1} MB")
    }
}

fn format_pack_mb(bytes: u64) -> String {
    let mb = (bytes as f64 / (1024.0 * 1024.0)).max(0.1);
    format!("{mb:.1} MB")
}

/// 识别音频设备是否为系统输出设备（兼容 systemAudio / isInput / direction 全字段）
fn is_system_audio_device(dev: &Value) -> bool {
    if let Some(sa) = dev.get("systemAudio").and_then(Value::as_bool) {
        return sa;
    }
    if let Some(is_in) = dev.get("isInput").and_then(Value::as_bool) {
        return !is_in;
    }
    if let Some(dir) = dev.get("direction").and_then(Value::as_str) {
        let d = dir.trim().to_ascii_lowercase();
        if matches!(d.as_str(), "input" | "capture" | "mic" | "microphone") {
            return false;
        }
        if matches!(d.as_str(), "output" | "render" | "loopback" | "system") {
            return true;
        }
    }
    false
}

fn normalize_te_mode(raw: Option<&Value>) -> &'static str {
    match raw {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("delimiter") => "delimiter",
        Some(Value::Number(n)) if n.as_i64() == Some(1) => "delimiter",
        _ => "immediate",
    }
}

fn file_basename(path: &str) -> String {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

/// 进程名规范化（剥除首尾引号与目录前缀并统一转小写，用于原生窗口拾取器去重写入）
fn normalize_exe_name(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_ascii_lowercase()
}

/// 兼容解析字符串数组或逗号/分号分隔文本（适配 `excludedProcesses` 等混合返回形态）
fn extract_string_list(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let norm = normalize_exe_name(s);
                    if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
                        out.push(norm);
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            for part in s.split([',', ';', '，', '；', '\n']) {
                let norm = normalize_exe_name(part);
                if !norm.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&norm)) {
                    out.push(norm);
                }
            }
        }
        _ => {}
    }
    out
}

/// 剪贴板排除进程名规范化（剥除首尾引号与路径前缀，保留可读品牌大小写，如 `KeePass.exe` / `1Password.exe`）
fn normalize_clipboard_exe_token(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s = &s[1..s.len() - 1];
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = &s[pos + 1..];
    }
    s.trim().to_string()
}

/// 判断两个剪贴板排除进程名是否等价（对齐 C++ `ClipboardManager::isExcludedProcessName`：忽略大小写及可选 `.exe` 后缀）
fn clipboard_exe_same(a: &str, b: &str) -> bool {
    let na = a.trim().to_ascii_lowercase();
    let nb = b.trim().to_ascii_lowercase();
    if na.is_empty() || nb.is_empty() {
        return false;
    }
    if na == nb {
        return true;
    }
    let stem_a = na.strip_suffix(".exe").unwrap_or(&na);
    let stem_b = nb.strip_suffix(".exe").unwrap_or(&nb);
    stem_a == stem_b
}

/// 拆分并保序去重剪贴板排除进程输入串（支持逗号/分号/换行批量录入）
fn parse_clipboard_excluded_input(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', ';', '，', '；', '\n', '\r']) {
        let tok = normalize_clipboard_exe_token(part);
        if !tok.is_empty() && !out.iter().any(|x: &String| clipboard_exe_same(x, &tok)) {
            out.push(tok);
        }
    }
    out
}

/// 兼容解析剪贴板 `excludedApps` 字段（同时支持后端默认逗号字符串与 JSON 字符串数组形态，保留品牌大小写）
fn parse_clipboard_excluded_apps(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for tok in parse_clipboard_excluded_input(s) {
                        if !out.iter().any(|x: &String| clipboard_exe_same(x, &tok)) {
                            out.push(tok);
                        }
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            out = parse_clipboard_excluded_input(s);
        }
        _ => {}
    }
    out
}

/// 将翻译后端返回的英文通道代码转换为清晰自然的中文说明，杜绝裸英文代码泄漏
fn friendly_translate_provider_label(raw: &str) -> String {
    let norm = raw.trim().to_ascii_lowercase();
    match norm.as_str() {
        "" => String::new(),
        "free_auto" | "free" => i18n::tr_zh_str("当前通道：免费聚合（自动兜底）"),
        "edge" | "free_edge" | "microsoft_edge" => i18n::tr_zh_str("当前通道：Microsoft Edge 免费源"),
        "google" | "free_google" => i18n::tr_zh_str("当前通道：Google 免费源"),
        "openai" | "openai_compatible" => i18n::tr_zh_str("当前通道：OpenAI 兼容接口"),
        "deepl" => i18n::tr_zh_str("当前通道：DeepL 专业接口"),
        "claude" | "anthropic" => i18n::t_or_str(
            "",
            "当前通道：Anthropic Claude 原生接口",
            "Channel: Native Anthropic Claude",
        ),
        "index_translate" | "bilibili" => i18n::tr_zh_str("当前通道：免费 AI 翻译 (Index-Translate)"),
        _ => i18n::tr_zh_fmt_str("当前通道：{{v1}}", &[("v1", &format!("{}", raw.trim()))]),
    }
}

/// 精工微晶代码胶囊（用于坐标、文件名、掩码密钥、进程名）
fn inline_code_pill(text: impl Into<String>, pal: GpuiPalette) -> Div {
    let raw = text.into();
    let display = if raw.is_ascii() {
        ltr_isolate(&raw)
    } else {
        SharedString::from(raw)
    };
    div()
        .px(px(6.5))
        .py(px(1.5))
        .flex_shrink_0()
        .rounded(px(R_CHIP))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.border_hairline)
        .text_size(px(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_secondary)
        .child(display)
}

// ═════════════════════════════════════════════════════════════════════════════
// SettingsAppView — 媒体与文本 7 页工作台方法集
// ═════════════════════════════════════════════════════════════════════════════

impl SettingsAppView {
    /// 惰性创建密文输入框（支持 API Key 掩码与眼睛切换）
    fn get_or_create_secret_input(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(key) {
            return existing.clone();
        }
        let ph = SharedString::from(placeholder.to_string());
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph).masked(true));
        self.text_inputs.insert(key.to_string(), input.clone());
        input
    }

    /// 通用异步 RPC 并在主线程安全执行带 Window 的回调（不触碰 settings_view.rs 结构体）
    fn call_rpc_media_cb<F>(
        &mut self,
        rpc_method: &'static str,
        payload: Value,
        max_wait_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_done: F,
    ) where
        F: FnOnce(&mut Self, Value, &mut Window, &mut Context<Self>) + 'static,
    {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::tr_zh_str("当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作"),
                true,
            ));
            cx.notify();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel::<Value>();
        call_rpc("settings", rpc_method, payload, move |val| {
            let _ = tx.send(val);
        });

        let win_handle = window.window_handle();
        let timeout = Duration::from_millis(max_wait_ms.max(1000));
        cx.spawn(async move |this, cx| {
            let received = cx
                .background_executor()
                .spawn(async move { rx.recv_timeout(timeout).ok() })
                .await;
            let Some(val) = received else {
                return;
            };
            let Some(entity) = this.upgrade() else {
                return;
            };
            let _ = cx.update(|app| {
                let _ = win_handle.update(app, |_, window, app| {
                    entity.update(app, |view, cx| {
                        on_done(view, val, window, cx);
                        cx.notify();
                    });
                });
            });
        })
        .detach();
    }

    /// 判断指定离线模型包的直链/导入抽屉是否应展开（用户显式切换优先，否则下载报错时自动默认展开）
    fn is_offline_manifest_open(&self, pack_id: &str, auto_expand_on_error: bool) -> bool {
        match self
            .ui_strings
            .get(&format!("offline_manifest_open:{pack_id}"))
            .map(String::as_str)
        {
            Some("open") => true,
            Some("closed") => false,
            _ => auto_expand_on_error,
        }
    }

    fn toggle_offline_manifest_open(
        &mut self,
        pack_id: &str,
        currently_open: bool,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings.insert(
            format!("offline_manifest_open:{pack_id}"),
            if currently_open { "closed" } else { "open" }.to_string(),
        );
        cx.notify();
    }

    /// 构造并绑定离线模型手动下载直链 + 本地导入校验热重载面板（复用 ui_primitives 统一原语）
    fn render_offline_pack_drawer(
        &self,
        id_prefix: &str,
        is_ai_inpaint: bool,
        pack: &OfflineModelPackSpec,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let weak_copy = cx.entity().downgrade();
        let weak_open_url = cx.entity().downgrade();
        let weak_copy_all = cx.entity().downgrade();
        let weak_import_files = cx.entity().downgrade();
        let weak_import_folder = cx.entity().downgrade();
        let weak_rescan = cx.entity().downgrade();
        let weak_open_dir = cx.entity().downgrade();

        let actions = OfflineModelPanelActions {
            on_copy_url: Rc::new(move |url, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                let _ = weak_copy.update(cx, |this, cx| {
                    this.toast_text = Some((i18n::tr_zh_str("已复制离线镜像直链至剪贴板"), false));
                    cx.notify();
                });
            }),
            on_open_url: Rc::new(move |url, _window, cx| {
                let _ = weak_open_url.update(cx, |this, cx| {
                    this.invoke_host_action(
                        "system.openUrl",
                        json!({ "url": url }),
                        i18n::tr_zh_str("已在默认浏览器打开模型直链"),
                        cx,
                    );
                });
            }),
            on_copy_all_urls: Rc::new(move |text, _window, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                let _ = weak_copy_all.update(cx, |this, cx| {
                    this.toast_text = Some((i18n::tr_zh_str("已复制该模型包全部镜像直链至剪贴板"), false));
                    cx.notify();
                });
            }),
            on_import_files: Rc::new(move |window, cx| {
                let _ = weak_import_files.update(cx, |this, cx| {
                    this.run_offline_model_import(is_ai_inpaint, false, window, cx);
                });
            }),
            on_import_folder: Rc::new(move |window, cx| {
                let _ = weak_import_folder.update(cx, |this, cx| {
                    this.run_offline_model_import(is_ai_inpaint, true, window, cx);
                });
            }),
            on_rescan: Rc::new(move |window, cx| {
                let _ = weak_rescan.update(cx, |this, cx| {
                    this.run_offline_model_rescan(is_ai_inpaint, window, cx);
                });
            }),
            on_open_dir: Rc::new(move |dir, _window, cx| {
                let _ = weak_open_dir.update(cx, |this, cx| {
                    this.invoke_host_action(
                        "system.openFolder",
                        json!({ "path": dir }),
                        i18n::tr_zh_str("已打开离线模型存储目录"),
                        cx,
                    );
                });
            }),
        };

        offline_model_manifest_panel(id_prefix, pack, is_narrow, pal, actions)
    }

    fn run_offline_model_import(
        &mut self,
        is_ai_inpaint: bool,
        pick_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = if is_ai_inpaint {
            "capture.importAiInpaintModel"
        } else {
            "ocr.importOfflinePack"
        };
        let payload = if pick_folder {
            json!({ "pickFolder": true })
        } else {
            json!({})
        };
        self.call_rpc_media_cb(method, payload, 300_000, window, cx, move |view, resp, _, cx| {
            let cancelled = resp
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if let Some(st) = resp
                .get("modelStatus")
                .or_else(|| resp.get("status"))
                .cloned()
            {
                if is_ai_inpaint {
                    view.inpaint_status = st;
                } else if let Some(obj) = view.ocr_status.as_object_mut() {
                    obj.insert("modelStatus".into(), st);
                } else {
                    view.ocr_status = json!({ "modelStatus": st });
                }
            }
            if cancelled {
                return;
            }
            let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
            if ok {
                let summary = resp
                    .get("summary")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let count = resp
                    .get("importedCount")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let msg = if is_ai_inpaint {
                    i18n::tr_zh_str("已校验并导入 MI-GAN AI 局部修补模型，热重载已就绪")
                } else if !summary.is_empty() {
                    i18n::tr_zh_fmt_str("离线模型导入成功：{{summary}}", &[("summary", &format!("{}", summary))])
                } else if count > 0 {
                    i18n::tr_zh_fmt_str("已校验并导入 {{count}} 个离线 OCR 模型文件并热重载就绪", &[("count", &format!("{}", count))])
                } else {
                    i18n::tr_zh_str("已校验并导入离线 OCR 模型包并热重载就绪")
                };
                view.toast_text = Some((msg, false));
                if is_ai_inpaint {
                    view.fetch_rpc_into("_inpaint_status", "capture.getAiInpaintStatus", json!({}), cx);
                } else {
                    view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                }
            } else {
                let err = resp
                    .get("error")
                    .and_then(Value::as_str)
                    .map(friendly_backend_error)
                    .unwrap_or_else(|| i18n::tr_zh_str("未找到有效的模型文件，请确认所选 .onnx 或 .zip 完整无损坏"));
                view.toast_text = Some((err, true));
            }
        });
    }

    fn run_offline_model_rescan(
        &mut self,
        is_ai_inpaint: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let method = if is_ai_inpaint {
            "capture.rescanAiInpaintModel"
        } else {
            "ocr.rescanModels"
        };
        self.call_rpc_media_cb(method, json!({}), 15_000, window, cx, move |view, resp, _, cx| {
            if let Some(st) = resp
                .get("modelStatus")
                .or_else(|| resp.get("status"))
                .cloned()
            {
                if is_ai_inpaint {
                    view.inpaint_status = st;
                } else if let Some(obj) = view.ocr_status.as_object_mut() {
                    obj.insert("modelStatus".into(), st);
                } else {
                    view.ocr_status = json!({ "modelStatus": st });
                }
            }
            if is_ai_inpaint {
                view.fetch_rpc_into("_inpaint_status", "capture.getAiInpaintStatus", json!({}), cx);
                view.toast_text = Some((i18n::tr_zh_str("已重新扫描 AI 修补模型目录并刷新就绪状态"), false));
            } else {
                view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                view.toast_text = Some((i18n::tr_zh_str("已重新扫描离线 OCR 模型目录并刷新就绪状态"), false));
            }
        });
    }

    /// #250 OCR GPU 自愈状态条：处于安全 CPU 保护模式时展示冷却倒计时与一键恢复 GPU 按钮
    fn render_ocr_safe_cpu_banner(
        &self,
        id_suffix: &str,
        ms: &Value,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let safe_cpu = ms
            .get("safeCpuMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !safe_cpu {
            return None;
        }
        let cooldown_sec = ms
            .get("safeCpuCooldownRemainingSec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let cooldown_txt = format_safe_cpu_cooldown_text(cooldown_sec);
        Some(
            notice_banner(
                "cpu",
                pal.warning,
                i18n::tr_zh_fmt_str("当前因推理超时/驱动保护处于安全 CPU 模式（{{cooldown_txt}}）", &[("cooldown_txt", &format!("{}", cooldown_txt))]),
                i18n::tr_zh_str("OCR 已自动切至稳态 CPU 推理保障识字不断流；排除显卡驱动或显存紧张问题后，可随时手动提前恢复 GPU 加速。"),
                pal,
            )
            .items_center()
            .child(
                std_button(
                    SharedString::from(format!("ocr-reset-safe-cpu-{id_suffix}")),
                    i18n::tr_zh_str("立即恢复 GPU 加速"),
                    BTN_H_COMPACT,
                )
                .primary()
                .flex_shrink_0()
                .icon(t3k_btn_icon("zap"))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.call_rpc_media_cb(
                        "ocr.resetSafeCpuMode",
                        json!({}),
                        8000,
                        window,
                        cx,
                        |view, resp, _, cx| {
                            if let Some(st) = resp
                                .get("modelStatus")
                                .or_else(|| resp.get("status"))
                                .cloned()
                            {
                                if let Some(obj) = view.ocr_status.as_object_mut() {
                                    obj.insert("modelStatus".into(), st);
                                } else {
                                    view.ocr_status = json!({ "modelStatus": st });
                                }
                            }
                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                            view.toast_text = Some((
                                i18n::tr_zh_str("已解除安全 CPU 保护模式，下次识字将重新启用 GPU 加速"),
                                false,
                            ));
                        },
                    );
                })),
            ),
        )
    }

    /// 380ms 轻量 OCR 模型下载进度轮询（仅在下载期间存活，结束或取消即刻退出）
    fn ensure_ocr_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() || self.ui_flags.get("poll_ocr_active").copied().unwrap_or(false) {
            return;
        }
        self.ui_flags.insert("poll_ocr_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc("settings", "ocr.getModelStatus", json!({}), move |v| {
                    if let Ok(mut g) = slot_w.lock() {
                        *g = Some(v);
                    }
                });
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next_ms) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let was_server = view
                            .ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.ocr_status)
                            .get("downloadingServer")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let was_script = view
                            .ocr_status
                            .get("modelStatus")
                            .unwrap_or(&view.ocr_status)
                            .get("downloadingScriptPack")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();

                        let downloading = next_ms
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        if let Some(obj) = view.ocr_status.as_object_mut() {
                            obj.insert("modelStatus".into(), next_ms.clone());
                        } else {
                            view.ocr_status = json!({ "modelStatus": next_ms.clone() });
                        }

                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_ocr_active".into(), false);
                            let err = next_ms
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            } else if !was_script.is_empty() {
                                view.toast_text = Some((i18n::tr_zh_str("小语种识别扩展包下载完成并已生效"), false));
                            } else if was_server
                                && next_ms
                                    .get("serverInstalled")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                            {
                                view.toast_text = Some((i18n::tr_zh_str("PP-OCRv6 Server 精修模型下载完成"), false));
                            } else if next_ms
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false)
                            {
                                view.toast_text = Some((i18n::tr_zh_str("PP-OCRv6 离线识别模型下载完成并已就绪"), false));
                            }
                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_ocr_active".into(), false);
            });
        })
        .detach();
    }

    /// 380ms 轻量 AI 局部修补模型下载进度轮询
    fn ensure_inpaint_model_poll_running(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected()
            || self
                .ui_flags
                .get("poll_inpaint_active")
                .copied()
                .unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert("poll_inpaint_active".into(), true);
        cx.spawn(async move |this, cx| {
            let mut saw_downloading = false;
            for tick in 0..2400u32 {
                cx.background_executor()
                    .timer(Duration::from_millis(380))
                    .await;
                let slot: Arc<Mutex<Option<Value>>> = Arc::new(Mutex::new(None));
                let slot_w = slot.clone();
                call_rpc(
                    "settings",
                    "capture.getInpaintModelStatus",
                    json!({}),
                    move |v| {
                        if let Ok(mut g) = slot_w.lock() {
                            *g = Some(v);
                        }
                    },
                );
                let mut resp = None;
                for _ in 0..25 {
                    cx.background_executor()
                        .timer(Duration::from_millis(30))
                        .await;
                    if let Some(v) = slot.lock().ok().and_then(|mut g| g.take()) {
                        resp = Some(v);
                        break;
                    }
                }
                let Some(next) = resp else {
                    if this.upgrade().is_none() {
                        break;
                    }
                    continue;
                };
                let mut should_stop = false;
                let alive = this
                    .update(cx, |view, cx| {
                        let downloading = next
                            .get("downloading")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if downloading {
                            saw_downloading = true;
                        }
                        view.inpaint_status = next.clone();
                        if !downloading && (saw_downloading || tick >= 2) {
                            should_stop = true;
                            view.ui_flags.insert("poll_inpaint_active".into(), false);
                            let installed = next
                                .get("installed")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let err = next.get("error").and_then(Value::as_str).unwrap_or("");
                            if installed {
                                view.toast_text =
                                    Some((i18n::tr_zh_str("AI 局部修补模型 (migan_pipeline_v2.onnx) 已下载就绪"), false));
                            } else if !err.is_empty() {
                                view.toast_text = Some((friendly_backend_error(err), true));
                            }
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive || should_stop {
                    break;
                }
            }
            let _ = this.update(cx, |view, _| {
                view.ui_flags.insert("poll_inpaint_active".into(), false);
            });
        })
        .detach();
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单工作台 (todo) — 本地独立数据库 + 快速录入 + Microsoft To Do 双通道导入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_todo_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (my_day, important, planned, completed) = self.todo_counts;

        v_flex()
            .gap(px(14.0))
            .child(
                gradient_hero_card(pal).child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.5))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("Tools3000 原生待办清单 (To Do)")),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("本地独立数据库、秒启零丢数据，支持固定到 Windows 任务栏与多清单高效管理")),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .child(
                                    std_button("todo-refresh-local", i18n::tr_zh_str("刷新统计"), BTN_H_STANDARD)
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_todo_local_state();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button(
                                        "todo-open-standalone",
                                        i18n::tr_zh_str("打开独立待办窗口"),
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: None,
                                            task_id: None,
                                        });
                                    }),
                                ),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .children(
                        [
                            (i18n::tr_zh_str("我的一天"), my_day, LIST_MY_DAY, "sun", true),
                            (i18n::tr_zh_str("重要任务"), important, LIST_IMPORTANT, "star", false),
                            (i18n::tr_zh_str("已计划日程"), planned, LIST_PLANNED, "calendar", false),
                            (i18n::tr_zh_str("已完成归档"), completed, LIST_COMPLETED, "square-check", false),
                        ]
                        .into_iter()
                        .map(|(lbl, count, view_id, ic, accent)| {
                            let target_view = view_id.to_string();
                            v_flex()
                                .id(SharedString::from(format!("todo-stat-{view_id}")))
                                .flex_1()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                .cursor_pointer()
                                .gap(px(6.0))
                                .on_click(move |_, _, _| {
                                    push_host_command(HostUiCommand::ShowTodo {
                                        view: Some(target_view.clone()),
                                        task_id: None,
                                    });
                                })
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(lucide_svg(ic, 14.5).text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }))
                                        .child(
                                            lucide_svg("arrow-up-right", 13.0)
                                                .text_color(pal.text_muted),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_DISPLAY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(count.to_string()),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(lbl),
                                )
                        }),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::tr_zh_str("快速录入待办至「我的一天」")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::TodoQuickAdd)).cleanable(true)),
                            )
                            .child(
                                std_button("todo-quick-add-btn", i18n::tr_zh_str("添加"), BTN_H_STANDARD)
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this
                                            .lazy_input(super::LazyInputSlot::TodoQuickAdd)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if raw.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请输入待办事项标题后再点击添加"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.quick_add_todo_task(&raw, cx);
                                        this.lazy_input(super::LazyInputSlot::TodoQuickAdd)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    })),
                            ),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("从 Microsoft To Do 一键无损导入")),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("支持直接读取本机 Microsoft To Do 客户端数据，或导入 JSON / Outlook CSV / Markdown 文件（自动去重、不重复覆盖）")),
                                    ),
                            )
                            .child(
                                std_button(
                                    "todo-browse-import",
                                    if self.todo_importing {
                                        i18n::tr_zh_str("正在选择文件...")
                                    } else {
                                        i18n::tr_zh_str("选择文件导入")
                                    },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .flex_shrink_0()
                                .disabled(self.todo_importing)
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_and_import_todo_file(cx);
                                })),
                            ),
                    )
                    .child(if self.todo_detected_ms_dbs.is_empty() {
                        div()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("未在当前系统检测到本地 Microsoft To Do 客户端数据，您仍可通过右上角按钮手动选择导出的 JSON / CSV / Markdown 或本地备份文件完成迁移。"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .child(
                                div()
                                    .py(px(7.0))
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("已自动探测到 {{count}} 个本机 Microsoft To Do 客户端数据文件", &[("count", &format!("{}", self.todo_detected_ms_dbs.len()))])),
                            )
                            .children(self.todo_detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                                let db_path_label = format!(
                                    "{} · {}",
                                    format_bytes_human(db.size_bytes),
                                    db.path.display()
                                );
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(1.5))
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("todo-ms-acc-{idx}")),
                                                    db.account_hint.clone(),
                                                    12.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_primary,
                                                )
                                                .w_full(),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("todo-ms-path-{idx}")),
                                                    db_path_label,
                                                    11.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("todo-imp-ms-{idx}")),
                                            i18n::tr_zh_str("一键导入"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.import_ms_todo_local_db(idx, cx);
                                        })),
                                    )
                            }))
                            .into_any_element()
                    })
                    .when_some(self.todo_last_import_summary.clone(), |col, msg| {
                        col.child(
                            h_dir()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("square-check", 14.0).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(msg),
                                ),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 2. 截图与录屏工作台 (capture) — 4 子页签全真补齐
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_capture_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "screenshot" => v_flex()
                .w_full()
                .min_w_0()
                .gap(px(12.0))
                .child(self.render_capture_screenshot_quickbar(pal, window, cx))
                .child(self.render_capture_toolbar_customizer(pal, window, cx))
                .into_any_element(),
            "pin_region" => self
                .render_capture_pin_region_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "recording" => self
                .render_capture_recording_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "studio" => self
                .render_capture_studio_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    // ── 截图工具栏可视化所见即所得定制工作台（排序 / 显隐 / 3 预设 / 实时微预览）──

    fn apply_capture_toolbar_config(
        &mut self,
        next_order: Vec<String>,
        next_hidden: Vec<String>,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        let norm_order = normalize_capture_toolbar_order(&next_order);
        let norm_hidden = normalize_capture_toolbar_hidden(&next_hidden);
        let payload = json!({
            "toolbarOrder": norm_order,
            "toolbarHidden": norm_hidden,
        });
        let dom = self
            .domains
            .entry("capture".to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "toolbarOrder", json!(norm_order));
        write_dotted_value(dom, "toolbarHidden", json!(norm_hidden));
        self.invoke_host_action_and_refresh("capture.updateSettings", payload, toast, "capture", cx);
    }

    fn apply_capture_toolbar_preset(&mut self, preset_id: &str, cx: &mut Context<Self>) {
        let Some(preset) = CAPTURE_TOOLBAR_PRESETS.iter().find(|p| p.id == preset_id) else {
            return;
        };
        let next_order = default_capture_toolbar_order();
        let next_hidden: Vec<String> = preset.hidden.iter().map(|s| (*s).to_string()).collect();
        let pname = preset.localized_label();
        let toast = i18n::tf_str(
            "capture.toolbarCustomizer.toastPresetApplied",
            &[("preset", pname.as_str())],
        );
        self.apply_capture_toolbar_config(next_order, next_hidden, toast, cx);
    }

    fn reset_capture_toolbar_defaults(&mut self, cx: &mut Context<Self>) {
        let toast = i18n::t_or_str(
            "capture.toolbarCustomizer.toastReset",
            "已将截图工具栏恢复为默认顺序与全量显示",
            "Reset capture toolbar to default order and visibility",
        );
        self.apply_capture_toolbar_config(default_capture_toolbar_order(), Vec::new(), toast, cx);
    }

    fn toggle_capture_toolbar_item_visible(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let Some(spec) = find_capture_toolbar_item(item_id) else {
            return;
        };
        let (order, mut hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let was_hidden = hidden.iter().any(|x| x == item_id);
        if was_hidden {
            hidden.retain(|x| x != item_id);
        } else {
            hidden.push(item_id.to_string());
        }
        let label = spec.localized_label();
        let toast = if was_hidden {
            i18n::tf_str(
                "capture.toolbarCustomizer.toastShown",
                &[("label", label.as_str())],
            )
        } else {
            i18n::tf_str(
                "capture.toolbarCustomizer.toastHidden",
                &[("label", label.as_str())],
            )
        };
        self.apply_capture_toolbar_config(order, hidden, toast, cx);
    }

    fn move_capture_toolbar_item(&mut self, item_id: &str, delta: isize, cx: &mut Context<Self>) {
        let Some(spec) = find_capture_toolbar_item(item_id) else {
            return;
        };
        let (mut order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let Some(idx) = order.iter().position(|x| x == item_id) else {
            return;
        };
        let target = (idx as isize + delta).clamp(0, (order.len().saturating_sub(1)) as isize) as usize;
        if target == idx {
            return;
        }
        let item = order.remove(idx);
        order.insert(target, item);
        let label = spec.localized_label();
        let rank_s = (target + 1).to_string();
        let toast = i18n::tf_str(
            "capture.toolbarCustomizer.toastReordered",
            &[("label", label.as_str()), ("rank", rank_s.as_str())],
        );
        self.apply_capture_toolbar_config(order, hidden, toast, cx);
    }

    fn begin_capture_toolbar_drag(
        &mut self,
        item_id: String,
        src_idx: usize,
        cur_x: f32,
        cur_y: f32,
        cx: &mut Context<Self>,
    ) {
        self.capture_toolbar_drag = Some(CaptureToolbarDrag::start(item_id, src_idx, cur_x, cur_y));
        cx.notify();
    }

    pub(super) fn handle_capture_toolbar_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.capture_toolbar_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_capture_toolbar_drag(cx);
            return;
        }
        let Some(mut drag) = self.capture_toolbar_drag.clone() else {
            return;
        };
        let cur_x = f32::from(ev.position.x);
        let cur_y = f32::from(ev.position.y);
        let (order, _) = extract_capture_toolbar_config(self.domains.get("capture"));
        let changed = drag.update_pointer(cur_x, cur_y, order.len());
        self.capture_toolbar_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn finish_capture_toolbar_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.capture_toolbar_drag.take() else {
            return;
        };
        let item_id = drag.item_id.clone();
        let (order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        if let Some(next_order) = drag.finish(&order) {
            let final_rank = next_order
                .iter()
                .position(|x| x == &item_id)
                .map(|i| i + 1)
                .unwrap_or(1);
            let label = find_capture_toolbar_item(&item_id)
                .map(|s| s.localized_label())
                .unwrap_or(item_id);
            let rank_s = final_rank.to_string();
            let toast = i18n::tf_str(
                "capture.toolbarCustomizer.toastReordered",
                &[("label", label.as_str()), ("rank", rank_s.as_str())],
            );
            self.apply_capture_toolbar_config(next_order, hidden, toast, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn cancel_capture_toolbar_drag(&mut self, cx: &mut Context<Self>) {
        if self.capture_toolbar_drag.take().is_some() {
            cx.notify();
        }
    }

    /// 渲染截图工具栏拖拽排序时的全窗透明指针接管层与微晶跟随幽灵预览行
    pub(super) fn render_capture_toolbar_drag_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(drag) = self.capture_toolbar_drag.as_ref() else {
            return div().into_any_element();
        };
        let is_active = drag.active;
        let ghost = is_active.then(|| {
            let spec = find_capture_toolbar_item(&drag.item_id).unwrap_or(&CAPTURE_TOOLBAR_ITEMS[0]);
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(360.0);
            let vp_h = f32::from(vp.height).max(240.0);
            let ghost_w = 292.0_f32;
            let ghost_h = 36.0_f32;
            let gx = (drag.cur_x - 42.0).clamp(8.0, (vp_w - ghost_w - 8.0).max(8.0));
            let gy = (drag.cur_y - ghost_h * 0.5).clamp(8.0, (vp_h - ghost_h - 8.0).max(8.0));
            let display_rank = if drag.drop_idx > drag.src_idx {
                drag.drop_idx
            } else {
                drag.drop_idx + 1
            };

            h_dir()
                .absolute()
                .left(px(gx))
                .top(px(gy))
                .w(px(ghost_w))
                .h(px(ghost_h))
                .px(px(10.0))
                .gap(px(8.0))
                .rounded(px(R_CONTROL + 2.0))
                .items_center()
                .bg(pal.overlay_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .child(lucide_svg("grip-vertical", 13.0).text_color(pal.accent_text))
                .child(
                    div()
                        .size(px(20.0))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(cached_mono_font_family())
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .child(ltr_isolate(&format!("{display_rank}"))),
                )
                .child(lucide_svg(spec.icon, 14.0).text_color(pal.accent_text))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(px(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(spec.localized_label()),
                )
                .child(micro_tag(spec.group.localized_label().to_string(), false, pal))
        });

        div()
            .id("cap-tb-drag-scrim")
            .absolute()
            .inset_0()
            .when(is_active, |d| d.cursor_grabbing())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_capture_toolbar_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_capture_toolbar_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_capture_toolbar_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_capture_toolbar_drag(cx);
                }),
            )
            .when_some(ghost, |root, card| root.child(card))
            .into_any_element()
    }

    /// 截图工具栏「可视化所见即所得定制工作台」卡片（实时仿真悬浮微预览 + 3 预设 + 原生指针拖拽排序与显隐开关）
    fn render_capture_toolbar_customizer(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (order, hidden) = extract_capture_toolbar_config(self.domains.get("capture"));
        let hidden_set: HashSet<&str> = hidden.iter().map(String::as_str).collect();
        let total_count = order.len();
        let visible_specs: Vec<&'static CaptureToolbarItemSpec> = order
            .iter()
            .filter(|id| !hidden_set.contains(id.as_str()))
            .filter_map(|id| find_capture_toolbar_item(id))
            .collect();
        let visible_count = visible_specs.len();
        let active_preset = active_capture_toolbar_preset(&order, &hidden);
        let is_default = active_preset == Some("full");
        let expanded = self.capture_toolbar_customizer_open;

        let vis_s = visible_count.to_string();
        let tot_s = total_count.to_string();
        let visible_badge_txt = i18n::tf_str(
            "capture.toolbarCustomizer.visibleSummary",
            &[("visible", vis_s.as_str()), ("total", tot_s.as_str())],
        );
        let toggle_btn_label = if expanded {
            i18n::t_or_str(
                "capture.toolbarCustomizer.collapseBtn",
                "收起自定义列表",
                "Collapse Customizer",
            )
        } else {
            i18n::tf_str(
                "capture.toolbarCustomizer.expandBtn",
                &[("visible", vis_s.as_str()), ("total", tot_s.as_str())],
            )
        };

        let preview_capsule_bg = if pal.dark {
            crate::theme_bridge::calibrated_rgb(0x1E222E)
        } else {
            crate::theme_bridge::calibrated_rgb(0xFFFFFF)
        };
        let preview_capsule_border = if pal.dark {
            hsla(220.0 / 360.0, 0.24, 0.86, 0.20)
        } else {
            hex_alpha(0x18181B, 0x20)
        };
        let cancel_tip: SharedString = i18n::t_or(
            "capture.toolbarCustomizer.cancelBtnTip",
            "取消截图（固定）",
            "Cancel Capture (Pinned)",
        );
        let done_tip: SharedString = i18n::t_or(
            "capture.toolbarCustomizer.doneBtnTip",
            "完成截图（固定）",
            "Finish Capture (Pinned)",
        );

        // 构造顶部实时仿真悬浮工具栏胶囊内的可见图标与智能分组竖线
        let mut preview_children: Vec<AnyElement> = Vec::with_capacity(visible_specs.len() * 2 + 4);
        let mut prev_group: Option<CaptureToolbarGroup> = None;
        for (pi, spec) in visible_specs.iter().enumerate() {
            if let Some(pg) = prev_group {
                if pg != spec.group {
                    preview_children.push(
                        div()
                            .w(px(1.0))
                            .h(px(14.0))
                            .mx(px(3.0))
                            .flex_shrink_0()
                            .bg(pal.divider)
                            .into_any_element(),
                    );
                }
            }
            prev_group = Some(spec.group);
            let tip_lbl: SharedString = spec.localized_label().into();
            let icon_col = if spec.id == "inpaint" {
                pal.accent_text
            } else {
                pal.text_primary
            };
            preview_children.push(
                div()
                    .id(SharedString::from(format!("cap-tb-prev-{pi}-{}", spec.id)))
                    .size(px(28.0))
                    .flex_shrink_0()
                    .rounded(px(7.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(pal.wash_strong))
                    .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                    .child(lucide_svg(spec.icon, 14.0).text_color(icon_col))
                    .into_any_element(),
            );
        }
        if !visible_specs.is_empty() {
            preview_children.push(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(3.0))
                    .flex_shrink_0()
                    .bg(pal.divider)
                    .into_any_element(),
            );
        }
        // 锁定最右侧固定项：取消 (×) 与 绿色完成 (✓)
        preview_children.push(
            div()
                .id("cap-tb-prev-locked-cancel")
                .size(px(28.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hex_alpha(0xEF4444, if pal.dark { 0x2A } else { 0x18 })))
                .tooltip(move |w, cx| Tooltip::new(cancel_tip.clone()).build(w, cx))
                .child(lucide_svg("x", 14.0).text_color(pal.text_secondary))
                .into_any_element(),
        );
        preview_children.push(
            div()
                .id("cap-tb-prev-locked-done")
                .size(px(28.0))
                .flex_shrink_0()
                .rounded(px(7.0))
                .bg(pal.success)
                .shadow(pill_shadows(pal.dark))
                .flex()
                .items_center()
                .justify_center()
                .tooltip(move |w, cx| Tooltip::new(done_tip.clone()).build(w, cx))
                .child(lucide_svg("check", 14.5).text_color(gpui_kit::white()))
                .into_any_element(),
        );

        let active_drag = self.capture_toolbar_drag.as_ref().filter(|d| d.active);
        let drag_src_idx = active_drag.map(|d| d.src_idx);
        let drag_drop_idx = active_drag.map(|d| d.drop_idx);

        let render_drop_line = || {
            h_dir()
                .w_full()
                .h(px(2.0))
                .items_center()
                .bg(pal.accent)
                .child(
                    div()
                        .size(px(6.0))
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .flex_shrink_0(),
                )
        };

        elevated_card(pal)
            .p(px(14.0))
            .gap(px(11.0))
            // 1. 头部：标题 + 数量徽章 + 3 套一键场景预设 + 恢复默认
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("sliders-horizontal", 15.0).text_color(pal.accent_text))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(7.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "capture.toolbarCustomizer.title",
                                                        "截图工具栏自定义（排序与显隐）",
                                                        "Capture Toolbar Customizer (Order & Visibility)",
                                                    )),
                                            )
                                            .child(micro_tag(visible_badge_txt, !is_default, pal)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "capture.toolbarCustomizer.subtitle",
                                                "拖拽调整标注与能力按钮顺序，隐藏不常用项，实时预览悬浮工具栏效果",
                                                "Drag to reorder tools, hide rarely used buttons, and preview the floating toolbar live",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                segmented_track(pal)
                                    .flex_wrap()
                                    .children(CAPTURE_TOOLBAR_PRESETS.iter().map(|preset| {
                                        let pid = preset.id;
                                        segmented_item(
                                            SharedString::from(format!("cap-tb-preset-{pid}")),
                                            preset.localized_label(),
                                            active_preset == Some(pid),
                                            24.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.apply_capture_toolbar_preset(pid, cx);
                                        }))
                                    })),
                            )
                            .child(
                                std_button(
                                    "cap-tb-reset-default",
                                    i18n::t_or(
                                        "capture.toolbarCustomizer.resetDefault",
                                        "恢复默认",
                                        "Reset Default",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .disabled(is_default)
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_capture_toolbar_defaults(cx);
                                })),
                            ),
                    ),
            )
            // 2. 顶部实时仿真悬浮工具栏微预览舞台（所见即所得）
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .p(px(12.0))
                    .gap(px(9.0))
                    .rounded(px(R_CONTROL + 2.0))
                    .bg(pal.control_track)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(status_pill(
                                pal.success,
                                i18n::t_or_str(
                                    "capture.toolbarCustomizer.livePreviewBadge",
                                    "实时仿真预览",
                                    "Live Preview",
                                ),
                                pal,
                            ))
                            .child(
                                std_button(
                                    "cap-tb-toggle-expand",
                                    toggle_btn_label,
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon(if expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                }))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.capture_toolbar_customizer_open =
                                        !this.capture_toolbar_customizer_open;
                                    this.capture_toolbar_drag = None;
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .py(px(4.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                h_flex()
                                    .max_w_full()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_center()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .gap(px(2.5))
                                    .rounded(px(10.0))
                                    .bg(preview_capsule_bg)
                                    .border_1()
                                    .border_color(preview_capsule_border)
                                    .shadow(floating_shadows(pal.dark))
                                    .children(preview_children),
                            ),
                    ),
            )
            // 3. 展开态：20 行单列原生指针拖拽排序 + 显隐开关列表
            .when(expanded, |card| {
                let tip_up: SharedString = i18n::t_or(
                    "capture.toolbarCustomizer.moveUp",
                    "上移一项",
                    "Move Up",
                );
                let tip_dn: SharedString = i18n::t_or(
                    "capture.toolbarCustomizer.moveDown",
                    "下移一项",
                    "Move Down",
                );
                card.child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(7.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "capture.toolbarCustomizer.dragHint",
                                    "按住任意行拖拽调整顺序，或使用右侧开关控制显隐（右键取消拖拽）",
                                    "Drag any row to reorder, or toggle switches on the right (right-click cancels drag)",
                                )),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .overflow_hidden()
                                .children(order.iter().enumerate().map(|(idx, item_id)| {
                                    let spec = find_capture_toolbar_item(item_id)
                                        .unwrap_or(&CAPTURE_TOOLBAR_ITEMS[0]);
                                    let enabled = !hidden_set.contains(item_id.as_str());
                                    let is_first = idx == 0;
                                    let is_last = idx + 1 >= total_count;
                                    let is_dragging_self = drag_src_idx == Some(idx);
                                    let show_drop_before = drag_drop_idx == Some(idx)
                                        && drag_src_idx.is_some_and(|s| idx != s && idx != s + 1);
                                    let show_drop_after_last = is_last
                                        && drag_drop_idx == Some(total_count)
                                        && drag_src_idx.is_some_and(|s| s + 1 != total_count);

                                    let id_drag = item_id.clone();
                                    let id_up = item_id.clone();
                                    let id_dn = item_id.clone();
                                    let id_sw = item_id.clone();
                                    let row_group: SharedString =
                                        format!("cap-tb-grp-{item_id}").into();
                                    let tip_u = tip_up.clone();
                                    let tip_d = tip_dn.clone();

                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .when(show_drop_before, |col| col.child(render_drop_line()))
                                        .child(
                                            h_dir()
                                                .id(SharedString::from(format!(
                                                    "cap-tb-row-{item_id}"
                                                )))
                                                .group(row_group.clone())
                                                .w_full()
                                                .min_w_0()
                                                .h(px(CAPTURE_TOOLBAR_ROW_H))
                                                .px(px(10.0))
                                                .gap(px(8.0))
                                                .items_center()
                                                .justify_between()
                                                .cursor_grab()
                                                .when(idx > 0 && !show_drop_before, |r| {
                                                    r.border_t_1().border_color(pal.border_hairline)
                                                })
                                                .when(!enabled && !is_dragging_self, |r| {
                                                    r.opacity(0.56)
                                                })
                                                .when(is_dragging_self, |r| {
                                                    r.opacity(0.32).bg(pal.control_track)
                                                })
                                                .when(active_drag.is_none(), |r| {
                                                    r.hover(|s| s.bg(pal.wash))
                                                })
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(
                                                        move |this, ev: &MouseDownEvent, _, cx| {
                                                            cx.stop_propagation();
                                                            this.begin_capture_toolbar_drag(
                                                                id_drag.clone(),
                                                                idx,
                                                                f32::from(ev.position.x),
                                                                f32::from(ev.position.y),
                                                                cx,
                                                            );
                                                        },
                                                    ),
                                                )
                                                // 左侧：6 点抓手 + 序号 + 图标 + 工具名 + 分组微标
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("grip-vertical", 13.0)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .size(px(20.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(99.0))
                                                                .bg(if enabled {
                                                                    pal.control_track
                                                                } else {
                                                                    pal.wash
                                                                })
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .font_family(
                                                                    cached_mono_font_family(),
                                                                )
                                                                .text_size(px(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .tabular_nums()
                                                                .text_color(pal.text_secondary)
                                                                .child(ltr_isolate(&format!(
                                                                    "{}",
                                                                    idx + 1
                                                                ))),
                                                        )
                                                        .child(
                                                            lucide_svg(spec.icon, 14.5)
                                                                .flex_shrink_0()
                                                                .text_color(if enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(px(
                                                                    crate::typography::TYPE_BODY,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(spec.localized_label()),
                                                        )
                                                        .child(micro_tag(
                                                            spec.group.localized_label().to_string(),
                                                            false,
                                                            pal,
                                                        )),
                                                )
                                                // 右侧：悬停显隐上下微调箭头 + 显隐开关 Switch
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            |_, _, cx| {
                                                                cx.stop_propagation();
                                                            },
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .gap(px(2.0))
                                                                .items_center()
                                                                .invisible()
                                                                .when(active_drag.is_none(), |el| {
                                                                    el.group_hover(
                                                                        row_group.clone(),
                                                                        |s| s.visible(),
                                                                    )
                                                                })
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "cap-tb-up-{item_id}"
                                                                            ),
                                                                        ))
                                                                        .size(px(22.0))
                                                                        .rounded(px(5.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(!is_first, |el| {
                                                                            el.cursor_pointer()
                                                                                .hover(|s| {
                                                                                    s.bg(
                                                                                        pal.wash_strong,
                                                                                    )
                                                                                })
                                                                                .tooltip(
                                                                                    move |w, cx| {
                                                                                        Tooltip::new(
                                                                                            tip_u
                                                                                                .clone(
                                                                                                ),
                                                                                        )
                                                                                        .build(
                                                                                            w, cx,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.move_capture_toolbar_item(&id_up, -1, cx);
                                                                                        },
                                                                                    ),
                                                                                )
                                                                        })
                                                                        .when(is_first, |el| {
                                                                            el.opacity(0.28)
                                                                        })
                                                                        .child(
                                                                            lucide_svg(
                                                                                "chevron-up",
                                                                                13.0,
                                                                            )
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        ),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(
                                                                            format!(
                                                                                "cap-tb-dn-{item_id}"
                                                                            ),
                                                                        ))
                                                                        .size(px(22.0))
                                                                        .rounded(px(5.0))
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .when(!is_last, |el| {
                                                                            el.cursor_pointer()
                                                                                .hover(|s| {
                                                                                    s.bg(
                                                                                        pal.wash_strong,
                                                                                    )
                                                                                })
                                                                                .tooltip(
                                                                                    move |w, cx| {
                                                                                        Tooltip::new(
                                                                                            tip_d
                                                                                                .clone(
                                                                                                ),
                                                                                        )
                                                                                        .build(
                                                                                            w, cx,
                                                                                        )
                                                                                    },
                                                                                )
                                                                                .on_click(
                                                                                    cx.listener(
                                                                                        move |this,
                                                                                              _,
                                                                                              _,
                                                                                              cx| {
                                                                                            this.move_capture_toolbar_item(&id_dn, 1, cx);
                                                                                        },
                                                                                    ),
                                                                                )
                                                                        })
                                                                        .when(is_last, |el| {
                                                                            el.opacity(0.28)
                                                                        })
                                                                        .child(
                                                                            lucide_svg(
                                                                                "chevron-down",
                                                                                13.0,
                                                                            )
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                        ),
                                                                ),
                                                        )
                                                        .child(
                                                            Switch::new(SharedString::from(
                                                                format!("cap-tb-sw-{item_id}"),
                                                            ))
                                                            .checked(enabled)
                                                            .on_click(cx.listener(
                                                                move |this, _checked, _, cx| {
                                                                    this.toggle_capture_toolbar_item_visible(
                                                                        &id_sw, cx,
                                                                    );
                                                                },
                                                            )),
                                                        ),
                                                ),
                                        )
                                        .when(show_drop_after_last, |col| {
                                            col.child(render_drop_line())
                                        })
                                })),
                        ),
                )
            })
            // 4. 底部锁定防误锁提示行
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .gap(px(6.5))
                    .child(lucide_svg("lock", 12.5).flex_shrink_0().text_color(pal.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "capture.toolbarCustomizer.lockedNote",
                                "取消与完成按钮固定显示在工具栏最右侧，防止误隐藏导致无法结束截图",
                                "Cancel and Done buttons stay pinned on the far right so you can never lock yourself out",
                            )),
                    ),
            )
    }

    /// Tab 1 (`screenshot`): 截图实时状态、延时截图快捷直达与一键恢复默认动作键条
    fn render_capture_screenshot_quickbar(
        &mut self,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let hk_dom = self.domains.get("hotkeys");
        let shot_hk = hk_dom
            .and_then(|h| h.get("Screenshot"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let save_to_file = cap_dom
            .and_then(|v| v.get("saveToFile"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let copy_to_clip = cap_dom
            .and_then(|v| v.get("copyToClipboard"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let fmt = cap_dom
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("png")
            .to_ascii_uppercase();
        let delay_secs = cap_dom
            .and_then(|v| v.get("captureDelaySeconds"))
            .and_then(Value::as_i64)
            .unwrap_or(3)
            .clamp(1, 10);

        let mut custom_count = 0usize;
        for &(field, _, _, dft) in DEFAULT_CAPTURE_ACTION_SHORTCUTS {
            let cur = cap_dom
                .and_then(|v| v.get(field))
                .and_then(Value::as_str)
                .unwrap_or(dft);
            if !cur.trim().eq_ignore_ascii_case(dft) {
                custom_count += 1;
            }
        }
        let any_custom = custom_count > 0;
        let show_custom_delay_btn = delay_secs != 3 && delay_secs != 5;

        elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(lucide_svg("camera", 15.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("区域截图快览")),
                            )
                            .child(kbd_combo(&shot_hk, pal))
                            .child(micro_tag(
                                if copy_to_clip { i18n::tr_zh_str("自动复制") } else { i18n::tr_zh_str("不自动复制") },
                                copy_to_clip,
                                pal,
                            ))
                            .child(micro_tag(
                                if save_to_file {
                                    i18n::tr_zh_fmt_str("自动落盘 {{fmt}}", &[("fmt", &format!("{}", fmt))])
                                } else {
                                    i18n::tr_zh_str("仅内存暂存")
                                },
                                save_to_file,
                                pal,
                            ))
                            .when(any_custom, |r| {
                                r.child(status_pill(
                                    pal.accent,
                                    i18n::tr_zh_fmt_str("已自定义 {{custom_count}} 项选区内动作键", &[("custom_count", &format!("{}", custom_count))]),
                                    pal,
                                ))
                            }),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .when(any_custom, |r| {
                                r.child(
                                    std_button(
                                        "cap-reset-5-sc",
                                        i18n::tr_zh_str("恢复 5 项默认动作键"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let payload = json!({
                                            "shortcutPin": "Ctrl+T",
                                            "shortcutOcr": "Ctrl+O",
                                            "shortcutTranslate": "Ctrl+Shift+T",
                                            "shortcutQrCode": "Ctrl+Q",
                                            "shortcutScrollCapture": "Ctrl+L",
                                        });
                                        let dom = this
                                            .domains
                                            .entry("capture".to_string())
                                            .or_insert_with(|| json!({}));
                                        for &(field, setting_id, _, dft) in
                                            DEFAULT_CAPTURE_ACTION_SHORTCUTS
                                        {
                                            write_dotted_value(dom, field, json!(dft));
                                            this.text_input_last_backend
                                                .insert(setting_id.to_string(), dft.to_string());
                                            if let Some(inp) =
                                                this.text_inputs.get(setting_id).cloned()
                                            {
                                                let val = dft.to_string();
                                                inp.update(cx, |s, cx| {
                                                    s.set_value(val, window, cx)
                                                });
                                            }
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "capture.updateSettings",
                                            payload,
                                            i18n::tr_zh_str("已将截图界面内 5 项动作快捷键恢复为出厂默认值"),
                                            "capture",
                                            cx,
                                        );
                                    })),
                                )
                            })
                            .when(!any_custom, |r| {
                                r.child(status_pill(pal.success, i18n::tr_zh_str("选区内 5 项动作键为默认方案"), pal))
                            })
                            .child(
                                std_button(
                                    "cap-goto-ai-inpaint",
                                    i18n::tr_zh_str("AI 擦除模型"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_hotkey_recording(cx);
                                    this.active_page = "ocr".to_string();
                                    this.active_sub_tab = "models".to_string();
                                    this.fetch_domain_for_page("ocr", cx);
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // 延时截图快捷直达条：一键启动 3s / 5s（及自定义默认秒数）倒计时截图
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("alarm-clock", 14.5).text_color(pal.accent_text))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "延时截图直达（截取右键菜单与悬浮窗）",
                                                "Delayed Capture (Context Menus & Popups)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "倒计时结束瞬间冻结屏幕，留出时间展开菜单或将光标移至目标位置",
                                                "Freezes the screen after a short countdown so you can open menus or hover targets",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button(
                                    "cap-delayed-trigger-3s",
                                    i18n::t_or("", "立即 3s 延时截图", "3s Delayed Capture"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("alarm-clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerDelayed",
                                        json!({ "delaySeconds": 3 }),
                                        i18n::t_or_str(
                                            "",
                                            "已启动 3 秒延时截图倒计时",
                                            "Started 3s delayed capture countdown",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "cap-delayed-trigger-5s",
                                    i18n::t_or("", "立即 5s 延时截图", "5s Delayed Capture"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("clock"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerDelayed",
                                        json!({ "delaySeconds": 5 }),
                                        i18n::t_or_str(
                                            "",
                                            "已启动 5 秒延时截图倒计时",
                                            "Started 5s delayed capture countdown",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .when(show_custom_delay_btn, |row| {
                                let sec_str = delay_secs.to_string();
                                let btn_lbl = fmt_bilingual(
                                    "按默认 {{sec}}s 延时截图",
                                    "{{sec}}s Default Delay",
                                    &[("sec", sec_str.as_str())],
                                );
                                let toast_lbl = fmt_bilingual(
                                    "已启动 {{sec}} 秒延时截图倒计时",
                                    "Started {{sec}}s delayed capture countdown",
                                    &[("sec", sec_str.as_str())],
                                );
                                row.child(
                                    std_button(
                                        "cap-delayed-trigger-custom",
                                        btn_lbl,
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("alarm-clock"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "capture.triggerDelayed",
                                            json!({ "delaySeconds": delay_secs }),
                                            toast_lbl.clone(),
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    ),
            )
    }

    /// 截图自动保存文件名模板专属高定编辑器（输入框实时双向同步 + 6 枚微晶占位符芯片 + 实时等宽预览 + 一键重置默认）
    pub(super) fn render_capture_filename_template_editor(
        &mut self,
        def: &'static SettingDef,
        cur_str: &str,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let inp_entity = self.ensure_setting_input(def, cur_str, window, cx);
        let live_tmpl = inp_entity.read(cx).value().to_string();
        let cur_fmt = self
            .domains
            .get("capture")
            .and_then(|c| c.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("png")
            .to_string();
        let preview_file = preview_capture_filename_template(&live_tmpl, &cur_fmt);
        let is_default = live_tmpl.trim() == DEFAULT_CAPTURE_FILENAME_TEMPLATE;
        let mono_font = cached_mono_font_family();
        let inp_for_reset = inp_entity.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(8.0))
            // 1. 模板输入框 + 一键重置默认
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&inp_entity).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "cap-tmpl-reset-default",
                            i18n::t_or("", "重置默认", "Reset Default"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .flex_shrink_0()
                        .disabled(is_default)
                        .icon(t3k_btn_icon("rotate-ccw"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let dft = DEFAULT_CAPTURE_FILENAME_TEMPLATE.to_string();
                            this.cap_tmpl_debounce_seq =
                                this.cap_tmpl_debounce_seq.wrapping_add(1);
                            this.text_input_last_backend
                                .insert(def.id.to_string(), dft.clone());
                            inp_for_reset.update(cx, |st, cx| st.set_value(dft.clone(), window, cx));
                            this.commit_setting(def, json!(dft), cx);
                        })),
                    ),
            )
            // 2. 6 枚可点击微晶占位符芯片（点击即追加并立即保存）
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.5))
                    .flex_wrap()
                    .items_center()
                    .children(CAPTURE_FILENAME_TOKENS.iter().enumerate().map(
                        |(ti, &(tok, zh_lbl, en_lbl))| {
                            let inp_chip = inp_entity.clone();
                            let mono = mono_font.clone();
                            let chip_desc = i18n::t_or("", zh_lbl, en_lbl);
                            let chip_tip = fmt_bilingual(
                                "点击追加 {{token}}（{{desc}}）并立即保存",
                                "Click to append {{token}} ({{desc}}) and save immediately",
                                &[("token", tok), ("desc", chip_desc.as_ref())],
                            );
                            h_dir()
                                .id(SharedString::from(format!("cap-tmpl-tok-{ti}")))
                                .h(px(BTN_H_COMPACT))
                                .px(px(8.0))
                                .rounded(px(R_CHIP))
                                .gap(px(5.0))
                                .items_center()
                                .flex_shrink_0()
                                .cursor_pointer()
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.accent))
                                .tooltip(move |w, cx| Tooltip::new(chip_tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let cur = inp_chip.read(cx).value().to_string();
                                    let next = append_capture_filename_token(&cur, tok);
                                    this.cap_tmpl_debounce_seq =
                                        this.cap_tmpl_debounce_seq.wrapping_add(1);
                                    this.text_input_last_backend
                                        .insert(def.id.to_string(), next.clone());
                                    inp_chip.update(cx, |st, cx| {
                                        st.set_value(next.clone(), window, cx)
                                    });
                                    this.commit_setting(def, json!(next), cx);
                                }))
                                .child(
                                    div()
                                        .font_family(mono)
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(ltr_isolate(tok)),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(chip_desc),
                                )
                        },
                    )),
            )
            // 3. 实时等宽预览微晶条
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(10.0))
                    .py(px(6.5))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(lucide_svg("file-text", 13.0).text_color(pal.text_muted))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "预览：", "Preview:")),
                            )
                            .child({
                                let preview_tip = SharedString::from(preview_file.clone());
                                div()
                                    .id("cap-tmpl-live-preview")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .truncate()
                                    .font_family(mono_font)
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .tabular_nums()
                                    .text_color(pal.text_primary)
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(preview_tip.clone()).build(w, cx)
                                    })
                                    .child(ltr_isolate(&preview_file))
                            }),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.5))
                            .flex_shrink_0()
                            .rounded(px(R_CHIP))
                            .bg(pal.accent_soft)
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_text)
                            .child(ltr_isolate(&cur_fmt.to_ascii_uppercase())),
                    ),
            )
    }

    /// Tab 2 (`pin_region`): 固定选区 CRUD 工作台 + 贴图 32 组自定义调色盘工作台
    fn render_capture_pin_region_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // ── 1. 固定选区状态与动态输入实体 ─────────────────────────────────────
        let reg_editor_open = self
            .ui_flags
            .get("cap_reg_editor_open")
            .copied()
            .unwrap_or(false);
        let reg_edit_id = self
            .ui_strings
            .get("cap_reg_edit_id")
            .cloned()
            .unwrap_or_default();
        let reg_edit_pinned = self
            .ui_flags
            .get("cap_reg_edit_pinned")
            .copied()
            .unwrap_or(true);

        let reg_name_inp =
            self.get_or_create_input("cap-reg-name", &i18n::tr_zh_str("选区名称（选填，如 16:9 录屏框）"), window, cx);
        let reg_x_inp = self.get_or_create_input("cap-reg-x", "X", window, cx);
        let reg_y_inp = self.get_or_create_input("cap-reg-y", "Y", window, cx);
        let reg_w_inp = self.get_or_create_input("cap-reg-w", &i18n::tr_zh_str("宽 >=4"), window, cx);
        let reg_h_inp = self.get_or_create_input("cap-reg-h", &i18n::tr_zh_str("高 >=4"), window, cx);

        let total_regions = self.saved_regions.len();
        let pinned_regions = self
            .saved_regions
            .iter()
            .filter(|r| r.get("pinned").and_then(Value::as_bool).unwrap_or(false))
            .count();
        let unpinned_regions = total_regions.saturating_sub(pinned_regions);
        let regions_snapshot = self.saved_regions.clone();

        // ── 2. 贴图 32 组状态构造（零截断，无后端数据时构建 1..=6 默认目录） ──
        let total_pins = self
            .pin_group_state
            .get("totalCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ungrouped = self
            .pin_group_state
            .get("ungroupedCount")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let all_hidden = self
            .pin_group_state
            .get("allHidden")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let max_group_id = self
            .pin_group_state
            .get("maxGroupId")
            .and_then(Value::as_i64)
            .unwrap_or(32)
            .clamp(1, 32);

        let catalog_entries: Vec<Value> = {
            if let Some(arr) = self
                .pin_group_state
                .get("catalog")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut list = arr.clone();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            } else {
                let mut map: HashMap<i64, Value> = HashMap::new();
                for id in 1..=6i64 {
                    let (hex, col_zh, _) =
                        PIN_GROUP_PRESET_COLORS[((id - 1) as usize) % PIN_GROUP_PRESET_COLORS.len()];
                    map.insert(
                        id,
                        json!({
                            "id": id,
                            "count": 0,
                            "shortLabel": format!("G{id}"),
                            "fullLabel": i18n::tr_zh_fmt_str(
                                "分组 {{id}} ({{color}})",
                                &[("id", &id.to_string()), ("color", &i18n::tr_zh_str(col_zh))],
                            ),
                            "customName": "",
                            "customColorHex": "",
                            "defaultColorHex": hex,
                            "colorHex": hex,
                            "hasCustomization": false
                        }),
                    );
                }
                if let Some(arr) = self.pin_group_state.get("groups").and_then(Value::as_array) {
                    for g in arr {
                        if let Some(id) = g.get("id").and_then(Value::as_i64) {
                            map.insert(id, g.clone());
                        }
                    }
                }
                let mut list: Vec<Value> = map.into_values().collect();
                list.sort_by_key(|g| g.get("id").and_then(Value::as_i64).unwrap_or(99));
                list
            }
        };

        let used_group_ids: HashSet<i64> = catalog_entries
            .iter()
            .filter_map(|g| g.get("id").and_then(Value::as_i64))
            .collect();
        let next_free_group_id = (1..=max_group_id).find(|id| !used_group_ids.contains(id));
        let any_group_customized = catalog_entries.iter().any(|g| {
            g.get("hasCustomization")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || g.get("customName")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("customColorHex")
                    .and_then(Value::as_str)
                    .map(|s| !s.trim().is_empty())
                    .unwrap_or(false)
                || g.get("id").and_then(Value::as_i64).unwrap_or(0) > 6
        });

        let pin_hex_inp = self.get_or_create_input(
            "pin-grp-hex-input",
            &i18n::tr_zh_str("自定义 HEX（如 #0EA5E9）"),
            window,
            cx,
        );
        let editing_gid = self.editing_pin_group_id;
        let region_history_key = self
            .domains
            .get("capture")
            .and_then(|c| c.get("regionHistoryKey"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("R")
            .to_string();

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：固定选区与历史选区工作台 (CaptureRegionManagerCard 全真复刻) ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("scissors", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("固定选区与历史选区工作台")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt_str("共 {{total_regions}} 个选区 · 已置顶 {{pinned_regions}} 个 · 截图时按 {{region_history_key}} 键可一键轮换复用", &[("total_regions", &format!("{}", total_regions)), ("pinned_regions", &format!("{}", pinned_regions)), ("region_history_key", &format!("{}", region_history_key))])),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "reg-add-fixed-btn",
                                            i18n::tr_zh_str("新增固定选区"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click({
                                            let n_inp = reg_name_inp.clone();
                                            let x_inp = reg_x_inp.clone();
                                            let y_inp = reg_y_inp.clone();
                                            let w_inp = reg_w_inp.clone();
                                            let h_inp = reg_h_inp.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let (cx0, cy0, cw, ch) =
                                                    centered_region_rect(1280, 720);
                                                this.ui_strings
                                                    .insert("cap_reg_edit_id".into(), String::new());
                                                this.ui_flags
                                                    .insert("cap_reg_edit_pinned".into(), true);
                                                this.ui_flags
                                                    .insert("cap_reg_editor_open".into(), true);
                                                n_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                x_inp.update(cx, |s, cx| {
                                                    s.set_value(cx0.to_string(), window, cx)
                                                });
                                                y_inp.update(cx, |s, cx| {
                                                    s.set_value(cy0.to_string(), window, cx)
                                                });
                                                w_inp.update(cx, |s, cx| {
                                                    s.set_value(cw.to_string(), window, cx)
                                                });
                                                h_inp.update(cx, |s, cx| {
                                                    s.set_value(ch.to_string(), window, cx)
                                                });
                                                cx.notify();
                                            })
                                        }),
                                    )
                                    .child(
                                        std_button(
                                            "reg-clear-unpinned",
                                            i18n::tr_zh_str("清空未置顶"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(unpinned_regions == 0)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.clearRegionHistory",
                                                json!({ "includePinned": false }),
                                                i18n::tr_zh_str("已清理所有未置顶的历史截图选区"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 内嵌新建 / 编辑固定选区表单
                    .when(reg_editor_open, |col| {
                        let is_edit = !reg_edit_id.is_empty();
                        let n_save = reg_name_inp.clone();
                        let x_save = reg_x_inp.clone();
                        let y_save = reg_y_inp.clone();
                        let w_save = reg_w_inp.clone();
                        let h_save = reg_h_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(if is_edit {
                                                    i18n::tr_zh_str("编辑固定选区像素坐标")
                                                } else {
                                                    i18n::tr_zh_str("新建固定截图选区")
                                                }),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("置顶固定")),
                                                )
                                                .child(
                                                    Switch::new("cap-reg-pin-sw")
                                                        .checked(reg_edit_pinned)
                                                        .on_change(cx.listener(
                                                            |this, checked, _, cx| {
                                                                this.ui_flags.insert(
                                                                    "cap_reg_edit_pinned".into(),
                                                                    *checked,
                                                                );
                                                                cx.notify();
                                                            },
                                                        )),
                                                ),
                                        ),
                                )
                                // 4 档自动居中分辨率预设
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("自动居中预设：")),
                                        )
                                        .children(REGION_QUICK_PRESETS.iter().enumerate().map(
                                            |(pi, (lbl, pw, ph))| {
                                                let x_p = reg_x_inp.clone();
                                                let y_p = reg_y_inp.clone();
                                                let w_p = reg_w_inp.clone();
                                                let h_p = reg_h_inp.clone();
                                                let pw = *pw;
                                                let ph = *ph;
                                                std_button(
                                                    SharedString::from(format!("reg-pre-{pi}")),
                                                    *lbl,
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    let (cx0, cy0, sw, sh) =
                                                        centered_region_rect(pw, ph);
                                                    x_p.update(cx, |s, cx| {
                                                        s.set_value(cx0.to_string(), window, cx)
                                                    });
                                                    y_p.update(cx, |s, cx| {
                                                        s.set_value(cy0.to_string(), window, cx)
                                                    });
                                                    w_p.update(cx, |s, cx| {
                                                        s.set_value(sw.to_string(), window, cx)
                                                    });
                                                    h_p.update(cx, |s, cx| {
                                                        s.set_value(sh.to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                }))
                                            },
                                        )),
                                )
                                // 5 字段表单：名称 + X / Y / W / H
                                .child(
                                    v_flex()
                                        .gap(px(8.0))
                                        .child(
                                            div().w_full().child(
                                                Input::new(&reg_name_inp).cleanable(true),
                                            ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .flex_wrap()
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("左上 X (px)")),
                                                        )
                                                        .child(Input::new(&reg_x_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("左上 Y (px)")),
                                                        )
                                                        .child(Input::new(&reg_y_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("宽度 W (>=4)")),
                                                        )
                                                        .child(Input::new(&reg_w_inp)),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(76.0))
                                                        .gap(px(3.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh_str("高度 H (>=4)")),
                                                        )
                                                        .child(Input::new(&reg_h_inp)),
                                                ),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .justify_end()
                                        .gap(px(6.0))
                                        .child(
                                            std_button("reg-form-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_flags
                                                        .insert("cap_reg_editor_open".into(), false);
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            std_button("reg-form-save", i18n::tr_zh_str("保存选区"), BTN_H_COMPACT)
                                                .primary()
                                                .icon(t3k_btn_icon("check"))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let name =
                                                        n_save.read(cx).value().trim().to_string();
                                                    let x_v =
                                                        x_save.read(cx).value().trim().parse::<i64>();
                                                    let y_v =
                                                        y_save.read(cx).value().trim().parse::<i64>();
                                                    let w_v =
                                                        w_save.read(cx).value().trim().parse::<i64>();
                                                    let h_v =
                                                        h_save.read(cx).value().trim().parse::<i64>();
                                                    let (Ok(x), Ok(y), Ok(w), Ok(h)) =
                                                        (x_v, y_v, w_v, h_v)
                                                    else {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请输入有效的整数坐标与宽高（W、H 需 >= 4）"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    };
                                                    if w < 4 || h < 4 {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("选区宽度与高度不得小于 4 像素"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let eid = this
                                                        .ui_strings
                                                        .get("cap_reg_edit_id")
                                                        .cloned()
                                                        .unwrap_or_default();
                                                    let pinned = this
                                                        .ui_flags
                                                        .get("cap_reg_edit_pinned")
                                                        .copied()
                                                        .unwrap_or(true);
                                                    let payload = json!({
                                                        "id": eid,
                                                        "name": name,
                                                        "l": x,
                                                        "t": y,
                                                        "r": x + w,
                                                        "b": y + h,
                                                        "pinned": pinned,
                                                    });
                                                    this.call_rpc_media_cb(
                                                        "capture.upsertRegionHistory",
                                                        payload,
                                                        6000,
                                                        window,
                                                        cx,
                                                        |view, resp, _, cx| {
                                                            let ok = resp
                                                                .get("success")
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(true);
                                                            if !ok {
                                                                let err = resp
                                                                    .get("error")
                                                                    .and_then(Value::as_str)
                                                                    .map(friendly_backend_error)
                                                                    .unwrap_or_else(|| i18n::tr_zh_str("保存选区失败"));
                                                                view.toast_text = Some((err, true));
                                                                return;
                                                            }
                                                            if let Some(arr) = resp
                                                                .get("items")
                                                                .or_else(|| resp.get("regions"))
                                                                .and_then(Value::as_array)
                                                            {
                                                                view.saved_regions = arr.clone();
                                                            }
                                                            view.ui_flags.insert(
                                                                "cap_reg_editor_open".into(),
                                                                false,
                                                            );
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_str("已保存固定截图选区"),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page("capture", cx);
                                                        },
                                                    );
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 全量选区列表（零截断）
                    .child(if regions_snapshot.is_empty() {
                        div()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("暂无已记忆选区；点击右上角「新增固定选区」手动创建，或完成区域截图后自动记录"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .child(flat_divider(pal))
                            .children(regions_snapshot.into_iter().enumerate().map(|(idx, reg)| {
                                let rid = reg
                                    .get("id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let raw_name = reg
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let display_name = if raw_name.is_empty() {
                                    i18n::tr_zh_fmt_str("历史选区 #{{index}}", &[("index", &format!("{}", idx + 1))])
                                } else {
                                    raw_name.clone()
                                };
                                let pinned =
                                    reg.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                                let l = reg.get("l").and_then(Value::as_i64).unwrap_or(0);
                                let t = reg.get("t").and_then(Value::as_i64).unwrap_or(0);
                                let w = match reg.get("r").and_then(Value::as_i64) {
                                    Some(r) => (r - l).max(0),
                                    None => reg.get("width").and_then(Value::as_i64).unwrap_or(0),
                                };
                                let h = match reg.get("b").and_then(Value::as_i64) {
                                    Some(b) => (b - t).max(0),
                                    None => reg.get("height").and_then(Value::as_i64).unwrap_or(0),
                                };

                                let rid_run = rid.clone();
                                let rid_pin = rid.clone();
                                let rid_edit = rid.clone();
                                let rid_del = rid.clone();
                                let n_ed = reg_name_inp.clone();
                                let x_ed = reg_x_inp.clone();
                                let y_ed = reg_y_inp.clone();
                                let w_ed = reg_w_inp.clone();
                                let h_ed = reg_h_inp.clone();

                                let dim_text = format!("{w} × {h} px");
                                let pos_text = format!("({l}, {t})");

                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(38.0))
                                    .px(px(6.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(inline_code_pill(format!("#{}", idx + 1), pal))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(240.0))
                                                    .child(truncated_text_with_tooltip(
                                                        SharedString::from(format!("reg-name-{idx}")),
                                                        display_name,
                                                        12.8,
                                                        FontWeight::MEDIUM,
                                                        pal.text_primary,
                                                    )),
                                            )
                                            .when(pinned, |r| {
                                                r.child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .px(px(6.0))
                                                        .py(px(1.5))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                        .gap(px(3.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("pin", 11.0)
                                                                .text_color(pal.accent_text),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.accent_text)
                                                                .child(i18n::tr_zh_str("已置顶")),
                                                        ),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(140.0))
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "reg-dim-{idx}"
                                                            )),
                                                            dim_text,
                                                            11.8,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .font_family(cached_mono_font_family()),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(140.0))
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "reg-pos-{idx}"
                                                            )),
                                                            pos_text,
                                                            11.8,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .font_family(cached_mono_font_family()),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            // 复截按钮（窄屏绝不隐藏！）
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-run-{idx}")),
                                                    i18n::tr_zh_str("复截"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("camera"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "capture.triggerWithRegion",
                                                        json!({ "id": rid_run }),
                                                        i18n::tr_zh_str("已按该选区拉起截图"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("reg-pin-{idx}")),
                                                    if pinned { i18n::tr_zh_str("取消置顶") } else { i18n::tr_zh_str("置顶") },
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.setRegionPinned",
                                                        json!({ "id": rid_pin, "pinned": !pinned }),
                                                        if !pinned {
                                                            i18n::tr_zh_str("已将该选区置顶固定")
                                                        } else {
                                                            i18n::tr_zh_str("已取消选区置顶")
                                                        },
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("reg-ed-{idx}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("编辑选区名称与像素坐标"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.ui_strings.insert(
                                                        "cap_reg_edit_id".into(),
                                                        rid_edit.clone(),
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_edit_pinned".into(),
                                                        pinned,
                                                    );
                                                    this.ui_flags.insert(
                                                        "cap_reg_editor_open".into(),
                                                        true,
                                                    );
                                                    n_ed.update(cx, |s, cx| {
                                                        s.set_value(raw_name.clone(), window, cx)
                                                    });
                                                    x_ed.update(cx, |s, cx| {
                                                        s.set_value(l.to_string(), window, cx)
                                                    });
                                                    y_ed.update(cx, |s, cx| {
                                                        s.set_value(t.to_string(), window, cx)
                                                    });
                                                    w_ed.update(cx, |s, cx| {
                                                        s.set_value(w.max(4).to_string(), window, cx)
                                                    });
                                                    h_ed.update(cx, |s, cx| {
                                                        s.set_value(h.max(4).to_string(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                media_flat_trash_button(
                                                    SharedString::from(format!("reg-del-{idx}")),
                                                    i18n::tr_zh_str("删除选区"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.deleteRegion",
                                                        json!({ "id": rid_del }),
                                                        i18n::tr_zh_str("已删除该历史选区"),
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            // ── 卡片 2：贴图 32 组分组与调色盘工作台 (PinGroupSettingsCard 全真复刻) ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("layers", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("贴图分组与调色盘工作台 ({{count}}/{{max_group_id}})", &[("count", &format!("{}", catalog_entries.len())), ("max_group_id", &format!("{}", max_group_id))])),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_fmt_str("当前屏幕贴图 {{total_pins}} 张（未分组 {{ungrouped}}）·", &[("total_pins", &format!("{}", total_pins)), ("ungrouped", &format!("{}", ungrouped))])),
                                            )
                                            .child(kbd_cap("Ctrl+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("分配分组 ·")),
                                            )
                                            .child(kbd_cap("Alt+1~9", pal))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("筛选分组")),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pin-grp-add-slot",
                                            i18n::tr_zh_fmt_str("添加分组 (上限 {{max_group_id}})", &[("max_group_id", &format!("{}", max_group_id))]),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .disabled(next_free_group_id.is_none())
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let Some(next_id) = next_free_group_id else {
                                                return;
                                            };
                                            let (hex, _, _) = PIN_GROUP_PRESET_COLORS
                                                [((next_id - 1) as usize)
                                                    % PIN_GROUP_PRESET_COLORS.len()];
                                            let name = i18n::tr_zh_fmt_str("分组 {{next_id}}", &[("next_id", &format!("{}", next_id))]);
                                            this.call_rpc_media_cb(
                                                "capture.pinGroupControl",
                                                json!({
                                                    "updateGroupMeta": {
                                                        "id": next_id,
                                                        "name": name,
                                                        "colorHex": hex,
                                                        "ensureCreated": true
                                                    }
                                                }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, cx| {
                                                    if resp.is_object() {
                                                        view.pin_group_state = resp;
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已添加贴图分组 #{{next_id}}", &[("next_id", &format!("{}", next_id))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("capture", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-arrange", i18n::tr_zh_str("整理贴图"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("layout-grid"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "capture.pinGroupControl",
                                                    json!({ "arrangeAll": true }),
                                                    i18n::tr_zh_str("已按网格整齐排列全部贴图"),
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "pin-grp-hide",
                                            if all_hidden { i18n::tr_zh_str("恢复显示") } else { i18n::tr_zh_str("隐藏全部") },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "capture.pinGroupControl",
                                                json!({ "toggleHideAll": true }),
                                                i18n::tr_zh_str("已切换全部贴图显隐状态"),
                                                "capture",
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button("pin-grp-reset-all", i18n::tr_zh_str("全部重置"), BTN_H_COMPACT)
                                            .outline()
                                            .disabled(!any_group_customized)
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.editing_pin_group_id = None;
                                                this.call_rpc_media_cb(
                                                    "capture.pinGroupControl",
                                                    json!({ "resetAllGroupMeta": true }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, cx| {
                                                        if resp.is_object() {
                                                            view.pin_group_state = resp;
                                                        }
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已将全部贴图分组名称与配色重置为默认"),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("capture", cx);
                                                    },
                                                );
                                            })),
                                    ),
                            ),
                    )
                    // 选中分组的改名与自由 HEX 精调面板
                    .when_some(editing_gid, |col, gid| {
                        let hex_inp_apply = pin_hex_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(12.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.accent_border)
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh_fmt_str("正在编辑分组 #{{gid}}（自定义名称与任意 HEX 色值）", &[("gid", &format!("{}", gid))])),
                                        )
                                        .child(
                                            std_button("pin-grp-ed-close", i18n::tr_zh_str("收起"), BTN_H_COMPACT)
                                                .ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.editing_pin_group_id = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                        .gap(px(8.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div().flex_1().child(
                                                        Input::new(self.lazy_input(super::LazyInputSlot::PinGroupName))
                                                            .cleanable(true),
                                                    ),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-save-name",
                                                        i18n::tr_zh_str("保存名称"),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .primary()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let name = this
                                                                .lazy_input(super::LazyInputSlot::PinGroupName)
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .chars()
                                                                .take(24)
                                                                .collect::<String>();
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "name": name
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.editing_pin_group_id = None;
                                                                    view.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("已更新贴图分组 #{{gid}} 名称", &[("gid", &format!("{}", gid))]),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .min_w(px(142.0))
                                                        .child(Input::new(&pin_hex_inp)),
                                                )
                                                .child(
                                                    std_button(
                                                        "pin-grp-apply-hex",
                                                        i18n::tr_zh_str("应用 HEX 色值"),
                                                        BTN_H_STANDARD,
                                                    )
                                                    .outline()
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            let raw_hex = hex_inp_apply
                                                                .read(cx)
                                                                .value()
                                                                .trim()
                                                                .to_string();
                                                            let Some(parsed) =
                                                                parse_hex_color(&raw_hex)
                                                            else {
                                                                this.toast_text = Some((
                                                                    i18n::tr_zh_str("请输入合法的 6 位 HEX 色值（例如 #0EA5E9）"),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            };
                                                            let norm = format!("#{parsed:06X}");
                                                            this.call_rpc_media_cb(
                                                                "capture.pinGroupControl",
                                                                json!({
                                                                    "updateGroupMeta": {
                                                                        "id": gid,
                                                                        "colorHex": norm
                                                                    }
                                                                }),
                                                                5000,
                                                                window,
                                                                cx,
                                                                move |view, resp, _, cx| {
                                                                    if resp.is_object() {
                                                                        view.pin_group_state = resp;
                                                                    }
                                                                    view.toast_text = Some((
                                                                        i18n::tr_zh_fmt_str("已将分组 #{{gid}} 配色设为 {{norm}}", &[("gid", &format!("{}", gid)), ("norm", &format!("{}", norm))]),
                                                                        false,
                                                                    ));
                                                                    view.fetch_domain_for_page(
                                                                        "capture", cx,
                                                                    );
                                                                },
                                                            );
                                                        },
                                                    )),
                                                ),
                                        ),
                                ),
                        )
                    })
                    // 全量 1..=32 分组列表（彻底移除 .take(16) 硬截断！）
                    .child(
                        v_flex()
                            .child(flat_divider(pal))
                            .children(catalog_entries.into_iter().enumerate().map(|(idx, g)| {
                                let gid = g.get("id").and_then(Value::as_i64).unwrap_or(1);
                                let cnt = g.get("count").and_then(Value::as_i64).unwrap_or(0);
                                let custom_name = g
                                    .get("customName")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let short_label = g
                                    .get("shortLabel")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .map(String::from)
                                    .unwrap_or_else(|| format!("G{gid}"));
                                let preview_label = if custom_name.is_empty() {
                                    short_label
                                } else {
                                    custom_name.clone()
                                };
                                let color_hex_str = g
                                    .get("colorHex")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| {
                                        PIN_GROUP_PRESET_COLORS[((gid.max(1) - 1) as usize)
                                            % PIN_GROUP_PRESET_COLORS.len()]
                                        .0
                                    })
                                    .to_ascii_uppercase();
                                let col_u32 =
                                    parse_hex_color(&color_hex_str).unwrap_or(pal.accent_hex);
                                let is_custom = g
                                    .get("hasCustomization")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false)
                                    || !custom_name.is_empty()
                                    || g.get("customColorHex")
                                        .and_then(Value::as_str)
                                        .map(|s| !s.trim().is_empty())
                                        .unwrap_or(false);
                                let is_editing_row = editing_gid == Some(gid);
                                let custom_name_for_ed = custom_name.clone();
                                let hex_for_ed = color_hex_str.clone();
                                let hex_inp_row = pin_hex_inp.clone();

                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(7.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .when(is_editing_row, |r| r.bg(pal.accent_soft))
                                    .hover(move |s| {
                                        s.bg(if is_editing_row {
                                            pal.accent_soft
                                        } else {
                                            pal.wash
                                        })
                                    })
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    // 左侧：颜色预览胶囊 + 贴图数 + Ctrl+N 徽标
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                h_dir()
                                                    .min_w_0()
                                                    .max_w(px(220.0))
                                                    .h(px(26.0))
                                                    .px(px(9.0))
                                                    .rounded(px(99.0))
                                                    .bg(hex_alpha(
                                                        col_u32,
                                                        if pal.dark { 0x26 } else { 0x16 },
                                                    ))
                                                    .border_1()
                                                    .border_color(hex_alpha(col_u32, 0x80))
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .size(px(8.0))
                                                            .rounded(px(99.0))
                                                            .bg(crate::theme_bridge::calibrated_rgb(col_u32)),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "pg-lbl-{gid}"
                                                            )),
                                                            preview_label,
                                                            12.2,
                                                            FontWeight::SEMIBOLD,
                                                            pal.text_primary,
                                                        ),
                                                    )
                                                    .when(cnt > 0, |c| {
                                                        c.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_bg)
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::tr_zh_fmt_str("{{cnt}} 张", &[("cnt", &format!("{}", cnt))])),
                                                        )
                                                    }),
                                            )
                                            .when(gid <= 9, |r| {
                                                r.child(kbd_cap(format!("Ctrl+{gid}"), pal))
                                            })
                                            .child(inline_code_pill(color_hex_str.clone(), pal)),
                                    )
                                    // 右侧：12 色预设圆点 + 改名/自定义 HEX + 单组重置 + 解散
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                h_dir().gap(px(3.5)).items_center().children(
                                                    PIN_GROUP_PRESET_COLORS.iter().enumerate().map(
                                                        |(ci, (phex, pname, pu32))| {
                                                            let active = color_hex_str
                                                                .eq_ignore_ascii_case(phex);
                                                            let phex_s = (*phex).to_string();
                                                            let tip = format!("{} ({})", i18n::tr_zh_str(pname), ltr_isolate(phex));
                                                            div()
                                                                .id(SharedString::from(format!(
                                                                    "pg-sw-{gid}-{ci}"
                                                                )))
                                                                .size(px(18.0))
                                                                .rounded(px(99.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .when(active, |d| {
                                                                    d.border_2()
                                                                        .border_color(pal.text_primary)
                                                                })
                                                                .when(!active, |d| {
                                                                    d.border_1().border_color(
                                                                        gpui_kit::transparent_black(),
                                                                    )
                                                                })
                                                                .tooltip(move |w, cx| {
                                                                    Tooltip::new(tip.clone())
                                                                        .build(w, cx)
                                                                })
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        let hx = phex_s.clone();
                                                                        this.call_rpc_media_cb(
                                                                            "capture.pinGroupControl",
                                                                            json!({
                                                                                "updateGroupMeta": {
                                                                                    "id": gid,
                                                                                    "colorHex": hx
                                                                                }
                                                                            }),
                                                                            5000,
                                                                            window,
                                                                            cx,
                                                                            move |view, resp, _, cx| {
                                                                                if resp.is_object() {
                                                                                    view.pin_group_state = resp;
                                                                                }
                                                                                view.fetch_domain_for_page("capture", cx);
                                                                            },
                                                                        );
                                                                    },
                                                                ))
                                                                .child(
                                                                    div()
                                                                        .size(px(12.0))
                                                                        .rounded(px(99.0))
                                                                        .bg(crate::theme_bridge::calibrated_rgb(*pu32)),
                                                                )
                                                        },
                                                    ),
                                                ),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-ren-{gid}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("改名与自定义 HEX 色值"),
                                                    24.0,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.editing_pin_group_id = Some(gid);
                                                    this.lazy_input(super::LazyInputSlot::PinGroupName).update(
                                                        cx,
                                                        |s, cx| {
                                                            s.set_value(
                                                                custom_name_for_ed.clone(),
                                                                window,
                                                                cx,
                                                            )
                                                        },
                                                    );
                                                    hex_inp_row.update(cx, |s, cx| {
                                                        s.set_value(hex_for_ed.clone(), window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("pg-rst-{gid}")),
                                                    "rotate-ccw",
                                                    i18n::tr_zh_str("重置此分组名称与配色"),
                                                    24.0,
                                                )
                                                .disabled(!is_custom)
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.call_rpc_media_cb(
                                                        "capture.pinGroupControl",
                                                        json!({ "resetGroupMeta": gid }),
                                                        5000,
                                                        window,
                                                        cx,
                                                        move |view, resp, _, cx| {
                                                            if resp.is_object() {
                                                                view.pin_group_state = resp;
                                                            }
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_fmt_str("已重置贴图分组 #{{gid}} 为默认名称与配色", &[("gid", &format!("{}", gid))]),
                                                                false,
                                                            ));
                                                            view.fetch_domain_for_page(
                                                                "capture", cx,
                                                            );
                                                        },
                                                    );
                                                })),
                                            )
                                            .when(cnt > 0, |r| {
                                                r.child(
                                                    icon_button(
                                                        SharedString::from(format!("pg-dis-{gid}")),
                                                        "x",
                                                        i18n::tr_zh_str("解散此组内贴图归属"),
                                                        24.0,
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.invoke_host_action_and_refresh(
                                                                "capture.pinGroupControl",
                                                                json!({ "dissolveGroup": gid }),
                                                                i18n::tr_zh_fmt_str("已解散贴图分组 #{{gid}}", &[("gid", &format!("{}", gid))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    )),
                                                )
                                            }),
                                    )
                            })),
                    ),
            )
    }

    /// Tab 3 (`recording`): 3 模式硬件快录 + 硬件探测 + 双路音频设备选择与音量增益
    fn render_capture_recording_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rec_dom = self.domains.get("recording");
        let rec_format = rec_dom
            .and_then(|v| v.get("format"))
            .and_then(Value::as_str)
            .unwrap_or("mp4_h264")
            .to_string();
        let is_gif = rec_format.eq_ignore_ascii_case("gif");
        let cap_sys_audio = rec_dom
            .and_then(|v| v.get("captureSystemAudio"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let cap_mic_audio = rec_dom
            .and_then(|v| v.get("captureMicrophone"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sys_dev_id = rec_dom
            .and_then(|v| v.get("systemAudioDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let mic_dev_id = rec_dom
            .and_then(|v| v.get("microphoneDeviceId"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let sys_vol = rec_dom
            .and_then(|v| v.get("systemAudioVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);
        let mic_vol = rec_dom
            .and_then(|v| v.get("microphoneVolume"))
            .and_then(|n| n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)))
            .unwrap_or(100);

        // 解析硬件能力与音频设备（兼容 systemAudio / isInput / direction 全字段）
        let backends = self
            .rec_capabilities
            .get("captureBackends")
            .and_then(Value::as_array);
        let (backend_val, backend_sub) = if let Some(arr) = backends.filter(|a| !a.is_empty()) {
            let avail: Vec<&Value> = arr
                .iter()
                .filter(|b| b.get("available").and_then(Value::as_bool).unwrap_or(false))
                .collect();
            let best = avail
                .iter()
                .find(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false))
                .or_else(|| avail.first())
                .and_then(|b| {
                    b.get("name")
                        .or_else(|| b.get("id"))
                        .and_then(Value::as_str)
                })
                .unwrap_or("WGC / DXGI");
            let accel = avail
                .iter()
                .any(|b| b.get("accelerated").and_then(Value::as_bool).unwrap_or(false));
            (
                i18n::tr_zh_fmt_str("{{best}} ({{count}} 可用)", &[("best", &format!("{}", best)), ("count", &format!("{}", avail.len()))]),
                Some(if accel {
                    i18n::tr_zh_fmt_str("共探测 {{count}} 个采集通道 · 支持 GPU 加速", &[("count", &format!("{}", arr.len()))])
                } else {
                    i18n::tr_zh_fmt_str("共探测 {{count}} 个采集通道", &[("count", &format!("{}", arr.len()))])
                }),
            )
        } else {
            (
                i18n::tr_zh_str("自动探测 (WGC / DXGI)"),
                Some(i18n::tr_zh_str("联机后自动识别本机采集后端")),
            )
        };

        let encoders = self.rec_capabilities.get("encoders").and_then(Value::as_array);
        let (enc_val, enc_sub) = if let Some(arr) = encoders.filter(|a| !a.is_empty()) {
            let hw_list: Vec<&str> = arr
                .iter()
                .filter(|e| e.get("hardware").and_then(Value::as_bool).unwrap_or(false))
                .filter_map(|e| {
                    e.get("name")
                        .or_else(|| e.get("format"))
                        .and_then(Value::as_str)
                })
                .collect();
            if !hw_list.is_empty() {
                (
                    i18n::tr_zh_fmt_str("{{v1}} ({{count}} 个硬件)", &[("v1", &format!("{}", hw_list[0])), ("count", &format!("{}", hw_list.len()))]),
                    Some(i18n::tr_zh_fmt_str("共 {{count}} 个可用视频编码器", &[("count", &format!("{}", arr.len()))])),
                )
            } else {
                let first = arr[0]
                    .get("name")
                    .or_else(|| arr[0].get("format"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("软件编码"));
                (
                    i18n::tr_zh_fmt_str("{{first}} ({{count}} 个可用)", &[("first", &format!("{}", first)), ("count", &format!("{}", arr.len()))]),
                    Some(i18n::tr_zh_str("当前环境使用 CPU 编码回退")),
                )
            }
        } else {
            (
                i18n::tr_zh_str("自动探测 (Media Foundation)"),
                Some(i18n::tr_zh_str("支持 H.264 / H.265 / WebM / GIF")),
            )
        };

        let mut sys_devices: Vec<(String, String, bool)> = Vec::new();
        let mut mic_devices: Vec<(String, String, bool)> = Vec::new();
        if let Some(arr) = self
            .rec_capabilities
            .get("audioDevices")
            .and_then(Value::as_array)
        {
            for d in arr {
                let id = d.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                if id.is_empty() {
                    continue;
                }
                let name = d
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(&id)
                    .to_string();
                let is_def = d
                    .get("defaultDevice")
                    .or_else(|| d.get("isDefault"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if is_system_audio_device(d) {
                    sys_devices.push((id, name, is_def));
                } else {
                    mic_devices.push((id, name, is_def));
                }
            }
        }
        let total_aud = sys_devices.len() + mic_devices.len();
        let (aud_val, aud_sub) = if total_aud > 0 {
            (
                i18n::tr_zh_fmt_str("共 {{total_aud}} 台设备", &[("total_aud", &format!("{}", total_aud))]),
                Some(i18n::tr_zh_fmt_str("系统输出 {{count}} 台 · 麦克风 {{count_2}} 台", &[("count", &format!("{}", sys_devices.len())), ("count_2", &format!("{}", mic_devices.len()))])),
            )
        } else {
            (
                i18n::tr_zh_str("0 台设备"),
                Some(i18n::tr_zh_str("点击右上角重新探测音频设备")),
            )
        };

        // 组装设备选项芯片（含默认设备 + 实测设备 + 已断开兜底）
        let mut sys_opts: Vec<(String, String)> = vec![(String::new(), i18n::tr_zh_str("默认输出设备"))];
        for (id, name, is_def) in &sys_devices {
            let lbl = if *is_def {
                i18n::tr_zh_fmt_str("{{name}} · 当前默认", &[("name", &format!("{}", name))])
            } else {
                name.clone()
            };
            sys_opts.push((id.clone(), lbl));
        }
        if !sys_dev_id.is_empty() && !sys_devices.iter().any(|(id, _, _)| id == &sys_dev_id) {
            sys_opts.push((sys_dev_id.clone(), i18n::tr_zh_str("已断开设备（原选定）")));
        }

        let mut mic_opts: Vec<(String, String)> = vec![(String::new(), i18n::tr_zh_str("默认麦克风"))];
        for (id, name, is_def) in &mic_devices {
            let lbl = if *is_def {
                i18n::tr_zh_fmt_str("{{name}} · 当前默认", &[("name", &format!("{}", name))])
            } else {
                name.clone()
            };
            mic_opts.push((id.clone(), lbl));
        }
        if !mic_dev_id.is_empty() && !mic_devices.iter().any(|(id, _, _)| id == &mic_dev_id) {
            mic_opts.push((mic_dev_id.clone(), i18n::tr_zh_str("已断开麦克风（原选定）")));
        }

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：3 模式硬件快录卡 ──────────────────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("video", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("3 模式硬件加速快速录屏")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("支持自由区域、WGC 防遮挡单窗锁定或全屏录制，点击立即进入录屏准备态")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "region",
                                        i18n::tr_zh_str("区域录屏"),
                                        i18n::tr_zh_str("自由框选任意屏幕区域与比例"),
                                        "scissors",
                                        true,
                                    ),
                                    (
                                        "window",
                                        i18n::tr_zh_str("窗口录屏 (WGC 防遮挡)"),
                                        i18n::tr_zh_str("仅录制目标窗口，其他弹窗遮挡不入镜"),
                                        "app-window",
                                        false,
                                    ),
                                    (
                                        "fullscreen",
                                        i18n::tr_zh_str("全屏录屏"),
                                        i18n::tr_zh_str("高帧率硬件编码录制整块显示器"),
                                        "monitor",
                                        false,
                                    ),
                                ]
                                .into_iter()
                                .map(|(mode, title, desc, icon_name, is_accent)| {
                                    let title_toast = title.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("rec-mode-{mode}")))
                                        .flex_1()
                                        .p(px(13.0))
                                        .rounded(px(R_CARD))
                                        .bg(if is_accent {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if is_accent {
                                            pal.accent_border
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(pal.wash).border_color(pal.border_strong)
                                        })
                                        .cursor_pointer()
                                        .gap(px(5.0))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let title_cb = title_toast.clone();
                                            this.call_rpc_media_cb(
                                                "recording.startOverlay",
                                                json!({ "mode": mode }),
                                                5000,
                                                window,
                                                cx,
                                                move |view, resp, _, _| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    let err = resp
                                                        .get("error")
                                                        .and_then(Value::as_str)
                                                        .unwrap_or("");
                                                    if !ok {
                                                        if err == "recording_already_active" {
                                                            view.toast_text = Some((
                                                                i18n::tr_zh_str("当前已有录屏正在进行中，请先停止后再发起新录制"),
                                                                false,
                                                            ));
                                                        } else {
                                                            view.toast_text = Some((
                                                                friendly_backend_error(err),
                                                                true,
                                                            ));
                                                        }
                                                    } else {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str(
                                                                "已启动「{{name}}」录制浮层",
                                                                &[("name", &title_cb)],
                                                            ),
                                                            false,
                                                        ));
                                                    }
                                                },
                                            );
                                        }))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg(icon_name, 15.0).text_color(
                                                                if is_accent {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_secondary
                                                                },
                                                            ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(title),
                                                        ),
                                                )
                                                .child(
                                                    lucide_svg("play", 13.0)
                                                        .text_color(pal.text_muted),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    ),
            )
            // ── 卡片 2：硬件能力与采集通道探测 ──────────────────────────────
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .child(section_heading(i18n::tr_zh_str("录屏硬件能力与采集设备状态"), pal))
                            .child(
                                std_button("rec-refresh-caps", i18n::tr_zh_str("重新探测硬件"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw").text_start_dir())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into(
                                            "_rec_caps",
                                            "recording.getCapabilities",
                                            json!({}),
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(metric_tile(i18n::tr_zh_str("画面采集后端"), backend_val, backend_sub, true, pal))
                            .child(metric_tile(i18n::tr_zh_str("硬件视频编码器"), enc_val, enc_sub, false, pal))
                            .child(metric_tile(i18n::tr_zh_str("音频采集设备"), aud_val, aud_sub, false, pal)),
                    ),
            )
            // ── 卡片 3：双路音频设备选择与音量增益工作台 ─────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("music", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("双路音频设备选择与音量增益")),
                                    ),
                            )
                            .child(status_pill(
                                if is_gif {
                                    pal.warning
                                } else if cap_sys_audio || cap_mic_audio {
                                    pal.success
                                } else {
                                    pal.text_muted
                                },
                                if is_gif {
                                    i18n::tr_zh_str("GIF 模式不含音轨")
                                } else if cap_sys_audio && cap_mic_audio {
                                    i18n::tr_zh_str("系统声音 + 麦克风已开启")
                                } else if cap_sys_audio {
                                    i18n::tr_zh_str("系统声音已开启 · 麦克风未启用")
                                } else if cap_mic_audio {
                                    i18n::tr_zh_str("麦克风已开启 · 系统声音未启用")
                                } else {
                                    i18n::tr_zh_str("双路音频均未启用")
                                },
                                pal,
                            )),
                    )
                    .when(is_gif, |col| {
                        col.child(notice_banner(
                            "info",
                            pal.warning,
                            i18n::tr_zh_str("当前选择 GIF 动图格式，不含音轨"),
                            i18n::tr_zh_str("当前选择 GIF 动图格式，不含音轨；切换至 MP4 / WebM 后可启用系统声音与麦克风。"),
                            pal,
                        ))
                    })
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(12.0))
                            .when(is_gif, |v| v.opacity(0.46))
                            // 系统声音设备 + 增益
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .when(!is_gif && !cap_sys_audio, |v| v.opacity(0.58))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("系统声音输出设备 (WASAPI Loopback)")),
                                            )
                                            .child(micro_tag(
                                                if is_gif {
                                                    i18n::tr_zh_str("GIF 已跳过")
                                                } else if cap_sys_audio {
                                                    i18n::tr_zh_str("已启用")
                                                } else {
                                                    i18n::tr_zh_str("未启用")
                                                },
                                                !is_gif && cap_sys_audio,
                                                pal,
                                            )),
                                    )
                                    .child(
                                        h_dir().w_full().min_w_0().gap(px(6.0)).flex_wrap().children(
                                            sys_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                let active = sys_dev_id == id;
                                                let next_id = id.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("rec-sys-dev-{i}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .when(!is_gif, |chip| {
                                                    chip.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "systemAudioDeviceId",
                                                                json!(next_id),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "systemAudioDeviceId": next_id }),
                                                                i18n::tr_zh_str("已更新系统声音录制设备"),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                            }),
                                        ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("系统声音增益：")),
                                            )
                                            .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                let active = sys_vol == vol;
                                                selectable_chip(
                                                    SharedString::from(format!("rec-sys-vol-{vol}")),
                                                    format!("{vol}%"),
                                                    active,
                                                    pal,
                                                )
                                                .when(!is_gif, |chip| {
                                                    chip.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "systemAudioVolume",
                                                                json!(vol),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "systemAudioVolume": vol }),
                                                                i18n::tr_zh_fmt_str("系统声音增益已设为 {{vol}}%", &[("vol", &format!("{}", vol))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                            })),
                                    ),
                            )
                            .child(flat_divider(pal))
                            // 麦克风设备 + 增益
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .when(!is_gif && !cap_mic_audio, |v| v.opacity(0.58))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("麦克风输入设备")),
                                            )
                                            .child(micro_tag(
                                                if is_gif {
                                                    i18n::tr_zh_str("GIF 已跳过")
                                                } else if cap_mic_audio {
                                                    i18n::tr_zh_str("已启用")
                                                } else {
                                                    i18n::tr_zh_str("未启用")
                                                },
                                                !is_gif && cap_mic_audio,
                                                pal,
                                            )),
                                    )
                                    .child(
                                        h_dir().w_full().min_w_0().gap(px(6.0)).flex_wrap().children(
                                            mic_opts.into_iter().enumerate().map(|(i, (id, lbl))| {
                                                let active = mic_dev_id == id;
                                                let next_id = id.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("rec-mic-dev-{i}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .when(!is_gif, |chip| {
                                                    chip.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "microphoneDeviceId",
                                                                json!(next_id),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "microphoneDeviceId": next_id }),
                                                                i18n::tr_zh_str("已更新麦克风录制设备"),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                            }),
                                        ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("麦克风增益：")),
                                            )
                                            .children(AUDIO_VOLUME_STEPS.iter().map(|&vol| {
                                                let active = mic_vol == vol;
                                                selectable_chip(
                                                    SharedString::from(format!("rec-mic-vol-{vol}")),
                                                    format!("{vol}%"),
                                                    active,
                                                    pal,
                                                )
                                                .when(!is_gif, |chip| {
                                                    chip.on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            let dom = this
                                                                .domains
                                                                .entry("recording".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "microphoneVolume",
                                                                json!(vol),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "recording.updateSettings",
                                                                json!({ "microphoneVolume": vol }),
                                                                i18n::tr_zh_fmt_str("麦克风增益已设为 {{vol}}%", &[("vol", &format!("{}", vol))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                })
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    /// Tab 4 (`studio`): 演播室运镜 3 预设 + 截图与视频完整水印选图/变量令牌/一键同步
    fn render_capture_studio_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cap_dom = self.domains.get("capture");
        let rec_dom = self.domains.get("recording");

        let cur_zoom = rec_dom
            .and_then(|v| v.get("studioZoomFactor"))
            .and_then(Value::as_f64)
            .unwrap_or(1.32);
        let cur_pacing = rec_dom
            .and_then(|v| v.get("studioZoomPacing"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_sens = rec_dom
            .and_then(|v| v.get("studioZoomSensitivity"))
            .and_then(Value::as_f64)
            .unwrap_or(0.32);
        let cur_dim = rec_dom
            .and_then(|v| v.get("studioFocusSpotlightDim"))
            .and_then(Value::as_f64)
            .unwrap_or(0.18);
        let cur_lock = rec_dom
            .and_then(|v| v.get("studioLockCameraHold"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let cap_wm_forced = cap_dom
            .and_then(|v| v.get("watermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cap_wm_img = cap_dom
            .and_then(|v| v.get("watermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let cap_wm_text = cap_dom
            .and_then(|v| v.get("watermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {host} · {date} {time}")
            .to_string();

        let rec_wm_forced = rec_dom
            .and_then(|v| v.get("studioWatermarkPolicyForced"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let rec_wm_img = rec_dom
            .and_then(|v| v.get("studioWatermarkImagePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rec_wm_text = rec_dom
            .and_then(|v| v.get("studioWatermarkText"))
            .and_then(Value::as_str)
            .unwrap_or("{user} · {date}")
            .to_string();

        v_flex()
            .gap(px(14.0))
            // ── 卡片 1：演播室运镜强度 3 档联动预设 ──────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("演播室自动运镜强度预设（5 参数一键联动）")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("一次性同步调节放大倍率、推进节奏、触发灵敏度、聚光暗角与稳态锁镜策略")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(STUDIO_ZOOM_PRESETS.iter().map(|preset| {
                                let active = (cur_zoom - preset.factor).abs() <= 0.045
                                    && (cur_pacing - preset.pacing).abs() <= 0.045
                                    && (cur_sens - preset.sensitivity).abs() <= 0.045
                                    && (cur_dim - preset.spotlight_dim).abs() <= 0.035
                                    && cur_lock == preset.lock_hold;
                                let p = *preset;
                                v_flex()
                                    .id(SharedString::from(format!("stu-preset-{}", p.id)))
                                    .flex_1()
                                    .p(px(13.0))
                                    .rounded(px(R_CARD))
                                    .bg(if active {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border(px(if active { 1.5 } else { 1.0 }))
                                    .border_color(if active {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| {
                                        s.bg(if active { pal.accent_soft } else { pal.wash })
                                    })
                                    .cursor_pointer()
                                    .gap(px(5.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let patch = json!({
                                            "studioZoomFactor": p.factor,
                                            "studioZoomPacing": p.pacing,
                                            "studioZoomSensitivity": p.sensitivity,
                                            "studioFocusSpotlightDim": p.spotlight_dim,
                                            "studioLockCameraHold": p.lock_hold,
                                        });
                                        let dom = this
                                            .domains
                                            .entry("recording".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "studioZoomFactor", json!(p.factor));
                                        write_dotted_value(dom, "studioZoomPacing", json!(p.pacing));
                                        write_dotted_value(
                                            dom,
                                            "studioZoomSensitivity",
                                            json!(p.sensitivity),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioFocusSpotlightDim",
                                            json!(p.spotlight_dim),
                                        );
                                        write_dotted_value(
                                            dom,
                                            "studioLockCameraHold",
                                            json!(p.lock_hold),
                                        );
                                        this.invoke_host_action_and_refresh(
                                            "recording.updateSettings",
                                            patch,
                                            i18n::tr_zh_fmt_str(
                                                "已应用演播室运镜预设：{{name}}",
                                                &[("name", &i18n::tr_zh_str(p.title))],
                                            ),
                                            "capture",
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if active {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .child(i18n::tr_zh(p.title)),
                                            )
                                            .when(active, |r| {
                                                r.child(
                                                    lucide_svg("check", 14.0)
                                                        .text_color(pal.accent_text),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(p.subtitle)),
                                    )
                            })),
                    ),
            )
            // ── 卡片 2：截图水印增强工作台（选图 + 6 变量令牌 + 双行预设 + 策略锁） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("shield", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("截图水印图片与变量模板快捷工具")),
                                    ),
                            )
                            .when(cap_wm_forced, |r| {
                                r.child(status_pill(pal.warning, i18n::tr_zh_str("企业策略强制锁定"), pal))
                            }),
                    )
                    .when(cap_wm_forced, |col| {
                        col.child(notice_banner(
                            "lock",
                            pal.warning,
                            i18n::tr_zh_str("企业管理员水印策略已强制锁定"),
                            i18n::tr_zh_str("截图水印的图片、模板、样式预览与合规参数已由企业管理员策略强制锁定，无法手动修改或清空。"),
                            pal,
                        ))
                    })
                    // 图片选择行
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(10.0))
                            .when(cap_wm_forced, |v| v.opacity(0.56))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                            .child(
                                                truncated_text_with_tooltip(
                                                    "cap-wm-img-path",
                                                    if cap_wm_img.is_empty() {
                                                        i18n::tr_zh_str("水印图片：尚未选择（图片水印模式下使用）")
                                                    } else {
                                                        i18n::tr_zh_fmt_str("水印图片：{{cap_wm_img}}", &[("cap_wm_img", &format!("{}", cap_wm_img))])
                                                    },
                                                    12.2,
                                                    FontWeight::MEDIUM,
                                                    pal.text_secondary,
                                                )
                                                .flex_1(),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .child(
                                                std_button(
                                                    "cap-wm-pick-img",
                                                    i18n::tr_zh_str("选择水印图片"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .disabled(cap_wm_forced)
                                                .icon(t3k_btn_icon("folder-open"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if this
                                                        .domains
                                                        .get("capture")
                                                        .and_then(|c| c.get("watermarkPolicyForced"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        return;
                                                    }
                                                    this.call_rpc_media_cb(
                                                        "capture.pickWatermarkImage",
                                                        json!({}),
                                                        120_000,
                                                        window,
                                                        cx,
                                                        |view, resp, _, cx| {
                                                            if resp
                                                                .get("cancelled")
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(false)
                                                            {
                                                                return;
                                                            }
                                                            let path = resp
                                                                .get("path")
                                                                .and_then(Value::as_str)
                                                                .or_else(|| resp.as_str())
                                                                .map(str::trim)
                                                                .unwrap_or("")
                                                                .to_string();
                                                            if path.is_empty() {
                                                                let err = resp
                                                                    .get("error")
                                                                    .and_then(Value::as_str)
                                                                    .map(friendly_backend_error)
                                                                    .unwrap_or_else(|| i18n::tr_zh_str("未选择有效水印图片"));
                                                                view.toast_text = Some((err, true));
                                                                return;
                                                            }
                                                            let dom = view
                                                                .domains
                                                                .entry("capture".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "watermarkImagePath",
                                                                json!(path),
                                                            );
                                                            view.invoke_host_action_and_refresh(
                                                                "capture.updateSettings",
                                                                json!({ "watermarkImagePath": path }),
                                                                i18n::tr_zh_str("已更新截图水印图片路径"),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    );
                                                })),
                                            )
                                            .when(!cap_wm_img.is_empty(), |r| {
                                                r.child(
                                                    std_button(
                                                        "cap-wm-clr-img",
                                                        i18n::tr_zh_str("清除"),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .ghost()
                                                    .flex_shrink_0()
                                                    .disabled(cap_wm_forced)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        if this
                                                            .domains
                                                            .get("capture")
                                                            .and_then(|c| {
                                                                c.get("watermarkPolicyForced")
                                                            })
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(false)
                                                        {
                                                            return;
                                                        }
                                                        let dom = this
                                                            .domains
                                                            .entry("capture".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(
                                                            dom,
                                                            "watermarkImagePath",
                                                            json!(""),
                                                        );
                                                        this.invoke_host_action_and_refresh(
                                                            "capture.updateSettings",
                                                            json!({ "watermarkImagePath": "" }),
                                                            i18n::tr_zh_str("已清除截图水印图片"),
                                                            "capture",
                                                            cx,
                                                        );
                                                    })),
                                                )
                                            }),
                                    ),
                            )
                            .child(flat_divider(pal))
                            // 6 变量令牌快捷追加 + 双行预设
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(
                                        truncated_text_with_tooltip(
                                            "cap-wm-tpl-preview",
                                            i18n::tr_zh_fmt_str("当前模板：{{cap_wm_text}}", &[("cap_wm_text", &format!("{}", cap_wm_text))]),
                                            12.0,
                                            FontWeight::MEDIUM,
                                            pal.text_muted,
                                        )
                                        .w_full(),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .children(WATERMARK_TOKENS.iter().enumerate().map(
                                                |(ti, (tok, label))| {
                                                    let cur_t = cap_wm_text.clone();
                                                    let tok_s = *tok;
                                                    std_button(
                                                        SharedString::from(format!("cap-wm-tok-{ti}")),
                                                        format!("{} {}", i18n::tr_zh_str(label), ltr_isolate(tok)),
                                                        BTN_H_COMPACT,
                                                    )
                                                    .outline()
                                                    .flex_shrink_0()
                                                    .disabled(cap_wm_forced)
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if this
                                                                .domains
                                                                .get("capture")
                                                                .and_then(|c| {
                                                                    c.get("watermarkPolicyForced")
                                                                })
                                                                .and_then(Value::as_bool)
                                                                .unwrap_or(false)
                                                            {
                                                                return;
                                                            }
                                                            let next = append_watermark_token(
                                                                &cur_t, tok_s,
                                                            );
                                                            let dom = this
                                                                .domains
                                                                .entry("capture".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "watermarkText",
                                                                json!(next),
                                                            );
                                                            this.text_input_last_backend.insert(
                                                                "stu-wm-text".into(),
                                                                next.clone(),
                                                            );
                                                            if let Some(inp) = this
                                                                .text_inputs
                                                                .get("stu-wm-text")
                                                                .cloned()
                                                            {
                                                                let v = next.clone();
                                                                inp.update(cx, |s, cx| {
                                                                    s.set_value(v, window, cx)
                                                                });
                                                            }
                                                            this.invoke_host_action_and_refresh(
                                                                "capture.updateSettings",
                                                                json!({ "watermarkText": next }),
                                                                i18n::tr_zh_fmt_str("已插入水印令牌 {{tok_s}}", &[("tok_s", &format!("{}", tok_s))]),
                                                                "capture",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                },
                                            ))
                                            .child(
                                                std_button(
                                                    "cap-wm-dualline",
                                                    i18n::tr_zh_str("双行预设"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .disabled(cap_wm_forced)
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    if this
                                                        .domains
                                                        .get("capture")
                                                        .and_then(|c| c.get("watermarkPolicyForced"))
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        return;
                                                    }
                                                    let next = "{user}\\n{date} {time}".to_string();
                                                    let dom = this
                                                        .domains
                                                        .entry("capture".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "watermarkText",
                                                        json!(next),
                                                    );
                                                    this.text_input_last_backend.insert(
                                                        "stu-wm-text".into(),
                                                        next.clone(),
                                                    );
                                                    if let Some(inp) = this
                                                        .text_inputs
                                                        .get("stu-wm-text")
                                                        .cloned()
                                                    {
                                                        let v = next.clone();
                                                        inp.update(cx, |s, cx| {
                                                            s.set_value(v, window, cx)
                                                        });
                                                    }
                                                    this.invoke_host_action_and_refresh(
                                                        "capture.updateSettings",
                                                        json!({ "watermarkText": next }),
                                                        i18n::tr_zh_str("已应用双行截图水印模板"),
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    ),
                            ),
                    ),
            )
            // ── 卡片 3：演播室视频水印增强工作台（选图 + 一键从截图水印同步 + 6 令牌） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("film", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("演播室视频水印图片与快捷同步")),
                                    )
                                    .when(rec_wm_forced, |r| {
                                        r.child(status_pill(pal.warning, i18n::tr_zh_str("企业策略强制锁定"), pal))
                                    }),
                            )
                            .when(!rec_wm_forced, |r| {
                                r.child(
                                    std_button(
                                        "stu-wm-sync-cap",
                                        i18n::tr_zh_str("从截图水印一键同步"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .icon(t3k_btn_icon("repeat"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let c = this.domains.get("capture");
                                        let mode = c
                                            .and_then(|v| v.get("watermarkMode"))
                                            .and_then(Value::as_i64)
                                            .unwrap_or(2);
                                        let anchor = c
                                            .and_then(|v| v.get("watermarkAnchor"))
                                            .and_then(Value::as_i64)
                                            .unwrap_or(3)
                                            .clamp(0, 4);
                                        let text = c
                                            .and_then(|v| v.get("watermarkText"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("{user} · {host} · {date} {time}")
                                            .to_string();
                                        let img_path = c
                                            .and_then(|v| v.get("watermarkImagePath"))
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string();
                                        let scale = c
                                            .and_then(|v| v.get("watermarkScale"))
                                            .and_then(Value::as_f64)
                                            .unwrap_or(1.0);
                                        let opacity = c
                                            .and_then(|v| v.get("watermarkOpacity"))
                                            .and_then(Value::as_f64)
                                            .unwrap_or(0.16);
                                        let patch = json!({
                                            "studioWatermarkEnabled": true,
                                            "studioWatermarkMode": mode,
                                            "studioWatermarkAnchor": anchor,
                                            "studioWatermarkText": text,
                                            "studioWatermarkImagePath": img_path,
                                            "studioWatermarkScale": scale,
                                            "studioWatermarkOpacity": opacity,
                                        });
                                        let rdom = this
                                            .domains
                                            .entry("recording".to_string())
                                            .or_insert_with(|| json!({}));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkEnabled",
                                            json!(true),
                                        );
                                        write_dotted_value(rdom, "studioWatermarkMode", json!(mode));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkAnchor",
                                            json!(anchor),
                                        );
                                        write_dotted_value(rdom, "studioWatermarkText", json!(text));
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkImagePath",
                                            json!(img_path),
                                        );
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkScale",
                                            json!(scale),
                                        );
                                        write_dotted_value(
                                            rdom,
                                            "studioWatermarkOpacity",
                                            json!(opacity),
                                        );
                                        this.text_input_last_backend
                                            .insert("stu-wm-rec-text".into(), text.clone());
                                        if let Some(inp) =
                                            this.text_inputs.get("stu-wm-rec-text").cloned()
                                        {
                                            let v = text.clone();
                                            inp.update(cx, |s, cx| s.set_value(v, window, cx));
                                        }
                                        this.invoke_host_action_and_refresh(
                                            "recording.updateSettings",
                                            patch,
                                            i18n::tr_zh_str("已将截图水印的形态、位置、模板、图片、缩放与透明度同步至演播室视频"),
                                            "capture",
                                            cx,
                                        );
                                    })),
                                )
                            }),
                    )
                    .when(rec_wm_forced, |col| {
                        col.child(notice_banner(
                            "lock",
                            pal.warning,
                            i18n::tr_zh_str("企业管理员视频水印策略已强制锁定"),
                            i18n::tr_zh_str("当前演播室视频水印受企业合规策略强制保护，已锁定无法手动更改。"),
                            pal,
                        ))
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .when(rec_wm_forced, |r| r.opacity(0.56))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("image", 14.0).text_color(pal.text_muted))
                                    .child(
                                        truncated_text_with_tooltip(
                                            "stu-wm-img-path",
                                            if rec_wm_img.is_empty() {
                                                i18n::tr_zh_str("视频水印图片：尚未选择（图片水印模式下使用）")
                                            } else {
                                                i18n::tr_zh_fmt_str("视频水印图片：{{rec_wm_img}}", &[("rec_wm_img", &format!("{}", rec_wm_img))])
                                            },
                                            12.2,
                                            FontWeight::MEDIUM,
                                            pal.text_secondary,
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "stu-wm-pick-img",
                                            i18n::tr_zh_str("选择水印图片"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(rec_wm_forced)
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "capture.pickWatermarkImage",
                                                json!({}),
                                                120_000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if resp
                                                        .get("cancelled")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false)
                                                    {
                                                        return;
                                                    }
                                                    let path = resp
                                                        .get("path")
                                                        .and_then(Value::as_str)
                                                        .or_else(|| resp.as_str())
                                                        .map(str::trim)
                                                        .unwrap_or("")
                                                        .to_string();
                                                    if path.is_empty() {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("未选择有效水印图片"));
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    let dom = view
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "studioWatermarkImagePath",
                                                        json!(path),
                                                    );
                                                    view.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "studioWatermarkImagePath": path }),
                                                        i18n::tr_zh_str("已更新演播室视频水印图片"),
                                                        "capture",
                                                        cx,
                                                    );
                                                },
                                            );
                                        })),
                                    )
                                    .when(!rec_wm_img.is_empty() && !rec_wm_forced, |r| {
                                        r.child(
                                            std_button("stu-wm-clr-img", i18n::tr_zh_str("清除"), BTN_H_COMPACT)
                                                .ghost()
                                                .flex_shrink_0()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let dom = this
                                                        .domains
                                                        .entry("recording".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "studioWatermarkImagePath",
                                                        json!(""),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "recording.updateSettings",
                                                        json!({ "studioWatermarkImagePath": "" }),
                                                        i18n::tr_zh_str("已清除演播室视频水印图片"),
                                                        "capture",
                                                        cx,
                                                    );
                                                })),
                                        )
                                    }),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .when(rec_wm_forced, |v| v.opacity(0.56))
                            .child(
                                truncated_text_with_tooltip(
                                    "stu-wm-tpl-preview",
                                    i18n::tr_zh_fmt_str("当前视频模板：{{rec_wm_text}}", &[("rec_wm_text", &format!("{}", rec_wm_text))]),
                                    12.0,
                                    FontWeight::MEDIUM,
                                    pal.text_muted,
                                )
                                .w_full(),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .items_center()
                                    .children(WATERMARK_TOKENS.iter().enumerate().map(
                                        |(ti, (tok, label))| {
                                            let cur_t = rec_wm_text.clone();
                                            let tok_s = *tok;
                                            std_button(
                                                SharedString::from(format!("stu-wm-tok-{ti}")),
                                                format!("{} {}", i18n::tr_zh_str(label), ltr_isolate(tok)),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .disabled(rec_wm_forced)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let next = append_watermark_token(&cur_t, tok_s);
                                                let dom = this
                                                    .domains
                                                    .entry("recording".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "studioWatermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-rec-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-rec-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "recording.updateSettings",
                                                    json!({ "studioWatermarkText": next }),
                                                    i18n::tr_zh_fmt_str("已插入视频水印令牌 {{tok_s}}", &[("tok_s", &format!("{}", tok_s))]),
                                                    "capture",
                                                    cx,
                                                );
                                            }))
                                        },
                                    ))
                                    .child(
                                        std_button("stu-wm-dualline", i18n::tr_zh_str("双行预设"), BTN_H_COMPACT)
                                            .outline()
                                            .disabled(rec_wm_forced)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let next = "{user}\\n{date} {time}".to_string();
                                                let dom = this
                                                    .domains
                                                    .entry("recording".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "studioWatermarkText",
                                                    json!(next),
                                                );
                                                this.text_input_last_backend
                                                    .insert("stu-wm-rec-text".into(), next.clone());
                                                if let Some(inp) =
                                                    this.text_inputs.get("stu-wm-rec-text").cloned()
                                                {
                                                    let v = next.clone();
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(v, window, cx)
                                                    });
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "recording.updateSettings",
                                                    json!({ "studioWatermarkText": next }),
                                                    i18n::tr_zh_str("已应用双行视频水印模板"),
                                                    "capture",
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 3. 截图历史工作台 (history) — 真实缩略图网格 + QuickLook 直呼大图 + 因果提示 + 完整动作
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_history_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 按需补充拉取 capture 与 hotkeys 域，确保冷启直达历史页也能实时读取自动保存状态与真实截图热键
        if is_ipc_connected() {
            if !self.domains.contains_key("capture")
                && !self.ui_flags.get("hist_fetched_cap").copied().unwrap_or(false)
            {
                self.ui_flags.insert("hist_fetched_cap".into(), true);
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
            }
            if !self.domains.contains_key("hotkeys")
                && !self.ui_flags.get("hist_fetched_hk").copied().unwrap_or(false)
            {
                self.ui_flags.insert("hist_fetched_hk".into(), true);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
        }

        let shot_hotkey_label = self
            .domains
            .get("hotkeys")
            .and_then(|h| h.get("Screenshot"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let shot_trigger_phrase = match &shot_hotkey_label {
            Some(hk) => i18n::tr_zh_fmt_str("按下 {{hk}} ", &[("hk", &format!("{}", hk))]),
            None => i18n::tr_zh_str("按下截图快捷键"),
        };
        let cap_dom = self.domains.get("capture");
        let auto_copy_disabled = cap_dom
            .and_then(|c| c.get("copyToClipboard"))
            .and_then(Value::as_bool)
            == Some(false);
        let auto_save_disabled = cap_dom
            .and_then(|c| c.get("saveToFile"))
            .and_then(Value::as_bool)
            == Some(false);
        let both_outputs_disabled = auto_copy_disabled && auto_save_disabled;
        let persist_history_disabled = cap_dom
            .and_then(|c| c.get("persistHistory"))
            .and_then(Value::as_bool)
            == Some(false);

        let total_cnt = self.history_items.len();
        let starred_cnt = self
            .history_items
            .iter()
            .filter(|it| it.get("starred").and_then(Value::as_bool).unwrap_or(false))
            .count();
        let source_apps = collect_history_source_apps(&self.history_items);
        let effective_app_filter = if !self.history_app_filter.is_empty()
            && source_apps
                .iter()
                .any(|(app, _)| app.eq_ignore_ascii_case(&self.history_app_filter))
        {
            self.history_app_filter.clone()
        } else {
            String::new()
        };
        let has_active_filter = !self.history_filter.trim().is_empty()
            || self.history_starred_only
            || !effective_app_filter.is_empty();

        let filtered: Vec<(usize, Value)> = filter_history_indices(
            &self.history_items,
            &self.history_filter,
            self.history_starred_only,
            &effective_app_filter,
        )
        .into_iter()
        .filter_map(|pos| self.history_items.get(pos).cloned().map(|v| (pos, v)))
        .collect();

        let cols: usize = if is_narrow { 2 } else { 3 };
        let total_cnt_s = total_cnt.to_string();
        let starred_cnt_s = starred_cnt.to_string();
        let tab_all_lbl = fmt_bilingual(
            "全部 ({{count}})",
            "All ({{count}})",
            &[("count", total_cnt_s.as_str())],
        );
        let tab_starred_lbl = fmt_bilingual(
            "仅收藏 ({{count}})",
            "Starred ({{count}})",
            &[("count", starred_cnt_s.as_str())],
        );

        v_flex()
            .gap(px(12.0))
            // 顶部高级筛选工具栏：搜索 + 全部/仅收藏分段切换 + 刷新/清空
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(210.0))
                            .child(Input::new(self.lazy_input(super::LazyInputSlot::HistorySearch)).cleanable(true)),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_shrink_0()
                            .child(
                                segmented_item(
                                    "hist-seg-all",
                                    tab_all_lbl,
                                    !self.history_starred_only,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.history_starred_only {
                                        this.history_starred_only = false;
                                        cx.notify();
                                    }
                                })),
                            )
                            .child(
                                segmented_item(
                                    "hist-seg-starred",
                                    tab_starred_lbl,
                                    self.history_starred_only,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !this.history_starred_only {
                                        this.history_starred_only = true;
                                        cx.notify();
                                    }
                                })),
                            ),
                    )
                    .child(
                        std_button("hist-refresh", i18n::tr_zh_str("刷新历史"), BTN_H_STANDARD)
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("refresh-cw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.fetch_domain_for_page("history", cx);
                            })),
                    )
                    .child(
                        std_button("hist-clear", i18n::tr_zh_str("清空全部历史"), BTN_H_STANDARD)
                            .danger()
                            .flex_shrink_0()
                            .disabled(total_cnt == 0)
                            .icon(t3k_btn_icon("trash-2"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_confirm_modal(
                                    i18n::tr_zh_str("确认清空全部截图历史？"),
                                    i18n::tr_zh_str("将移除全部内存暂存与截图历史列表索引（已保存到本地文件夹的原图文件不会被删除）。此操作不可撤销。"),
                                    i18n::tr_zh_str("确认清空"),
                                    true,
                                    "history.clear",
                                    json!({}),
                                    i18n::tr_zh_str("已清空全部截图历史记录"),
                                    "history",
                                    cx,
                                );
                            })),
                    ),
            )
            // 来源应用动态过滤芯片条（仅当历史中存在至少 1 条非空 sourceApp 时显现）
            .when(!source_apps.is_empty(), |col| {
                let all_apps_active = effective_app_filter.is_empty();
                col.child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(6.0))
                        .flex_wrap()
                        .items_center()
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.5))
                                .items_center()
                                .child(lucide_svg("app-window", 12.5).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or("", "来源应用", "Source App")),
                                ),
                        )
                        .child(
                            selectable_chip(
                                "hist-app-all",
                                i18n::t_or_str("", "全部应用", "All Apps"),
                                all_apps_active,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.history_app_filter.is_empty() {
                                    this.history_app_filter.clear();
                                    cx.notify();
                                }
                            })),
                        )
                        .children(source_apps.iter().enumerate().map(|(ai, (app_name, cnt))| {
                            let active = !all_apps_active
                                && effective_app_filter.eq_ignore_ascii_case(app_name);
                            let app_target = app_name.clone();
                            let chip_lbl = format!("{app_name} ({cnt})");
                            h_dir()
                                .id(SharedString::from(format!("hist-app-{ai}")))
                                .h(px(BTN_H_COMPACT))
                                .max_w_full()
                                .overflow_hidden()
                                .px(px(9.0))
                                .rounded(px(R_CONTROL))
                                .gap(px(5.5))
                                .items_center()
                                .cursor_pointer()
                                .bg(if active {
                                    pal.surface_bg
                                } else {
                                    pal.control_track
                                })
                                .border_1()
                                .border_color(if active {
                                    pal.accent_border
                                } else {
                                    pal.border_hairline
                                })
                                .when(!active, |el| {
                                    el.hover(move |s| {
                                        s.bg(pal.surface_elevated)
                                            .border_color(pal.border_subtle)
                                            .text_color(pal.text_primary)
                                    })
                                })
                                .child(app_icon_badge(
                                    get_cached_process_icon(app_name),
                                    "app-window",
                                    14.0,
                                    if active { pal.accent_text } else { pal.text_muted },
                                ))
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(if active {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if active {
                                            pal.text_primary
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(chip_lbl),
                                )
                                .when(active, |el| {
                                    el.child(
                                        lucide_svg("check", 11.5)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.history_app_filter.eq_ignore_ascii_case(&app_target) {
                                        this.history_app_filter.clear();
                                    } else {
                                        this.history_app_filter = app_target.clone();
                                    }
                                    cx.notify();
                                }))
                        })),
                )
            })
            // 方案 B2 因果引导卡：
            // 1) 当「自动复制」与「自动保存」均关闭且历史为空时：说明常规确认截图不会记入历史，提供一键开启；
            // 2) 当至少开启一项输出但关闭了「重启后保留截图历史」时：说明当前为纯内存暂存模式（退出不留磁盘缓存），提供一键开启持久化。
            .when(total_cnt == 0 && both_outputs_disabled, |col| {
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_str("自动复制与自动保存均已关闭"),
                        i18n::tr_zh_str("常规确认截图当前不会记入历史（显式按 Ctrl+C 复制或另存为仍会记录）。开启任一输出开关后即可自动汇总到此历史库。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "hist-enable-autosave",
                            i18n::tr_zh_str("开启自动复制"),
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let dom = this
                                .domains
                                .entry("capture".to_string())
                                .or_insert_with(|| json!({}));
                            write_dotted_value(dom, "copyToClipboard", json!(true));
                            this.invoke_host_action_and_refresh(
                                "capture.updateSettings",
                                json!({ "copyToClipboard": true }),
                                i18n::tr_zh_str("已开启「截图完成自动复制到剪贴板」"),
                                "history",
                                cx,
                            );
                            if is_ipc_connected() {
                                this.fetch_rpc_into(
                                    "capture",
                                    "capture.getSettings",
                                    json!({}),
                                    cx,
                                );
                            }
                        })),
                    ),
                )
            })
            .when(!both_outputs_disabled && persist_history_disabled, |col| {
                col.child(
                    notice_banner(
                        "info",
                        pal.accent,
                        i18n::tr_zh_str("当前仅在本次会话内存中保留历史"),
                        i18n::tr_zh_str("「重启后保留截图历史」已关闭，退出软件后不保留任何内部磁盘缓存。如需重启找回并一键重新贴图，可随时开启。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "hist-enable-persist",
                            i18n::tr_zh_str("开启重启保留"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("check"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let dom = this
                                .domains
                                .entry("capture".to_string())
                                .or_insert_with(|| json!({}));
                            write_dotted_value(dom, "persistHistory", json!(true));
                            this.invoke_host_action_and_refresh(
                                "capture.updateSettings",
                                json!({ "persistHistory": true }),
                                i18n::tr_zh_str("已开启「重启后保留截图历史」"),
                                "history",
                                cx,
                            );
                            if is_ipc_connected() {
                                this.fetch_rpc_into(
                                    "capture",
                                    "capture.getSettings",
                                    json!({}),
                                    cx,
                                );
                            }
                        })),
                    ),
                )
            })
            // 缩略图网格主体
            .child(if filtered.is_empty() {
                elevated_card(pal)
                    .p(px(30.0))
                    .items_center()
                    .gap(px(8.0))
                    .child(lucide_svg("history", 24.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(if total_cnt == 0 {
                                i18n::tr_zh_str("暂无截图历史记录")
                            } else {
                                i18n::tr_zh_str("没有匹配当前筛选条件的截图")
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt_str("{{shot_trigger_phrase}}完成区域截图后将自动出现在此处，支持单击 QuickLook 大图预览、原坐标一键贴图、复制、另存与定位文件夹", &[("shot_trigger_phrase", &format!("{}", shot_trigger_phrase))])),
                    )
                    .when(total_cnt == 0, |c| {
                        c.child(
                            std_button("hist-try-cap", i18n::tr_zh_str("立即截图一次"), BTN_H_STANDARD)
                                .primary()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("camera"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "capture.triggerScreenshot",
                                        json!({}),
                                        i18n::tr_zh_str("已拉起区域截图"),
                                        cx,
                                    );
                                })),
                        )
                    })
                    .when(total_cnt > 0 && has_active_filter, |c| {
                        c.child(
                            std_button(
                                "hist-reset-filters",
                                i18n::t_or("", "重置筛选条件", "Reset Filters"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .flex_shrink_0()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.history_filter.clear();
                                this.history_starred_only = false;
                                this.history_app_filter.clear();
                                let search_inp =
                                    this.lazy_input(super::LazyInputSlot::HistorySearch).clone();
                                search_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                cx.notify();
                            })),
                        )
                    })
                    .into_any_element()
            } else {
                v_flex()
                    .gap(px(12.0))
                    .children(filtered.chunks(cols).enumerate().map(|(row_i, row_slice)| {
                        let pad_count = cols.saturating_sub(row_slice.len());
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(12.0))
                            .items_stretch()
                            .children(row_slice.iter().enumerate().map(|(col_i, (orig_pos, item))| {
                                let card_idx = row_i * cols + col_i;
                                let orig_pos_val = *orig_pos;
                                let meta = parse_history_entry_meta(item, orig_pos_val);
                                let id = meta.id;
                                let orig_idx = meta.index;
                                let w = meta.width;
                                let h = meta.height;
                                let ts = if meta.timestamp.is_empty() {
                                    i18n::tr_zh_str("近期截图")
                                } else {
                                    meta.timestamp.clone()
                                };
                                let fpath = meta.file_path.clone();
                                let source_app = meta.source_app.clone();
                                let window_title = meta.window_title.clone();
                                let is_starred = meta.starred;
                                let has_file_path = !fpath.is_empty();
                                let fname = if !has_file_path {
                                    i18n::tr_zh_str("内存暂存")
                                } else {
                                    file_basename(&fpath)
                                };

                                // 兼容解析 base64 / thumbnail / thumbnailBase64 / thumbnailDataUrl
                                let raw_b64 = item
                                    .get("base64")
                                    .or_else(|| item.get("thumbnail"))
                                    .or_else(|| item.get("thumbnailBase64"))
                                    .or_else(|| item.get("thumbnailDataUrl"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                let cache_key = if id > 0 {
                                    format!("id:{id}:{}", raw_b64.len())
                                } else {
                                    let head = &raw_b64[..raw_b64.len().min(24)];
                                    format!("idx:{orig_idx}:{}:{head}", raw_b64.len())
                                };
                                let decoded_thumb = decode_cached_thumbnail(&cache_key, raw_b64);
                                let disk_fallback: Option<PathBuf> =
                                    if decoded_thumb.is_none() && has_file_path {
                                        let p = Path::new(&fpath);
                                        if p.is_file() {
                                            Some(p.to_path_buf())
                                        } else {
                                            None
                                        }
                                    } else {
                                        None
                                    };

                                let has_open_key = id > 0 || orig_idx >= 0;
                                let open_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx })
                                } else {
                                    json!({ "index": orig_idx })
                                };
                                let copy_save_payload = if id > 0 {
                                    json!({ "id": id, "index": orig_idx, "path": fpath })
                                } else {
                                    json!({ "index": orig_idx, "path": fpath })
                                };
                                let edit_markup_payload = if id > 0 {
                                    json!({ "id": id })
                                } else {
                                    json!({ "id": 0, "index": orig_idx })
                                };

                                let p_open_thumb = open_payload.clone();
                                let p_open_btn = open_payload.clone();
                                let p_copy = copy_save_payload.clone();
                                let p_save = copy_save_payload.clone();
                                let p_del = open_payload;
                                let fpath_ql = fpath.clone();
                                let fpath_pin_fb2 = fpath.clone();
                                let fpath_folder = fpath.clone();
                                let fpath_display = fpath.clone();
                                let thumb_tip: SharedString = if has_file_path {
                                    i18n::tr_zh("单击 QuickLook 大图预览")
                                } else {
                                    i18n::tr_zh("内存暂存截图：单击恢复原坐标桌面贴图")
                                };
                                let star_tip: SharedString = if is_starred {
                                    i18n::t_or(
                                        "",
                                        "已收藏 · 免自动清理（点击取消收藏）",
                                        "Starred · Exempt from auto-pruning (click to unstar)",
                                    )
                                } else {
                                    i18n::t_or(
                                        "",
                                        "星标收藏（免自动清理）",
                                        "Star to keep (exempt from auto-pruning)",
                                    )
                                };
                                let star_amber = Hsla::from(rgb(0xF59E0B));
                                let star_text_col = if pal.dark {
                                    Hsla::from(rgb(0xFBBF24))
                                } else {
                                    Hsla::from(rgb(0xB45309))
                                };
                                let star_bg = if is_starred {
                                    if pal.dark {
                                        hex_alpha(0xF59E0B, 0x30)
                                    } else {
                                        hex_alpha(0xFEF3C7, 0xF4)
                                    }
                                } else {
                                    pal.surface_bg
                                };
                                let star_bd = if is_starred {
                                    hex_alpha(0xF59E0B, if pal.dark { 0x82 } else { 0x99 })
                                } else {
                                    pal.border_subtle
                                };
                                let has_context_meta =
                                    !source_app.is_empty() || !window_title.is_empty();

                                elevated_card(pal)
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .when(is_starred, |card| {
                                        card.border_color(hex_alpha(
                                            0xF59E0B,
                                            if pal.dark { 0x62 } else { 0x70 },
                                        ))
                                    })
                                    // 顶部真实缩略图画布（单击直呼原生 GPUI QuickLook 大图预览，纯内存条目回退原坐标贴图）
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("h-thumb-{card_idx}")))
                                            .relative()
                                            .w_full()
                                            .h(px(136.0))
                                            .bg(pal.surface_elevated)
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .overflow_hidden()
                                            .cursor_pointer()
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(thumb_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !fpath_ql.is_empty() {
                                                    push_host_command(
                                                        HostUiCommand::ShowQuickLook {
                                                            path: fpath_ql.clone(),
                                                            preview_only: false,
                                                        },
                                                    );
                                                } else if has_open_key {
                                                    this.invoke_host_action(
                                                        "history.open",
                                                        p_open_thumb.clone(),
                                                        i18n::tr_zh_str("已在原坐标恢复桌面贴图"),
                                                        cx,
                                                    );
                                                }
                                            }))
                                            .child(if let Some(img_arc) = decoded_thumb {
                                                img(img_arc)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else if let Some(path_buf) = disk_fallback {
                                                img(path_buf)
                                                    .w_full()
                                                    .h(px(136.0))
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else {
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(5.0))
                                                    .child(
                                                        lucide_svg("image", 24.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(if has_file_path {
                                                                i18n::tr_zh_str("单击 QuickLook 预览")
                                                            } else {
                                                                i18n::tr_zh_str("单击恢复贴图")
                                                            }),
                                                    )
                                                    .into_any_element()
                                            })
                                            // 顶部双向悬浮叠层：起始端星标收藏胶囊 + 末端分辨率胶囊（自动适配 RTL 且互不遮挡）
                                            .child(
                                                h_dir()
                                                    .absolute()
                                                    .top(px(7.0))
                                                    .left(px(7.0))
                                                    .right(px(7.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_dir()
                                                            .id(SharedString::from(format!(
                                                                "h-star-{card_idx}"
                                                            )))
                                                            .h(px(23.0))
                                                            .px(px(if is_starred { 7.5 } else { 6.5 }))
                                                            .rounded(px(99.0))
                                                            .bg(star_bg)
                                                            .border_1()
                                                            .border_color(star_bd)
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .justify_center()
                                                            .cursor_pointer()
                                                            .hover(move |s| {
                                                                s.border_color(star_amber)
                                                                    .bg(if pal.dark {
                                                                        hex_alpha(0xF59E0B, 0x38)
                                                                    } else {
                                                                        hex_alpha(0xFEF3C7, 0xFA)
                                                                    })
                                                            })
                                                            .tooltip(move |w, cx| {
                                                                Tooltip::new(star_tip.clone())
                                                                    .build(w, cx)
                                                            })
                                                            .on_mouse_down(
                                                                MouseButton::Left,
                                                                |_, _, cx| {
                                                                    cx.stop_propagation();
                                                                },
                                                            )
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let next_starred = !is_starred;
                                                                    // 1. 乐观更新本地列表，确保点击瞬间零延迟切换星标态
                                                                    let target_slot = if id > 0 {
                                                                        this.history_items
                                                                            .iter_mut()
                                                                            .find(|entry| {
                                                                                entry
                                                                                    .get("id")
                                                                                    .and_then(
                                                                                        Value::as_u64,
                                                                                    )
                                                                                    == Some(id)
                                                                            })
                                                                    } else {
                                                                        this.history_items
                                                                            .get_mut(orig_pos_val)
                                                                    };
                                                                    if let Some(Value::Object(obj)) =
                                                                        target_slot
                                                                    {
                                                                        obj.insert(
                                                                            "starred".to_string(),
                                                                            json!(next_starred),
                                                                        );
                                                                    }
                                                                    cx.notify();

                                                                    // 2. 异步持久化至 C++ 后端，失败则精确回滚
                                                                    if id > 0 {
                                                                        this.call_rpc_media_cb(
                                                                            "history.setStarred",
                                                                            json!({
                                                                                "id": id,
                                                                                "starred": next_starred
                                                                            }),
                                                                            6_000,
                                                                            window,
                                                                            cx,
                                                                            move |view, resp, _, _| {
                                                                                let ok = resp
                                                                                    .get("success")
                                                                                    .and_then(
                                                                                        Value::as_bool,
                                                                                    )
                                                                                    .unwrap_or(true);
                                                                                if !ok {
                                                                                    if let Some(
                                                                                        Value::Object(
                                                                                            obj,
                                                                                        ),
                                                                                    ) = view
                                                                                        .history_items
                                                                                        .iter_mut()
                                                                                        .find(|e| {
                                                                                            e.get("id")
                                                                                                .and_then(Value::as_u64)
                                                                                                == Some(id)
                                                                                        })
                                                                                    {
                                                                                        obj.insert(
                                                                                            "starred".to_string(),
                                                                                            json!(!next_starred),
                                                                                        );
                                                                                    }
                                                                                    let err = resp
                                                                                        .get("error")
                                                                                        .and_then(
                                                                                            Value::as_str,
                                                                                        )
                                                                                        .map(friendly_backend_error)
                                                                                        .unwrap_or_else(|| {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "更新星标收藏状态失败",
                                                                                                "Failed to update starred state",
                                                                                            )
                                                                                        });
                                                                                    view.toast_text =
                                                                                        Some((err, true));
                                                                                } else {
                                                                                    view.toast_text = Some((
                                                                                        if next_starred {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "已星标收藏（免自动清理）",
                                                                                                "Starred (exempt from auto-pruning)",
                                                                                            )
                                                                                        } else {
                                                                                            i18n::t_or_str(
                                                                                                "",
                                                                                                "已取消星标收藏",
                                                                                                "Removed from starred",
                                                                                            )
                                                                                        },
                                                                                        false,
                                                                                    ));
                                                                                }
                                                                            },
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(
                                                                lucide_svg("star", 12.5).text_color(
                                                                    if is_starred {
                                                                        star_amber
                                                                    } else {
                                                                        pal.text_muted
                                                                    },
                                                                ),
                                                            )
                                                            .when(is_starred, |badge| {
                                                                badge.child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::SEMIBOLD)
                                                                        .text_color(star_text_col)
                                                                        .child(i18n::t_or(
                                                                            "",
                                                                            "已收藏",
                                                                            "Starred",
                                                                        )),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .px(px(7.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_subtle)
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .child(
                                                                lucide_svg(
                                                                    if has_file_path { "eye" } else { "pin" },
                                                                    11.0,
                                                                )
                                                                .text_color(pal.accent_text),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .tabular_nums()
                                                                    .text_color(pal.text_primary)
                                                                    .child(format!("{w}×{h}")),
                                                            ),
                                                    ),
                                            ),
                                    )
                                    // 下半部元数据（含来源应用、完整窗口标题 Tooltip、文件路径）与 6 项快捷操作
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .p(px(10.0))
                                            .gap(px(6.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(6.0))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "h-ts-{card_idx}"
                                                            )),
                                                            ts,
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            pal.text_secondary,
                                                        )
                                                        .flex_1(),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(124.0))
                                                            .min_w_0()
                                                            .px(px(6.0))
                                                            .py(px(1.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.control_track)
                                                            .child(truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "h-fn-{card_idx}"
                                                                )),
                                                                fname,
                                                                crate::typography::TYPE_CAPTION,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )),
                                                    ),
                                            )
                                            // 来源应用微晶徽章 + 窗口标题（悬浮完整展示）
                                            .when(has_context_meta, |meta_col| {
                                                meta_col.child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(5.5))
                                                        .items_center()
                                                        .when(!source_app.is_empty(), |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .max_w(px(136.0))
                                                                    .min_w_0()
                                                                    .flex_shrink_0()
                                                                    .px(px(6.0))
                                                                    .py(px(1.5))
                                                                    .rounded(px(R_CHIP))
                                                                    .bg(pal.control_track)
                                                                    .border_1()
                                                                    .border_color(pal.border_hairline)
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("app-window", 11.0)
                                                                            .text_color(pal.accent_text),
                                                                    )
                                                                    .child(
                                                                        truncated_text_with_tooltip(
                                                                            SharedString::from(format!(
                                                                                "h-app-{card_idx}"
                                                                            )),
                                                                            source_app.clone(),
                                                                            crate::typography::TYPE_CAPTION,
                                                                            FontWeight::SEMIBOLD,
                                                                            pal.text_primary,
                                                                        )
                                                                        .flex_1(),
                                                                    ),
                                                            )
                                                        })
                                                        .when(!window_title.is_empty(), |r| {
                                                            r.child(
                                                                truncated_text_with_tooltip(
                                                                    SharedString::from(format!(
                                                                        "h-wtitle-{card_idx}"
                                                                    )),
                                                                    window_title.clone(),
                                                                    crate::typography::TYPE_CAPTION,
                                                                    FontWeight::MEDIUM,
                                                                    pal.text_secondary,
                                                                )
                                                                .flex_1(),
                                                            )
                                                        }),
                                                )
                                            })
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("folder", 11.5)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!(
                                                                "h-fpath-{card_idx}"
                                                            )),
                                                            if has_file_path {
                                                                fpath_display
                                                            } else {
                                                                i18n::tr_zh_str("仅内存暂存（尚未自动落盘）")
                                                            },
                                                            crate::typography::TYPE_CAPTION,
                                                            FontWeight::MEDIUM,
                                                            pal.text_muted,
                                                        )
                                                        .flex_1(),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .flex_wrap()
                                                    .gap(px(4.0))
                                                    .child(
                                                        h_dir()
                                                            .flex_shrink_0()
                                                            .gap(px(4.0))
                                                            .items_center()
                                                            .child(
                                                                std_button(
                                                                    SharedString::from(format!(
                                                                        "h-pin-{card_idx}"
                                                                    )),
                                                                    i18n::tr_zh_str("贴图"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("pin"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        if has_open_key {
                                                                            this.invoke_host_action(
                                                                                "history.open",
                                                                                p_open_btn.clone(),
                                                                                i18n::tr_zh_str("已在原坐标恢复桌面贴图"),
                                                                                cx,
                                                                            );
                                                                        } else if !fpath_pin_fb2.is_empty()
                                                                        {
                                                                            this.invoke_host_action(
                                                                                "capture.pinImageFile",
                                                                                json!({ "path": fpath_pin_fb2 }),
                                                                                i18n::tr_zh_str("已将历史截图贴到屏幕"),
                                                                                cx,
                                                                            );
                                                                        }
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                std_button(
                                                                    SharedString::from(format!(
                                                                        "h-edit-{card_idx}"
                                                                    )),
                                                                    i18n::t_or("", "再次标注", "Annotate"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("pencil"))
                                                                .tooltip(i18n::t_or(
                                                                    "",
                                                                    "一键打开该历史截图进入标注编辑器",
                                                                    "Reopen this screenshot in the annotation editor",
                                                                ))
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "history.editMarkup",
                                                                            edit_markup_payload.clone(),
                                                                            i18n::t_or_str(
                                                                                "",
                                                                                "已拉起该历史截图进入标注编辑",
                                                                                "Opened screenshot in annotation editor",
                                                                            ),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .flex_shrink_0()
                                                            .gap(px(3.0))
                                                            .items_center()
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-cp-{card_idx}"
                                                                    )),
                                                                    "copy",
                                                                    i18n::tr_zh_str("复制图片到剪贴板"),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.copyHistoryItem",
                                                                            p_copy.clone(),
                                                                            i18n::tr_zh_str("已将历史截图复制到剪贴板"),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .child(
                                                                icon_button(
                                                                    SharedString::from(format!(
                                                                        "h-sv-{card_idx}"
                                                                    )),
                                                                    "download",
                                                                    i18n::tr_zh_str("另存为图片文件..."),
                                                                    BTN_H_COMPACT,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action(
                                                                            "capture.saveHistoryItemAs",
                                                                            p_save.clone(),
                                                                            i18n::tr_zh_str("已保存历史截图图片"),
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                            .when(!fpath_folder.is_empty(), |r| {
                                                                r.child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "h-dir-{card_idx}"
                                                                        )),
                                                                        "folder-open",
                                                                        i18n::tr_zh_str("打开文件所在目录"),
                                                                        BTN_H_COMPACT,
                                                                    )
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.invoke_host_action(
                                                                                "system.openFolder",
                                                                                json!({ "path": fpath_folder }),
                                                                                i18n::tr_zh_str("已在文件管理器中定位截图"),
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                media_flat_trash_button(
                                                                    SharedString::from(format!(
                                                                        "h-del-{card_idx}"
                                                                    )),
                                                                    i18n::tr_zh_str("删除此条历史"),
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.invoke_host_action_and_refresh(
                                                                            "history.remove",
                                                                            p_del.clone(),
                                                                            i18n::tr_zh_str("已删除该条截图历史"),
                                                                            "history",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            ),
                                                    ),
                                            ),
                                    )
                            }))
                            .children((0..pad_count).map(|_| div().flex_1().min_w_0()))
                    }))
                    .into_any_element()
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 文本识别与翻译工作台 (ocr) — 3 子页签全真重铸
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_ocr_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        match self.active_sub_tab.as_str() {
            "recognize" => self
                .render_ocr_recognize_banner(pal, is_narrow, window, cx)
                .into_any_element(),
            "translate" => self
                .render_ocr_translate_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            "models" => self
                .render_ocr_models_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => div().into_any_element(),
        }
    }

    /// OCR Tab 1 (`recognize`): 引擎健康徽章 + 一键下载离线 PP-OCRv6 引导 + Issue #261 自定义多模态识图高定卡片
    fn render_ocr_recognize_banner(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let available = self
            .ocr_status
            .get("available")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let ms = self
            .ocr_status
            .get("modelStatus")
            .unwrap_or(&self.ocr_status);
        let deep_installed = ms.get("installed").and_then(Value::as_bool).unwrap_or(false)
            || self
                .ocr_status
                .get("deepOcrInstalled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let downloading = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let active_tier = ms
            .get("activeModelTier")
            .or_else(|| ms.get("modelTier"))
            .and_then(Value::as_str)
            .unwrap_or("mobile");
        let ocr_dom = self.domains.get("ocr");
        let engine_cfg = ocr_dom
            .and_then(|v| v.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("auto");
        let custom_vlm_enabled = ocr_dom
            .and_then(|v| v.get("customVlmEnabled"))
            .or_else(|| self.ocr_status.get("customVlmEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let custom_vlm_configured = ocr_dom
            .and_then(|v| v.get("customVlmConfigured"))
            .or_else(|| self.ocr_status.get("customVlmConfigured"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let custom_vlm_fallback = ocr_dom
            .and_then(|v| v.get("customVlmFallbackLocal"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let custom_vlm_model = ocr_dom
            .and_then(|v| v.get("customVlmModel"))
            .or_else(|| self.ocr_status.get("customVlmModel"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let effective_engine = self
            .ocr_status
            .get("effectiveEngine")
            .and_then(Value::as_str)
            .unwrap_or(if custom_vlm_enabled && custom_vlm_configured {
                "custom_vlm"
            } else if deep_installed && engine_cfg != "windows" {
                "ppocr_v4"
            } else {
                "windows"
            });
        let using_custom_vlm =
            effective_engine == "custom_vlm" || (custom_vlm_enabled && custom_vlm_configured);

        let installed_packs = ms
            .get("scriptPacks")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter(|p| p.get("installed").and_then(Value::as_bool).unwrap_or(false))
                    .count()
            })
            .unwrap_or(0);

        let using_ppocr = !using_custom_vlm && deep_installed && engine_cfg != "windows";
        let effective_label = if using_custom_vlm {
            if custom_vlm_model.is_empty() {
                i18n::t_or_str(
                    "ocr.customVlm.effectiveUnnamed",
                    "当前生效：自定义多模态识图模型",
                    "Active: Custom Multimodal Vision OCR",
                )
            } else {
                tools3000_settings_model::i18n::format_interpolated(
                    &i18n::t_or_str(
                        "ocr.customVlm.effectiveNamed",
                        "当前生效：自定义多模态识图 ({{model}})",
                        "Active: Custom Vision OCR ({{model}})",
                    ),
                    &[("model", custom_vlm_model.as_str())],
                    crate::i18n::is_rtl(),
                )
            }
        } else if using_ppocr {
            if active_tier == "server" {
                i18n::tr_zh_str("当前生效：PP-OCRv6 离线精修 (Server)")
            } else {
                i18n::tr_zh_str("当前生效：PP-OCRv6 离线高精度 (Mobile)")
            }
        } else {
            i18n::tr_zh_str("当前生效：Windows 系统内置 OCR")
        };

        let capability_tags = if using_custom_vlm {
            [
                i18n::t_or_str(
                    "ocr.customVlm.capOpenAi",
                    "OpenAI 兼容视觉接口",
                    "OpenAI-Compatible Vision API",
                ),
                i18n::t_or_str(
                    "ocr.customVlm.capComplex",
                    "手写公式与复杂排版",
                    "Handwriting, Formulas & Complex Layouts",
                ),
                if custom_vlm_fallback {
                    i18n::t_or_str(
                        "ocr.customVlm.capFallbackOn",
                        "本地 OCR 自动后备",
                        "Auto Local OCR Fallback",
                    )
                } else {
                    i18n::t_or_str(
                        "ocr.customVlm.capCloudOnly",
                        "仅自定义端点识图",
                        "Custom Endpoint Only",
                    )
                },
            ]
        } else if using_ppocr {
            [
                i18n::tr_zh_str("50+ 语言混排"),
                i18n::tr_zh_str("代码与复杂表格"),
                i18n::tr_zh_str("100% 本地零上传"),
            ]
        } else {
            [
                i18n::tr_zh_str("零额外体积"),
                i18n::tr_zh_str("系统原生离线"),
                i18n::tr_zh_str("可升级 PP-OCRv6 精修"),
            ]
        };

        let safe_cpu_banner = self.render_ocr_safe_cpu_banner("rec", &ms, pal, cx);
        let custom_vlm_card = self.render_ocr_custom_vlm_card(pal, is_narrow, window, cx);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            .when_some(safe_cpu_banner, |col, b| col.child(b))
            .child(
                gradient_hero_card(pal)
                    .p(px(18.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(14.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(260.0))
                                    .gap(px(13.0))
                                    .items_start()
                                    .child(
                                        div()
                                            .size(px(42.0))
                                            .flex_shrink_0()
                                            .rounded(px(11.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .shadow(pill_shadows(pal.dark))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("scan-text", 20.0).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(effective_label),
                                                    )
                                                    .child(status_pill(
                                                        if available || using_custom_vlm {
                                                            pal.success
                                                        } else {
                                                            pal.warning
                                                        },
                                                        if available || using_custom_vlm {
                                                            i18n::tr_zh_str("引擎就绪")
                                                        } else {
                                                            i18n::tr_zh_str("引擎不可用")
                                                        },
                                                        pal,
                                                    ))
                                                    .when(using_custom_vlm, |r| {
                                                        let lbl = if custom_vlm_model.is_empty() {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.badgeActive",
                                                                "自定义多模态识图已启用",
                                                                "Custom VLM OCR Active",
                                                            )
                                                        } else {
                                                            format!("VLM · {}", ltr_isolate(&custom_vlm_model))
                                                        };
                                                        r.child(status_pill(pal.accent, lbl, pal))
                                                    })
                                                    .when(custom_vlm_enabled && !custom_vlm_configured, |r| {
                                                        r.child(status_pill(
                                                            pal.warning,
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.badgeIncomplete",
                                                                "多模态待完善配置",
                                                                "VLM Setup Incomplete",
                                                            ),
                                                            pal,
                                                        ))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(18.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(if using_custom_vlm {
                                                        if custom_vlm_fallback {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.heroDescFallback",
                                                                "截屏识字与截图翻译将优先调用下方自定义多模态视觉接口；网络异常或超时会自动无缝回退本地 OCR",
                                                                "Screen OCR and screenshot translation prioritize your custom multimodal endpoint, seamlessly falling back to local OCR on errors or timeout",
                                                            )
                                                        } else {
                                                            i18n::t_or_str(
                                                                "ocr.customVlm.heroDescStrict",
                                                                "截屏识字与截图翻译将调用下方自定义多模态视觉接口（当前已关闭本地 OCR 自动后备）",
                                                                "Screen OCR and screenshot translation use your custom multimodal endpoint (local OCR fallback is currently off)",
                                                            )
                                                        }
                                                    } else if deep_installed {
                                                        i18n::tr_zh_fmt_str("本地离线 PP-OCRv6 已就绪（50 种常见语言 + 已装 {{installed_packs}}/4 个小语种扩展包），全程本地推理零隐私外传", &[("installed_packs", &format!("{}", installed_packs))])
                                                    } else {
                                                        i18n::tr_zh_str("下载 ~30 MB 离线 PP-OCRv6 模型，显著提升照片、海报、复杂表格与小字代码识别精度")
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .pt(px(2.0))
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .children(capability_tags.into_iter().map(|tag| {
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(tag)
                                                    })),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        std_button("ocr-rec-try-now", i18n::tr_zh_str("立即截屏识字"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("scan-text"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "capture.startOcr",
                                                    json!({}),
                                                    i18n::tr_zh_str("已启动截屏文字识别"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(if !deep_installed {
                                        std_button(
                                            "ocr-rec-dl-v6",
                                            if downloading {
                                                i18n::tr_zh_str("正在下载 PP-OCRv6...")
                                            } else {
                                                i18n::tr_zh_str("下载离线 PP-OCRv6 (~30 MB)")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.cancel_hotkey_recording(cx);
                                            this.active_sub_tab = "models".to_string();
                                            let already_dl = this
                                                .ocr_status
                                                .get("modelStatus")
                                                .unwrap_or(&this.ocr_status)
                                                .get("downloading")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false);
                                            if !already_dl {
                                                this.call_rpc_media_cb(
                                                    "ocr.downloadModel",
                                                    json!({ "tier": "mobile" }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    |view, resp, _, cx| {
                                                        if let Some(ms) = resp.get("modelStatus").cloned() {
                                                            if let Some(obj) = view.ocr_status.as_object_mut() {
                                                                obj.insert("modelStatus".into(), ms);
                                                            }
                                                        }
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已启动 PP-OCRv6 离线模型下载"),
                                                            false,
                                                        ));
                                                        view.ensure_ocr_model_poll_running(cx);
                                                    },
                                                );
                                            } else {
                                                this.ensure_ocr_model_poll_running(cx);
                                            }
                                            cx.notify();
                                        }))
                                        .into_any_element()
                                    } else {
                                        std_button("ocr-rec-goto-models", i18n::tr_zh_str("模型与语种包"), BTN_H_STANDARD)
                                            .outline()
                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_hotkey_recording(cx);
                                                this.active_sub_tab = "models".to_string();
                                                cx.notify();
                                            }))
                                            .into_any_element()
                                    }),
                            ),
                    ),
            )
            .child(custom_vlm_card)
    }

    /// Issue #261 (`@xunnv`): OCR「自定义多模态识图模型（OpenAI 兼容）」渐进式披露高定配置卡片
    fn render_ocr_custom_vlm_card(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let ocr_dom = self.domains.get("ocr");
        let enabled = ocr_dom
            .and_then(|v| v.get("customVlmEnabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let backend_base_url = ocr_dom
            .and_then(|v| v.get("customVlmBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_model = ocr_dom
            .and_then(|v| v.get("customVlmModel"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_api_key = ocr_dom
            .and_then(|v| v.get("hasCustomVlmApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let api_key_masked = ocr_dom
            .and_then(|v| v.get("customVlmApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fallback_local = ocr_dom
            .and_then(|v| v.get("customVlmFallbackLocal"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let reuse_tr_creds = ocr_dom
            .and_then(|v| v.get("customVlmReuseTranslateCreds"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let timeout_ms = clamp_custom_vlm_timeout_ms(
            ocr_dom
                .and_then(|v| v.get("customVlmTimeoutMs"))
                .and_then(Value::as_i64)
                .unwrap_or(30_000),
        );
        let timeout_sec = (timeout_ms / 1000).clamp(3, 60);
        let configured = ocr_dom
            .and_then(|v| v.get("customVlmConfigured"))
            .or_else(|| self.ocr_status.get("customVlmConfigured"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let tr_dom = self.domains.get("translate");
        let tr_oai_url = tr_dom
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let tr_has_oai_key = tr_dom
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tr_reusable_custom =
            !tr_oai_url.is_empty() && !is_bilibili_index_url(&tr_oai_url);

        let vlm_testing = *self.ui_flags.get("ocr_vlm_testing").unwrap_or(&false);
        let vlm_test_res = self.ui_values.get("ocr_vlm_test_res").cloned();

        // 仅在卡片展开时惰性创建/同步输入控件，默认关闭态零额外 InputState 内存
        let (url_inp_opt, model_inp_opt, key_inp_opt) = if enabled {
            let url_inp = self.get_or_create_input(
                "ocr-custom-vlm-url",
                "https://api.openai.com/v1",
                window,
                cx,
            );
            let model_ph = i18n::t_or_str(
                "ocr.customVlm.modelPlaceholder",
                "自由填写任意视觉模型名，如 gpt-4o-mini / qwen-vl-max / gemini-2.5-flash",
                "Enter any vision model name, e.g. gpt-4o-mini / qwen-vl-max / gemini-2.5-flash",
            );
            let model_inp =
                self.get_or_create_input("ocr-custom-vlm-model", &model_ph, window, cx);
            let key_ph = if has_api_key {
                i18n::t_or_str(
                    "ocr.customVlm.apiKeyKeepPlaceholder",
                    "留空保持已加密保存的密钥不变，或粘贴新 Key 覆盖",
                    "Leave blank to keep the encrypted key, or paste a new API key",
                )
            } else {
                i18n::t_or_str(
                    "ocr.customVlm.apiKeyPlaceholder",
                    "输入 API Key（本机 Ollama / vLLM 等本地端点可留空）",
                    "Enter API key (optional for local Ollama / vLLM endpoints)",
                )
            };
            let key_inp =
                self.get_or_create_secret_input("ocr-custom-vlm-key", &key_ph, window, cx);

            for (k, ent, bval) in [
                ("ocr-custom-vlm-url", &url_inp, backend_base_url.as_str()),
                ("ocr-custom-vlm-model", &model_inp, backend_model.as_str()),
            ] {
                let prev = self
                    .text_input_last_backend
                    .get(k)
                    .map(String::as_str)
                    .unwrap_or("");
                if prev != bval {
                    let ui_now = ent.read(cx).value().to_string();
                    if ui_now == prev || ui_now.is_empty() {
                        let nv = bval.to_string();
                        ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                    }
                    self.text_input_last_backend
                        .insert(k.to_string(), bval.to_string());
                }
            }
            (Some(url_inp), Some(model_inp), Some(key_inp))
        } else {
            (None, None, None)
        };

        let status_badge = if !enabled {
            status_pill(
                pal.text_muted,
                i18n::t_or_str(
                    "ocr.customVlm.statusOff",
                    "默认关闭 · 纯本地离线",
                    "Off · Local Offline",
                ),
                pal,
            )
        } else if configured {
            status_pill(
                pal.success,
                i18n::t_or_str(
                    "ocr.customVlm.statusActive",
                    "已启用 · 生效中",
                    "Enabled · Active",
                ),
                pal,
            )
        } else {
            status_pill(
                pal.warning,
                i18n::t_or_str(
                    "ocr.customVlm.statusPending",
                    "已开启 · 待补全配置",
                    "Enabled · Needs Setup",
                ),
                pal,
            )
        };

        elevated_card(pal)
            .w_full()
            .min_w_0()
            .p(px(16.0))
            .gap(px(12.0))
            // ── 渐进式披露顶栏：开关 + 身份标题 + 简短副标题 ──
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(240.0))
                            .gap(px(11.0))
                            .items_start()
                            .child(
                                div()
                                    .size(px(34.0))
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(if enabled { pal.accent_soft } else { pal.control_track })
                                    .border_1()
                                    .border_color(if enabled {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 16.0).text_color(if enabled {
                                        pal.accent_text
                                    } else {
                                        pal.text_secondary
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.cardTitle",
                                                        "自定义多模态识图模型（OpenAI 兼容）",
                                                        "Custom Multimodal Vision OCR (OpenAI-Compatible)",
                                                    )),
                                            )
                                            .child(status_badge),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(px(crate::typography::LH_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or(
                                                "ocr.customVlm.cardDesc",
                                                "可选接入任意 OpenAI 兼容视觉大模型（GPT-4o / Qwen-VL / Gemini / Ollama 等），强化手写体、数学公式与复杂排版识别。",
                                                "Optionally connect any OpenAI-compatible vision model (GPT-4o, Qwen-VL, Gemini, Ollama, etc.) for enhanced handwriting, formula, and complex layout OCR.",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        Switch::new("ocr-custom-vlm-enabled-sw")
                            .checked(enabled)
                            .on_change(cx.listener(|this, next, window, cx| {
                                let next_val = *next;
                                let dom = this
                                    .domains
                                    .entry("ocr".to_string())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "customVlmEnabled", json!(next_val));
                                this.call_rpc_media_cb(
                                    "ocr.updateSettings",
                                    json!({ "customVlmEnabled": next_val }),
                                    5000,
                                    window,
                                    cx,
                                    move |view, resp, _, cx| {
                                        let ok = resp
                                            .get("success")
                                            .and_then(Value::as_bool)
                                            .unwrap_or(true);
                                        if !ok {
                                            let err = resp
                                                .get("error")
                                                .and_then(Value::as_str)
                                                .map(friendly_backend_error)
                                                .unwrap_or_else(|| {
                                                    i18n::t_or_str(
                                                        "ocr.customVlm.saveFailed",
                                                        "保存自定义多模态识图配置失败",
                                                        "Failed to save custom vision OCR settings",
                                                    )
                                                });
                                            view.toast_text = Some((err, true));
                                        } else {
                                            view.toast_text = Some((
                                                if next_val {
                                                    i18n::t_or_str(
                                                        "ocr.customVlm.enabledToast",
                                                        "已开启自定义多模态识图，请确认下方接口与模型配置",
                                                        "Enabled custom multimodal vision OCR; review endpoint and model below",
                                                    )
                                                } else {
                                                    i18n::t_or_str(
                                                        "ocr.customVlm.disabledToast",
                                                        "已关闭自定义多模态识图，恢复 100% 本地离线识字",
                                                        "Disabled custom multimodal vision OCR; restored 100% local offline OCR",
                                                    )
                                                },
                                                false,
                                            ));
                                        }
                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                        view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                    },
                                );
                            })),
                    ),
            )
            // ── 展开配置面板（仅 enabled == true 时展示） ──
            .when(enabled, |card| {
                let url_inp = url_inp_opt.expect("url_inp initialized when enabled");
                let model_inp = model_inp_opt.expect("model_inp initialized when enabled");
                let key_inp = key_inp_opt.expect("key_inp initialized when enabled");

                let url_for_save = url_inp.clone();
                let model_for_save = model_inp.clone();
                let key_for_save = key_inp.clone();
                let url_for_test = url_inp.clone();
                let model_for_test = model_inp.clone();
                let key_for_test = key_inp.clone();
                let key_for_clear = key_inp.clone();

                card.child(flat_divider(pal))
                    // 1. 隐私透明提醒条（纯 Lucide 矢量图标，零 Emoji）
                    .child(notice_banner(
                        "shield",
                        pal.accent,
                        i18n::t_or_str(
                            "ocr.customVlm.privacyTitle",
                            "图像传输与隐私说明",
                            "Image Upload & Privacy Notice",
                        ),
                        i18n::t_or_str(
                            "ocr.customVlm.privacyDesc",
                            "启用后，截屏识字与截图翻译会将您选中的图像区域发送至下方配置的接口地址；关闭上方开关即立即恢复 100% 本地离线识图。",
                            "When enabled, selected capture regions are sent to your configured endpoint for OCR and screenshot translation. Turn the switch off at any time to return to 100% local offline OCR.",
                        ),
                        pal,
                    ))
                    // 2. 凭据模式：复用 AI 翻译凭据开关 + 独立凭据表单
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(12.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w(px(200.0))
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.reuseCredsTitle",
                                                        "复用 AI 翻译凭据",
                                                        "Reuse AI Translation Credentials",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_start_dir()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.reuseCredsDesc",
                                                        "自动复用「翻译引擎」页签中配置的 OpenAI 兼容接口地址与 API Key；关闭后可单独填写专用识图端点与密钥。",
                                                        "Automatically reuse the OpenAI-compatible Base URL and API key configured in the Translation tab, or turn off to configure dedicated credentials.",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        Switch::new("ocr-custom-vlm-reuse-tr-sw")
                                            .checked(reuse_tr_creds)
                                            .on_change(cx.listener(|this, next, window, cx| {
                                                let nv = *next;
                                                let dom = this
                                                    .domains
                                                    .entry("ocr".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customVlmReuseTranslateCreds",
                                                    json!(nv),
                                                );
                                                this.call_rpc_media_cb(
                                                    "ocr.updateSettings",
                                                    json!({ "customVlmReuseTranslateCreds": nv }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    move |view, _, _, cx| {
                                                        view.toast_text = Some((
                                                            if nv {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.reuseOnToast",
                                                                    "已切换为复用 AI 翻译凭据",
                                                                    "Switched to reusing AI translation credentials",
                                                                )
                                                            } else {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.reuseOffToast",
                                                                    "已切换为独立配置识图端点与密钥",
                                                                    "Switched to dedicated vision OCR endpoint and key",
                                                                )
                                                            },
                                                            false,
                                                        ));
                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                        view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                                    },
                                                );
                                            })),
                                    ),
                            )
                            // 复用态回显当前翻译端点摘要
                            .when(reuse_tr_creds, |box_c| {
                                box_c.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .px(px(10.0))
                                        .py(px(7.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(8.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(lucide_svg("link-2", 13.5).flex_shrink_0().text_color(
                                            if tr_reusable_custom { pal.success } else { pal.warning },
                                        ))
                                        .child(if tr_reusable_custom {
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::t_or(
                                                            "ocr.customVlm.reusingEndpointLabel",
                                                            "当前复用翻译接口：",
                                                            "Reusing translation endpoint:",
                                                        )),
                                                )
                                                .child(inline_code_pill(tr_oai_url.clone(), pal))
                                                .when(tr_has_oai_key, |r| {
                                                    r.child(status_pill(
                                                        pal.success,
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.reusingKeyReady",
                                                            "已复用加密 API Key",
                                                            "Reusing encrypted API key",
                                                        ),
                                                        pal,
                                                    ))
                                                })
                                                .into_any_element()
                                        } else {
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.warning)
                                                .child(i18n::t_or(
                                                    "ocr.customVlm.reuseMissingHint",
                                                    "「翻译引擎」页签尚未配置自定义 OpenAI 兼容接口地址，请先在翻译页配置，或关闭上方开关后单独填写。",
                                                    "No custom OpenAI-compatible endpoint is configured in Translation yet. Configure one there or turn off credential reuse to enter a dedicated URL below.",
                                                ))
                                                .into_any_element()
                                        }),
                                )
                            })
                            // 非复用态展示 Base URL + API Key（带 DPAPI 加密胶囊与清除密钥按钮）
                            .when(!reuse_tr_creds, |box_c| {
                                box_c
                                    .child(flat_divider(pal))
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.baseUrlLabel",
                                                        "接口地址 (Base URL)",
                                                        "Endpoint Base URL",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .child(Input::new(&url_inp).cleanable(true)),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "ocr.customVlm.apiKeyLabel",
                                                                "API Key（本机 DPAPI 加密存储）",
                                                                "API Key (Encrypted Locally via DPAPI)",
                                                            )),
                                                    )
                                                    .when(has_api_key, |r| {
                                                        r.child(
                                                            h_dir()
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(status_pill(
                                                                    pal.success,
                                                                    i18n::t_or_str(
                                                                        "ocr.customVlm.dpapiSaved",
                                                                        "已 DPAPI 加密保存",
                                                                        "Saved (DPAPI Encrypted)",
                                                                    ),
                                                                    pal,
                                                                ))
                                                                .when(!api_key_masked.is_empty(), |rr| {
                                                                    rr.child(inline_code_pill(
                                                                        api_key_masked.clone(),
                                                                        pal,
                                                                    ))
                                                                }),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .child(
                                                        div().flex_1().min_w_0().child(
                                                            Input::new(&key_inp)
                                                                .mask_toggle()
                                                                .cleanable(true),
                                                        ),
                                                    )
                                                    .when(has_api_key, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-custom-vlm-clear-key",
                                                                i18n::tr_zh_str("清除密钥"),
                                                                BTN_H_STANDARD,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    key_for_clear.update(
                                                                        cx,
                                                                        |s, cx| {
                                                                            s.set_value("", window, cx)
                                                                        },
                                                                    );
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.updateSettings",
                                                                        json!({ "clearCustomVlmApiKey": true }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, _, _, cx| {
                                                                            view.toast_text = Some((
                                                                                i18n::t_or_str(
                                                                                    "ocr.customVlm.keyClearedToast",
                                                                                    "已清除已保存的多模态识图 API Key",
                                                                                    "Cleared saved custom vision OCR API key",
                                                                                ),
                                                                                false,
                                                                            ));
                                                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    }),
                                            ),
                                    )
                            }),
                    )
                    // 3. 模型名称（完全自由文本输入，绝不写死固定下拉列表）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(4.5))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.modelLabel",
                                        "视觉模型名称（完全自由填写）",
                                        "Vision Model Name (Free-Form Input)",
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .child(Input::new(&model_inp).cleanable(true)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.modelHint",
                                        "直接填写目标服务端支持的视觉模型 ID（如 gpt-4o-mini / qwen-vl-max / gemini-2.5-flash / llava），支持云端 API 与本地 Ollama / vLLM。",
                                        "Enter any vision-capable model ID supported by your endpoint (e.g. gpt-4o-mini, qwen-vl-max, gemini-2.5-flash, llava), including cloud APIs and local Ollama / vLLM.",
                                    )),
                            ),
                    )
                    // 4. 本地 OCR 自动后备 + 请求超时控制（双栏自适应）
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(11.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.fallbackTitle",
                                                        "本地 OCR 自动后备",
                                                        "Auto Local OCR Fallback",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .text_start_dir()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.fallbackDesc",
                                                        "网络异常、超时或接口报错时自动无缝切回本地 OCR 引擎",
                                                        "Automatically falls back to local OCR on network error, timeout, or API failure",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        Switch::new("ocr-custom-vlm-fallback-sw")
                                            .checked(fallback_local)
                                            .on_change(cx.listener(|this, next, window, cx| {
                                                let nv = *next;
                                                let dom = this
                                                    .domains
                                                    .entry("ocr".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customVlmFallbackLocal",
                                                    json!(nv),
                                                );
                                                this.call_rpc_media_cb(
                                                    "ocr.updateSettings",
                                                    json!({ "customVlmFallbackLocal": nv }),
                                                    5000,
                                                    window,
                                                    cx,
                                                    move |view, _, _, cx| {
                                                        view.toast_text = Some((
                                                            if nv {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.fallbackOnToast",
                                                                    "已开启本地 OCR 自动后备保护",
                                                                    "Enabled automatic local OCR fallback",
                                                                )
                                                            } else {
                                                                i18n::t_or_str(
                                                                    "ocr.customVlm.fallbackOffToast",
                                                                    "已关闭本地 OCR 自动后备",
                                                                    "Disabled automatic local OCR fallback",
                                                                )
                                                            },
                                                            false,
                                                        ));
                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                    },
                                                );
                                            })),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(11.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_start_dir()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "ocr.customVlm.timeoutTitle",
                                                        "请求超时时间",
                                                        "Request Timeout",
                                                    )),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(
                                                        std_button("ocr-vlm-to-dec", "-", BTN_H_COMPACT)
                                                            .outline()
                                                            .disabled(timeout_sec <= 3)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                let next_ms = clamp_custom_vlm_timeout_ms(
                                                                    (timeout_sec - 5).max(3) * 1000,
                                                                );
                                                                let dom = this
                                                                    .domains
                                                                    .entry("ocr".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "customVlmTimeoutMs",
                                                                    json!(next_ms),
                                                                );
                                                                this.call_rpc_media_cb(
                                                                    "ocr.updateSettings",
                                                                    json!({ "customVlmTimeoutMs": next_ms }),
                                                                    5000,
                                                                    window,
                                                                    cx,
                                                                    |view, _, _, cx| {
                                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                    },
                                                                );
                                                            })),
                                                    )
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .h(px(BTN_H_COMPACT))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.border_hairline)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .tabular_nums()
                                                            .child(ltr_isolate(&format!("{timeout_sec}s"))),
                                                    )
                                                    .child(
                                                        std_button("ocr-vlm-to-inc", "+", BTN_H_COMPACT)
                                                            .outline()
                                                            .disabled(timeout_sec >= 60)
                                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                                let next_ms = clamp_custom_vlm_timeout_ms(
                                                                    (timeout_sec + 5).min(60) * 1000,
                                                                );
                                                                let dom = this
                                                                    .domains
                                                                    .entry("ocr".to_string())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "customVlmTimeoutMs",
                                                                    json!(next_ms),
                                                                );
                                                                this.call_rpc_media_cb(
                                                                    "ocr.updateSettings",
                                                                    json!({ "customVlmTimeoutMs": next_ms }),
                                                                    5000,
                                                                    window,
                                                                    cx,
                                                                    |view, _, _, cx| {
                                                                        view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                                    },
                                                                );
                                                            })),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .items_center()
                                            .children([10i64, 20, 30, 45, 60].into_iter().map(|sec| {
                                                let active = timeout_sec == sec;
                                                selectable_chip(
                                                    SharedString::from(format!("ocr-vlm-to-{sec}")),
                                                    format!("{sec}s"),
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    let next_ms = clamp_custom_vlm_timeout_ms(sec * 1000);
                                                    let dom = this
                                                        .domains
                                                        .entry("ocr".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "customVlmTimeoutMs",
                                                        json!(next_ms),
                                                    );
                                                    this.call_rpc_media_cb(
                                                        "ocr.updateSettings",
                                                        json!({ "customVlmTimeoutMs": next_ms }),
                                                        5000,
                                                        window,
                                                        cx,
                                                        |view, _, _, cx| {
                                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                                        },
                                                    );
                                                }))
                                            })),
                                    ),
                            ),
                    )
                    // 5. 保存配置 + 测试连接与识图（loading 防重入）
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .flex_wrap()
                            .items_center()
                            .child(
                                std_button(
                                    "ocr-custom-vlm-save",
                                    i18n::t_or(
                                        "ocr.customVlm.saveBtn",
                                        "保存多模态配置",
                                        "Save Vision OCR Settings",
                                    ),
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .icon(t3k_btn_icon("check"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let u = url_for_save.read(cx).value().trim().to_string();
                                    let m = model_for_save.read(cx).value().trim().to_string();
                                    let k = key_for_save.read(cx).value().trim().to_string();
                                    let payload = build_ocr_custom_vlm_update_payload(
                                        true,
                                        reuse_tr_creds,
                                        &u,
                                        &k,
                                        &m,
                                        fallback_local,
                                        timeout_ms,
                                    );
                                    let k_clear = key_for_save.clone();
                                    this.call_rpc_media_cb(
                                        "ocr.updateSettings",
                                        payload,
                                        6000,
                                        window,
                                        cx,
                                        move |view, resp, window, cx| {
                                            let ok = resp
                                                .get("success")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(true);
                                            if !ok {
                                                let err = resp
                                                    .get("error")
                                                    .and_then(Value::as_str)
                                                    .map(friendly_backend_error)
                                                    .unwrap_or_else(|| {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.saveFailed",
                                                            "保存自定义多模态识图配置失败",
                                                            "Failed to save custom vision OCR settings",
                                                        )
                                                    });
                                                view.toast_text = Some((err, true));
                                                return;
                                            }
                                            k_clear.update(cx, |s, cx| s.set_value("", window, cx));
                                            view.toast_text = Some((
                                                i18n::t_or_str(
                                                    "ocr.customVlm.savedToast",
                                                    "已保存自定义多模态识图配置",
                                                    "Saved custom multimodal vision OCR settings",
                                                ),
                                                false,
                                            ));
                                            view.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                                            view.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                                        },
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "ocr-custom-vlm-test",
                                    if vlm_testing {
                                        i18n::t_or(
                                            "ocr.customVlm.testingBtn",
                                            "正在测试连接与识图...",
                                            "Testing Vision OCR...",
                                        )
                                    } else {
                                        i18n::t_or(
                                            "ocr.customVlm.testBtn",
                                            "测试连接与识图",
                                            "Test Connection & OCR",
                                        )
                                    },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .disabled(vlm_testing)
                                .icon(t3k_btn_icon("zap"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if *this.ui_flags.get("ocr_vlm_testing").unwrap_or(&false) {
                                        return;
                                    }
                                    let u = url_for_test.read(cx).value().trim().to_string();
                                    let m = model_for_test.read(cx).value().trim().to_string();
                                    let k = key_for_test.read(cx).value().trim().to_string();
                                    let payload = build_ocr_custom_vlm_test_payload(
                                        reuse_tr_creds,
                                        &u,
                                        &k,
                                        &m,
                                        timeout_ms,
                                    );
                                    this.ui_flags.insert("ocr_vlm_testing".into(), true);
                                    this.ui_values.remove("ocr_vlm_test_res");
                                    cx.notify();
                                    this.call_rpc_media_cb(
                                        "ocr.testCustomVlm",
                                        payload,
                                        (timeout_ms as u64).saturating_add(8000),
                                        window,
                                        cx,
                                        |view, resp, _, _| {
                                            view.ui_flags.insert("ocr_vlm_testing".into(), false);
                                            let ok = resp
                                                .get("success")
                                                .and_then(Value::as_bool)
                                                .unwrap_or(false);
                                            let lat = resp
                                                .get("latencyMs")
                                                .and_then(Value::as_i64)
                                                .unwrap_or(0);
                                            view.ui_values
                                                .insert("ocr_vlm_test_res".into(), resp.clone());
                                            if ok {
                                                let lat_s = lat.to_string();
                                                view.toast_text = Some((
                                                    tools3000_settings_model::i18n::format_interpolated(
                                                        &i18n::t_or_str(
                                                            "ocr.customVlm.testPassToast",
                                                            "多模态识图测试通过，耗时 {{ms}} ms",
                                                            "Vision OCR test passed in {{ms}} ms",
                                                        ),
                                                        &[("ms", lat_s.as_str())],
                                                        crate::i18n::is_rtl(),
                                                    ),
                                                    false,
                                                ));
                                            } else {
                                                let err_raw = resp
                                                    .get("error")
                                                    .and_then(Value::as_str)
                                                    .filter(|s| !s.trim().is_empty())
                                                    .map(String::from)
                                                    .or_else(|| {
                                                        resp.get("errorCode")
                                                            .and_then(Value::as_str)
                                                            .filter(|s| !s.trim().is_empty())
                                                            .map(friendly_backend_error)
                                                    })
                                                    .unwrap_or_else(|| {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.testFailFallback",
                                                            "自定义多模态识图测试失败",
                                                            "Custom vision OCR test failed",
                                                        )
                                                    });
                                                view.toast_text = Some((err_raw, true));
                                            }
                                        },
                                    );
                                })),
                            ),
                    )
                    // 6. 原地实测诊断结果面板（成功：耗时/行数/坐标能力/样本预览；失败：错误码与清晰原因）
                    .when_some(vlm_test_res, |col, res| {
                        let ok = res
                            .get("success")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let latency_ms = res.get("latencyMs").and_then(Value::as_i64).unwrap_or(0);
                        let line_count = res.get("lineCount").and_then(Value::as_i64).unwrap_or(0);
                        let has_bboxes = res
                            .get("hasBboxes")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let model_used = res
                            .get("model")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let recognized = res
                            .get("recognizedText")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let err_code = res
                            .get("errorCode")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .unwrap_or("")
                            .to_string();
                        let err_text = res
                            .get("error")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .unwrap_or_else(|| {
                                if !err_code.is_empty() {
                                    friendly_backend_error(&err_code)
                                } else {
                                    i18n::t_or_str(
                                        "ocr.customVlm.testFailFallback",
                                        "自定义多模态识图测试失败",
                                        "Custom vision OCR test failed",
                                    )
                                }
                            });
                        let lines_s = line_count.to_string();
                        let lines_badge = tools3000_settings_model::i18n::format_interpolated(
                            &i18n::t_or_str(
                                "ocr.customVlm.testLineCount",
                                "识别 {{count}} 行",
                                "{{count}} lines detected",
                            ),
                            &[("count", lines_s.as_str())],
                            crate::i18n::is_rtl(),
                        );

                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(if ok { pal.border_subtle } else { pal.danger })
                                .gap(px(7.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(status_pill(
                                            if ok { pal.success } else { pal.danger },
                                            if ok {
                                                i18n::t_or_str(
                                                    "ocr.customVlm.testPassBadge",
                                                    "识图测试通过",
                                                    "OCR Test Passed",
                                                )
                                            } else {
                                                i18n::t_or_str(
                                                    "ocr.customVlm.testFailBadge",
                                                    "识图测试失败",
                                                    "OCR Test Failed",
                                                )
                                            },
                                            pal,
                                        ))
                                        .when(!model_used.is_empty(), |r| {
                                            r.child(inline_code_pill(model_used, pal))
                                        })
                                        .when(latency_ms > 0, |r| {
                                            r.child(inline_code_pill(format!("{latency_ms} ms"), pal))
                                        })
                                        .when(ok, |r| {
                                            r.child(micro_tag(lines_badge, false, pal)).child(
                                                status_pill(
                                                    if has_bboxes {
                                                        pal.success
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                    if has_bboxes {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.bboxYes",
                                                            "返回行级坐标 · 支持原位贴回翻译",
                                                            "Line bboxes returned · In-place translation ready",
                                                        )
                                                    } else {
                                                        i18n::t_or_str(
                                                            "ocr.customVlm.bboxNo",
                                                            "未返回坐标 · 自动降级纯文本展示",
                                                            "No bboxes · Auto plain-text display",
                                                        )
                                                    },
                                                    pal,
                                                ),
                                            )
                                        })
                                        .when(!ok && !err_code.is_empty(), |r| {
                                            r.child(inline_code_pill(err_code, pal))
                                        }),
                                )
                                .child(if ok {
                                    let preview = if recognized.is_empty() {
                                        i18n::t_or_str(
                                            "ocr.customVlm.testEmptySample",
                                            "接口已返回成功状态，但测试图未识别出文本内容。",
                                            "Endpoint returned success, but no text was extracted from the test image.",
                                        )
                                    } else {
                                        recognized
                                    };
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .p(px(9.0))
                                        .rounded(px(R_CHIP))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "ocr.customVlm.testSampleLabel",
                                                    "内置测试图实际识别样本：",
                                                    "Recognized sample from built-in test image:",
                                                )),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_start_dir()
                                                .font_family(cached_mono_font_family())
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .line_height(px(18.0))
                                                .text_color(pal.text_primary)
                                                .child(preview),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .line_height(px(18.0))
                                        .text_color(pal.danger)
                                        .child(err_text)
                                        .into_any_element()
                                }),
                        )
                    })
                    // 7. 工作流联动说明
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_start()
                            .child(
                                lucide_svg("info", 13.0)
                                    .flex_shrink_0()
                                    .mt(px(2.0))
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .line_height(px(17.5))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "ocr.customVlm.workflowNote",
                                        "启用后将自动接入「截屏 → 自定义识图 → 翻译 → 原位贴回」全链路；若模型未返回文字坐标，将自动平滑降级为纯文本展示。",
                                        "Once enabled, this automatically integrates with Capture -> Custom Vision OCR -> Translate -> In-place Overlay. If the model omits bounding boxes, results degrade smoothly to plain text.",
                                    )),
                            ),
                    )
            })
    }

    /// OCR Tab 2 (`translate`): 3 场景渐进式翻译通道（修复 `"free_auto"` + 免费 AI 3 档 + BYOK 5 预设 + 连通测试回显）
    fn render_ocr_translate_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tr = self.domains.get("translate");
        let raw_provider = tr
            .and_then(|v| v.get("provider"))
            .and_then(Value::as_str)
            .unwrap_or("openai")
            .to_string();
        let backend_base_url = tr
            .and_then(|v| v.get("openaiBaseUrl"))
            .and_then(Value::as_str)
            .unwrap_or(INDEX_TRANSLATE_BASE_URL)
            .to_string();
        let backend_model = tr
            .and_then(|v| v.get("openaiModel"))
            .and_then(Value::as_str)
            .unwrap_or("Index-Translate-9B")
            .to_string();
        let free_primary = tr
            .and_then(|v| v.get("freePrimary"))
            .and_then(Value::as_str)
            .unwrap_or("edge")
            .to_string();
        let has_openai_key = tr
            .and_then(|v| v.get("hasOpenaiApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let openai_masked = tr
            .and_then(|v| v.get("openaiApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_deepl_ep = tr
            .and_then(|v| v.get("deeplEndpoint"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let has_deepl_key = tr
            .and_then(|v| v.get("hasDeeplApiKey"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let deepl_masked = tr
            .and_then(|v| v.get("deeplApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_claude_url = tr
            .and_then(|v| v.get("claudeBaseUrl"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_BASE_URL)
            .to_string();
        let backend_claude_model = tr
            .and_then(|v| v.get("claudeModel"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(DEFAULT_CLAUDE_MODEL)
            .to_string();
        let has_claude_key = tr
            .and_then(|v| v.get("hasClaudeKey").or_else(|| v.get("hasClaudeApiKey")))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let claude_masked = tr
            .and_then(|v| v.get("claudeApiKeyMasked"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let active_prompt_preset = tr
            .and_then(|v| v.get("promptPreset"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("accurate")
            .to_string();
        let backend_custom_prompt = tr
            .and_then(|v| v.get("customSystemPrompt"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let backend_glossary = tr
            .and_then(|v| v.get("glossaryText"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let open_win_hotkey = self
            .domains
            .get("hotkeys")
            .and_then(|h| h.get("Open Translator"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Alt+Shift+T")
            .to_string();
        let target_lang = tr
            .and_then(|v| v.get("targetLang"))
            .and_then(Value::as_str)
            .unwrap_or("zh-Hans")
            .to_string();
        let secondary_lang = tr
            .and_then(|v| v.get("secondaryTargetLang"))
            .and_then(Value::as_str)
            .unwrap_or("en")
            .to_string();
        let timeout_sec = tr
            .and_then(|v| v.get("timeoutSec"))
            .and_then(Value::as_i64)
            .unwrap_or(15);

        // 惰性创建并自动与后端首次同步 BYOK（含 Claude）及风格/术语表输入框
        let url_inp =
            self.get_or_create_input("tr-openai-url", "https://api.openai.com/v1", window, cx);
        let model_inp = self.get_or_create_input("tr-openai-model", "gpt-4o-mini", window, cx);
        let key_inp_ph = if has_openai_key {
            i18n::tr_zh_str("留空保持已保存密钥不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 API Key（Ollama 本地无需填写）")
        };
        let key_inp = self.get_or_create_secret_input("tr-openai-key", &key_inp_ph, window, cx);
        let deepl_ep_inp = self.get_or_create_input(
            "tr-deepl-ep",
            &i18n::tr_zh_str("留空自动识别 Free / Pro（或填写自定义代理 Endpoint）"),
            window,
            cx,
        );
        let deepl_key_ph = if has_deepl_key {
            i18n::tr_zh_str("留空保持已保存 DeepL Key 不变，或粘贴新 Key 覆盖")
        } else {
            i18n::tr_zh_str("输入 DeepL Auth Key（例如 xxxx:fx）")
        };
        let deepl_key_inp = self.get_or_create_secret_input("tr-deepl-key", &deepl_key_ph, window, cx);
        let claude_url_inp = self.get_or_create_input(
            "tr-claude-url-wb",
            DEFAULT_CLAUDE_BASE_URL,
            window,
            cx,
        );
        let claude_model_inp = self.get_or_create_input(
            "tr-claude-model-wb",
            DEFAULT_CLAUDE_MODEL,
            window,
            cx,
        );
        let claude_key_ph = if has_claude_key {
            i18n::t_or_str(
                "",
                "留空保持已保存 Claude Key 不变，或粘贴新 Key 覆盖",
                "Leave blank to keep saved Claude key, or paste a new key",
            )
        } else {
            i18n::t_or_str(
                "",
                "输入 Anthropic API Key（例如 sk-ant-...）",
                "Enter Anthropic API Key (e.g. sk-ant-...)",
            )
        };
        let claude_key_inp =
            self.get_or_create_secret_input("tr-claude-key-wb", &claude_key_ph, window, cx);
        let custom_prompt_area = self.get_or_create_textarea_bilingual(
            "tr-custom-prompt-area",
            "例如：你是一名资深技术翻译专家，请保留代码块与专有名词原文，输出地道简洁的中文译文...",
            "e.g. You are a senior technical translator. Preserve code tokens and translate naturally...",
            3,
            7,
            window,
            cx,
        );
        let glossary_area = self.get_or_create_textarea_bilingual(
            "tr-glossary-area",
            "每行一条术语映射（原词 = 译词），例如：\nWorkspace = 工作区\nSnapZones = 磁吸分屏",
            "One mapping per line (Source = Target), e.g.:\nWorkspace = 工作区\nSnapZones = 磁吸分屏",
            3,
            8,
            window,
            cx,
        );

        // 当后端值首次返回或变化时同步未编辑草稿
        let sync_pairs: &[(&str, &gpui_kit::Entity<InputState>, &str)] = &[
            ("tr-openai-url", &url_inp, &backend_base_url),
            ("tr-openai-model", &model_inp, &backend_model),
            ("tr-deepl-ep", &deepl_ep_inp, &backend_deepl_ep),
            ("tr-claude-url-wb", &claude_url_inp, &backend_claude_url),
            ("tr-claude-model-wb", &claude_model_inp, &backend_claude_model),
        ];
        for (k, ent, bval) in sync_pairs {
            let prev = self
                .text_input_last_backend
                .get(*k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != *bval {
                let ui_now = ent.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = (*bval).to_string();
                    ent.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert((*k).to_string(), (*bval).to_string());
            }
        }
        for (k, area, bval) in [
            ("tr-custom-prompt-area", &custom_prompt_area, backend_custom_prompt.as_str()),
            ("tr-glossary-area", &glossary_area, backend_glossary.as_str()),
        ] {
            let prev = self
                .text_input_last_backend
                .get(k)
                .map(String::as_str)
                .unwrap_or("");
            if prev != bval {
                let ui_now = area.read(cx).value().to_string();
                if ui_now == prev || ui_now.is_empty() {
                    let nv = bval.to_string();
                    area.update(cx, |s, cx| s.set_value(nv, window, cx));
                }
                self.text_input_last_backend
                    .insert(k.to_string(), bval.to_string());
            }
        }

        let derived_mode = if raw_provider.eq_ignore_ascii_case("free_auto")
            || raw_provider.eq_ignore_ascii_case("auto_free")
            || raw_provider.eq_ignore_ascii_case("free")
        {
            "free_dual"
        } else if (raw_provider.eq_ignore_ascii_case("openai")
            || raw_provider.eq_ignore_ascii_case("openai_compatible"))
            && is_bilibili_index_url(&backend_base_url)
        {
            "free_ai"
        } else {
            "custom"
        };
        let ui_mode = self
            .ui_strings
            .get("tr_ui_mode")
            .filter(|s| !s.is_empty())
            .map(String::as_str)
            .unwrap_or(derived_mode)
            .to_string();

        let custom_sub = self
            .ui_strings
            .get("tr_custom_sub")
            .filter(|s| matches!(s.as_str(), "openai" | "deepl" | "claude"))
            .map(String::as_str)
            .unwrap_or(if raw_provider.eq_ignore_ascii_case("deepl") {
                "deepl"
            } else if raw_provider.eq_ignore_ascii_case("claude") {
                "claude"
            } else {
                "openai"
            })
            .to_string();

        let cur_url_draft = url_inp.read(cx).value().trim().to_string();
        let is_local_ollama =
            ui_mode == "custom" && custom_sub == "openai" && is_local_ollama_url(&cur_url_draft);

        let badge_text = if is_local_ollama {
            i18n::tr_zh_str("本地离线大模型 (Ollama)")
        } else if ui_mode == "free_ai" {
            i18n::tr_zh_str("公网免费 AI 翻译 (免 Key)")
        } else if ui_mode == "free_dual" {
            i18n::tr_zh_str("免配置双源通道")
        } else if custom_sub == "claude" {
            i18n::t_or_str(
                "",
                "Anthropic Claude 原生通道 (DPAPI 加密)",
                "Anthropic Claude Native (DPAPI)",
            )
        } else {
            i18n::tr_zh_str("自有 API (DPAPI 本地加密)")
        };

        let testing = self.ui_flags.get("tr_testing").copied().unwrap_or(false);
        let test_res = self.ui_values.get("tr_test_res").cloned();

        let url_for_mode = url_inp.clone();
        let model_for_mode = model_inp.clone();
        let url_for_save = url_inp.clone();
        let model_for_save = model_inp.clone();
        let key_for_save = key_inp.clone();
        let dep_for_save = deepl_ep_inp.clone();
        let dkey_for_save = deepl_key_inp.clone();
        let claude_url_for_save = claude_url_inp.clone();
        let claude_model_for_save = claude_model_inp.clone();
        let claude_key_for_save = claude_key_inp.clone();

        let url_for_test = url_inp.clone();
        let model_for_test = model_inp.clone();
        let key_for_test = key_inp.clone();
        let dep_for_test = deepl_ep_inp.clone();
        let dkey_for_test = deepl_key_inp.clone();
        let claude_url_for_test = claude_url_inp.clone();
        let claude_model_for_test = claude_model_inp.clone();
        let claude_key_for_test = claude_key_inp.clone();
        let ui_mode_for_test = ui_mode.clone();
        let custom_sub_for_test = custom_sub.clone();
        let custom_sub_for_save = custom_sub.clone();
        let glossary_line_count = glossary_area
            .read(cx)
            .value()
            .lines()
            .filter(|line| line.contains('=') && !line.trim().starts_with('#'))
            .count();

        v_flex()
            .gap(px(12.0))
            // 顶部高定快捷卡片：直开独立翻译工作台 + 实时快捷键键帽
            .child(
                gradient_hero_card(pal)
                    .p(px(14.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w(px(240.0))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(36.0))
                                            .flex_shrink_0()
                                            .rounded(px(10.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("globe", 18.0)
                                                    .text_color(pal.accent_text),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "独立多引擎对照翻译工作台",
                                                        "Standalone Multi-Engine Translator",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("下方翻译通道与互译语种同时作用于「全局划词翻译」、「无弹窗原位替换」与「截屏原位译图」。")),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(kbd_combo_compact(&open_win_hotkey, pal))
                                    .child(
                                        std_button(
                                            "tr-open-standalone-win",
                                            i18n::t_or(
                                                "",
                                                "打开独立翻译窗口",
                                                "Open Translator Window",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if is_ipc_connected() {
                                                this.invoke_host_action(
                                                    "translate.openWindow",
                                                    json!({}),
                                                    i18n::t_or_str(
                                                        "",
                                                        "已打开独立翻译窗口",
                                                        "Opened standalone translator window",
                                                    ),
                                                    cx,
                                                );
                                            } else {
                                                push_host_command(HostUiCommand::ShowTranslator {
                                                    initial_text: None,
                                                    auto_translate: false,
                                                });
                                            }
                                        })),
                                    ),
                            ),
                    ),
            )
            // 核心 3 场景通道工作台卡
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(14.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("globe", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("翻译通道与凭据工作台")),
                                    ),
                            )
                            .child(status_pill(
                                if is_local_ollama || ui_mode != "custom" {
                                    pal.success
                                } else {
                                    pal.accent
                                },
                                badge_text,
                                pal,
                            )),
                    )
                    // 3 选 1 场景卡片
                    .child(
                        div()
                            .flex()
                            .w_full()
                            .min_w_0()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir())
                            .gap(px(10.0))
                            .children(
                                [
                                    (
                                        "free_ai",
                                        "sparkles",
                                        i18n::tr_zh_str("免费 AI 翻译 (默认)"),
                                        i18n::tr_zh_str("Bilibili Index-Translate · 免 Key 开箱即用，译文自然"),
                                    ),
                                    (
                                        "free_dual",
                                        "zap",
                                        i18n::tr_zh_str("免费极速双源"),
                                        i18n::tr_zh_str("Microsoft Edge / Google 免费双通道自动故障切换"),
                                    ),
                                    (
                                        "custom",
                                        "lock",
                                        i18n::tr_zh_str("自有 API / 本地模型"),
                                        i18n::t_or_str(
                                            "",
                                            "接入 OpenAI / Claude / DeepSeek / Gemini / DeepL 或本地 Ollama",
                                            "Connect OpenAI / Claude / DeepSeek / Gemini / DeepL or local Ollama",
                                        ),
                                    ),
                                ]
                                .into_iter()
                                .map(|(mid, ic, title, desc)| {
                                    let active = ui_mode == mid;
                                    let u_m = url_for_mode.clone();
                                    let m_m = model_for_mode.clone();
                                    let cur_raw_prov = raw_provider.clone();
                                    v_flex()
                                        .id(SharedString::from(format!("tr-scene-{mid}")))
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .p(px(12.0))
                                        .rounded(px(R_CARD))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border(px(if active { 1.5 } else { 1.0 }))
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .hover(move |s| {
                                            s.bg(if active { pal.accent_soft } else { pal.wash })
                                        })
                                        .cursor_pointer()
                                        .gap(px(4.5))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.ui_values.remove("tr_test_res");
                                            this.ui_strings
                                                .insert("tr_ui_mode".into(), mid.to_string());
                                            match mid {
                                                "free_ai" => {
                                                    let cur_m =
                                                        m_m.read(cx).value().trim().to_string();
                                                    let pref_m = if INDEX_TRANSLATE_MODELS
                                                        .iter()
                                                        .any(|(id, _, _)| *id == cur_m)
                                                    {
                                                        cur_m
                                                    } else {
                                                        "Index-Translate-9B".to_string()
                                                    };
                                                    u_m.update(cx, |s, cx| {
                                                        s.set_value(
                                                            INDEX_TRANSLATE_BASE_URL,
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                    m_m.update(cx, |s, cx| {
                                                        s.set_value(pref_m.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(INDEX_TRANSLATE_BASE_URL),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(pref_m),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                            "openaiModel": pref_m,
                                                        }),
                                                        i18n::tr_zh_str("已切换为免费 AI 翻译 (Index-Translate)"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                "free_dual" => {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("free_auto"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "free_auto" }),
                                                        i18n::tr_zh_str("已切换为免费聚合（自动兜底）双源通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                                _ => {
                                                    if cur_raw_prov.eq_ignore_ascii_case("deepl") {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "deepl".into(),
                                                        );
                                                    } else if cur_raw_prov
                                                        .eq_ignore_ascii_case("claude")
                                                    {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "claude".into(),
                                                        );
                                                    } else {
                                                        this.ui_strings.insert(
                                                            "tr_custom_sub".into(),
                                                            "openai".into(),
                                                        );
                                                        let u_now =
                                                            u_m.read(cx).value().trim().to_string();
                                                        if u_now.is_empty()
                                                            || is_bilibili_index_url(&u_now)
                                                        {
                                                            u_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "https://api.openai.com/v1",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            m_m.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    "gpt-4o-mini",
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                        }
                                                    }
                                                    cx.notify();
                                                }
                                            }
                                        }))
                                        .child(
                                            h_dir()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 14.0).text_color(
                                                            if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            },
                                                        ))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(if active {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_primary
                                                                })
                                                                .child(title),
                                                        ),
                                                )
                                                .when(active, |r| {
                                                    r.child(
                                                        lucide_svg("check", 13.5)
                                                            .text_color(pal.accent_text),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(desc),
                                        )
                                }),
                            ),
                    )
                    // ── 场景 1 展开：免费 AI 3 档模型选择 ──────────────────────
                    .when(ui_mode == "free_ai", |col| {
                        let m_sel = model_inp.clone();
                        col.child(
                            v_flex()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(9.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("选择免费 AI 模型档位（Bilibili Index-Translate）")),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .w_full()
                                        .min_w_0()
                                        .when(is_narrow, |d| d.flex_col())
                                        .when(!is_narrow, |d| d.flex_row_dir())
                                        .gap(px(8.0))
                                        .children(INDEX_TRANSLATE_MODELS.iter().map(
                                            |(mid, lbl, desc)| {
                                                let active = backend_model
                                                    .eq_ignore_ascii_case(mid);
                                                let mid_s = (*mid).to_string();
                                                let m_c = m_sel.clone();
                                                v_flex()
                                                    .id(SharedString::from(format!("tr-idx-{mid}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .p(px(10.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.surface_bg)
                                                    .border(px(if active { 1.5 } else { 1.0 }))
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_subtle
                                                    })
                                                    .hover(move |s| s.bg(pal.wash))
                                                    .cursor_pointer()
                                                    .gap(px(3.0))
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            this.ui_values.remove("tr_test_res");
                                                            m_c.update(cx, |s, cx| {
                                                                s.set_value(
                                                                    mid_s.clone(),
                                                                    window,
                                                                    cx,
                                                                )
                                                            });
                                                            let dom = this
                                                                .domains
                                                                .entry("translate".to_string())
                                                                .or_insert_with(|| json!({}));
                                                            write_dotted_value(
                                                                dom,
                                                                "provider",
                                                                json!("openai"),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiBaseUrl",
                                                                json!(INDEX_TRANSLATE_BASE_URL),
                                                            );
                                                            write_dotted_value(
                                                                dom,
                                                                "openaiModel",
                                                                json!(mid_s),
                                                            );
                                                            this.invoke_host_action_and_refresh(
                                                                "translate.updateSettings",
                                                                json!({
                                                                    "provider": "openai",
                                                                    "openaiBaseUrl": INDEX_TRANSLATE_BASE_URL,
                                                                    "openaiModel": mid_s,
                                                                }),
                                                                i18n::tr_zh_fmt_str(
                                                                    "已切换免费 AI 模型：{{model}}",
                                                                    &[("model", &i18n::tr_zh_str(lbl))],
                                                                ),
                                                                "ocr",
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .justify_between()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(if active {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_primary
                                                                    })
                                                                    .child(i18n::tr_zh(*lbl)),
                                                            )
                                                            .when(active, |r| {
                                                                r.child(
                                                                    lucide_svg("check", 12.5)
                                                                        .text_color(pal.accent_text),
                                                                )
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh(*desc)),
                                                    )
                                            },
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("公共免 Key 服务如遇高峰拥堵将自动回退至免费双源引擎，无需手动干预。")),
                                ),
                        )
                    })
                    // ── 场景 2 展开：免费极速双源首选线路 ──────────────────────
                    .when(ui_mode == "free_dual", |col| {
                        col.child(
                            h_dir()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(2.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("优先尝试引擎（失败自动秒切备用源）")),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("当前通道：免费聚合（自动兜底），免配置并支持 Edge / Google 双源容灾切换")),
                                        ),
                                )
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "tr-dual-edge",
                                                i18n::tr_zh_str("Microsoft Edge 优先"),
                                                free_primary.eq_ignore_ascii_case("edge"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("edge"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "edge"
                                                    }),
                                                    i18n::tr_zh_str("已设 Edge 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "tr-dual-google",
                                                i18n::tr_zh_str("Google 优先"),
                                                free_primary.eq_ignore_ascii_case("google"),
                                                26.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "provider",
                                                    json!("free_auto"),
                                                );
                                                write_dotted_value(
                                                    dom,
                                                    "freePrimary",
                                                    json!("google"),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "provider": "free_auto",
                                                        "freePrimary": "google"
                                                    }),
                                                    i18n::tr_zh_str("已设 Google 为免费双源优先引擎"),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                ),
                        )
                    })
                    // ── 场景 3 展开：自有 API / 本地模型 (BYOK 5 预设 + 表单) ──
                    .when(ui_mode == "custom", |col| {
                        col.child(
                            v_flex()
                                .p(px(14.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(11.0))
                                // 5 大一键预设芯片
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::tr_zh_str("一键预设：")),
                                        )
                                        .children(TRANSLATE_BYOK_PRESETS.iter().map(|pre| {
                                            let active = if pre.kind == "deepl" {
                                                custom_sub == "deepl"
                                            } else if pre.kind == "claude" {
                                                custom_sub == "claude"
                                            } else {
                                                custom_sub == "openai"
                                                    && cur_url_draft
                                                        .eq_ignore_ascii_case(pre.base_url)
                                            };
                                            let p = *pre;
                                            let u_p = url_inp.clone();
                                            let m_p = model_inp.clone();
                                            let cu_p = claude_url_inp.clone();
                                            let cm_p = claude_model_inp.clone();
                                            selectable_chip(
                                                SharedString::from(format!("tr-byok-{}", p.id)),
                                                i18n::t_or_str("", p.label_zh, p.label_en),
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_values.remove("tr_test_res");
                                                this.ui_strings
                                                    .insert("tr_ui_mode".into(), "custom".into());
                                                this.ui_strings.insert(
                                                    "tr_custom_sub".into(),
                                                    p.kind.to_string(),
                                                );
                                                if p.kind == "deepl" {
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("deepl"),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({ "provider": "deepl" }),
                                                        i18n::tr_zh_str("已切换至 DeepL 专业翻译通道"),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else if p.kind == "claude" {
                                                    let cur_cu = cu_p.read(cx).value().trim().to_string();
                                                    let eff_cu = if cur_cu.is_empty() {
                                                        p.base_url.to_string()
                                                    } else {
                                                        cur_cu
                                                    };
                                                    let cur_cm = cm_p.read(cx).value().trim().to_string();
                                                    let eff_cm = if cur_cm.is_empty() {
                                                        p.model.to_string()
                                                    } else {
                                                        cur_cm
                                                    };
                                                    cu_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cu.clone(), window, cx)
                                                    });
                                                    cm_p.update(cx, |s, cx| {
                                                        s.set_value(eff_cm.clone(), window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(dom, "provider", json!("claude"));
                                                    write_dotted_value(dom, "claudeBaseUrl", json!(eff_cu));
                                                    write_dotted_value(dom, "claudeModel", json!(eff_cm));
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "claude",
                                                            "claudeBaseUrl": eff_cu,
                                                            "claudeModel": eff_cm,
                                                        }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已切换至 Anthropic Claude 原生通道",
                                                            "Switched to native Anthropic Claude provider",
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                } else {
                                                    u_p.update(cx, |s, cx| {
                                                        s.set_value(p.base_url, window, cx)
                                                    });
                                                    m_p.update(cx, |s, cx| {
                                                        s.set_value(p.model, window, cx)
                                                    });
                                                    let dom = this
                                                        .domains
                                                        .entry("translate".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "provider",
                                                        json!("openai"),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiBaseUrl",
                                                        json!(p.base_url),
                                                    );
                                                    write_dotted_value(
                                                        dom,
                                                        "openaiModel",
                                                        json!(p.model),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "translate.updateSettings",
                                                        json!({
                                                            "provider": "openai",
                                                            "openaiBaseUrl": p.base_url,
                                                            "openaiModel": p.model,
                                                        }),
                                                        i18n::tr_zh_fmt_str(
                                                            "已应用 {{name}} 预设参数",
                                                            &[("name", &i18n::t_or_str("", p.label_zh, p.label_en))],
                                                        ),
                                                        "ocr",
                                                        cx,
                                                    );
                                                }
                                            }))
                                        })),
                                )
                                // OpenAI 兼容 / Claude 原生 / DeepL 具体表单
                                .child(if custom_sub == "claude" {
                                    let cur_claude_model_draft =
                                        claude_model_inp.read(cx).value().trim().to_string();
                                    let cm_preset_inp = claude_model_inp.clone();
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 接口地址 (Base URL)",
                                                                    "Claude API Base URL",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude 模型名称",
                                                                    "Claude Model",
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&claude_model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::t_or(
                                                            "",
                                                            "推荐模型：",
                                                            "Presets:",
                                                        )),
                                                )
                                                .children(CLAUDE_MODEL_PRESETS.iter().map(|&(mid, lzh, len)| {
                                                    let active = cur_claude_model_draft
                                                        .eq_ignore_ascii_case(mid);
                                                    let m_inp_c = cm_preset_inp.clone();
                                                    selectable_chip(
                                                        SharedString::from(format!("tr-claude-m-{mid}")),
                                                        i18n::t_or_str("", lzh, len),
                                                        active,
                                                        pal,
                                                    )
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        m_inp_c.update(cx, |s, cx| s.set_value(mid, window, cx));
                                                        let dom = this
                                                            .domains
                                                            .entry("translate".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        write_dotted_value(dom, "claudeModel", json!(mid));
                                                        this.invoke_host_action_and_refresh(
                                                            "translate.updateSettings",
                                                            json!({ "provider": "claude", "claudeModel": mid }),
                                                            i18n::t_or_str(
                                                                "",
                                                                "已切换 Claude 模型预设",
                                                                "Updated Claude model preset",
                                                            ),
                                                            "ocr",
                                                            cx,
                                                        );
                                                    }))
                                                })),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::t_or(
                                                                    "",
                                                                    "Claude API Key（本机 DPAPI 加密存储）",
                                                                    "Claude API Key (DPAPI Encrypted)",
                                                                )),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !claude_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                claude_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&claude_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_claude_key, |r| {
                                                            let ck_clr = claude_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-claude-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        ck_clr.update(cx, |s, cx| {
                                                                            s.set_value("", window, cx)
                                                                        });
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearClaudeApiKey": true }),
                                                                            i18n::t_or_str(
                                                                                "",
                                                                                "已清除已保存的 Claude API Key",
                                                                                "Cleared saved Claude API key",
                                                                            ),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else if custom_sub == "openai" {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .flex()
                                                .when(is_narrow, |d| d.flex_col())
                                                .when(!is_narrow, |d| d.flex_row_dir())
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("接口地址 (API Base URL)")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&url_inp).cleanable(true)),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(4.0))
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("模型名称")),
                                                        )
                                                        .child(
                                                            div()
                                                                .w_full()
                                                                .min_w_0()
                                                                .child(Input::new(&model_inp).cleanable(true)),
                                                        ),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("API Key（本机加密存储）")),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !openai_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                openai_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_openai_key, |r| {
                                                            let k_clr = key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-oai-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        k_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearOpenaiApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 OpenAI API Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(9.0))
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .flex_wrap()
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh_str("DeepL 授权密钥（本机加密存储）")),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            r.child(
                                                                h_dir()
                                                                    .gap(px(4.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg("shield", 12.5)
                                                                            .text_color(pal.success),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::MEDIUM)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::tr_zh_str("已安全存储")),
                                                                    )
                                                                    .when(
                                                                        !deepl_masked.is_empty(),
                                                                        |rr| {
                                                                            rr.child(inline_code_pill(
                                                                                deepl_masked.clone(),
                                                                                pal,
                                                                            ))
                                                                        },
                                                                    ),
                                                            )
                                                        }),
                                                )
                                                .child(
                                                    h_dir()
                                                        .w_full()
                                                        .min_w_0()
                                                        .gap(px(8.0))
                                                        .items_center()
                                                        .child(
                                                            div().flex_1().min_w_0().child(
                                                                Input::new(&deepl_key_inp)
                                                                    .mask_toggle()
                                                                    .cleanable(true),
                                                            ),
                                                        )
                                                        .when(has_deepl_key, |r| {
                                                            let dk_clr = deepl_key_inp.clone();
                                                            r.child(
                                                                std_button(
                                                                    "tr-clr-dl-key",
                                                                    i18n::tr_zh_str("清除密钥"),
                                                                    BTN_H_STANDARD,
                                                                )
                                                                .outline()
                                                                .flex_shrink_0()
                                                                .icon(t3k_btn_icon("trash-2"))
                                                                .on_click(cx.listener(
                                                                    move |this, _, window, cx| {
                                                                        dk_clr.update(
                                                                            cx,
                                                                            |s, cx| {
                                                                                s.set_value(
                                                                                    "", window, cx,
                                                                                )
                                                                            },
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "translate.updateSettings",
                                                                            json!({ "clearDeeplApiKey": true }),
                                                                            i18n::tr_zh_str("已清除已保存的 DeepL Key"),
                                                                            "ocr",
                                                                            cx,
                                                                        );
                                                                    },
                                                                )),
                                                            )
                                                        }),
                                                ),
                                        )
                                        .child(
                                            v_flex()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("DeepL 接口地址（可选，留空自动识别免费版 / 专业版）")),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .child(Input::new(&deepl_ep_inp).cleanable(true)),
                                                ),
                                        )
                                        .into_any_element()
                                }),
                        )
                    })
                    // ── 底部固定操作栏（保存凭据 + 增强连通性测试 + 原地回显卡片） ──
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(flat_divider(pal))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(ui_mode == "custom", |r| {
                                        r.child(
                                            std_button(
                                                "tr-save-byok",
                                                i18n::tr_zh_str("保存凭据与配置"),
                                                BTN_H_STANDARD,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let payload = if custom_sub_for_save == "claude" {
                                                    let u = claude_url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = claude_model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = claude_key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("claude"));
                                                    obj.insert(
                                                        "claudeBaseUrl".into(),
                                                        json!(if u.is_empty() {
                                                            DEFAULT_CLAUDE_BASE_URL.to_string()
                                                        } else {
                                                            u
                                                        }),
                                                    );
                                                    obj.insert(
                                                        "claudeModel".into(),
                                                        json!(if m.is_empty() {
                                                            DEFAULT_CLAUDE_MODEL.to_string()
                                                        } else {
                                                            m
                                                        }),
                                                    );
                                                    if !k.is_empty() {
                                                        obj.insert("claudeApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else if custom_sub_for_save == "openai" {
                                                    let u = url_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let m = model_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = key_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("openai"));
                                                    obj.insert("openaiBaseUrl".into(), json!(u));
                                                    obj.insert("openaiModel".into(), json!(m));
                                                    if !k.is_empty() {
                                                        obj.insert("openaiApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                } else {
                                                    let ep = dep_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let k = dkey_for_save
                                                        .read(cx)
                                                        .value()
                                                        .trim()
                                                        .to_string();
                                                    let mut obj = serde_json::Map::new();
                                                    obj.insert("provider".into(), json!("deepl"));
                                                    obj.insert("deeplEndpoint".into(), json!(ep));
                                                    if !k.is_empty() {
                                                        obj.insert("deeplApiKey".into(), json!(k));
                                                    }
                                                    Value::Object(obj)
                                                };
                                                let k_clear = key_for_save.clone();
                                                let dk_clear = dkey_for_save.clone();
                                                let ck_clear = claude_key_for_save.clone();
                                                this.call_rpc_media_cb(
                                                    "translate.updateSettings",
                                                    payload,
                                                    6000,
                                                    window,
                                                    cx,
                                                    move |view, resp, window, cx| {
                                                        let ok = resp
                                                            .get("success")
                                                            .and_then(Value::as_bool)
                                                            .unwrap_or(true);
                                                        if !ok {
                                                            let err = resp
                                                                .get("error")
                                                                .and_then(Value::as_str)
                                                                .map(friendly_backend_error)
                                                                .unwrap_or_else(|| i18n::tr_zh_str("保存翻译凭据失败"));
                                                            view.toast_text = Some((err, true));
                                                            return;
                                                        }
                                                        if let Some(s) = resp.get("settings") {
                                                            view.domains
                                                                .insert("translate".into(), s.clone());
                                                        }
                                                        k_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        dk_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        ck_clear.update(cx, |s, cx| {
                                                            s.set_value("", window, cx)
                                                        });
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_str("已保存翻译凭据与通道配置"),
                                                            false,
                                                        ));
                                                        view.fetch_domain_for_page("ocr", cx);
                                                    },
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "tr-test-conn",
                                            if testing {
                                                i18n::tr_zh_str("正在探测翻译连通性...")
                                            } else {
                                                i18n::tr_zh_str("测试翻译连通性")
                                            },
                                            BTN_H_STANDARD,
                                        )
                                        .when(ui_mode != "custom", |b| b.primary())
                                        .when(ui_mode == "custom", |b| b.outline())
                                        .disabled(testing)
                                        .icon(t3k_btn_icon("zap"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let eff_provider = match ui_mode_for_test.as_str() {
                                                "free_dual" => "free_auto",
                                                "free_ai" => "openai",
                                                _ => custom_sub_for_test.as_str(),
                                            };
                                            let mut cand = serde_json::Map::new();
                                            cand.insert("provider".into(), json!(eff_provider));
                                            cand.insert("targetLang".into(), json!(target_lang));
                                            cand.insert(
                                                "secondaryTargetLang".into(),
                                                json!(secondary_lang),
                                            );
                                            cand.insert("freePrimary".into(), json!(free_primary));
                                            cand.insert("timeoutSec".into(), json!(timeout_sec));
                                            if eff_provider == "openai" {
                                                let u = if ui_mode_for_test == "free_ai" {
                                                    INDEX_TRANSLATE_BASE_URL.to_string()
                                                } else {
                                                    url_for_test.read(cx).value().trim().to_string()
                                                };
                                                let m = model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("openaiBaseUrl".into(), json!(u));
                                                cand.insert("openaiModel".into(), json!(m));
                                                let k =
                                                    key_for_test.read(cx).value().trim().to_string();
                                                if ui_mode_for_test == "custom" && !k.is_empty() {
                                                    cand.insert("openaiApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "claude" {
                                                let u = claude_url_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                let m = claude_model_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert(
                                                    "claudeBaseUrl".into(),
                                                    json!(if u.is_empty() {
                                                        DEFAULT_CLAUDE_BASE_URL.to_string()
                                                    } else {
                                                        u
                                                    }),
                                                );
                                                cand.insert(
                                                    "claudeModel".into(),
                                                    json!(if m.is_empty() {
                                                        DEFAULT_CLAUDE_MODEL.to_string()
                                                    } else {
                                                        m
                                                    }),
                                                );
                                                let k = claude_key_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("claudeApiKey".into(), json!(k));
                                                }
                                            } else if eff_provider == "deepl" {
                                                let ep = dep_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                cand.insert("deeplEndpoint".into(), json!(ep));
                                                let k = dkey_for_test
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !k.is_empty() {
                                                    cand.insert("deeplApiKey".into(), json!(k));
                                                }
                                            }
                                            this.ui_flags.insert("tr_testing".into(), true);
                                            this.ui_values.remove("tr_test_res");
                                            cx.notify();
                                            this.call_rpc_media_cb(
                                                "translate.testConnection",
                                                Value::Object(cand),
                                                (timeout_sec.max(5) as u64 + 5) * 1000,
                                                window,
                                                cx,
                                                |view, resp, _, _| {
                                                    view.ui_flags
                                                        .insert("tr_testing".into(), false);
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    let ms = resp
                                                        .get("elapsedMs")
                                                        .and_then(Value::as_i64)
                                                        .unwrap_or(0);
                                                    view.ui_values
                                                        .insert("tr_test_res".into(), resp.clone());
                                                    if ok {
                                                        view.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("翻译通道探测通过，耗时 {{ms}} ms", &[("ms", &format!("{}", ms))]),
                                                            false,
                                                        ));
                                                    } else {
                                                        let err = resp
                                                            .get("errorMessage")
                                                            .or_else(|| resp.get("errorCode"))
                                                            .or_else(|| resp.get("error"))
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("翻译连通性测试失败"));
                                                        view.toast_text = Some((err, true));
                                                    }
                                                },
                                            );
                                        })),
                                    ),
                            )
                            // 原地回显测试结果卡片
                            .when_some(test_res, |col, res| {
                                let ok = res
                                    .get("success")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let used = res
                                    .get("providerUsed")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let elapsed = res.get("elapsedMs").and_then(Value::as_i64);
                                let sample = res
                                    .get("sampleOutput")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                let err_msg = res
                                    .get("errorMessage")
                                    .or_else(|| res.get("errorCode"))
                                    .or_else(|| res.get("error"))
                                    .and_then(Value::as_str)
                                    .map(friendly_backend_error)
                                    .unwrap_or_else(|| i18n::tr_zh_str("连接探测失败"));

                                col.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(if ok {
                                            pal.border_subtle
                                        } else {
                                            pal.danger
                                        })
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(7.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(status_pill(
                                                    if ok { pal.success } else { pal.danger },
                                                    if ok { i18n::tr_zh_str("连通正常") } else { i18n::tr_zh_str("探测失败") },
                                                    pal,
                                                ))
                                                .when(!used.is_empty(), |r| {
                                                    r.child(inline_code_pill(
                                                        friendly_translate_provider_label(&used),
                                                        pal,
                                                    ))
                                                })
                                                .when_some(elapsed.filter(|&e| e >= 0), |r, ms| {
                                                    r.child(inline_code_pill(
                                                        format!("{ms} ms"),
                                                        pal,
                                                    ))
                                                }),
                                        )
                                        .child(if ok && !sample.is_empty() {
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(format!("Hello, Tools3000! -> {sample}"))
                                        } else if ok {
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("接口握手成功，通道可用。"))
                                        } else {
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.danger)
                                                .child(err_msg)
                                        }),
                                )
                            }),
                    ),
            )
            // AI 翻译风格预设与专业术语表高定卡片
            .child({
                let prompt_area_save = custom_prompt_area.clone();
                let glossary_area_save = glossary_area.clone();
                let is_custom_prompt = active_prompt_preset.eq_ignore_ascii_case("custom");
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("sparkles", 15.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "AI 翻译风格与专业术语表",
                                                "AI Translation Style & Custom Glossary",
                                            )),
                                    ),
                            )
                            .when(glossary_line_count > 0, |r| {
                                let badge = if i18n::locale_code() == "zh" {
                                    format!("已配置 {glossary_line_count} 条术语")
                                } else {
                                    format!("{glossary_line_count} glossary terms")
                                };
                                r.child(status_pill(pal.accent, badge, pal))
                            }),
                    )
                    // 6 档场景预设分段芯片
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or(
                                        "",
                                        "场景风格预设（作用于 Index-Translate / OpenAI / Claude 通道）",
                                        "Style Preset (applies to Index-Translate / OpenAI / Claude)",
                                    )),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(TRANSLATE_PROMPT_PRESETS.iter().map(|&(pid, lzh, len)| {
                                        let active = active_prompt_preset.eq_ignore_ascii_case(pid);
                                        selectable_chip(
                                            SharedString::from(format!("tr-preset-{pid}")),
                                            i18n::t_or_str("", lzh, len),
                                            active,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "promptPreset", json!(pid));
                                            this.invoke_host_action_and_refresh(
                                                "translate.updateSettings",
                                                json!({ "promptPreset": pid }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已更新 AI 翻译场景风格预设",
                                                    "Updated AI translation style preset",
                                                ),
                                                "ocr",
                                                cx,
                                            );
                                        }))
                                    })),
                            ),
                    )
                    // 自定义 System Prompt（仅选中 custom 时渐进展开）
                    .when(is_custom_prompt, |card| {
                        let p_save = prompt_area_save.clone();
                        card.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .p(px(12.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "自定义系统提示词 (System Prompt)",
                                                    "Custom System Prompt",
                                                )),
                                        )
                                        .child(
                                            std_button(
                                                "tr-save-custom-prompt",
                                                i18n::t_or("", "保存提示词", "Save Prompt"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let val = p_save.read(cx).value().to_string();
                                                this.text_input_last_backend.insert(
                                                    "tr-custom-prompt-area".into(),
                                                    val.clone(),
                                                );
                                                let dom = this
                                                    .domains
                                                    .entry("translate".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "customSystemPrompt",
                                                    json!(val),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "translate.updateSettings",
                                                    json!({
                                                        "promptPreset": "custom",
                                                        "customSystemPrompt": val,
                                                    }),
                                                    i18n::t_or_str(
                                                        "",
                                                        "已保存自定义翻译系统提示词",
                                                        "Saved custom translation system prompt",
                                                    ),
                                                    "ocr",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                                .child(div().w_full().min_w_0().child(Textarea::new(&custom_prompt_area))),
                        )
                    })
                    .child(flat_divider(pal))
                    // 专业术语表
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(7.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "专业术语表（强制统一译名）",
                                                        "Custom Glossary (Enforce Exact Terms)",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "每行一条映射，格式为「术语 = 译文」（以 # 开头视为注释），例如：Workspace = 工作区",
                                                        "One entry per line using 'Term = Translation' (lines starting with # are comments), e.g. Workspace = 工作区",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "tr-save-glossary",
                                            i18n::t_or("", "保存术语表", "Save Glossary"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let val = glossary_area_save.read(cx).value().to_string();
                                            this.text_input_last_backend.insert(
                                                "tr-glossary-area".into(),
                                                val.clone(),
                                            );
                                            let dom = this
                                                .domains
                                                .entry("translate".to_string())
                                                .or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "glossaryText", json!(val));
                                            this.invoke_host_action_and_refresh(
                                                "translate.updateSettings",
                                                json!({ "glossaryText": val }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已保存专业术语表",
                                                    "Saved custom translation glossary",
                                                ),
                                                "ocr",
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .child(div().w_full().min_w_0().child(Textarea::new(&glossary_area))),
                    )
            })
    }

    /// 通用模型下载实时进度条组件（真实比例条 + 阶段 + 镜像地址 Tooltip + MB/s）
    fn render_model_download_progress(
        &self,
        id_tag: &str,
        ms: &Value,
        default_file: &str,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let pct = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 100);
        let dl_bytes = ms
            .get("downloadedBytes")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let total_bytes = ms.get("totalBytes").and_then(Value::as_u64).unwrap_or(0);
        let speed = ms
            .get("speedBytesPerSec")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let mirror_host = ms
            .get("activeMirrorHost")
            .or_else(|| ms.get("activeMirrorUrl"))
            .or_else(|| ms.get("downloadUrl"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let mirror_idx = ms.get("mirrorIndex").and_then(Value::as_i64).unwrap_or(0);
        let mirror_total = ms.get("mirrorTotal").and_then(Value::as_i64).unwrap_or(0);
        let phase = ms.get("phase").and_then(Value::as_str).unwrap_or("");
        let cur_file = ms
            .get("currentFile")
            .or_else(|| ms.get("modelFile"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_file);

        let stage_text = match phase {
            "probing" => i18n::tr_zh_str("正在探测最快可用镜像节点..."),
            "switching" => {
                if mirror_idx > 0 && mirror_total > 0 {
                    i18n::tr_zh_fmt_str("当前节点较慢，正在切换备用镜像 ({{mirror_idx}}/{{mirror_total}})...", &[("mirror_idx", &format!("{}", mirror_idx)), ("mirror_total", &format!("{}", mirror_total))])
                } else {
                    i18n::tr_zh_str("当前节点较慢，正在切换备用镜像...")
                }
            }
            "verifying" => i18n::tr_zh_str("正在校验离线模型完整性..."),
            _ => {
                if !cur_file.is_empty() {
                    i18n::tr_zh_fmt_str("正在下载：{{cur_file}}", &[("cur_file", &format!("{}", cur_file))])
                } else {
                    i18n::tr_zh_fmt_str("下载中 {{pct}}%", &[("pct", &format!("{}", pct))])
                }
            }
        };

        let left_label = if !mirror_host.is_empty() && !matches!(phase, "probing" | "verifying") {
            i18n::tr_zh_fmt_str("{{stage_text}} · 下载地址：{{mirror_host}}", &[("stage_text", &format!("{}", stage_text)), ("mirror_host", &format!("{}", mirror_host))])
        } else {
            stage_text
        };

        let mut right_parts: Vec<String> = Vec::new();
        if dl_bytes > 0 {
            right_parts.push(format_transferred_mb(dl_bytes, total_bytes));
        }
        if matches!(phase, "" | "downloading") {
            let sp = format_download_speed(speed);
            if !sp.is_empty() {
                right_parts.push(sp);
            }
        }
        right_parts.push(format!("{pct}%"));
        let right_label = right_parts.join(" · ");

        let frac = ((pct as f32) / 100.0).clamp(0.02, 1.0);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(5.0))
            .pt(px(4.0))
            .child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(99.0))
                    .bg(pal.control_track)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(frac))
                            .rounded(px(99.0))
                            .bg(pal.accent),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("ocr-dl-prog-{id_tag}")),
                            left_label,
                            11.8,
                            FontWeight::MEDIUM,
                            pal.text_muted,
                        )
                        .flex_1(),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.accent_text)
                            .child(ltr_isolate(&right_label)),
                    ),
            )
    }

    /// OCR Tab 3 (`models`): 核心模型 + Server + MI-GAN 修补 + 4 小语种扩展包 + 联动预警 + 380ms 进度条
    fn render_ocr_models_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ms = self
            .ocr_status
            .get("modelStatus")
            .unwrap_or(&self.ocr_status)
            .clone();
        let inpaint = self.inpaint_status.clone();

        let ocr_dom = self.domains.get("ocr");
        let engine_cfg = ocr_dom
            .and_then(|v| v.get("engine"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();
        let script_mode_cfg = ocr_dom
            .and_then(|v| v.get("scriptMode"))
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_string();

        let mobile_ok = ms.get("installed").and_then(Value::as_bool).unwrap_or(false);
        let server_ok = ms
            .get("serverInstalled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let upgrade_avail = ms
            .get("upgradeAvailable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let any_ocr_dl = ms
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_server_flag = ms
            .get("downloadingServer")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_script_id = ms
            .get("downloadingScriptPack")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        // 严格防串台 3 路互斥判定
        let dl_mobile = any_ocr_dl && !dl_server_flag && dl_script_id.is_empty();
        let dl_server = any_ocr_dl && dl_server_flag;
        let dl_script = any_ocr_dl && !dl_script_id.is_empty();

        let ocr_model_dir = ms
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_ocr = ms
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let ocr_state = ms.get("state").and_then(Value::as_str).unwrap_or("");
        let ocr_error_msg = ms
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let ocr_is_err = ocr_state.eq_ignore_ascii_case("error");

        let inpaint_ok = inpaint
            .get("installed")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dl_inpaint = inpaint
            .get("downloading")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_gpu = inpaint
            .get("usingGpu")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let inpaint_dir = inpaint
            .get("modelDir")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let pct_inpaint = inpaint
            .get("progressPercent")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let inpaint_state = inpaint.get("state").and_then(Value::as_str).unwrap_or("");
        let inpaint_error_msg = inpaint
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let inpaint_is_err = inpaint_state.eq_ignore_ascii_case("error");

        let ocr_manifest = ms.get("downloadManifest").unwrap_or(&Value::Null);
        let inpaint_manifest = inpaint.get("downloadManifest").unwrap_or(&Value::Null);
        let fallback_pack = |pid: &str, title: &str, dir: &str, ok: bool| OfflineModelPackSpec {
            pack_id: pid.to_string(),
            pack_title: title.to_string(),
            target_dir: dir.to_string(),
            installed: ok,
            files: Vec::new(),
        };
        let mobile_pack = find_offline_pack_spec(ocr_manifest, "mobile_base")
            .unwrap_or_else(|| fallback_pack("mobile_base", "PP-OCRv6 Mobile", &ocr_model_dir, mobile_ok));
        let server_pack = find_offline_pack_spec(ocr_manifest, "server_enhance")
            .unwrap_or_else(|| fallback_pack("server_enhance", "PP-OCRv6 Server", &ocr_model_dir, server_ok));
        let inpaint_pack = find_offline_pack_spec(inpaint_manifest, "ai_inpaint_migan_512")
            .unwrap_or_else(|| fallback_pack("ai_inpaint_migan_512", "MI-GAN 512 AI Inpaint", &inpaint_dir, inpaint_ok));

        let mobile_err_auto = ocr_is_err && !dl_server_flag && dl_script_id.is_empty();
        let server_err_auto = ocr_is_err
            && (dl_server_flag || (mobile_ok && !server_ok && dl_script_id.is_empty()));
        let script_err_auto = ocr_is_err && !dl_script_id.is_empty();
        let inpaint_err_auto = inpaint_is_err;

        let mobile_manifest_open = self.is_offline_manifest_open("mobile_base", mobile_err_auto);
        let server_manifest_open = self.is_offline_manifest_open("server_enhance", server_err_auto);
        let inpaint_manifest_open =
            self.is_offline_manifest_open("ai_inpaint_migan_512", inpaint_err_auto);
        let script_manifest_open = self.is_offline_manifest_open("script_packs", script_err_auto);
        let active_script_manifest_lang = self
            .ui_strings
            .get("offline_manifest_script_lang")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                if !dl_script_id.is_empty() && dl_script_id != "all" {
                    Some(dl_script_id.clone())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "korean".to_string());
        let active_script_pack_id = format!("script_{active_script_manifest_lang}");
        let active_script_pack = find_offline_pack_spec(ocr_manifest, &active_script_pack_id)
            .unwrap_or_else(|| {
                fallback_pack(
                    &active_script_pack_id,
                    &active_script_manifest_lang,
                    &ocr_model_dir,
                    false,
                )
            });

        let mobile_drawer = if mobile_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-mobile",
                false,
                &mobile_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let server_drawer = if server_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-server",
                false,
                &server_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let inpaint_drawer = if inpaint_manifest_open {
            Some(self.render_offline_pack_drawer(
                "ocr-off-inpaint",
                true,
                &inpaint_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let script_drawer = if script_manifest_open {
            Some(self.render_offline_pack_drawer(
                &format!("ocr-off-script-{active_script_manifest_lang}"),
                false,
                &active_script_pack,
                is_narrow,
                pal,
                cx,
            ))
        } else {
            None
        };
        let safe_cpu_banner = self.render_ocr_safe_cpu_banner("models", &ms, pal, cx);

        // 若切回页面时后端仍在下载，自动拉起 380ms 进度轮询
        if any_ocr_dl {
            self.ensure_ocr_model_poll_running(cx);
        }
        if dl_inpaint {
            self.ensure_inpaint_model_poll_running(cx);
        }

        // 解析 4 个小语种包实时状态
        let mut pack_states: HashMap<String, (bool, bool, u64)> = HashMap::new();
        for meta in OCR_SCRIPT_PACK_CATALOG {
            pack_states.insert(meta.id.to_string(), (false, false, meta.est_bytes));
        }
        if let Some(arr) = ms.get("scriptPacks").and_then(Value::as_array) {
            for p in arr {
                if let Some(pid) = p.get("id").and_then(Value::as_str) {
                    let inst = p.get("installed").and_then(Value::as_bool).unwrap_or(false);
                    let dl = p
                        .get("downloading")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let bytes = p
                        .get("fileBytes")
                        .and_then(Value::as_u64)
                        .filter(|&b| b > 0)
                        .or_else(|| p.get("estimatedBytes").and_then(Value::as_u64))
                        .unwrap_or(8_000_000);
                    pack_states.insert(pid.to_string(), (inst, dl, bytes));
                }
            }
        }
        let installed_pack_cnt = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .count();
        let missing_pack_bytes: u64 = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .filter(|m| !pack_states.get(m.id).map(|v| v.0).unwrap_or(false))
            .map(|m| pack_states.get(m.id).map(|v| v.2).unwrap_or(m.est_bytes))
            .sum();

        // 联动预警判定：强制离线 PP-OCRv6 但未下载基础模型，或所选小语种路由尚未安装
        let offline_core_missing =
            matches!(engine_cfg.as_str(), "paddle" | "ppocr_v4" | "ppocr") && !mobile_ok;
        let missing_script_pack =
            if !script_mode_cfg.is_empty() && !script_mode_cfg.eq_ignore_ascii_case("auto") {
                OCR_SCRIPT_PACK_CATALOG.iter().find(|m| {
                    m.id.eq_ignore_ascii_case(&script_mode_cfg)
                        && !pack_states.get(m.id).map(|v| v.0).unwrap_or(false)
                })
            } else {
                None
            };
        let dl_script_label = OCR_SCRIPT_PACK_CATALOG
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(&dl_script_id))
            .map(|m| i18n::tr_zh_str(m.name))
            .unwrap_or_else(|| i18n::tr_zh_str("小语种扩展包"));

        v_flex()
            .gap(px(14.0))
            // ── #250 OCR GPU 自愈状态卡（安全 CPU 模式提示 + 一键恢复 GPU） ──
            .when_some(safe_cpu_banner, |col, banner| col.child(banner))
            // ── 联动高亮预警 1：已选离线 PP-OCRv6 但基础模型未下载 ────────
            .when(offline_core_missing, |col| {
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_str("已选择离线 PP-OCRv6 引擎，但基础模型尚未下载"),
                        i18n::tr_zh_str("请先下载约 30 MB 离线基础模型（Mobile），否则截屏识字将无法使用本地高精度推理。"),
                        pal,
                    )
                    .items_center()
                    .child(
                        std_button(
                            "ocr-warn-dl-mobile",
                            if dl_mobile {
                                i18n::tr_zh_str("正在下载...")
                            } else {
                                i18n::tr_zh_str("立即下载基础模型")
                            },
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .disabled(any_ocr_dl)
                        .icon(t3k_btn_icon("download"))
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.call_rpc_media_cb(
                                "ocr.downloadModel",
                                json!({ "tier": "mobile" }),
                                5000,
                                window,
                                cx,
                                |view, resp, _, cx| {
                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                        if let Some(obj) = view.ocr_status.as_object_mut() {
                                            obj.insert("modelStatus".into(), m);
                                        }
                                    }
                                    view.toast_text = Some((
                                        i18n::tr_zh_str("已开始下载 PP-OCRv6 轻量基础模型 (~30 MB)"),
                                        false,
                                    ));
                                    view.ensure_ocr_model_poll_running(cx);
                                },
                            );
                        })),
                    ),
                )
            })
            // ── 联动高亮预警 2：已选小语种识别路由但对应语种包尚未安装 ───────
            .when_some(missing_script_pack, |col, meta| {
                let pack_id = meta.id;
                let pack_name = i18n::tr_zh_str(meta.name);
                let pack_name_dl = pack_name.clone();
                col.child(
                    notice_banner(
                        "circle-alert",
                        pal.warning,
                        i18n::tr_zh_fmt_str("当前已选择「{{pack_name}}」路由，但该语种包尚未安装", &[("pack_name", &pack_name)]),
                        i18n::tr_zh_str("点击右侧一键安装即可解锁对应小语种高精度离线识字。"),
                        pal,
                    )
                    .items_center()
                    .flex_wrap()
                    .child(
                        std_button(
                            "ocr-warn-dl-script",
                            if dl_script { i18n::tr_zh_str("正在下载...") } else { i18n::tr_zh_str("立即一键安装") },
                            BTN_H_COMPACT,
                        )
                        .primary()
                        .flex_shrink_0()
                        .disabled(any_ocr_dl)
                        .icon(t3k_btn_icon("download"))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let pack_name_cb = pack_name_dl.clone();
                            this.call_rpc_media_cb(
                                "ocr.downloadScriptPack",
                                json!({ "packId": pack_id }),
                                5000,
                                window,
                                cx,
                                move |view, resp, _, cx| {
                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                        if let Some(obj) = view.ocr_status.as_object_mut() {
                                            obj.insert("modelStatus".into(), m);
                                        }
                                    }
                                    view.toast_text = Some((
                                        i18n::tr_zh_fmt_str("已启动 {{pack_name}} 后台下载", &[("pack_name", &pack_name_cb)]),
                                        false,
                                    ));
                                    view.ensure_ocr_model_poll_running(cx);
                                },
                            );
                        })),
                    ),
                )
            })
            // ── 卡片 1：核心与增强离线 AI 模型 ──────────────────────────────
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(section_heading(i18n::tr_zh_str("离线 AI 模型仓库（全本地推理，零数据上传）"), pal).text_start_dir())
                            .when(!ocr_model_dir.is_empty(), |r| {
                                let dir_open = ocr_model_dir.clone();
                                r.child(
                                    std_button("ocr-open-model-dir", i18n::tr_zh_str("打开模型目录"), BTN_H_COMPACT)
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "system.openFolder",
                                                json!({ "path": dir_open }),
                                                i18n::tr_zh_str("已打开离线模型存储目录"),
                                                cx,
                                            );
                                        })),
                                )
                            }),
                    )
                    .when(!ocr_model_dir.is_empty(), |col| {
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(2.0))
                                .gap(px(5.0))
                                .items_center()
                                .child(lucide_svg("folder", 12.5).text_color(pal.text_muted))
                                .child(
                                    truncated_text_with_tooltip(
                                        "ocr-model-dir-path",
                                        i18n::tr_zh_fmt_str("本地存储目录：{{ocr_model_dir}}", &[("ocr_model_dir", &format!("{}", ocr_model_dir))]),
                                        11.8,
                                        FontWeight::MEDIUM,
                                        pal.text_muted,
                                    )
                                    .flex_1(),
                                ),
                        )
                    })
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            // 1. PP-OCRv6 Mobile (~30 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("DeepOCR PP-OCRv6 轻量主力模型 (Mobile)")),
                                                            )
                                                            .child(if dl_mobile {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-mobile",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                                    pal,
                                                                )
                                                            } else if mobile_ok && upgrade_avail {
                                                                status_pill(
                                                                    pal.accent,
                                                                    i18n::tr_zh_str("可升级至 v6"),
                                                                    pal,
                                                                )
                                                            } else if mobile_ok {
                                                                status_pill(pal.success, i18n::tr_zh_str("已就绪"), pal)
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 30 MB · 内置 50 种语言（中英日及拉丁语系），毫秒级高精度离线识字")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(dl_mobile, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-mobile",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 PP-OCRv6 模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_mobile && (!mobile_ok || upgrade_avail), |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-mobile",
                                                                if upgrade_avail {
                                                                    i18n::tr_zh_str("一键升级至 PP-OCRv6")
                                                                } else {
                                                                    i18n::tr_zh_str("下载模型 (~30 MB)")
                                                                },
                                                                BTN_H_COMPACT,
                                                            )
                                                            .primary()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "mobile" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 PP-OCRv6 轻量模型 (~30 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-mobile-offline-toggle",
                                                            if mobile_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if mobile_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "mobile_base",
                                                                mobile_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(mobile_err_auto && !ocr_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&ocr_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_mobile, |col| {
                                        col.child(self.render_model_download_progress(
                                            "mobile",
                                            &ms,
                                            "PP-OCRv6 Mobile",
                                            pal,
                                        ))
                                    })
                                    .when_some(mobile_drawer, |col, drawer| col.child(drawer)),
                            )
                            // 2. PP-OCRv6 Server (~73 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("DeepOCR PP-OCRv6 服务端精修模型 (Server)")),
                                                            )
                                                            .child(if dl_server {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-server",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                                    pal,
                                                                )
                                                            } else if server_ok {
                                                                status_pill(pal.success, i18n::tr_zh_str("已就绪"), pal)
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 73 MB · 面向复杂多栏排版、密集表格与低清截图的高精度增强包")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(dl_server, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-server",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.cancelModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 Server 精修模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_server && !server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-server",
                                                                i18n::tr_zh_str("下载精修包 (~73 MB)"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadModel",
                                                                        json!({ "tier": "server" }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 PP-OCRv6 Server 精修模型 (~73 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_server && server_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-server",
                                                                i18n::tr_zh_str("卸载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "ocr.deleteServerModel",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已卸载 PP-OCRv6 Server 精修模型"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-server-offline-toggle",
                                                            if server_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if server_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "server_enhance",
                                                                server_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(server_err_auto && !ocr_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("Server 精修模型在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&ocr_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_server, |col| {
                                        col.child(self.render_model_download_progress(
                                            "server",
                                            &ms,
                                            "PP-OCRv6 Server",
                                            pal,
                                        ))
                                    })
                                    .when_some(server_drawer, |col, drawer| col.child(drawer)),
                            )
                            // 3. AI 局部修补模型 (MI-GAN v2 · ~27 MB)
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(16.0))
                                    .py(px(13.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(10.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .gap(px(3.0))
                                                    .child(
                                                        h_dir()
                                                            .gap(px(7.0))
                                                            .items_center()
                                                            .flex_wrap()
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .child(i18n::tr_zh_str("AI 局部背景修补模型 (MI-GAN v2)")),
                                                            )
                                                            .child(if dl_inpaint {
                                                                pulsing_status_pill(
                                                                    "dl-ocr-inpaint",
                                                                    pal.accent,
                                                                    i18n::tr_zh_fmt_str("下载中 {{pct_inpaint}}%", &[("pct_inpaint", &format!("{}", pct_inpaint))]),
                                                                    pal,
                                                                )
                                                            } else if inpaint_ok {
                                                                status_pill(
                                                                    pal.success,
                                                                    if inpaint_gpu {
                                                                        i18n::tr_zh_str("已就绪 · GPU 加速")
                                                                    } else {
                                                                        i18n::tr_zh_str("已就绪 · CPU 推理")
                                                                    },
                                                                    pal,
                                                                )
                                                            } else {
                                                                status_pill(pal.text_muted, i18n::tr_zh_str("未下载"), pal)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("体积约 27 MB · 用于复杂照片/海报背景的原位译图与贴图改字无痕背景补全")),
                                                    )
                                                    .when(!inpaint_dir.is_empty() && inpaint_ok, |c| {
                                                        c.child(
                                                            truncated_text_with_tooltip(
                                                                "ocr-inpaint-dir-path",
                                                                i18n::tr_zh_fmt_str("存储路径：{{inpaint_dir}}", &[("inpaint_dir", &format!("{}", inpaint_dir))]),
                                                                11.8,
                                                                FontWeight::MEDIUM,
                                                                pal.text_muted,
                                                            )
                                                            .w_full(),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                h_dir()
                                                    .flex_shrink_0()
                                                    .gap(px(6.0))
                                                    .when(!inpaint_dir.is_empty() && inpaint_ok, |r| {
                                                        let idir = inpaint_dir.clone();
                                                        r.child(
                                                            icon_button(
                                                                "ocr-inpaint-dir",
                                                                "folder-open",
                                                                i18n::tr_zh_str("打开修补模型目录"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.invoke_host_action(
                                                                        "system.openFolder",
                                                                        json!({ "path": idir }),
                                                                        i18n::tr_zh_str("已打开 AI 修补模型目录"),
                                                                        cx,
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(dl_inpaint, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-cancel-inpaint",
                                                                i18n::tr_zh_str("取消下载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.cancelInpaintModelDownload",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已取消 AI 修补模型下载"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && !inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-dl-inpaint",
                                                                i18n::tr_zh_str("下载模型 (~27 MB)"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.call_rpc_media_cb(
                                                                        "capture.downloadInpaintModel",
                                                                        json!({}),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                view.inpaint_status = m;
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_str("已开始下载 AI 局部修补模型 (~27 MB)"),
                                                                                false,
                                                                            ));
                                                                            view.ensure_inpaint_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            )),
                                                        )
                                                    })
                                                    .when(!dl_inpaint && inpaint_ok, |r| {
                                                        r.child(
                                                            std_button(
                                                                "ocr-del-inpaint",
                                                                i18n::tr_zh_str("卸载"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .icon(t3k_btn_icon("trash-2"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.invoke_host_action_and_refresh(
                                                                    "capture.deleteInpaintModel",
                                                                    json!({}),
                                                                    i18n::tr_zh_str("已卸载 AI 局部修补模型"),
                                                                    "ocr",
                                                                    cx,
                                                                );
                                                            })),
                                                        )
                                                    })
                                                    .child(
                                                        std_button(
                                                            "ocr-inpaint-offline-toggle",
                                                            if inpaint_manifest_open {
                                                                i18n::tr_zh_str("收起离线直链")
                                                            } else {
                                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                                            },
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .icon(t3k_btn_icon(if inpaint_manifest_open {
                                                            "chevron-up"
                                                        } else {
                                                            "link"
                                                        }))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_offline_manifest_open(
                                                                "ai_inpaint_migan_512",
                                                                inpaint_manifest_open,
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            ),
                                    )
                                    .when(inpaint_err_auto && !inpaint_error_msg.is_empty(), |col| {
                                        col.child(notice_banner(
                                            "circle-alert",
                                            pal.danger,
                                            i18n::tr_zh_str("AI 修补模型在线下载未完成，已自动展开离线直链与本地导入"),
                                            friendly_backend_error(&inpaint_error_msg),
                                            pal,
                                        ))
                                    })
                                    .when(dl_inpaint, |col| {
                                        col.child(self.render_model_download_progress(
                                            "inpaint",
                                            &inpaint,
                                            &i18n::tr_zh_str("AI 局部修补模型 (MI-GAN v2)"),
                                            pal,
                                        ))
                                    })
                                    .when_some(inpaint_drawer, |col, drawer| col.child(drawer))
                                    .child(
                                        h_dir()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("shield", 13.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_str("合规声明：仅限正当文档排版、截图翻译与演示隐私脱敏用途，严禁用于伪造账单/聊天记录/公文或非法去除版权水印。")),
                                            ),
                                    ),
                            ),
                    ),
            )
            // ── 卡片 2：额外小语种识别包（韩 / 俄 / 阿 / 泰） ──────────────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(2.5))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("globe", 15.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_str("额外小语种识别包（韩 / 俄 / 阿 / 泰）")),
                                            )
                                            .child(if dl_script {
                                                pulsing_status_pill(
                                                    "dl-ocr-script",
                                                    pal.accent,
                                                    i18n::tr_zh_fmt_str("下载中 {{pct_ocr}}%", &[("pct_ocr", &format!("{}", pct_ocr))]),
                                                    pal,
                                                )
                                            } else {
                                                status_pill(
                                                    if installed_pack_cnt == 4 {
                                                        pal.success
                                                    } else if installed_pack_cnt > 0 {
                                                        pal.accent
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                    i18n::tr_zh_fmt_str("已装 {{installed_pack_cnt}}/4 包", &[("installed_pack_cnt", &format!("{}", installed_pack_cnt))]),
                                                    pal,
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("默认核心包已覆盖中英日与常见欧文；按需单选安装下列扩展包即可解锁小语种离线高精度识别")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(if dl_script {
                                        std_button("ocr-cancel-script", i18n::tr_zh_str("取消下载"), BTN_H_COMPACT)
                                            .outline()
                                            .flex_shrink_0()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action_and_refresh(
                                                    "ocr.cancelModelDownload",
                                                    json!({}),
                                                    i18n::tr_zh_str("已取消小语种包下载"),
                                                    "ocr",
                                                    cx,
                                                );
                                            }))
                                            .into_any_element()
                                    } else if installed_pack_cnt < OCR_SCRIPT_PACK_CATALOG.len() {
                                        std_button(
                                            "ocr-dl-all-scripts",
                                            i18n::tr_zh_fmt_str("一键下载全部缺失包 ({{size}})", &[("size", &format!("{}", format_pack_mb(missing_pack_bytes)))]),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(any_ocr_dl)
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "ocr.downloadScriptPack",
                                                json!({ "packId": "all" }),
                                                5000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(m) = resp.get("modelStatus").cloned() {
                                                        if let Some(obj) = view.ocr_status.as_object_mut() {
                                                            obj.insert("modelStatus".into(), m);
                                                        }
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已启动全部缺失小语种包后台下载"),
                                                        false,
                                                    ));
                                                    view.ensure_ocr_model_poll_running(cx);
                                                },
                                            );
                                        }))
                                        .into_any_element()
                                    } else {
                                        div().into_any_element()
                                    })
                                    .child(
                                        std_button(
                                            "ocr-scripts-offline-toggle",
                                            if script_manifest_open {
                                                i18n::tr_zh_str("收起离线直链")
                                            } else {
                                                i18n::tr_zh_str("离线下载链接 / 本地导入")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon(if script_manifest_open {
                                            "chevron-up"
                                        } else {
                                            "link"
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_offline_manifest_open(
                                                "script_packs",
                                                script_manifest_open,
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    .when(script_err_auto && !ocr_error_msg.is_empty(), |col| {
                        col.child(notice_banner(
                            "circle-alert",
                            pal.danger,
                            i18n::tr_zh_str("小语种扩展包在线下载未完成，已自动展开离线直链与本地导入"),
                            friendly_backend_error(&ocr_error_msg),
                            pal,
                        ))
                    })
                    .when(dl_script, |col| {
                        col.child(self.render_model_download_progress(
                            "script",
                            &ms,
                            &dl_script_label,
                            pal,
                        ))
                    })
                    // 4 张独立语言包卡片（2×2 网格 / 窄屏单列）
                    .child(
                        v_flex().gap(px(9.0)).children(
                            OCR_SCRIPT_PACK_CATALOG
                                .chunks(if is_narrow { 1 } else { 2 })
                                .map(|pair| {
                                    h_dir().w_full().gap(px(9.0)).children(pair.iter().map(
                                        |meta| {
                                            let (inst, pack_dl, bytes) = pack_states
                                                .get(meta.id)
                                                .copied()
                                                .unwrap_or((false, false, meta.est_bytes));
                                            let this_dl = dl_script
                                                && (pack_dl
                                                    || dl_script_id.eq_ignore_ascii_case(meta.id));
                                            let pid = meta.id;
                                            let pname = i18n::tr_zh_str(meta.name);
                                            let pname_del = pname.clone();
                                            let pname_dl = pname.clone();
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .p(px(12.0))
                                                .rounded(px(R_CARD))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(if inst {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .items_center()
                                                .justify_between()
                                                .flex_wrap()
                                                .gap(px(10.0))
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .min_w(px(180.0))
                                                        .items_start_dir()
                                                        .gap(px(3.0))
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .flex_wrap()
                                                                .child(
                                                                    div()
                                                                        .text_size(px(crate::typography::TYPE_BODY))
                                                                        .font_weight(
                                                                            FontWeight::SEMIBOLD,
                                                                        )
                                                                        .child(pname),
                                                                )
                                                                .child(inline_code_pill(
                                                                    format_pack_mb(bytes),
                                                                    pal,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(i18n::tr_zh(meta.desc)),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .child(
                                                            icon_button(
                                                                SharedString::from(format!("sp-off-{pid}")),
                                                                "link",
                                                                i18n::tr_zh_str("查看离线下载直链 / 本地导入"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .flex_shrink_0()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let was_same = this
                                                                    .ui_strings
                                                                    .get("offline_manifest_script_lang")
                                                                    .map(|s| s == pid)
                                                                    .unwrap_or(false);
                                                                if script_manifest_open && was_same {
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_open:script_packs".into(),
                                                                        "closed".into(),
                                                                    );
                                                                } else {
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_script_lang".into(),
                                                                        pid.to_string(),
                                                                    );
                                                                    this.ui_strings.insert(
                                                                        "offline_manifest_open:script_packs".into(),
                                                                        "open".into(),
                                                                    );
                                                                }
                                                                cx.notify();
                                                            })),
                                                        )
                                                        .child(if this_dl {
                                                            pulsing_status_pill(
                                                                SharedString::from(format!("sp-dl-{pid}")),
                                                                pal.accent,
                                                                format!("{pct_ocr}%"),
                                                                pal,
                                                            )
                                                            .flex_shrink_0()
                                                            .into_any_element()
                                                        } else if inst {
                                                            h_dir()
                                                                .flex_shrink_0()
                                                                .gap(px(5.0))
                                                                .items_center()
                                                                .child(status_pill(
                                                                    pal.success,
                                                                    i18n::tr_zh_str("已安装"),
                                                                    pal,
                                                                ))
                                                                .child(
                                                                    icon_button(
                                                                        SharedString::from(format!(
                                                                            "sp-del-{pid}"
                                                                        )),
                                                                        "trash-2",
                                                                        i18n::tr_zh_str("卸载此小语种包"),
                                                                        BTN_H_COMPACT,
                                                                    )
                                                                    .flex_shrink_0()
                                                                    .disabled(any_ocr_dl)
                                                                    .on_click(cx.listener(
                                                                        move |this, _, _, cx| {
                                                                            this.invoke_host_action_and_refresh(
                                                                                "ocr.deleteScriptPack",
                                                                                json!({ "packId": pid }),
                                                                                i18n::tr_zh_fmt_str(
                                                                                    "已卸载 {{name}}",
                                                                                    &[("name", &pname_del)],
                                                                                ),
                                                                                "ocr",
                                                                                cx,
                                                                            );
                                                                        },
                                                                    )),
                                                                )
                                                                .into_any_element()
                                                        } else {
                                                            std_button(
                                                                SharedString::from(format!("sp-ins-{pid}")),
                                                                i18n::tr_zh_str("安装"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .outline()
                                                            .flex_shrink_0()
                                                            .disabled(any_ocr_dl)
                                                            .icon(t3k_btn_icon("download"))
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    let pname_cb = pname_dl.clone();
                                                                    this.call_rpc_media_cb(
                                                                        "ocr.downloadScriptPack",
                                                                        json!({ "packId": pid }),
                                                                        5000,
                                                                        window,
                                                                        cx,
                                                                        move |view, resp, _, cx| {
                                                                            if let Some(m) = resp
                                                                                .get("modelStatus")
                                                                                .cloned()
                                                                            {
                                                                                if let Some(obj) = view
                                                                                    .ocr_status
                                                                                    .as_object_mut()
                                                                                {
                                                                                    obj.insert(
                                                                                        "modelStatus"
                                                                                            .into(),
                                                                                        m,
                                                                                    );
                                                                                }
                                                                            }
                                                                            view.toast_text = Some((
                                                                                i18n::tr_zh_fmt_str(
                                                                                    "已启动 {{name}} 后台下载",
                                                                                    &[("name", &pname_cb)],
                                                                                ),
                                                                                false,
                                                                            ));
                                                                            view.ensure_ocr_model_poll_running(cx);
                                                                        },
                                                                    );
                                                                },
                                                            ))
                                                            .into_any_element()
                                                        }),
                                                )
                                        },
                                    ))
                                }),
                        ),
                    )
                    .when_some(script_drawer, |col, drawer| {
                        let cur_lang = active_script_manifest_lang.clone();
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("选择要查看离线直链的小语种包：")),
                                        )
                                        .child(segmented_track(pal).flex_wrap().children(
                                            OCR_SCRIPT_PACK_CATALOG.iter().map(|meta| {
                                                let pid = meta.id;
                                                segmented_item(
                                                    SharedString::from(format!("sp-off-tab-{pid}")),
                                                    i18n::tr_zh_str(meta.name),
                                                    cur_lang == pid,
                                                    24.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert(
                                                        "offline_manifest_script_lang".into(),
                                                        pid.to_string(),
                                                    );
                                                    cx.notify();
                                                }))
                                            }),
                                        )),
                                )
                                .child(drawer),
                        )
                    }),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 5. 历史剪贴板工作台 (clipboard) — 双页签高定重构 (behavior / privacy)
    // ═══════════════════════════════════════════════════════════════════════════
    fn clipboard_stats_snapshot(&self) -> (u64, u64, u64, u64) {
        let total = self
            .clipboard_stats
            .get("totalCount")
            .or_else(|| self.clipboard_stats.get("total"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let pinned = self
            .clipboard_stats
            .get("pinnedCount")
            .or_else(|| self.clipboard_stats.get("pinned"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let images = self
            .clipboard_stats
            .get("imageCount")
            .or_else(|| self.clipboard_stats.get("images"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let db_bytes = self
            .clipboard_stats
            .get("diskBytes")
            .or_else(|| self.clipboard_stats.get("contentBytes"))
            .or_else(|| self.clipboard_stats.get("dbSizeBytes"))
            .or_else(|| self.clipboard_stats.get("storageBytes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        (total, pinned, images, db_bytes)
    }

    fn ensure_clipboard_excl_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Entity<InputState> {
        const KEY: &str = "clip-excl-add-input";
        if let Some(existing) = self.text_inputs.get(KEY) {
            return existing.clone();
        }
        let ph = i18n::t_or(
            "",
            "输入进程名（如 KeePass.exe，支持逗号批量添加）",
            "Enter process name (e.g. KeePass.exe, comma-separated)",
        );
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        self.text_inputs.insert(KEY.to_string(), input.clone());
        input
    }

    fn persist_clipboard_excluded_apps(
        &mut self,
        next: Vec<String>,
        toast: String,
        cx: &mut Context<Self>,
    ) {
        // C++ `clipboard.updateSettings` 严格按逗号分隔字符串持久化 `excludedApps`
        let csv = next.join(",");
        let dom = self
            .domains
            .entry("clipboard".to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "excludedApps", json!(csv.clone()));
        self.invoke_host_action_and_refresh(
            "clipboard.updateSettings",
            json!({ "excludedApps": csv }),
            toast,
            "clipboard",
            cx,
        );
    }

    fn merge_clipboard_excluded_raw(&mut self, raw: &str, cx: &mut Context<Self>) -> bool {
        let incoming = parse_clipboard_excluded_input(raw);
        if incoming.is_empty() {
            return false;
        }
        let mut cur = parse_clipboard_excluded_apps(
            self.domains
                .get("clipboard")
                .and_then(|d| d.get("excludedApps")),
        );
        let mut added = Vec::new();
        for tok in incoming {
            if !cur.iter().any(|x| clipboard_exe_same(x, &tok)) {
                cur.push(tok.clone());
                added.push(tok);
            }
        }
        if added.is_empty() {
            let existing_label = raw.trim();
            self.toast_text = Some((
                fmt_bilingual(
                    "{{apps}} 已在剪贴板排除名单中",
                    "{{apps}} already in clipboard exclusion list",
                    &[("apps", existing_label)],
                ),
                false,
            ));
            cx.notify();
            return true;
        }
        let joined = added.join(", ");
        self.persist_clipboard_excluded_apps(
            cur,
            fmt_bilingual(
                "已将 {{apps}} 加入剪贴板排除名单",
                "Added {{apps}} to clipboard exclusion list",
                &[("apps", &joined)],
            ),
            cx,
        );
        true
    }

    fn submit_clipboard_excluded_input(
        &mut self,
        input: &gpui_kit::Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = input.read(cx).value().to_string();
        if !self.merge_clipboard_excluded_raw(&raw, cx) {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "请输入要排除的进程名（如 KeePass.exe）",
                    "Enter a process name to exclude (e.g. KeePass.exe)",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        input.update(cx, |state, cx| state.set_value("", window, cx));
    }

    pub(super) fn render_clipboard_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 统一消费原生屏幕准星抓窗 / 运行窗口选择器回传结果 (`picked_app:clipboard_excl`)
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:clipboard_excl") {
            let _ = self.merge_clipboard_excluded_raw(&proc_raw, cx);
        }

        match self.active_sub_tab.as_str() {
            "privacy" => self
                .render_clipboard_privacy_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
            _ => self
                .render_clipboard_behavior_workbench(pal, is_narrow, window, cx)
                .into_any_element(),
        }
    }

    /// Tab 1 (`behavior`): 极简单行顶部概览条（含可折叠粘贴队列用法微提示）+ 条件固定坐标锚点卡片
    fn render_clipboard_behavior_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (total, pinned, images, db_bytes) = self.clipboard_stats_snapshot();
        let queue_help_open = self
            .ui_flags
            .get("clip_queue_help_open")
            .copied()
            .unwrap_or(false);

        let clip_dom = self.domains.get("clipboard");
        let has_fixed_anchor = clip_dom
            .and_then(|v| v.get("hasFixedAnchor"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let fixed_mon_raw = clip_dom
            .and_then(|v| v.get("fixedMonitorDevice"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let fixed_mon = format_monitor_device_label(fixed_mon_raw);
        let fixed_x = clip_dom
            .and_then(|v| v.get("fixedX"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let fixed_y = clip_dom
            .and_then(|v| v.get("fixedY"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let win_w = clip_dom
            .and_then(|v| v.get("windowWidthDip"))
            .and_then(Value::as_i64)
            .unwrap_or(760);
        let win_h = clip_dom
            .and_then(|v| v.get("windowHeightDip"))
            .and_then(Value::as_i64)
            .unwrap_or(560);
        let pos_mode = clip_dom
            .and_then(|v| v.get("windowPositionMode"))
            .and_then(Value::as_str)
            .unwrap_or("follow_mouse");
        let is_fixed_pos_mode = pos_mode == "fixed";

        let hk_dom = self.domains.get("hotkeys");
        let read_queue_hk = |hk_name: &str, clip_field: &str, fallback: &str| -> String {
            hk_dom
                .and_then(|h| h.get(hk_name))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    clip_dom
                        .and_then(|c| c.get(clip_field))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                })
                .unwrap_or(fallback)
                .to_string()
        };
        let hk_q_record = read_queue_hk(
            "Toggle Paste Queue Recording",
            "pasteQueueRecordHotkey",
            "Alt+Shift+Q",
        );
        let hk_q_next = read_queue_hk("Paste Queue Next", "pasteQueuePasteHotkey", "Alt+Q");
        let hk_q_autofill = read_queue_hk("Paste Queue Auto-Fill Tab", "pasteQueueAutoFillHotkey", "");

        let total_str = total.to_string();
        let pinned_str = pinned.to_string();
        let images_str = images.to_string();
        let sep_dot = || {
            div()
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child("·")
        };
        let step_badge = |num: &'static str| {
            div()
                .size(px(18.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(hex_alpha(pal.accent_hex, if pal.dark { 0x33 } else { 0x1F }))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .tabular_nums()
                .child(num)
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 极简单行顶部概览条（52px 紧凑卡片：左侧实时指标流 + 右侧 3 枚利落动作 + 默认折叠粘贴队列指引）
            .child(
                elevated_card(pal)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(52.0))
                            .px(px(14.0))
                            .py(px(10.0))
                            .flex()
                            .when(is_narrow, |d| d.flex_col().items_start_dir())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        lucide_svg("clipboard-list", 14.0)
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条历史",
                                                "{{n}} items",
                                                &[("n", &total_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条置顶",
                                                "{{n}} pinned",
                                                &[("n", &pinned_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 张图片",
                                                "{{n}} images",
                                                &[("n", &images_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(format_bytes_human(db_bytes)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-open-now",
                                            i18n::t_or_str("", "立即呼出", "Open Now"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("clipboard-list"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.showWindow",
                                                json!({}),
                                                i18n::tr_zh_str("已呼出历史剪贴板窗口"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-open-dir",
                                            i18n::t_or_str("", "打开目录", "Open Folder"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.openDataDir",
                                                json!({}),
                                                i18n::tr_zh_str("已打开剪贴板数据库存储目录"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        h_dir()
                                            .id("clip-queue-help-toggle")
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .gap(px(4.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .rounded(px(R_CONTROL))
                                            .cursor_pointer()
                                            .border_1()
                                            .border_color(if queue_help_open {
                                                hex_alpha(pal.accent_hex, 0x4D)
                                            } else {
                                                pal.border_hairline
                                            })
                                            .when(queue_help_open, |d| {
                                                d.bg(hex_alpha(
                                                    pal.accent_hex,
                                                    if pal.dark { 0x29 } else { 0x14 },
                                                ))
                                            })
                                            .hover(move |s| s.bg(pal.wash))
                                            .text_color(if queue_help_open {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert(
                                                    "clip_queue_help_open".into(),
                                                    !queue_help_open,
                                                );
                                                cx.notify();
                                            }))
                                            .child(lucide_svg("info", 12.0).text_color(
                                                if queue_help_open {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .whitespace_nowrap()
                                                    .child(i18n::t_or(
                                                        "",
                                                        "粘贴队列用法",
                                                        "Paste Queue Guide",
                                                    )),
                                            )
                                            .child(
                                                lucide_svg(
                                                    if queue_help_open {
                                                        "chevron-up"
                                                    } else {
                                                        "chevron-down"
                                                    },
                                                    12.0,
                                                )
                                                .text_color(if queue_help_open {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                }),
                                            ),
                                    ),
                            ),
                    )
                    .when(queue_help_open, |card| {
                        card.child(flat_divider(pal)).child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .px(px(14.0))
                                .py(px(10.0))
                                .bg(pal.surface_elevated)
                                .items_start_dir()
                                .gap(px(7.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(step_badge("1"))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "开启连续录制：按",
                                                    "Start queue recording: press",
                                                )),
                                        )
                                        .child(kbd_combo_compact(&hk_q_record, pal))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or("", "并依次", "then press")),
                                        )
                                        .child(kbd_combo_compact("Ctrl+C", pal))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "收集多项入队",
                                                    "repeatedly to collect items",
                                                )),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(step_badge("2"))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "顺序粘贴下一项：按",
                                                    "Paste next item: press",
                                                )),
                                        )
                                        .child(kbd_combo_compact(&hk_q_next, pal))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t_or(
                                                    "",
                                                    "逐条粘贴（不影响正常 Ctrl+V）",
                                                    "one by one (without affecting normal Ctrl+V)",
                                                )),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(step_badge("3"))
                                        .when(!hk_q_autofill.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(crate::typography::LH_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "一键 Tab 自动填表：按",
                                                        "Auto-fill with Tab: press",
                                                    )),
                                            )
                                            .child(kbd_combo_compact(&hk_q_autofill, pal))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(crate::typography::LH_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "或点击悬浮胶囊连续填表",
                                                        "or click the floating capsule",
                                                    )),
                                            )
                                        })
                                        .when(hk_q_autofill.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(crate::typography::LH_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "一键 Tab 自动填表：点击悬浮胶囊或在下方绑定快捷键连续填表",
                                                        "Auto-fill with Tab: click the floating capsule or bind a shortcut below",
                                                    )),
                                            )
                                        }),
                                ),
                        )
                    }),
            )
            // 仅当「窗口弹出位置」选为 fixed 时展示固定坐标锚点卡片
            .when(is_fixed_pos_mode, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            lucide_svg("monitor", 14.0).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("固定窗口坐标锚点与一键捕获")),
                                        )
                                        .child(status_pill(
                                            if has_fixed_anchor {
                                                pal.success
                                            } else {
                                                pal.text_muted
                                            },
                                            if has_fixed_anchor {
                                                i18n::tr_zh_str("已记录固定锚点")
                                            } else {
                                                i18n::tr_zh_str("尚未捕获锚点")
                                            },
                                            pal,
                                        )),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .flex_wrap()
                                        .items_center()
                                        .when(has_fixed_anchor, |r| {
                                            r.when(!fixed_mon.is_empty(), |rr| {
                                                rr.child(inline_code_pill(fixed_mon.clone(), pal))
                                            })
                                            .child(
                                                inline_code_pill(
                                                    i18n::tr_zh_fmt_str(
                                                        "坐标 ({{fixed_x}}, {{fixed_y}})",
                                                        &[
                                                            ("fixed_x", &format!("{}", fixed_x)),
                                                            ("fixed_y", &format!("{}", fixed_y)),
                                                        ],
                                                    ),
                                                    pal,
                                                )
                                                .tabular_nums(),
                                            )
                                            .child(
                                                inline_code_pill(
                                                    format!("{win_w}×{win_h} dp"),
                                                    pal,
                                                )
                                                .tabular_nums(),
                                            )
                                        }),
                                ),
                        )
                        .child(flat_divider(pal))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "clip-cap-pos",
                                        i18n::tr_zh_str("捕获当前位置"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("pin"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.call_rpc_media_cb(
                                            "clipboard.captureFixedPlacement",
                                            json!({}),
                                            5000,
                                            window,
                                            cx,
                                            |view, resp, _, cx| {
                                                if let Some(s) = resp.get("settings") {
                                                    if let Some(obj) = s.as_object() {
                                                        let dom = view
                                                            .domains
                                                            .entry("clipboard".to_string())
                                                            .or_insert_with(|| json!({}));
                                                        for (k, v) in obj {
                                                            write_dotted_value(dom, k, v.clone());
                                                        }
                                                    }
                                                }
                                                let captured = resp
                                                    .get("captured")
                                                    .and_then(Value::as_bool)
                                                    .unwrap_or(false);
                                                if captured {
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已将当前剪贴板窗口位置与尺寸记录为固定锚点"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("clipboard", cx);
                                                } else {
                                                    view.invoke_host_action(
                                                        "clipboard.showWindow",
                                                        json!({}),
                                                        i18n::tr_zh_str("已为您打开剪贴板窗口，请拖动到目标位置后再次点击捕获"),
                                                        cx,
                                                    );
                                                }
                                            },
                                        );
                                    })),
                                )
                                .child(
                                    std_button(
                                        "clip-rst-pos",
                                        i18n::tr_zh_str("重置弹出位置"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("rotate-ccw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action_and_refresh(
                                            "clipboard.resetPlacement",
                                            json!({}),
                                            i18n::tr_zh_str("已重置剪贴板多屏位置锚点与默认尺寸"),
                                            "clipboard",
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
            })
    }

    /// Tab 2 (`privacy`): 顶部数据维护与隐私护栏紧凑条 + 世界级「排除监听应用」实体标签流卡片
    fn render_clipboard_privacy_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (total, pinned, _images, db_bytes) = self.clipboard_stats_snapshot();
        let total_str = total.to_string();
        let pinned_str = pinned.to_string();

        let excluded_apps = parse_clipboard_excluded_apps(
            self.domains
                .get("clipboard")
                .and_then(|d| d.get("excludedApps")),
        );
        let excl_count_str = excluded_apps.len().to_string();

        // 仅展示尚未加入名单的常见密码管理器，全部已加则自动隐藏不占空间
        let missing_presets: Vec<&'static str> = CLIPBOARD_PASSWORD_MANAGER_PRESETS
            .iter()
            .copied()
            .filter(|preset| !excluded_apps.iter().any(|cur| clipboard_exe_same(cur, preset)))
            .collect();

        let excl_input = self.ensure_clipboard_excl_input(window, cx);
        let excl_input_key = excl_input.clone();
        let excl_input_btn = excl_input.clone();

        let sep_dot = || {
            div()
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child("·")
        };

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(12.0))
            // 卡片 1：顶部数据维护与清理紧凑条 + 底部克制单行隐私护栏微注
            .child(
                elevated_card(pal)
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(52.0))
                            .px(px(14.0))
                            .py(px(10.0))
                            .flex()
                            .when(is_narrow, |d| d.flex_col().items_start_dir())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        lucide_svg("hard-drive", 14.0).text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条记录",
                                                "{{n}} records",
                                                &[("n", &total_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(fmt_bilingual(
                                                "{{n}} 条置顶",
                                                "{{n}} pinned",
                                                &[("n", &pinned_str)],
                                            )),
                                    )
                                    .child(sep_dot())
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .whitespace_nowrap()
                                            .tabular_nums()
                                            .child(format_bytes_human(db_bytes)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-priv-open-dir",
                                            i18n::tr_zh_str("打开数据目录"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "clipboard.openDataDir",
                                                json!({}),
                                                i18n::tr_zh_str("已打开剪贴板数据库存储目录"),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-clear-unpinned",
                                            i18n::tr_zh_str("清空非置顶"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .disabled(total <= pinned)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "clipboard.clearHistory",
                                                json!({ "keepPinned": true }),
                                                6000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(true);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| {
                                                                i18n::tr_zh_str("清空非置顶记录失败")
                                                            });
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    let removed = resp
                                                        .get("removed")
                                                        .and_then(Value::as_u64)
                                                        .unwrap_or(0);
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str(
                                                            "已清理 {{removed}} 条未置顶剪贴板历史记录",
                                                            &[("removed", &format!("{}", removed))],
                                                        ),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("clipboard", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-clear-all",
                                            i18n::t_or_str("", "清空全部", "Clear All"),
                                            BTN_H_COMPACT,
                                        )
                                        .danger()
                                        .flex_shrink_0()
                                        .disabled(total == 0)
                                        .icon(t3k_btn_icon("trash-2"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("确认清空全部剪贴板历史（含置顶）？"),
                                                i18n::tr_zh_str("此操作将永久删除本地历史数据库中的全部文本、图片与已置顶收藏条目，且不可恢复。"),
                                                i18n::tr_zh_str("确认全部清空"),
                                                true,
                                                "clipboard.clearHistory",
                                                json!({ "keepPinned": false }),
                                                i18n::tr_zh_str("已清空全部剪贴板历史记录（含置顶条目）"),
                                                "clipboard",
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(14.0))
                            .py(px(8.0))
                            .bg(pal.surface_elevated)
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                lucide_svg("shield-check", 13.0)
                                    .flex_shrink_0()
                                    .text_color(pal.success),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .line_height(px(crate::typography::LH_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "原生遵循 Windows 系统剪贴板隐私保护规范，自动避让受保护密码字段",
                                        "Follows native Windows clipboard privacy standards and automatically skips protected password fields",
                                    )),
                            ),
                    ),
            )
            // 卡片 2：世界级「排除监听应用」实体标签流卡片（彻底取代原始逗号长文本框）
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                lucide_svg("shield", 14.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .tabular_nums()
                                                    .child(fmt_bilingual(
                                                        "排除监听应用（{{count}}）",
                                                        "Excluded Apps ({{count}})",
                                                        &[("count", &excl_count_str)],
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .line_height(px(crate::typography::LH_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "来自名单内进程的复制内容将不会记录到剪贴板历史，点击标签右侧 × 可立即移除",
                                                "Copies from listed processes will never be saved to clipboard history; click × to remove",
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "clip-excl-screen-pick",
                                            i18n::tr_zh_str("屏幕准星抓窗"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("crosshair"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.start_native_screen_window_pick(
                                                "clipboard_excl",
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "clip-excl-pick-win",
                                            i18n::t_or_str(
                                                "",
                                                "从运行窗口选择",
                                                "Pick Running Window",
                                            ),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("app-window"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_window_picker_modal(
                                                "clipboard_excl",
                                                i18n::t_or_str(
                                                    "",
                                                    "选择剪贴板排除监听应用",
                                                    "Select Excluded Apps for Clipboard",
                                                ),
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    // 实体标签流主体
                    .child(if excluded_apps.is_empty() {
                        div()
                            .w_full()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .text_start_dir()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .line_height(px(crate::typography::LH_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "当前未排除任何进程；可使用右上角抓窗、下方一键补全或手动输入进程名添加。",
                                "No excluded processes yet. Use the window picker above, quick-add presets below, or enter a process name.",
                            ))
                            .into_any_element()
                    } else {
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(excluded_apps.into_iter().enumerate().map(|(idx, proc_name)| {
                                let rem_name = proc_name.clone();
                                let rm_tip = i18n::tr_zh("移出排除名单");
                                let icon_el = app_icon_badge(
                                    get_cached_process_icon(&proc_name),
                                    "shield",
                                    16.0,
                                    pal.text_muted,
                                );
                                removable_entity_chip_custom_icon(
                                    icon_el,
                                    proc_name,
                                    true,
                                    220.0,
                                    pal,
                                    entity_chip_remove_btn(
                                        SharedString::from(format!("clip-excl-rm-{idx}")),
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let next: Vec<String> = parse_clipboard_excluded_apps(
                                            this.domains
                                                .get("clipboard")
                                                .and_then(|d| d.get("excludedApps")),
                                        )
                                        .into_iter()
                                        .filter(|x| !clipboard_exe_same(x, &rem_name))
                                        .collect();
                                        this.persist_clipboard_excluded_apps(
                                            next,
                                            fmt_bilingual(
                                                "已将 {{app}} 移出剪贴板排除名单",
                                                "Removed {{app}} from clipboard exclusion list",
                                                &[("app", &rem_name)],
                                            ),
                                            cx,
                                        );
                                    })),
                                )
                            }))
                            .into_any_element()
                    })
                    .child(flat_divider(pal))
                    // 底部一体化紧凑添加栏 + 常见密码管理器一键补全微胶囊（仅显示未加入项）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .on_key_down(cx.listener(
                                                move |this,
                                                      ev: &gpui_kit::KeyDownEvent,
                                                      window,
                                                      cx| {
                                                    let key = ev.keystroke.key.as_str();
                                                    let m = ev.keystroke.modifiers;
                                                    if (key == "enter" || key == "return")
                                                        && !m.control
                                                        && !m.alt
                                                        && !m.shift
                                                        && !m.platform
                                                    {
                                                        this.submit_clipboard_excluded_input(
                                                            &excl_input_key,
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                },
                                            ))
                                            .child(Input::new(&excl_input).cleanable(true)),
                                    )
                                    .child(
                                        std_button(
                                            "clip-excl-add-btn",
                                            i18n::t_or_str("", "添加", "Add"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("plus"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.submit_clipboard_excluded_input(
                                                &excl_input_btn,
                                                window,
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                            .when(!missing_presets.is_empty(), |box_el| {
                                box_el.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .line_height(px(crate::typography::LH_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "常见密码管理器一键补全：",
                                                    "Quick-add password managers:",
                                                )),
                                        )
                                        .children(missing_presets.into_iter().enumerate().map(
                                            |(pi, preset_name)| {
                                                let add_tip = SharedString::from(fmt_bilingual(
                                                    "点击将 {{app}} 加入排除名单",
                                                    "Click to add {{app}} to exclusion list",
                                                    &[("app", preset_name)],
                                                ));
                                                h_dir()
                                                    .id(SharedString::from(format!(
                                                        "clip-excl-preset-{pi}"
                                                    )))
                                                    .h(px(24.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .cursor_pointer()
                                                    .text_color(pal.text_secondary)
                                                    .hover(move |s| {
                                                        s.bg(pal.wash)
                                                            .border_color(pal.border_subtle)
                                                            .text_color(pal.accent_text)
                                                    })
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(add_tip.clone()).build(w, cx)
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let _ = this.merge_clipboard_excluded_raw(
                                                            preset_name,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lucide_svg("plus", 11.0))
                                                    .child(
                                                        div()
                                                            .font_family(cached_mono_font_family())
                                                            .text_size(px(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(ltr_isolate(preset_name)),
                                                    )
                                            },
                                        )),
                                )
                            }),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 6. 快捷短语工作台 (text_expander) — 15 真实宏 + 多行编辑器 + 蓝色光标预览 + 沙盒 + 导入 + 11 敏感进程
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_text_expander_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 底座遗留单行输入框字段已由多行 Textarea（te-body-area）接管，保留读取以避免跨文件 dead_code 告警

        // 消费原生窗口拾取器 / 屏幕准星抓窗返回结果 (`picked_app:te_excl`)，自动去重追加至 excludedProcesses 并持久化
        if let Some(proc_raw) = self.ui_strings.remove("picked_app:te_excl") {
            let norm = normalize_exe_name(&proc_raw);
            if !norm.is_empty() {
                let mut cur = extract_string_list(
                    self.domains
                        .get("text_expander")
                        .and_then(|d| d.get("excludedProcesses")),
                );
                let added = !cur.iter().any(|x| x.eq_ignore_ascii_case(&norm));
                if added {
                    cur.push(norm.clone());
                }
                let dom = self
                    .domains
                    .entry("text_expander".to_string())
                    .or_insert_with(|| json!({}));
                write_dotted_value(dom, "excludedProcesses", json!(cur.clone()));
                self.invoke_host_action_and_refresh(
                    "textExpander.updateSettings",
                    json!({ "excludedProcesses": cur }),
                    if added {
                        i18n::tr_zh_fmt_str("已将 {{norm}} 加入快捷短语排除应用名单", &[("norm", &format!("{}", norm))])
                    } else {
                        i18n::tr_zh_fmt_str("{{norm}} 已在快捷短语排除名单中", &[("norm", &format!("{}", norm))])
                    },
                    "text_expander",
                    cx,
                );
            }
        }

        let is_simple_mode = matches!(self.view_mode, SettingsViewMode::Simple);
        let body_area = self.get_or_create_textarea(
            "te-body-area",
            &i18n::tr_zh_str("输入展开后的多行正文，支持点击下方 15 枚真实动态宏一键插入..."),
            3,
            8,
            window,
            cx,
        );
        let import_area = self.get_or_create_textarea(
            "te-import-json",
            &i18n::tr_zh_str("粘贴导出的短语 JSON 内容（支持 [...] 数组或 { \"rules\": [...] } 对象）..."),
            4,
            10,
            window,
            cx,
        );
        let sandbox_area = self.get_or_create_textarea(
            "te-sandbox-area",
            &i18n::tr_zh_str("在此直接输入任意已启用的触发词（如 ;date 或 ;now）立即体验展开效果..."),
            2,
            5,
            window,
            cx,
        );

        let draft_mode = self
            .ui_strings
            .get("te_draft_mode")
            .filter(|s| matches!(s.as_str(), "immediate" | "delimiter"))
            .cloned()
            .unwrap_or_else(|| "immediate".to_string());
        let draft_keep_delim = self
            .ui_flags
            .get("te_draft_keep_delim")
            .copied()
            .unwrap_or(true);
        let draft_case_sens = self
            .ui_flags
            .get("te_draft_case_sens")
            .copied()
            .unwrap_or(false);
        let draft_fw_sens = self
            .ui_flags
            .get("te_draft_fw_sens")
            .copied()
            .unwrap_or(false);
        let draft_enabled = self
            .ui_flags
            .get("te_draft_enabled")
            .copied()
            .unwrap_or(true);
        let import_open = self
            .ui_flags
            .get("te_import_open")
            .copied()
            .unwrap_or(false);
        let sandbox_collapsed = self
            .ui_flags
            .get("te_sandbox_collapsed")
            .copied()
            .unwrap_or(is_simple_mode);
        let macros_collapsed = self
            .ui_flags
            .get("te_macros_collapsed")
            .copied()
            .unwrap_or(is_simple_mode);

        let te_dom = self.domains.get("text_expander");
        let auto_exclude_sensitive = te_dom
            .and_then(|v| v.get("autoExcludeSensitiveApps"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let custom_excluded_procs =
            extract_string_list(te_dom.and_then(|v| v.get("excludedProcesses")));

        let q = self.te_filter.trim().to_ascii_lowercase();
        let filtered: Vec<Value> = self
            .te_rules
            .iter()
            .filter(|r| {
                if q.is_empty() {
                    return true;
                }
                let trig = r.get("trigger").and_then(Value::as_str).unwrap_or("");
                let rep = r.get("replacement").and_then(Value::as_str).unwrap_or("");
                let lbl = r.get("label").and_then(Value::as_str).unwrap_or("");
                trig.to_ascii_lowercase().contains(&q)
                    || rep.to_ascii_lowercase().contains(&q)
                    || lbl.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect();

        // 最多 5 个已启用规则的快捷试打触发词芯片
        let sample_triggers: Vec<(String, String, String)> = self
            .te_rules
            .iter()
            .filter(|r| r.get("enabled").and_then(Value::as_bool).unwrap_or(true))
            .filter_map(|r| {
                let trig = r.get("trigger").and_then(Value::as_str)?.trim().to_string();
                if trig.is_empty() {
                    return None;
                }
                let rep = r
                    .get("replacement")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let mode = normalize_te_mode(r.get("mode")).to_string();
                Some((trig, rep, mode))
            })
            .take(5)
            .collect();

        // 实时展开预览
        let live_body_val = body_area.read(cx).value().to_string();
        let (prev_before, prev_has_cursor, prev_after) =
            expand_text_expander_preview(&live_body_val);

        // 11 个内置受保护敏感进程列表
        let sensitive_procs: Vec<String> = self
            .domains
            .get("text_expander")
            .and_then(|v| v.get("defaultSensitiveProcesses"))
            .and_then(Value::as_array)
            .filter(|a| !a.is_empty())
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_else(|| {
                DEFAULT_SENSITIVE_PROCESSES
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect()
            });

        let body_for_new = body_area.clone();
        let body_for_save = body_area.clone();
        let body_for_macros = body_area.clone();
        let body_for_list_edit = body_area.clone();

        let macro_groups: &[&str] = &["日期时间", "剪贴板与光标", "开发与系统"];

        v_flex()
            .gap(px(14.0))
            // ── 顶部工具栏 ──────────────────────────────────────────────────
            .child(
                h_dir()
                    .gap(px(8.0))
                    .flex_wrap()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.0))
                            .child(Input::new(self.lazy_input(super::LazyInputSlot::TeSearch)).cleanable(true)),
                    )
                    .child(
                        std_button(
                            "te-toggle-form",
                            if self.te_form_open {
                                i18n::tr_zh_str("收起编辑表单")
                            } else {
                                i18n::tr_zh_str("新建快捷短语")
                            },
                            BTN_H_STANDARD,
                        )
                        .when(!self.te_form_open, |b| b.primary())
                        .when(self.te_form_open, |b| b.outline())
                        .icon(t3k_btn_icon(if self.te_form_open { "x" } else { "plus" }))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.te_form_open = !this.te_form_open;
                            if this.te_form_open {
                                this.te_editing_id = None;
                                this.ui_strings
                                    .insert("te_draft_mode".into(), "immediate".into());
                                this.ui_flags.insert("te_draft_keep_delim".into(), true);
                                this.ui_flags.insert("te_draft_case_sens".into(), false);
                                this.ui_flags.insert("te_draft_fw_sens".into(), false);
                                this.ui_flags.insert("te_draft_enabled".into(), true);
                                this.lazy_input(super::LazyInputSlot::TeTrigger)
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                this.lazy_input(super::LazyInputSlot::TeLabel)
                                    .update(cx, |s, cx| s.set_value("", window, cx));
                                body_for_new.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button(
                            "te-toggle-import",
                            if import_open {
                                i18n::tr_zh_str("收起导入区")
                            } else {
                                i18n::tr_zh_str("导入 JSON")
                            },
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("upload"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let next = !this
                                .ui_flags
                                .get("te_import_open")
                                .copied()
                                .unwrap_or(false);
                            this.ui_flags.insert("te_import_open".into(), next);
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button("te-export", i18n::tr_zh_str("导出短语集"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("download"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请从主程序启动以导出快捷短语规则集"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let q = this.pending_action_results.clone();
                                let dirty = this.async_dirty.clone();
                                call_rpc(
                                    "settings",
                                    "textExpander.exportRules",
                                    json!({}),
                                    move |v| {
                                        if let Ok(mut g) = q.lock() {
                                            g.push(("te_export".to_string(), v));
                                        }
                                        dirty.store(true, Ordering::Release);
                                    },
                                );
                                this.notify_async_dirty();
                            })),
                    ),
            )
            // ── 内嵌 JSON 合并导入区 (`textExpander.importRules`) ───────────
            .when(import_open, |col| {
                let imp_submit = import_area.clone();
                let imp_clear = import_area.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("upload", 14.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(i18n::tr_zh_str("合并导入快捷短语 JSON")),
                                        ),
                                )
                                .child(
                                    std_button("te-imp-from-export", i18n::tr_zh_str("读取上次导出文件"), BTN_H_COMPACT)
                                        .ghost()
                                        .icon(t3k_btn_icon("folder-open"))
                                        .on_click({
                                            let imp_load = import_area.clone();
                                            cx.listener(move |this, _, window, cx| {
                                                let base = std::env::var("LOCALAPPDATA")
                                                    .map(PathBuf::from)
                                                    .unwrap_or_else(|_| std::env::temp_dir());
                                                let p = base
                                                    .join("Tools3000")
                                                    .join("exports")
                                                    .join("text_expander_export.json");
                                                match std::fs::read_to_string(&p) {
                                                    Ok(txt) => {
                                                        imp_load.update(cx, |s, cx| {
                                                            s.set_value(txt, window, cx)
                                                        });
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_fmt_str("已加载 {{v1}}，确认后点击「合并导入」", &[("v1", &format!("{}", p.display()))]),
                                                            false,
                                                        ));
                                                    }
                                                    Err(_) => {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("未找到默认导出文件，请直接粘贴 JSON 内容到下方输入框"),
                                                            true,
                                                        ));
                                                    }
                                                }
                                                cx.notify();
                                            })
                                        }),
                                ),
                        )
                        .child(Textarea::new(&import_area))
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    std_button("te-imp-cancel", i18n::tr_zh_str("取消"), BTN_H_COMPACT)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_flags.insert("te_import_open".into(), false);
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-imp-run", i18n::tr_zh_str("合并导入短语"), BTN_H_COMPACT)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let raw =
                                                imp_submit.read(cx).value().trim().to_string();
                                            if raw.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请先粘贴短语 JSON 内容"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let parsed: Result<Value, _> =
                                                serde_json::from_str(&raw);
                                            let rules_val = match parsed {
                                                Ok(Value::Array(arr)) => Value::Array(arr),
                                                Ok(Value::Object(mut obj)) => {
                                                    if let Some(Value::Array(arr)) =
                                                        obj.remove("rules")
                                                    {
                                                        Value::Array(arr)
                                                    } else {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("JSON 格式不正确：缺少 rules 数组字段"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                }
                                                _ => {
                                                    this.toast_text = Some((
                                                        i18n::tr_zh_str("JSON 解析失败，请检查语法完整性"),
                                                        true,
                                                    ));
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            let expected_len = rules_val
                                                .as_array()
                                                .map(Vec::len)
                                                .unwrap_or(0);
                                            if expected_len == 0 {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("导入的 rules 数组为空"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let imp_clr = imp_clear.clone();
                                            this.call_rpc_media_cb(
                                                "textExpander.importRules",
                                                json!({ "rules": rules_val, "mode": "merge" }),
                                                8000,
                                                window,
                                                cx,
                                                move |view, resp, window, cx| {
                                                    let ok = resp
                                                        .get("success")
                                                        .and_then(Value::as_bool)
                                                        .unwrap_or(false);
                                                    if !ok {
                                                        let err = resp
                                                            .get("error")
                                                            .and_then(Value::as_str)
                                                            .map(friendly_backend_error)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("导入短语规则失败"));
                                                        view.toast_text = Some((err, true));
                                                        return;
                                                    }
                                                    let cnt = resp
                                                        .get("imported")
                                                        .and_then(Value::as_u64)
                                                        .unwrap_or(expected_len as u64);
                                                    if let Some(arr) =
                                                        resp.get("rules").and_then(Value::as_array)
                                                    {
                                                        view.te_rules = arr.clone();
                                                    }
                                                    imp_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    view.ui_flags
                                                        .insert("te_import_open".into(), false);
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已成功合并导入 {{cnt}} 条快捷短语", &[("cnt", &format!("{}", cnt))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("text_expander", cx);
                                                },
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 内嵌新建/编辑短语表单（完整 4 属性防覆写 + 多行编辑器 + 蓝色光标预览 + 15 真实宏） ──
            .when(self.te_form_open, |col| {
                let is_editing = self.te_editing_id.is_some();
                let cur_mode_save = draft_mode.clone();
                col.child(
                    elevated_card(pal)
                        .p(px(16.0))
                        .gap(px(12.0))
                        .border_color(pal.accent_border)
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(if is_editing {
                                            i18n::tr_zh_str("编辑快捷短语规则（完整保留触发模式与匹配属性）")
                                        } else {
                                            i18n::tr_zh_str("创建新的快捷短语规则")
                                        }),
                                )
                                .when(is_editing, |r| {
                                    r.child(status_pill(
                                        if draft_enabled {
                                            pal.success
                                        } else {
                                            pal.text_muted
                                        },
                                        if draft_enabled { i18n::tr_zh_str("已启用") } else { i18n::tr_zh_str("已暂停") },
                                        pal,
                                    ))
                                }),
                        )
                        // 触发词 + 标签
                        .child(
                            div()
                                .flex()
                                .when(is_narrow, |d| d.flex_col())
                                .when(!is_narrow, |d| d.flex_row_dir())
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(self.lazy_input(super::LazyInputSlot::TeTrigger)).cleanable(true)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .child(Input::new(self.lazy_input(super::LazyInputSlot::TeLabel)).cleanable(true)),
                                ),
                        )
                        // 4 项触发与匹配属性（mode / keepDelimiter / caseSensitive / fullwidthSensitive）
                        .child(
                            h_dir()
                                .gap(px(10.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    segmented_track(pal)
                                        .child(
                                            segmented_item(
                                                "te-mode-imm",
                                                i18n::tr_zh_str("立即展开 (Instant)"),
                                                draft_mode == "immediate",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "immediate".into(),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            segmented_item(
                                                "te-mode-del",
                                                i18n::tr_zh_str("边界键触发 (空格/回车/Tab)"),
                                                draft_mode == "delimiter",
                                                25.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    "delimiter".into(),
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(draft_mode == "delimiter", |r| {
                                    r.child(
                                        crate::ui_primitives::neutral_checkbox_tile(
                                            "te-opt-keep-delim",
                                            i18n::tr_zh("保留触发边界键"),
                                            draft_keep_delim,
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_draft_keep_delim".into(),
                                                !draft_keep_delim,
                                            );
                                            cx.notify();
                                        })),
                                    )
                                })
                                .child(
                                    crate::ui_primitives::neutral_checkbox_tile(
                                        "te-opt-case",
                                        i18n::tr_zh("区分大小写 (Aa)"),
                                        draft_case_sens,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert(
                                            "te_draft_case_sens".into(),
                                            !draft_case_sens,
                                        );
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    crate::ui_primitives::neutral_checkbox_tile(
                                        "te-opt-fw",
                                        i18n::tr_zh("区分全半角"),
                                        draft_fw_sens,
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags
                                            .insert("te_draft_fw_sens".into(), !draft_fw_sens);
                                        cx.notify();
                                    })),
                                ),
                        )
                        // 多行正文编辑器（实时按键同步预览）
                        .child(
                            div()
                                .w_full()
                                .on_key_up(cx.listener(|_, _, _, cx| {
                                    cx.notify();
                                }))
                                .child(Textarea::new(&body_area)),
                        )
                        // 展开效果实时预览框（蓝色 | 光标落点指示）
                        .child(
                            v_flex()
                                .p(px(11.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(5.0))
                                .child(
                                    h_dir()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("eye", 13.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("展开效果实时预览（支持 {{date±Nd}} 任意天偏移）")),
                                        ),
                                )
                                .child(if live_body_val.is_empty() {
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("输入展开正文或点击下方动态宏芯片，将在此实时预览展开结果与光标落点。"))
                                        .into_any_element()
                                } else {
                                    h_dir()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(1.0))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .text_color(pal.text_primary)
                                                .child(prev_before.replace('\n', " ↵ ")),
                                        )
                                        .when(prev_has_cursor, |r| {
                                            r.child(
                                                h_dir()
                                                    .mx(px(2.0))
                                                    .px(px(4.0))
                                                    .py(px(1.0))
                                                    .rounded(px(3.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent)
                                                    .items_center()
                                                    .gap(px(2.0))
                                                    .child(
                                                        div()
                                                            .w(px(2.0))
                                                            .h(px(13.0))
                                                            .bg(pal.accent),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child(i18n::tr_zh_str("光标")),
                                                    ),
                                            )
                                        })
                                        .when(!prev_after.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .text_color(pal.text_primary)
                                                    .child(prev_after.replace('\n', " ↵ ")),
                                            )
                                        })
                                        .into_any_element()
                                }),
                        )
                        // 15 枚 100% 真实有效动态宏（Simple 模式下默认折叠为一键展开胶囊，突出正文编辑器）
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh_str("15 枚内置动态宏（点击插入到展开正文）")),
                                                )
                                                .when(!macros_collapsed, |r| {
                                                    r.child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("支持任意天偏移：如 {{date+7d}} / {{date-30d}}")),
                                                    )
                                                }),
                                        )
                                        .child(
                                            std_button(
                                                "te-macros-toggle",
                                                if macros_collapsed {
                                                    i18n::tr_zh_str("展开 15 枚动态宏速查")
                                                } else {
                                                    i18n::tr_zh_str("收起速查")
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon(if macros_collapsed {
                                                "chevron-down"
                                            } else {
                                                "chevron-up"
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_flags.insert(
                                                    "te_macros_collapsed".into(),
                                                    !macros_collapsed,
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .when(!macros_collapsed, |col| {
                                    col.children(macro_groups.iter().enumerate().map(
                                        |(gi, gname)| {
                                            let items: Vec<_> = REAL_TEXT_EXPANDER_MACROS
                                                .iter()
                                                .filter(|m| m.group == *gname)
                                                .collect();
                                            h_dir()
                                                .gap(px(5.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .min_w(px(74.0))
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt(
                                                            "{{group}}：",
                                                            &[("group", &i18n::tr_zh_str(gname))],
                                                        )),
                                                )
                                                .children(items.into_iter().enumerate().map(
                                                    |(mi, m)| {
                                                        let tok = m.token;
                                                        let area_ins = body_for_macros.clone();
                                                        std_button(
                                                            SharedString::from(format!(
                                                                "te-rmac-{gi}-{mi}"
                                                            )),
                                                            format!("{} {}", ltr_isolate(m.token), i18n::tr_zh_str(m.label)),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .flex_shrink_0()
                                                        .on_click(cx.listener(
                                                            move |_, _, window, cx| {
                                                                let cur = area_ins
                                                                    .read(cx)
                                                                    .value()
                                                                    .to_string();
                                                                let next = format!("{cur}{tok}");
                                                                area_ins.update(cx, |s, cx| {
                                                                    s.set_value(next, window, cx)
                                                                });
                                                                cx.notify();
                                                            },
                                                        ))
                                                    },
                                                ))
                                        },
                                    ))
                                }),
                        )
                        // 保存 / 取消按钮
                        .child(
                            h_dir()
                                .justify_end()
                                .gap(px(8.0))
                                .child(
                                    std_button("te-cancel-rule", i18n::tr_zh_str("取消"), BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.te_form_open = false;
                                            this.te_editing_id = None;
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button("te-save-rule", i18n::tr_zh_str("保存短语规则"), BTN_H_STANDARD)
                                        .primary()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let trig = this
                                                .lazy_input(super::LazyInputSlot::TeTrigger)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            let rep = body_for_save.read(cx).value().to_string();
                                            let lbl = this
                                                .lazy_input(super::LazyInputSlot::TeLabel)
                                                .read(cx)
                                                .value()
                                                .trim()
                                                .to_string();
                                            if trig.is_empty() || rep.is_empty() {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("请填写触发缩写与展开内容"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            if trig.chars().count() > 64 {
                                                this.toast_text = Some((
                                                    i18n::tr_zh_str("触发缩写长度不可超过 64 个字符"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            let eid = this
                                                .te_editing_id
                                                .take()
                                                .unwrap_or_default();
                                            let payload = json!({
                                                "id": eid,
                                                "trigger": trig,
                                                "replacement": rep,
                                                "label": lbl,
                                                "enabled": draft_enabled,
                                                "mode": cur_mode_save,
                                                "caseSensitive": draft_case_sens,
                                                "fullwidthSensitive": draft_fw_sens,
                                                "keepDelimiter": draft_keep_delim,
                                            });
                                            this.te_form_open = false;
                                            this.lazy_input(super::LazyInputSlot::TeTrigger)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.lazy_input(super::LazyInputSlot::TeLabel)
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            body_for_save
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            this.invoke_host_action_and_refresh(
                                                "textExpander.upsertRule",
                                                payload,
                                                i18n::tr_zh_str("已保存快捷短语规则"),
                                                "text_expander",
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            // ── 实时体验沙盒 ───────────────────────────────────────────────
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("terminal", 14.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("实时体验沙盒")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .when(!sandbox_collapsed, |r| {
                                        let sb_clr = sandbox_area.clone();
                                        r.child(
                                            std_button("te-sb-clear", i18n::tr_zh_str("清空沙盒"), BTN_H_COMPACT)
                                                .ghost()
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |_, _, window, cx| {
                                                    sb_clr.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    cx.notify();
                                                })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "te-sb-toggle",
                                            if sandbox_collapsed { i18n::tr_zh_str("展开体验") } else { i18n::tr_zh_str("收起") },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon(if sandbox_collapsed {
                                            "chevron-down"
                                        } else {
                                            "chevron-up"
                                        }))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_flags.insert(
                                                "te_sandbox_collapsed".into(),
                                                !sandbox_collapsed,
                                            );
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .when(!sandbox_collapsed, |col| {
                        col.when(!sample_triggers.is_empty(), |c| {
                            c.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("快捷试打示例（点击演示展开）：")),
                                    )
                                    .children(sample_triggers.iter().enumerate().map(
                                        |(si, (trig, rep, mode))| {
                                            let sb_demo = sandbox_area.clone();
                                            let trig_s = trig.clone();
                                            let rep_s = rep.clone();
                                            let is_delim = mode == "delimiter";
                                            std_button(
                                                SharedString::from(format!("te-sb-chip-{si}")),
                                                if is_delim {
                                                    i18n::tr_zh_fmt_str("{{trig}} + 空格", &[("trig", &format!("{}", trig))])
                                                } else {
                                                    trig.clone()
                                                },
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let (b, _, a) =
                                                    expand_text_expander_preview(&rep_s);
                                                let expanded = format!("{b}{a}");
                                                let line = format!("{trig_s}  ->  {expanded}\n");
                                                let cur = sb_demo.read(cx).value().to_string();
                                                sb_demo.update(cx, |s, cx| {
                                                    s.set_value(format!("{cur}{line}"), window, cx)
                                                });
                                                cx.notify();
                                            }))
                                        },
                                    )),
                            )
                        })
                        .child(Textarea::new(&sandbox_area))
                    }),
            )
            // ── 短语规则列表 ────────────────────────────────────────────────
            .child(section_heading(i18n::tr_zh_fmt_str("我的快捷短语 ({{count}})", &[("count", &format!("{}", filtered.len()))]), pal))
            .child(
                elevated_card(pal).overflow_hidden().child(if filtered.is_empty() {
                    div()
                        .p(px(20.0))
                        .text_size(px(crate::typography::TYPE_BODY)).text_start_dir()
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh_str("暂无匹配的快捷短语；点击「新建快捷短语」可自由创建，如输入 ;date 自动展开今日日期"))
                        .into_any_element()
                } else {
                    v_flex()
                        .children(filtered.into_iter().enumerate().map(|(idx, r)| {
                            let id = r
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let trig = r
                                .get("trigger")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let rep = r
                                .get("replacement")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let lbl = r
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let enabled = r
                                .get("enabled")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let mode = normalize_te_mode(r.get("mode"));
                            let case_sens = r
                                .get("caseSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let fw_sens = r
                                .get("fullwidthSensitive")
                                .and_then(Value::as_bool)
                                .unwrap_or(false);
                            let keep_delim = r
                                .get("keepDelimiter")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            let hits = r.get("hitCount").and_then(Value::as_u64).unwrap_or(0);

                            let id_t = id.clone();
                            let id_e = id.clone();
                            let id_d = id;
                            let trig_e = trig.clone();
                            let trig_del = trig.clone();
                            let rep_e = rep.clone();
                            let lbl_e = lbl.clone();
                            let body_ed = body_for_list_edit.clone();
                            let rep_preview = rep.replace('\r', "").replace('\n', " ↵ ");

                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(16.0))
                                .py(px(11.0))
                                .when(idx > 0, |row| row.border_t_1().border_color(pal.divider))
                                .hover(move |s| s.bg(pal.wash))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .gap(px(3.5))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(6.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    div()
                                                        .min_w_0()
                                                        .max_w(px(190.0))
                                                        .h(px(24.0))
                                                        .px(px(7.5))
                                                        .rounded(px(6.0))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_subtle)
                                                        .flex()
                                                        .items_center()
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "te-trig-{idx}"
                                                                )),
                                                                trig,
                                                                11.8,
                                                                FontWeight::SEMIBOLD,
                                                                pal.text_primary,
                                                            )
                                                            .font_family(cached_mono_font_family()),
                                                        ),
                                                )
                                                .when(!lbl.is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .min_w_0()
                                                            .max_w(px(260.0))
                                                            .child(truncated_text_with_tooltip(
                                                                SharedString::from(format!(
                                                                    "te-lbl-{idx}"
                                                                )),
                                                                lbl,
                                                                12.8,
                                                                FontWeight::SEMIBOLD,
                                                                pal.text_primary,
                                                            )),
                                                    )
                                                })
                                                .child(inline_code_pill(
                                                    if mode == "delimiter" {
                                                        i18n::tr_zh_str("分隔符")
                                                    } else {
                                                        i18n::tr_zh_str("即时")
                                                    },
                                                    pal,
                                                ))
                                                .when(case_sens, |r| {
                                                    r.child(inline_code_pill("Aa", pal))
                                                })
                                                .when(fw_sens, |r| {
                                                    r.child(inline_code_pill(i18n::tr_zh_str("全半角"), pal))
                                                })
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_fmt_str("命中 {{hits}} 次", &[("hits", &format!("{}", hits))])),
                                                ),
                                        )
                                        .child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("te-rep-{idx}")),
                                                rep_preview,
                                                12.0,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full(),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            Switch::new(SharedString::from(format!("te-sw-{idx}")))
                                                .checked(enabled)
                                                .on_change(cx.listener(
                                                    move |this, next_en, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "textExpander.toggleRule",
                                                            json!({ "id": id_t, "enabled": *next_en }),
                                                            if *next_en {
                                                                i18n::tr_zh_str("已启用短语规则")
                                                            } else {
                                                                i18n::tr_zh_str("已暂停短语规则")
                                                            },
                                                            "text_expander",
                                                            cx,
                                                        );
                                                    },
                                                )),
                                        )
                                        .child(
                                            icon_button(
                                                SharedString::from(format!("te-ed-{idx}")),
                                                "pencil",
                                                i18n::tr_zh_str("编辑短语（完整保留所有属性）"),
                                                BTN_H_COMPACT,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.te_editing_id = Some(id_e.clone());
                                                this.te_form_open = true;
                                                this.ui_strings.insert(
                                                    "te_draft_mode".into(),
                                                    mode.to_string(),
                                                );
                                                this.ui_flags.insert(
                                                    "te_draft_keep_delim".into(),
                                                    keep_delim,
                                                );
                                                this.ui_flags
                                                    .insert("te_draft_case_sens".into(), case_sens);
                                                this.ui_flags
                                                    .insert("te_draft_fw_sens".into(), fw_sens);
                                                this.ui_flags
                                                    .insert("te_draft_enabled".into(), enabled);
                                                this.lazy_input(super::LazyInputSlot::TeTrigger).update(cx, |s, cx| {
                                                    s.set_value(trig_e.clone(), window, cx)
                                                });
                                                this.lazy_input(super::LazyInputSlot::TeLabel).update(cx, |s, cx| {
                                                    s.set_value(lbl_e.clone(), window, cx)
                                                });
                                                body_ed.update(cx, |s, cx| {
                                                    s.set_value(rep_e.clone(), window, cx)
                                                });
                                                this.scroll_main_to_top();
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            media_flat_trash_button(
                                                SharedString::from(format!("te-dl-{idx}")),
                                                i18n::tr_zh_str("删除短语"),
                                                pal,
                                            )
                                            .flex_shrink_0()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_confirm_modal(
                                                    i18n::tr_zh_str("确认删除快捷短语规则？"),
                                                    i18n::tr_zh_fmt_str("即将永久删除触发缩写「{{trig_del}}」及其展开内容，此操作不可撤销。", &[("trig_del", &format!("{}", trig_del))]),
                                                    i18n::tr_zh_str("确认删除"),
                                                    true,
                                                    "textExpander.deleteRule",
                                                    json!({ "id": id_d }),
                                                    i18n::tr_zh_fmt_str("已删除快捷短语「{{trig_del}}」", &[("trig_del", &format!("{}", trig_del))]),
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        ),
                                )
                        }))
                        .into_any_element()
                }),
            )
            // ── 底部隐私守卫卡片：自定义排除应用（接入原生窗体拾取） + 11 个内置敏感进程联动态 ──
            .child(
                elevated_card(pal)
                    .p(px(15.0))
                    .gap(px(12.0))
                    // 区域 A：自定义排除应用（支持原生窗体拾取与屏幕准星抓窗）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("app-window", 14.5)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("自定义排除应用（{{count}} 个）", &[("count", &format!("{}", custom_excluded_procs.len()))])),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                std_button(
                                                    "te-excl-pick-win",
                                                    i18n::tr_zh_str("从运行窗口 / 预设添加"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .icon(t3k_btn_icon("app-window"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_window_picker_modal(
                                                        "te_excl",
                                                        i18n::tr_zh_str("选择快捷短语排除应用"),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                std_button(
                                                    "te-excl-screen-pick",
                                                    i18n::tr_zh_str("屏幕准星抓窗"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .flex_shrink_0()
                                                .icon(t3k_btn_icon("crosshair"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.start_native_screen_window_pick(
                                                        "te_excl", cx,
                                                    );
                                                })),
                                            ),
                                    ),
                            )
                            .child(if custom_excluded_procs.is_empty() {
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("暂未添加自定义排除应用；点击右侧按钮可从运行中窗口挑选或直接用屏幕准星点选目标窗口。"))
                                    .into_any_element()
                            } else {
                                let all_excl = custom_excluded_procs.clone();
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(custom_excluded_procs.into_iter().enumerate().map(
                                        |(pi, proc_name)| {
                                            let rem_name = proc_name.clone();
                                            let cur_list = all_excl.clone();
                                            let icon_el = app_icon_badge(
                                                get_cached_process_icon(&proc_name),
                                                "shield",
                                                16.0,
                                                pal.text_muted,
                                            );
                                            removable_entity_chip_with_icon(
                                                SharedString::from(format!("te-excl-rm-{pi}")),
                                                icon_el,
                                                proc_name,
                                                i18n::tr_zh("移出排除名单"),
                                                pal,
                                                cx.listener(move |this, _, _window, cx| {
                                                    let next: Vec<String> = cur_list
                                                        .iter()
                                                        .filter(|x| {
                                                            !x.eq_ignore_ascii_case(&rem_name)
                                                        })
                                                        .cloned()
                                                        .collect();
                                                    let dom = this
                                                        .domains
                                                        .entry("text_expander".to_string())
                                                        .or_insert_with(|| json!({}));
                                                    write_dotted_value(
                                                        dom,
                                                        "excludedProcesses",
                                                        json!(next.clone()),
                                                    );
                                                    this.invoke_host_action_and_refresh(
                                                        "textExpander.updateSettings",
                                                        json!({ "excludedProcesses": next }),
                                                        i18n::tr_zh_fmt_str(
                                                            "已将 {{rem_name}} 移出排除名单",
                                                            &[("rem_name", &format!("{}", rem_name))],
                                                        ),
                                                        "text_expander",
                                                        cx,
                                                    );
                                                }),
                                            )
                                        },
                                    ))
                                    .into_any_element()
                            }),
                    )
                    .child(flat_divider(pal))
                    // 区域 B：11 个内置受保护敏感进程（与上方 te-auto-excl 开关实时联动）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(lucide_svg("shield", 14.5).text_color(
                                                if auto_exclude_sensitive {
                                                    pal.success
                                                } else {
                                                    pal.warning
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("内置受保护敏感进程（{{count}} 个 · 密码管理器与安全终端）", &[("count", &format!("{}", sensitive_procs.len()))])),
                                            )
                                            .child(status_pill(
                                                if auto_exclude_sensitive {
                                                    pal.success
                                                } else {
                                                    pal.warning
                                                },
                                                if auto_exclude_sensitive {
                                                    i18n::tr_zh_str("自动避让生效中")
                                                } else {
                                                    i18n::tr_zh_str("自动避让已关闭")
                                                },
                                                pal,
                                            )),
                                    )
                                    .when(!auto_exclude_sensitive, |r| {
                                        r.child(
                                            std_button(
                                                "te-enable-auto-excl",
                                                i18n::tr_zh_str("开启自动避让"),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("shield-check"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let dom = this
                                                    .domains
                                                    .entry("text_expander".to_string())
                                                    .or_insert_with(|| json!({}));
                                                write_dotted_value(
                                                    dom,
                                                    "autoExcludeSensitiveApps",
                                                    json!(true),
                                                );
                                                this.invoke_host_action_and_refresh(
                                                    "textExpander.updateSettings",
                                                    json!({ "autoExcludeSensitiveApps": true }),
                                                    i18n::tr_zh_str("已开启密码管理器与安全终端自动避让"),
                                                    "text_expander",
                                                    cx,
                                                );
                                            })),
                                        )
                                    }),
                            )
                            .when(!auto_exclude_sensitive, |col| {
                                col.child(notice_banner(
                                    "circle-alert",
                                    pal.warning,
                                    i18n::tr_zh_str("自动避让敏感应用当前已关闭"),
                                    i18n::tr_zh_str("你已关闭上方「自动避让密码管理器与安全终端」开关，以下内置敏感进程保护暂不生效；建议保持开启以防止密码输入误触短语展开。"),
                                    pal,
                                ))
                            })
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .when(!auto_exclude_sensitive, |r| r.opacity(0.46))
                                    .children(sensitive_procs.into_iter().map(|proc_name| {
                                        h_dir()
                                            .px(px(7.5))
                                            .py(px(2.5))
                                            .rounded(px(R_CHIP))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(app_icon_badge(
                                                get_cached_process_icon(&proc_name),
                                                "shield",
                                                14.0,
                                                pal.text_muted,
                                            ))
                                            .child(
                                                div()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(&proc_name)),
                                            )
                                    })),
                            ),
                    ),
            )
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 7. Picasa 看图器工作台 (picasa_viewer) — 缺失告警 + 格式关联概览 + UserChoice 冲突提示 + 动态真实格式高亮 + 真实快捷键
    // ═══════════════════════════════════════════════════════════════════════════
    pub(super) fn render_picasa_viewer_workbench(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let catalog_fmt_count: usize = REAL_PICASA_FORMAT_GROUPS
            .iter()
            .map(|(_, exts)| exts.len())
            .sum();
        let is_simple_mode = matches!(self.view_mode, SettingsViewMode::Simple);
        let formats_expanded = self
            .ui_flags
            .get("pic_formats_expanded")
            .copied()
            .unwrap_or(!is_simple_mode);

        let pdom = self.domains.get("picasa");
        let installed = pdom
            .and_then(|v| v.get("installed"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let exe_path = pdom
            .and_then(|v| v.get("exePath").or_else(|| v.get("binaryPath")))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let reg_cnt = pdom
            .and_then(|v| v.get("registeredCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let supported_cnt = pdom
            .and_then(|v| v.get("supportedCount"))
            .and_then(Value::as_u64)
            .filter(|&n| n > 0)
            .unwrap_or(catalog_fmt_count as u64);
        let eff_default_cnt = pdom
            .and_then(|v| v.get("effectiveDefaultCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let locked_cnt = pdom
            .and_then(|v| v.get("userChoiceLockedCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);

        let registered_set: HashSet<String> = pdom
            .and_then(|v| v.get("registeredExtensions"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // ── 异常告警：仅在未检测到看图器二进制组件时显示（模块总开关统一收归「功能模块」） ──
            .when(!installed, |col| {
                col.child(notice_banner(
                    "circle-alert",
                    pal.danger,
                    i18n::tr_zh_str("未找到 Picasa 极速看图器组件"),
                    i18n::tr_zh_str("请检查安装目录完整性或是否被安全软件隔离；修复后点击下方「刷新状态」即可恢复。"),
                    pal,
                ))
            })
            // ── 卡片 1：图片格式关联管理 + 快捷体验 + 动态真实格式矩阵（Simple 默认精简收起） ──
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("图片格式关联管理")),
                                            )
                                            .child(micro_tag(
                                                i18n::tr_zh_fmt_str("已关联 {{reg_cnt}} / {{supported_cnt}}", &[("reg_cnt", &format!("{}", reg_cnt)), ("supported_cnt", &format!("{}", supported_cnt))]),
                                                reg_cnt > 0,
                                                pal,
                                            )),
                                    )
                                    .when(!exe_path.is_empty(), |c| {
                                        c.child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("folder", 12.0)
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "pic-exe-path",
                                                        i18n::tr_zh_fmt_str("组件路径：{{exe_path}}", &[("exe_path", &format!("{}", exe_path))]),
                                                        11.8,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        std_button("pic-launch", i18n::tr_zh_str("测试打开看图器"), BTN_H_COMPACT)
                                            .outline()
                                            .flex_shrink_0()
                                            .disabled(!installed)
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.launchViewer",
                                                    json!({}),
                                                    i18n::tr_zh_str("已拉起 Picasa 看图器"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            "pic-refresh-st",
                                            "refresh-cw",
                                            i18n::tr_zh_str("刷新格式关联状态"),
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_rpc_into(
                                                "picasa",
                                                "picasaViewer.getStatus",
                                                json!({}),
                                                cx,
                                            );
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("正在刷新 Picasa 格式关联状态"), false));
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    // UserChoice 系统默认应用锁冲突温和提示条
                    .when(installed && locked_cnt > 0, |col| {
                        col.child(
                            h_dir()
                                .px(px(12.0))
                                .py(px(9.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(8.0))
                                .items_start()
                                .child(
                                    lucide_svg("circle-alert", 15.0)
                                        .flex_shrink_0()
                                        .mt(px(1.5))
                                        .text_color(pal.warning),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt_str("当前已有 {{eff_default_cnt}} 种格式作为系统默认生效；另有 {{locked_cnt}} 种格式被 Windows UserChoice 默认应用锁保护，可点击下方「打开系统默认应用」手动确认一次即可接管。", &[("eff_default_cnt", &format!("{}", eff_default_cnt)), ("locked_cnt", &format!("{}", locked_cnt))])),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pic-assoc-all",
                                            i18n::tr_zh_fmt_str("一键全选关联 ({{supported_cnt}} 格式)", &[("supported_cnt", &format!("{}", supported_cnt))]),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .disabled(!installed)
                                        .icon(t3k_btn_icon("layers"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.associateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                move |view, resp, _, cx| {
                                                    let total_fmt = resp
                                                        .get("status")
                                                        .and_then(|st| st.get("supportedCount"))
                                                        .and_then(Value::as_u64)
                                                        .filter(|&n| n > 0)
                                                        .unwrap_or(catalog_fmt_count as u64);
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已完成全部 {{total_fmt}} 种图片格式注册关联", &[("total_fmt", &format!("{}", total_fmt))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .when(!is_simple_mode || formats_expanded, |r| {
                                        r.child(
                                            std_button(
                                                "pic-custom-fmt",
                                                i18n::tr_zh_str("自定义勾选格式"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .disabled(!installed)
                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.openFormatConfig",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开 Picasa 自定义图片格式勾选器"),
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .when(!is_simple_mode || formats_expanded || locked_cnt > 0, |r| {
                                        r.child(
                                            std_button(
                                                "pic-def-apps",
                                                i18n::tr_zh_str("打开系统默认应用"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.openDefaultApps",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开 Windows 默认应用设置"),
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "pic-unassoc-all",
                                            i18n::tr_zh_str("全部取消关联"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .disabled(!installed || reg_cnt == 0)
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.unassociateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已取消 Picasa 全部图片格式关联"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "pic-toggle-formats",
                                    if formats_expanded {
                                        i18n::tr_zh_str("收起格式明细")
                                    } else {
                                        i18n::tr_zh_fmt_str("展开全部 {{supported_cnt}} 种格式明细", &[("supported_cnt", &format!("{}", supported_cnt))])
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon(if formats_expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.insert(
                                        "pic_formats_expanded".into(),
                                        !formats_expanded,
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    // REAL_PICASA_FORMAT_GROUPS 真实格式矩阵（Simple 默认折叠，Standard/Advanced 默认直展）
                    .when(formats_expanded, |col| {
                        col.child(v_flex().children(REAL_PICASA_FORMAT_GROUPS.iter().map(
                            |(grp, exts)| {
                                v_flex()
                                    .py(px(9.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(*grp)),
                                    )
                                    .child(
                                        h_dir().gap(px(5.0)).flex_wrap().children(exts.iter().map(
                                            |ext| {
                                                let is_reg = registered_set
                                                    .contains(&ext.to_ascii_lowercase());
                                                let upper_lbl =
                                                    format!(".{}", ext.to_ascii_uppercase());
                                                h_dir()
                                                    .px(px(7.0))
                                                    .py(px(2.0))
                                                    .rounded(px(R_CHIP))
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .bg(if is_reg {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .border_1()
                                                    .border_color(if is_reg {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .when(is_reg, |c| {
                                                        c.child(
                                                            div()
                                                                .size(px(5.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if is_reg {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if is_reg {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(upper_lbl),
                                                    )
                                            },
                                        )),
                                    )
                            },
                        )))
                    }),
            )
            // ── 卡片 3：快捷键速查卡（100% 对齐 src/viewer/src/app.rs） ────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("keyboard", 14.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("看图器常用操作快捷键（100% 实机键位）")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .flex_wrap()
                            .children(PICASA_REAL_SHORTCUTS.iter().map(|(keys, desc)| {
                                h_dir()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(kbd_cap(&i18n::tr_zh_str(keys), pal))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh(*desc)),
                                    )
                            })),
                    ),
            )
            // ── 卡片 4：诚实边界说明微卡片 ───────────────────────────────────
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(14.0))
                    .py(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(9.0))
                    .items_start()
                    .child(
                        lucide_svg("info", 15.0)
                            .flex_shrink_0()
                            .mt(px(1.5))
                            .text_color(pal.accent_text),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("功能边界说明（纯 Rust 复刻轻量极速看图器）")),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("本模块专注于复刻经典 Picasa Photo Viewer 的毫秒级悬浮看图、{{supported_cnt}} 种格式解码、平滑缩放、360° 全景与一键桌面贴图体验；不包含原版 Google Picasa 的相册库索引、人脸聚类或照片修图套件。", &[("supported_cnt", &format!("{}", supported_cnt))])),
                            ),
                    ),
            )
    }
}

/// 格式化 #250 OCR 安全 CPU 模式冷却剩余时间
fn format_safe_cpu_cooldown_text(remaining_sec: u64) -> String {
    if remaining_sec >= 60 {
        let mins = remaining_sec.div_ceil(60);
        i18n::tr_zh_fmt_str("约 {{mins}} 分后自动恢复 GPU", &[("mins", &format!("{}", mins))])
    } else if remaining_sec > 0 {
        i18n::tr_zh_fmt_str("约 {{remaining_sec}} 秒后自动恢复 GPU", &[("remaining_sec", &format!("{}", remaining_sec))])
    } else {
        i18n::tr_zh_str("冷却已就绪，可立即恢复 GPU")
    }
}

/// 将自定义多模态识图超时毫秒数夹紧至后端合法边界 (3000..=60000 ms)
fn clamp_custom_vlm_timeout_ms(raw_ms: i64) -> i64 {
    raw_ms.clamp(3_000, 60_000)
}

/// 构造 `ocr.updateSettings` 的自定义多模态识图增量载荷（严格对齐后端字段；仅当用户输入新 API Key 时写入 `customVlmApiKey`）
fn build_ocr_custom_vlm_update_payload(
    enabled: bool,
    reuse_translate_creds: bool,
    base_url: &str,
    new_api_key: &str,
    model: &str,
    fallback_local: bool,
    timeout_ms: i64,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("customVlmEnabled".into(), json!(enabled));
    obj.insert(
        "customVlmReuseTranslateCreds".into(),
        json!(reuse_translate_creds),
    );
    obj.insert("customVlmModel".into(), json!(model.trim()));
    obj.insert("customVlmFallbackLocal".into(), json!(fallback_local));
    obj.insert(
        "customVlmTimeoutMs".into(),
        json!(clamp_custom_vlm_timeout_ms(timeout_ms)),
    );
    if !reuse_translate_creds {
        obj.insert("customVlmBaseUrl".into(), json!(base_url.trim()));
        let trimmed_key = new_api_key.trim();
        if !trimmed_key.is_empty() {
            obj.insert("customVlmApiKey".into(), json!(trimmed_key));
        }
    }
    Value::Object(obj)
}

/// 构造 `ocr.testCustomVlm` 的联机测试载荷（严格对齐后端字段名）
fn build_ocr_custom_vlm_test_payload(
    reuse_translate_creds: bool,
    base_url: &str,
    new_api_key: &str,
    model: &str,
    timeout_ms: i64,
) -> Value {
    let mut obj = serde_json::Map::new();
    obj.insert("reuseTranslateCreds".into(), json!(reuse_translate_creds));
    obj.insert("model".into(), json!(model.trim()));
    obj.insert(
        "timeoutMs".into(),
        json!(clamp_custom_vlm_timeout_ms(timeout_ms)),
    );
    if !reuse_translate_creds {
        obj.insert("baseUrl".into(), json!(base_url.trim()));
        let trimmed_key = new_api_key.trim();
        if !trimmed_key.is_empty() {
            obj.insert("apiKey".into(), json!(trimmed_key));
        }
    }
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_cpu_cooldown_text_formats_minutes_seconds_and_ready_cleanly() {
        assert_eq!(format_safe_cpu_cooldown_text(0), "冷却已就绪，可立即恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(42), "约 42 秒后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(60), "约 1 分后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(61), "约 2 分后自动恢复 GPU");
        assert_eq!(format_safe_cpu_cooldown_text(1800), "约 30 分后自动恢复 GPU");
    }

    #[test]
    fn clipboard_excluded_apps_parses_csv_and_array_preserving_case_and_deduping() {
        let csv_val = json!("KeePass.exe, 1Password.exe; keepass.exe，Bitwarden, \"C:\\Apps\\Enpass.exe\"");
        let parsed_csv = parse_clipboard_excluded_apps(Some(&csv_val));
        assert_eq!(
            parsed_csv,
            vec!["KeePass.exe", "1Password.exe", "Bitwarden", "Enpass.exe"]
        );
        assert_eq!(
            parsed_csv.join(","),
            "KeePass.exe,1Password.exe,Bitwarden,Enpass.exe"
        );

        let arr_val = json!(["Bitwarden.exe", "bitwarden", "LastPass.exe", "  "]);
        let parsed_arr = parse_clipboard_excluded_apps(Some(&arr_val));
        assert_eq!(parsed_arr, vec!["Bitwarden.exe", "LastPass.exe"]);

        assert!(clipboard_exe_same("KeePass.exe", "keepass"));
        assert!(clipboard_exe_same("1Password.exe", "1password.exe"));
        assert!(!clipboard_exe_same("KeePass.exe", "KeePassXC.exe"));
    }

    #[test]
    fn preview_capture_filename_template_expands_tokens_falls_back_and_sanitizes() {
        // 1. 完整占位符展开与样例对齐
        assert_eq!(
            preview_capture_filename_template("Tools3000_{datetime}_{app}_{seq}", "png"),
            "Tools3000_20261216_193045_Code_001.png"
        );
        assert_eq!(
            preview_capture_filename_template("{date}-{time}-{window}", "JPG"),
            "20261216-193045-main.cpp.jpg"
        );

        // 2. 空模板与纯空白兜底默认模板
        assert_eq!(
            preview_capture_filename_template("", "webp"),
            "Tools3000_20261216_193045.webp"
        );
        assert_eq!(
            preview_capture_filename_template("   ", ".PNG"),
            "Tools3000_20261216_193045.png"
        );

        // 3. 非法路径字符与控制字符自动清洗，且无残留禁用字符
        let sanitized = preview_capture_filename_template(
            "Shot:{date}/sub\\<bad>*?\"|{app}\t{seq}...",
            "png",
        );
        assert!(sanitized.ends_with(".png"));
        for bad in ['\\', '/', ':', '*', '?', '"', '<', '>', '|', '\t'] {
            assert!(
                !sanitized.contains(bad),
                "sanitized filename '{sanitized}' must not contain '{bad:?}'"
            );
        }
        assert!(sanitized.contains("20261216"));
        assert!(sanitized.contains("Code"));
        assert!(sanitized.contains("001"));

        // 4. Windows 保留设备名防护 & 避免重复追加后缀
        assert_eq!(
            preview_capture_filename_template("CON", "png"),
            "CON_capture.png"
        );
        assert_eq!(
            preview_capture_filename_template("Tools3000_{datetime}.png", "png"),
            "Tools3000_20261216_193045.png"
        );

        // 5. 智能追加占位符芯片
        assert_eq!(
            append_capture_filename_token("Tools3000_{datetime}", "{app}"),
            "Tools3000_{datetime}_{app}"
        );
        assert_eq!(
            append_capture_filename_token("Tools3000_", "{seq}"),
            "Tools3000_{seq}"
        );
        assert_eq!(append_capture_filename_token("", "{date}"), "{date}");
    }

    #[test]
    fn history_composite_filter_supports_starred_source_app_and_window_title() {
        let items = vec![
            json!({
                "id": 101,
                "width": 1920,
                "height": 1080,
                "timestamp": "2026-12-16 19:30:00",
                "filePath": "C:\\Captures\\Tools3000_20261216_193000.png",
                "sourceApp": "Code.exe",
                "windowTitle": "main.cpp - Tools3000 - Visual Studio Code",
                "starred": true
            }),
            json!({
                "id": 102,
                "width": 1280,
                "height": 720,
                "timestamp": "2026-12-16 19:31:00",
                "filePath": "C:\\Captures\\Tools3000_20261216_193100.png",
                "sourceApp": "chrome.exe",
                "windowTitle": "GitHub Pull Request #420",
                "starred": false
            }),
            json!({
                "id": 103,
                "width": 800,
                "height": 600,
                "timestamp": "2026-12-16 19:32:00",
                "filePath": "",
                "sourceApp": "code.exe",
                "windowTitle": "settings_pages_media.rs - Visual Studio Code",
                "starred": false
            }),
            json!({
                "id": 104,
                "width": 640,
                "height": 480,
                "timestamp": "2026-12-16 19:33:00",
                "filePath": "C:\\Captures\\note.png",
                "sourceApp": "",
                "windowTitle": "",
                "starred": true
            }),
        ];

        // 1. 来源应用去重计数（忽略大小写归并 Code.exe + code.exe = 2，按频次降序排列）
        let apps = collect_history_source_apps(&items);
        assert_eq!(apps, vec![("Code.exe".to_string(), 2), ("chrome.exe".to_string(), 1)]);

        // 2. 仅收藏筛选
        assert_eq!(filter_history_indices(&items, "", true, ""), vec![0, 3]);

        // 3. 按来源应用筛选（忽略大小写）
        assert_eq!(filter_history_indices(&items, "", false, "CODE.EXE"), vec![0, 2]);

        // 4. 按窗口标题关键字筛选
        assert_eq!(filter_history_indices(&items, "pull request", false, ""), vec![1]);
        assert_eq!(
            filter_history_indices(&items, "settings_pages_media.rs", false, ""),
            vec![2]
        );

        // 5. 三维复合筛选：仅收藏 + 来源应用 + 窗口标题关键字
        assert_eq!(
            filter_history_indices(&items, "main.cpp", true, "Code.exe"),
            vec![0]
        );
        assert!(filter_history_indices(&items, "settings_pages_media", true, "Code.exe").is_empty());
    }

    #[test]
    fn ocr_custom_vlm_payload_builders_align_with_backend_rpc_contract() {
        assert_eq!(clamp_custom_vlm_timeout_ms(500), 3_000);
        assert_eq!(clamp_custom_vlm_timeout_ms(30_000), 30_000);
        assert_eq!(clamp_custom_vlm_timeout_ms(120_000), 60_000);

        // 1. 独立凭据且留空 API Key 时绝不发送 customVlmApiKey（避免误清空已保存密钥）
        let upd_keep = build_ocr_custom_vlm_update_payload(
            true,
            false,
            " https://api.openai.com/v1 ",
            "   ",
            " qwen-vl-max ",
            true,
            25_000,
        );
        assert_eq!(upd_keep["customVlmEnabled"], json!(true));
        assert_eq!(upd_keep["customVlmReuseTranslateCreds"], json!(false));
        assert_eq!(upd_keep["customVlmBaseUrl"], json!("https://api.openai.com/v1"));
        assert_eq!(upd_keep["customVlmModel"], json!("qwen-vl-max"));
        assert_eq!(upd_keep["customVlmFallbackLocal"], json!(true));
        assert_eq!(upd_keep["customVlmTimeoutMs"], json!(25_000));
        assert!(upd_keep.get("customVlmApiKey").is_none());

        // 2. 输入新密钥时携带 customVlmApiKey，超时夹紧
        let upd_new = build_ocr_custom_vlm_update_payload(
            true,
            false,
            "http://127.0.0.1:11434/v1",
            " sk-test-123 ",
            "llava:13b",
            false,
            999_999,
        );
        assert_eq!(upd_new["customVlmApiKey"], json!("sk-test-123"));
        assert_eq!(upd_new["customVlmTimeoutMs"], json!(60_000));
        assert_eq!(upd_new["customVlmFallbackLocal"], json!(false));

        // 3. 复用翻译凭据时测试载荷不覆写 baseUrl/apiKey
        let test_reuse = build_ocr_custom_vlm_test_payload(
            true,
            "https://ignored.example.com/v1",
            "sk-ignored",
            "gpt-4o-mini",
            1_000,
        );
        assert_eq!(test_reuse["reuseTranslateCreds"], json!(true));
        assert_eq!(test_reuse["model"], json!("gpt-4o-mini"));
        assert_eq!(test_reuse["timeoutMs"], json!(3_000));
        assert!(test_reuse.get("baseUrl").is_none());
        assert!(test_reuse.get("apiKey").is_none());

        // 4. 独立凭据测试载荷精确传 baseUrl & apiKey
        let test_own = build_ocr_custom_vlm_test_payload(
            false,
            "https://openrouter.ai/api/v1",
            "sk-or-abc",
            "google/gemini-2.5-flash",
            45_000,
        );
        assert_eq!(test_own["reuseTranslateCreds"], json!(false));
        assert_eq!(test_own["baseUrl"], json!("https://openrouter.ai/api/v1"));
        assert_eq!(test_own["apiKey"], json!("sk-or-abc"));
        assert_eq!(test_own["model"], json!("google/gemini-2.5-flash"));
        assert_eq!(test_own["timeoutMs"], json!(45_000));
    }

    #[test]
    fn capture_toolbar_customizer_registry_normalization_presets_and_drag_reorder_work() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        // 1. 权威 20 项 ID 完整唯一且全部图标真实内嵌于 assets_icons.rs
        assert_eq!(CAPTURE_TOOLBAR_ITEMS.len(), 20);
        let mut seen = HashSet::new();
        for item in CAPTURE_TOOLBAR_ITEMS {
            assert!(seen.insert(item.id), "duplicate toolbar item id: {}", item.id);
            let path = t3k_icon_path(item.icon);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("load ok");
            assert!(
                loaded.is_some(),
                "missing embedded svg for toolbar item {} -> {}",
                item.id,
                path
            );
        }

        // 2. 顺序归一化：去重、忽略未知项、自动补全遗漏项，长度恒为 20
        let raw_order = vec![
            "save".to_string(),
            "copy".to_string(),
            "unknown_ghost".to_string(),
            "save".to_string(),
            "ocr".to_string(),
        ];
        let norm_order = normalize_capture_toolbar_order(&raw_order);
        assert_eq!(norm_order.len(), 20);
        assert_eq!(&norm_order[..3], &["save", "copy", "ocr"]);
        assert_eq!(norm_order[3], "shape");

        // 3. 隐藏项归一化：去重与过滤未知项
        let norm_hidden = normalize_capture_toolbar_hidden(&[
            "beauty".into(),
            "nope".into(),
            "beauty".into(),
            "scroll".into(),
        ]);
        assert_eq!(norm_hidden, vec!["beauty".to_string(), "scroll".to_string()]);

        // 4. 3 套场景预设精确匹配
        let def_order = default_capture_toolbar_order();
        assert_eq!(active_capture_toolbar_preset(&def_order, &[]), Some("full"));
        let lite_hidden: Vec<String> = CAPTURE_TOOLBAR_PRESETS[1]
            .hidden
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            active_capture_toolbar_preset(&def_order, &lite_hidden),
            Some("annotate_lite")
        );
        let min_hidden: Vec<String> = CAPTURE_TOOLBAR_PRESETS[2]
            .hidden
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        assert_eq!(
            active_capture_toolbar_preset(&def_order, &min_hidden),
            Some("minimal")
        );
        // 极简快截恰好保留 10 项核心工具
        assert_eq!(CAPTURE_TOOLBAR_ITEMS.len() - min_hidden.len(), 10);
        // 一旦打乱顺序，不再命中任何固定顺序预设
        assert_eq!(active_capture_toolbar_preset(&norm_order, &[]), None);

        // 5. 原生指针拖拽状态机：4px 死区、槽位计算与重排结果
        let mut drag = CaptureToolbarDrag::start("shape".into(), 0, 100.0, 200.0);
        assert!(!drag.active);
        // 2px 微抖不触发激活
        drag.update_pointer(101.0, 202.0, def_order.len());
        assert!(!drag.active);
        assert!(drag.clone().finish(&def_order).is_none());

        // 向下拖动 3 行高度 -> 激活并重排至索引 3
        let changed = drag.update_pointer(101.0, 200.0 + CAPTURE_TOOLBAR_ROW_H * 3.0, def_order.len());
        assert!(changed);
        assert!(drag.active);
        let reordered = drag.finish(&def_order).expect("must reorder after crossing deadzone");
        assert_eq!(reordered.len(), 20);
        assert_eq!(reordered[0], "pen");
        assert!(reordered.iter().position(|x| x == "shape").unwrap() >= 2);

        // 移动到自身或紧邻槽位返回 None（零无意义重排与 RPC）
        assert!(reorder_capture_toolbar_slice(&def_order, 2, 2).is_none());
        assert!(reorder_capture_toolbar_slice(&def_order, 2, 3).is_none());
        let moved_top = reorder_capture_toolbar_slice(&def_order, 19, 0).expect("move last to first");
        assert_eq!(moved_top[0], "save");
        assert_eq!(moved_top[1], "shape");
    }
}
