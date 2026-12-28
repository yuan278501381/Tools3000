//! 截图二级 Popover 9 分支互斥引擎 (`popovers.rs`) — 1:1 对齐原版 `e3fb5d09` 高定微晶视觉。
//!
//! 严格驱动 `t3k_capture_markup::ActiveCapturePopup` 全量 9 分支：
//! 1. `ToolbarCustomizer`: 标题 + Apple 分段预设条 (`精简`/`标准`/`全部`) + 3 列高定勾选矩阵 + 重置；
//! 2. `StylePopover`: 标题 + 圆润胶囊 Switch + 9 色精选马卡龙/高对比色板 + 彩虹色轮 + Apple 分段粗细圆点条 + 数值徽章；
//! 3. `DropdownMenu`: 双列微晶菜单（矢量线型预览 / 8 种箭头矢量预览 / 美化外壳双色渐变圆球 + 内嵌圆角微调滑块 /
//!    美化样式微缩图 / 放大镜引出图 / 序号圆章 / 字体列表），左侧视觉预览 + 左对齐标题 + 右侧主题色矢量对勾；
//! 4. `SliderPopup`: 标题 + 右侧主题色数值胶囊徽章 + 发光纯白圆钮精边滑块；
//! 5. `SubmenuPopup`: 左侧矢量工具图标 + 左对齐标签 + 选中对勾 + 点击真选工具（修复误隐藏 Bug）；
//! 6. `SizeMenuPopup`: Apple 分段 `px | dp` 开关 + 圆润 Switch 坐标/单位行 + 双列预设像素尺寸（附比例副标）；
//! 7. `AspectRatioPopup`: 标题 + 2 列等比例微缩线框卡片（含选中对勾）+ 底部分隔线 + 图标化宽高互换按钮；
//! 8. `QrResultPopup`: 二维码标题栏 + 柔和内容槽 + 一键复制主按钮与关闭按钮；
//! 9. `None`: 收起状态（同一时刻至多 1 个弹层开启、`Esc` 优先收起）。

