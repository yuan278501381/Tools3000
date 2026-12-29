//! 双行微晶工具栏布局、选区侧边 4 颗圆钮、防跳动锁定锚点与 config.json 持久化 (`toolbar_layout.rs`)。
//!
//! 1:1 对照 `main:CaptureToolbarLayout.cpp`、`CaptureToolbarConfig.h`、`CaptureRendererToolbar.cpp`：
//! - 修正 Standard / Minimal 默认预设隐藏列表 100% 对齐 `main`；
//! - 主工具栏按恒定双层预留高度锁定锚点（左对齐 `selection.left`，优先底外且副栏向下 -> 顶外且副栏向上 -> 选区内底），
//!   开关二级属性栏时主栏 **0px 位移**；
//! - 实现选区外侧 4 颗自适应悬浮圆钮（圆角 / 比例 / 全屏还原 / 重置）及其 4 级零重叠布局；
//! - 完整支持录屏选区下拉菜单、分体双舱麦克风与高级设置入口；
//! - 二级属性条规格已拆分至 `secondary_bar.rs`，渲染已拆分至 `toolbar_render.rs`，严控单文件行数。

use serde_json::{Value, json};
use t3k_capture_grab::{AspectRatioPreset, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{
    BeautyShellOptions, DropdownType, LineCapStyle, MarkupColor, MarkupPreferences, MarkupTool,
    NumberBadgeShape, SliderPopupType, StylePopoverType, SubmenuKind, TextMarkupMode,
};
use t3k_graphics::{
    HudAvoidanceEngine, MonitorWorkArea, PointF, RectF, RectI, VectorIconId,
};

use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::live_window::secondary_bar::build_secondary_specs;
use crate::capture::live_window::toolbar_render::button_has_dropdown_indicator;
#[cfg(test)]
use crate::capture::live_window::toolbar_render::compute_toolbar_icon_target_rect;
pub use crate::capture::live_window::toolbar_render::{
    draw_dual_toolbar_d2d, draw_dual_toolbar_ex_d2d, hit_test_toolbar_button,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::load_sandbox_config;
use crate::overlay_i18n::OverlayI18n;

pub const DEFAULT_TOOLBAR_ORDER: &[&str] = &[
    "rect",
    "ellipse",
    "line",
    "pen",
    "arrow",
    "text",
    "number",
    "magnifier",
    "mosaic",
    "spotlight",
    "inpaint",
    "eraser",
    "undo",
    "redo",
    "ocr",
    "translate",
    "qrcode",
    "pin",
    "scroll",
    "record",
    "beauty",
    "watermark",
    "aspect_ratio",
    "copy",
    "save",
];

/// 工具栏一键预设枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureToolbarPreset {
    Full,
    Standard,
    Minimal,
}

/// 主/副/侧边工具栏原子按钮指令枚举。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolbarCommand {
    SelectTool(MarkupTool),
    SelectColor(MarkupColor),
    ChooseCustomColor,
    #[allow(dead_code)]
    ClearColorChannel,
    ToggleShapeFill,
    ToggleShapeBorder,
    OpenStylePopover(StylePopoverType),
    OpenSlider(SliderPopupType),
    OpenDropdown(DropdownType),
    OpenSubmenu(SubmenuKind),
    SelectStartCap(LineCapStyle),
    SelectEndCap(LineCapStyle),
    SelectMosaicType(i32),
    ToggleEffectFreehand(bool),
    SelectTextMarkupMode(TextMarkupMode),
    ToggleCurveMode,
    SetLineCurveMode(bool),
    ToggleTextBold,
    ToggleTextItalic,
    ToggleTextUnderline,
    ToggleCurvedText,
    SetCurvedTextMode(bool),
    SetNumberShape(NumberBadgeShape),
    ResetNumberCounter,
    SetSpotlightEllipse(bool),
    ToggleSpotlightBorder,
    SetMagnifierCalloutMode(bool),
    SetMagnifierShape(NumberBadgeShape),
    CycleMagnifierScale,
    ToggleMagnifierBadge,
    ToggleBeautyShell,
    ToggleBeautyShadow,
    ToggleCaptureWatermark,
    ToggleAspectRatioPopup,
    Undo,
    Redo,
    ClearAnnotations,
    ExtractText,
    Translate,
    CycleTranslateMode,
    ScanQrCode,
    PinWindow,
    ScrollCapture,
    StartCollage,
    StartRecord,
    Copy,
    QuickSave,
    SaveAs,
    ToggleToolbarCustomizer,
    Cancel,
    Confirm,
    // 选区侧边 4 颗自适应圆钮
    SideToggleCornerRadius,
    SideCycleAspectRatio,
    SideInvertSelection,
    SideResetSelection,
    // 录屏选区模式专有控制
    RecordCycleScope,
    RecordCycleFormat,
    RecordCycleFps,
    RecordCycleQuality,
    RecordToggleStudio,
    RecordCycleClickEffect,
    RecordToggleKeycast,
    RecordToggleMic,
    RecordSelectMicSource,
    RecordToggleSys,
    RecordToggleSettingsMenu,
    RecordStartConfirm,
}

/// 录屏选区工具栏与美化额外实时会话状态（向后兼容 `ToolbarLayoutInput` 签名）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordToolbarExtras {
    pub scope_idx: usize,
    pub show_click_effects: bool,
    pub zoom_effect_mode: i32,
    pub include_keycast: bool,
    pub beauty_shadow: bool,
}

impl Default for RecordToolbarExtras {
    fn default() -> Self {
        Self {
            scope_idx: 0,
            show_click_effects: false,
            zoom_effect_mode: 0,
            include_keycast: true,
            beauty_shadow: true,
        }
    }
}

/// 扩展求解上下文（主栏防抖锁定锚点、选区圆角、全屏反选态、完整美壳配置）。
#[derive(Debug, Clone, Default)]
pub struct ToolbarExtraContext<'a> {
    pub beauty_options: Option<&'a BeautyShellOptions>,
    pub locked_anchor: Option<(f32, f32, bool)>,
    pub selection_corner_radius: f32,
    pub has_saved_invert: bool,
    pub is_modeless: bool,
    pub record_mic_label: &'a str,
}

/// 工具栏可见按钮渲染与命中项。
#[derive(Debug, Clone)]
pub struct ToolbarButtonItem {
    pub custom_id: &'static str,
    pub command: ToolbarCommand,
    pub icon: Option<VectorIconId>,
    pub label: String,
    pub tooltip: String,
    pub swatch_color: Option<MarkupColor>,
    pub is_palette_indicator: bool,
    /// 属性色卡处于禁用/关闭态时绘制红色斜杠指示（对照 `main` 边框/填充/描边色卡）。
    pub swatch_disabled: bool,
    /// 属于 Apple Segmented Control 内凹轨道分组。
    pub in_segmented_group: bool,
    pub rect: RectF,
    pub is_active: bool,
    pub is_confirm: bool,
    pub is_danger: bool,
    pub is_disabled: bool,
    pub is_secondary: bool,
    pub separator_before: bool,
}

/// 双行工具栏 + 选区侧边 4 颗圆钮完整几何与交互快照（虚拟画布绝对坐标）。
#[derive(Debug, Clone, Default)]
pub struct CaptureToolbarLayoutResult {
    pub primary_rect: RectF,
    pub secondary_rect: RectF,
    pub grip_rect: RectF,
    pub primary_buttons: Vec<ToolbarButtonItem>,
    pub secondary_buttons: Vec<ToolbarButtonItem>,
    pub side_bar_rect: RectF,
    pub side_buttons: Vec<ToolbarButtonItem>,
    pub side_bar_horizontal: bool,
    /// 本次求解产生的防抖主栏锚点 `(x, y, secondary_below)`，供调用方写回 `locked_toolbar_anchor`。
    pub resolved_anchor: Option<(f32, f32, bool)>,
    pub ui_scale: f32,
}

/// 栏内 `Alt` 直拖排序 / 拖出隐藏状态。
#[derive(Debug, Clone, Default)]
#[allow(dead_code)]
pub struct AltInlineDragState {
    pub active: bool,
    pub tool_id: String,
    pub start_pt: (i32, i32),
    pub cur_pt: (i32, i32),
    pub dragged_outside: bool,
}

