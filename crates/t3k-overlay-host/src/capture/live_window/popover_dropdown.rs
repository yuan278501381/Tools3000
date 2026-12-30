//! 截图多态下拉菜单、级联二级子菜单、线型/箭头/起终点子菜单与无级滑块弹窗 (`popover_dropdown.rs`)。
//!
//! 1:1 对照 `main:CaptureDropdownMenu.cpp`、`CaptureRendererToolbar.cpp::drawSubmenu/drawSliderPopup`：
//! - 完整支持全部 20+ 类 `DropdownType`（含 `TextStylePanel` 6 预设+级联子菜单、`ArrowAppearancePanel` 级联子菜单、
//!   `NumberFormat` 含隐藏序号仅圆点、`BeautyShell` 6 大联动下拉含悬停实时预览与 0~96px 内嵌可拖滑块、
//!   `RecordRegion` 全部下拉含高级设置级联子菜单与麦克风设备列表）；
//! - 完整支持 4 类核心 `SubmenuKind`（`LineStyle` 5 线型、`ArrowStyle` 8 箭头矢量预览、`StartCapStyle`/`EndCapStyle` 10 端点）；
//! - 完整支持 7 类 `SliderPopupType` 按住连续拖拽实时生效。

use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, BEAUTY_PADDING_AUTO, BEAUTY_TORN_ALL, BEAUTY_TORN_BOTTOM,
    BEAUTY_TORN_LEFT, BEAUTY_TORN_RIGHT, BEAUTY_TORN_TOP, BeautyBackgroundType, BeautyMacTheme,
    BeautyShellStyle, DropdownType, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor,
    MarkupTool, NumberFormat, PopupRect, SliderPopupType, SubmenuKind, TextAlign,
    normalize_beauty_torn_edges_mask,
};
use t3k_graphics::{
    ColorF, GlassBackdropContext, GlassPanelStyle, MonitorWorkArea, PointF, RectF, ThemePalette,
    VectorIconId, draw_glass_panel,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::apply_user_pref_edit;
use crate::capture::live_window::popover_types::{
    DROPDOWN_FONT_VISIBLE_ROWS, PopoverHitAction, PopoverHitItem, PopupClickOutcome,
    SliderDragTarget, icon_slot_for_optical_size, resolve_anchored_popup_rect,
};
#[allow(unused_imports)]
pub use crate::capture::live_window::popover_widgets::{
    dropdown_font_families_list, dropdown_font_total_count, enumerate_system_font_families,
};
use crate::capture::live_window::popover_style::draw_selected_row_chrome_d2d;
use crate::capture::live_window::popover_widgets::{
    draw_arrow_style_preview_d2d, draw_beauty_bg_swatch_d2d, draw_beauty_style_preview_d2d,
    draw_checkmark_d2d, draw_line_cap_preview_d2d, draw_line_style_preview_d2d,
    draw_magnifier_style_preview_d2d, draw_polished_slider_d2d, draw_popover_divider_themed_d2d,
    draw_value_badge_d2d,
};
use crate::capture::live_window::secondary_bar::beauty_bg_label;
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
    render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign as D2dTextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 构建 `DropdownMenu` 主面板 + 可选级联子菜单 + 全部命中项。
pub fn layout_dropdown_menu(
    ov: &CaptureOverlayMultiMonitor,
    kind: DropdownType,
    active_parent_index: Option<usize>,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Option<PopupRect>, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let is_zh = matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    );
    let p = ov.effective_preferences_for_ui();
    let curved = p.current_curved_text_mode || ov.active_tool == Some(MarkupTool::CurvedText);

    struct RowSpec {
        label: String,
        action: PopoverHitAction,
        selected: bool,
        has_child: bool,
        children: Vec<(String, PopoverHitAction, bool)>,
    }
    let row = |label: String, action: PopoverHitAction, selected: bool| RowSpec {
        label,
        action,
        selected,
        has_child: false,
        children: Vec::new(),
    };
    let parent_row = |label: String,
                      parent_idx: usize,
                      children: Vec<(String, PopoverHitAction, bool)>| RowSpec {
        label,
        action: PopoverHitAction::DropdownCascadingParent {
            dropdown: kind,
            parent_idx,
        },
        selected: false,
        has_child: true,
        children,
    };

    let mut rows: Vec<RowSpec> = Vec::new();
    let mut has_padding_slider = false;

    match kind {
        DropdownType::LineStyle => {
            for (ls, zh, en) in [
                (LineStyle::Solid, "实线", "Solid"),
                (LineStyle::Dashed, "长虚线", "Dashed"),
                (LineStyle::Dotted, "点虚线", "Dotted"),
                (LineStyle::DashDot, "点划线", "Dash-Dot"),
                (LineStyle::Wavy, "波浪线", "Wavy"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownLineStyle(ls),
                    p.current_line_style == ls,
                ));
            }
        }
        DropdownType::ArrowStyle => {
            for (st, zh, en) in [
                (ArrowStyle::Standard, "标准箭头", "Standard"),
                (ArrowStyle::Thin, "细线箭头", "Thin"),
                (ArrowStyle::Tech, "燕尾箭头", "Stealth"),
                (ArrowStyle::DoubleEnded, "双向箭头", "Double"),
                (ArrowStyle::SweepFade, "渐隐弧箭", "Sweep Fade"),
                (ArrowStyle::CubicRibbon, "丝带曲线", "S-Curve Ribbon"),
                (ArrowStyle::HollowTapered, "空心锥形", "Hollow Tapered"),
                (ArrowStyle::SolidTapered, "实心锥形", "Solid Tapered"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownArrowStyle(st),
                    p.current_arrow_style == st,
                ));
            }
        }
        DropdownType::ShapeMode => {
            rows.push(row(
                i18n.tr("几何图形", "Shapes"),
                PopoverHitAction::DropdownShapeMode(MarkupTool::Rectangle),
                ov.active_tool != Some(MarkupTool::Spotlight),
            ));
            rows.push(row(
                i18n.tr("聚光灯", "Spotlight"),
                PopoverHitAction::DropdownShapeMode(MarkupTool::Spotlight),
                ov.active_tool == Some(MarkupTool::Spotlight),
            ));
        }
        DropdownType::NumberFormat => {
            for (fmt, lbl) in [
                (NumberFormat::Arabic, "1, 2, 3 ..."),
                (NumberFormat::UpperAlpha, "A, B, C ..."),
                (NumberFormat::LowerAlpha, "a, b, c ..."),
                (NumberFormat::Roman, "I, II, III ..."),
                (NumberFormat::Chinese, "一, 二, 三 ..."),
            ] {
                rows.push(row(
                    lbl.to_string(),
                    PopoverHitAction::DropdownNumberFormat(fmt),
                    !p.current_number_hide_label && p.current_number_format == fmt,
                ));
            }
            rows.push(row(
                i18n.tr("隐藏序号 (仅显示圆点)", "Hide Numbers (Dot Only)"),
                PopoverHitAction::DropdownNumberHideLabelToggle,
                p.current_number_hide_label,
            ));
        }
        DropdownType::MagnifierCalloutStyle => {
            for (st, zh, en) in [
                (MagnifierCalloutStyle::TangentFrustum, "双切线", "Tangent"),
                (MagnifierCalloutStyle::ElbowLeader, "折线引出", "Elbow"),
                (MagnifierCalloutStyle::DashedDirect, "虚线引出", "Dashed"),
                (MagnifierCalloutStyle::CenterPointer, "单线引出", "Single"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownMagnifierStyle(st),
                    p.current_magnifier_callout_style == st,
                ));
            }
        }
        DropdownType::TextFontFamily => {
            let families = dropdown_font_families_list();
            let max_off = families.len().saturating_sub(DROPDOWN_FONT_VISIBLE_ROWS);
            let off = ov.dropdown_scroll_offset.min(max_off);
            let end = (off + DROPDOWN_FONT_VISIBLE_ROWS).min(families.len());
            for fam in &families[off..end] {
                let lbl = if fam.is_empty() {
                    i18n.tr("系统默认字体", "System Default")
                } else {
                    fam.clone()
                };
                rows.push(row(
                    lbl,
                    PopoverHitAction::DropdownFontFamily(fam.clone()),
                    p.current_text_font_family == *fam,
                ));
            }
        }
        DropdownType::TextStylePanel => {
            if curved {
                rows.push(row(
                    i18n.tr("预设: 拱形艺术字", "Preset: Arched Art"),
                    PopoverHitAction::DropdownTextStyleCmd(14),
                    false,
                ));
                rows.push(row(
                    i18n.tr("预设: 曲线标注字", "Preset: Curved Label"),
                    PopoverHitAction::DropdownTextStyleCmd(15),
                    false,
                ));
            } else {
                rows.push(row(
                    i18n.tr("预设: 纯净文字", "Preset: Clean Text"),
                    PopoverHitAction::DropdownTextStyleCmd(10),
                    false,
                ));
                rows.push(row(
                    i18n.tr("预设: 白字黑描边", "Preset: White + Outline"),
                    PopoverHitAction::DropdownTextStyleCmd(11),
                    false,
                ));
                rows.push(row(
                    i18n.tr("预设: 红框白底黑字", "Preset: Red Frame Card"),
                    PopoverHitAction::DropdownTextStyleCmd(12),
                    false,
                ));
                rows.push(row(
                    i18n.tr("预设: 黄底黑字便签", "Preset: Yellow Sticky"),
                    PopoverHitAction::DropdownTextStyleCmd(13),
                    false,
                ));
            }
            rows.push(row(
                i18n.tr("粗体 (B)", "Bold (B)"),
                PopoverHitAction::DropdownTextStyleCmd(20),
                p.current_text_bold,
            ));
            rows.push(row(
                i18n.tr("斜体 (I)", "Italic (I)"),
                PopoverHitAction::DropdownTextStyleCmd(21),
                p.current_text_italic,
            ));
            rows.push(row(
                i18n.tr("下划线 (U)", "Underline (U)"),
                PopoverHitAction::DropdownTextStyleCmd(22),
                p.current_text_underline,
            ));
            rows.push(row(
                i18n.tr("柔和微投影", "Soft Shadow"),
                PopoverHitAction::DropdownTextStyleCmd(23),
                p.current_text_shadow,
            ));
            let align_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("水平对齐", "Alignment"),
                align_idx,
                vec![
                    (
                        i18n.tr("左对齐", "Left"),
                        PopoverHitAction::DropdownTextStyleCmd(300),
                        p.current_text_align == TextAlign::Left,
                    ),
                    (
                        i18n.tr("居中对齐", "Center"),
                        PopoverHitAction::DropdownTextStyleCmd(301),
                        p.current_text_align == TextAlign::Center,
                    ),
                    (
                        i18n.tr("右对齐", "Right"),
                        PopoverHitAction::DropdownTextStyleCmd(302),
                        p.current_text_align == TextAlign::Right,
                    ),
                ],
            ));
            let ow_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("描边粗细", "Outline Width"),
                ow_idx,
                vec![1, 2, 3, 4]
                    .into_iter()
                    .map(|w| {
                        (
                            format!("{w} px"),
                            PopoverHitAction::DropdownTextStyleCmd(900 + w),
                            p.current_outline_width == w,
                        )
                    })
                    .collect(),
            ));
            if curved {
                rows.push(row(
                    i18n.tr("显示曲线底线", "Show Curve Line"),
                    PopoverHitAction::DropdownTextStyleCmd(70),
                    p.current_curved_text_show_path,
                ));
                let path_ls_idx = rows.len();
                rows.push(parent_row(
                    i18n.tr("底线线型", "Curve Line Style"),
                    path_ls_idx,
                    vec![
                        (
                            i18n.tr("实线", "Solid"),
                            PopoverHitAction::DropdownTextStyleCmd(800),
                            p.current_curved_text_path_style == LineStyle::Solid,
                        ),
                        (
                            i18n.tr("长虚线", "Dashed"),
                            PopoverHitAction::DropdownTextStyleCmd(801),
                            p.current_curved_text_path_style == LineStyle::Dashed,
                        ),
                        (
                            i18n.tr("点虚线", "Dotted"),
                            PopoverHitAction::DropdownTextStyleCmd(802),
                            p.current_curved_text_path_style == LineStyle::Dotted,
                        ),
                        (
                            i18n.tr("点划线", "Dash-Dot"),
                            PopoverHitAction::DropdownTextStyleCmd(803),
                            p.current_curved_text_path_style == LineStyle::DashDot,
                        ),
                    ],
                ));
                rows.push(row(
                    i18n.tr("显示端点圆点", "Show Endpoint Dots"),
                    PopoverHitAction::DropdownTextStyleCmd(71),
                    p.current_curved_text_show_end_dots,
                ));
            } else {
                let border_ls_idx = rows.len();
                rows.push(parent_row(
                    i18n.tr("外框线型", "Box Border Style"),
                    border_ls_idx,
                    vec![
                        (
                            i18n.tr("实线", "Solid"),
                            PopoverHitAction::DropdownTextStyleCmd(500),
                            p.current_text_box_border_style == LineStyle::Solid,
                        ),
                        (
                            i18n.tr("长虚线", "Dashed"),
                            PopoverHitAction::DropdownTextStyleCmd(501),
                            p.current_text_box_border_style == LineStyle::Dashed,
                        ),
                        (
                            i18n.tr("点虚线", "Dotted"),
                            PopoverHitAction::DropdownTextStyleCmd(502),
                            p.current_text_box_border_style == LineStyle::Dotted,
                        ),
                        (
                            i18n.tr("点划线", "Dash-Dot"),
                            PopoverHitAction::DropdownTextStyleCmd(503),
                            p.current_text_box_border_style == LineStyle::DashDot,
                        ),
                    ],
                ));
                let border_w_idx = rows.len();
                rows.push(parent_row(
                    i18n.tr("外框粗细", "Box Border Width"),
                    border_w_idx,
                    vec![1, 2, 3, 5]
                        .into_iter()
                        .map(|bw| {
                            (
                                format!("{bw} px"),
                                PopoverHitAction::DropdownTextStyleCmd(600 + bw),
                                (p.current_text_box_border_width - bw as f32).abs() < 0.5,
                            )
                        })
                        .collect(),
                ));
                let rad_idx = rows.len();
                rows.push(parent_row(
                    i18n.tr("外框圆角", "Box Radius"),
                    rad_idx,
                    vec![0, 4, 8, 12]
                        .into_iter()
                        .map(|r| {
                            (
                                format!("{r} px"),
                                PopoverHitAction::DropdownTextStyleCmd(400 + r),
                                (p.current_text_box_corner_radius - r as f32).abs() < 0.5,
                            )
                        })
                        .collect(),
                ));
            }
        }
        DropdownType::ArrowAppearancePanel => {
            rows.push(row(
                i18n.tr("柔和投影", "Soft Drop Shadow"),
                PopoverHitAction::DropdownArrowAppearanceCmd(10),
                p.current_arrow_shadow,
            ));
            rows.push(row(
                i18n.tr("箭头外描边", "Arrow Outline"),
                PopoverHitAction::DropdownArrowAppearanceCmd(11),
                p.current_arrow_outline_width > 0,
            ));
            let w_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("描边粗细", "Outline Width"),
                w_idx,
                vec![1, 2, 3, 4]
                    .into_iter()
                    .map(|w| {
                        (
                            format!("{w} px"),
                            PopoverHitAction::DropdownArrowAppearanceCmd(200 + w),
                            p.current_arrow_outline_width == w,
                        )
                    })
                    .collect(),
            ));
            let c_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("描边颜色", "Outline Color"),
                c_idx,
                [
                    (300, i18n.tr("纯白", "White"), MarkupColor::WHITE),
                    (301, i18n.tr("纯黑", "Black"), MarkupColor::BLACK),
                    (302, i18n.tr("红色", "Red"), MarkupColor::RED),
                    (303, i18n.tr("橙色", "Orange"), MarkupColor::ORANGE),
                    (304, i18n.tr("黄色", "Yellow"), MarkupColor::YELLOW),
                    (305, i18n.tr("绿色", "Green"), MarkupColor::GREEN),
                    (306, i18n.tr("蓝色", "Blue"), MarkupColor::BLUE),
                ]
                .into_iter()
                .map(|(cid, lbl, col)| {
                    (
                        lbl,
                        PopoverHitAction::DropdownArrowAppearanceCmd(cid),
                        p.current_arrow_outline_color.r == col.r
                            && p.current_arrow_outline_color.g == col.g
                            && p.current_arrow_outline_color.b == col.b,
                    )
                })
                .collect(),
            ));
        }
        DropdownType::BeautyShellStyle => {
            for (st, zh, en) in [
                (BeautyShellStyle::Canvas, "画布衬底", "Canvas Backdrop"),
                (BeautyShellStyle::MacOsWindow, "macOS 窗口", "macOS Window"),
                (BeautyShellStyle::MinimalFrame, "极简边影", "Minimal Frame"),
                (BeautyShellStyle::TornEdge, "撕裂边缘", "Torn Edge"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownBeautyStyle(st),
                    ov.beauty_shell.style == st,
                ));
            }
        }
        DropdownType::BeautyShellMacTheme => {
            for (th, zh, en) in [
                (BeautyMacTheme::Auto, "自动适配内容", "Auto Match"),
                (BeautyMacTheme::Light, "浅色顶栏", "Light Title Bar"),
                (BeautyMacTheme::Dark, "深色顶栏", "Dark Title Bar"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownBeautyMacTheme(th),
                    ov.beauty_shell.mac_theme == th,
                ));
            }
        }
        DropdownType::BeautyShellBg => {
            for bg in [
                BeautyBackgroundType::StudioSlate,
                BeautyBackgroundType::PaperChalk,
                BeautyBackgroundType::SilkMist,
                BeautyBackgroundType::MidnightGraphite,
                BeautyBackgroundType::PureMinimal,
                BeautyBackgroundType::AiryGlacier,
                BeautyBackgroundType::DuskMountains,
                BeautyBackgroundType::MistyLakeDawn,
            ] {
                rows.push(row(
                    beauty_bg_label(bg, is_zh).to_string(),
                    PopoverHitAction::DropdownBeautyBg(bg),
                    ov.beauty_shell.bg_type == bg,
                ));
            }
        }
        DropdownType::BeautyShellPadding => {
            has_padding_slider = true;
            for (val, lbl) in [
                (BEAUTY_PADDING_AUTO, i18n.tr("智能留白 (按画幅)", "Auto Padding")),
                (0, i18n.tr("0 px (无留白)", "0 px (None)")),
                (4, "4 px".to_string()),
                (6, "6 px".to_string()),
                (12, "12 px".to_string()),
                (16, "16 px".to_string()),
                (24, "24 px".to_string()),
                (32, "32 px".to_string()),
                (48, "48 px".to_string()),
                (64, "64 px".to_string()),
            ] {
                rows.push(row(
                    lbl,
                    PopoverHitAction::DropdownBeautyPadding(val),
                    ov.beauty_shell.padding == val,
                ));
            }
        }
        DropdownType::BeautyShellRadius => {
            for r in [0.0f32, 8.0, 10.0, 12.0, 16.0, 24.0, 32.0] {
                rows.push(row(
                    format!("{} px", r as i32),
                    PopoverHitAction::DropdownBeautyRadius(r),
                    (ov.beauty_shell.corner_radius - r).abs() < 0.5,
                ));
            }
        }
        DropdownType::BeautyShellTornEdges => {
            let mask = normalize_beauty_torn_edges_mask(ov.beauty_shell.torn_edges_mask);
            for (m, zh, en) in [
                (BEAUTY_TORN_BOTTOM, "底边撕裂", "Bottom Edge"),
                (BEAUTY_TORN_TOP | BEAUTY_TORN_BOTTOM, "上下撕裂", "Top & Bottom"),
                (BEAUTY_TORN_LEFT | BEAUTY_TORN_RIGHT, "左右撕裂", "Left & Right"),
                (BEAUTY_TORN_ALL, "四边撕裂", "All 4 Edges"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownBeautyTornMask(m),
                    mask == m,
                ));
            }
            for (bit, zh, en) in [
                (BEAUTY_TORN_TOP, "切换: 顶边", "Toggle: Top"),
                (BEAUTY_TORN_BOTTOM, "切换: 底边", "Toggle: Bottom"),
                (BEAUTY_TORN_LEFT, "切换: 左边", "Toggle: Left"),
                (BEAUTY_TORN_RIGHT, "切换: 右边", "Toggle: Right"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownBeautyTornEdgeToggle(bit),
                    (mask & bit) != 0,
                ));
            }
        }
        DropdownType::BeautyShellMinimalStyle => {
            for (b, s, zh, en) in [
                (true, true, "边框 + 柔影", "Border + Shadow"),
                (true, false, "仅发丝边框", "Border Only"),
                (false, true, "仅透明柔影", "Shadow Only"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownBeautyMinimalStyle(b, s),
                    ov.beauty_shell.minimal_frame_border == b
                        && ov.beauty_shell.minimal_frame_show_shadow == s,
                ));
            }
        }
        DropdownType::RecordScopePicker
        | DropdownType::RecordWindowPicker
        | DropdownType::RecordMonitorPicker => {
            for (idx, zh, en) in [
                (0usize, "区域录制", "Region Capture"),
                (1, "独立窗口录制 (WGC)", "Window Capture (WGC)"),
                (2, "全屏录制", "Full Screen Capture"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownRecordScope(idx),
                    ov.record_scope_idx % 3 == idx,
                ));
            }
        }
        DropdownType::RecordFormat => {
            for (idx, lbl) in [(0usize, "MP4 (H.264)"), (1, "MP4 (HEVC)"), (2, "WebM"), (3, "GIF")] {
                rows.push(row(
                    lbl.to_string(),
                    PopoverHitAction::DropdownRecordFormat(idx),
                    ov.record_format_idx == idx,
                ));
            }
        }
        DropdownType::RecordFps => {
            for fps in [15u32, 24, 30, 60] {
                rows.push(row(
                    format!("{fps} fps"),
                    PopoverHitAction::DropdownRecordFps(fps),
                    ov.record_fps == fps,
                ));
            }
        }
        DropdownType::RecordQuality => {
            for (mbps, zh, en) in [
                (4u32, "标清 (4 Mbps)", "Standard (4 Mbps)"),
                (8, "高清 (8 Mbps)", "High (8 Mbps)"),
                (16, "超清 (16 Mbps)", "Ultra (16 Mbps)"),
                (24, "无损母版 (24 Mbps)", "Master (24 Mbps)"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownRecordQuality(mbps),
                    ov.record_bitrate_mbps == mbps,
                ));
            }
        }
        DropdownType::RecordClickEffect => {
            let cur_mode = if !ov.record_studio_mode {
                0
            } else if ov.record_zoom_effect_mode != 0 && ov.record_show_click_effects {
                3
            } else if ov.record_zoom_effect_mode != 0 {
                2
            } else if ov.record_show_click_effects {
                1
            } else {
                0
            };
            for (mode, zh, en) in [
                (0i32, "关闭特效", "Effects Off"),
                (1, "仅点击波纹", "Click Ripple Only"),
                (2, "仅自动运镜", "Auto Zoom Only"),
                (3, "波纹 + 自动运镜", "Ripple + Auto Zoom"),
            ] {
                rows.push(row(
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownRecordClickEffect(mode),
                    cur_mode == mode,
                ));
            }
        }
        DropdownType::RecordMicSource => {
            let cur_id = ov.record_mic_device_id.as_str();
            for (id, lbl) in [
                ("", i18n.tr("系统默认麦克风", "System Default Microphone")),
                ("communications", i18n.tr("默认通信设备", "Default Communications Device")),
            ] {
                rows.push(row(
                    lbl.clone(),
                    PopoverHitAction::DropdownRecordMicSource(id.to_string(), lbl),
                    cur_id == id,
                ));
            }
        }
        DropdownType::RecordMoreSettings => {
            let zoom_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("自动运镜模式", "Auto Zoom Mode"),
                zoom_idx,
                vec![
                    (
                        i18n.tr("关闭", "Off"),
                        PopoverHitAction::DropdownRecordMoreSetting(100),
                        ov.record_zoom_effect_mode == 0,
                    ),
                    (
                        i18n.tr("2D 平滑运镜", "2D Smooth Zoom"),
                        PopoverHitAction::DropdownRecordMoreSetting(101),
                        ov.record_zoom_effect_mode == 1,
                    ),
                    (
                        i18n.tr("3D 景深运镜", "3D Depth Motion"),
                        PopoverHitAction::DropdownRecordMoreSetting(102),
                        ov.record_zoom_effect_mode == 2,
                    ),
                ],
            ));
            let cd_idx = rows.len();
            rows.push(parent_row(
                i18n.tr("录制倒计时", "Countdown"),
                cd_idx,
                vec![
                    (
                        i18n.tr("无倒计时", "Off"),
                        PopoverHitAction::DropdownRecordMoreSetting(200),
                        ov.record_countdown_sec == 0,
                    ),
                    (
                        i18n.tr("3 秒", "3 seconds"),
                        PopoverHitAction::DropdownRecordMoreSetting(203),
                        ov.record_countdown_sec == 3,
                    ),
                    (
                        i18n.tr("5 秒", "5 seconds"),
                        PopoverHitAction::DropdownRecordMoreSetting(205),
                        ov.record_countdown_sec == 5,
                    ),
                ],
            ));
            rows.push(row(
                i18n.tr("隐藏桌面图标", "Hide Desktop Icons"),
                PopoverHitAction::DropdownRecordMoreSetting(301),
                ov.record_hide_desktop_icons,
            ));
            rows.push(row(
                i18n.tr("隐藏系统任务栏", "Hide Taskbar"),
                PopoverHitAction::DropdownRecordMoreSetting(302),
                ov.record_hide_taskbar,
            ));
            rows.push(row(
                i18n.tr("打字自动运镜", "Auto Zoom on Typing"),
                PopoverHitAction::DropdownRecordMoreSetting(303),
                ov.record_typing_auto_zoom,
            ));
            rows.push(row(
                i18n.tr("麦克风人声降噪", "Mic Noise Suppression"),
                PopoverHitAction::DropdownRecordMoreSetting(304),
                ov.record_voice_enhance,
            ));
            rows.push(row(
                i18n.tr("仅录目标窗口声音", "Target App Audio Only"),
                PopoverHitAction::DropdownRecordMoreSetting(305),
                ov.record_target_app_audio_only,
            ));
        }
        DropdownType::None => {}
    }

    let pad = 8.0 * scale;
    let item_h = if kind == DropdownType::BeautyShellPadding {
        24.0 * scale
    } else {
        30.0 * scale
    };
    let gap = 2.0 * scale;
    let w = match kind {
        DropdownType::TextFontFamily
        | DropdownType::TextStylePanel
        | DropdownType::RecordMoreSettings => 204.0 * scale,
        DropdownType::BeautyShellPadding => 196.0 * scale,
        _ => 176.0 * scale,
    };
    let slider_extra = if has_padding_slider { 44.0 * scale } else { 0.0 };
    let h = pad * 2.0
        + (rows.len().max(1) as f32) * item_h
        + (rows.len().saturating_sub(1) as f32) * gap
        + slider_extra;

    let main_pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );

    let mut hits = Vec::new();
    let mut child_pr: Option<PopupRect> = None;

    for (idx, r) in rows.iter().enumerate() {
        let iy = main_pr.top + pad + (idx as f32) * (item_h + gap);
        let item_rc = RectF::from_xywh(main_pr.left + pad, iy, w - pad * 2.0, item_h);
        let mut h_item = PopoverHitItem::simple(item_rc, r.action.clone(), r.label.clone(), r.selected);
        h_item.has_submenu_arrow = r.has_child;
        hits.push(h_item);

        // 若该父项正处于级联展开态，构建向右（或屏边翻转向左）贴靠的二级子菜单
        if r.has_child && active_parent_index == Some(idx) && !r.children.is_empty() {
            let cw = 152.0 * scale;
            let ch = pad * 2.0
                + (r.children.len() as f32) * item_h
                + (r.children.len().saturating_sub(1) as f32) * gap;
            let right_x = main_pr.right + 4.0 * scale;
            let cx = if right_x + cw <= mon.bounds.right - 8.0 * scale {
                right_x
            } else {
                (main_pr.left - cw - 4.0 * scale).max(mon.bounds.left + 8.0 * scale)
            };
            let cy = (iy - pad).clamp(
                mon.bounds.top + 8.0 * scale,
                (mon.bounds.bottom - ch - 8.0 * scale).max(mon.bounds.top + 8.0 * scale),
            );
            let c_rect = PopupRect::new(cx, cy, cx + cw, cy + ch);
            child_pr = Some(c_rect);
            for (c_idx, (c_lbl, c_act, c_sel)) in r.children.iter().enumerate() {
                let c_y = cy + pad + (c_idx as f32) * (item_h + gap);
                let mut ci = PopoverHitItem::simple(
                    RectF::from_xywh(cx + pad, c_y, cw - pad * 2.0, item_h),
                    c_act.clone(),
                    c_lbl.clone(),
                    *c_sel,
                );
                ci.child_of_parent = Some(idx);
                hits.push(ci);
            }
        }
    }

    if has_padding_slider {
        let sy = main_pr.bottom - 34.0 * scale;
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(main_pr.left + 12.0 * scale, sy, w - 24.0 * scale, 24.0 * scale),
            PopoverHitAction::DropdownBeautyPaddingSlider { min: 0, max: 96 },
            format!("{}px", ov.beauty_shell.padding.clamp(0, 96)),
            false,
        ));
    }

    (main_pr, child_pr, hits)
}