use t3k_capture_grab::AspectRatioPreset;
use t3k_capture_grab::selection::{
    ASPECT_RATIO_POPUP_DISPLAY_ORDER, aspect_ratio_short_label_localized,
    compute_selection_rect_for_aspect_ratio, swap_aspect_ratio_preset,
};
use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, BeautyBackgroundType, BeautyShellStyle, DropdownType,
    LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupTool, NumberFormat, PopupRect,
    SliderPopupType, StylePopoverType, SubmenuKind,
};
use t3k_graphics::vector_icons::{
    ICON_OPTICAL_VIEWPORT_RATIO, draw_custom_color_indicator, draw_preset_color_swatch,
};
use t3k_graphics::{
    ButtonPillState, ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle,
    HudAvoidanceEngine, MonitorWorkArea, PointF, RectF, RectI, SurfaceMaterial, ThemePalette,
    VectorIconId, d2d_ellipse, draw_button_pill, draw_glass_panel,
};
use t3k_i18n::UiLanguage;
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::hud_renderer::copy_text_to_clipboard;
use crate::capture::live_window::input_handler::sync_selected_element_from_preferences;
use crate::capture::live_window::popover_widgets::{
    draw_arrow_style_preview_d2d, draw_aspect_ratio_preview_d2d, draw_beauty_bg_swatch_d2d,
    draw_beauty_style_preview_d2d, draw_capsule_switch_d2d, draw_checkmark_d2d,
    draw_line_style_preview_d2d, draw_magnifier_style_preview_d2d, draw_polished_slider_d2d,
    draw_popover_divider_d2d, draw_segmented_active_card_d2d, draw_segmented_track_d2d,
    draw_value_badge_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarPreset, DEFAULT_TOOLBAR_ORDER, hidden_ids_for_preset, icon_for_tool_id,
    localized_label_for_tool_id, normalize_toolbar_order, save_toolbar_custom_config,
    toggle_toolbar_hidden,
};
use crate::native_win::{
    color_to_d2d, draw_themed_text_with_options_d2d, rect_f_to_d2d, render_vector_icon_d2d,
    TextDrawOptions,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 9 色高定弹出调色板（1:1 对齐 `CaptureStylePopover.cpp::kPopoverPresetColors`）+ 第 10 位彩虹自定义色轮。
pub const POPOVER_COLOR_PALETTE: [MarkupColor; 9] = [
    MarkupColor::rgba(239, 68, 68, 255),   // 珊瑚绯红 #EF4444
    MarkupColor::rgba(249, 115, 22, 255),  // 暖日橙   #F97316
    MarkupColor::rgba(245, 158, 11, 255),  // 琥珀金   #F59E0B
    MarkupColor::rgba(16, 185, 129, 255),  // 翡翠绿   #10B981
    MarkupColor::rgba(14, 165, 233, 255),  // 冰川青   #0EA5E9
    MarkupColor::rgba(59, 130, 246, 255),  // 皇家蓝   #3B82F6
    MarkupColor::rgba(139, 92, 246, 255),  // 丁香紫   #8B5CF6
    MarkupColor::rgba(255, 255, 255, 255), // 雪瓷白   #FFFFFF
    MarkupColor::rgba(24, 24, 27, 255),    // 曜石黑   #18181B
];

const STYLE_POPOVER_WIDTH_PRESETS: [i32; 5] = [2, 4, 6, 9, 14];
const ARROW_OUTLINE_WIDTH_PRESETS: [i32; 5] = [0, 1, 2, 4, 6];
pub const DROPDOWN_FONT_VISIBLE_ROWS: usize = 8;
pub const DROPDOWN_FONT_FAMILIES: &[&str] = &[
    "",
    "Microsoft YaHei UI",
    "Microsoft JhengHei UI",
    "Segoe UI",
    "Segoe UI Variable",
    "Inter",
    "PingFang SC",
    "SimSun",
    "SimHei",
    "KaiTi",
    "Cascadia Mono",
    "Consolas",
    "JetBrains Mono",
];

#[inline]
fn icon_slot_for_optical_size(center: PointF, desired_optical_side: f32) -> RectF {
    let slot = desired_optical_side / ICON_OPTICAL_VIEWPORT_RATIO;
    RectF::from_xywh(center.x - slot * 0.5, center.y - slot * 0.5, slot, slot)
}

/// 单条可命中 Popover 控件区域。
#[derive(Debug, Clone)]
pub struct PopoverHitItem {
    pub rect: RectF,
    pub action: PopoverAction,
}

#[derive(Debug, Clone)]
pub enum PopoverAction {
    ClosePopup,
    CustomizerToggleTool(String),
    CustomizerApplyPreset(CaptureToolbarPreset),
    CustomizerReset,
    SelectColor(MarkupColor),
    SelectStrokeWidth(i32),
    TogglePopoverBool,
    SelectLineStyle(LineStyle),
    SelectArrowStyle(ArrowStyle),
    SelectNumberFormat(NumberFormat),
    SelectMagnifierStyle(MagnifierCalloutStyle),
    SelectFontFamily(String),
    SelectBeautyStyle(BeautyShellStyle),
    SelectBeautyBg(BeautyBackgroundType),
    SetBeautyPaddingTrack,
    SetSliderTrack,
    SetSizeUnitDp(bool),
    ToggleShowPos,
    ToggleShowUnit,
    ApplyPresetSize(i32, i32),
    SelectAspectRatio(AspectRatioPreset),
    SwapAspectRatio,
    SelectSubmenuTool(String),
    CopyQrText(String),
}

/// 根据当前 `ActiveCapturePopup` 状态与锚点矩形，计算夹紧至工作区的面板矩形及内部命中项。
pub fn layout_active_popup(
    ov: &CaptureOverlayMultiMonitor,
    anchor_rect: RectF,
    monitor: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = monitor.dpi_scale.clamp(0.85, 6.0);
    let i18n = OverlayI18n::global();
    let is_zh = matches!(i18n.current_language(), UiLanguage::ZhCN | UiLanguage::ZhTW);
    let is_rtl = i18n.is_rtl();

    let place_near = |w: f32, h: f32| -> RectF {
        let gap = 8.0 * scale;
        let below_y = anchor_rect.bottom + gap;
        // 向上翻折时若主工具栏就在锚点正上方，则避让主工具栏顶边，绝不遮挡主工具栏图标
        let mut above_ref_top = anchor_rect.top;
        if ov.scene.primary_toolbar_rect.is_valid()
            && ov.scene.primary_toolbar_rect.bottom <= anchor_rect.top + 8.0 * scale
            && (anchor_rect.top - ov.scene.primary_toolbar_rect.bottom) <= 24.0 * scale
        {
            above_ref_top = above_ref_top.min(ov.scene.primary_toolbar_rect.top);
        }
        let above_y = above_ref_top - gap - h;
        let y = if below_y + h <= monitor.bounds.bottom - 8.0 * scale {
            below_y
        } else if above_y >= monitor.bounds.top + 8.0 * scale {
            above_y
        } else {
            below_y
        };
        let x = (anchor_rect.left + anchor_rect.right - w) * 0.5;
        HudAvoidanceEngine::clamp_to_bounds(
            RectF::from_xywh(x, y, w, h),
            monitor.bounds,
            8.0 * scale,
        )
    };

    let mut hits = Vec::new();
    match &ov.active_popup {
        ActiveCapturePopup::None => (PopupRect::default(), hits),

        ActiveCapturePopup::ToolbarCustomizer(_) => {
            let order = normalize_toolbar_order(&ov.toolbar_order);
            let cols = 3usize;
            let rows = order.len().div_ceil(cols);
            let cell_w = if is_zh { 138.0 } else { 158.0 } * scale;
            let cell_h = 32.0 * scale;
            let col_gap = 6.0 * scale;
            let pad_x = 12.0 * scale;
            let header_h = 38.0 * scale;
            let footer_h = 38.0 * scale;
            let panel_w = pad_x * 2.0 + (cols as f32) * cell_w + ((cols - 1) as f32) * col_gap;
            let panel_h =
                10.0 * scale + header_h + 10.0 * scale + (rows as f32) * cell_h + 10.0 * scale + footer_h + 8.0 * scale;
            let panel = place_near(panel_w, panel_h);

            let close_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad_x } else { panel.right - pad_x - 26.0 * scale },
                panel.top + 11.0 * scale,
                26.0 * scale,
                26.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: close_rc,
                action: PopoverAction::ClosePopup,
            });
            let preset_w = if is_zh { 46.0 } else { 60.0 } * scale;
            if is_rtl {
                let mut px = close_rc.right + 10.0 * scale;
                for preset in [
                    CaptureToolbarPreset::Minimal,
                    CaptureToolbarPreset::Standard,
                    CaptureToolbarPreset::Full,
                ] {
                    hits.push(PopoverHitItem {
                        rect: RectF::from_xywh(px, panel.top + 12.0 * scale, preset_w, 24.0 * scale),
                        action: PopoverAction::CustomizerApplyPreset(preset),
                    });
                    px += preset_w + 3.0 * scale;
                }
            } else {
                let mut px = close_rc.left - 10.0 * scale;
                for preset in [
                    CaptureToolbarPreset::Full,
                    CaptureToolbarPreset::Standard,
                    CaptureToolbarPreset::Minimal,
                ] {
                    hits.push(PopoverHitItem {
                        rect: RectF::from_xywh(px - preset_w, panel.top + 12.0 * scale, preset_w, 24.0 * scale),
                        action: PopoverAction::CustomizerApplyPreset(preset),
                    });
                    px -= preset_w + 3.0 * scale;
                }
            }

            let grid_top = panel.top + 10.0 * scale + header_h + 8.0 * scale;
            for (idx, id) in order.iter().enumerate() {
                let c = idx % cols;
                let r = idx / cols;
                let cx = if is_rtl {
                    panel.right - pad_x - ((c + 1) as f32) * cell_w - (c as f32) * col_gap
                } else {
                    panel.left + pad_x + (c as f32) * (cell_w + col_gap)
                };
                let cy = grid_top + (r as f32) * cell_h;
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(cx, cy, cell_w, cell_h - 4.0 * scale),
                    action: PopoverAction::CustomizerToggleTool(id.clone()),
                });
            }

            let reset_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad_x } else { panel.right - pad_x - 86.0 * scale },
                panel.bottom - 10.0 * scale - 28.0 * scale,
                86.0 * scale,
                28.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: reset_rc,
                action: PopoverAction::CustomizerReset,
            });
            (panel.into(), hits)
        }

        ActiveCapturePopup::StylePopover(st) => {
            // 高定样式微面板：标题 + Switch + 9色+自定义环(5x2) + Apple Segmented 粗细渐变圆点条
            let panel_w = 256.0 * scale;
            let panel_h = 204.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let pad = 12.0 * scale;
            let toggle_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad } else { panel.right - pad - 44.0 * scale },
                panel.top + 10.0 * scale,
                44.0 * scale,
                24.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: toggle_rc,
                action: PopoverAction::TogglePopoverBool,
            });

            let sw_sz = 34.0 * scale;
            let gap = 12.5 * scale;
            let grid_y = panel.top + 48.0 * scale;
            for (idx, col) in POPOVER_COLOR_PALETTE.iter().enumerate() {
                let col_idx = idx % 5;
                let row_idx = idx / 5;
                let x = if is_rtl {
                    panel.right - pad - ((col_idx + 1) as f32) * sw_sz - (col_idx as f32) * gap
                } else {
                    panel.left + pad + (col_idx as f32) * (sw_sz + gap)
                };
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(x, grid_y + (row_idx as f32) * (sw_sz + 8.0 * scale), sw_sz, sw_sz),
                    action: PopoverAction::SelectColor(*col),
                });
            }

            // Apple Segmented Control 粗细圆点档位（5 档平滑渐变圆点）
            let presets = if st.kind == StylePopoverType::ArrowAppearance {
                ARROW_OUTLINE_WIDTH_PRESETS
            } else {
                STYLE_POPOVER_WIDTH_PRESETS
            };
            let seg_y = panel.bottom - 12.0 * scale - 30.0 * scale;
            let seg_w = panel_w - pad * 2.0;
            let item_w = seg_w / (presets.len() as f32);
            for (idx, &w_val) in presets.iter().enumerate() {
                let x = if is_rtl {
                    panel.right - pad - ((idx + 1) as f32) * item_w
                } else {
                    panel.left + pad + (idx as f32) * item_w
                };
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(x + 2.0 * scale, seg_y + 2.0 * scale, item_w - 4.0 * scale, 26.0 * scale),
                    action: PopoverAction::SelectStrokeWidth(w_val),
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::SliderPopup(_) => {
            let panel_w = 248.0 * scale;
            let panel_h = 76.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let track = RectF::new(
                panel.left + 14.0 * scale,
                panel.top + 40.0 * scale,
                panel.right - 14.0 * scale,
                panel.bottom - 10.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: track,
                action: PopoverAction::SetSliderTrack,
            });
            (panel.into(), hits)
        }

        ActiveCapturePopup::DropdownMenu(st) => {
            let item_h = 32.0 * scale;
            let rows: Vec<PopoverAction> = match st.kind {
                DropdownType::LineStyle => vec![
                    PopoverAction::SelectLineStyle(LineStyle::Solid),
                    PopoverAction::SelectLineStyle(LineStyle::Dashed),
                    PopoverAction::SelectLineStyle(LineStyle::Dotted),
                    PopoverAction::SelectLineStyle(LineStyle::DashDot),
                    PopoverAction::SelectLineStyle(LineStyle::Wavy),
                ],
                DropdownType::ArrowStyle => vec![
                    PopoverAction::SelectArrowStyle(ArrowStyle::Standard),
                    PopoverAction::SelectArrowStyle(ArrowStyle::Thin),
                    PopoverAction::SelectArrowStyle(ArrowStyle::Tech),
                    PopoverAction::SelectArrowStyle(ArrowStyle::DoubleEnded),
                    PopoverAction::SelectArrowStyle(ArrowStyle::SweepFade),
                    PopoverAction::SelectArrowStyle(ArrowStyle::CubicRibbon),
                    PopoverAction::SelectArrowStyle(ArrowStyle::HollowTapered),
                    PopoverAction::SelectArrowStyle(ArrowStyle::SolidTapered),
                ],
                DropdownType::NumberFormat => vec![
                    PopoverAction::SelectNumberFormat(NumberFormat::Arabic),
                    PopoverAction::SelectNumberFormat(NumberFormat::UpperAlpha),
                    PopoverAction::SelectNumberFormat(NumberFormat::LowerAlpha),
                    PopoverAction::SelectNumberFormat(NumberFormat::Roman),
                    PopoverAction::SelectNumberFormat(NumberFormat::Chinese),
                ],
                DropdownType::MagnifierCalloutStyle => vec![
                    PopoverAction::SelectMagnifierStyle(MagnifierCalloutStyle::TangentFrustum),
                    PopoverAction::SelectMagnifierStyle(MagnifierCalloutStyle::ElbowLeader),
                    PopoverAction::SelectMagnifierStyle(MagnifierCalloutStyle::DashedDirect),
                    PopoverAction::SelectMagnifierStyle(MagnifierCalloutStyle::CenterPointer),
                ],
                DropdownType::TextFontFamily => {
                    let max_off = DROPDOWN_FONT_FAMILIES.len().saturating_sub(DROPDOWN_FONT_VISIBLE_ROWS);
                    let off = ov.dropdown_scroll_offset.min(max_off);
                    let end = (off + DROPDOWN_FONT_VISIBLE_ROWS).min(DROPDOWN_FONT_FAMILIES.len());
                    DROPDOWN_FONT_FAMILIES[off..end]
                        .iter()
                        .map(|f| PopoverAction::SelectFontFamily((*f).to_string()))
                        .collect()
                }
                DropdownType::BeautyShellStyle => vec![
                    PopoverAction::SelectBeautyStyle(BeautyShellStyle::Canvas),
                    PopoverAction::SelectBeautyStyle(BeautyShellStyle::MacOsWindow),
                    PopoverAction::SelectBeautyStyle(BeautyShellStyle::MinimalFrame),
                    PopoverAction::SelectBeautyStyle(BeautyShellStyle::TornEdge),
                ],
                DropdownType::BeautyShellBg | DropdownType::None | DropdownType::ShapeMode => vec![
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::StudioSlate),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::PaperChalk),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::SilkMist),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::MidnightGraphite),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::PureMinimal),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::AiryGlacier),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::DuskMountains),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::MistyLakeDawn),
                ],
            };
            let has_beauty_slider = matches!(
                st.kind,
                DropdownType::BeautyShellBg | DropdownType::None | DropdownType::ShapeMode
            );
            let panel_w = if is_zh { 208.0 } else { 228.0 } * scale;
            let extra_h = if has_beauty_slider { 58.0 * scale } else { 0.0 };
            let panel_h = 14.0 * scale + (rows.len() as f32) * item_h + extra_h;
            let panel = place_near(panel_w, panel_h);
            for (i, act) in rows.into_iter().enumerate() {
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(
                        panel.left + 7.0 * scale,
                        panel.top + 7.0 * scale + (i as f32) * item_h,
                        panel_w - 14.0 * scale,
                        item_h - 2.0 * scale,
                    ),
                    action: act,
                });
            }
            if has_beauty_slider {
                let track = RectF::new(
                    panel.left + 15.0 * scale,
                    panel.bottom - 26.0 * scale,
                    panel.right - 15.0 * scale,
                    panel.bottom - 8.0 * scale,
                );
                hits.push(PopoverHitItem {
                    rect: track,
                    action: PopoverAction::SetBeautyPaddingTrack,
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::SizeMenuPopup(_) => {
            let panel_w = 232.0 * scale;
            let row_h = 30.0 * scale;
            let presets = [(640, 480), (800, 600), (1280, 720), (1920, 1080), (1080, 1080)];
            let panel_h =
                12.0 * scale + 34.0 * scale + 30.0 * scale * 2.0 + 12.0 * scale + (presets.len() as f32) * row_h + 8.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let pad = 10.0 * scale;
            let half_w = (panel_w - pad * 2.0 - 4.0 * scale) * 0.5;
            let (px_x, dp_x) = if is_rtl {
                (panel.left + pad + half_w + 4.0 * scale, panel.left + pad)
            } else {
                (panel.left + pad, panel.left + pad + half_w + 4.0 * scale)
            };
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(px_x, panel.top + 11.0 * scale, half_w, 26.0 * scale),
                action: PopoverAction::SetSizeUnitDp(false),
            });
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(dp_x, panel.top + 11.0 * scale, half_w, 26.0 * scale),
                action: PopoverAction::SetSizeUnitDp(true),
            });
            let mut y = panel.top + 46.0 * scale;
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(panel.left + pad, y, panel_w - pad * 2.0, 28.0 * scale),
                action: PopoverAction::ToggleShowPos,
            });
            y += 30.0 * scale;
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(panel.left + pad, y, panel_w - pad * 2.0, 28.0 * scale),
                action: PopoverAction::ToggleShowUnit,
            });
            y += 38.0 * scale;
            for (pw, ph) in presets {
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(panel.left + pad, y, panel_w - pad * 2.0, row_h - 2.0 * scale),
                    action: PopoverAction::ApplyPresetSize(pw, ph),
                });
                y += row_h;
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::AspectRatioPopup(_) => {
            let panel_w = 248.0 * scale;
            let cell_w = (panel_w - 26.0 * scale) * 0.5;
            let cell_h = 30.0 * scale;
            let rows = ASPECT_RATIO_POPUP_DISPLAY_ORDER.len().div_ceil(2);
            let title_h = 28.0 * scale;
            let panel_h = 10.0 * scale + title_h + (rows as f32) * cell_h + 12.0 * scale + 32.0 * scale + 8.0 * scale;
            let panel = place_near(panel_w, panel_h);
            for (idx, &preset) in ASPECT_RATIO_POPUP_DISPLAY_ORDER.iter().enumerate() {
                let c = idx % 2;
                let r = idx / 2;
                let cx = if is_rtl {
                    panel.right - 10.0 * scale - ((c + 1) as f32) * cell_w - (c as f32) * 6.0 * scale
                } else {
                    panel.left + 10.0 * scale + (c as f32) * (cell_w + 6.0 * scale)
                };
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(
                        cx,
                        panel.top + 10.0 * scale + title_h + (r as f32) * cell_h,
                        cell_w,
                        cell_h - 3.0 * scale,
                    ),
                    action: PopoverAction::SelectAspectRatio(preset),
                });
            }
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(
                    panel.left + 10.0 * scale,
                    panel.bottom - 38.0 * scale,
                    panel_w - 20.0 * scale,
                    28.0 * scale,
                ),
                action: PopoverAction::SwapAspectRatio,
            });
            (panel.into(), hits)
        }

        ActiveCapturePopup::SubmenuPopup(st) => {
            let items: Vec<&'static str> = match st.kind {
                SubmenuKind::Shapes => vec!["rect", "ellipse", "line", "arrow"],
                SubmenuKind::Privacy => vec!["mosaic", "inpaint", "eraser"],
                SubmenuKind::TextTools => vec!["text", "ocr", "translate"],
                _ => vec!["copy", "save", "pin"],
            };
            let panel_w = 188.0 * scale;
            let row_h = 32.0 * scale;
            let panel_h = 14.0 * scale + (items.len() as f32) * row_h;
            let panel = place_near(panel_w, panel_h);
            for (i, id) in items.into_iter().enumerate() {
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(
                        panel.left + 7.0 * scale,
                        panel.top + 7.0 * scale + (i as f32) * row_h,
                        panel_w - 14.0 * scale,
                        row_h - 2.0 * scale,
                    ),
                    action: PopoverAction::SelectSubmenuTool(id.to_string()),
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::QrResultPopup(st) => {
            let panel_w = 300.0 * scale;
            let panel_h = 132.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let copy_x = if is_rtl { panel.right - 138.0 * scale } else { panel.left + 12.0 * scale };
            let close_x = if is_rtl { panel.left + 12.0 * scale } else { panel.right - 90.0 * scale };
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(copy_x, panel.bottom - 38.0 * scale, 126.0 * scale, 28.0 * scale),
                action: PopoverAction::CopyQrText(st.decoded_text.clone()),
            });
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(close_x, panel.bottom - 38.0 * scale, 78.0 * scale, 28.0 * scale),
                action: PopoverAction::ClosePopup,
            });
            (panel.into(), hits)
        }
    }
}

