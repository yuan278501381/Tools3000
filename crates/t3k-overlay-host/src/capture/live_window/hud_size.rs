//! 选区顶部尺寸 HUD (`hud_size.rs`) — 1:1 复刻 `main:src/capture/CaptureRendererSizeHud.cpp::drawSizeInfo`。
//!
//! 核心视觉与交互对齐要点：
//! - 底板统一走 `t3k_graphics::draw_glass_panel`（支持 5 档材质、实时毛玻璃折射、7 层柔影、1px 顶棱高光），
//!   在悬停、尺寸菜单展开或原地编辑态叠加 `palette.accent_border` 高亮描边；
//! - 精确 1:1 几何：`label_h = 36.0 * scale`、`pill_radius = 11.0 * scale`、`pad_x = 13.0 * scale`，
//!   DirectWrite `CreateTextLayout::GetMetrics()` 精准测宽；
//! - 左侧 14px 四角取景框细线框 + 可选坐标 `(x, y)` + `13*scale` 竖向微晶刻痕分隔线 + `14*scale` SemiBold
//!   主读数 `W × H`（原地编辑态渲染双独立圆角输入框 `[ W ] × [ H ]` + 聚焦强调描边 + 500ms 闪烁光标）；
//! - `px` 单位以 `secondary_text` 低调微沉 `0.8*scale` 贴合数字基线，`dp` 单位除以物理 `dpi_scale` 并套
//!   `20*scale` 强调微晶胶囊凸显；
//! - 右侧依次渲染 `R{N}px` 圆角徽章、`外壳`/`Shell` 徽章、「比例」微晶胶囊（自由比例常态中性轻灰、锁定/悬停/展开
//!   点亮强调色，内置折叠/展开微箭头）及最右端 `SizeMenu` 下拉指示微箭头；
//! - 避让引擎补齐 8 向手柄热区、标注元素包围盒、Loupe HUD、光标安全半径、ShortcutHint 卡片与 `last_edge` 稳定性记忆。

use t3k_capture_grab::selection::aspect_ratio_short_label_localized;
use t3k_capture_grab::AspectRatioPreset;
use t3k_capture_markup::MarkupTool;
use t3k_graphics::{
    FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle, HudAnchorEdge, HudAvoidanceEngine,
    HudObstacle, HudObstacleType, HudPlacementConfig, RectF, SurfaceMaterial, ThemePalette,
    draw_glass_panel,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::{D2D1_ROUNDED_RECT, ID2D1RenderTarget};
use windows_numerics::Vector2;

use crate::capture::capture_overlay::SizeInlineEditState;
use crate::capture::live_window::hud_renderer::{CaptureSceneRenderInput, compute_loupe_rect};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 尺寸 HUD 徽章与可点击命中区快照（物理虚拟画布坐标系）。
#[derive(Debug, Clone, Copy, Default)]
pub struct SizeHudLayout {
    pub outer_rect: RectF,
    pub body_hit_rect: RectF,
    pub aspect_chip_rect: RectF,
    /// 原地编辑态的宽度输入框屏幕矩形（支持鼠标直接点选切焦点）。
    pub inline_w_rect: RectF,
    /// 原地编辑态的高度输入框屏幕矩形（支持鼠标直接点选切焦点）。
    pub inline_h_rect: RectF,
    #[allow(dead_code)]
    pub ui_scale: f32,
}

/// 尺寸 HUD 扩展渲染上下文（与 `CaptureSceneRenderInput` 解耦，保持外部调用方零破坏兼容）。
pub struct SizeHudRenderContext<'a> {
    pub floating_style: FloatingOverlayStyle,
    pub material: SurfaceMaterial,
    pub backdrop: Option<&'a GlassBackdropContext>,
    pub caps: &'a RuntimeCapabilitiesSnapshot,
    pub is_size_menu_open: bool,
    pub is_aspect_popup_open: bool,
    pub inline_edit: Option<&'a SizeInlineEditState>,
    pub side_bar_rect: RectF,
    pub active_popup_rect: RectF,
    pub loupe_hud_rect: RectF,
    pub shortcut_hint_rect: RectF,
    pub last_edge: Option<HudAnchorEdge>,
}

/// 尺寸 HUD 完整上下文（供 1B 传入独立物理 DPI、多弹层障碍、交互态与动态圆镜参数）。
pub struct SizeHudFullContext<'a> {
    pub base: &'a SizeHudRenderContext<'a>,
    /// 显示器真实物理 DPI 缩放（`<= 0.0` 时回退 `sel_monitor.dpi_scale`）；`dp` 仅除以此值，绝不除以 `effectiveUiScale`。
    pub physical_dpi_scale: f32,
    /// 全量活跃弹层矩形切片（含级联子菜单、滑块、微面板等）。
    pub active_popup_rects: &'a [RectF],
    /// 是否正在进行选区拖拽、手柄微调、内角圆角拖拽、图元绘制或控制点操纵。
    pub is_interacting: bool,
    /// 当前激活的标注工具（用于锁定态动态放大镜障碍物避让）。
    pub active_tool: Option<MarkupTool>,
    /// 动态放大镜逻辑半径（默认 72）。
    pub dynamic_magnifier_radius: i32,
    /// 是否处于标绘/操纵中（该态下动态圆镜隐藏）。
    pub is_marking_or_manipulating: bool,
}