/// 工具栏布局构建输入（字段签名与外部调用方 `visual_snapshot.rs` 100% 兼容）。
#[allow(dead_code)]
pub struct ToolbarLayoutInput<'a> {
    pub selection: RectI,
    pub mode: OverlayModeKind,
    pub lifecycle: OverlayLifecycleState,
    pub active_tool: Option<MarkupTool>,
    pub prefs: &'a MarkupPreferences,
    pub can_undo: bool,
    pub can_redo: bool,
    pub has_annotations: bool,
    pub beauty_enabled: bool,
    pub watermark_enabled: bool,
    pub aspect_ratio: AspectRatioPreset,
    pub toolbar_order: &'a [String],
    pub toolbar_hidden: &'a [String],
    pub has_custom_origin: bool,
    pub custom_origin: PointF,
    pub monitors: &'a [MonitorWorkArea],
    pub is_customizer_open: bool,
    pub record_format_idx: usize,
    pub record_fps: u32,
    pub record_bitrate_mbps: u32,
    pub record_studio_mode: bool,
    pub record_mic: bool,
    pub record_sys: bool,
}

/// 归一化工具顺序列表（补齐遗漏项并移除未知项）。
pub fn normalize_toolbar_order(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(DEFAULT_TOOLBAR_ORDER.len());
    for item in raw {
        let id = if item == "shape" { "rect" } else { item.as_str() };
        if DEFAULT_TOOLBAR_ORDER.contains(&id) && !out.iter().any(|x| x == id) {
            out.push(id.to_string());
        }
    }
    for &def in DEFAULT_TOOLBAR_ORDER {
        if !out.iter().any(|x| x == def) {
            out.push(def.to_string());
        }
    }
    out
}

/// 归一化隐藏工具列表。
pub fn normalize_toolbar_hidden(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        if DEFAULT_TOOLBAR_ORDER.contains(&item.as_str()) && !out.iter().any(|x| x == item) {
            out.push(item.clone());
        }
    }
    out
}

