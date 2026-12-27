//! 截图二级 Popover 9 分支互斥引擎 (`popovers.rs`)。
//!
//! 严格驱动 `t3k_capture_markup::ActiveCapturePopup` 全量 9 分支：
//! 1. `ToolbarCustomizer`: 3 列工具显隐/排序矩阵、3 档预设 (`Full`/`Standard`/`Compact`)、重置与快捷键入口；
//! 2. `StylePopover`: 10 色块色板 (`draw_preset_color_swatch`) + 调色盘 (`draw_custom_color_indicator`) + 开关/参数微调；
//! 3. `DropdownMenu`: 线型 / 8 种箭头风格 / 序号格式 / 放大镜引出样式 / 字体 / 美壳样式与渐变背景；
//! 4. `SliderPopup`: 线宽 / 圆角 / 字号 / 马赛克粒度 / 聚光灯暗度 / 描边粗细无级拖拽滑块；
//! 5. `SubmenuPopup`: 图形 / 隐私 / 文本 / 保存分组子菜单；
//! 6. `SizeMenuPopup`: `px`/`dp` 分段开关、坐标/单位显示开关、5 项预设像素尺寸；
//! 7. `AspectRatioPopup`: 11 项 `ASPECT_RATIO_POPUP_DISPLAY_ORDER` 预设 + 宽高互换 (`Swap`)；
//! 8. `QrResultPopup`: 二维码解码结果展示与一键复制/打开链接；
//! 9. `None`: 收起状态（同一时刻至多 1 个弹层开启、`Esc` 优先收起）。

use t3k_capture_grab::selection::{
    ASPECT_RATIO_POPUP_DISPLAY_ORDER, aspect_ratio_short_label_localized,
    compute_selection_rect_for_aspect_ratio, swap_aspect_ratio_preset,
};
use t3k_capture_grab::{AspectRatioPreset};
use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, BeautyBackgroundType, BeautyShellStyle, DropdownType,
    LineStyle, MagnifierCalloutStyle, MarkupColor, NumberFormat, PopupRect, SliderPopupType,
    StylePopoverType, SubmenuKind,
};
use t3k_graphics::vector_icons::{draw_custom_color_indicator, draw_preset_color_swatch};
use t3k_graphics::{
    ButtonPillState, FloatingOverlayStyle, GlassPanelStyle, HudAvoidanceEngine, MonitorWorkArea,
    PointF, RectF, RectI, SurfaceMaterial, ThemePalette, VectorIconId, draw_button_pill,
    draw_glass_panel,
};
use t3k_i18n::UiLanguage;
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarPreset, DEFAULT_TOOLBAR_ORDER, hidden_ids_for_preset, icon_for_tool_id,
    localized_label_for_tool_id, normalize_toolbar_order, save_toolbar_custom_config,
    toggle_toolbar_hidden,
};
use crate::native_win::{
    color_to_d2d, draw_themed_text_with_options_d2d, render_vector_icon_d2d, TextDrawOptions,
};
use crate::capture::live_window::hud_renderer::copy_text_to_clipboard;
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