/// 构建 `SubmenuPopup`（线型 5 种 / 箭头 8 种 / 起点 10 端点 / 终点 10 端点 + 兼容旧变体）。
pub fn layout_submenu_popup(
    ov: &CaptureOverlayMultiMonitor,
    kind: SubmenuKind,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let p = ov.effective_preferences_for_ui();

    let mut entries: Vec<(String, PopoverHitAction, bool)> = Vec::new();
    match kind {
        SubmenuKind::LineStyle => {
            for (ls, zh, en) in [
                (LineStyle::Solid, "实线", "Solid"),
                (LineStyle::Dashed, "长虚线", "Dashed"),
                (LineStyle::Dotted, "点虚线", "Dotted"),
                (LineStyle::DashDot, "点划线", "Dash-Dot"),
                (LineStyle::Wavy, "波浪线", "Wavy"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownLineStyle(ls),
                    p.current_line_style == ls,
                ));
            }
        }
        SubmenuKind::ArrowStyle => {
            for (st, zh, en) in [
                (ArrowStyle::Standard, "标准箭头", "Standard"),
                (ArrowStyle::Thin, "细线箭头", "Thin"),
                (ArrowStyle::Tech, "燕尾箭头", "Stealth"),
                (ArrowStyle::DoubleEnded, "双向箭头", "Double"),
                (ArrowStyle::SweepFade, "渐隐弧箭", "Sweep Fade"),
                (ArrowStyle::CubicRibbon, "丝带曲线", "S-Curve Ribbon"),
                (ArrowStyle::HollowTapered, "空心锥形", "Hollow Tapered"),
                (ArrowStyle::SolidTapered, "实心锥形", "Solid Tapered"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    PopoverHitAction::DropdownArrowStyle(st),
                    p.current_arrow_style == st,
                ));
            }
        }
        SubmenuKind::StartCapStyle | SubmenuKind::EndCapStyle => {
            let is_start = kind == SubmenuKind::StartCapStyle;
            let cur_cap = if is_start { p.current_start_cap } else { p.current_end_cap };
            for (cap, zh, en) in [
                (LineCapStyle::None, "无端点", "None"),
                (LineCapStyle::OpenArrow, "细线箭头", "Open Arrow"),
                (LineCapStyle::SolidTriangle, "实心三角", "Solid Triangle"),
                (LineCapStyle::HollowTriangle, "空心三角", "Hollow Triangle"),
                (LineCapStyle::StealthArrow, "燕尾箭头", "Stealth Arrow"),
                (LineCapStyle::SolidCircle, "实心圆点", "Solid Circle"),
                (LineCapStyle::HollowCircle, "空心圆环", "Hollow Circle"),
                (LineCapStyle::SolidDiamond, "实心菱形", "Solid Diamond"),
                (LineCapStyle::HollowDiamond, "空心菱形", "Hollow Diamond"),
                (LineCapStyle::BarStop, "截止竖线", "Bar Stop"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    if is_start {
                        PopoverHitAction::DropdownStartCap(cap)
                    } else {
                        PopoverHitAction::DropdownEndCap(cap)
                    },
                    cur_cap == cap,
                ));
            }
        }
        SubmenuKind::Shapes => {
            for (tool, zh, en) in [
                (MarkupTool::Rectangle, "矩形框", "Rectangle"),
                (MarkupTool::Ellipse, "椭圆", "Ellipse"),
                (MarkupTool::Line, "直线", "Line"),
                (MarkupTool::Spotlight, "聚光灯", "Spotlight"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    PopoverHitAction::SubmenuSelectTool(tool),
                    ov.active_tool == Some(tool),
                ));
            }
        }
        SubmenuKind::Privacy => {
            for (tool, zh, en) in [
                (MarkupTool::Mosaic, "马赛克", "Mosaic"),
                (MarkupTool::Blur, "高斯模糊", "Gaussian Blur"),
                (MarkupTool::Inpaint, "智能消除", "Inpaint"),
                (MarkupTool::Eraser, "橡皮擦", "Eraser"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    PopoverHitAction::SubmenuSelectTool(tool),
                    ov.active_tool == Some(tool),
                ));
            }
        }
        _ => {
            for (tool, zh, en) in [
                (MarkupTool::Text, "文字标注", "Text"),
                (MarkupTool::CurvedText, "曲线文字", "Curved Text"),
                (MarkupTool::TextReplace, "无痕改字", "Text Replace"),
            ] {
                entries.push((
                    i18n.tr(zh, en),
                    PopoverHitAction::SubmenuSelectTool(tool),
                    ov.active_tool == Some(tool),
                ));
            }
        }
    }

    let pad = 8.0 * scale;
    let item_h = 29.0 * scale;
    let gap = 3.0 * scale;
    let w = 166.0 * scale;
    let h = pad * 2.0
        + (entries.len().max(1) as f32) * item_h
        + (entries.len().saturating_sub(1) as f32) * gap;
    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let hits = entries
        .into_iter()
        .enumerate()
        .map(|(i, (lbl, act, sel))| {
            let iy = pr.top + pad + (i as f32) * (item_h + gap);
            PopoverHitItem::simple(
                RectF::from_xywh(pr.left + pad, iy, w - pad * 2.0, item_h),
                act,
                lbl,
                sel,
            )
        })
        .collect();
    (pr, hits)
}