/// 尺寸 HUD 右侧微晶徽章规格（按 `main` 权威顺序：`[比例] -> [R{N}px] -> [外壳]`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SizeHudBadgeSpec {
    pub label: String,
    pub is_aspect: bool,
    pub emphasized: bool,
}

/// 纯函数：计算 `px` / `dp` 展示尺寸（`dp` 严格除以物理 DPI，与 UI 缩放解耦）。
pub fn compute_size_hud_display_dims(
    raw_w: i32,
    raw_h: i32,
    size_unit_dp: bool,
    physical_dpi_scale: f32,
) -> (i32, i32) {
    if size_unit_dp {
        let phys = physical_dpi_scale.clamp(1.0, 5.0);
        (
            ((raw_w as f32) / phys).round().max(1.0) as i32,
            ((raw_h as f32) / phys).round().max(1.0) as i32,
        )
    } else {
        (raw_w, raw_h)
    }
}

/// 纯函数：按 `main:CaptureRendererSizeHud.cpp:69-85` 严格顺序收集 `[比例] -> [R{N}px] -> [外壳]` 徽章。
#[allow(clippy::too_many_arguments)]
pub fn collect_size_hud_badges(
    has_locked_sel: bool,
    is_inline_editing: bool,
    is_rec: bool,
    aspect_ratio: AspectRatioPreset,
    is_aspect_popup_open: bool,
    corner_radius: f32,
    beauty_shell_enabled: bool,
    ratio_default_label: &str,
    shell_label: &str,
) -> Vec<SizeHudBadgeSpec> {
    let mut badges = Vec::with_capacity(3);
    if is_rec {
        return badges;
    }
    // 1. 比例芯片（最前，行内编辑态仅锁非 Free 比例时保留）
    if has_locked_sel && !is_inline_editing {
        let ratio_lbl = if aspect_ratio != AspectRatioPreset::Free {
            aspect_ratio_short_label_localized(aspect_ratio, ratio_default_label)
        } else {
            ratio_default_label.to_string()
        };
        badges.push(SizeHudBadgeSpec {
            label: ratio_lbl,
            is_aspect: true,
            emphasized: aspect_ratio != AspectRatioPreset::Free || is_aspect_popup_open,
        });
    } else if aspect_ratio != AspectRatioPreset::Free {
        badges.push(SizeHudBadgeSpec {
            label: aspect_ratio_short_label_localized(aspect_ratio, ratio_default_label),
            is_aspect: true,
            emphasized: true,
        });
    }
    // 2. 圆角徽章
    if corner_radius > 0.5 {
        badges.push(SizeHudBadgeSpec {
            label: format!("R{}px", corner_radius.round() as i32),
            is_aspect: false,
            emphasized: true,
        });
    }
    // 3. 美化外壳徽章
    if beauty_shell_enabled {
        badges.push(SizeHudBadgeSpec {
            label: shell_label.to_string(),
            is_aspect: false,
            emphasized: true,
        });
    }
    badges
}

/// 纯函数：判定 SizeHUD 当前帧是否应将光标安全圈加入避让障碍物（1:1 复刻 `CaptureRendererSizeHud.cpp:304-327` 三条件）。
pub fn should_avoid_cursor_in_size_hud(
    is_size_menu_open: bool,
    is_aspect_popup_open: bool,
    has_locked_sel: bool,
    is_interacting: bool,
    sel_rect: RectF,
    cursor_pos: (i32, i32),
    scale: f32,
) -> bool {
    if is_size_menu_open || is_aspect_popup_open {
        return false;
    }
    if !has_locked_sel || is_interacting {
        return true;
    }
    let cx = cursor_pos.0 as f32;
    let cy = cursor_pos.1 as f32;
    let cursor_inside_selection =
        cx >= sel_rect.left && cx <= sel_rect.right && cy >= sel_rect.top && cy <= sel_rect.bottom;
    if cursor_inside_selection {
        return true;
    }
    let mx = (sel_rect.left + sel_rect.right) * 0.5;
    let my = (sel_rect.top + sel_rect.bottom) * 0.5;
    let handle_safe_r = 26.0 * scale.clamp(1.0, 5.0);
    let handles = [
        (sel_rect.left, sel_rect.top),
        (mx, sel_rect.top),
        (sel_rect.right, sel_rect.top),
        (sel_rect.left, my),
        (sel_rect.right, my),
        (sel_rect.left, sel_rect.bottom),
        (mx, sel_rect.bottom),
        (sel_rect.right, sel_rect.bottom),
    ];
    handles
        .iter()
        .any(|&(hx, hy)| (cx - hx).hypot(cy - hy) <= handle_safe_r)
}