/// 按预设返回隐藏按钮列表（1:1 严格对齐 `main:CaptureToolbarConfig.h:168`）。
pub fn hidden_ids_for_preset(preset: CaptureToolbarPreset) -> Vec<String> {
    match preset {
        CaptureToolbarPreset::Full => Vec::new(),
        CaptureToolbarPreset::Standard => vec![
            "spotlight",
            "magnifier",
            "inpaint",
            "eraser",
            "qrcode",
            "beauty",
            "watermark",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        CaptureToolbarPreset::Minimal => vec![
            "pen",
            "number",
            "magnifier",
            "spotlight",
            "inpaint",
            "eraser",
            "redo",
            "translate",
            "qrcode",
            "scroll",
            "record",
            "beauty",
            "watermark",
            "aspect_ratio",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    }
}

/// 重排工具栏顺序。
pub fn reorder_toolbar_order(current: &[String], from_id: &str, target_idx: usize) -> Vec<String> {
    let mut order = normalize_toolbar_order(current);
    let Some(pos) = order.iter().position(|id| id == from_id) else {
        return order;
    };
    let moved = order.remove(pos);
    let clamped = target_idx.min(order.len());
    order.insert(clamped, moved);
    order
}

/// 切换工具显隐。
pub fn toggle_toolbar_hidden(current: &[String], tool_id: &str) -> Vec<String> {
    let mut hidden = normalize_toolbar_hidden(current);
    if !DEFAULT_TOOLBAR_ORDER.contains(&tool_id) {
        return hidden;
    }
    if let Some(pos) = hidden.iter().position(|id| id == tool_id) {
        hidden.remove(pos);
    } else {
        hidden.push(tool_id.to_string());
    }
    hidden
}

/// 从沙箱配置读取 `/capture/toolbarOrder` 与 `/capture/toolbarHidden`。
pub fn load_toolbar_custom_config() -> (Vec<String>, Vec<String>) {
    let cfg = load_sandbox_config();
    let capture = cfg.get("capture");
    let raw_order: Vec<String> = capture
        .and_then(|c| c.get("toolbarOrder"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let has_order = capture.and_then(|c| c.get("toolbarOrder")).is_some();
    let has_hidden = capture.and_then(|c| c.get("toolbarHidden")).is_some();
    let raw_hidden: Vec<String> = if !has_order && !has_hidden {
        hidden_ids_for_preset(CaptureToolbarPreset::Standard)
    } else {
        capture
            .and_then(|c| c.get("toolbarHidden"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    };
    (
        normalize_toolbar_order(&raw_order),
        normalize_toolbar_hidden(&raw_hidden),
    )
}

/// 将工具栏自定义排序与显隐同步写入沙箱配置并通知 P1 `capture.toolbarConfigChanged`。
pub fn save_toolbar_custom_config(order: &[String], hidden: &[String]) {
    let norm_order = normalize_toolbar_order(order);
    let norm_hidden = normalize_toolbar_hidden(hidden);
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg_path = app_dir.join("config").join("config.json");
    let mut cfg = load_sandbox_config();
    if let Some(obj) = cfg.as_object_mut() {
        let cap = obj
            .entry("capture")
            .or_insert_with(|| Value::Object(Default::default()));
        if let Some(cap_obj) = cap.as_object_mut() {
            cap_obj.insert("toolbarOrder".to_string(), json!(norm_order));
            cap_obj.insert("toolbarHidden".to_string(), json!(norm_hidden));
        }
        if let Some(parent) = cfg_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(bytes) = serde_json::to_vec_pretty(&cfg) {
            let _ = t3k_system::fs_atomic::atomic_write_bytes(&cfg_path, &bytes, false);
        }
    }
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "capture.toolbarConfigChanged",
            json!({
                "toolbarOrder": norm_order,
                "toolbarHidden": norm_hidden
            }),
        );
    }
}

pub fn toolbar_tool_group(id: &str) -> i32 {
    match id {
        "rect" | "ellipse" | "line" | "pen" | "arrow" | "text" | "number" | "magnifier"
        | "mosaic" | "spotlight" | "inpaint" | "eraser" => 0,
        "undo" | "redo" => 1,
        "ocr" | "translate" | "qrcode" | "pin" | "scroll" | "record" | "beauty" | "watermark"
        | "aspect_ratio" => 2,
        "copy" | "save" => 3,
        _ => -1,
    }
}

/// 3 组自定义面板分类卡片分组号（0=绘图标注, 1=强调与编辑, 2=识别与输出）。
pub fn customizer_card_group(id: &str) -> usize {
    match id {
        "rect" | "ellipse" | "line" | "pen" | "arrow" | "text" | "number" => 0,
        "magnifier" | "mosaic" | "spotlight" | "inpaint" | "eraser" | "undo" | "redo"
        | "beauty" | "watermark" => 1,
        _ => 2,
    }
}

pub fn icon_for_tool_id(id: &str) -> VectorIconId {
    match id {
        "rect" => VectorIconId::ToolRectangle,
        "ellipse" => VectorIconId::ToolEllipse,
        "line" => VectorIconId::ToolLine,
        "pen" => VectorIconId::ToolPen,
        "arrow" => VectorIconId::ToolArrow,
        "text" => VectorIconId::ToolText,
        "number" => VectorIconId::ToolNumber,
        "magnifier" => VectorIconId::ToolMagnifier,
        "mosaic" => VectorIconId::ToolMosaic,
        "spotlight" => VectorIconId::ToolSpotlight,
        "inpaint" => VectorIconId::ToolInpaint,
        "eraser" => VectorIconId::ToolEraser,
        "undo" => VectorIconId::ActionUndo,
        "redo" => VectorIconId::ActionRedo,
        "ocr" => VectorIconId::ActionExtractText,
        "translate" => VectorIconId::ActionTranslate,
        "qrcode" => VectorIconId::PropQrCode,
        "pin" => VectorIconId::ActionPin,
        "scroll" => VectorIconId::ActionScrollCapture,
        "collage" => VectorIconId::ActionArrangeGrid,
        "record" => VectorIconId::ActionRecordVideo,
        "beauty" => VectorIconId::ToolBeautyShell,
        "watermark" => VectorIconId::ToolWatermark,
        "aspect_ratio" => VectorIconId::PropAspectRatio,
        "copy" => VectorIconId::ActionCopy,
        "save" => VectorIconId::ActionQuickSave,
        _ => VectorIconId::ActionCustomizeToolbar,
    }
}

pub fn localized_label_for_tool_id(id: &str) -> String {
    let i18n = OverlayI18n::global();
    match id {
        "rect" => i18n.tr("矩形框", "Rectangle"),
        "ellipse" => i18n.tr("椭圆", "Ellipse"),
        "line" => i18n.tr("直线", "Line"),
        "pen" => i18n.tr("画笔", "Pen"),
        "arrow" => i18n.tr("箭头", "Arrow"),
        "text" => i18n.tr("文字", "Text"),
        "number" => i18n.tr("序号", "Number"),
        "magnifier" => i18n.tr("放大镜", "Magnifier"),
        "mosaic" => i18n.tr("马赛克", "Mosaic"),
        "spotlight" => i18n.tr("聚光灯", "Spotlight"),
        "inpaint" => i18n.tr("智能消除", "Inpaint"),
        "eraser" => i18n.tr("橡皮擦", "Eraser"),
        "undo" => i18n.tr("撤销", "Undo"),
        "redo" => i18n.tr("重做", "Redo"),
        "ocr" => i18n.tr("提取文本", "OCR"),
        "translate" => i18n.tr("原位翻译", "Translate"),
        "qrcode" => i18n.tr("二维码", "QR Code"),
        "pin" => i18n.tr("贴图", "Pin"),
        "scroll" => i18n.tr("长截图", "Scroll"),
        "collage" => i18n.tr("多区拼图", "Collage"),
        "record" => i18n.tr("录屏", "Record"),
        "beauty" => i18n.tr("美化外壳", "Beautify"),
        "watermark" => i18n.tr("截图水印", "Watermark"),
        "aspect_ratio" => i18n.tr("选区比例", "Aspect Ratio"),
        "copy" => i18n.tr("复制", "Copy"),
        "save" => i18n.tr("保存", "Save"),
        _ => i18n.tr("更多工具", "More Tools"),
    }
}

pub fn tooltip_with_shortcut_for_tool_id(id: &str) -> String {
    let i18n = OverlayI18n::global();
    let base = localized_label_for_tool_id(id);
    match id {
        "rect" => format!("{base} (1)"),
        "ellipse" => format!("{base} (2)"),
        "line" => format!("{base} (3)"),
        "arrow" => format!("{base} (4)"),
        "pen" => format!("{base} (5)"),
        "text" => format!("{base} (6)"),
        "number" => format!("{base} (7)"),
        "mosaic" => format!("{base} (8)"),
        "magnifier" => format!("{base} (9)"),
        "spotlight" => format!("{base} (0)"),
        "undo" => format!("{base} (Ctrl+Z)"),
        "redo" => format!("{base} (Ctrl+Y)"),
        "ocr" => format!("{base} (O)"),
        "translate" => format!("{base} (T)"),
        "qrcode" => format!("{base} (Q)"),
        "pin" => format!("{base} (P)"),
        "scroll" => format!("{base} (L)"),
        "beauty" => format!("{base} (B)"),
        "copy" => format!("{base} (Ctrl+C)"),
        "save" => i18n.tr(
            "另存为 · 右键快速保存 (Ctrl+S)",
            "Save As · Right-click to quick save (Ctrl+S)",
        ),
        _ => base,
    }
}

#[inline]
fn pri_btn(
    custom_id: &'static str,
    command: ToolbarCommand,
    icon: Option<VectorIconId>,
    label: impl Into<String>,
    tooltip: impl Into<String>,
) -> ToolbarButtonItem {
    ToolbarButtonItem {
        custom_id,
        command,
        icon,
        label: label.into(),
        tooltip: tooltip.into(),
        swatch_color: None,
        is_palette_indicator: false,
        swatch_disabled: false,
        in_segmented_group: false,
        rect: RectF::default(),
        is_active: false,
        is_confirm: false,
        is_danger: false,
        is_disabled: false,
        is_secondary: false,
        separator_before: false,
    }
}

/// 将可定制按钮 ID 解析为对应 `ToolbarCommand`（供「更多工具」面板直接点击执行）。
pub fn command_for_tool_id(id: &str, prefs: &MarkupPreferences) -> Option<ToolbarCommand> {
    Some(match id {
        "rect" => ToolbarCommand::SelectTool(MarkupTool::Rectangle),
        "ellipse" => ToolbarCommand::SelectTool(MarkupTool::Ellipse),
        "line" => ToolbarCommand::SelectTool(MarkupTool::Line),
        "pen" => ToolbarCommand::SelectTool(prefs.last_pen_slot_tool),
        "arrow" => ToolbarCommand::SelectTool(MarkupTool::Arrow),
        "text" => ToolbarCommand::SelectTool(MarkupTool::Text),
        "number" => ToolbarCommand::SelectTool(MarkupTool::Number),
        "magnifier" => ToolbarCommand::SelectTool(MarkupTool::Magnifier),
        "mosaic" => ToolbarCommand::SelectTool(if prefs.current_mosaic_type == 1 {
            MarkupTool::Blur
        } else {
            MarkupTool::Mosaic
        }),
        "spotlight" => ToolbarCommand::SelectTool(MarkupTool::Spotlight),
        "inpaint" => ToolbarCommand::SelectTool(MarkupTool::Inpaint),
        "eraser" => ToolbarCommand::SelectTool(MarkupTool::Eraser),
        "undo" => ToolbarCommand::Undo,
        "redo" => ToolbarCommand::Redo,
        "ocr" => ToolbarCommand::ExtractText,
        "translate" => ToolbarCommand::Translate,
        "qrcode" => ToolbarCommand::ScanQrCode,
        "pin" => ToolbarCommand::PinWindow,
        "scroll" => ToolbarCommand::ScrollCapture,
        "collage" => ToolbarCommand::StartCollage,
        "record" => ToolbarCommand::StartRecord,
        "beauty" => ToolbarCommand::ToggleBeautyShell,
        "watermark" => ToolbarCommand::ToggleCaptureWatermark,
        "aspect_ratio" => ToolbarCommand::ToggleAspectRatioPopup,
        "copy" => ToolbarCommand::Copy,
        "save" => ToolbarCommand::QuickSave,
        _ => return None,
    })
}

fn build_primary_specs(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    extra_ctx: &ToolbarExtraContext<'_>,
) -> Vec<ToolbarButtonItem> {
    let i18n = OverlayI18n::global();
    if input.mode == OverlayModeKind::RecordRegion {
        let fmt_label = match input.record_format_idx {
            1 => "HEVC",
            2 => "WebM",
            3 => "GIF",
            _ => "MP4",
        };
        let scope_label = match record_extras.scope_idx % 3 {
            1 => i18n.tr("窗口", "Window"),
            2 => i18n.tr("全屏", "Screen"),
            _ => i18n.tr("区域", "Region"),
        };
        let is_gif = input.record_format_idx == 3;
        let auto_zoom_on = input.record_studio_mode && record_extras.zoom_effect_mode != 0;
        let click_label = if !input.record_studio_mode {
            i18n.tr("原样直出", "Raw")
        } else if auto_zoom_on && record_extras.show_click_effects {
            i18n.tr("波纹+运镜", "Ripple+Zoom")
        } else if auto_zoom_on {
            i18n.tr("自动运镜", "Auto Zoom")
        } else if record_extras.show_click_effects {
            i18n.tr("点击波纹", "Ripple")
        } else {
            i18n.tr("演播室", "Studio")
        };
        let mic_src_hint = if extra_ctx.record_mic_label.is_empty() {
            i18n.tr("选择麦克风来源 (系统默认)", "Select Mic Source (System Default)")
        } else {
            format!("{} ({})", i18n.tr("选择麦克风来源", "Select Mic Source"), extra_ctx.record_mic_label)
        };

        let mut btns = vec![
            pri_btn(
                "rec_scope",
                ToolbarCommand::OpenDropdown(DropdownType::RecordScopePicker),
                Some(VectorIconId::PropAspectRatio),
                scope_label,
                i18n.tr("切换录制范围 (区域 / 独立窗口 / 全屏)", "Capture Scope (Region / Window / Screen)"),
            ),
            pri_btn(
                "rec_fmt",
                ToolbarCommand::OpenDropdown(DropdownType::RecordFormat),
                None,
                fmt_label,
                i18n.tr("录制格式 (MP4 / HEVC / WebM / GIF)", "Recording Format"),
            ),
            pri_btn(
                "rec_fps",
                ToolbarCommand::OpenDropdown(DropdownType::RecordFps),
                None,
                format!("{} fps", input.record_fps.max(15)),
                i18n.tr("录制帧率", "Frame Rate"),
            ),
            pri_btn(
                "rec_quality",
                ToolbarCommand::OpenDropdown(DropdownType::RecordQuality),
                None,
                format!("{}M", input.record_bitrate_mbps.max(4)),
                i18n.tr("录制画质与码率", "Video Quality & Bitrate"),
            ),
        ];

        let mut studio = pri_btn(
            "rec_studio",
            ToolbarCommand::RecordToggleStudio,
            Some(VectorIconId::ToolBeautyShell),
            "",
            if is_gif {
                i18n.tr("GIF 格式直接保存，不进入演播室", "GIF saves directly without Studio")
            } else {
                i18n.tr("演播室精修模式", "Studio Editor Mode")
            },
        );
        studio.is_active = input.record_studio_mode && !is_gif;
        studio.is_disabled = is_gif;
        studio.separator_before = true;
        btns.push(studio);

        let mut fx = pri_btn(
            "rec_click_effect",
            ToolbarCommand::OpenDropdown(DropdownType::RecordClickEffect),
            None,
            click_label,
            i18n.tr("鼠标自动运镜与点击波纹", "Auto Zoom & Click Ripple"),
        );
        fx.is_active =
            input.record_studio_mode && (record_extras.show_click_effects || auto_zoom_on) && !is_gif;
        fx.is_disabled = is_gif;
        btns.push(fx);

        let mut kc = pri_btn(
            "rec_keycast",
            ToolbarCommand::RecordToggleKeycast,
            Some(VectorIconId::ActionKeycast),
            "",
            i18n.tr("按键回显 (Keycast)", "Keycast Overlay"),
        );
        kc.is_active = record_extras.include_keycast;
        btns.push(kc);

        let mut sys = pri_btn(
            "rec_sys",
            ToolbarCommand::RecordToggleSys,
            Some(if input.record_sys && !is_gif {
                VectorIconId::ActionSpeaker
            } else {
                VectorIconId::ActionSpeakerMuted
            }),
            "",
            i18n.tr("系统声音", "System Audio"),
        );
        sys.is_active = input.record_sys && !is_gif;
        sys.is_disabled = is_gif;
        sys.separator_before = true;
        btns.push(sys);

        // 分体双舱麦克风：左舱开关 + 右舱下拉选设备
        let mut mic = pri_btn(
            "rec_mic",
            ToolbarCommand::RecordToggleMic,
            Some(if input.record_mic && !is_gif {
                VectorIconId::ActionMic
            } else {
                VectorIconId::ActionMicMuted
            }),
            "",
            i18n.tr("麦克风开关", "Toggle Microphone"),
        );
        mic.is_active = input.record_mic && !is_gif;
        mic.is_disabled = is_gif;
        btns.push(mic);

        let mut mic_src = pri_btn(
            "rec_mic_src",
            ToolbarCommand::OpenDropdown(DropdownType::RecordMicSource),
            None,
            "▾",
            mic_src_hint,
        );
        mic_src.is_disabled = is_gif;
        btns.push(mic_src);

        let mut more = pri_btn(
            "rec_more",
            ToolbarCommand::OpenDropdown(DropdownType::RecordMoreSettings),
            Some(VectorIconId::ActionSettings),
            "",
            i18n.tr("更多录屏选项 (自动运镜 / 倒计时 / 降噪)", "More Recording Options"),
        );
        more.separator_before = true;
        btns.push(more);

        let mut cancel = pri_btn(
            "cancel",
            ToolbarCommand::Cancel,
            Some(VectorIconId::ActionClose),
            "",
            i18n.tr("取消 (Esc)", "Cancel (Esc)"),
        );
        cancel.is_danger = true;
        cancel.separator_before = true;
        btns.push(cancel);

        let mut start = pri_btn(
            "rec_start",
            ToolbarCommand::RecordStartConfirm,
            Some(VectorIconId::ActionRecordStart),
            i18n.tr("录制", "Start"),
            i18n.tr("开始录制 (Enter)", "Start Recording (Enter)"),
        );
        start.is_confirm = true;
        btns.push(start);
        return btns;
    }

    let order = normalize_toolbar_order(input.toolbar_order);
    let hidden = normalize_toolbar_hidden(input.toolbar_hidden);
    let mut specs = Vec::with_capacity(order.len() + 3);
    let mut prev_group = -1i32;

    for id in &order {
        if hidden.iter().any(|h| h == id) {
            continue;
        }
        let grp = toolbar_tool_group(id);
        if grp < 0 {
            continue;
        }
        let sep_before = !specs.is_empty() && grp != prev_group;
        let (cmd, is_active, is_disabled) = match id.as_str() {
            "rect" => (
                ToolbarCommand::SelectTool(MarkupTool::Rectangle),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Rectangle | MarkupTool::RoundedRectangle)
                ),
                false,
            ),
            "ellipse" => (
                ToolbarCommand::SelectTool(MarkupTool::Ellipse),
                input.active_tool == Some(MarkupTool::Ellipse),
                false,
            ),
            "line" => (
                ToolbarCommand::SelectTool(MarkupTool::Line),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Line | MarkupTool::DashedLine)
                ),
                false,
            ),
            "pen" => (
                ToolbarCommand::SelectTool(input.prefs.last_pen_slot_tool),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Pen | MarkupTool::Highlight)
                ),
                false,
            ),
            "arrow" => (
                ToolbarCommand::SelectTool(MarkupTool::Arrow),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Arrow | MarkupTool::CurvedArrow)
                ),
                false,
            ),
            "text" => (
                ToolbarCommand::SelectTool(MarkupTool::Text),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Text | MarkupTool::CurvedText | MarkupTool::TextReplace)
                ),
                false,
            ),
            "number" => (
                ToolbarCommand::SelectTool(MarkupTool::Number),
                input.active_tool == Some(MarkupTool::Number),
                false,
            ),
            "magnifier" => (
                ToolbarCommand::SelectTool(MarkupTool::Magnifier),
                input.active_tool == Some(MarkupTool::Magnifier),
                false,
            ),
            "mosaic" => (
                ToolbarCommand::SelectTool(if input.prefs.current_mosaic_type == 1 {
                    MarkupTool::Blur
                } else {
                    MarkupTool::Mosaic
                }),
                matches!(
                    input.active_tool,
                    Some(MarkupTool::Mosaic | MarkupTool::Blur)
                ),
                false,
            ),
            "spotlight" => (
                ToolbarCommand::SelectTool(MarkupTool::Spotlight),
                input.active_tool == Some(MarkupTool::Spotlight),
                false,
            ),
            "inpaint" => (
                ToolbarCommand::SelectTool(MarkupTool::Inpaint),
                input.active_tool == Some(MarkupTool::Inpaint),
                false,
            ),
            "eraser" => (
                ToolbarCommand::SelectTool(MarkupTool::Eraser),
                input.active_tool == Some(MarkupTool::Eraser),
                false,
            ),
            "undo" => (ToolbarCommand::Undo, false, !input.can_undo),
            "redo" => (ToolbarCommand::Redo, false, !input.can_redo),
            "ocr" => (ToolbarCommand::ExtractText, false, false),
            "translate" => (ToolbarCommand::Translate, false, false),
            "qrcode" => (ToolbarCommand::ScanQrCode, false, false),
            "pin" => (ToolbarCommand::PinWindow, false, false),
            "scroll" => (ToolbarCommand::ScrollCapture, false, false),
            "record" => (ToolbarCommand::StartRecord, false, false),
            "beauty" => (ToolbarCommand::ToggleBeautyShell, input.beauty_enabled, false),
            "watermark" => (
                ToolbarCommand::ToggleCaptureWatermark,
                input.watermark_enabled,
                false,
            ),
            "aspect_ratio" => (
                ToolbarCommand::ToggleAspectRatioPopup,
                input.aspect_ratio != AspectRatioPreset::Free,
                false,
            ),
            "copy" => (ToolbarCommand::Copy, false, false),
            "save" => (ToolbarCommand::SaveAs, false, false),
            _ => continue,
        };

        let static_id: &'static str = DEFAULT_TOOLBAR_ORDER
            .iter()
            .copied()
            .find(|&k| k == id)
            .unwrap_or("rect");
        let mut b = pri_btn(
            static_id,
            cmd,
            Some(icon_for_tool_id(id)),
            "",
            tooltip_with_shortcut_for_tool_id(id),
        );
        b.is_active = is_active;
        b.is_disabled = is_disabled;
        b.separator_before = sep_before;
        specs.push(b);
        prev_group = grp;
    }

    let tail_sep = !specs.is_empty() && prev_group != 3;
    let mut more_btn = pri_btn(
        "customizer",
        ToolbarCommand::ToggleToolbarCustomizer,
        Some(VectorIconId::ActionCustomizeToolbar),
        "",
        i18n.tr("更多工具与自定义工具栏", "More Tools & Customize Toolbar"),
    );
    more_btn.is_active = input.is_customizer_open;
    more_btn.separator_before = tail_sep;
    specs.push(more_btn);

    let mut cancel_btn = pri_btn(
        "cancel",
        ToolbarCommand::Cancel,
        Some(VectorIconId::ActionClose),
        "",
        i18n.tr("取消 (Esc)", "Cancel (Esc)"),
    );
    cancel_btn.is_danger = true;
    specs.push(cancel_btn);

    let mut confirm_btn = pri_btn(
        "confirm",
        ToolbarCommand::Confirm,
        Some(VectorIconId::ActionCheck),
        "",
        i18n.tr("完成并复制 (Enter)", "Done & Copy (Enter)"),
    );
    confirm_btn.is_confirm = true;
    specs.push(confirm_btn);
    specs
}

