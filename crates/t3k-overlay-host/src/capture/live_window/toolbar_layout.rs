//! 双行微晶工具栏布局、智能避让、`Alt` 栏内直拖自定义与 config.json 持久化 (`toolbar_layout.rs`)。
//!
//! 1:1 对照 `CaptureToolbarLayout.cpp`、`CaptureToolbarConfig.h`、`CaptureRendererToolbar.cpp`
//! 与 `CaptureToolbarCustomizer.cpp`：
//! - 全量按钮 100% 采用 `VectorIconId` 矢量图标 + `OverlayI18n::global()` 16 语种标签与 Tooltip +
//!   5 档材质 / WCAG AAA / RTL 镜像；
//! - 主工具栏（Shapes/Arrow/Pen/Highlight/Mosaic/Blur/Eraser/Number/Text/Magnifier/Spotlight |
//!   Undo/Redo/Clear | Beauty/Watermark/OCR/Translate/QrCode/Pin/Scroll/Record/AspectRatio |
//!   Copy/Save/More/Close/Confirm）+ 随当前工具动态切换的二级属性栏；
//! - `HudAvoidanceEngine::solve_placement_multi_monitor` 智能避让（底部 -> 顶部 -> 内部底，多屏工作区安全钳制）；
//! - 支持按住 `Alt` 栏内直接拖拽重排或拖出隐藏，并同步写入 `/capture/toolbarOrder` & `/capture/toolbarHidden`。

use serde_json::{Value, json};
use t3k_capture_grab::{AspectRatioPreset, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{
    ArrowStyle, DropdownType, MarkupColor, MarkupPreferences, MarkupTool, SliderPopupType,
    StylePopoverType, TextColorTarget, TextMarkupMode,
};
use t3k_graphics::{
    HudAvoidanceEngine, HudPlacementConfig, MonitorWorkArea, PointF, RectF, VectorIconId,
};

use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::load_sandbox_config;
use crate::overlay_i18n::OverlayI18n;

use crate::capture::live_window::toolbar_render::button_has_dropdown_indicator;
#[cfg(test)]
use crate::capture::live_window::toolbar_render::compute_toolbar_icon_target_rect;
pub use crate::capture::live_window::toolbar_render::{
    draw_dual_toolbar_d2d, hit_test_toolbar_button,
};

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

/// 主/副工具栏原子按钮指令枚举。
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
    SelectMosaicType(i32),
    ToggleEffectFreehand(bool),
    SelectTextMarkupMode(TextMarkupMode),
    ToggleCurveMode,
    ToggleTextBold,
    ToggleTextItalic,
    ToggleTextUnderline,
    ToggleCurvedText,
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
    StartRecord,
    Copy,
    QuickSave,
    ToggleToolbarCustomizer,
    Cancel,
    Confirm,
    // 录屏选区模式专有控制
    RecordCycleScope,
    RecordCycleFormat,
    RecordCycleFps,
    RecordCycleQuality,
    RecordToggleStudio,
    RecordCycleClickEffect,
    RecordToggleKeycast,
    RecordToggleMic,
    RecordToggleSys,
    RecordStartConfirm,
}

/// 录屏选区工具栏与美化额外实时会话状态（兼容既有 `ToolbarLayoutInput` 签名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    pub rect: RectF,
    pub is_active: bool,
    pub is_confirm: bool,
    pub is_danger: bool,
    pub is_disabled: bool,
    pub is_secondary: bool,
    pub separator_before: bool,
}