/// 10 色高级弹出调色板预设。
pub const POPOVER_COLOR_PALETTE: [MarkupColor; 10] = [
    MarkupColor::RED,
    MarkupColor::ORANGE,
    MarkupColor::YELLOW,
    MarkupColor::GREEN,
    MarkupColor::rgba(6, 182, 212, 255),
    MarkupColor::BLUE,
    MarkupColor::PURPLE,
    MarkupColor::rgba(236, 72, 153, 255),
    MarkupColor::BLACK,
    MarkupColor::WHITE,
];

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
    TogglePopoverBool,
    SelectLineStyle(LineStyle),
    SelectArrowStyle(ArrowStyle),
    SelectNumberFormat(NumberFormat),
    SelectMagnifierStyle(MagnifierCalloutStyle),
    SelectFontFamily(String),
    SelectBeautyStyle(BeautyShellStyle),
    SelectBeautyBg(BeautyBackgroundType),
    SetSliderTrack,
    SetSizeUnitDp(bool),
    ToggleShowPos,
    ToggleShowUnit,
    ApplyPresetSize(i32, i32),
    SelectAspectRatio(AspectRatioPreset),
    SwapAspectRatio,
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
        let above_y = anchor_rect.top - gap - h;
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
            let cell_w = if is_zh { 132.0 } else { 154.0 } * scale;
            let cell_h = 30.0 * scale;
            let col_gap = 6.0 * scale;
            let pad_x = 12.0 * scale;
            let header_h = 34.0 * scale;
            let footer_h = 34.0 * scale;
            let panel_w = pad_x * 2.0 + (cols as f32) * cell_w + ((cols - 1) as f32) * col_gap;
            let panel_h = 12.0 * scale + header_h + (rows as f32) * cell_h + 10.0 * scale + footer_h + 10.0 * scale;
            let panel = place_near(panel_w, panel_h);

            // Header presets & close (RTL mirrored)
            let close_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad_x } else { panel.right - pad_x - 26.0 * scale },
                panel.top + 10.0 * scale,
                26.0 * scale,
                26.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: close_rc,
                action: PopoverAction::ClosePopup,
            });
            let preset_w = if is_zh { 48.0 } else { 62.0 } * scale;
            if is_rtl {
                let mut px = close_rc.right + 8.0 * scale;
                for preset in [
                    CaptureToolbarPreset::Minimal,
                    CaptureToolbarPreset::Standard,
                    CaptureToolbarPreset::Full,
                ] {
                    let pr = RectF::from_xywh(px, panel.top + 11.0 * scale, preset_w, 24.0 * scale);
                    hits.push(PopoverHitItem {
                        rect: pr,
                        action: PopoverAction::CustomizerApplyPreset(preset),
                    });
                    px += preset_w + 6.0 * scale;
                }
            } else {
                let mut px = close_rc.left - 8.0 * scale;
                for preset in [
                    CaptureToolbarPreset::Minimal,
                    CaptureToolbarPreset::Standard,
                    CaptureToolbarPreset::Full,
                ] {
                    let pr = RectF::from_xywh(px - preset_w, panel.top + 11.0 * scale, preset_w, 24.0 * scale);
                    hits.push(PopoverHitItem {
                        rect: pr,
                        action: PopoverAction::CustomizerApplyPreset(preset),
                    });
                    px -= preset_w + 6.0 * scale;
                }
            }

            let grid_top = panel.top + 12.0 * scale + header_h;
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
                    rect: RectF::from_xywh(cx, cy, cell_w, cell_h - 3.0 * scale),
                    action: PopoverAction::CustomizerToggleTool(id.clone()),
                });
            }

            let reset_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad_x } else { panel.right - pad_x - 84.0 * scale },
                panel.bottom - 10.0 * scale - 28.0 * scale,
                84.0 * scale,
                28.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: reset_rc,
                action: PopoverAction::CustomizerReset,
            });
            (panel.into(), hits)
        }

        ActiveCapturePopup::StylePopover(_) => {
            let panel_w = 248.0 * scale;
            let panel_h = 134.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let pad = 12.0 * scale;
            let toggle_rc = RectF::from_xywh(
                if is_rtl { panel.left + pad } else { panel.right - pad - 56.0 * scale },
                panel.top + 10.0 * scale,
                56.0 * scale,
                24.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: toggle_rc,
                action: PopoverAction::TogglePopoverBool,
            });

            let sw_sz = 34.0 * scale;
            let gap = 10.0 * scale;
            let grid_y = panel.top + 46.0 * scale;
            for (idx, col) in POPOVER_COLOR_PALETTE.iter().enumerate() {
                let col_idx = idx % 5;
                let row_idx = idx / 5;
                let x = if is_rtl {
                    panel.right - pad - ((col_idx + 1) as f32) * sw_sz - (col_idx as f32) * gap
                } else {
                    panel.left + pad + (col_idx as f32) * (sw_sz + gap)
                };
                let r = RectF::from_xywh(
                    x,
                    grid_y + (row_idx as f32) * (sw_sz + 8.0 * scale),
                    sw_sz,
                    sw_sz,
                );
                hits.push(PopoverHitItem {
                    rect: r,
                    action: PopoverAction::SelectColor(*col),
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::SliderPopup(_) => {
            let panel_w = 236.0 * scale;
            let panel_h = 72.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let track = RectF::new(
                panel.left + 14.0 * scale,
                panel.top + 38.0 * scale,
                panel.right - 14.0 * scale,
                panel.bottom - 8.0 * scale,
            );
            hits.push(PopoverHitItem {
                rect: track,
                action: PopoverAction::SetSliderTrack,
            });
            (panel.into(), hits)
        }

        ActiveCapturePopup::DropdownMenu(st) => {
            let item_h = 30.0 * scale;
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
                DropdownType::TextFontFamily => vec![
                    PopoverAction::SelectFontFamily(String::new()),
                    PopoverAction::SelectFontFamily("Microsoft YaHei UI".into()),
                    PopoverAction::SelectFontFamily("Segoe UI".into()),
                    PopoverAction::SelectFontFamily("Consolas".into()),
                    PopoverAction::SelectFontFamily("Arial".into()),
                ],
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
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::AiryGlacier),
                    PopoverAction::SelectBeautyBg(BeautyBackgroundType::DuskMountains),
                ],
            };
            let panel_w = 186.0 * scale;
            let panel_h = 14.0 * scale + (rows.len() as f32) * item_h;
            let panel = place_near(panel_w, panel_h);
            for (i, act) in rows.into_iter().enumerate() {
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(
                        panel.left + 8.0 * scale,
                        panel.top + 7.0 * scale + (i as f32) * item_h,
                        panel_w - 16.0 * scale,
                        item_h - 2.0 * scale,
                    ),
                    action: act,
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::SizeMenuPopup(_) => {
            let panel_w = 216.0 * scale;
            let row_h = 28.0 * scale;
            let presets = [(640, 480), (800, 600), (1280, 720), (1920, 1080), (1080, 1080)];
            let panel_h = 14.0 * scale + 36.0 * scale + 30.0 * scale * 2.0 + (presets.len() as f32) * row_h;
            let panel = place_near(panel_w, panel_h);
            let pad = 10.0 * scale;
            let half_w = (panel_w - pad * 3.0) * 0.5;
            let (px_x, dp_x) = if is_rtl {
                (panel.left + pad * 2.0 + half_w, panel.left + pad)
            } else {
                (panel.left + pad, panel.left + pad * 2.0 + half_w)
            };
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(px_x, panel.top + 10.0 * scale, half_w, 26.0 * scale),
                action: PopoverAction::SetSizeUnitDp(false),
            });
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(dp_x, panel.top + 10.0 * scale, half_w, 26.0 * scale),
                action: PopoverAction::SetSizeUnitDp(true),
            });
            let mut y = panel.top + 44.0 * scale;
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(panel.left + pad, y, panel_w - pad * 2.0, 26.0 * scale),
                action: PopoverAction::ToggleShowPos,
            });
            y += 28.0 * scale;
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(panel.left + pad, y, panel_w - pad * 2.0, 26.0 * scale),
                action: PopoverAction::ToggleShowUnit,
            });
            y += 30.0 * scale;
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
            let panel_w = 224.0 * scale;
            let cell_w = (panel_w - 26.0 * scale) * 0.5;
            let cell_h = 28.0 * scale;
            let rows = ASPECT_RATIO_POPUP_DISPLAY_ORDER.len().div_ceil(2);
            let panel_h = 16.0 * scale + (rows as f32) * cell_h + 34.0 * scale;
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
                        panel.top + 10.0 * scale + (r as f32) * cell_h,
                        cell_w,
                        cell_h - 3.0 * scale,
                    ),
                    action: PopoverAction::SelectAspectRatio(preset),
                });
            }
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(
                    panel.left + 10.0 * scale,
                    panel.bottom - 34.0 * scale,
                    panel_w - 20.0 * scale,
                    26.0 * scale,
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
            let panel_w = 172.0 * scale;
            let row_h = 30.0 * scale;
            let panel_h = 14.0 * scale + (items.len() as f32) * row_h;
            let panel = place_near(panel_w, panel_h);
            for (i, id) in items.into_iter().enumerate() {
                hits.push(PopoverHitItem {
                    rect: RectF::from_xywh(
                        panel.left + 8.0 * scale,
                        panel.top + 7.0 * scale + (i as f32) * row_h,
                        panel_w - 16.0 * scale,
                        row_h - 2.0 * scale,
                    ),
                    action: PopoverAction::CustomizerToggleTool(id.to_string()),
                });
            }
            (panel.into(), hits)
        }

        ActiveCapturePopup::QrResultPopup(st) => {
            let panel_w = 280.0 * scale;
            let panel_h = 108.0 * scale;
            let panel = place_near(panel_w, panel_h);
            let copy_x = if is_rtl { panel.right - 132.0 * scale } else { panel.left + 12.0 * scale };
            let close_x = if is_rtl { panel.left + 12.0 * scale } else { panel.right - 88.0 * scale };
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(copy_x, panel.bottom - 36.0 * scale, 120.0 * scale, 26.0 * scale),
                action: PopoverAction::CopyQrText(st.decoded_text.clone()),
            });
            hits.push(PopoverHitItem {
                rect: RectF::from_xywh(close_x, panel.bottom - 36.0 * scale, 76.0 * scale, 26.0 * scale),
                action: PopoverAction::ClosePopup,
            });
            (panel.into(), hits)
        }
    }
}