/// 1:1 构造选区外侧 4 颗自适应悬浮圆钮（对照 `main:CaptureToolbarLayout.cpp` L1665-1840）。
fn build_selection_side_buttons(
    input: &ToolbarLayoutInput<'_>,
    extra_ctx: &ToolbarExtraContext<'_>,
    primary_rect: RectF,
    secondary_rect: RectF,
    target_mon: MonitorWorkArea,
    scale: f32,
) -> (RectF, Vec<ToolbarButtonItem>, bool) {
    if input.mode == OverlayModeKind::RecordRegion || extra_ctx.is_modeless {
        return (RectF::default(), Vec::new(), false);
    }
    let i18n = OverlayI18n::global();
    let sel_f = input.selection.to_rect_f();
    if sel_f.width() < 24.0 || sel_f.height() < 24.0 {
        return (RectF::default(), Vec::new(), false);
    }

    let eff_radius = if input.beauty_enabled {
        extra_ctx
            .beauty_options
            .map(|b| b.corner_radius)
            .unwrap_or(16.0)
    } else {
        extra_ctx.selection_corner_radius
    };

    let mut btns = vec![
        {
            let mut b = pri_btn(
                "side_corner_radius",
                ToolbarCommand::SideToggleCornerRadius,
                Some(VectorIconId::PropCornerRadius),
                "",
                i18n.tr("选区圆角 (悬停或滚轮调节)", "Selection Corner Radius (Hover / Scroll)"),
            );
            b.is_active = eff_radius > 0.5;
            b
        },
        {
            let mut b = pri_btn(
                "side_aspect_ratio",
                ToolbarCommand::SideCycleAspectRatio,
                Some(VectorIconId::PropAspectRatio),
                "",
                i18n.tr("选区宽高比预设", "Selection Aspect Ratio"),
            );
            b.is_active = input.aspect_ratio != AspectRatioPreset::Free;
            b
        },
        {
            let mut b = pri_btn(
                "side_invert_sel",
                ToolbarCommand::SideInvertSelection,
                Some(VectorIconId::ActionInvertSelection),
                "",
                if extra_ctx.has_saved_invert {
                    i18n.tr("还原先前选区", "Restore Previous Selection")
                } else {
                    i18n.tr("全屏选中", "Select Full Screen")
                },
            );
            b.is_active = extra_ctx.has_saved_invert;
            b
        },
        pri_btn(
            "side_reset_sel",
            ToolbarCommand::SideResetSelection,
            Some(VectorIconId::ActionResetSelection),
            "",
            i18n.tr("重置选区直角与自由比例", "Reset Radius & Free Aspect Ratio"),
        ),
    ];

    let btn_sz = 28.0 * scale;
    let gap = 4.0 * scale;
    let pad = 3.5 * scale;
    let count = btns.len() as f32;
    let bar_long = count * btn_sz + (count - 1.0) * gap;
    let bar_short = btn_sz;
    let side_gap = 10.0 * scale;
    let edge_margin = 8.0 * scale;

    let overlaps_bars = |rc: RectF| -> bool {
        let inflate = |r: RectF| -> RectF {
            RectF::new(
                r.left - 4.0 * scale,
                r.top - 4.0 * scale,
                r.right + 4.0 * scale,
                r.bottom + 4.0 * scale,
            )
        };
        let hit = |a: RectF, b: RectF| -> bool {
            b.is_valid() && a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
        };
        hit(inflate(rc), primary_rect) || hit(inflate(rc), secondary_rect)
    };

    let fits_vp = |rc: RectF| -> bool {
        rc.left >= target_mon.bounds.left + edge_margin
            && rc.right <= target_mon.bounds.right - edge_margin
            && rc.top >= target_mon.bounds.top + edge_margin
            && rc.bottom <= target_mon.bounds.bottom - edge_margin
    };

    // 四级零重叠策略：1) 选区右侧竖排 -> 2) 选区左侧竖排 -> 3) 选区顶部/底部水平排 -> 4) 选区内右上竖排
    let vy = ((sel_f.top + sel_f.bottom - bar_long) * 0.5).clamp(
        target_mon.bounds.top + edge_margin,
        (target_mon.bounds.bottom - edge_margin - bar_long).max(target_mon.bounds.top + edge_margin),
    );
    let cand_right = RectF::from_xywh(sel_f.right + side_gap, vy, bar_short, bar_long);
    let cand_left = RectF::from_xywh(sel_f.left - side_gap - bar_short, vy, bar_short, bar_long);
    let hx = (sel_f.right - bar_long).clamp(
        target_mon.bounds.left + edge_margin,
        (target_mon.bounds.right - edge_margin - bar_long).max(target_mon.bounds.left + edge_margin),
    );
    let cand_top_h = RectF::from_xywh(hx, sel_f.top - side_gap - bar_short, bar_long, bar_short);
    let cand_inner = RectF::from_xywh(
        (sel_f.right - bar_short - 8.0 * scale).max(target_mon.bounds.left + edge_margin),
        (sel_f.top + 8.0 * scale).clamp(
            target_mon.bounds.top + edge_margin,
            (target_mon.bounds.bottom - edge_margin - bar_long)
                .max(target_mon.bounds.top + edge_margin),
        ),
        bar_short,
        bar_long,
    );

    let (bar_rc, horizontal) = if fits_vp(cand_right) && !overlaps_bars(cand_right) {
        (cand_right, false)
    } else if fits_vp(cand_left) && !overlaps_bars(cand_left) {
        (cand_left, false)
    } else if fits_vp(cand_top_h) && !overlaps_bars(cand_top_h) {
        (cand_top_h, true)
    } else {
        (cand_inner, false)
    };

    for (i, b) in btns.iter_mut().enumerate() {
        let off = (i as f32) * (btn_sz + gap);
        b.rect = if horizontal {
            RectF::from_xywh(bar_rc.left + off, bar_rc.top, btn_sz, btn_sz)
        } else {
            RectF::from_xywh(bar_rc.left, bar_rc.top + off, btn_sz, btn_sz)
        };
    }

    let panel_rc = RectF::new(
        bar_rc.left - pad,
        bar_rc.top - pad,
        bar_rc.right + pad,
        bar_rc.bottom + pad,
    );
    (panel_rc, btns, horizontal)
}