/// DirectWrite 精准测宽（`font_px` 为最终物理像素字号，已含 `scale`）。
pub(crate) fn measure_hud_text_width(
    gfx: &SharedGraphics,
    text: &str,
    font_px: f32,
    weight: TextWeight,
    font_family: Option<&str>,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let i18n = OverlayI18n::global();
    let family = font_family
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| i18n.preferred_font_family());
    let locale = i18n.dwrite_locale();
    let px = font_px.max(11.8);
    if let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            px,
            weight,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                px,
                weight,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                false,
                false,
            )
        })
        && let Some(w) = gfx.measure_text_width(text, &fmt)
    {
        return w;
    }
    // 离线回退估算（仅在无 DWrite 工厂时触发）
    text.chars()
        .map(|c| if c.is_ascii() { 0.56 * px } else { 0.96 * px })
        .sum()
}

/// 1:1 复刻 `main:CaptureRendererSizeHud.cpp::drawSizeInfo` 渲染选区顶部尺寸 HUD（兼容旧调用方）。
pub fn draw_size_hud_ex_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
    extra: &SizeHudRenderContext<'_>,
) -> (SizeHudLayout, Option<HudAnchorEdge>) {
    let full = SizeHudFullContext {
        base: extra,
        physical_dpi_scale: input.sel_monitor.dpi_scale.clamp(1.0, 5.0),
        active_popup_rects: &[],
        is_interacting: input.dragging_sel,
        active_tool: None,
        dynamic_magnifier_radius: 72,
        is_marking_or_manipulating: false,
    };
    draw_size_hud_full_d2d(gfx, rt, input, palette, &full)
}