/// 构建 `SliderPopup` 布局与当前值规格。
pub fn slider_popup_spec(ov: &CaptureOverlayMultiMonitor, kind: SliderPopupType) -> (String, f32, f32, f32, &'static str) {
    let i18n = OverlayI18n::global();
    let p = ov.effective_preferences_for_ui();
    match kind {
        SliderPopupType::SelectionCornerRadius => {
            let cur = if ov.beauty_shell.enabled {
                ov.beauty_shell.corner_radius
            } else {
                ov.scene.corner_radius
            };
            (
                if ov.beauty_shell.enabled {
                    i18n.tr("外壳圆角半径", "Shell Radius")
                } else {
                    i18n.tr("选区圆角半径", "Selection Radius")
                },
                0.0,
                if ov.beauty_shell.enabled { 32.0 } else { 80.0 },
                cur,
                "px",
            )
        }
        SliderPopupType::CornerRadius => (
            i18n.tr("标注圆角", "Corner Radius"),
            0.0,
            40.0,
            p.current_element_corner_radius,
            "px",
        ),
        SliderPopupType::SpotlightDim => (
            i18n.tr("聚光灯暗化", "Spotlight Dim"),
            15.0,
            85.0,
            (p.current_spotlight_dim_alpha * 100.0).round(),
            "%",
        ),
        SliderPopupType::TextFontSize => (
            i18n.tr("文字字号", "Font Size"),
            10.0,
            144.0,
            p.family_text.stroke_width.clamp(10, 144) as f32,
            "px",
        ),
        SliderPopupType::OutlineWidth => (
            i18n.tr("描边粗细", "Outline Width"),
            0.0,
            12.0,
            p.current_outline_width.clamp(0, 12) as f32,
            "px",
        ),
        SliderPopupType::MosaicBlockSize => (
            if ov.active_tool == Some(MarkupTool::Blur) || p.current_mosaic_type == 1 {
                i18n.tr("模糊强度", "Blur Strength")
            } else {
                i18n.tr("马赛克粒度", "Mosaic Size")
            },
            2.0,
            32.0,
            p.current_stroke_width.clamp(2, 32) as f32,
            "px",
        ),
        _ => {
            let (title, max_w) = match ov.active_tool {
                Some(MarkupTool::Number) => (i18n.tr("序号尺寸", "Badge Size"), 28.0),
                Some(MarkupTool::Magnifier) => (i18n.tr("镜框粗细", "Rim Width"), 12.0),
                Some(MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse) => {
                    (i18n.tr("边框粗细", "Border Width"), 12.0)
                }
                Some(MarkupTool::Watermark) => (i18n.tr("水印大小", "Watermark Size"), 28.0),
                _ => (i18n.tr("线条粗细", "Stroke Width"), 28.0),
            };
            (
                title,
                1.0,
                max_w,
                (p.current_stroke_width as f32).clamp(1.0, max_w),
                "px",
            )
        }
    }
}