/// 计算双行微晶工具栏精确排版（兼容旧签名）。
pub fn solve_toolbar_layout(input: &ToolbarLayoutInput<'_>) -> CaptureToolbarLayoutResult {
    solve_toolbar_layout_full(
        input,
        RecordToolbarExtras::default(),
        None,
        &ToolbarExtraContext::default(),
    )
}

/// 携带录屏作用域索引与原位译文三态模式的工具栏布局求解器（兼容旧签名）。
pub fn solve_toolbar_layout_with_session(
    input: &ToolbarLayoutInput<'_>,
    record_scope_idx: usize,
    translate_mode: Option<InPlaceTranslateMode>,
) -> CaptureToolbarLayoutResult {
    solve_toolbar_layout_full(
        input,
        RecordToolbarExtras {
            scope_idx: record_scope_idx,
            ..Default::default()
        },
        translate_mode,
        &ToolbarExtraContext::default(),
    )
}

/// 携带完整录屏会话特效/Keycast 状态与原位译文三态模式的工具栏布局求解器（兼容旧签名）。
pub fn solve_toolbar_layout_with_record_extras(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
) -> CaptureToolbarLayoutResult {
    solve_toolbar_layout_full(
        input,
        record_extras,
        translate_mode,
        &ToolbarExtraContext::default(),
    )
}