/// 双行工具栏完整几何与交互快照（虚拟画布绝对坐标）。
#[derive(Debug, Clone, Default)]
pub struct CaptureToolbarLayoutResult {
    pub primary_rect: RectF,
    pub secondary_rect: RectF,
    pub grip_rect: RectF,
    pub primary_buttons: Vec<ToolbarButtonItem>,
    pub secondary_buttons: Vec<ToolbarButtonItem>,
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

/// 工具栏布局构建输入。
#[allow(dead_code)]
pub struct ToolbarLayoutInput<'a> {
    pub selection: t3k_graphics::RectI,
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

/// 按预设返回隐藏按钮列表。
pub fn hidden_ids_for_preset(preset: CaptureToolbarPreset) -> Vec<String> {
    match preset {
        CaptureToolbarPreset::Full => Vec::new(),
        CaptureToolbarPreset::Standard => vec![
            "line",
            "spotlight",
            "inpaint",
            "eraser",
            "qrcode",
            "watermark",
            "aspect_ratio",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
        CaptureToolbarPreset::Minimal => vec![
            "ellipse",
            "line",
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

/// 将工具栏自定义排序与显隐同步写入沙箱配置并通知 P1 `capture:toolbarConfigChanged`。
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
        "arrow" => i18n.tr("箭头标注", "Arrow Annotation"),
        "text" => i18n.tr("文字", "Text"),
        "number" => i18n.tr("序号", "Number"),
        "magnifier" => i18n.tr("局部放大镜", "Magnifier"),
        "mosaic" => i18n.tr("马赛克", "Mosaic"),
        "spotlight" => i18n.tr("聚光灯", "Spotlight"),
        "inpaint" => i18n.tr("智能消除", "Inpaint"),
        "eraser" => i18n.tr("橡皮擦", "Eraser"),
        "undo" => i18n.tr("撤销", "Undo"),
        "redo" => i18n.tr("重做", "Redo"),
        "ocr" => i18n.tr("提取文本", "Extract Text (OCR)"),
        "translate" => i18n.tr("原位翻译", "Translate"),
        "qrcode" => i18n.tr("二维码", "QR Code"),
        "pin" => i18n.tr("贴图", "Pin"),
        "scroll" => i18n.tr("长截图", "Scroll"),
        "record" => i18n.tr("区域录屏", "Record"),
        "beauty" => i18n.tr("美化外壳", "Beautify"),
        "watermark" => i18n.tr("截图水印", "Watermark"),
        "aspect_ratio" => i18n.tr("选区比例", "Aspect Ratio"),
        "copy" => i18n.tr("复制", "Copy"),
        "save" => i18n.tr("保存", "Save"),
        _ => i18n.tr("自定义工具栏", "Customize Toolbar"),
    }
}

fn build_primary_specs(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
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
            2 => i18n.tr("全屏录", "Screen"),
            _ => i18n.tr("区域", "Region"),
        };
        let is_gif = input.record_format_idx == 3;
        let auto_zoom_on = input.record_studio_mode && record_extras.zoom_effect_mode != 0;
        let click_label = if !input.record_studio_mode {
            i18n.tr("原样直出", "Raw Direct")
        } else if auto_zoom_on && record_extras.show_click_effects {
            i18n.tr("波纹+运镜", "Ripple+Zoom")
        } else if auto_zoom_on {
            i18n.tr("自动运镜", "Auto Zoom")
        } else if record_extras.show_click_effects {
            i18n.tr("点击波纹", "Click Ripple")
        } else {
            i18n.tr("演播室·无特效", "Studio · Raw")
        };
        return vec![
            ToolbarButtonItem {
                custom_id: "rec_scope",
                command: ToolbarCommand::RecordCycleScope,
                icon: Some(VectorIconId::PropAspectRatio),
                label: scope_label,
                tooltip: i18n.tr("区域录屏", "Record"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_fmt",
                command: ToolbarCommand::RecordCycleFormat,
                icon: None,
                label: fmt_label.to_string(),
                tooltip: i18n.tr("格式", "Format"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_fps",
                command: ToolbarCommand::RecordCycleFps,
                icon: None,
                label: format!("{} fps", input.record_fps.max(15)),
                tooltip: i18n.tr("帧率", "Frame Rate"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_quality",
                command: ToolbarCommand::RecordCycleQuality,
                icon: None,
                label: format!("{}M", input.record_bitrate_mbps.max(4)),
                tooltip: i18n.tr("高清", "High Quality"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_studio",
                command: ToolbarCommand::RecordToggleStudio,
                icon: Some(VectorIconId::ToolBeautyShell),
                label: String::new(),
                tooltip: i18n.tr("演播室模式", "Studio Mode"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: input.record_studio_mode && !is_gif,
                is_confirm: false,
                is_danger: false,
                is_disabled: is_gif,
                is_secondary: false,
                separator_before: true,
            },
            ToolbarButtonItem {
                custom_id: "rec_click_effect",
                command: ToolbarCommand::RecordCycleClickEffect,
                icon: None,
                label: click_label,
                tooltip: i18n.tr("鼠标自动运镜与点击波纹", "Auto Zoom & Click Ripple"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: input.record_studio_mode
                    && (record_extras.show_click_effects || auto_zoom_on)
                    && !is_gif,
                is_confirm: false,
                is_danger: false,
                is_disabled: is_gif,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_keycast",
                command: ToolbarCommand::RecordToggleKeycast,
                icon: Some(VectorIconId::ActionKeycast),
                label: String::new(),
                tooltip: i18n.tr("按键回显 (Keycast)", "Keycast Overlay"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: record_extras.include_keycast,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_mic",
                command: ToolbarCommand::RecordToggleMic,
                icon: Some(if input.record_mic && !is_gif {
                    VectorIconId::ActionMic
                } else {
                    VectorIconId::ActionMicMuted
                }),
                label: String::new(),
                tooltip: i18n.tr("麦克风", "Microphone"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: input.record_mic && !is_gif,
                is_confirm: false,
                is_danger: false,
                is_disabled: is_gif,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "rec_sys",
                command: ToolbarCommand::RecordToggleSys,
                icon: Some(if input.record_sys && !is_gif {
                    VectorIconId::ActionSpeaker
                } else {
                    VectorIconId::ActionSpeakerMuted
                }),
                label: String::new(),
                tooltip: i18n.tr("系统声音", "System Audio"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: input.record_sys && !is_gif,
                is_confirm: false,
                is_danger: false,
                is_disabled: is_gif,
                is_secondary: false,
                separator_before: false,
            },
            ToolbarButtonItem {
                custom_id: "cancel",
                command: ToolbarCommand::Cancel,
                icon: Some(VectorIconId::ActionClose),
                label: String::new(),
                tooltip: i18n.tr("取消", "Cancel"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: true,
                is_disabled: false,
                is_secondary: false,
                separator_before: true,
            },
            ToolbarButtonItem {
                custom_id: "rec_start",
                command: ToolbarCommand::RecordStartConfirm,
                icon: Some(VectorIconId::ActionRecordStart),
                label: i18n.tr("录制", "Start"),
                tooltip: i18n.tr("录制", "Start"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: true,
                is_danger: false,
                is_disabled: false,
                is_secondary: false,
                separator_before: false,
            },
        ];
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
                input.active_tool == Some(MarkupTool::Rectangle)
                    || input.active_tool == Some(MarkupTool::RoundedRectangle),
                false,
            ),
            "ellipse" => (
                ToolbarCommand::SelectTool(MarkupTool::Ellipse),
                input.active_tool == Some(MarkupTool::Ellipse),
                false,
            ),
            "line" => (
                ToolbarCommand::SelectTool(MarkupTool::Line),
                input.active_tool == Some(MarkupTool::Line)
                    || input.active_tool == Some(MarkupTool::DashedLine),
                false,
            ),
            "pen" => {
                let pen_tool = input.prefs.last_pen_slot_tool;
                (
                    ToolbarCommand::SelectTool(pen_tool),
                    matches!(
                        input.active_tool,
                        Some(MarkupTool::Pen | MarkupTool::Highlight)
                    ),
                    false,
                )
            }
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
            "mosaic" => {
                let privacy_tool = if input.prefs.current_mosaic_type == 1 {
                    MarkupTool::Blur
                } else {
                    MarkupTool::Mosaic
                };
                (
                    ToolbarCommand::SelectTool(privacy_tool),
                    matches!(
                        input.active_tool,
                        Some(MarkupTool::Mosaic | MarkupTool::Blur)
                    ),
                    false,
                )
            }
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
            "save" => (ToolbarCommand::QuickSave, false, false),
            _ => continue,
        };

        let static_id: &'static str = DEFAULT_TOOLBAR_ORDER
            .iter()
            .copied()
            .find(|&k| k == id)
            .unwrap_or("rect");
        specs.push(ToolbarButtonItem {
            custom_id: static_id,
            command: cmd,
            icon: Some(icon_for_tool_id(id)),
            label: String::new(),
            tooltip: localized_label_for_tool_id(id),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active,
            is_confirm: false,
            is_danger: false,
            is_disabled,
            is_secondary: false,
            separator_before: sep_before,
        });
        prev_group = grp;
    }

    let tail_sep = !specs.is_empty() && prev_group != 3;
    specs.push(ToolbarButtonItem {
        custom_id: "customizer",
        command: ToolbarCommand::ToggleToolbarCustomizer,
        icon: Some(VectorIconId::ActionCustomizeToolbar),
        label: String::new(),
        tooltip: i18n.tr("自定义工具栏", "Customize Toolbar"),
        swatch_color: None,
        is_palette_indicator: false,
        rect: RectF::default(),
        is_active: input.is_customizer_open,
        is_confirm: false,
        is_danger: false,
        is_disabled: false,
        is_secondary: false,
        separator_before: tail_sep,
    });
    specs.push(ToolbarButtonItem {
        custom_id: "cancel",
        command: ToolbarCommand::Cancel,
        icon: Some(VectorIconId::ActionClose),
        label: String::new(),
        tooltip: i18n.tr("关闭", "Close"),
        swatch_color: None,
        is_palette_indicator: false,
        rect: RectF::default(),
        is_active: false,
        is_confirm: false,
        is_danger: true,
        is_disabled: false,
        is_secondary: false,
        separator_before: false,
    });
    specs.push(ToolbarButtonItem {
        custom_id: "confirm",
        command: ToolbarCommand::Confirm,
        icon: Some(VectorIconId::ActionCheck),
        label: String::new(),
        tooltip: i18n.tr("确认", "Confirm"),
        swatch_color: None,
        is_palette_indicator: false,
        rect: RectF::default(),
        is_active: false,
        is_confirm: true,
        is_danger: false,
        is_disabled: false,
        is_secondary: false,
        separator_before: false,
    });
    specs
}

fn build_secondary_specs(
    input: &ToolbarLayoutInput<'_>,
    translate_mode: Option<InPlaceTranslateMode>,
    beauty_shadow: bool,
) -> Vec<ToolbarButtonItem> {
    if input.mode == OverlayModeKind::RecordRegion {
        return Vec::new();
    }
    let Some(tool) = input.active_tool else {
        if !input.beauty_enabled {
            return Vec::new();
        }
        return build_beauty_secondary_specs(input, beauty_shadow);
    };

    let i18n = OverlayI18n::global();
    let p = input.prefs;
    let mut specs = Vec::new();

    let push_palette = |out: &mut Vec<ToolbarButtonItem>| {
        const PALETTE_COLORS: [MarkupColor; 7] = [
            MarkupColor::RED,
            MarkupColor::ORANGE,
            MarkupColor::YELLOW,
            MarkupColor::GREEN,
            MarkupColor::BLUE,
            MarkupColor::BLACK,
            MarkupColor::WHITE,
        ];
        for (idx, col) in PALETTE_COLORS.iter().enumerate() {
            out.push(ToolbarButtonItem {
                custom_id: "sec_color",
                command: ToolbarCommand::SelectColor(*col),
                icon: None,
                label: String::new(),
                tooltip: col.to_rgba_hex(),
                swatch_color: Some(*col),
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_color == *col,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: idx == 0 && !out.is_empty(),
            });
        }
        out.push(ToolbarButtonItem {
            custom_id: "sec_palette",
            command: ToolbarCommand::ChooseCustomColor,
            icon: None,
            label: String::new(),
            tooltip: i18n.tr("选择自定义颜色", "Choose Custom Color"),
            swatch_color: None,
            is_palette_indicator: true,
            rect: RectF::default(),
            is_active: p.has_custom_color,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: false,
        });
    };

    match tool {
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
            push_palette(&mut specs);
            specs.push(ToolbarButtonItem {
                custom_id: "sec_border",
                command: ToolbarCommand::ToggleShapeBorder,
                icon: Some(VectorIconId::PropFillOutline),
                label: String::new(),
                tooltip: i18n.tr("边框", "Border"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_shape_border_enabled,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_fill",
                command: ToolbarCommand::ToggleShapeFill,
                icon: Some(VectorIconId::PropFillSolid),
                label: String::new(),
                tooltip: i18n.tr("填充", "Fill"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_fill_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_line_style",
                command: ToolbarCommand::OpenDropdown(DropdownType::LineStyle),
                icon: Some(VectorIconId::PropDashedLine),
                label: String::new(),
                tooltip: i18n.tr("外框线型", "Border Style"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_stroke_w",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{}px", p.current_stroke_width.clamp(1, 32)),
                tooltip: i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            if tool != MarkupTool::Ellipse {
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_radius",
                    command: ToolbarCommand::OpenSlider(SliderPopupType::CornerRadius),
                    icon: Some(VectorIconId::PropCornerRadius),
                    label: format!("R{}", p.current_element_corner_radius.round() as i32),
                    tooltip: i18n.tr("调节标注圆角", "Adjust Element Corner Radius"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_element_corner_radius > 0.5,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
            }
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            let arrow_icon = match p.current_arrow_style {
                ArrowStyle::Standard => VectorIconId::ToolArrowStandard,
                ArrowStyle::Thin => VectorIconId::ToolArrowThin,
                ArrowStyle::Tech => VectorIconId::ToolArrowWing,
                ArrowStyle::DoubleEnded => VectorIconId::ToolArrowDouble,
                ArrowStyle::SweepFade => VectorIconId::ToolArrowSweepFade,
                ArrowStyle::CubicRibbon => VectorIconId::ToolArrowCubicRibbon,
                ArrowStyle::HollowTapered => VectorIconId::ToolArrowHollowTapered,
                ArrowStyle::SolidTapered => VectorIconId::ToolArrowSolidTapered,
            };
            let is_art_or_tapered = matches!(
                p.current_arrow_style,
                ArrowStyle::SweepFade
                    | ArrowStyle::CubicRibbon
                    | ArrowStyle::HollowTapered
                    | ArrowStyle::SolidTapered
            );
            specs.push(ToolbarButtonItem {
                custom_id: "sec_arrow_style",
                command: ToolbarCommand::OpenDropdown(DropdownType::ArrowStyle),
                icon: Some(arrow_icon),
                label: String::new(),
                tooltip: i18n.tr("箭头样式", "Arrow Style"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            if !is_art_or_tapered {
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_curve_mode",
                    command: ToolbarCommand::ToggleCurveMode,
                    icon: Some(VectorIconId::PropSmoothCurve),
                    label: String::new(),
                    tooltip: i18n.tr("平滑曲线", "Smooth Curve"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_smooth_curve || tool == MarkupTool::CurvedArrow,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_line_style",
                    command: ToolbarCommand::OpenDropdown(DropdownType::LineStyle),
                    icon: Some(VectorIconId::PropDashedLine),
                    label: String::new(),
                    tooltip: i18n.tr("线条样式", "Line Style"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: false,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
            }
            specs.push(ToolbarButtonItem {
                custom_id: "sec_stroke_w",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{}px", p.current_stroke_width.clamp(1, 32)),
                tooltip: i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_arrow_pop",
                command: ToolbarCommand::OpenStylePopover(StylePopoverType::ArrowAppearance),
                icon: Some(VectorIconId::PropDropShadow),
                label: String::new(),
                tooltip: i18n.tr("箭头外描边", "Arrow Outline"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_arrow_shadow || p.current_arrow_outline_width > 0,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            push_palette(&mut specs);
        }
        MarkupTool::Line | MarkupTool::DashedLine => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_curve_mode",
                command: ToolbarCommand::ToggleCurveMode,
                icon: Some(VectorIconId::PropSmoothCurve),
                label: String::new(),
                tooltip: i18n.tr("平滑曲线", "Smooth Curve"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_smooth_curve,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_line_style",
                command: ToolbarCommand::OpenDropdown(DropdownType::LineStyle),
                icon: Some(VectorIconId::PropDashedLine),
                label: String::new(),
                tooltip: i18n.tr("线条样式", "Line Style"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_stroke_w",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{}px", p.current_stroke_width.clamp(1, 32)),
                tooltip: i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            push_palette(&mut specs);
        }
        MarkupTool::Pen | MarkupTool::Highlight => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_pen",
                command: ToolbarCommand::SelectTool(MarkupTool::Pen),
                icon: Some(VectorIconId::ToolPen),
                label: String::new(),
                tooltip: i18n.tr("画笔", "Pen"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: tool == MarkupTool::Pen,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_highlight",
                command: ToolbarCommand::SelectTool(MarkupTool::Highlight),
                icon: Some(VectorIconId::ToolHighlight),
                label: String::new(),
                tooltip: i18n.tr("荧光笔", "Highlight"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: tool == MarkupTool::Highlight,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            if tool == MarkupTool::Highlight {
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_hl_text",
                    command: ToolbarCommand::SelectTextMarkupMode(TextMarkupMode::Highlight),
                    icon: Some(VectorIconId::TextMarkupHighlight),
                    label: String::new(),
                    tooltip: i18n.tr("文字荧光笔", "Text Highlight"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_text_markup_mode == TextMarkupMode::Highlight,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: true,
                });
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_hl_wavy",
                    command: ToolbarCommand::SelectTextMarkupMode(TextMarkupMode::WavyUnderline),
                    icon: Some(VectorIconId::TextMarkupWavy),
                    label: String::new(),
                    tooltip: i18n.tr("波浪线", "Wavy Underline"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_text_markup_mode == TextMarkupMode::WavyUnderline,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_hl_line",
                    command: ToolbarCommand::SelectTextMarkupMode(TextMarkupMode::StraightUnderline),
                    icon: Some(VectorIconId::TextMarkupUnderline),
                    label: String::new(),
                    tooltip: i18n.tr("下划线", "Underline"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_text_markup_mode == TextMarkupMode::StraightUnderline,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_hl_rect",
                    command: ToolbarCommand::SelectTextMarkupMode(TextMarkupMode::RectRegion),
                    icon: Some(VectorIconId::ToolRectangle),
                    label: String::new(),
                    tooltip: i18n.tr("矩形高亮", "Rect Highlight"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_text_markup_mode == TextMarkupMode::RectRegion,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
            } else {
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_curve_mode",
                    command: ToolbarCommand::ToggleCurveMode,
                    icon: Some(VectorIconId::PropSmoothCurve),
                    label: String::new(),
                    tooltip: i18n.tr("平滑曲线", "Smooth Curve"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: p.current_smooth_curve,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: true,
                });
                specs.push(ToolbarButtonItem {
                    custom_id: "sec_line_style",
                    command: ToolbarCommand::OpenDropdown(DropdownType::LineStyle),
                    icon: Some(VectorIconId::PropDashedLine),
                    label: String::new(),
                    tooltip: i18n.tr("线条样式", "Line Style"),
                    swatch_color: None,
                    is_palette_indicator: false,
                    rect: RectF::default(),
                    is_active: false,
                    is_confirm: false,
                    is_danger: false,
                    is_disabled: false,
                    is_secondary: true,
                    separator_before: false,
                });
            }
            specs.push(ToolbarButtonItem {
                custom_id: "sec_stroke_w",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{}px", p.current_stroke_width.clamp(1, 32)),
                tooltip: i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            push_palette(&mut specs);
        }
        MarkupTool::Text | MarkupTool::CurvedText | MarkupTool::TextReplace => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_font",
                command: ToolbarCommand::OpenDropdown(DropdownType::TextFontFamily),
                icon: Some(VectorIconId::PropTextStyleMenu),
                label: if p.current_text_font_family.is_empty() {
                    "Aa".to_string()
                } else {
                    p.current_text_font_family.chars().take(6).collect()
                },
                tooltip: i18n.tr("字体", "Font"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_size",
                command: ToolbarCommand::OpenSlider(SliderPopupType::TextFontSize),
                icon: Some(VectorIconId::PropFontSize),
                label: format!("{}", p.current_stroke_width.clamp(10, 144)),
                tooltip: i18n.tr("调节文本字号", "Adjust Font Size"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_color",
                command: ToolbarCommand::OpenStylePopover(StylePopoverType::TextStyle),
                icon: Some(VectorIconId::PropTextColorA),
                label: String::new(),
                tooltip: i18n.tr("文本样式", "Text Style"),
                swatch_color: Some(p.current_color),
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_text_color_target == TextColorTarget::Text,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_bold",
                command: ToolbarCommand::ToggleTextBold,
                icon: None,
                label: "B".to_string(),
                tooltip: i18n.tr("粗体", "Bold"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_text_bold,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_italic",
                command: ToolbarCommand::ToggleTextItalic,
                icon: None,
                label: "I".to_string(),
                tooltip: i18n.tr("斜体", "Italic"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_text_italic,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_underline",
                command: ToolbarCommand::ToggleTextUnderline,
                icon: None,
                label: "U".to_string(),
                tooltip: i18n.tr("下划线", "Underline"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_text_underline,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_curved",
                command: ToolbarCommand::ToggleCurvedText,
                icon: Some(VectorIconId::PropCurvedText),
                label: String::new(),
                tooltip: i18n.tr("曲线文字模式", "Curved Text Mode"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_curved_text_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_text_replace",
                command: ToolbarCommand::SelectTool(MarkupTool::TextReplace),
                icon: Some(VectorIconId::TextReplaceEdit),
                label: String::new(),
                tooltip: i18n.tr("原位改字", "In-Place Text Edit"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: tool == MarkupTool::TextReplace,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
        }
        MarkupTool::Mosaic | MarkupTool::Blur => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_mosaic",
                command: ToolbarCommand::SelectMosaicType(0),
                icon: Some(VectorIconId::ToolMosaic),
                label: String::new(),
                tooltip: i18n.tr("马赛克", "Mosaic"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: tool == MarkupTool::Mosaic,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_blur",
                command: ToolbarCommand::SelectMosaicType(1),
                icon: Some(VectorIconId::ToolBlur),
                label: String::new(),
                tooltip: i18n.tr("高斯模糊模式", "Gaussian Blur Mode"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: tool == MarkupTool::Blur,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_eff_rect",
                command: ToolbarCommand::ToggleEffectFreehand(false),
                icon: Some(VectorIconId::ToolRectangle),
                label: String::new(),
                tooltip: i18n.tr("矩形框", "Rectangle"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: !p.effect_freehand_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_eff_brush",
                command: ToolbarCommand::ToggleEffectFreehand(true),
                icon: Some(VectorIconId::PropEffectBrush),
                label: String::new(),
                tooltip: i18n.tr("自由涂抹", "Freehand"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.effect_freehand_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_mosaic_sz",
                command: ToolbarCommand::OpenSlider(SliderPopupType::MosaicBlockSize),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{}px", p.current_stroke_width.clamp(2, 40)),
                tooltip: i18n.tr("调节马赛克粒度", "Adjust Mosaic Size"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
        }
        MarkupTool::Number => {
            push_palette(&mut specs);
            specs.push(ToolbarButtonItem {
                custom_id: "sec_num_fmt",
                command: ToolbarCommand::OpenDropdown(DropdownType::NumberFormat),
                icon: Some(VectorIconId::PropNumberSquare),
                label: String::new(),
                tooltip: i18n.tr("序号格式", "Number Format"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_num_pop",
                command: ToolbarCommand::OpenStylePopover(StylePopoverType::NumberFormat),
                icon: Some(VectorIconId::PropFillSolid),
                label: String::new(),
                tooltip: i18n.tr("调节序号尺寸", "Adjust Badge Size"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_fill_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
        }
        MarkupTool::Spotlight => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_spot_dim",
                command: ToolbarCommand::OpenSlider(SliderPopupType::SpotlightDim),
                icon: Some(VectorIconId::ToolSpotlight),
                label: format!("{}%", (p.current_spotlight_dim_alpha * 100.0).round() as i32),
                tooltip: i18n.tr("调节聚光灯背景弱化度", "Adjust Spotlight Dimming"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_spot_border",
                command: ToolbarCommand::ToggleShapeBorder,
                icon: Some(VectorIconId::PropSpotlightBorder),
                label: String::new(),
                tooltip: i18n.tr("切换聚光灯形状", "Switch Spotlight Shape"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.current_spotlight_border,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
        }
        MarkupTool::Magnifier => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_mag_style",
                command: ToolbarCommand::OpenDropdown(DropdownType::MagnifierCalloutStyle),
                icon: Some(VectorIconId::PropMagnifierCallout),
                label: format!("{:.1}x", p.dynamic_magnifier_scale),
                tooltip: i18n.tr("调节局部放大倍率", "Adjust Magnifier Zoom"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.magnifier_callout_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
        }
        MarkupTool::Inpaint => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_eff_rect",
                command: ToolbarCommand::ToggleEffectFreehand(false),
                icon: Some(VectorIconId::ToolRectangle),
                label: String::new(),
                tooltip: i18n.tr("矩形框", "Rectangle"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: !p.effect_freehand_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            specs.push(ToolbarButtonItem {
                custom_id: "sec_eff_brush",
                command: ToolbarCommand::ToggleEffectFreehand(true),
                icon: Some(VectorIconId::PropEffectBrush),
                label: String::new(),
                tooltip: i18n.tr("自由涂抹", "Freehand"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: p.effect_freehand_mode,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
            let disp_w = if p.effect_freehand_mode {
                p.effect_brush_width.clamp(8, 64)
            } else {
                p.current_stroke_width.clamp(2, 32)
            };
            specs.push(ToolbarButtonItem {
                custom_id: "sec_inpaint_sz",
                command: ToolbarCommand::OpenSlider(SliderPopupType::MosaicBlockSize),
                icon: Some(VectorIconId::PropStrokeWidth),
                label: format!("{disp_w}px"),
                tooltip: i18n.tr("消除笔半径", "Inpaint Radius"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
        }
        MarkupTool::Eraser => {
            specs.push(ToolbarButtonItem {
                custom_id: "sec_eraser_sz",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::ToolEraser),
                label: format!("{}px", p.eraser_radius.clamp(8, 60)),
                tooltip: i18n.tr("橡皮擦半径", "Eraser Radius"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: false,
            });
        }
        MarkupTool::Watermark => {
            push_palette(&mut specs);
            specs.push(ToolbarButtonItem {
                custom_id: "sec_wm_sz",
                command: ToolbarCommand::OpenSlider(SliderPopupType::StrokeWidth),
                icon: Some(VectorIconId::PropFontSize),
                label: format!("{}px", p.current_stroke_width.clamp(8, 64)),
                tooltip: i18n.tr("水印大小", "Watermark Size"),
                swatch_color: None,
                is_palette_indicator: false,
                rect: RectF::default(),
                is_active: false,
                is_confirm: false,
                is_danger: false,
                is_disabled: false,
                is_secondary: true,
                separator_before: true,
            });
        }
    }

    if let Some(tmode) = translate_mode {
        let mode_lbl = match tmode {
            InPlaceTranslateMode::Source => i18n.tr("原图", "Original"),
            InPlaceTranslateMode::Translated => i18n.tr("译图", "Translated"),
            InPlaceTranslateMode::Bilingual => i18n.tr("双语对照", "Bilingual"),
        };
        specs.push(ToolbarButtonItem {
            custom_id: "sec_translate_mode",
            command: ToolbarCommand::CycleTranslateMode,
            icon: Some(VectorIconId::ActionTranslate),
            label: mode_lbl,
            tooltip: i18n.tr("原位翻译", "Translate In-Place"),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active: tmode != InPlaceTranslateMode::Source,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: true,
        });
    }

    if input.beauty_enabled {
        specs.extend(build_beauty_secondary_specs(input, beauty_shadow));
    }
    specs
}

fn build_beauty_secondary_specs(
    input: &ToolbarLayoutInput<'_>,
    beauty_shadow: bool,
) -> Vec<ToolbarButtonItem> {
    let i18n = OverlayI18n::global();
    vec![
        ToolbarButtonItem {
            custom_id: "sec_beauty_style",
            command: ToolbarCommand::OpenDropdown(DropdownType::BeautyShellStyle),
            icon: Some(VectorIconId::ToolBeautyShell),
            label: i18n.tr("美化外壳", "Beautify"),
            tooltip: i18n.tr("美化外壳分享模式", "Beauty Shell Mode"),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active: input.beauty_enabled,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: true,
        },
        ToolbarButtonItem {
            custom_id: "sec_beauty_bg",
            command: ToolbarCommand::OpenDropdown(DropdownType::BeautyShellBg),
            icon: Some(VectorIconId::PropPalette),
            label: String::new(),
            tooltip: i18n.tr("画布衬底", "Canvas Backdrop"),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active: false,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: false,
        },
        ToolbarButtonItem {
            custom_id: "sec_beauty_pop",
            command: ToolbarCommand::OpenStylePopover(StylePopoverType::BeautyShell),
            icon: Some(VectorIconId::PropPadding),
            label: String::new(),
            tooltip: i18n.tr("调节美化外壳圆角", "Adjust Beauty Shell Radius"),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active: false,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: false,
        },
        ToolbarButtonItem {
            custom_id: "sec_beauty_shadow",
            command: ToolbarCommand::ToggleBeautyShadow,
            icon: Some(VectorIconId::PropDropShadow),
            label: String::new(),
            tooltip: i18n.tr("边框 + 柔影", "Border + Shadow"),
            swatch_color: None,
            is_palette_indicator: false,
            rect: RectF::default(),
            is_active: beauty_shadow,
            is_confirm: false,
            is_danger: false,
            is_disabled: false,
            is_secondary: true,
            separator_before: false,
        },
    ]
}

/// 计算双行微晶工具栏精确排版（支持 `HudAvoidanceEngine::solve_placement_multi_monitor` 与 RTL 镜像）。
pub fn solve_toolbar_layout(input: &ToolbarLayoutInput<'_>) -> CaptureToolbarLayoutResult {
    solve_toolbar_layout_with_record_extras(input, RecordToolbarExtras::default(), None)
}

/// 携带录屏作用域索引与原位译文三态模式的工具栏布局求解器。
pub fn solve_toolbar_layout_with_session(
    input: &ToolbarLayoutInput<'_>,
    record_scope_idx: usize,
    translate_mode: Option<InPlaceTranslateMode>,
) -> CaptureToolbarLayoutResult {
    solve_toolbar_layout_with_record_extras(
        input,
        RecordToolbarExtras {
            scope_idx: record_scope_idx,
            ..Default::default()
        },
        translate_mode,
    )
}

/// 携带完整录屏会话特效/Keycast 状态与原位译文三态模式的工具栏布局求解器。
pub fn solve_toolbar_layout_with_record_extras(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
) -> CaptureToolbarLayoutResult {
    let mut primary = build_primary_specs(input, record_extras);
    let mut secondary = build_secondary_specs(input, translate_mode, record_extras.beauty_shadow);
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
    let max_mon_w = (target_mon.bounds.width() - 16.0 * scale).max(240.0);
    let clamped_primary_w = primary_w.min(max_mon_w);

    let primary_rect = if input.has_custom_origin {
        let raw = RectF::from_xywh(
            input.custom_origin.x,
            input.custom_origin.y,
            clamped_primary_w,
            primary_h,
        );
        HudAvoidanceEngine::clamp_to_bounds(raw, target_mon.bounds, 8.0 * scale)
    } else {
        // 底部居中 -> 顶部 -> 内部底智能避让（兼容多屏与任务栏）
        let cfg = HudPlacementConfig {
            edge_gap: 10.0,
            screen_margin: 8.0,
            avoid_cursor: false,
            allow_inside_candidates: true,
            ..Default::default()
        };
        // 优先尝试底部居中，若底边放不下自动走 HudAvoidanceEngine 顶部/内部底
        let pref_bottom = RectF::from_xywh(
            (sel_f.left + sel_f.right - clamped_primary_w) * 0.5,
            sel_f.bottom + 10.0 * scale,
            clamped_primary_w,
            primary_h,
        );
        let fits_bottom = pref_bottom.bottom <= target_mon.bounds.bottom - 8.0 * scale;
        if fits_bottom {
            HudAvoidanceEngine::clamp_to_bounds(pref_bottom, target_mon.bounds, 8.0 * scale)
        } else {
            let solved = HudAvoidanceEngine::solve_placement(
                sel_f,
                clamped_primary_w,
                primary_h,
                target_mon.bounds,
                &[],
                &cfg,
                scale,
                None,
            );
            solved.rect
        }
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
        let below_y = primary_rect.bottom + 6.0 * scale;
        let above_y = primary_rect.top - 6.0 * scale - secondary_h;
        let sy = if below_y + secondary_h <= target_mon.bounds.bottom - 8.0 * scale {
            below_y
        } else if above_y >= target_mon.bounds.top + 8.0 * scale {
            above_y
        } else {
            below_y
        };
        let raw_sec = RectF::from_xywh(primary_rect.left, sy, sec_w, secondary_h);
        let clamped_sec =
            HudAvoidanceEngine::clamp_to_bounds(raw_sec, target_mon.bounds, 8.0 * scale);
        layout_row(&mut secondary, clamped_sec, false);
        clamped_sec
    };

    CaptureToolbarLayoutResult {
        primary_rect,
        secondary_rect,
        grip_rect,
        primary_buttons: primary,
        secondary_buttons: secondary,
        ui_scale: scale,
    }
}

fn measure_button_width(btn: &ToolbarButtonItem, scale: f32) -> f32 {
    let has_chevron = button_has_dropdown_indicator(&btn.command);
    if !btn.label.is_empty() {
        let char_w = (btn.label.chars().count() as f32) * 7.8 + 16.0;
        let icon_extra = if btn.icon.is_some() { 18.0 } else { 0.0 };
        let chev_extra = if has_chevron { 8.0 } else { 0.0 };
        return ((char_w + icon_extra + chev_extra).max(40.0)) * scale;
    }
    if btn.swatch_color.is_some() || btn.is_palette_indicator {
        return 24.0 * scale;
    }
    if btn.is_confirm {
        return 38.0 * scale;
    }
    if has_chevron {
        return 35.0 * scale;
    }
    32.0 * scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::vector_icons::VectorIconGeometryCache;

    #[test]
    fn toolbar_custom_order_presets_and_rtl_layout_work() {
        let std_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
        assert!(std_hidden.contains(&"qrcode".to_string()));
        assert!(!std_hidden.contains(&"rect".to_string()));

        let reordered = reorder_toolbar_order(&[], "copy", 0);
        assert_eq!(reordered[0], "copy");

        let toggled = toggle_toolbar_hidden(&std_hidden, "qrcode");
        assert!(!toggled.contains(&"qrcode".to_string()));

        let prefs = MarkupPreferences::default();
        let monitors = [MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.25)];
        let layout = solve_toolbar_layout(&ToolbarLayoutInput {
            selection: t3k_graphics::RectI::new(300, 200, 900, 600),
            mode: OverlayModeKind::Screenshot,
            lifecycle: OverlayLifecycleState::Selected,
            active_tool: Some(MarkupTool::Rectangle),
            prefs: &prefs,
            can_undo: true,
            can_redo: false,
            has_annotations: true,
            beauty_enabled: false,
            watermark_enabled: false,
            aspect_ratio: AspectRatioPreset::Free,
            toolbar_order: &reordered,
            toolbar_hidden: &toggled,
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
        assert!(layout.primary_rect.is_valid());
        assert!(layout.secondary_rect.is_valid());
        assert!(!layout.primary_buttons.is_empty());
        assert!(!layout.secondary_buttons.is_empty());

        // 校验工具栏图标不再双重乘 0.63 缩水，实际光学边长 >= 16.0 * scale
        for btn in &layout.primary_buttons {
            if btn.icon.is_some() {
                let target = compute_toolbar_icon_target_rect(
                    btn.rect,
                    !btn.label.is_empty(),
                    button_has_dropdown_indicator(&btn.command),
                    layout.ui_scale,
                );
                let optical = VectorIconGeometryCache::optical_icon_side(target);
                assert!(
                    optical >= 16.0 * layout.ui_scale,
                    "button {} optical size {} < 16.0 * scale",
                    btn.custom_id,
                    optical
                );
            }
        }
    }

    #[test]
    fn record_region_toolbar_includes_click_effect_and_keycast_buttons() {
        let prefs = MarkupPreferences::default();
        let monitors = [MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1040.0), 1.0)];
        let layout = solve_toolbar_layout_with_record_extras(
            &ToolbarLayoutInput {
                selection: t3k_graphics::RectI::new(200, 150, 1000, 750),
                mode: OverlayModeKind::RecordRegion,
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
                record_studio_mode: true,
                record_mic: true,
                record_sys: true,
            },
            RecordToolbarExtras {
                scope_idx: 0,
                show_click_effects: true,
                zoom_effect_mode: 1,
                include_keycast: true,
                beauty_shadow: true,
            },
            None,
        );
        assert!(
            layout
                .primary_buttons
                .iter()
                .any(|b| b.command == ToolbarCommand::RecordCycleClickEffect),
            "RecordRegion must include RecordCycleClickEffect button"
        );
        assert!(
            layout
                .primary_buttons
                .iter()
                .any(|b| b.command == ToolbarCommand::RecordToggleKeycast && b.is_active),
            "RecordRegion must include active RecordToggleKeycast button"
        );
    }
}