/// 完整版 1:1 `drawSizeInfo`：支持独立物理 DPI 算 `dp`、多弹层避让、当帧 Loupe/动态圆镜避让与锁定态三条件光标避让。
pub fn draw_size_hud_full_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
    full: &SizeHudFullContext<'_>,
) -> (SizeHudLayout, Option<HudAnchorEdge>) {
    let extra = full.base;
    let has_locked_sel = input.sel.is_some();
    let target_rect = input.sel.or(input.snap_rect);
    let Some(rect_screen) = target_rect else {
        return (SizeHudLayout::default(), extra.last_edge);
    };
    if rect_screen.width() < 4 || rect_screen.height() < 4 {
        return (SizeHudLayout::default(), extra.last_edge);
    }

    let mon = input.sel_monitor;
    let scale = mon.dpi_scale.clamp(1.0, 5.0);
    let phys_dpi_scale = if full.physical_dpi_scale > 0.0 {
        full.physical_dpi_scale.clamp(1.0, 5.0)
    } else {
        scale
    };
    let i18n = OverlayI18n::global();

    let raw_w = rect_screen.width();
    let raw_h = rect_screen.height();
    // 1:1 对齐 main：dp 换算严格除以显示器真实物理 dpiScale，而非放大后的有效 UI 缩放比
    let (disp_w, disp_h) =
        compute_size_hud_display_dims(raw_w, raw_h, input.size_unit_dp, phys_dpi_scale);

    let inline_active = extra.inline_edit.filter(|e| e.active);
    let is_inline_editing = inline_active.is_some();

    let primary_font_px = 14.0 * scale;
    let badge_font_px = 12.0 * scale;

    // 坐标文本：预选探测态显示实时光标坐标，已锁定选区态显示选区左上角物理坐标
    let pos_text = if input.show_pos_in_hud {
        if has_locked_sel {
            format!("{}, {}", rect_screen.left, rect_screen.top)
        } else {
            format!("{}, {}", input.cursor_pos.0, input.cursor_pos.1)
        }
    } else {
        String::new()
    };

    let main_text = format!("{} × {}", disp_w, disp_h);
    let unit_text = if input.show_unit_in_hud {
        if input.size_unit_dp { "dp" } else { "px" }
    } else {
        ""
    };

    // 右侧微晶徽章列表（1:1 对齐 main：`[比例] -> [R{N}px] -> [外壳]`）
    let ratio_default_lbl = i18n.tr("比例", "Ratio");
    let shell_lbl = i18n.tr("外壳", "Shell");
    let badges = collect_size_hud_badges(
        has_locked_sel,
        is_inline_editing,
        input.is_rec,
        input.aspect_ratio,
        extra.is_aspect_popup_open,
        input.corner_radius,
        input.beauty_shell.enabled,
        &ratio_default_lbl,
        &shell_lbl,
    );

    // DirectWrite 精准测宽（1:1 复刻 CaptureRendererSizeHud.cpp 度量常数）
    let pad_x = 13.0 * scale;
    let label_h = 36.0 * scale;
    let pill_radius = 11.0 * scale;
    let icon_sz = 14.0 * scale;
    let icon_gap = 7.0 * scale;
    let divider_zone = if pos_text.is_empty() { 0.0 } else { 13.0 * scale };
    let pos_w = if pos_text.is_empty() {
        0.0
    } else {
        measure_hud_text_width(gfx, &pos_text, badge_font_px, TextWeight::Medium, None)
            + 2.0 * scale
    };

    let inline_box_w = 54.0 * scale;
    let inline_box_h = 24.0 * scale;
    let inline_x_w = 18.0 * scale;
    let main_w = if is_inline_editing {
        inline_box_w * 2.0 + inline_x_w
    } else {
        measure_hud_text_width(gfx, &main_text, primary_font_px, TextWeight::SemiBold, None)
            + 3.0 * scale
    };

    let unit_gap = if unit_text.is_empty() { 0.0 } else { 5.0 * scale };
    let unit_w = if unit_text.is_empty() {
        0.0
    } else if input.size_unit_dp {
        (measure_hud_text_width(gfx, unit_text, badge_font_px, TextWeight::SemiBold, None)
            + 12.0 * scale)
            .max(26.0 * scale)
    } else {
        measure_hud_text_width(gfx, unit_text, badge_font_px, TextWeight::Medium, None)
            + 2.0 * scale
    };

    let badge_h = 22.0 * scale;
    let badge_gap = 6.0 * scale;
    let badge_widths: Vec<f32> = badges
        .iter()
        .map(|b| {
            let tw = measure_hud_text_width(gfx, &b.label, badge_font_px, TextWeight::SemiBold, None);
            let arrow_extra = if b.is_aspect && has_locked_sel {
                12.0 * scale
            } else {
                0.0
            };
            (tw + 14.0 * scale + arrow_extra).max(if b.is_aspect { 44.0 * scale } else { 36.0 * scale })
        })
        .collect();
    let badges_total_w = if badge_widths.is_empty() {
        0.0
    } else {
        8.0 * scale
            + badge_widths.iter().sum::<f32>()
            + ((badge_widths.len().saturating_sub(1)) as f32) * badge_gap
    };

    // 右侧 SizeMenu 下拉微箭头保留区（已锁定选区态显示）
    let chevron_zone = if has_locked_sel { 18.0 * scale } else { 0.0 };

    let content_w = icon_sz
        + icon_gap
        + pos_w
        + divider_zone
        + main_w
        + unit_gap
        + unit_w
        + badges_total_w
        + chevron_zone;
    let hud_w = (pad_x * 2.0 + content_w).max(128.0 * scale);

    // 采集全部实体障碍物（8 向手柄、标注框、主/副/侧工具栏、全部活跃弹层、当帧 Loupe / 动态圆镜、ShortcutHint、光标）
    let mut obstacles = Vec::with_capacity(28);
    if input.primary_toolbar_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            input.primary_toolbar_rect,
            HudObstacleType::PrimaryToolbar,
        ));
    }
    if input.secondary_toolbar_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            input.secondary_toolbar_rect,
            HudObstacleType::SecondaryToolbar,
        ));
    }
    if extra.side_bar_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            extra.side_bar_rect,
            HudObstacleType::PrimaryToolbar,
        ));
    }
    if extra.active_popup_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            extra.active_popup_rect,
            HudObstacleType::PrimaryToolbar,
        ));
    }
    for &pr in full.active_popup_rects {
        if pr.is_valid() {
            obstacles.push(HudObstacle::new(pr, HudObstacleType::PrimaryToolbar));
        }
    }
    // 预选/拖拽态：优先用调用方预计算的当帧 Loupe，否则自动现场计算当帧 Loupe（杜绝滞后 1 帧撞车！）
    if !has_locked_sel || input.dragging_sel {
        let loupe_rc = if extra.loupe_hud_rect.is_valid() {
            extra.loupe_hud_rect
        } else {
            compute_loupe_rect(input.cursor_pos, input.cursor_monitor)
        };
        if loupe_rc.is_valid() {
            obstacles.push(
                HudObstacle::new(loupe_rc, HudObstacleType::Cursor).with_weight(4.0),
            );
        }
    } else {
        if extra.loupe_hud_rect.is_valid() {
            obstacles.push(
                HudObstacle::new(extra.loupe_hud_rect, HudObstacleType::Cursor).with_weight(4.0),
            );
        }
        // 锁定态 + 激活放大镜工具：加入动态圆镜障碍物（权重 3.5，1:1 对齐 CaptureRendererSizeHud.cpp:286-295）
        if full.active_tool == Some(MarkupTool::Magnifier) && !full.is_marking_or_manipulating {
            let mag_r = ((full.dynamic_magnifier_radius.max(28) as f32) + 12.0) * scale;
            let cxf = input.cursor_pos.0 as f32;
            let cyf = input.cursor_pos.1 as f32;
            obstacles.push(
                HudObstacle::new(
                    RectF::new(cxf - mag_r, cyf - mag_r, cxf + mag_r, cyf + mag_r),
                    HudObstacleType::Cursor,
                )
                .with_weight(3.5),
            );
        }
    }
    if extra.shortcut_hint_rect.is_valid() {
        obstacles.push(HudObstacle::new(
            extra.shortcut_hint_rect,
            HudObstacleType::CustomRect,
        ));
    }
    // 8 向锚点避让热区（防止尺寸胶囊压住左上角/顶部中点手柄）
    let srf = rect_screen.to_rect_f();
    if has_locked_sel {
        let mx = (srf.left + srf.right) * 0.5;
        let my = (srf.top + srf.bottom) * 0.5;
        let hp = 8.0 * scale;
        for (hx, hy) in [
            (srf.left, srf.top),
            (mx, srf.top),
            (srf.right, srf.top),
            (srf.left, my),
            (srf.right, my),
            (srf.left, srf.bottom),
            (mx, srf.bottom),
            (srf.right, srf.bottom),
        ] {
            obstacles.push(HudObstacle::new(
                RectF::new(hx - hp, hy - hp, hx + hp, hy + hp),
                HudObstacleType::SelectionHandle,
            ));
        }
        // 已添加的标注元素外框（最多取最后 8 条避免开销）
        for elem in input.elements.iter().rev().take(8) {
            let b = t3k_capture_markup::element_selection_box(elem);
            if b.width() > 2 && b.height() > 2 {
                obstacles.push(
                    HudObstacle::new(b.to_rect_f(), HudObstacleType::ActiveAnnotation)
                        .with_weight(2.2),
                );
            }
        }
    }
    // 1:1 对齐 CaptureRendererSizeHud.cpp:304-327 锁定态三条件光标避让策略
    let cx_f = input.cursor_pos.0 as f32;
    let cy_f = input.cursor_pos.1 as f32;
    if should_avoid_cursor_in_size_hud(
        extra.is_size_menu_open,
        extra.is_aspect_popup_open,
        has_locked_sel,
        full.is_interacting || input.dragging_sel,
        srf,
        input.cursor_pos,
        scale,
    ) {
        let cpad = 28.0 * scale;
        obstacles.push(
            HudObstacle::new(
                RectF::new(cx_f - cpad, cy_f - cpad, cx_f + cpad, cy_f + cpad),
                HudObstacleType::Cursor,
            )
            .with_weight(3.0),
        );
    }

    let placement_cfg = HudPlacementConfig {
        edge_gap: 16.0,
        screen_margin: 8.0,
        cursor_safe_radius: 28.0,
        stability_bonus: 45.0,
        allow_inside_candidates: true,
        avoid_cursor: true,
        freeze_on_cursor_approach: true,
    };
    let placed = HudAvoidanceEngine::solve_placement(
        srf,
        hud_w,
        label_h,
        mon.bounds,
        &obstacles,
        &placement_cfg,
        scale,
        extra.last_edge,
    );

    let outer_screen = placed.rect;
    let local = RectF::new(
        outer_screen.left - input.bounds.left as f32,
        outer_screen.top - input.bounds.top as f32,
        outer_screen.right - input.bounds.left as f32,
        outer_screen.bottom - input.bounds.top as f32,
    );

    let cursor_in_outer = cx_f >= outer_screen.left
        && cx_f <= outer_screen.right
        && cy_f >= outer_screen.top
        && cy_f <= outer_screen.bottom;
    let active_state =
        has_locked_sel && (cursor_in_outer || extra.is_size_menu_open || is_inline_editing);

    // 1. 底板：1:1 走 FloatingGlassBar::drawGlassPanel（5 档微晶材质 + 柔和外投影 + 1px 顶棱高光）
    let panel_style = GlassPanelStyle::from_capabilities(
        palette.is_dark,
        scale,
        extra.floating_style,
        extra.material,
        extra.caps,
    );
    draw_glass_panel(
        rt,
        local,
        pill_radius,
        &panel_style,
        palette,
        extra.backdrop,
        extra.caps.transparency_enabled,
    );

    // 悬停 / 展开菜单 / 原地编辑态叠加强调高亮边
    if active_state {
        let rim_col = if is_inline_editing {
            palette.accent
        } else {
            palette.accent_border
        };
        if let Ok(rim_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rim_col), None) } {
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f_to_d2d(local),
                radiusX: pill_radius,
                radiusY: pill_radius,
            };
            unsafe {
                rt.DrawRoundedRectangle(
                    &rr,
                    &rim_br,
                    (if is_inline_editing { 1.45 } else { 1.1 }) * scale,
                    None,
                );
            }
        }
    }

    let mid_y = (local.top + local.bottom) * 0.5;
    let mut cursor_x = local.left + pad_x;

    // 2. 左侧 14px 四角取景框线框（1:1 对齐 CaptureRendererSizeHud.cpp）
    let icon_color = if input.is_rec {
        t3k_graphics::CaptureHudPalette::RECORD_CORAL_PRIMARY
    } else {
        palette.accent_text
    };
    draw_viewfinder_corner_icon(rt, cursor_x, mid_y - icon_sz * 0.5, icon_sz, scale, icon_color);
    cursor_x += icon_sz + icon_gap;

    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        wrap: false,
        ellipsis: false,
        allow_rtl: false,
        ..Default::default()
    };

    // 3. 可选左上角/光标坐标 + 竖向微晶刻痕分隔线
    if !pos_text.is_empty() {
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &pos_text,
            RectF::new(cursor_x, local.top, cursor_x + pos_w, local.bottom),
            palette.secondary_text,
            badge_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        cursor_x += pos_w;

        let div_x = cursor_x + divider_zone * 0.5;
        if let Ok(div_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) }
        {
            unsafe {
                rt.DrawLine(
                    Vector2 {
                        x: div_x,
                        y: local.top + 9.5 * scale,
                    },
                    Vector2 {
                        x: div_x,
                        y: local.bottom - 9.5 * scale,
                    },
                    &div_br,
                    1.0 * scale,
                    None,
                );
            }
        }
        cursor_x += divider_zone;
    }

    // 4. 主读数 `W × H` 或原地精确编辑双独立输入框 `[ W ] × [ H ]`
    let mut inline_w_screen = RectF::default();
    let mut inline_h_screen = RectF::default();
    if let Some(ed) = inline_active {
        let box_top = mid_y - inline_box_h * 0.5;
        let w_box = RectF::from_xywh(cursor_x, box_top, inline_box_w, inline_box_h);
        let x_rc = RectF::from_xywh(w_box.right, local.top, inline_x_w, label_h);
        let h_box = RectF::from_xywh(x_rc.right, box_top, inline_box_w, inline_box_h);

        let blink_on = ((now_epoch_ms().saturating_sub(ed.last_input_ms) / 500) % 2) == 0;
        draw_inline_dim_input_box(
            gfx,
            rt,
            w_box,
            &ed.width_buf,
            !ed.editing_height,
            blink_on,
            scale,
            palette,
        );
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            "×",
            x_rc,
            palette.secondary_text,
            primary_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &text_opts,
        );
        draw_inline_dim_input_box(
            gfx,
            rt,
            h_box,
            &ed.height_buf,
            ed.editing_height,
            blink_on,
            scale,
            palette,
        );

        inline_w_screen = RectF::new(
            w_box.left + input.bounds.left as f32,
            w_box.top + input.bounds.top as f32,
            w_box.right + input.bounds.left as f32,
            w_box.bottom + input.bounds.top as f32,
        );
        inline_h_screen = RectF::new(
            h_box.left + input.bounds.left as f32,
            h_box.top + input.bounds.top as f32,
            h_box.right + input.bounds.left as f32,
            h_box.bottom + input.bounds.top as f32,
        );
        cursor_x += main_w;
    } else {
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &main_text,
            RectF::new(cursor_x, local.top, cursor_x + main_w, local.bottom),
            palette.primary_text,
            primary_font_px,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        cursor_x += main_w;
    }

    // 5. 单位后缀：`px` 次级灰微沉 0.8*scale 基线对齐；`dp` 套 20*scale 强调微晶胶囊
    if !unit_text.is_empty() {
        cursor_x += unit_gap;
        if input.size_unit_dp {
            let dp_h = 20.0 * scale;
            let dp_rc = RectF::from_xywh(cursor_x, mid_y - dp_h * 0.5, unit_w, dp_h);
            let dp_rr = rounded_rect(rect_f_to_d2d(dp_rc), 5.5 * scale);
            if let Ok(bg) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_soft_bg), None) }
                && let Ok(bd) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent_border), None) }
            {
                unsafe {
                    rt.FillRoundedRectangle(&dp_rr, &bg);
                    rt.DrawRoundedRectangle(&dp_rr, &bd, 1.0 * scale, None);
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                unit_text,
                dp_rc,
                palette.accent_text,
                badge_font_px,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );
        } else {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                unit_text,
                RectF::new(
                    cursor_x,
                    local.top + 0.8 * scale,
                    cursor_x + unit_w,
                    local.bottom + 0.8 * scale,
                ),
                palette.secondary_text,
                badge_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &text_opts,
            );
        }
        cursor_x += unit_w;
    }

    // 6. 右侧微晶徽章（R{N}px / 外壳 / 比例芯片 + 下拉微箭头）
    let mut aspect_chip_screen = RectF::default();
    if !badges.is_empty() {
        cursor_x += 8.0 * scale;
        let b_top = mid_y - badge_h * 0.5;
        let b_bot = b_top + badge_h;
        for (idx, b) in badges.iter().enumerate() {
            if idx > 0 {
                cursor_x += badge_gap;
            }
            let bw = badge_widths[idx];
            let b_local = RectF::new(cursor_x, b_top, cursor_x + bw, b_bot);
            let b_screen = RectF::new(
                b_local.left + input.bounds.left as f32,
                b_local.top + input.bounds.top as f32,
                b_local.right + input.bounds.left as f32,
                b_local.bottom + input.bounds.top as f32,
            );
            let hovered_chip = b.is_aspect
                && has_locked_sel
                && cx_f >= b_screen.left
                && cx_f <= b_screen.right
                && cy_f >= b_screen.top
                && cy_f <= b_screen.bottom;
            let emphasized = b.emphasized || hovered_chip;
            if b.is_aspect {
                aspect_chip_screen = b_screen;
            }

            let bg_col = if emphasized {
                palette.accent_soft_bg
            } else {
                palette.chip_bg
            };
            let bd_col = if emphasized {
                palette.accent_border
            } else {
                palette.chip_border
            };
            let txt_col = if emphasized {
                palette.accent_text
            } else {
                palette.secondary_text
            };
            if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) }
                && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bd_col), None) }
            {
                let brr = rounded_rect(rect_f_to_d2d(b_local), 5.5 * scale);
                unsafe {
                    rt.FillRoundedRectangle(&brr, &bg);
                    rt.DrawRoundedRectangle(&brr, &bd, 1.0 * scale, None);
                }
            }

            let text_rc = if b.is_aspect && has_locked_sel {
                RectF::new(
                    b_local.left + 2.0 * scale,
                    b_local.top,
                    b_local.right - 10.0 * scale,
                    b_local.bottom,
                )
            } else {
                b_local
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &b.label,
                text_rc,
                txt_col,
                badge_font_px,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );

            if b.is_aspect && has_locked_sel {
                let acx = b_local.right - 7.5 * scale;
                let acy = mid_y;
                let dir = if extra.is_aspect_popup_open { -1.0 } else { 1.0 };
                draw_chevron_v(rt, acx, acy, 2.6 * scale, 1.4 * scale, dir, 1.3 * scale, txt_col);
            }
            cursor_x += bw;
        }
    }

    // 7. 最右端 SizeMenu 下拉指示微箭头（悬停或展开菜单时点亮强调色并向上翻转）
    if has_locked_sel {
        let chev_cx = local.right - pad_x - 3.5 * scale;
        let dir = if extra.is_size_menu_open { -1.0 } else { 1.0 };
        let chev_col = if active_state {
            palette.accent_text
        } else {
            palette.secondary_text
        };
        draw_chevron_v(rt, chev_cx, mid_y, 3.4 * scale, 2.0 * scale, dir, 1.5 * scale, chev_col);
    }

    let body_hit = if has_locked_sel {
        outer_screen
    } else {
        RectF::default()
    };

    (
        SizeHudLayout {
            outer_rect: outer_screen,
            body_hit_rect: body_hit,
            aspect_chip_rect: if has_locked_sel {
                aspect_chip_screen
            } else {
                RectF::default()
            },
            inline_w_rect: inline_w_screen,
            inline_h_rect: inline_h_screen,
            ui_scale: scale,
        },
        Some(placed.edge),
    )
}