/// 渲染当前唯一展开的二级 Popover（调用 `draw_glass_panel`、`draw_preset_color_swatch` 与 `draw_custom_color_indicator`）。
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
        None,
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
                    local_rc.left + 160.0 * scale,
                    local_rc.top + 8.0 * scale,
                    local_rc.right - 12.0 * scale,
                    local_rc.top + 36.0 * scale,
                )
            } else {
                RectF::new(
                    local_rc.left + 12.0 * scale,
                    local_rc.top + 8.0 * scale,
                    local_rc.right - 160.0 * scale,
                    local_rc.top + 36.0 * scale,
                )
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &title,
                title_rc,
                palette.primary_text,
                12.5,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
                match &item.action {
                    PopoverAction::ClosePopup => {
                        draw_button_pill(
                            rt,
                            lr,
                            6.0 * scale,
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
                            lr.inset(4.0 * scale, 4.0 * scale),
                            palette.icon_default,
                            None,
                        );
                    }
                    PopoverAction::CustomizerApplyPreset(p) => {
                        let lbl = match p {
                            CaptureToolbarPreset::Full => i18n.tr("全部", "All"),
                            CaptureToolbarPreset::Standard => i18n.tr("标准", "Balanced"),
                            CaptureToolbarPreset::Minimal => i18n.tr("精简", "Compact"),
                        };
                        draw_button_pill(
                            rt,
                            lr,
                            6.0 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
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
                            palette.secondary_text,
                            11.8,
                            TextWeight::Medium,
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
                            6.0 * scale,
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
                            6.5 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_active: visible,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                        let icon_rc = RectF::from_xywh(
                            if is_rtl { lr.right - 24.0 * scale } else { lr.left + 6.0 * scale },
                            lr.top + 4.0 * scale,
                            18.0 * scale,
                            lr.height() - 8.0 * scale,
                        );
                        render_vector_icon_d2d(
                            gfx,
                            rt,
                            icon_for_tool_id(id),
                            icon_rc,
                            if visible { palette.accent_text } else { palette.muted_text },
                            None,
                        );
                        let lbl = localized_label_for_tool_id(id);
                        let lbl_rc = if is_rtl {
                            RectF::new(lr.left + 6.0 * scale, lr.top, icon_rc.left - 4.0 * scale, lr.bottom)
                        } else {
                            RectF::new(icon_rc.right + 4.0 * scale, lr.top, lr.right - 6.0 * scale, lr.bottom)
                        };
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lbl_rc,
                            if visible { palette.primary_text } else { palette.muted_text },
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
                    RectF::new(local_rc.left + 80.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 34.0 * scale)
                } else {
                    RectF::new(local_rc.left + 12.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 80.0 * scale, local_rc.top + 34.0 * scale)
                },
                palette.primary_text,
                12.5,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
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
                        draw_button_pill(
                            rt,
                            lr,
                            6.0 * scale,
                            &ButtonPillState {
                                is_hovered: hovered,
                                is_active: on,
                                alpha: 1.0,
                                ..Default::default()
                            },
                            palette,
                        );
                        let lbl = if on {
                            i18n.tr("开", "On")
                        } else {
                            i18n.tr("关", "Off")
                        };
                        draw_themed_text_with_options_d2d(
                            gfx,
                            rt,
                            &lbl,
                            lr,
                            if on { palette.accent_text } else { palette.muted_text },
                            11.8,
                            TextWeight::SemiBold,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            &text_opts,
                        );
                    }
                    PopoverAction::SelectColor(c) => {
                        draw_preset_color_swatch(
                            rt,
                            lr,
                            c.to_color_f(),
                            scale,
                            hovered || ov.preferences.current_color == c,
                            None,
                        );
                    }
                    _ => {}
                }
            }
            let ind_x = if is_rtl {
                local_rc.left + 12.0 * scale
            } else {
                local_rc.right - 34.0 * scale
            };
            draw_custom_color_indicator(
                rt,
                RectF::from_xywh(ind_x, local_rc.bottom - 34.0 * scale, 22.0 * scale, 22.0 * scale),
                ov.preferences.current_color.to_color_f(),
                scale,
                palette.is_dark,
                true,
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
                    RectF::new(local_rc.left + 68.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 30.0 * scale)
                } else {
                    RectF::new(local_rc.left + 12.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 68.0 * scale, local_rc.top + 30.0 * scale)
                },
                palette.primary_text,
                11.8,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Trailing } else { TextAlign::Leading },
                TextParaAlign::Center,
                &text_opts,
            );
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &val_str,
                if is_rtl {
                    RectF::new(local_rc.left + 12.0 * scale, local_rc.top + 8.0 * scale, local_rc.left + 64.0 * scale, local_rc.top + 30.0 * scale)
                } else {
                    RectF::new(local_rc.right - 64.0 * scale, local_rc.top + 8.0 * scale, local_rc.right - 12.0 * scale, local_rc.top + 30.0 * scale)
                },
                palette.accent_text,
                11.8,
                TextWeight::SemiBold,
                if is_rtl { TextAlign::Leading } else { TextAlign::Trailing },
                TextParaAlign::Center,
                &text_opts,
            );
            if let Some(track_hit) = hits.first() {
                let tr = to_local(track_hit.rect);
                let cy = (tr.top + tr.bottom) * 0.5;
                let bar_h = 4.0 * scale;
                let bar_rc = rect_f(tr.left, cy - bar_h * 0.5, tr.right, cy + bar_h * 0.5);
                let n = norm.clamp(0.0, 1.0);
                let knob_x = tr.left + tr.width() * n;
                if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) }
                    && let Ok(fg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(bar_rc, bar_h * 0.5), &bg);
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(tr.left, bar_rc.top, knob_x, bar_rc.bottom), bar_h * 0.5),
                            &fg,
                        );
                        rt.FillEllipse(
                            &t3k_graphics::d2d_ellipse(PointF::new(knob_x, cy), 7.0 * scale, 7.0 * scale),
                            &fg,
                        );
                    }
                }
            }
        }

        ActiveCapturePopup::DropdownMenu(_)
        | ActiveCapturePopup::SizeMenuPopup(_)
        | ActiveCapturePopup::AspectRatioPopup(_)
        | ActiveCapturePopup::SubmenuPopup(_) => {
            for item in &hits {
                let lr = to_local(item.rect);
                let hovered = item.rect.contains_point(cursor_pt);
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
                            ArrowStyle::Standard => i18n.tr("标准", "Balanced"),
                            ArrowStyle::Thin => i18n.tr("细线", "Thin"),
                            ArrowStyle::Tech => i18n.tr("科技", "Tech"),
                            ArrowStyle::DoubleEnded => i18n.tr("双向箭头", "Double"),
                            ArrowStyle::SweepFade => i18n.tr("渐隐弧箭", "Sweep Fade"),
                            ArrowStyle::CubicRibbon => i18n.tr("丝带曲线", "Ribbon"),
                            ArrowStyle::HollowTapered => i18n.tr("空心锥形", "Hollow Tapered"),
                            ArrowStyle::SolidTapered => i18n.tr("实心锥形", "Solid Tapered"),
                        },
                        ov.preferences.current_arrow_style == *ar,
                    ),
                    PopoverAction::SelectNumberFormat(nf) => (
                        nf.format_value(1),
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
                        if f.is_empty() {
                            i18n.tr("自动", "Auto")
                        } else {
                            f.clone()
                        },
                        ov.preferences.current_text_font_family == *f,
                    ),
                    PopoverAction::SelectBeautyStyle(bs) => (
                        match bs {
                            BeautyShellStyle::Canvas => i18n.tr("画布衬底", "Canvas"),
                            BeautyShellStyle::MacOsWindow => "macOS".to_string(),
                            BeautyShellStyle::MinimalFrame => i18n.tr("边框柔影", "Framed"),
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
                    PopoverAction::SetSizeUnitDp(dp) => (
                        if *dp { "dp".to_string() } else { "px".to_string() },
                        ov.size_unit_dp == *dp,
                    ),
                    PopoverAction::ToggleShowPos => (
                        i18n.tr("坐标 (X, Y)", "Coordinates"),
                        ov.show_pos_in_hud,
                    ),
                    PopoverAction::ToggleShowUnit => (
                        i18n.tr("单位标签", "Unit Tag"),
                        ov.show_unit_in_hud,
                    ),
                    PopoverAction::ApplyPresetSize(pw, ph) => (format!("{pw} × {ph}"), false),
                    PopoverAction::SelectAspectRatio(p) => (
                        aspect_ratio_short_label_localized(*p, &i18n.tr("自由比例", "Free")),
                        ov.aspect_ratio == *p,
                    ),
                    PopoverAction::SwapAspectRatio => (i18n.tr("互换", "Swap"), false),
                    PopoverAction::CustomizerToggleTool(id) => (localized_label_for_tool_id(id), false),
                    _ => (String::new(), false),
                };
                draw_button_pill(
                    rt,
                    lr,
                    6.0 * scale,
                    &ButtonPillState {
                        is_hovered: hovered,
                        is_active: active,
                        alpha: 1.0,
                        ..Default::default()
                    },
                    palette,
                );
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &lbl,
                    RectF::new(lr.left + 8.0 * scale, lr.top, lr.right - 8.0 * scale, lr.bottom),
                    if active { palette.accent_text } else { palette.primary_text },
                    11.8,
                    if active { TextWeight::SemiBold } else { TextWeight::Medium },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &text_opts,
                );
            }
        }

        ActiveCapturePopup::QrResultPopup(st) => {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &st.decoded_text,
                RectF::new(
                    local_rc.left + 12.0 * scale,
                    local_rc.top + 10.0 * scale,
                    local_rc.right - 12.0 * scale,
                    local_rc.bottom - 42.0 * scale,
                ),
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
                let lbl = match &item.action {
                    PopoverAction::CopyQrText(_) => i18n.tr("复制二维码", "Copy QR"),
                    _ => i18n.tr("关闭", "Close"),
                };
                draw_button_pill(
                    rt,
                    lr,
                    6.0 * scale,
                    &ButtonPillState {
                        is_hovered: hovered,
                        is_confirm: matches!(item.action, PopoverAction::CopyQrText(_)),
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
                    if matches!(item.action, PopoverAction::CopyQrText(_)) {
                        palette.on_accent
                    } else {
                        palette.primary_text
                    },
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
                ov.preferences.current_color = col;
                ov.preferences.commit_active_to_slots();
                ov.set_active_popup(ActiveCapturePopup::None);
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
            }
            PopoverAction::SelectLineStyle(ls) => {
                ov.preferences.current_line_style = ls;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectArrowStyle(ar) => {
                ov.preferences.current_arrow_style = ar;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectNumberFormat(nf) => {
                ov.preferences.current_number_format = nf;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectMagnifierStyle(ms) => {
                ov.preferences.current_magnifier_callout_style = ms;
                ov.set_active_popup(ActiveCapturePopup::None);
            }
            PopoverAction::SelectFontFamily(f) => {
                ov.preferences.current_text_font_family = f;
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
    use t3k_capture_markup::{AspectRatioPopupState, PopupRect, StylePopoverPopupState};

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

        // 1) 调色板弹窗夹紧在工作区内并命中 10 色预设块
        ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState::default()));
        let anchor = RectF::from_xywh(1800.0, 980.0, 40.0, 32.0);
        let (panel_rc, hits) = layout_active_popup(&ov, anchor, mon);
        assert!(panel_rc.right <= mon.bounds.right + 1.0);
        assert!(panel_rc.bottom <= mon.bounds.bottom + 1.0);
        let first_color_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverAction::SelectColor(_)))
            .expect("palette color hit item");
        let cx = ((first_color_hit.rect.left + first_color_hit.rect.right) * 0.5).round() as i32;
        let cy = ((first_color_hit.rect.top + first_color_hit.rect.bottom) * 0.5).round() as i32;
        assert!(handle_active_popup_click(&mut ov, (cx, cy), anchor, mon));
        assert!(!ov.active_popup.is_open());

        // 2) 比例菜单弹出并支持互换预设比例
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