pub fn layout_slider_popup(
    ov: &CaptureOverlayMultiMonitor,
    kind: SliderPopupType,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let (_, min_v, max_v, cur_v, unit) = slider_popup_spec(ov, kind);
    let w = 216.0 * scale;
    let h = 80.0 * scale;
    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let track_rc = RectF::from_xywh(
        pr.left + 12.0 * scale,
        pr.top + 38.0 * scale,
        w - 24.0 * scale,
        24.0 * scale,
    );
    let hits = vec![PopoverHitItem::simple(
        track_rc,
        PopoverHitAction::SliderTrack {
            kind,
            min: min_v,
            max: max_v,
        },
        format!("{}{}", cur_v.round() as i32, unit),
        false,
    )];
    (pr, hits)
}

/// 绘制下拉菜单（含级联二级子菜单面板与内嵌滑块）或子菜单内容。
#[allow(clippy::too_many_arguments)]
pub fn draw_dropdown_or_submenu_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    child_rect: Option<PopupRect>,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
    gp_style: &GlassPanelStyle,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) {
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };

    if let Some(cr) = child_rect
        && cr.is_valid()
    {
        draw_glass_panel(
            rt,
            to_local(cr.into()),
            10.5 * scale,
            gp_style,
            palette,
            backdrop,
            caps.transparency_enabled,
        );
    }

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        if let PopoverHitAction::DropdownBeautyPaddingSlider { min, max } = h.action {
            draw_popover_divider_themed_d2d(
                rt,
                local_rc.left,
                local_rc.right,
                local_rc.top - 5.0 * scale,
                scale,
                palette,
            );
            let cur = ov.beauty_shell.padding.clamp(min, max);
            let ratio = ((cur - min) as f32 / (max - min).max(1) as f32).clamp(0.0, 1.0);
            draw_polished_slider_d2d(rt, local_rc, ratio, hovered, scale, palette);
            continue;
        }

        if h.is_selected {
            draw_selected_row_chrome_d2d(rt, local_rc, 6.0 * scale, scale, palette);
        } else if hovered
            && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
        {
            unsafe {
                rt.FillRoundedRectangle(
                    &rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale),
                    &br,
                );
            }
        }
        let fg = if h.is_selected {
            palette.accent_text
        } else if hovered {
            palette.primary_text
        } else {
            palette.secondary_text
        };

        let mut text_left = local_rc.left + 10.0 * scale;
        match &h.action {
            PopoverHitAction::DropdownLineStyle(ls) => {
                let p_rc = RectF::from_xywh(
                    local_rc.left + 6.0 * scale,
                    local_rc.top + 4.0 * scale,
                    36.0 * scale,
                    local_rc.height() - 8.0 * scale,
                );
                draw_line_style_preview_d2d(gfx, rt, p_rc, *ls, scale, fg);
                text_left = local_rc.left + 48.0 * scale;
            }
            PopoverHitAction::DropdownArrowStyle(st) => {
                let p_rc = RectF::from_xywh(
                    local_rc.left + 6.0 * scale,
                    local_rc.top + 3.0 * scale,
                    34.0 * scale,
                    local_rc.height() - 6.0 * scale,
                );
                draw_arrow_style_preview_d2d(gfx, rt, p_rc, *st, scale, fg);
                text_left = local_rc.left + 46.0 * scale;
            }
            PopoverHitAction::DropdownStartCap(cap) | PopoverHitAction::DropdownEndCap(cap) => {
                let is_start = matches!(h.action, PopoverHitAction::DropdownStartCap(_));
                let p_rc = RectF::from_xywh(
                    local_rc.left + 6.0 * scale,
                    local_rc.top + 3.0 * scale,
                    36.0 * scale,
                    local_rc.height() - 6.0 * scale,
                );
                draw_line_cap_preview_d2d(gfx, rt, p_rc, *cap, is_start, scale, fg);
                text_left = local_rc.left + 48.0 * scale;
            }
            PopoverHitAction::DropdownBeautyBg(bg_ty) => {
                let sw = RectF::from_xywh(
                    local_rc.left + 8.0 * scale,
                    local_rc.top + (local_rc.height() - 16.0 * scale) * 0.5,
                    16.0 * scale,
                    16.0 * scale,
                );
                let orb_cx = (sw.left + sw.right) * 0.5;
                let orb_cy = (sw.top + sw.bottom) * 0.5;
                let orb_r = sw.width().min(sw.height()) * 0.5;
                draw_beauty_bg_swatch_d2d(rt, orb_cx, orb_cy, orb_r, *bg_ty, palette.is_dark);
                if h.is_selected
                    && let Ok(rb) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(if palette.is_high_contrast { palette.accent_border } else { palette.accent }),
                            None,
                        )
                    }
                {
                    unsafe {
                        rt.DrawEllipse(
                            &t3k_graphics::d2d_ellipse(PointF::new(orb_cx, orb_cy), orb_r + 1.8 * scale, orb_r + 1.8 * scale),
                            &rb,
                            (1.5 * scale).max(1.3),
                            None,
                        );
                    }
                }
                text_left = local_rc.left + 32.0 * scale;
            }
            PopoverHitAction::DropdownBeautyStyle(st) => {
                let p_rc = RectF::from_xywh(
                    local_rc.left + 7.0 * scale,
                    local_rc.top + 5.0 * scale,
                    20.0 * scale,
                    local_rc.height() - 10.0 * scale,
                );
                draw_beauty_style_preview_d2d(rt, p_rc, *st, scale, fg);
                text_left = local_rc.left + 34.0 * scale;
            }
            PopoverHitAction::DropdownMagnifierStyle(st) => {
                let p_rc = RectF::from_xywh(
                    local_rc.left + 6.0 * scale,
                    local_rc.top + 4.0 * scale,
                    24.0 * scale,
                    local_rc.height() - 8.0 * scale,
                );
                draw_magnifier_style_preview_d2d(gfx, rt, p_rc, *st, scale, fg);
                text_left = local_rc.left + 36.0 * scale;
            }
            PopoverHitAction::SubmenuSelectTool(tool) => {
                let icon = match tool {
                    MarkupTool::Rectangle | MarkupTool::RoundedRectangle => VectorIconId::ToolRectangle,
                    MarkupTool::Ellipse => VectorIconId::ToolEllipse,
                    MarkupTool::Line | MarkupTool::DashedLine => VectorIconId::ToolLine,
                    MarkupTool::Spotlight => VectorIconId::ToolSpotlight,
                    MarkupTool::Mosaic => VectorIconId::ToolMosaic,
                    MarkupTool::Blur => VectorIconId::ToolBlur,
                    MarkupTool::Inpaint => VectorIconId::ToolInpaint,
                    MarkupTool::Eraser => VectorIconId::ToolEraser,
                    MarkupTool::CurvedText => VectorIconId::PropCurvedText,
                    MarkupTool::TextReplace => VectorIconId::TextReplaceEdit,
                    _ => VectorIconId::ToolText,
                };
                let slot = icon_slot_for_optical_size(
                    PointF::new(
                        local_rc.left + 15.0 * scale,
                        (local_rc.top + local_rc.bottom) * 0.5,
                    ),
                    15.0 * scale,
                );
                render_vector_icon_d2d(gfx, rt, icon, slot, fg, None);
                text_left = local_rc.left + 30.0 * scale;
            }
            _ => {}
        }

        let custom_font_family = match &h.action {
            PopoverHitAction::DropdownFontFamily(fam) if !fam.is_empty() => Some(fam.as_str()),
            _ => None,
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &h.label,
            RectF::new(text_left, local_rc.top, local_rc.right - 22.0 * scale, local_rc.bottom),
            fg,
            (12.0 * scale).max(11.8),
            if h.is_selected {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            D2dTextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                ellipsis: true,
                font_family: custom_font_family,
                ..Default::default()
            },
        );

        if h.has_submenu_arrow {
            let slot = icon_slot_for_optical_size(
                PointF::new(
                    local_rc.right - 10.0 * scale,
                    (local_rc.top + local_rc.bottom) * 0.5,
                ),
                11.0 * scale,
            );
            render_vector_icon_d2d(gfx, rt, VectorIconId::UiChevronRight, slot, palette.muted_text, None);
        } else if h.is_selected {
            draw_checkmark_d2d(
                gfx,
                rt,
                local_rc.right - 12.0 * scale,
                (local_rc.top + local_rc.bottom) * 0.5,
                scale * 0.9,
                palette.accent_text,
            );
        }
    }

    // [3.13] 字体下拉列表超过可见行数时在右侧绘制紧凑玻璃滚动条指示滑块
    if matches!(
        ov.active_popup,
        ActiveCapturePopup::DropdownMenu(ref st) if st.kind == DropdownType::TextFontFamily
    ) {
        let total = dropdown_font_total_count();
        if total > DROPDOWN_FONT_VISIBLE_ROWS && !hits.is_empty() {
            let first_local = to_local(hits[0].rect);
            let last_local = to_local(hits[hits.len() - 1].rect);
            let track_top = first_local.top + 2.0 * scale;
            let track_bot = last_local.bottom - 2.0 * scale;
            let track_h = (track_bot - track_top).max(12.0 * scale);
            let track_w = (3.2 * scale).max(2.5);
            let track_x = first_local.right + 2.5 * scale;
            let max_off = total.saturating_sub(DROPDOWN_FONT_VISIBLE_ROWS).max(1);
            let off = ov.dropdown_scroll_offset.min(max_off);
            let thumb_h = (track_h * (DROPDOWN_FONT_VISIBLE_ROWS as f32 / total as f32))
                .clamp(18.0 * scale, track_h);
            let thumb_y = track_top + (track_h - thumb_h) * (off as f32 / max_off as f32);
            let thumb_col = if palette.is_dark {
                ColorF::rgba(1.0, 1.0, 1.0, 0.32)
            } else {
                ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.24)
            };
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(thumb_col), None) } {
                let thumb_rc = RectF::from_xywh(track_x, thumb_y, track_w, thumb_h);
                unsafe {
                    rt.FillRoundedRectangle(
                        &rounded_rect(rect_f_to_d2d(thumb_rc), track_w * 0.5),
                        &br,
                    );
                }
            }
        }
    }
}