/// 绘制 1:1 四角取景框线框图标 (`14*scale`, `arm = 4.2*scale`, `sw = 1.6*scale`)。
fn draw_viewfinder_corner_icon(
    rt: &ID2D1RenderTarget,
    left: f32,
    top: f32,
    sz: f32,
    scale: f32,
    color: t3k_graphics::ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let right = left + sz;
    let bottom = top + sz;
    let arm = 4.2 * scale;
    let sw = 1.6 * scale;
    unsafe {
        // 左上角
        rt.DrawLine(Vector2 { x: left, y: top + arm }, Vector2 { x: left, y: top }, &br, sw, None);
        rt.DrawLine(Vector2 { x: left, y: top }, Vector2 { x: left + arm, y: top }, &br, sw, None);
        // 右上角
        rt.DrawLine(Vector2 { x: right - arm, y: top }, Vector2 { x: right, y: top }, &br, sw, None);
        rt.DrawLine(Vector2 { x: right, y: top }, Vector2 { x: right, y: top + arm }, &br, sw, None);
        // 左下角
        rt.DrawLine(Vector2 { x: left, y: bottom - arm }, Vector2 { x: left, y: bottom }, &br, sw, None);
        rt.DrawLine(Vector2 { x: left, y: bottom }, Vector2 { x: left + arm, y: bottom }, &br, sw, None);
        // 右下角
        rt.DrawLine(Vector2 { x: right - arm, y: bottom }, Vector2 { x: right, y: bottom }, &br, sw, None);
        rt.DrawLine(Vector2 { x: right, y: bottom }, Vector2 { x: right, y: bottom - arm }, &br, sw, None);
    }
}