/// 渲染当前唯一展开的高定微晶二级 Popover（真实背景折射 + 矢量预览 + 胶囊 Switch + Apple Segmented 轨道）。
#[allow(clippy::too_many_arguments)]
pub fn draw_active_popup_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    anchor_rect: RectF,
    monitor: MonitorWorkArea,
    cursor_screen: (i32, i32),
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> RectF {
    if !ov.active_popup.is_open() {
        return RectF::default();
    }
    let (pop_rect, hits) = layout_active_popup(ov, anchor_rect, monitor);
    if !pop_rect.is_valid() {
        return RectF::default();
    }
    let scale = monitor.dpi_scale.clamp(0.85, 6.0);
    let screen_rc: RectF = pop_rect.into();
    let local_rc = RectF::new(
        screen_rc.left + origin_offset.0,
        screen_rc.top + origin_offset.1,
        screen_rc.right + origin_offset.0,
        screen_rc.bottom + origin_offset.1,
    );
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let cursor_pt = PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);

    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: scale,
        fast_interactive_mode: caps.is_software_adapter,
        overlay_style: floating_style,
        material,
    };
    draw_glass_panel(
        rt,
        local_rc,
        13.0 * scale,
        &gp_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    let i18n = OverlayI18n::global();
    let is_rtl = i18n.is_rtl();
    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };

    match &ov.active_popup {
        ActiveCapturePopup::None => {}

        ActiveCapturePopup::ToolbarCustomizer(_) => {
            let title = i18n.tr("自定义工具栏", "Customize Toolbar");
            let title_rc = if is_rtl {
                RectF::new(
                    local_rc.left + 180.0 * scale,
                    local_rc.top + 10.0 * scale,
                    local_rc.right - 12.0 * scale,
                    local_rc.top + 38.0 * scale,
                )
            } else {
                RectF::new(
                    local_rc.left + 12.0 * scale,
                    local_rc.top + 10.0 * scale,
                    local_rc.right - 180.0 * scale,
                    local_rc.top + 38.0 * scale,
                )
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &title,
                title_rc,
                palette.primary_text,
                12.8,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            // 预设按钮外包 Apple Segmented Control 内凹底槽
            let mut seg_box: Option<RectF> = None;
            for item in &hits {
                if matches!(item.action, PopoverAction::CustomizerApplyPreset(_)) {
                    let lr = to_local(item.rect);
                    seg_box = Some(match seg_box {
                        Some(b) => RectF::new(
                            b.left.min(lr.left),
                            b.top.min(lr.top),
                            b.right.max(lr.right),
                            b.bottom.max(lr.bottom),
                        ),
                        None => lr,
                    });
                }
            }
            if let Some(sb) = seg_box {
                draw_segmented_track_d2d(
                    rt,
                    RectF::new(sb.left - 2.0 * scale, sb.top - 1.5 * scale, sb.right + 2.0 * scale, sb.bottom + 1.5 * scale),
                    7.0 * scale,
                    scale,
                    palette.is_dark,
                );
            }
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.top + 46.0 * scale,
                scale,
                palette.is_dark,
            );
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.bottom - 44.0 * scale,
                scale,
                palette.is_dark,
            );

            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                match &item.action {
                    PopoverAction::ClosePopup => {
                        draw_button_pill(
                            rt,
                            lr,
                            6.5 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_danger: true,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                        render_vector_icon_d2d(
                            gfx,
                            rt,
                            VectorIconId::ActionClose,
                            lr,
                            if hovered { palette.danger_text } else { palette.icon_default },
                            None,
                        );
                    }
                    PopoverAction::CustomizerApplyPreset(p) => {
                        let lbl = match p {
                            CaptureToolbarPreset::Full => i18n.tr("全部", "All"),
                            CaptureToolbarPreset::Standard => i18n.tr("标准", "Balanced"),
                            CaptureToolbarPreset::Minimal => i18n.tr("精简", "Compact"),
                        };
                        let active = ov.toolbar_hidden == hidden_ids_for_preset(*p);
                        if active {
                            draw_segmented_active_card_d2d(rt, lr, 5.5 * scale, scale, palette.is_dark);
                        } else if hovered {
                            draw_button_pill(
                                rt,
                                lr,
                                5.5 * scale,
                                &ButtonPillState { is_hovered: true, alpha: 1.0, ..Default::default() },
                                palette,
                            );
                        }
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lr,
                            if active { palette.accent_text } else { palette.secondary_text },
                            11.8,
                            if active { TextWeight::SemiBold } else { TextWeight::Medium },
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    PopoverAction::CustomizerReset => {
                        let lbl = i18n.tr("重置", "Reset");
                        draw_button_pill(
                            rt,
                            lr,
                            7.0 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_danger: true,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lr,
                            palette.danger_text,
                            11.8,
                            TextWeight::SemiBold,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    PopoverAction::CustomizerToggleTool(id) => {
                        let visible = !ov.toolbar_hidden.iter().any(|h| h == id);
                        draw_button_pill(
                            rt,
                            lr,
                            7.0 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_active: visible,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                        // 左侧精致勾选方框
                        let chk_sz = 13.0 * scale;
                        let chk_x = if is_rtl { lr.right - 7.0 * scale - chk_sz } else { lr.left + 7.0 * scale };
                        let chk_y = (lr.top + lr.bottom - chk_sz) * 0.5;
                        let chk_rc = RectF::from_xywh(chk_x, chk_y, chk_sz, chk_sz);
                        if visible {
                            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
                                unsafe {
                                    rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(chk_rc), 3.5 * scale), &br);
                                }
                            }
                            draw_checkmark_d2d(
                                gfx,
                                rt,
                                chk_x + chk_sz * 0.5,
                                chk_y + chk_sz * 0.5,
                                scale * 0.72,
                                ColorF::WHITE,
                            );
                        } else if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) } {
                            unsafe {
                                rt.DrawRoundedRectangle(&rounded_rect(rect_f_to_d2d(chk_rc), 3.5 * scale), &br, 1.2 * scale, None);
                            }
                        }

                        let icon_sz = 16.0 * scale;
                        let icon_x = if is_rtl { chk_x - 5.0 * scale - icon_sz } else { chk_rc.right + 6.0 * scale };
                        let icon_rc = RectF::from_xywh(icon_x, (lr.top + lr.bottom - icon_sz) * 0.5, icon_sz, icon_sz);
                        render_vector_icon_d2d(
                            gfx,
                            rt,
                            icon_for_tool_id(id),
                            icon_slot_for_optical_size(icon_rc.center(), icon_sz),
                            if visible { palette.accent_text } else { palette.secondary_text },
                            None,
                        );
                        let lbl = localized_label_for_tool_id(id);
                        let lbl_rc = if is_rtl {
                            RectF::new(lr.left + 6.0 * scale, lr.top, icon_rc.left - 5.0 * scale, lr.bottom)
                        } else {
                            RectF::new(icon_rc.right + 5.0 * scale, lr.top, lr.right - 6.0 * scale, lr.bottom)
                        };
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lbl_rc,
                            if visible { palette.primary_text } else { palette.secondary_text },
                            11.8,
                            TextWeight::Medium,
                            if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    _ => {}
                }
            }
        }

        ActiveCapturePopup::StylePopover(st) => {
            let title = match st.kind {
                StylePopoverType::ShapeBorder => i18n.tr("边框", "Border"),
                StylePopoverType::ShapeFill => i18n.tr("填充", "Fill"),
                StylePopoverType::TextStyle => i18n.tr("文本样式", "Text Style"),
                StylePopoverType::ArrowAppearance => i18n.tr("箭头外描边", "Arrow Outline"),
                StylePopoverType::BeautyShell => i18n.tr("美化外壳", "Beautify"),
                _ => i18n.tr("序号", "Number"),
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &title,
                if is_rtl {
                    RectF::new(local_rc.left + 64.0 * scale, local_rc.top + 10.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 34.0 * scale)
                } else {
                    RectF::new(local_rc.left + 12.0 * scale, local_rc.top + 10.0 * scale, local_rc.right - 64.0 * scale, local_rc.top + 34.0 * scale)
                },
                palette.primary_text,
                12.5,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.top + 40.0 * scale,
                scale,
                palette.is_dark,
            );

            // 粗细段标题 + 右侧主题色数值胶囊 + Apple Segmented 内凹轨道
            let cap_y = local_rc.bottom - 66.0 * scale;
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                cap_y - 4.0 * scale,
                scale,
                palette.is_dark,
            );
            let width_label = if st.kind == StylePopoverType::ArrowAppearance {
                i18n.tr("描边", "Outline")
            } else {
                i18n.tr("粗细", "Width")
            };
            let width_val = if st.kind == StylePopoverType::ArrowAppearance {
                ov.preferences.current_arrow_outline_width.clamp(0, 12)
            } else {
                ov.preferences.current_stroke_width.clamp(1, 32)
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &width_label,
                RectF::new(local_rc.left + 12.0 * scale, cap_y, local_rc.right - 68.0 * scale, cap_y + 20.0 * scale),
                palette.secondary_text,
                11.8,
                TextWeight::Medium,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            draw_value_badge_d2d(
                gfx,
                rt,
                RectF::from_xywh(local_rc.right - 56.0 * scale, cap_y + 1.0 * scale, 44.0 * scale, 18.0 * scale),
                &format!("{width_val} px"),
                scale,
                palette,
            );
            let seg_track = RectF::new(
                local_rc.left + 12.0 * scale,
                local_rc.bottom - 42.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.bottom - 12.0 * scale,
            );
            draw_segmented_track_d2d(rt, seg_track, 8.0 * scale, scale, palette.is_dark);

            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                match item.action {
                    PopoverAction::TogglePopoverBool => {
                        let on = match st.kind {
                            StylePopoverType::ShapeFill => ov.preferences.current_fill_mode,
                            StylePopoverType::ShapeBorder => ov.preferences.current_shape_border_enabled,
                            StylePopoverType::ArrowAppearance => ov.preferences.current_arrow_shadow,
                            StylePopoverType::BeautyShell => ov.beauty_shell.enabled,
                            _ => true,
                        };
                        draw_capsule_switch_d2d(rt, lr, on, hovered, scale, palette);
                    }
                    PopoverAction::SelectColor(c) => {
                        let active_col = match st.kind {
                            StylePopoverType::ShapeFill => ov.preferences.current_shape_fill_color,
                            StylePopoverType::ArrowAppearance => ov.preferences.current_arrow_outline_color,
                            _ => ov.preferences.current_color,
                        };
                        let is_selected = active_col.r == c.r
                            && active_col.g == c.g
                            && active_col.b == c.b;
                        draw_preset_color_swatch(
                            rt,
                            lr,
                            c.to_color_f(),
                            scale,
                            hovered || is_selected,
                            None,
                        );
                        if is_selected {
                            let outer = RectF::new(
                                lr.left - 2.4 * scale,
                                lr.top - 2.4 * scale,
                                lr.right + 2.4 * scale,
                                lr.bottom + 2.4 * scale,
                            );
                            if let Ok(ring) = unsafe {
                                rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
                            } {
                                unsafe {
                                    rt.DrawRoundedRectangle(
                                        &rounded_rect(rect_f_to_d2d(outer), 7.5 * scale),
                                        &ring,
                                        1.9 * scale,
                                        None,
                                    );
                                }
                            }
                        }
                    }
                    PopoverAction::SelectStrokeWidth(w_val) => {
                        let active = if st.kind == StylePopoverType::ArrowAppearance {
                            ov.preferences.current_arrow_outline_width == w_val
                        } else {
                            ov.preferences.current_stroke_width == w_val
                        };
                        if active {
                            draw_segmented_active_card_d2d(rt, lr, 6.0 * scale, scale, palette.is_dark);
                        } else if hovered {
                            draw_button_pill(
                                rt,
                                lr,
                                6.0 * scale,
                                &ButtonPillState { is_hovered: true, alpha: 1.0, ..Default::default() },
                                palette,
                            );
                        }
                        let dot_r = if st.kind == StylePopoverType::ArrowAppearance {
                            match w_val {
                                0 => 1.5,
                                1 => 2.3,
                                2 => 3.3,
                                3..=4 => 4.6,
                                _ => 6.0,
                            }
                        } else {
                            match w_val {
                                0..=2 => 2.2,
                                3..=4 => 3.3,
                                5..=6 => 4.4,
                                7..=10 => 5.6,
                                _ => 7.0,
                            }
                        } * scale;
                        let dot_col = if active {
                            palette.accent
                        } else if w_val == 0 {
                            palette.secondary_text
                        } else {
                            palette.primary_text
                        };
                        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
                            unsafe {
                                rt.FillEllipse(
                                    &d2d_ellipse(
                                        PointF::new((lr.left + lr.right) * 0.5, (lr.top + lr.bottom) * 0.5),
                                        dot_r,
                                        dot_r,
                                    ),
                                    &br,
                                );
                            }
                        }
                    }
                    _ => {}
                }
            }

            // 第 10 格（第二行第 5 列）精准嵌入彩虹自定义色环指示器
            let pad = 12.0 * scale;
            let sw_sz = 34.0 * scale;
            let gap = 12.5 * scale;
            let cust_x = if is_rtl {
                local_rc.left + pad
            } else {
                local_rc.left + pad + 4.0 * (sw_sz + gap)
            };
            let cust_y = local_rc.top + 48.0 * scale + (sw_sz + 8.0 * scale);
            draw_custom_color_indicator(
                rt,
                RectF::from_xywh(cust_x + 4.0 * scale, cust_y + 4.0 * scale, 26.0 * scale, 26.0 * scale),
                ov.preferences.current_color.to_color_f(),
                scale,
                palette.is_dark,
                ov.preferences.has_custom_color,
            );
        }

        ActiveCapturePopup::SliderPopup(st) => {
            let (title, val_str, norm) = match st.kind {
                SliderPopupType::StrokeWidth => (
                    i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                    format!("{} px", ov.preferences.current_stroke_width),
                    (ov.preferences.current_stroke_width as f32 - 1.0) / 31.0,
                ),
                SliderPopupType::CornerRadius | SliderPopupType::SelectionCornerRadius => (
                    i18n.tr("调节标注圆角", "Adjust Element Corner Radius"),
                    format!("{} px", ov.preferences.current_element_corner_radius.round() as i32),
                    ov.preferences.current_element_corner_radius / 48.0,
                ),
                SliderPopupType::TextFontSize => (
                    i18n.tr("调节文本字号", "Adjust Font Size"),
                    format!("{} px", ov.preferences.current_stroke_width.clamp(10, 144)),
                    (ov.preferences.current_stroke_width.clamp(10, 72) as f32 - 10.0) / 62.0,
                ),
                SliderPopupType::MosaicBlockSize => (
                    i18n.tr("调节马赛克粒度", "Adjust Mosaic Size"),
                    format!("{} px", ov.preferences.current_stroke_width.clamp(2, 40)),
                    (ov.preferences.current_stroke_width.clamp(2, 40) as f32 - 2.0) / 38.0,
                ),
                SliderPopupType::SpotlightDim => (
                    i18n.tr("调节聚光灯背景弱化度", "Adjust Spotlight Dimming"),
                    format!("{}%", (ov.preferences.current_spotlight_dim_alpha * 100.0).round() as i32),
                    (ov.preferences.current_spotlight_dim_alpha - 0.15) / 0.70,
                ),
                _ => (
                    i18n.tr("调节线条粗细", "Adjust Stroke Width"),
                    format!("{} px", ov.preferences.current_outline_width),
                    ov.preferences.current_outline_width as f32 / 12.0,
                ),
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &title,
                if is_rtl {
                    RectF::new(local_rc.left + 70.0 * scale, local_rc.top + 10.0 * scale, local_rc.right - 14.0 * scale, local_rc.top + 32.0 * scale)
                } else {
                    RectF::new(local_rc.left + 14.0 * scale, local_rc.top + 10.0 * scale, local_rc.right - 70.0 * scale, local_rc.top + 32.0 * scale)
                },
                palette.primary_text,
                12.0,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            let badge_rc = if is_rtl {
                RectF::from_xywh(local_rc.left + 14.0 * scale, local_rc.top + 11.0 * scale, 50.0 * scale, 20.0 * scale)
            } else {
                RectF::from_xywh(local_rc.right - 64.0 * scale, local_rc.top + 11.0 * scale, 50.0 * scale, 20.0 * scale)
            };
            draw_value_badge_d2d(gfx, rt, badge_rc, &val_str, scale, palette);

            if let Some(track_hit) = hits.first() {
                let tr = to_local(track_hit.rect);
                draw_polished_slider_d2d(
                    rt,
                    tr,
                    norm,
                    track_hit.rect.contains_point(cursor_pt),
                    scale,
                    palette,
                );
            }
        }

        ActiveCapturePopup::DropdownMenu(_) => {
            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                if matches!(item.action, PopoverAction::SetBeautyPaddingTrack) {
                    let sec_top = lr.top - 28.0 * scale;
                    draw_popover_divider_d2d(
                        rt,
                        local_rc.left + 11.0 * scale,
                        local_rc.right - 11.0 * scale,
                        sec_top - 4.0 * scale,
                        scale,
                        palette.is_dark,
                    );
                    draw_themed_text_with_options_d2d(
                        gfx,
                        rt,
                        &i18n.tr("内边距微调", "Padding"),
                        RectF::new(local_rc.left + 15.0 * scale, sec_top, local_rc.right - 66.0 * scale, sec_top + 20.0 * scale),
                        palette.secondary_text,
                        11.8,
                        TextWeight::Medium,
                        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                        TextParaAlign::Center,
                        &text_opts,
                    );
                    let pad_val = ov.beauty_shell.padding.clamp(0, 96);
                    let badge_txt = if pad_val == 0 {
                        i18n.tr("自动", "Auto")
                    } else {
                        format!("{pad_val} px")
                    };
                    draw_value_badge_d2d(
                        gfx,
                        rt,
                        RectF::from_xywh(local_rc.right - 60.0 * scale, sec_top + 1.0 * scale, 46.0 * scale, 18.0 * scale),
                        &badge_txt,
                        scale,
                        palette,
                    );
                    draw_polished_slider_d2d(rt, lr, (pad_val as f32) / 96.0, hovered, scale, palette);
                    continue;
                }

                let (lbl, active) = match &item.action {
                    PopoverAction::SelectLineStyle(ls) => (
                        match ls {
                            LineStyle::Solid => i18n.tr("实线", "Solid"),
                            LineStyle::Dashed => i18n.tr("虚线", "Dashed Line"),
                            LineStyle::Dotted => i18n.tr("点线", "Dotted"),
                            LineStyle::DashDot => i18n.tr("点划线", "Dash-Dot"),
                            LineStyle::Wavy => i18n.tr("波浪线", "Wavy"),
                        },
                        ov.preferences.current_line_style == *ls,
                    ),
                    PopoverAction::SelectArrowStyle(ar) => (
                        match ar {
                            ArrowStyle::Standard => i18n.tr("标准箭头", "Standard"),
                            ArrowStyle::Thin => i18n.tr("极简细箭", "Thin"),
                            ArrowStyle::Tech => i18n.tr("科技锐箭", "Tech"),
                            ArrowStyle::DoubleEnded => i18n.tr("双向箭头", "Double"),
                            ArrowStyle::SweepFade => i18n.tr("渐隐弧箭", "Sweep Fade"),
                            ArrowStyle::CubicRibbon => i18n.tr("丝带曲线", "Ribbon"),
                            ArrowStyle::HollowTapered => i18n.tr("空心锥形", "Hollow Tapered"),
                            ArrowStyle::SolidTapered => i18n.tr("实心锥形", "Solid Tapered"),
                        },
                        ov.preferences.current_arrow_style == *ar,
                    ),
                    PopoverAction::SelectNumberFormat(nf) => (
                        match nf {
                            NumberFormat::Arabic => i18n.tr("数字 (1, 2, 3)", "Numbers (1, 2, 3)"),
                            NumberFormat::UpperAlpha => i18n.tr("大写字母 (A, B, C)", "Upper (A, B, C)"),
                            NumberFormat::LowerAlpha => i18n.tr("小写字母 (a, b, c)", "Lower (a, b, c)"),
                            NumberFormat::Roman => i18n.tr("罗马数字 (I, II, III)", "Roman (I, II, III)"),
                            NumberFormat::Chinese => i18n.tr("中文数字 (一, 二, 三)", "Chinese (一, 二, 三)"),
                        },
                        ov.preferences.current_number_format == *nf,
                    ),
                    PopoverAction::SelectMagnifierStyle(ms) => (
                        match ms {
                            MagnifierCalloutStyle::TangentFrustum => i18n.tr("切线梯形", "Tangent Frustum"),
                            MagnifierCalloutStyle::ElbowLeader => i18n.tr("折线引出", "Elbow Leader"),
                            MagnifierCalloutStyle::DashedDirect => i18n.tr("虚线直连", "Dashed Direct"),
                            MagnifierCalloutStyle::CenterPointer => i18n.tr("中心指针", "Center Pointer"),
                        },
                        ov.preferences.current_magnifier_callout_style == *ms,
                    ),
                    PopoverAction::SelectFontFamily(f) => (
                        if f.is_empty() { i18n.tr("系统自动", "System Auto") } else { f.clone() },
                        ov.preferences.current_text_font_family == *f,
                    ),
                    PopoverAction::SelectBeautyStyle(bs) => (
                        match bs {
                            BeautyShellStyle::Canvas => i18n.tr("画布衬底", "Canvas"),
                            BeautyShellStyle::MacOsWindow => i18n.tr("macOS 窗口", "macOS Window"),
                            BeautyShellStyle::MinimalFrame => i18n.tr("边框柔影", "Minimal Frame"),
                            BeautyShellStyle::TornEdge => i18n.tr("底边撕裂", "Torn Edge"),
                        },
                        ov.beauty_shell.style == *bs,
                    ),
                    PopoverAction::SelectBeautyBg(bg) => (
                        match bg {
                            BeautyBackgroundType::StudioSlate => i18n.tr("演播室灰", "Studio Slate"),
                            BeautyBackgroundType::PaperChalk => i18n.tr("纯白粉笔", "Paper Chalk"),
                            BeautyBackgroundType::SilkMist => i18n.tr("丝绸薄雾", "Silk Mist"),
                            BeautyBackgroundType::MidnightGraphite => i18n.tr("极夜石墨", "Midnight Graphite"),
                            BeautyBackgroundType::PureMinimal => i18n.tr("纯简极净", "Pure Minimal"),
                            BeautyBackgroundType::AiryGlacier => i18n.tr("冰川晴空", "Airy Glacier"),
                            BeautyBackgroundType::DuskMountains => i18n.tr("暮色山岚", "Dusk Mountains"),
                            BeautyBackgroundType::MistyLakeDawn => i18n.tr("雾湖晨曦", "Misty Lake Dawn"),
                        },
                        ov.beauty_shell.bg_type == *bg,
                    ),
                    _ => (String::new(), false),
                };

                if hovered || active {
                    draw_button_pill(
                        rt,
                        lr,
                        6.5 * scale,
                        &ButtonPillState {
                            is_hovered: hovered,
                            is_active: active,
                            alpha: 1.0,
                            ..Default::default()
                        },
                        palette,
                    );
                }

                let fg = if active { palette.accent_text } else { palette.primary_text };
                let lead_w = 28.0 * scale;
                let lead_rc = if is_rtl {
                    RectF::from_xywh(lr.right - 8.0 * scale - lead_w, lr.top + 6.0 * scale, lead_w, lr.height() - 12.0 * scale)
                } else {
                    RectF::from_xywh(lr.left + 8.0 * scale, lr.top + 6.0 * scale, lead_w, lr.height() - 12.0 * scale)
                };
                match &item.action {
                    PopoverAction::SelectLineStyle(ls) => {
                        draw_line_style_preview_d2d(gfx, rt, lead_rc, *ls, scale, fg);
                    }
                    PopoverAction::SelectArrowStyle(ar) => {
                        draw_arrow_style_preview_d2d(gfx, rt, lead_rc, *ar, scale, fg);
                    }
                    PopoverAction::SelectBeautyBg(bg) => {
                        draw_beauty_bg_swatch_d2d(
                            rt,
                            (lead_rc.left + lead_rc.right) * 0.5,
                            (lead_rc.top + lead_rc.bottom) * 0.5,
                            6.5 * scale,
                            *bg,
                            palette.is_dark,
                        );
                    }
                    PopoverAction::SelectBeautyStyle(bs) => {
                        draw_beauty_style_preview_d2d(rt, lead_rc.inset(4.0 * scale, 0.0), *bs, scale, fg);
                    }
                    PopoverAction::SelectMagnifierStyle(ms) => {
                        draw_magnifier_style_preview_d2d(gfx, rt, lead_rc, *ms, scale, fg);
                    }
                    PopoverAction::SelectNumberFormat(nf) => {
                        let cx = (lead_rc.left + lead_rc.right) * 0.5;
                        let cy = (lead_rc.top + lead_rc.bottom) * 0.5;
                        let r = 8.5 * scale;
                        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_soft_bg), None) } {
                            unsafe { rt.FillEllipse(&d2d_ellipse(PointF::new(cx, cy), r, r), &br); }
                        }
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &nf.format_value(1),
                            RectF::from_xywh(cx - r, cy - r, r * 2.0, r * 2.0),
                            palette.accent_text,
                            11.8,
                            TextWeight::SemiBold,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    PopoverAction::SelectFontFamily(_) => {
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            "Aa",
                            lead_rc,
                            if active { palette.accent_text } else { palette.secondary_text },
                            12.0,
                            TextWeight::SemiBold,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    _ => {}
                }

                let text_rc = if is_rtl {
                    RectF::new(lr.left + 26.0 * scale, lr.top, lead_rc.left - 6.0 * scale, lr.bottom)
                } else {
                    RectF::new(lead_rc.right + 6.0 * scale, lr.top, lr.right - 26.0 * scale, lr.bottom)
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &lbl,
                    text_rc,
                    fg,
                    12.0,
                    if active { TextWeight::SemiBold } else { TextWeight::Medium },
                    if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                    TextParaAlign::Center,
                    &text_opts,
                );
                if active {
                    let ck_x = if is_rtl { lr.left + 14.0 * scale } else { lr.right - 14.0 * scale };
                    draw_checkmark_d2d(gfx, rt, ck_x, (lr.top + lr.bottom) * 0.5, scale, palette.accent_text);
                }
            }
        }

        ActiveCapturePopup::SizeMenuPopup(_) => {
            // 顶部 Apple Segmented Control `px | dp` 内凹分段轨
            let track_rc = RectF::from_xywh(
                local_rc.left + 9.0 * scale,
                local_rc.top + 9.5 * scale,
                local_rc.width() - 18.0 * scale,
                29.0 * scale,
            );
            draw_segmented_track_d2d(rt, track_rc, 7.5 * scale, scale, palette.is_dark);
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.top + 108.0 * scale,
                scale,
                palette.is_dark,
            );

            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                match item.action {
                    PopoverAction::SetSizeUnitDp(dp) => {
                        let active = ov.size_unit_dp == dp;
                        if active {
                            draw_segmented_active_card_d2d(rt, lr, 6.0 * scale, scale, palette.is_dark);
                        } else if hovered {
                            draw_button_pill(
                                rt,
                                lr,
                                6.0 * scale,
                                &ButtonPillState { is_hovered: true, alpha: 1.0, ..Default::default() },
                                palette,
                            );
                        }
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            if dp { "dp" } else { "px" },
                            lr,
                            if active { palette.accent_text } else { palette.secondary_text },
                            12.0,
                            if active { TextWeight::SemiBold } else { TextWeight::Medium },
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    PopoverAction::ToggleShowPos | PopoverAction::ToggleShowUnit => {
                        let (lbl, on) = if matches!(item.action, PopoverAction::ToggleShowPos) {
                            (i18n.tr("坐标 (X, Y)", "Coordinates"), ov.show_pos_in_hud)
                        } else {
                            (i18n.tr("单位标签", "Unit Tag"), ov.show_unit_in_hud)
                        };
                        if hovered {
                            draw_button_pill(
                                rt,
                                lr,
                                6.5 * scale,
                                &ButtonPillState { is_hovered: true, alpha: 1.0, ..Default::default() },
                                palette,
                            );
                        }
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            RectF::new(lr.left + 8.0 * scale, lr.top, lr.right - 44.0 * scale, lr.bottom),
                            palette.primary_text,
                            12.0,
                            TextWeight::Medium,
                            if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                            TextParaAlign::Center,
                            &text_opts,
                        );
                        draw_capsule_switch_d2d(
                            rt,
                            RectF::new(lr.left, lr.top, lr.right - 6.0 * scale, lr.bottom),
                            on,
                            hovered,
                            scale,
                            palette,
                        );
                    }
                    PopoverAction::ApplyPresetSize(pw, ph) => {
                        if hovered {
                            draw_button_pill(
                                rt,
                                lr,
                                6.5 * scale,
                                &ButtonPillState { is_hovered: true, alpha: 1.0, ..Default::default() },
                                palette,
                            );
                        }
                        let ratio_hint = match (pw, ph) {
                            (640, 480) | (800, 600) => "4:3",
                            (1280, 720) | (1920, 1080) => "16:9",
                            (1080, 1080) => "1:1",
                            _ => "",
                        };
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &format!("{pw} × {ph}"),
                            RectF::new(lr.left + 8.0 * scale, lr.top, lr.right - 48.0 * scale, lr.bottom),
                            palette.primary_text,
                            12.0,
                            TextWeight::Medium,
                            if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                            TextParaAlign::Center,
                            &text_opts,
                        );
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            ratio_hint,
                            RectF::new(lr.right - 46.0 * scale, lr.top, lr.right - 8.0 * scale, lr.bottom),
                            palette.muted_text,
                            11.8,
                            TextWeight::Medium,
                            TextAlign::Trailing,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    _ => {}
                }
            }
        }

        ActiveCapturePopup::AspectRatioPopup(_) => {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &i18n.tr("选区宽高比", "Aspect Ratio"),
                RectF::new(local_rc.left + 12.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 32.0 * scale),
                palette.primary_text,
                12.2,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            draw_popover_divider_d2d(
                rt,
                local_rc.left + 12.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.bottom - 45.0 * scale,
                scale,
                palette.is_dark,
            );

            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                match item.action {
                    PopoverAction::SelectAspectRatio(p) => {
                        let active = ov.aspect_ratio == p;
                        if hovered || active {
                            draw_button_pill(
                                rt,
                                lr,
                                6.5 * scale,
                                &ButtonPillState {
                                    is_hovered: hovered,
                                    is_active: active,
                                    alpha: 1.0,
                                    ..Default::default()
                                },
                                palette,
                            );
                        }
                        let fg = if active { palette.accent_text } else { palette.primary_text };
                        let box_rc = RectF::from_xywh(
                            if is_rtl { lr.right - 22.0 * scale } else { lr.left + 8.0 * scale },
                            lr.top + 6.0 * scale,
                            15.0 * scale,
                            lr.height() - 12.0 * scale,
                        );
                        draw_aspect_ratio_preview_d2d(rt, box_rc, p, scale, if active { palette.accent } else { palette.secondary_text });
                        let lbl = aspect_ratio_short_label_localized(p, &i18n.tr("自由比例", "Free"));
                        let lbl_rc = if is_rtl {
                            RectF::new(lr.left + 20.0 * scale, lr.top, box_rc.left - 5.0 * scale, lr.bottom)
                        } else {
                            RectF::new(box_rc.right + 6.0 * scale, lr.top, lr.right - 20.0 * scale, lr.bottom)
                        };
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lbl_rc,
                            fg,
                            11.8,
                            if active { TextWeight::SemiBold } else { TextWeight::Medium },
                            if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                            TextParaAlign::Center,
                            &text_opts,
                        );
                        if active {
                            draw_checkmark_d2d(
                                gfx,
                                rt,
                                if is_rtl { lr.left + 11.0 * scale } else { lr.right - 11.0 * scale },
                                (lr.top + lr.bottom) * 0.5,
                                scale * 0.82,
                                palette.accent_text,
                            );
                        }
                    }
                    PopoverAction::SwapAspectRatio => {
                        draw_button_pill(
                            rt,
                            lr,
                            7.0 * scale,
                            &ButtonPillState { is_hovered: hovered, alpha: 1.0, ..Default::default() },
                            palette,
                        );
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &i18n.tr("互换宽高比", "Swap Orientation"),
                            lr,
                            if hovered { palette.accent_text } else { palette.primary_text },
                            12.0,
                            TextWeight::SemiBold,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    _ => {}
                }
            }
        }

        ActiveCapturePopup::SubmenuPopup(_) => {
            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                if let PopoverAction::SelectSubmenuTool(id) = &item.action {
                    let active = tool_id_is_active(ov, id);
                    if hovered || active {
                        draw_button_pill(
                            rt,
                            lr,
                            6.5 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_active: active,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                    }
                    let fg = if active { palette.accent_text } else { palette.primary_text };
                    let icon_sz = 16.0 * scale;
                    let icon_rc = RectF::from_xywh(
                        if is_rtl { lr.right - 10.0 * scale - icon_sz } else { lr.left + 10.0 * scale },
                        (lr.top + lr.bottom - icon_sz) * 0.5,
                        icon_sz,
                        icon_sz,
                    );
                    render_vector_icon_d2d(
                        gfx,
                        rt,
                        icon_for_tool_id(id),
                        icon_slot_for_optical_size(icon_rc.center(), icon_sz),
                        fg,
                        None,
                    );
                    let lbl_rc = if is_rtl {
                        RectF::new(lr.left + 26.0 * scale, lr.top, icon_rc.left - 8.0 * scale, lr.bottom)
                    } else {
                        RectF::new(icon_rc.right + 8.0 * scale, lr.top, lr.right - 26.0 * scale, lr.bottom)
                    };
                    draw_themed_text_with_options_d2d(
                        gfx,
                        rt,
                        &localized_label_for_tool_id(id),
                        lbl_rc,
                        fg,
                        12.0,
                        if active { TextWeight::SemiBold } else { TextWeight::Medium },
                        if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                        TextParaAlign::Center,
                        &text_opts,
                    );
                    if active {
                        draw_checkmark_d2d(
                            gfx,
                            rt,
                            if is_rtl { lr.left + 14.0 * scale } else { lr.right - 14.0 * scale },
                            (lr.top + lr.bottom) * 0.5,
                            scale,
                            palette.accent_text,
                        );
                    }
                }
            }
        }

        ActiveCapturePopup::QrResultPopup(st) => {
            let icon_rc = RectF::from_xywh(local_rc.left + 12.0 * scale, local_rc.top + 11.0 * scale, 16.0 * scale, 16.0 * scale);
            render_vector_icon_d2d(
                gfx,
                rt,
                VectorIconId::PropQrCode,
                icon_slot_for_optical_size(icon_rc.center(), 16.0 * scale),
                palette.accent_text,
                None,
            );
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &i18n.tr("二维码内容", "QR Code Result"),
                RectF::new(icon_rc.right + 6.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 30.0 * scale),
                palette.primary_text,
                12.2,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            let well_rc = RectF::new(
                local_rc.left + 12.0 * scale,
                local_rc.top + 34.0 * scale,
                local_rc.right - 12.0 * scale,
                local_rc.bottom - 46.0 * scale,
            );
            draw_segmented_track_d2d(rt, well_rc, 7.0 * scale, scale, palette.is_dark);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &st.decoded_text,
                well_rc.inset(8.0 * scale, 6.0 * scale),
                palette.primary_text,
                11.8,
                TextWeight::Medium,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Near,
                &TextDrawOptions {
                    wrap: true,
                    respect_text_scale: false,
                    ..Default::default()
                },
            );
            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                let is_copy = matches!(item.action, PopoverAction::CopyQrText(_));
                let lbl = if is_copy {
                    i18n.tr("复制二维码", "Copy QR")
                } else {
                    i18n.tr("关闭", "Close")
                };
                draw_button_pill(
                    rt,
                    lr,
                    7.0 * scale,
                    &ButtonPillState {
                        is_hovered: hovered,
                        is_confirm: is_copy,
                        alpha: 1.0,
                        ..Default::default()
                    },
                    palette,
                );
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &lbl,
                    lr,
                    if is_copy { palette.on_accent } else { palette.primary_text },
                    11.8,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &text_opts,
                );
            }
        }
    }

    screen_rc
}