/// 完整 1:1 工具栏布局求解器（恒定双层预留防抖锁定 + 左对齐 + 侧边 4 颗圆钮）。
pub fn solve_toolbar_layout_full(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
    extra_ctx: &ToolbarExtraContext<'_>,
) -> CaptureToolbarLayoutResult {
    let default_beauty = BeautyShellOptions {
        enabled: input.beauty_enabled,
        minimal_frame_show_shadow: record_extras.beauty_shadow,
        ..Default::default()
    };
    let beauty_opts = extra_ctx.beauty_options.unwrap_or(&default_beauty);
    let mut primary = build_primary_specs(input, record_extras, extra_ctx);
    let mut secondary = build_secondary_specs(input, record_extras, translate_mode, beauty_opts);
    if primary.is_empty() {
        return CaptureToolbarLayoutResult::default();
    }

    let sel_f = input.selection.to_rect_f();
    let target_mon = HudAvoidanceEngine::select_monitor_for_anchor(sel_f, input.monitors)
        .unwrap_or_else(|| MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.0));
    let scale = target_mon.dpi_scale.clamp(0.85, 6.0);
    let is_rtl = OverlayI18n::global().is_rtl();

    let pad_x = 8.5 * scale;
    let pad_y = 5.0 * scale;
    let grip_w = 14.0 * scale;
    let btn_gap = 2.5 * scale;
    let sep_gap = 8.0 * scale;
    let primary_h = 42.0 * scale;
    let secondary_h = 36.0 * scale;
    let bar_gap = 6.0 * scale;
    let sel_gap = 10.0 * scale;
    let margin = 8.0 * scale;
    let reserved_two_tier_h = primary_h + bar_gap + secondary_h;

    let calc_row_width = |items: &[ToolbarButtonItem], with_grip: bool| -> f32 {
        let mut w = pad_x * 2.0 + if with_grip { grip_w + 4.0 * scale } else { 0.0 };
        for (idx, it) in items.iter().enumerate() {
            if idx > 0 {
                w += if it.separator_before { sep_gap } else { btn_gap };
            }
            w += measure_button_width(it, scale);
        }
        w
    };

    let primary_w = calc_row_width(&primary, true);
    let max_mon_w = (target_mon.bounds.width() - margin * 2.0).max(240.0);
    let clamped_primary_w = primary_w.min(max_mon_w);

    // 1:1 对照 main:CaptureToolbarLayout.cpp:1460-1549：
    // 恒定按双层高度预留一次锁定主栏位置（左对齐 selection.left），开关二级栏时主栏 0px 位移！
    let (primary_rect, secondary_below, resolved_anchor) = if input.has_custom_origin {
        let raw = RectF::from_xywh(
            input.custom_origin.x,
            input.custom_origin.y,
            clamped_primary_w,
            primary_h,
        );
        let clamped = HudAvoidanceEngine::clamp_to_bounds(raw, target_mon.bounds, margin);
        let below_fits =
            clamped.bottom + bar_gap + secondary_h <= target_mon.bounds.bottom - margin;
        (clamped, below_fits, None)
    } else if let Some((lx, ly, locked_below)) = extra_ctx.locked_anchor {
        let raw = RectF::from_xywh(lx, ly, clamped_primary_w, primary_h);
        let clamped = HudAvoidanceEngine::clamp_to_bounds(raw, target_mon.bounds, margin);
        (clamped, locked_below, Some((clamped.left, clamped.top, locked_below)))
    } else {
        let min_x = target_mon.bounds.left + margin;
        let max_x = (target_mon.bounds.right - margin - clamped_primary_w).max(min_x);
        let anchor_x = if is_rtl {
            (sel_f.right - clamped_primary_w).clamp(min_x, max_x)
        } else {
            sel_f.left.clamp(min_x, max_x)
        };
        let space_below = target_mon.bounds.bottom - margin - (sel_f.bottom + sel_gap);
        let space_above = (sel_f.top - sel_gap) - (target_mon.bounds.top + margin);

        let (anchor_y, sec_below) = if space_below >= reserved_two_tier_h {
            // 优先选区底外，副栏向下生长
            (sel_f.bottom + sel_gap, true)
        } else if space_above >= reserved_two_tier_h {
            // 其次选区顶外，副栏向上生长
            (sel_f.top - sel_gap - primary_h, false)
        } else if space_below >= primary_h {
            // 底外仅够主栏 -> 副栏向上生长或向下贴边
            (sel_f.bottom + sel_gap, false)
        } else if space_above >= primary_h {
            (sel_f.top - sel_gap - primary_h, false)
        } else {
            // 选区内底部安全兜底（副栏向上生长）
            let inner_y = (sel_f.bottom - primary_h - 10.0 * scale).clamp(
                target_mon.bounds.top + margin,
                (target_mon.bounds.bottom - margin - primary_h)
                    .max(target_mon.bounds.top + margin),
            );
            (inner_y, false)
        };
        let rc = RectF::from_xywh(anchor_x, anchor_y, clamped_primary_w, primary_h);
        (rc, sec_below, Some((rc.left, rc.top, sec_below)))
    };

    let grip_rect = if is_rtl {
        RectF::new(
            primary_rect.right - pad_x - grip_w,
            primary_rect.top + pad_y,
            primary_rect.right - pad_x,
            primary_rect.bottom - pad_y,
        )
    } else {
        RectF::new(
            primary_rect.left + pad_x,
            primary_rect.top + pad_y,
            primary_rect.left + pad_x + grip_w,
            primary_rect.bottom - pad_y,
        )
    };

    let layout_row = |items: &mut [ToolbarButtonItem], row_rect: RectF, with_grip: bool| {
        if is_rtl {
            let mut x = row_rect.right - pad_x - if with_grip { grip_w + 4.0 * scale } else { 0.0 };
            for (idx, it) in items.iter_mut().enumerate() {
                if idx > 0 {
                    x -= if it.separator_before { sep_gap } else { btn_gap };
                }
                let bw = measure_button_width(it, scale);
                it.rect = RectF::new(
                    (x - bw).max(row_rect.left + pad_x),
                    row_rect.top + pad_y,
                    x,
                    row_rect.bottom - pad_y,
                );
                x -= bw;
            }
        } else {
            let mut x = row_rect.left + pad_x + if with_grip { grip_w + 4.0 * scale } else { 0.0 };
            for (idx, it) in items.iter_mut().enumerate() {
                if idx > 0 {
                    x += if it.separator_before { sep_gap } else { btn_gap };
                }
                let bw = measure_button_width(it, scale);
                it.rect = RectF::new(
                    x,
                    row_rect.top + pad_y,
                    (x + bw).min(row_rect.right - pad_x),
                    row_rect.bottom - pad_y,
                );
                x += bw;
            }
        }
    };

    layout_row(&mut primary, primary_rect, true);

    let secondary_rect = if secondary.is_empty() {
        RectF::default()
    } else {
        let sec_w = calc_row_width(&secondary, false).min(max_mon_w);
        let below_y = primary_rect.bottom + bar_gap;
        let above_y = primary_rect.top - bar_gap - secondary_h;
        let sy = if secondary_below {
            if below_y + secondary_h <= target_mon.bounds.bottom - margin {
                below_y
            } else {
                above_y.max(target_mon.bounds.top + margin)
            }
        } else if above_y >= target_mon.bounds.top + margin {
            above_y
        } else {
            below_y.min((target_mon.bounds.bottom - margin - secondary_h).max(target_mon.bounds.top + margin))
        };
        let sx = if is_rtl {
            primary_rect.right - sec_w
        } else {
            primary_rect.left
        };
        let raw_sec = RectF::from_xywh(sx, sy, sec_w, secondary_h);
        let clamped_sec = HudAvoidanceEngine::clamp_to_bounds(raw_sec, target_mon.bounds, margin);
        layout_row(&mut secondary, clamped_sec, false);
        clamped_sec
    };

    let (side_bar_rect, side_buttons, side_bar_horizontal) = build_selection_side_buttons(
        input,
        extra_ctx,
        primary_rect,
        secondary_rect,
        target_mon,
        scale,
    );

    CaptureToolbarLayoutResult {
        primary_rect,
        secondary_rect,
        grip_rect,
        primary_buttons: primary,
        secondary_buttons: secondary,
        side_bar_rect,
        side_buttons,
        side_bar_horizontal,
        resolved_anchor,
        ui_scale: scale,
    }
}