/// 绘制精巧的 V 形折叠/展开微箭头 (`dir = +1.0` 向下，`dir = -1.0` 向上)。
#[allow(clippy::too_many_arguments)]
fn draw_chevron_v(
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    half_w: f32,
    half_h: f32,
    dir: f32,
    stroke: f32,
    color: t3k_graphics::ColorF,
) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    unsafe {
        rt.DrawLine(
            Vector2 {
                x: cx - half_w,
                y: cy - half_h * dir,
            },
            Vector2 {
                x: cx,
                y: cy + half_h * dir,
            },
            &br,
            stroke,
            None,
        );
        rt.DrawLine(
            Vector2 {
                x: cx,
                y: cy + half_h * dir,
            },
            Vector2 {
                x: cx + half_w,
                y: cy - half_h * dir,
            },
            &br,
            stroke,
            None,
        );
    }
}

/// 绘制原地精确尺寸编辑的独立圆角输入框 (`54×24*scale, r=5.5*scale`) 与 500ms 闪烁光标。
#[allow(clippy::too_many_arguments)]
fn draw_inline_dim_input_box(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    text: &str,
    focused: bool,
    caret_visible: bool,
    scale: f32,
    palette: &ThemePalette,
) {
    let bg_col = if focused {
        palette.accent_soft_bg
    } else if palette.is_dark {
        t3k_graphics::ColorF::rgba(1.0, 1.0, 1.0, 0.08)
    } else {
        t3k_graphics::ColorF::rgba(0.06, 0.09, 0.16, 0.05)
    };
    let bd_col = if focused {
        palette.accent
    } else {
        palette.panel_border
    };
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) }
        && let Ok(bd) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bd_col), None) }
    {
        let rr = rounded_rect(rect_f_to_d2d(rect), 5.5 * scale);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, (if focused { 1.4 } else { 0.9 }) * scale, None);
        }
    }

    let font_px = 13.0 * scale;
    let disp = if text.is_empty() { "0" } else { text };
    let ink = if text.is_empty() {
        palette.muted_text
    } else {
        palette.primary_text
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        disp,
        rect,
        ink,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: false,
            allow_rtl: false,
            ..Default::default()
        },
    );

    if focused && caret_visible {
        let tw = if text.is_empty() {
            0.0
        } else {
            measure_hud_text_width(gfx, text, font_px, TextWeight::SemiBold, None)
        };
        let caret_x = ((rect.left + rect.right) * 0.5 + tw * 0.5 + 1.5 * scale)
            .min(rect.right - 4.0 * scale);
        if let Ok(cb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
            unsafe {
                rt.DrawLine(
                    Vector2 {
                        x: caret_x,
                        y: rect.top + 4.5 * scale,
                    },
                    Vector2 {
                        x: caret_x,
                        y: rect.bottom - 4.5 * scale,
                    },
                    &cb,
                    1.5 * scale,
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_hud_badges_follow_main_order_ratio_radius_shell() {
        let badges = collect_size_hud_badges(
            true,
            false,
            false,
            AspectRatioPreset::Ratio16x9,
            false,
            12.0,
            true,
            "比例",
            "外壳",
        );
        let labels: Vec<&str> = badges.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(labels, vec!["16:9", "R12px", "外壳"]);
        assert!(badges[0].is_aspect);
        assert!(!badges[1].is_aspect);
        assert!(!badges[2].is_aspect);

        // 自由比例已锁选区也必须排在最前
        let free_badges = collect_size_hud_badges(
            true,
            false,
            false,
            AspectRatioPreset::Free,
            false,
            8.0,
            true,
            "比例",
            "外壳",
        );
        let free_labels: Vec<&str> = free_badges.iter().map(|b| b.label.as_str()).collect();
        assert_eq!(free_labels, vec!["比例", "R8px", "外壳"]);
    }

    #[test]
    fn size_hud_dp_divides_by_physical_dpi_not_effective_ui_scale() {
        // 4K@150% (phys_dpi = 1.5, effective_ui_scale = 1.68): 1500x900px 必须精准显示 1000x600dp
        assert_eq!(compute_size_hud_display_dims(1500, 900, true, 1.5), (1000, 600));
        assert_eq!(compute_size_hud_display_dims(1500, 900, false, 1.5), (1500, 900));
    }

    #[test]
    fn size_hud_locked_cursor_avoidance_checks_all_three_conditions() {
        let sel = RectF::new(200.0, 200.0, 800.0, 600.0);
        // 1. 展开尺寸菜单或比例菜单 -> 绝不躲避光标
        assert!(!should_avoid_cursor_in_size_hud(true, false, true, true, sel, (300, 300), 1.0));
        assert!(!should_avoid_cursor_in_size_hud(false, true, true, true, sel, (300, 300), 1.0));
        // 2. 锁选区后光标远在选区外且非交互 -> 不躲避
        assert!(!should_avoid_cursor_in_size_hud(false, false, true, false, sel, (50, 50), 1.0));
        // 3. 条件 A：交互中 -> 躲避
        assert!(should_avoid_cursor_in_size_hud(false, false, true, true, sel, (50, 50), 1.0));
        // 4. 条件 B：光标进入选区内部 -> 躲避
        assert!(should_avoid_cursor_in_size_hud(false, false, true, false, sel, (400, 400), 1.0));
        // 5. 条件 C：光标靠近任一 8 向手柄（26px 内） -> 躲避
        assert!(should_avoid_cursor_in_size_hud(false, false, true, false, sel, (190, 195), 1.0));
    }
}