fn tool_id_is_active(ov: &CaptureOverlayMultiMonitor, id: &str) -> bool {
    match id {
        "rect" => matches!(ov.active_tool, Some(MarkupTool::Rectangle | MarkupTool::RoundedRectangle)),
        "ellipse" => ov.active_tool == Some(MarkupTool::Ellipse),
        "line" => matches!(ov.active_tool, Some(MarkupTool::Line | MarkupTool::DashedLine)),
        "arrow" => matches!(ov.active_tool, Some(MarkupTool::Arrow | MarkupTool::CurvedArrow)),
        "mosaic" => matches!(ov.active_tool, Some(MarkupTool::Mosaic | MarkupTool::Blur)),
        "inpaint" => ov.active_tool == Some(MarkupTool::Inpaint),
        "eraser" => ov.active_tool == Some(MarkupTool::Eraser),
        "text" => matches!(ov.active_tool, Some(MarkupTool::Text | MarkupTool::CurvedText)),
        _ => false,
    }
}

/// 处理当前展开 Popover 的左键点击命中（返回 `true` 表示命中或已收起 Popover，阻止事件穿透至底层画布）。
pub fn handle_active_popup_click(
    ov: &mut CaptureOverlayMultiMonitor,
    pt_screen: (i32, i32),
    anchor_rect: RectF,
    monitor: MonitorWorkArea,
) -> bool {
    if !ov.active_popup.is_open() {
        return false;
    }
    let (pop_rect, hits) = layout_active_popup(ov, anchor_rect, monitor);
    let p = PointF::new(pt_screen.0 as f32, pt_screen.1 as f32);
    if !pop_rect.contains(p.x, p.y) {
        ov.set_active_popup(ActiveCapturePopup::None);
        return true;
    }

    for item in hits {
        if !item.rect.contains_point(p) {
            continue;
        }
        match item.action {
            PopoverAction::ClosePopup => {
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::CustomizerToggleTool(id) => {
                ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, &id);
                save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            }
            PopoverAction::CustomizerApplyPreset(preset) => {
                ov.toolbar_hidden = hidden_ids_for_preset(preset);
                save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            }
            PopoverAction::CustomizerReset => {
                ov.toolbar_order = DEFAULT_TOOLBAR_ORDER.iter().map(|s| (*s).to_string()).collect();
                ov.toolbar_hidden = hidden_ids_for_preset(CaptureToolbarPreset::Standard);
                save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            }
            PopoverAction::SelectColor(col) => {
                if let ActiveCapturePopup::StylePopover(st) = ov.active_popup {
                    match st.kind {
                        StylePopoverType::ShapeFill => {
                            ov.preferences.set_current_shape_fill_style(
                                true,
                                ov.preferences.current_shape_border_enabled,
                                col,
                            );
                        }
                        StylePopoverType::ArrowAppearance => {
                            ov.preferences.current_arrow_outline_color = col;
                        }
                        _ => {
                            ov.preferences.current_color = col;
                        }
                    }
                } else {
                    ov.preferences.current_color = col;
                }
                ov.preferences.commit_active_to_slots();
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectStrokeWidth(w_val) => {
                if matches!(
                    ov.active_popup,
                    ActiveCapturePopup::StylePopover(st) if st.kind == StylePopoverType::ArrowAppearance
                ) {
                    ov.preferences.current_arrow_outline_width = w_val.clamp(0, 12);
                } else {
                    ov.preferences.current_stroke_width = w_val.clamp(1, 32);
                    if matches!(
                        ov.active_popup,
                        ActiveCapturePopup::StylePopover(st) if st.kind == StylePopoverType::ShapeBorder
                    ) {
                        ov.preferences.current_shape_border_width = w_val.clamp(1, 32);
                    }
                }
                ov.preferences.commit_active_to_slots();
                sync_selected_element_from_preferences(ov);
            }
            PopoverAction::TogglePopoverBool => {
                if let ActiveCapturePopup::StylePopover(st) = ov.active_popup {
                    match st.kind {
                        StylePopoverType::ShapeFill => {
                            let next = !ov.preferences.current_fill_mode;
                            ov.preferences.set_current_fill_mode(next);
                        }
                        StylePopoverType::ShapeBorder => {
                            let next = !ov.preferences.current_shape_border_enabled;
                            let fc = ov.preferences.current_shape_fill_color;
                            ov.preferences.set_current_shape_fill_style(
                                ov.preferences.current_fill_mode,
                                next,
                                fc,
                            );
                        }
                        StylePopoverType::ArrowAppearance => {
                            ov.preferences.current_arrow_shadow = !ov.preferences.current_arrow_shadow;
                        }
                        StylePopoverType::BeautyShell => {
                            ov.beauty_shell.enabled = !ov.beauty_shell.enabled;
                        }
                        _ => {}
                    }
                }
                sync_selected_element_from_preferences(ov);
            }
            PopoverAction::SelectLineStyle(ls) => {
                ov.preferences.current_line_style = ls;
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectArrowStyle(ar) => {
                ov.preferences.current_arrow_style = ar;
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectNumberFormat(nf) => {
                ov.preferences.current_number_format = nf;
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectMagnifierStyle(ms) => {
                ov.preferences.current_magnifier_callout_style = ms;
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectFontFamily(f) => {
                ov.preferences.current_text_font_family = f;
                sync_selected_element_from_preferences(ov);
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectBeautyStyle(bs) => {
                ov.beauty_shell.enabled = true;
                ov.beauty_shell.style = bs;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectBeautyBg(bg) => {
                ov.beauty_shell.enabled = true;
                ov.beauty_shell.bg_type = bg;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SetBeautyPaddingTrack => {
                let norm = ((p.x - item.rect.left) / item.rect.width().max(1.0)).clamp(0.0, 1.0);
                ov.beauty_shell.enabled = true;
                ov.beauty_shell.padding = (norm * 96.0).round() as i32;
            }
            PopoverAction::SetSliderTrack => {
                let norm = ((p.x - item.rect.left) / item.rect.width().max(1.0)).clamp(0.0, 1.0);
                if let ActiveCapturePopup::SliderPopup(st) = ov.active_popup {
                    match st.kind {
                        SliderPopupType::StrokeWidth => {
                            ov.preferences.current_stroke_width = (1.0 + norm * 31.0).round() as i32;
                        }
                        SliderPopupType::CornerRadius | SliderPopupType::SelectionCornerRadius => {
                            ov.preferences.current_element_corner_radius = (norm * 48.0).round();
                        }
                        SliderPopupType::TextFontSize => {
                            ov.preferences.current_stroke_width = (10.0 + norm * 62.0).round() as i32;
                        }
                        SliderPopupType::MosaicBlockSize => {
                            ov.preferences.current_stroke_width = (2.0 + norm * 38.0).round() as i32;
                        }
                        SliderPopupType::SpotlightDim => {
                            ov.preferences.current_spotlight_dim_alpha = 0.15 + norm * 0.70;
                        }
                        _ => {
                            ov.preferences.current_outline_width = (norm * 12.0).round() as i32;
                        }
                    }
                    ov.preferences.commit_active_to_slots();
                    sync_selected_element_from_preferences(ov);
                }
            }
            PopoverAction::SetSizeUnitDp(dp) => {
                ov.size_unit_dp = dp;
            }
            PopoverAction::ToggleShowPos => {
                ov.show_pos_in_hud = !ov.show_pos_in_hud;
            }
            PopoverAction::ToggleShowUnit => {
                ov.show_unit_in_hud = !ov.show_unit_in_hud;
            }
            PopoverAction::ApplyPresetSize(pw, ph) => {
                if let Some(sel) = ov.selector.selection {
                    let next = RectI::new(sel.x, sel.y, sel.x + pw, sel.y + ph);
                    let clamped = t3k_capture_grab::clamp_rect_to_virtual_bounds(next, ov.virtual_bounds);
                    let _ = ov.selector.set_selection_clamped(
                        t3k_screen_selector::ScreenRect::new(
                            clamped.left,
                            clamped.top,
                            clamped.width(),
                            clamped.height(),
                        ),
                        4,
                    );
                }
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectAspectRatio(preset) => {
                ov.aspect_ratio = preset;
                if let Some(sel) = ov.selector.selection {
                    let cur = RectI::new(sel.x, sel.y, sel.x + sel.width, sel.y + sel.height);
                    let adj = compute_selection_rect_for_aspect_ratio(cur, preset, ov.virtual_bounds, 24.0);
                    let _ = ov.selector.set_selection_clamped(
                        t3k_screen_selector::ScreenRect::new(adj.left, adj.top, adj.width(), adj.height()),
                        4,
                    );
                }
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SwapAspectRatio => {
                let swapped = swap_aspect_ratio_preset(ov.aspect_ratio);
                ov.aspect_ratio = swapped;
                if let Some(sel) = ov.selector.selection {
                    let cur = RectI::new(sel.x, sel.y, sel.x + sel.width, sel.y + sel.height);
                    let adj = compute_selection_rect_for_aspect_ratio(cur, swapped, ov.virtual_bounds, 24.0);
                    let _ = ov.selector.set_selection_clamped(
                        t3k_screen_selector::ScreenRect::new(adj.left, adj.top, adj.width(), adj.height()),
                        4,
                    );
                }
            }
            PopoverAction::SelectSubmenuTool(id) => {
                let next_tool = match id.as_str() {
                    "rect" => Some(MarkupTool::Rectangle),
                    "ellipse" => Some(MarkupTool::Ellipse),
                    "line" => Some(MarkupTool::Line),
                    "arrow" => Some(MarkupTool::Arrow),
                    "mosaic" => Some(MarkupTool::Mosaic),
                    "inpaint" => Some(MarkupTool::Inpaint),
                    "eraser" => Some(MarkupTool::Eraser),
                    "text" => Some(MarkupTool::Text),
                    _ => None,
                };
                if let Some(t) = next_tool {
                    ov.active_tool = Some(t);
                    ov.preferences.select_tool(t);
                }
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::CopyQrText(txt) => {
                let _ = copy_text_to_clipboard(&txt);
                ov.loupe_toast_text = format!("QR: {}", txt.chars().take(18).collect::<String>());
                ov.set_active_popup(ActiveCapturePopup::None);
            }
        }
        return true;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::{
        AspectRatioPopupState, PopupRect, StylePopoverPopupState, SubmenuPopupState,
    };

    #[test]
    fn active_popup_9_branches_layout_clamped_and_click_applies_ratio_swap() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        let mon = MonitorWorkArea {
            bounds: RectF::new(0.0, 0.0, 1920.0, 1040.0),
            dpi_scale: 1.5,
        };
        let _ = ov.selector.set_selection_clamped(
            t3k_screen_selector::ScreenRect::new(200, 160, 800, 600),
            4,
        );

        // 1) 调色板弹窗夹紧在工作区内并命中 9 色预设块 + 粗细圆点档位
        ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState::default()));
        let anchor = RectF::from_xywh(1800.0, 980.0, 40.0, 32.0);
        let (panel_rc, hits) = layout_active_popup(&ov, anchor, mon);
        assert!(panel_rc.right <= mon.bounds.right + 1.0);
        assert!(panel_rc.bottom <= mon.bounds.bottom + 1.0);
        let width_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverAction::SelectStrokeWidth(9)))
            .expect("stroke width preset dot");
        let wx = ((width_hit.rect.left + width_hit.rect.right) * 0.5).round() as i32;
        let wy = ((width_hit.rect.top + width_hit.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (wx, wy), anchor, mon));
        assert_eq!(ov.preferences.current_stroke_width, 9);

        let first_color_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverAction::SelectColor(_)))
            .expect("palette color hit item");
        let cx = ((first_color_hit.rect.left + first_color_hit.rect.right) * 0.5).round() as i32;
        let cy = ((first_color_hit.rect.top + first_color_hit.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (cx, cy), anchor, mon));
        assert!(!ov.active_popup.is_open());

        // 2) 分组子菜单点击必须选中工具而非误隐藏工具
        ov.set_active_popup(ActiveCapturePopup::SubmenuPopup(SubmenuPopupState {
            kind: SubmenuKind::Shapes,
            rect: PopupRect::default(),
        }));
        let (_, sub_hits) = layout_active_popup(&ov, anchor, mon);
        let ellipse_hit = sub_hits
            .iter()
            .find(|h| matches!(&h.action, PopoverAction::SelectSubmenuTool(id) if id == "ellipse"))
            .expect("submenu ellipse tool");
        let ex = ((ellipse_hit.rect.left + ellipse_hit.rect.right) * 0.5).round() as i32;
        let ey = ((ellipse_hit.rect.top + ellipse_hit.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (ex, ey), anchor, mon));
        assert_eq!(ov.active_tool, Some(MarkupTool::Ellipse));
        assert!(!ov.active_popup.is_open());

        // 3) 比例菜单弹出并支持互换预设比例
        ov.set_active_popup(ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
            rect: PopupRect::default(),
            hovered_index: None,
        }));
        let (_, ratio_hits) = layout_active_popup(&ov, anchor, mon);
        let r16_9 = ratio_hits
            .iter()
            .find(|h| matches!(h.action, PopoverAction::SelectAspectRatio(AspectRatioPreset::Ratio16x9)))
            .expect("16:9 ratio preset");
        let rx = ((r16_9.rect.left + r16_9.rect.right) * 0.5).round() as i32;
        let ry = ((r16_9.rect.top + r16_9.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (rx, ry), anchor, mon));
        assert_eq!(ov.aspect_ratio, AspectRatioPreset::Ratio16x9);

        ov.set_active_popup(ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
            rect: PopupRect::default(),
            hovered_index: None,
        }));
        let (_, swap_hits) = layout_active_popup(&ov, anchor, mon);
        let swap = swap_hits
            .iter()
            .find(|h| matches!(h.action, PopoverAction::SwapAspectRatio))
            .expect("swap aspect ratio hit");
        let sx = ((swap.rect.left + swap.rect.right) * 0.5).round() as i32;
        let sy = ((swap.rect.top + swap.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (sx, sy), anchor, mon));
        assert_eq!(ov.aspect_ratio, AspectRatioPreset::Ratio9x16);
    }
}