fn measure_button_width(btn: &ToolbarButtonItem, scale: f32) -> f32 {
    if btn.custom_id == "rec_mic_src" {
        return 20.0 * scale;
    }
    let has_chevron = button_has_dropdown_indicator(&btn.command);
    if !btn.label.is_empty() {
        let wide_chars = btn
            .label
            .chars()
            .map(|c| if c.is_ascii() { 7.8 } else { 13.0 })
            .sum::<f32>();
        let icon_extra = if btn.icon.is_some() { 20.0 } else { 0.0 };
        let chev_extra = if has_chevron { 10.0 } else { 0.0 };
        return ((wide_chars + 16.0 + icon_extra + chev_extra).max(38.0)) * scale;
    }
    if btn.icon.is_none() && (btn.swatch_color.is_some() || btn.is_palette_indicator) {
        return 24.0 * scale;
    }
    if btn.is_confirm {
        return 38.0 * scale;
    }
    if has_chevron {
        return 36.0 * scale;
    }
    32.0 * scale
}

/// 计算工具栏悬停 Tooltip 气泡矩形（1:1 复刻 `main:src/capture/CaptureToolbarLayout.cpp::calculateTooltipRect`）。
///
/// 统一处理：
/// 1. 选区侧边竖排圆钮：侧向水平弹出（彻底杜绝上下遮挡相邻侧边圆钮），空间不足自动翻转；
/// 2. 水平主/副双栏：定位宿主工具栏真实外缘并检测正上/正下紧邻栏，严格避免切入选区底边/内部或遮挡相邻栏；
/// 3. 多屏工作区钳制：在活动屏 `viewport_bounds` 内留出清晰安全边距。
#[allow(clippy::too_many_arguments)]
pub fn calculate_tooltip_rect(
    button_rect: RectF,
    tw: f32,
    th: f32,
    scale: f32,
    surface_size: (f32, f32),
    sel_rect: RectF,
    secondary_rect: RectF,
    primary_rect: RectF,
    is_vertical_side_bar: bool,
    viewport_bounds: Option<RectF>,
) -> RectF {
    let safe_scale = if scale > 0.0 { scale } else { 1.0 };
    let edge_pad = 4.0 * safe_scale;
    let gap = 6.0 * safe_scale;
    let sel_valid = sel_rect.right > sel_rect.left && sel_rect.bottom > sel_rect.top;
    let use_vp = viewport_bounds.is_some_and(|vp| {
        vp.right > vp.left + 32.0 && vp.bottom > vp.top + 32.0
    });
    let (vp_left, vp_top, vp_right, vp_bottom) = if use_vp
        && let Some(vp) = viewport_bounds
    {
        (vp.left, vp.top, vp.right, vp.bottom)
    } else {
        (0.0, 0.0, surface_size.0, surface_size.1)
    };

    // 1. 选区侧边竖排圆钮专属侧向水平弹出（彻底杜绝上下遮挡相邻侧边圆钮）
    if is_vertical_side_bar {
        let bcy = (button_rect.top + button_rect.bottom) * 0.5;
        let min_ty = vp_top + edge_pad;
        let max_ty = min_ty.max(vp_bottom - th - edge_pad);
        let ty = (bcy - th * 0.5).clamp(min_ty, max_ty);
        let side_gap = 8.0 * safe_scale;

        let prefer_right = !sel_valid || button_rect.left >= sel_rect.right - 2.0 * safe_scale;
        let mut tx = if prefer_right {
            button_rect.right + side_gap
        } else {
            button_rect.left - tw - side_gap
        };
        if prefer_right && tx + tw > vp_right - edge_pad {
            tx = button_rect.left - tw - side_gap;
        } else if !prefer_right && tx < vp_left + edge_pad {
            tx = button_rect.right + side_gap;
        }
        let min_tx = vp_left + edge_pad;
        let max_tx = min_tx.max(vp_right - tw - edge_pad);
        tx = tx.clamp(min_tx, max_tx);
        return RectF::new(tx, ty, tx + tw, ty + th);
    }

    // 2. 水平主/副工具栏跨栏双向防遮挡弹出（保留清晰呼吸间隙，优先不覆盖选区边线与内部边缘）
    let bcx = (button_rect.left + button_rect.right) * 0.5;
    let min_tx = vp_left + 8.0 * safe_scale;
    let max_tx = min_tx.max(vp_right - tw - 8.0 * safe_scale);
    let tx = (bcx - tw * 0.5).clamp(min_tx, max_tx);

    let has_primary = primary_rect.right > primary_rect.left && primary_rect.bottom > primary_rect.top;
    let has_secondary =
        secondary_rect.right > secondary_rect.left && secondary_rect.bottom > secondary_rect.top;

    let horiz_overlaps = |bar: RectF| -> bool {
        tx < bar.right + 4.0 * safe_scale && tx + tw > bar.left - 4.0 * safe_scale
    };
    let contains_button = |bar: RectF| -> bool {
        if bar.right <= bar.left || bar.bottom <= bar.top {
            return false;
        }
        let bcy = (button_rect.top + button_rect.bottom) * 0.5;
        bcx >= bar.left - 4.0 * safe_scale
            && bcx <= bar.right + 4.0 * safe_scale
            && bcy >= bar.top - 4.0 * safe_scale
            && bcy <= bar.bottom + 4.0 * safe_scale
    };

    // 定位按钮所属宿主工具栏的外框顶/底边，以面板真实外缘计呼吸间隙（避免贴死面板圆角边）
    let mut host_top = button_rect.top;
    let mut host_bottom = button_rect.bottom;
    let mut has_host_bar = false;
    if has_primary && contains_button(primary_rect) {
        host_top = host_top.min(primary_rect.top);
        host_bottom = host_bottom.max(primary_rect.bottom);
        has_host_bar = true;
    } else if has_secondary && contains_button(secondary_rect) {
        host_top = host_top.min(secondary_rect.top);
        host_bottom = host_bottom.max(secondary_rect.bottom);
        has_host_bar = true;
    }

    // 检查按钮正上方/正下方是否紧贴着另一条工具栏（主栏或二级属性栏）
    let mut bar_immediately_above = false;
    let mut bar_immediately_below = false;
    let mut combined_top = host_top;
    let mut combined_bottom = host_bottom;

    let mut inspect_bar = |bar: RectF| {
        if bar.right <= bar.left || bar.bottom <= bar.top {
            return;
        }
        combined_top = combined_top.min(bar.top);
        combined_bottom = combined_bottom.max(bar.bottom);
        if !horiz_overlaps(bar) {
            return;
        }
        // 若该 bar 位于当前按钮正上方紧邻区域（距离 <= 22*scale）
        if bar.bottom <= button_rect.top + 4.0 * safe_scale
            && button_rect.top - bar.bottom <= 22.0 * safe_scale
        {
            bar_immediately_above = true;
        }
        // 若该 bar 位于当前按钮正下方紧邻区域
        if bar.top >= button_rect.bottom - 4.0 * safe_scale
            && bar.top - button_rect.bottom <= 22.0 * safe_scale
        {
            bar_immediately_below = true;
        }
    };
    if has_primary {
        inspect_bar(primary_rect);
    }
    if has_secondary {
        inspect_bar(secondary_rect);
    }

    let outer_gap = if has_host_bar {
        7.0 * safe_scale
    } else {
        gap
    };
    let safe_edge_pad = if has_host_bar || has_primary || has_secondary {
        8.0 * safe_scale
    } else {
        edge_pad
    };
    let min_ty = vp_top + safe_edge_pad;
    let max_ty = min_ty.max(vp_bottom - th - safe_edge_pad);

    let upward_y = if bar_immediately_above {
        combined_top - th - outer_gap
    } else {
        host_top - th - outer_gap
    };
    let downward_y = if bar_immediately_below {
        combined_bottom + outer_gap
    } else {
        host_bottom + outer_gap
    };
    let upward_fits = upward_y >= min_ty;
    let downward_fits = downward_y + th <= vp_bottom - safe_edge_pad;

    let toolbar_below_selection = sel_valid && host_top >= sel_rect.bottom - 4.0 * safe_scale;
    let upward_invades_selection = sel_valid
        && upward_y < sel_rect.bottom + 2.0 * safe_scale
        && upward_y + th > sel_rect.top - 2.0 * safe_scale;

    let raw_ty = if bar_immediately_above && !bar_immediately_below {
        // 二级属性栏位于主工具栏正下方（或主栏在上方栏下方）-> 优先向下弹出，绝不遮挡上方工具栏
        if downward_fits {
            downward_y
        } else {
            upward_y
        }
    } else if toolbar_below_selection && (!has_secondary || upward_invades_selection) {
        // 主栏位于选区正下方：下方无二级栏，或向上弹出会切进选区底边/选区内部时，
        // 若下方（跨过二级栏后）留有充裕屏幕空间则优先朝外向下弹出，彻底不压选区边线与屏幕顶边
        if !downward_fits && upward_fits {
            upward_y
        } else {
            downward_y
        }
    } else if upward_fits {
        // 选区正上方工具栏、下方紧贴二级栏或常规场景 -> 优先朝外向上弹出，顶边不足再翻转跨栏向下
        upward_y
    } else {
        downward_y
    };

    let ty = raw_ty.clamp(min_ty, max_ty);
    RectF::new(tx, ty, tx + tw, ty + th)
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::vector_icons::VectorIconGeometryCache;

    #[test]
    fn standard_and_minimal_presets_match_main_exactly() {
        let std_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
        for expected in ["spotlight", "magnifier", "inpaint", "eraser", "qrcode", "beauty", "watermark"] {
            assert!(std_hidden.contains(&expected.to_string()), "missing {expected} in Standard hidden");
        }
        assert!(!std_hidden.contains(&"line".to_string()));
        assert!(!std_hidden.contains(&"aspect_ratio".to_string()));

        let min_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Minimal);
        assert!(min_hidden.contains(&"pen".to_string()));
        assert!(min_hidden.contains(&"number".to_string()));
        assert!(!min_hidden.contains(&"ellipse".to_string()));
    }

    #[test]
    fn primary_toolbar_anchor_does_not_jump_when_toggling_secondary_bar() {
        let prefs = MarkupPreferences::default();
        let monitors = [MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.0)];
        let sel = RectI::new(300, 200, 900, 600);
        let no_tool = solve_toolbar_layout_full(
            &ToolbarLayoutInput {
                selection: sel,
                mode: OverlayModeKind::Screenshot,
                lifecycle: OverlayLifecycleState::Selected,
                active_tool: None,
                prefs: &prefs,
                can_undo: false,
                can_redo: false,
                has_annotations: false,
                beauty_enabled: false,
                watermark_enabled: false,
                aspect_ratio: AspectRatioPreset::Free,
                toolbar_order: &[],
                toolbar_hidden: &[],
                has_custom_origin: false,
                custom_origin: PointF::default(),
                monitors: &monitors,
                is_customizer_open: false,
                record_format_idx: 0,
                record_fps: 30,
                record_bitrate_mbps: 8,
                record_studio_mode: false,
                record_mic: true,
                record_sys: true,
            },
            RecordToolbarExtras::default(),
            None,
            &ToolbarExtraContext::default(),
        );
        let with_tool = solve_toolbar_layout_full(
            &ToolbarLayoutInput {
                selection: sel,
                mode: OverlayModeKind::Screenshot,
                lifecycle: OverlayLifecycleState::Selected,
                active_tool: Some(MarkupTool::Rectangle),
                prefs: &prefs,
                can_undo: false,
                can_redo: false,
                has_annotations: false,
                beauty_enabled: false,
                watermark_enabled: false,
                aspect_ratio: AspectRatioPreset::Free,
                toolbar_order: &[],
                toolbar_hidden: &[],
                has_custom_origin: false,
                custom_origin: PointF::default(),
                monitors: &monitors,
                is_customizer_open: false,
                record_format_idx: 0,
                record_fps: 30,
                record_bitrate_mbps: 8,
                record_studio_mode: false,
                record_mic: true,
                record_sys: true,
            },
            RecordToolbarExtras::default(),
            None,
            &ToolbarExtraContext {
                locked_anchor: no_tool.resolved_anchor,
                ..Default::default()
            },
        );
        assert!((no_tool.primary_rect.left - with_tool.primary_rect.left).abs() < 0.01);
        assert!((no_tool.primary_rect.top - with_tool.primary_rect.top).abs() < 0.01);
        assert_eq!(no_tool.side_buttons.len(), 4);
        assert!(with_tool.secondary_rect.is_valid());
        assert!(
            with_tool
                .secondary_buttons
                .iter()
                .any(|b| b.command == ToolbarCommand::OpenStylePopover(StylePopoverType::ShapeBorder))
        );
        assert!(
            with_tool
                .secondary_buttons
                .iter()
                .any(|b| b.command == ToolbarCommand::OpenStylePopover(StylePopoverType::ShapeFill))
        );
    }

    #[test]
    fn optical_icon_size_and_magnifier_spotlight_secondary_bars_are_complete() {
        let prefs = MarkupPreferences::default();
        let monitors = [MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.25)];
        let mag_layout = solve_toolbar_layout(&ToolbarLayoutInput {
            selection: RectI::new(300, 200, 900, 600),
            mode: OverlayModeKind::Screenshot,
            lifecycle: OverlayLifecycleState::Selected,
            active_tool: Some(MarkupTool::Magnifier),
            prefs: &prefs,
            can_undo: true,
            can_redo: false,
            has_annotations: true,
            beauty_enabled: false,
            watermark_enabled: false,
            aspect_ratio: AspectRatioPreset::Free,
            toolbar_order: &[],
            toolbar_hidden: &[],
            has_custom_origin: false,
            custom_origin: PointF::default(),
            monitors: &monitors,
            is_customizer_open: false,
            record_format_idx: 0,
            record_fps: 30,
            record_bitrate_mbps: 8,
            record_studio_mode: false,
            record_mic: true,
            record_sys: true,
        });
        assert!(mag_layout.secondary_buttons.len() >= 10);
        for btn in &mag_layout.primary_buttons {
            if btn.icon.is_some() {
                let target = compute_toolbar_icon_target_rect(
                    btn.rect,
                    !btn.label.is_empty(),
                    button_has_dropdown_indicator(&btn.command),
                    mag_layout.ui_scale,
                );
                assert!(VectorIconGeometryCache::optical_icon_side(target) >= 16.0 * mag_layout.ui_scale);
            }
        }
    }

    #[test]
    fn calculate_tooltip_rect_avoids_selection_and_adjacent_bars() {
        let vp = RectF::new(0.0, 0.0, 1920.0, 1080.0);
        let sel = RectF::new(300.0, 200.0, 900.0, 600.0);
        let primary = RectF::new(300.0, 610.0, 860.0, 652.0);
        let secondary = RectF::new(300.0, 658.0, 720.0, 694.0);
        let pri_btn = RectF::new(340.0, 615.0, 372.0, 647.0);
        let sec_btn = RectF::new(340.0, 663.0, 372.0, 689.0);

        // 1. 主栏位于选区正下方且有二级栏：向上弹出会切入选区底边 -> 跨过二级栏向下弹出
        let tip_pri = calculate_tooltip_rect(
            pri_btn,
            120.0,
            26.0,
            1.0,
            (1920.0, 1080.0),
            sel,
            secondary,
            primary,
            false,
            Some(vp),
        );
        assert!(tip_pri.top >= secondary.bottom + 6.5, "primary tip should clear secondary bar");

        // 2. 二级栏位于主栏正下方 -> 优先向下弹出，绝不遮挡上方主栏
        let tip_sec = calculate_tooltip_rect(
            sec_btn,
            120.0,
            26.0,
            1.0,
            (1920.0, 1080.0),
            sel,
            secondary,
            primary,
            false,
            Some(vp),
        );
        assert!(tip_sec.top >= secondary.bottom + 6.5, "secondary tip should appear below secondary bar");

        // 3. 选区上方主栏 -> 优先朝外向上弹出，避免切入选区顶边
        let top_primary = RectF::new(300.0, 148.0, 860.0, 190.0);
        let top_btn = RectF::new(340.0, 153.0, 372.0, 185.0);
        let tip_top = calculate_tooltip_rect(
            top_btn,
            120.0,
            26.0,
            1.0,
            (1920.0, 1080.0),
            sel,
            RectF::default(),
            top_primary,
            false,
            Some(vp),
        );
        assert!(tip_top.bottom <= top_primary.top - 6.5, "top bar tip should open upward");

        // 4. 选区右侧竖排圆钮 -> 优先向右水平弹出；紧贴右屏边时自动向左翻转
        let side_btn = RectF::new(910.0, 320.0, 938.0, 348.0);
        let tip_side = calculate_tooltip_rect(
            side_btn,
            140.0,
            26.0,
            1.0,
            (1920.0, 1080.0),
            sel,
            RectF::default(),
            primary,
            true,
            Some(vp),
        );
        assert!(tip_side.left >= side_btn.right + 7.5);
        let edge_side_btn = RectF::new(1880.0, 320.0, 1908.0, 348.0);
        let tip_edge = calculate_tooltip_rect(
            edge_side_btn,
            140.0,
            26.0,
            1.0,
            (1920.0, 1080.0),
            sel,
            RectF::default(),
            primary,
            true,
            Some(vp),
        );
        assert!(tip_edge.right <= edge_side_btn.left - 7.5);
    }
}