/// 绘制 `SliderPopup` 内容。
#[allow(clippy::too_many_arguments)]
pub fn draw_slider_popup_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    kind: SliderPopupType,
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let (title, min_v, max_v, cur_v, unit) = slider_popup_spec(ov, kind);
    let pad = 12.0 * scale;
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &title,
        RectF::new(
            panel_local.left + pad,
            panel_local.top + 8.0 * scale,
            panel_local.right - 66.0 * scale,
            panel_local.top + 30.0 * scale,
        ),
        palette.primary_text,
        (12.2 * scale).max(11.8),
        TextWeight::SemiBold,
        D2dTextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ..Default::default()
        },
    );
    draw_value_badge_d2d(
        gfx,
        rt,
        RectF::from_xywh(
            panel_local.right - pad - 50.0 * scale,
            panel_local.top + 9.0 * scale,
            50.0 * scale,
            20.0 * scale,
        ),
        &format!("{}{}", cur_v.round() as i32, unit),
        scale,
        palette,
    );
    if let Some(h) = hits.first() {
        let local_rc = RectF::new(
            h.rect.left + origin_offset.0,
            h.rect.top + origin_offset.1,
            h.rect.right + origin_offset.0,
            h.rect.bottom + origin_offset.1,
        );
        let ratio = ((cur_v - min_v) / (max_v - min_v).max(1.0)).clamp(0.0, 1.0);
        draw_polished_slider_d2d(rt, local_rc, ratio, h.rect.contains_point(cursor_pt), scale, palette);
    }
    let i18n = OverlayI18n::global();
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &i18n.tr("也可以用滚轮微调", "Scroll wheel also adjusts"),
        RectF::new(
            panel_local.left + pad,
            panel_local.bottom - 20.0 * scale,
            panel_local.right - pad,
            panel_local.bottom - 2.0 * scale,
        ),
        palette.muted_text,
        (11.8 * scale).max(11.8),
        TextWeight::Medium,
        D2dTextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ..Default::default()
        },
    );
}

/// 悬停更新：驱动级联子菜单自动展开 + 美化外壳悬停实时预览（移出自动还原）。
pub fn handle_dropdown_hover_update(
    ov: &mut CaptureOverlayMultiMonitor,
    hits: &[PopoverHitItem],
    pt: PointF,
) -> bool {
    let ActiveCapturePopup::DropdownMenu(state) = ov.active_popup.clone() else {
        return false;
    };
    let mut changed = false;

    // 1. 级联父项悬停自动展开子菜单
    if let Some(hit) = hits.iter().find(|h| h.rect.contains_point(pt)) {
        match &hit.action {
            PopoverHitAction::DropdownCascadingParent { parent_idx, .. } => {
                if ov.dropdown_active_parent_idx != Some(*parent_idx) {
                    ov.dropdown_active_parent_idx = Some(*parent_idx);
                    changed = true;
                }
            }
            _ if hit.child_of_parent.is_none() && ov.dropdown_active_parent_idx.is_some() => {
                ov.dropdown_active_parent_idx = None;
                changed = true;
            }
            _ => {}
        }

        // 2. 美化外壳悬停实时预览（先保存原值至 beauty_preview_backup）
        let is_beauty_dd = matches!(
            state.kind,
            DropdownType::BeautyShellStyle
                | DropdownType::BeautyShellBg
                | DropdownType::BeautyShellMacTheme
                | DropdownType::BeautyShellPadding
                | DropdownType::BeautyShellRadius
                | DropdownType::BeautyShellTornEdges
                | DropdownType::BeautyShellMinimalStyle
        );
        if is_beauty_dd {
            if ov.beauty_preview_backup.is_none() {
                ov.beauty_preview_backup = Some(ov.beauty_shell.clone());
            }
            match hit.action {
                PopoverHitAction::DropdownBeautyStyle(st) if ov.beauty_shell.style != st => {
                    ov.beauty_shell.style = st;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyBg(bg) if ov.beauty_shell.bg_type != bg => {
                    ov.beauty_shell.bg_type = bg;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyMacTheme(th) if ov.beauty_shell.mac_theme != th => {
                    ov.beauty_shell.mac_theme = th;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyPadding(pad) if ov.beauty_shell.padding != pad => {
                    ov.beauty_shell.padding = pad;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyRadius(rad)
                    if (ov.beauty_shell.corner_radius - rad).abs() > 0.1 =>
                {
                    ov.beauty_shell.corner_radius = rad;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyTornMask(mask)
                    if ov.beauty_shell.torn_edges_mask != mask =>
                {
                    ov.beauty_shell.torn_edges_mask = mask;
                    changed = true;
                }
                PopoverHitAction::DropdownBeautyMinimalStyle(b, s)
                    if ov.beauty_shell.minimal_frame_border != b
                        || ov.beauty_shell.minimal_frame_show_shadow != s =>
                {
                    ov.beauty_shell.minimal_frame_border = b;
                    ov.beauty_shell.minimal_frame_show_shadow = s;
                    changed = true;
                }
                _ => {}
            }
        }
    } else if let Some(ref backup) = ov.beauty_preview_backup
        && ov.beauty_shell != *backup
    {
        ov.beauty_shell = backup.clone();
        changed = true;
    }

    changed
}

/// 提交下拉菜单 / 子菜单 / 滑块点击。
pub fn apply_dropdown_or_slider_action(
    ov: &mut CaptureOverlayMultiMonitor,
    action: &PopoverHitAction,
    hit_rect: RectF,
    click_x: f32,
) -> PopupClickOutcome {
    let i18n = OverlayI18n::global();
    match action {
        PopoverHitAction::DropdownCascadingParent { parent_idx, .. } => {
            ov.dropdown_active_parent_idx = Some(*parent_idx);
            return PopupClickOutcome::Consumed;
        }
        PopoverHitAction::DropdownLineStyle(ls) => {
            apply_user_pref_edit(ov, false, |p| p.current_line_style = *ls);
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownArrowStyle(st) => {
            apply_user_pref_edit(ov, false, |p| p.current_arrow_style = *st);
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownStartCap(cap) => {
            apply_user_pref_edit(ov, false, |p| p.current_start_cap = *cap);
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownEndCap(cap) => {
            apply_user_pref_edit(ov, false, |p| p.current_end_cap = *cap);
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownShapeMode(tool) => {
            ov.select_markup_tool(*tool);
        }
        PopoverHitAction::DropdownNumberFormat(fmt) => {
            // D-08 / D-23：保留已选中序号并同步更新格式，同时置脏触发防抖落盘
            apply_user_pref_edit(ov, false, |p| {
                p.current_number_format = *fmt;
                p.current_number_hide_label = false;
            });
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownNumberHideLabelToggle => {
            let next = !ov.effective_preferences_for_ui().current_number_hide_label;
            apply_user_pref_edit(ov, false, |p| p.current_number_hide_label = next);
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownMagnifierStyle(st) => {
            apply_user_pref_edit(ov, false, |p| {
                p.current_magnifier_callout_style = *st;
                p.magnifier_callout_mode = true;
            });
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownFontFamily(fam) => {
            apply_user_pref_edit(ov, false, |p| p.current_text_font_family = fam.clone());
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownTextStyleCmd(id) => {
            let keep_open = apply_text_style_panel_cmd(ov, *id);
            if !keep_open {
                ov.close_all_popups(false);
            }
        }
        PopoverHitAction::DropdownArrowAppearanceCmd(id) => {
            apply_arrow_appearance_cmd(ov, *id);
        }
        PopoverHitAction::DropdownBeautyStyle(st) => {
            ov.beauty_shell.style = *st;
            ov.beauty_shell.enabled = true;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyMacTheme(th) => {
            ov.beauty_shell.mac_theme = *th;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyBg(bg) => {
            ov.beauty_shell.bg_type = *bg;
            ov.beauty_shell.enabled = true;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyPadding(pad) => {
            ov.beauty_shell.padding = *pad;
            ov.beauty_shell.enabled = true;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyPaddingSlider { min, max } => {
            ov.beauty_preview_backup = None;
            apply_beauty_padding_slider_at_x(ov, hit_rect, *min, *max, click_x);
            return PopupClickOutcome::StartedSliderDrag(SliderDragTarget::BeautyPaddingDropdown {
                track_rect: hit_rect,
                min: *min,
                max: *max,
            });
        }
        PopoverHitAction::DropdownBeautyRadius(r) => {
            ov.beauty_shell.corner_radius = *r;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyTornMask(mask) => {
            ov.beauty_shell.torn_edges_mask = normalize_beauty_torn_edges_mask(*mask);
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownBeautyTornEdgeToggle(bit) => {
            let next = ov.beauty_shell.torn_edges_mask ^ *bit;
            ov.beauty_shell.torn_edges_mask = normalize_beauty_torn_edges_mask(next);
            ov.beauty_preview_backup = None;
        }
        PopoverHitAction::DropdownBeautyMinimalStyle(b, s) => {
            ov.beauty_shell.minimal_frame_border = *b;
            ov.beauty_shell.minimal_frame_show_shadow = *s;
            ov.beauty_preview_backup = None;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordScope(idx) => {
            ov.record_scope_idx = *idx;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordFormat(idx) => {
            ov.record_format_idx = *idx;
            if *idx == 3 {
                ov.record_studio_mode = false;
            }
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordFps(fps) => {
            ov.record_fps = *fps;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordQuality(mbps) => {
            ov.record_bitrate_mbps = *mbps;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordClickEffect(mode) => {
            match *mode {
                0 => {
                    ov.record_show_click_effects = false;
                    ov.record_zoom_effect_mode = 0;
                }
                1 => {
                    ov.record_studio_mode = true;
                    ov.record_show_click_effects = true;
                    ov.record_zoom_effect_mode = 0;
                }
                2 => {
                    ov.record_studio_mode = true;
                    ov.record_show_click_effects = false;
                    ov.record_zoom_effect_mode = 1;
                }
                _ => {
                    ov.record_studio_mode = true;
                    ov.record_show_click_effects = true;
                    ov.record_zoom_effect_mode = 1;
                }
            }
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordMicSource(id, lbl) => {
            ov.record_mic_device_id = id.clone();
            ov.record_mic_device_label = lbl.clone();
            ov.record_mic = true;
            ov.loupe_toast_text = format!("{}: {}", i18n.tr("麦克风", "Mic"), lbl);
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
            ov.close_all_popups(false);
        }
        PopoverHitAction::DropdownRecordMoreSetting(id) => {
            match *id {
                100..=102 => {
                    ov.record_zoom_effect_mode = *id - 100;
                    if ov.record_zoom_effect_mode != 0 {
                        ov.record_studio_mode = true;
                    }
                }
                200 | 203 | 205 => {
                    ov.record_countdown_sec = (*id - 200) as u32;
                }
                301 => ov.record_hide_desktop_icons = !ov.record_hide_desktop_icons,
                302 => ov.record_hide_taskbar = !ov.record_hide_taskbar,
                303 => ov.record_typing_auto_zoom = !ov.record_typing_auto_zoom,
                304 => ov.record_voice_enhance = !ov.record_voice_enhance,
                305 => ov.record_target_app_audio_only = !ov.record_target_app_audio_only,
                _ => {}
            }
        }
        PopoverHitAction::SliderTrack { kind, min, max } => {
            apply_slider_popup_at_x(ov, *kind, hit_rect, *min, *max, click_x);
            return PopupClickOutcome::StartedSliderDrag(SliderDragTarget::SliderPopup {
                kind: *kind,
                track_rect: hit_rect,
                min: *min,
                max: *max,
            });
        }
        PopoverHitAction::SubmenuSelectTool(tool) => {
            ov.select_markup_tool(*tool);
        }
        _ => {}
    }
    PopupClickOutcome::Consumed
}

fn apply_text_style_panel_cmd(ov: &mut CaptureOverlayMultiMonitor, id: i32) -> bool {
    let ui_p = ov.effective_preferences_for_ui().into_owned();
    let keep_open = !matches!(id, 10..=15);
    apply_user_pref_edit(ov, false, |p| match id {
        10 => {
            p.current_text_outline = false;
            p.current_text_box_border = false;
            p.current_text_box_fill = false;
            p.current_text_shadow = false;
        }
        11 => {
            p.current_color = MarkupColor::WHITE;
            p.current_text_outline = true;
            p.current_text_outline_color = MarkupColor::rgba(15, 23, 42, 255);
            p.current_text_box_border = false;
            p.current_text_box_fill = false;
            p.current_text_shadow = true;
        }
        12 => {
            p.current_color = MarkupColor::BLACK;
            p.current_text_outline = false;
            p.current_text_box_border = true;
            p.current_text_box_border_color = MarkupColor::RED;
            p.current_text_box_border_width = 2.0;
            p.current_text_box_corner_radius = 6.0;
            p.current_text_box_fill = true;
            p.current_text_box_fill_color = MarkupColor::WHITE;
            p.current_text_shadow = true;
        }
        13 => {
            p.current_color = MarkupColor::BLACK;
            p.current_text_outline = false;
            p.current_text_box_border = true;
            p.current_text_box_border_color = MarkupColor::rgba(217, 119, 6, 255);
            p.current_text_box_border_width = 1.5;
            p.current_text_box_corner_radius = 8.0;
            p.current_text_box_fill = true;
            p.current_text_box_fill_color = MarkupColor::rgba(254, 243, 199, 245);
            p.current_text_shadow = true;
        }
        14 => {
            p.current_curved_text_show_path = false;
            p.current_text_outline = true;
            p.current_text_outline_color = MarkupColor::WHITE;
            p.current_text_shadow = true;
            p.current_text_align = TextAlign::Center;
        }
        15 => {
            p.current_color = MarkupColor::rgba(45, 55, 72, 255);
            p.current_text_outline = true;
            p.current_text_outline_color = MarkupColor::WHITE;
            p.current_text_box_border = true;
            p.current_text_box_border_color = MarkupColor::RED;
            p.current_curved_text_show_path = true;
            p.current_curved_text_show_end_dots = true;
            p.current_curved_text_path_style = LineStyle::DashDot;
            p.current_text_shadow = true;
            p.current_text_align = TextAlign::Center;
        }
        20 => p.current_text_bold = !ui_p.current_text_bold,
        21 => p.current_text_italic = !ui_p.current_text_italic,
        22 => p.current_text_underline = !ui_p.current_text_underline,
        23 => p.current_text_shadow = !ui_p.current_text_shadow,
        70 => p.current_curved_text_show_path = !ui_p.current_curved_text_show_path,
        71 => p.current_curved_text_show_end_dots = !ui_p.current_curved_text_show_end_dots,
        300 => p.current_text_align = TextAlign::Left,
        301 => p.current_text_align = TextAlign::Center,
        302 => p.current_text_align = TextAlign::Right,
        400 | 404 | 408 | 412 => {
            p.current_text_box_corner_radius = (id - 400) as f32;
            p.current_text_box_border = true;
        }
        500..=503 => {
            p.current_text_box_border_style = match id {
                501 => LineStyle::Dashed,
                502 => LineStyle::Dotted,
                503 => LineStyle::DashDot,
                _ => LineStyle::Solid,
            };
            p.current_text_box_border = true;
        }
        601 | 602 | 603 | 605 => {
            p.current_text_box_border_width = (id - 600) as f32;
            p.current_text_box_border = true;
        }
        800..=803 => {
            p.current_curved_text_path_style = match id {
                801 => LineStyle::Dashed,
                802 => LineStyle::Dotted,
                803 => LineStyle::DashDot,
                _ => LineStyle::Solid,
            };
            p.current_curved_text_show_path = true;
        }
        901..=904 => {
            p.current_outline_width = id - 900;
            p.current_text_outline = true;
        }
        _ => {}
    });
    keep_open
}

fn apply_arrow_appearance_cmd(ov: &mut CaptureOverlayMultiMonitor, id: i32) {
    let ui_p = ov.effective_preferences_for_ui().into_owned();
    apply_user_pref_edit(ov, false, |p| match id {
        10 => p.current_arrow_shadow = !ui_p.current_arrow_shadow,
        11 => {
            p.current_arrow_outline_width = if ui_p.current_arrow_outline_width > 0 { 0 } else { 2 };
        }
        201..=204 => p.current_arrow_outline_width = id - 200,
        300..=306 => {
            let cols = [
                MarkupColor::WHITE,
                MarkupColor::BLACK,
                MarkupColor::RED,
                MarkupColor::ORANGE,
                MarkupColor::YELLOW,
                MarkupColor::GREEN,
                MarkupColor::BLUE,
            ];
            p.current_arrow_outline_color = cols[(id - 300) as usize];
            if p.current_arrow_outline_width <= 0 {
                p.current_arrow_outline_width = 2;
            }
        }
        _ => {}
    });
}

/// 连续拖拽更新 `SliderPopup`（D-06：StrokeWidth 经 `set_current_stroke_width` 同步矩形/椭圆边框粗细）。
pub fn apply_slider_popup_at_x(
    ov: &mut CaptureOverlayMultiMonitor,
    kind: SliderPopupType,
    track_rect: RectF,
    min: f32,
    max: f32,
    x: f32,
) {
    let w = track_rect.width().max(1.0);
    let ratio = ((x - track_rect.left) / w).clamp(0.0, 1.0);
    let val = (min + ratio * (max - min)).clamp(min, max);
    match kind {
        SliderPopupType::SelectionCornerRadius => {
            if ov.beauty_shell.enabled {
                ov.beauty_shell.corner_radius = val.round().clamp(0.0, 32.0);
            } else {
                ov.scene.corner_radius = val.round().clamp(0.0, 80.0);
            }
            ov.mark_prefs_dirty(now_epoch_ms());
        }
        SliderPopupType::CornerRadius => {
            let r = val.round().clamp(0.0, 40.0);
            apply_user_pref_edit(ov, true, |p| p.current_element_corner_radius = r);
        }
        SliderPopupType::SpotlightDim => {
            let a = (val.round() / 100.0).clamp(0.15, 0.85);
            apply_user_pref_edit(ov, true, |p| p.current_spotlight_dim_alpha = a);
        }
        SliderPopupType::TextFontSize => {
            let sz = val.round().clamp(10.0, 144.0) as i32;
            apply_user_pref_edit(ov, true, |p| {
                p.set_current_stroke_width(sz);
                p.family_text.stroke_width = sz;
                p.profile_for_mut(MarkupTool::Text).stroke_width = sz;
            });
        }
        SliderPopupType::OutlineWidth => {
            let ow = val.round().clamp(0.0, 12.0) as i32;
            apply_user_pref_edit(ov, true, |p| {
                p.current_outline_width = ow;
                p.current_text_outline = ow > 0;
            });
        }
        SliderPopupType::MosaicBlockSize => {
            let v = val.round().clamp(2.0, 32.0) as i32;
            apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(v));
        }
        SliderPopupType::StrokeWidth | SliderPopupType::None => {
            let v = val.round().clamp(1.0, 28.0) as i32;
            apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(v));
        }
    }
}

/// 连续拖拽更新 `BeautyShellPadding` 底部内嵌滑块。
pub fn apply_beauty_padding_slider_at_x(
    ov: &mut CaptureOverlayMultiMonitor,
    track_rect: RectF,
    min: i32,
    max: i32,
    x: f32,
) {
    let w = track_rect.width().max(1.0);
    let ratio = ((x - track_rect.left) / w).clamp(0.0, 1.0);
    let val = (min as f32 + ratio * ((max - min) as f32))
        .round()
        .clamp(min as f32, max as f32) as i32;
    ov.beauty_shell.padding = val;
    ov.beauty_shell.enabled = true;
}

/// 滑块弹窗滚轮步进助手（[3.16] 供 1B `input_handler.rs` 放行 `SliderPopup` 期间 `WM_MOUSEWHEEL` 透传微调）。
/// `delta_steps > 0` 表示向上滚增大，`delta_steps < 0` 表示向下滚减小；返回 `true` 表示数值发生变化。
pub fn handle_slider_popup_wheel(
    ov: &mut CaptureOverlayMultiMonitor,
    kind: SliderPopupType,
    delta_steps: i32,
) -> bool {
    if delta_steps == 0 {
        return false;
    }
    let ui_p = ov.effective_preferences_for_ui().into_owned();
    match kind {
        SliderPopupType::SelectionCornerRadius => {
            let step = (delta_steps * 2) as f32;
            let diff = if ov.beauty_shell.enabled {
                let next = (ov.beauty_shell.corner_radius + step).clamp(0.0, 32.0);
                let d = (next - ov.beauty_shell.corner_radius).abs() > 0.01;
                ov.beauty_shell.corner_radius = next;
                d
            } else {
                let next = (ov.scene.corner_radius + step).clamp(0.0, 80.0);
                let d = (next - ov.scene.corner_radius).abs() > 0.01;
                ov.scene.corner_radius = next;
                d
            };
            if diff {
                ov.mark_prefs_dirty(now_epoch_ms());
            }
            diff
        }
        SliderPopupType::CornerRadius => {
            let next = (ui_p.current_element_corner_radius + (delta_steps * 2) as f32)
                .clamp(0.0, 40.0);
            let diff = (next - ui_p.current_element_corner_radius).abs() > 0.01;
            if diff {
                apply_user_pref_edit(ov, true, |p| p.current_element_corner_radius = next);
            }
            diff
        }
        SliderPopupType::SpotlightDim => {
            let cur_pct = (ui_p.current_spotlight_dim_alpha * 100.0).round();
            let next_pct = (cur_pct + (delta_steps * 5) as f32).clamp(15.0, 85.0);
            let diff = (next_pct - cur_pct).abs() > 0.5;
            if diff {
                apply_user_pref_edit(ov, true, |p| p.current_spotlight_dim_alpha = next_pct / 100.0);
            }
            diff
        }
        SliderPopupType::TextFontSize => {
            let cur = ui_p.family_text.stroke_width.clamp(10, 144);
            let next = (cur + delta_steps * 2).clamp(10, 144);
            if next != cur {
                apply_user_pref_edit(ov, true, |p| {
                    p.current_stroke_width = next;
                    p.family_text.stroke_width = next;
                    p.profile_for_mut(MarkupTool::Text).stroke_width = next;
                });
            }
            next != cur
        }
        SliderPopupType::OutlineWidth => {
            let cur = ui_p.current_outline_width.clamp(0, 12);
            let next = (cur + delta_steps).clamp(0, 12);
            if next != cur {
                apply_user_pref_edit(ov, true, |p| {
                    p.current_outline_width = next;
                    p.current_text_outline = next > 0;
                });
            }
            next != cur
        }
        SliderPopupType::MosaicBlockSize => {
            let cur = ui_p.current_stroke_width.clamp(2, 32);
            let next = (cur + delta_steps * 2).clamp(2, 32);
            if next != cur {
                apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(next));
            }
            next != cur
        }
        SliderPopupType::StrokeWidth | SliderPopupType::None => {
            let max_w = if matches!(
                ov.active_tool,
                Some(
                    MarkupTool::Rectangle
                        | MarkupTool::RoundedRectangle
                        | MarkupTool::Ellipse
                        | MarkupTool::Magnifier
                )
            ) {
                12
            } else {
                28
            };
            let cur = ui_p.current_stroke_width.clamp(1, max_w);
            let next = (cur + delta_steps).clamp(1, max_w);
            if next != cur {
                // D-06：统一走 set_current_stroke_width 同步矩形/椭圆边框粗细
                apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(next));
            }
            next != cur
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_style_panel_exposes_and_applies_all_three_cascading_submenus() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(300.0, 500.0, 340.0, 532.0);

        // 1. 普通文字模式：包含「外框线型 (500..=503)」与「外框粗细 (601/602/603/605)」级联父项
        ov.active_tool = Some(MarkupTool::Text);
        ov.preferences.current_curved_text_mode = false;
        let (_, _, parent_hits) =
            layout_dropdown_menu(&ov, DropdownType::TextStylePanel, None, anchor, mon);
        let border_style_parent = parent_hits
            .iter()
            .find_map(|h| match h.action {
                PopoverHitAction::DropdownCascadingParent { parent_idx, .. }
                    if h.label.contains("外框线型") || h.label.contains("Border Style") =>
                {
                    Some(parent_idx)
                }
                _ => None,
            })
            .expect("TextStylePanel must expose Box Border Style cascading submenu");
        let (_, child_pr, style_hits) = layout_dropdown_menu(
            &ov,
            DropdownType::TextStylePanel,
            Some(border_style_parent),
            anchor,
            mon,
        );
        assert!(child_pr.is_some());
        assert!(style_hits
            .iter()
            .any(|h| matches!(h.action, PopoverHitAction::DropdownTextStyleCmd(502))));

        // 应用 502 (Dotted) 与 605 (5px)
        assert!(apply_text_style_panel_cmd(&mut ov, 502));
        assert_eq!(ov.preferences.current_text_box_border_style, LineStyle::Dotted);
        assert!(ov.preferences.current_text_box_border);
        assert!(apply_text_style_panel_cmd(&mut ov, 605));
        assert!((ov.preferences.current_text_box_border_width - 5.0).abs() < 0.01);

        // 2. 曲线文字模式：包含「底线线型 (800..=803)」级联子菜单
        ov.active_tool = Some(MarkupTool::CurvedText);
        ov.preferences.current_curved_text_mode = true;
        let (_, _, curved_parents) =
            layout_dropdown_menu(&ov, DropdownType::TextStylePanel, None, anchor, mon);
        let path_parent = curved_parents
            .iter()
            .find_map(|h| match h.action {
                PopoverHitAction::DropdownCascadingParent { parent_idx, .. }
                    if h.label.contains("底线线型") || h.label.contains("Curve Line Style") =>
                {
                    Some(parent_idx)
                }
                _ => None,
            })
            .expect("Curved TextStylePanel must expose Curve Line Style cascading submenu");
        let (_, child_pr2, path_hits) = layout_dropdown_menu(
            &ov,
            DropdownType::TextStylePanel,
            Some(path_parent),
            anchor,
            mon,
        );
        assert!(child_pr2.is_some());
        assert!(path_hits
            .iter()
            .any(|h| matches!(h.action, PopoverHitAction::DropdownTextStyleCmd(803))));
        assert!(apply_text_style_panel_cmd(&mut ov, 803));
        assert_eq!(ov.preferences.current_curved_text_path_style, LineStyle::DashDot);
        assert!(ov.preferences.current_curved_text_show_path);
    }

    #[test]
    fn beauty_padding_includes_compact_4_6_12_24_presets() {
        let ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(300.0, 500.0, 340.0, 532.0);
        let (_, _, hits) =
            layout_dropdown_menu(&ov, DropdownType::BeautyShellPadding, None, anchor, mon);
        for expected in [BEAUTY_PADDING_AUTO, 0, 4, 6, 12, 16, 24, 32, 48, 64] {
            assert!(
                hits.iter()
                    .any(|h| matches!(h.action, PopoverHitAction::DropdownBeautyPadding(v) if v == expected)),
                "BeautyShellPadding missing preset {expected}"
            );
        }
    }

    #[test]
    fn slider_popup_wheel_adjusts_font_size_up_to_144_and_corner_radius() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        ov.preferences.family_text.stroke_width = 140;
        let (_, min_f, max_f, _, _) = slider_popup_spec(&ov, SliderPopupType::TextFontSize);
        assert_eq!((min_f, max_f), (10.0, 144.0));
        assert!(handle_slider_popup_wheel(&mut ov, SliderPopupType::TextFontSize, 5));
        assert_eq!(ov.preferences.family_text.stroke_width, 144);
        assert!(handle_slider_popup_wheel(&mut ov, SliderPopupType::TextFontSize, -2));
        assert_eq!(ov.preferences.family_text.stroke_width, 140);

        ov.scene.corner_radius = 10.0;
        assert!(handle_slider_popup_wheel(
            &mut ov,
            SliderPopupType::SelectionCornerRadius,
            3
        ));
        assert!((ov.scene.corner_radius - 16.0).abs() < 0.01);
    }

    #[test]
    fn system_font_enumeration_returns_deduplicated_non_empty_list() {
        use crate::capture::live_window::popover_types::DROPDOWN_FONT_FAMILIES;
        use crate::capture::live_window::popover_widgets::build_system_font_family_list;
        let list = build_system_font_family_list(None);
        assert!(list.len() >= DROPDOWN_FONT_FAMILIES.len());
        assert_eq!(list[0], "");
        let mut lower_seen = std::collections::HashSet::new();
        for f in list.iter().skip(1) {
            assert!(lower_seen.insert(f.to_ascii_lowercase()), "duplicate font {f}");
        }
    }
}
