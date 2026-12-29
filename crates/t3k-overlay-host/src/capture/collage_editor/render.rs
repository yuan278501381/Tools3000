//! `CollageEditorWindow` — Direct2D 高清三段式拼图工作台渲染管线 (`render.rs`)。
//!
//! 职责：
//! - 顶栏 (`46*s`)：本地化标题 + 6 布局模式胶囊 + 纯矢量窗口三键（最小化/最大化还原/关闭）；
//! - 副栏 (`40*s`)：等宽/等高开关、间距/边距/圆角循环胶囊、阴影开关、6 背景色板；
//! - 中央舞台：实时硬件缩放平移画布（棋盘格透明/纯色/渐变/圆角投影图块/Freeform 磁吸线/悬停旋转移除微钮/缩放读数）；
//! - 底栏 (`54*s`)：`+ 继续截屏加图`、`粘贴`、`+ 选图`、`进入标注编辑`、`贴图置顶`、`另存为`、`复制完成`。

use t3k_capture_scroll::{
    CollageBackgroundStyle, CollageLayoutEngine, CollageLayoutMode, CollageTileItem,
};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, RectF, ThemePalette,
    VectorIconId, draw_glass_panel,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_GRADIENT_STOP;
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LAYER_PARAMETERS, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, D2D1_ROUNDED_RECT,
    ID2D1RenderTarget,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_image_buf_d2d, draw_themed_text_d2d,
    draw_themed_text_with_options_d2d, now_epoch_ms, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::render::svg_path::{IconCache, LucideIcon};
use crate::studio_ocr::glass_tooltip::{
    draw_glass_tooltip_bubble, measure_glass_tooltip, measure_themed_text_width_px,
};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

thread_local! {
    static COLLAGE_ICON_CACHE: IconCache = IconCache::new();
}

pub(crate) fn release_collage_icon_cache() {
    COLLAGE_ICON_CACHE.with(|ic| ic.clear());
}

use super::CollageEditorWindow;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollageBtnId {
    WinMin,
    WinMax,
    WinClose,
    ModeVertical,
    ModeHorizontal,
    ModeGrid2,
    ModeGrid3,
    ModeGrid4,
    ModeFreeform,
    ToggleUniform,
    CycleGap,
    CyclePad,
    CycleRadius,
    ToggleShadow,
    BgSwatch(usize),
    AddCapture,
    PasteClip,
    PickImages,
    EnterMarkup,
    Pin,
    SaveAs,
    CopyDone,
}

#[derive(Debug, Clone)]
pub struct HitButton {
    pub id: CollageBtnId,
    pub rect: RectF,
    pub label: String,
    pub active: bool,
    pub primary: bool,
    pub outline: bool,
    pub swatch: Option<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct TileHoverAction {
    pub tile_index: Option<usize>,
    pub rot_left_rect: RectF,
    pub rot_right_rect: RectF,
    pub remove_rect: RectF,
    pub free_resize_rect: RectF,
}

#[derive(Debug, Clone, Default)]
pub struct CollageStageLayout {
    pub header_rect: RectF,
    pub sub_bar_rect: RectF,
    pub stage_rect: RectF,
    pub footer_rect: RectF,
    pub buttons: Vec<HitButton>,
    pub mode_start_x: f32,
}

pub fn bg_style_by_index(idx: usize) -> CollageBackgroundStyle {
    match idx {
        0 => CollageBackgroundStyle::White,
        1 => CollageBackgroundStyle::Dark,
        2 => CollageBackgroundStyle::Transparent,
        3 => CollageBackgroundStyle::GradientSky,
        4 => CollageBackgroundStyle::GradientSunset,
        _ => CollageBackgroundStyle::GradientEmerald,
    }
}

pub fn bg_index_of(bg: CollageBackgroundStyle) -> usize {
    match bg {
        CollageBackgroundStyle::White => 0,
        CollageBackgroundStyle::Dark => 1,
        CollageBackgroundStyle::Transparent => 2,
        CollageBackgroundStyle::GradientSky => 3,
        CollageBackgroundStyle::GradientSunset => 4,
        CollageBackgroundStyle::GradientEmerald => 5,
    }
}

pub fn swatch_color_for_bg(idx: usize) -> ColorF {
    match idx {
        0 => ColorF::rgba(1.0, 1.0, 1.0, 1.0),
        1 => ColorF::rgba(0.12, 0.14, 0.18, 1.0),
        2 => ColorF::rgba(0.84, 0.87, 0.91, 1.0),
        3 => ColorF::rgba(0.86, 0.91, 0.99, 1.0),
        4 => ColorF::rgba(0.99, 0.87, 0.84, 1.0),
        _ => ColorF::rgba(0.84, 0.96, 0.91, 1.0),
    }
}

pub fn compute_stage_layout(
    w: f32,
    h: f32,
    dpi_scale: f32,
    editor: &CollageEditorWindow,
) -> CollageStageLayout {
    let s = dpi_scale.max(1.0);
    let header_h = 46.0 * s;
    let sub_h = 40.0 * s;
    let footer_h = 54.0 * s;

    let header_rect = RectF::new(0.0, 0.0, w, header_h);
    let sub_bar_rect = RectF::new(0.0, header_h, w, header_h + sub_h);
    let footer_rect = RectF::new(0.0, (h - footer_h).max(header_h + sub_h + 40.0), w, h);
    let stage_rect = RectF::new(0.0, sub_bar_rect.bottom, w, footer_rect.top);

    let i18n = OverlayI18n::global();
    let mut buttons = Vec::with_capacity(28);
    let mut push_btn = |id: CollageBtnId,
                        rect: RectF,
                        label: String,
                        active: bool,
                        primary: bool,
                        outline: bool,
                        swatch: Option<usize>| {
        buttons.push(HitButton {
            id,
            rect,
            label,
            active,
            primary,
            outline,
            swatch,
        });
    };

    // 1. 顶栏窗口三键 + 6 模式胶囊
    let win_btn_w = 34.0 * s;
    let win_btn_h = 28.0 * s;
    let win_btn_y = (header_h - win_btn_h) * 0.5;
    push_btn(
        CollageBtnId::WinClose,
        RectF::new(w - 10.0 * s - win_btn_w, win_btn_y, w - 10.0 * s, win_btn_y + win_btn_h),
        String::new(),
        false,
        false,
        false,
        None,
    );
    push_btn(
        CollageBtnId::WinMax,
        RectF::new(
            w - 14.0 * s - win_btn_w * 2.0,
            win_btn_y,
            w - 14.0 * s - win_btn_w,
            win_btn_y + win_btn_h,
        ),
        String::new(),
        false,
        false,
        false,
        None,
    );
    push_btn(
        CollageBtnId::WinMin,
        RectF::new(
            w - 18.0 * s - win_btn_w * 3.0,
            win_btn_y,
            w - 18.0 * s - win_btn_w * 2.0,
            win_btn_y + win_btn_h,
        ),
        String::new(),
        false,
        false,
        false,
        None,
    );

    let mode_defs = [
        (CollageBtnId::ModeVertical, CollageLayoutMode::Vertical, i18n.tr("纵向", "Vertical")),
        (CollageBtnId::ModeHorizontal, CollageLayoutMode::Horizontal, i18n.tr("横向", "Horizontal")),
        (CollageBtnId::ModeGrid2, CollageLayoutMode::Grid2, i18n.tr("2列", "2 Cols")),
        (CollageBtnId::ModeGrid3, CollageLayoutMode::Grid3, i18n.tr("3列", "3 Cols")),
        (CollageBtnId::ModeGrid4, CollageLayoutMode::Grid4, i18n.tr("4列", "4 Cols")),
        (CollageBtnId::ModeFreeform, CollageLayoutMode::Freeform, i18n.tr("自定义", "Freeform")),
    ];
    let pill_h = 28.0 * s;
    let pill_w = ((w - 420.0 * s) / 6.0).clamp(54.0 * s, 74.0 * s);
    let mode_total_w = pill_w * 6.0 + 5.0 * 4.0 * s;
    let mut mx = ((w - mode_total_w) * 0.5).max(200.0 * s);
    let max_mode_right = w - 124.0 * s;
    if mx + mode_total_w > max_mode_right {
        mx = (max_mode_right - mode_total_w).max(120.0 * s);
    }
    let mode_start_x = mx;
    let my = (header_h - pill_h) * 0.5;
    for (id, m, lbl) in mode_defs {
        push_btn(
            id,
            RectF::new(mx, my, mx + pill_w, my + pill_h),
            lbl,
            editor.options.mode == m,
            false,
            false,
            None,
        );
        mx += pill_w + 4.0 * s;
    }

    // 2. 次级样式控制栏
    let mut sx = 16.0 * s;
    let sy = sub_bar_rect.top + (sub_h - 26.0 * s) * 0.5;
    let sh = 26.0 * s;
    let mut add_chip = |id: CollageBtnId, lbl: String, dip_w: f32, active: bool| {
        let bw = dip_w * s;
        push_btn(id, RectF::new(sx, sy, sx + bw, sy + sh), lbl, active, false, false, None);
        sx += bw + 8.0 * s;
    };

    if matches!(
        editor.options.mode,
        CollageLayoutMode::Vertical | CollageLayoutMode::Horizontal
    ) {
        let uni_lbl = if editor.options.mode == CollageLayoutMode::Vertical {
            i18n.tr("等宽对齐", "Match Width")
        } else {
            i18n.tr("等高对齐", "Match Height")
        };
        add_chip(CollageBtnId::ToggleUniform, uni_lbl, 86.0, editor.options.uniform_align);
    }
    add_chip(
        CollageBtnId::CycleGap,
        format!("{}{}", i18n.tr("间距 ", "Gap "), editor.options.gap_px),
        68.0,
        false,
    );
    add_chip(
        CollageBtnId::CyclePad,
        format!("{}{}", i18n.tr("边距 ", "Pad "), editor.options.padding_px),
        68.0,
        false,
    );
    add_chip(
        CollageBtnId::CycleRadius,
        format!("{}{}", i18n.tr("圆角 ", "Rad "), editor.options.corner_radius_px),
        68.0,
        false,
    );
    add_chip(
        CollageBtnId::ToggleShadow,
        i18n.tr("阴影", "Shadow"),
        58.0,
        editor.options.drop_shadow,
    );

    sx += 6.0 * s;
    let sw_sz = 20.0 * s;
    let sw_y = sub_bar_rect.top + (sub_h - sw_sz) * 0.5;
    let active_bg_idx = bg_index_of(editor.options.background);
    for idx in 0..6 {
        push_btn(
            CollageBtnId::BgSwatch(idx),
            RectF::new(sx, sw_y, sx + sw_sz, sw_y + sw_sz),
            String::new(),
            active_bg_idx == idx,
            false,
            false,
            Some(idx),
        );
        sx += sw_sz + 6.0 * s;
    }

    // 3. 底栏动作条
    let fb_h = 34.0 * s;
    let fb_y = footer_rect.top + (footer_h - fb_h) * 0.5;
    let mut lx = 16.0 * s;
    let add_cap_w = 114.0 * s;
    push_btn(
        CollageBtnId::AddCapture,
        RectF::new(lx, fb_y, lx + add_cap_w, fb_y + fb_h),
        i18n.tr("+ 继续截屏加图", "+ Capture More"),
        false,
        false,
        false,
        None,
    );
    lx += add_cap_w + 8.0 * s;
    let paste_w = 78.0 * s;
    push_btn(
        CollageBtnId::PasteClip,
        RectF::new(lx, fb_y, lx + paste_w, fb_y + fb_h),
        i18n.tr("粘贴", "Paste"),
        false,
        false,
        false,
        None,
    );
    lx += paste_w + 8.0 * s;
    let pick_w = 88.0 * s;
    push_btn(
        CollageBtnId::PickImages,
        RectF::new(lx, fb_y, lx + pick_w, fb_y + fb_h),
        i18n.tr("+ 选图", "+ Add Images"),
        false,
        false,
        false,
        None,
    );

    let mut rx = w - 16.0 * s;
    let mut push_right = |id: CollageBtnId, lbl: String, dip_w: f32, primary: bool, outline: bool| {
        let bw = dip_w * s;
        push_btn(
            id,
            RectF::new(rx - bw, fb_y, rx, fb_y + fb_h),
            lbl,
            false,
            primary,
            outline,
            None,
        );
        rx -= bw + 8.0 * s;
    };
    push_right(CollageBtnId::CopyDone, i18n.tr("复制完成", "Copy & Done"), 98.0, true, false);
    push_right(CollageBtnId::SaveAs, i18n.tr("另存为", "Save As"), 76.0, false, false);
    push_right(CollageBtnId::Pin, i18n.tr("贴图置顶", "Pin Top"), 84.0, false, false);
    push_right(CollageBtnId::EnterMarkup, i18n.tr("标注", "Annotate"), 86.0, false, true);

    CollageStageLayout {
        header_rect,
        sub_bar_rect,
        stage_rect,
        footer_rect,
        buttons,
        mode_start_x,
    }
}

pub fn compute_canvas_transform(
    editor: &CollageEditorWindow,
    stage_rect: RectF,
    dpi_scale: f32,
) -> (f32, f32, f32) {
    if editor.free_drag_locked {
        return (editor.locked_scale, editor.locked_origin_x, editor.locked_origin_y);
    }
    let s = dpi_scale.max(1.0);
    let (cw, ch) = editor
        .last_layout
        .as_ref()
        .map(|l| (l.canvas_width.max(1) as f32, l.canvas_height.max(1) as f32))
        .unwrap_or((640.0, 480.0));
    let pad = 24.0 * s;
    let avail_w = (stage_rect.width() - pad * 2.0).max(32.0);
    let avail_h = (stage_rect.height() - pad * 2.0).max(32.0);
    let fit = (avail_w / cw).min(avail_h / ch).min(1.0);
    let scale = (fit * editor.view_zoom).clamp(0.04, 6.0);
    let draw_w = cw * scale;
    let draw_h = ch * scale;
    let ox = stage_rect.left + (stage_rect.width() - draw_w) * 0.5 + editor.view_pan_x;
    let oy = stage_rect.top + (stage_rect.height() - draw_h) * 0.5 + editor.view_pan_y;
    (scale, ox, oy)
}

fn tile_rotated_image(tile: &CollageTileItem) -> ImageBuf {
    let q = tile.rotation_quarter.rem_euclid(4);
    let bgra = tile.image.convert_to(PixelFormat::Bgra8Straight);
    if q == 0 {
        bgra
    } else {
        CollageLayoutEngine::rotate_image_quarter(&bgra, q).unwrap_or(bgra)
    }
}

fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

pub fn draw_collage_editor_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    editor: &CollageEditorWindow,
    bounds: RectF,
    dpi_scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    out_hover_action: Option<&mut TileHoverAction>,
) {
    let s = dpi_scale.max(1.0);
    let w = bounds.width().max(320.0);
    let h = bounds.height().max(240.0);
    let stage_layout = compute_stage_layout(w, h, s, editor);

    let snap = OverlayThemeHub::global().snapshot();
    let gp_style = t3k_graphics::GlassPanelStyle {
        overlay_style: floating_style,
        material: to_graphics_material(snap.surface_material),
        is_dark: palette.is_dark,
        shadow_scale: 1.0,
        fast_interactive_mode: false,
    };

    unsafe {
        let mut prev_tf = windows_numerics::Matrix3x2::default();
        rt.GetTransform(&mut prev_tf);
        let mut tf = prev_tf;
        tf.m31 += bounds.left;
        tf.m32 += bounds.top;
        rt.SetTransform(&tf);

        // 1. 整体外框底板（跟随 5 档材质与深浅主题）
        let radius = if editor.maximized { 0.0 } else { 10.0 * s };
        draw_glass_panel(
            rt,
            RectF::new(0.0, 0.0, w, h),
            radius,
            &gp_style,
            palette,
            backdrop,
            snap.capabilities.transparency_enabled,
        );

        // 2. 舞台底色与分隔线
        let stage_bg = if palette.is_dark {
            ColorF::rgba(0.07, 0.08, 0.11, 1.0)
        } else {
            ColorF::rgba(0.92, 0.94, 0.96, 1.0)
        };
        if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(stage_bg), None) {
            rt.FillRectangle(&rect_f(0.0, stage_layout.stage_rect.top, w, stage_layout.stage_rect.bottom), &br);
        }
        if let Ok(div_br) = rt.CreateSolidColorBrush(&color_to_d2d(palette.divider), None) {
            rt.DrawLine(
                pt(0.0, stage_layout.header_rect.bottom),
                pt(w, stage_layout.header_rect.bottom),
                &div_br,
                1.0,
                None,
            );
            rt.DrawLine(
                pt(0.0, stage_layout.sub_bar_rect.bottom),
                pt(w, stage_layout.sub_bar_rect.bottom),
                &div_br,
                1.0,
                None,
            );
            rt.DrawLine(
                pt(0.0, stage_layout.footer_rect.top),
                pt(w, stage_layout.footer_rect.top),
                &div_br,
                1.0,
                None,
            );
        }

        // 3. 顶栏本地化标题: 拼图工作台 · N 张 · W×H
        let i18n = OverlayI18n::global();
        let (cw_i, ch_i) = editor
            .last_layout
            .as_ref()
            .map(|l| (l.canvas_width, l.canvas_height))
            .unwrap_or((0, 0));
        let title_str = i18n.tr_fmt(
            "拼图工作台 · {0} 张 · {1}×{2}",
            "Collage Workbench · {0} imgs · {1}×{2}",
            &[
                &editor.tiles.len().to_string(),
                &cw_i.to_string(),
                &ch_i.to_string(),
            ],
        );
        draw_themed_text_d2d(
            gfx,
            rt,
            &title_str,
            RectF::new(
                16.0 * s,
                0.0,
                (stage_layout.mode_start_x - 10.0 * s).max(110.0 * s),
                stage_layout.header_rect.bottom,
            ),
            palette.primary_text,
            14.0 * s,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
        );

        // 4. 中央实时拼图舞台
        let mut computed_hover = TileHoverAction::default();
        if !editor.tiles.is_empty()
            && let Some(ref lay) = editor.last_layout
            && lay.tile_rects.len() == editor.tiles.len()
        {
            let (sc, ox, oy) = compute_canvas_transform(editor, stage_layout.stage_rect, s);
            let dst = RectF::new(
                ox,
                oy,
                ox + (lay.canvas_width as f32) * sc,
                oy + (lay.canvas_height as f32) * sc,
            );
            rt.PushAxisAlignedClip(
                &rect_f(
                    stage_layout.stage_rect.left,
                    stage_layout.stage_rect.top,
                    stage_layout.stage_rect.right,
                    stage_layout.stage_rect.bottom,
                ),
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );

            // 4a. 画布背景（透明棋盘格 / 纯色 / 渐变）
            match editor.options.background {
                CollageBackgroundStyle::Transparent => {
                    let cell = 12.0 * s;
                    if let (Ok(br_a), Ok(br_b)) = (
                        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.88, 0.90, 0.92, 1.0)), None),
                        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.76, 0.79, 0.83, 1.0)), None),
                    ) {
                        let mut cy = dst.top;
                        let mut row_i = 0i32;
                        while cy < dst.bottom {
                            let mut cx = dst.left;
                            let mut col_i = 0i32;
                            while cx < dst.right {
                                let br = if (row_i + col_i) % 2 == 0 { &br_a } else { &br_b };
                                rt.FillRectangle(
                                    &rect_f(cx, cy, (cx + cell).min(dst.right), (cy + cell).min(dst.bottom)),
                                    br,
                                );
                                cx += cell;
                                col_i += 1;
                            }
                            cy += cell;
                            row_i += 1;
                        }
                    }
                }
                CollageBackgroundStyle::White | CollageBackgroundStyle::Dark => {
                    let col = if editor.options.background == CollageBackgroundStyle::Dark {
                        let [r, g, b] = super::export::collage_dark_bg_rgb();
                        ColorF::rgba(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, 1.0)
                    } else {
                        ColorF::rgba(1.0, 1.0, 1.0, 1.0)
                    };
                    if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(col), None) {
                        rt.FillRectangle(&rect_f(dst.left, dst.top, dst.right, dst.bottom), &br);
                    }
                }
                CollageBackgroundStyle::GradientSky
                | CollageBackgroundStyle::GradientSunset
                | CollageBackgroundStyle::GradientEmerald => {
                    let (rgb0, rgb1) = super::export::collage_gradient_stops_rgb(editor.options.background)
                        .unwrap_or(([255, 255, 255], [255, 255, 255]));
                    let c0 = ColorF::rgba(
                        f32::from(rgb0[0]) / 255.0,
                        f32::from(rgb0[1]) / 255.0,
                        f32::from(rgb0[2]) / 255.0,
                        1.0,
                    );
                    let c1 = ColorF::rgba(
                        f32::from(rgb1[0]) / 255.0,
                        f32::from(rgb1[1]) / 255.0,
                        f32::from(rgb1[2]) / 255.0,
                        1.0,
                    );
                    let stops = [
                        D2D1_GRADIENT_STOP { position: 0.0, color: color_to_d2d(c0) },
                        D2D1_GRADIENT_STOP { position: 1.0, color: color_to_d2d(c1) },
                    ];
                    if let Ok(scol) = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                        && let Ok(gbr) = rt.CreateLinearGradientBrush(
                            &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                                startPoint: pt(dst.left, dst.top),
                                endPoint: pt(dst.right, dst.bottom),
                            },
                            None,
                            &scol,
                        )
                    {
                        rt.FillRectangle(&rect_f(dst.left, dst.top, dst.right, dst.bottom), &gbr);
                    }
                }
            }

            // 4b. 逐块绘制阴影、圆角剪裁与图块图像（Freeform 拖拽中当前图块置顶）
            let lifted = if (editor.dragging_tile.is_some() || editor.resizing_tile.is_some())
                && editor.options.mode == CollageLayoutMode::Freeform
            {
                editor.dragging_tile.or(editor.resizing_tile)
            } else {
                None
            };

            let draw_tile = |i: usize| {
                let r = lay.tile_rects[i];
                let tr = RectF::new(
                    ox + (r.left as f32) * sc,
                    oy + (r.top as f32) * sc,
                    ox + (r.right as f32) * sc,
                    oy + (r.bottom as f32) * sc,
                );
                let rad = ((editor.options.corner_radius_px as f32) * sc)
                    .min(tr.width().min(tr.height()) * 0.45);
                let is_lifted = lifted == Some(i);

                if editor.options.drop_shadow && editor.options.background != CollageBackgroundStyle::Transparent {
                    let sh_off_y = (if is_lifted { 7.0 } else { 4.0 }) * s;
                    let sh_spread = (if is_lifted { 6.0 } else { 3.5 }) * s;
                    let alpha_base = if is_lifted { 0.16 } else { 0.10 };
                    for layer in 0..3 {
                        let exp = sh_spread * (1.0 + layer as f32 * 0.65);
                        let a = alpha_base * (1.0 - layer as f32 * 0.30);
                        if let Ok(sbr) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, a)), None) {
                            let sr = rect_f(
                                tr.left - exp * 0.45,
                                tr.top + sh_off_y * 0.35,
                                tr.right + exp * 0.45,
                                tr.bottom + sh_off_y + exp * 0.55,
                            );
                            if rad > 0.5 {
                                rt.FillRoundedRectangle(&rounded_rect(sr, rad + exp * 0.25), &sbr);
                            } else {
                                rt.FillRectangle(&sr, &sbr);
                            }
                        }
                    }
                }

                let rot_img = tile_rotated_image(&editor.tiles[i]);
                if rad > 0.5
                    && let Ok(clip_geo) = gfx
                        .d2d_factory
                        .CreateRoundedRectangleGeometry(&rounded_rect(rect_f(tr.left, tr.top, tr.right, tr.bottom), rad))
                {
                    let layer_params = D2D1_LAYER_PARAMETERS {
                        contentBounds: rect_f(tr.left, tr.top, tr.right, tr.bottom),
                        geometricMask: core::mem::ManuallyDrop::new(Some(clip_geo.cast().unwrap())),
                        maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                        maskTransform: windows_numerics::Matrix3x2::identity(),
                        opacity: 1.0,
                        opacityBrush: core::mem::ManuallyDrop::new(None),
                        layerOptions: Default::default(),
                    };
                    rt.PushLayer(&layer_params, None);
                    draw_image_buf_d2d(rt, &rot_img, tr, 1.0);
                    rt.PopLayer();
                    let _ = core::mem::ManuallyDrop::into_inner(layer_params.geometricMask);
                } else {
                    draw_image_buf_d2d(rt, &rot_img, tr, 1.0);
                }

                let is_drop_target = editor.dragging_tile.is_some()
                    && editor.options.mode != CollageLayoutMode::Freeform
                    && editor.drag_hover_tile == Some(i)
                    && editor.dragging_tile != Some(i);
                if is_drop_target {
                    let fill_col = ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.16);
                    if let Ok(fbr) = rt.CreateSolidColorBrush(&color_to_d2d(fill_col), None) {
                        let rr = rounded_rect(rect_f(tr.left, tr.top, tr.right, tr.bottom), rad);
                        rt.FillRoundedRectangle(&rr, &fbr);
                    }
                    if let Ok(bbr) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) {
                        let rr = rounded_rect(rect_f(tr.left, tr.top, tr.right, tr.bottom), rad);
                        rt.DrawRoundedRectangle(&rr, &bbr, 2.5 * s, None);
                        // 插入落点边界引导线（纵排绘顶/底线，横排/网格绘左/右线）
                        let src_i = editor.dragging_tile.unwrap_or(i);
                        let after = i > src_i;
                        if editor.options.mode == CollageLayoutMode::Vertical {
                            let y = if after { tr.bottom + 2.0 * s } else { tr.top - 2.0 * s };
                            rt.DrawLine(pt(tr.left, y), pt(tr.right, y), &bbr, 3.0 * s, None);
                        } else {
                            let x = if after { tr.right + 2.0 * s } else { tr.left - 2.0 * s };
                            rt.DrawLine(pt(x, tr.top), pt(x, tr.bottom), &bbr, 3.0 * s, None);
                        }
                    }
                } else if editor.selected_tile == Some(i) || editor.hover_tile == Some(i) {
                    let bcol = if editor.selected_tile == Some(i) {
                        palette.accent
                    } else {
                        ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.55)
                    };
                    if let Ok(bbr) = rt.CreateSolidColorBrush(&color_to_d2d(bcol), None) {
                        let rr = rounded_rect(rect_f(tr.left, tr.top, tr.right, tr.bottom), rad);
                        rt.DrawRoundedRectangle(&rr, &bbr, if editor.selected_tile == Some(i) { 2.0 * s } else { 1.2 * s }, None);
                    }
                }
            };

            for i in 0..editor.tiles.len() {
                if lifted != Some(i) {
                    draw_tile(i);
                }
            }
            if let Some(li) = lifted
                && li < editor.tiles.len()
            {
                draw_tile(li);
            }

            // 4c. Freeform 8px 智能磁吸参考线
            if editor.options.mode == CollageLayoutMode::Freeform && !editor.snap_guides.is_empty()
                && let Ok(gbr) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
            {
                for g in &editor.snap_guides {
                    if g.vertical {
                        let x = ox + g.canvas_pos * sc;
                        rt.DrawLine(pt(x, oy + g.span_start * sc), pt(x, oy + g.span_end * sc), &gbr, 1.2 * s, None);
                    } else {
                        let y = oy + g.canvas_pos * sc;
                        rt.DrawLine(pt(ox + g.span_start * sc, y), pt(ox + g.span_end * sc, y), &gbr, 1.2 * s, None);
                    }
                }
            }

            // 4d. 悬停图块微按钮（左旋 90° / 右旋 90° / 删除 + Freeform 角柄）
            if let Some(hi) = editor.hover_tile
                && hi < lay.tile_rects.len()
            {
                let r = lay.tile_rects[hi];
                let tr = RectF::new(
                    ox + (r.left as f32) * sc,
                    oy + (r.top as f32) * sc,
                    ox + (r.right as f32) * sc,
                    oy + (r.bottom as f32) * sc,
                );
                let sz = 24.0 * s;
                let gap = 4.0 * s;
                let by = tr.top + 6.0 * s;
                let mut rx_btn = tr.right - 6.0 * s;
                let can_del = editor.tiles.len() > 1;

                let rm_rc = if can_del {
                    let r = RectF::new(rx_btn - sz, by, rx_btn, by + sz);
                    rx_btn -= sz + gap;
                    r
                } else {
                    RectF::default()
                };
                let rr_rc = RectF::new(rx_btn - sz, by, rx_btn, by + sz);
                rx_btn -= sz + gap;
                let rl_rc = RectF::new(rx_btn - sz, by, rx_btn, by + sz);

                let resize_rc = if editor.options.mode == CollageLayoutMode::Freeform {
                    RectF::new(tr.right - 14.0 * s, tr.bottom - 14.0 * s, tr.right - 2.0 * s, tr.bottom - 2.0 * s)
                } else {
                    RectF::default()
                };

                computed_hover = TileHoverAction {
                    tile_index: Some(hi),
                    rot_left_rect: rl_rc,
                    rot_right_rect: rr_rc,
                    remove_rect: rm_rc,
                    free_resize_rect: resize_rc,
                };

                let pill_bg = ColorF::rgba(0.08, 0.10, 0.15, 0.78);
                if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(pill_bg), None) {
                    let fg_col = ColorF::rgba(1.0, 1.0, 1.0, 0.96);
                    for (brc, icon_id) in [
                        (rl_rc, VectorIconId::ActionRotateCcw),
                        (rr_rc, VectorIconId::ActionRotateCw),
                    ] {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(brc.left, brc.top, brc.right, brc.bottom), 6.0 * s),
                            &bg_br,
                        );
                        render_vector_icon_d2d(gfx, rt, icon_id, brc, fg_col, Some(1.4 * s));
                    }
                    if can_del {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f(rm_rc.left, rm_rc.top, rm_rc.right, rm_rc.bottom), 6.0 * s),
                            &bg_br,
                        );
                        let inner = RectF::new(
                            rm_rc.left + 5.0 * s,
                            rm_rc.top + 5.0 * s,
                            rm_rc.right - 5.0 * s,
                            rm_rc.bottom - 5.0 * s,
                        );
                        if let Ok(tbr) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 0.45, 0.45, 1.0)), None) {
                            COLLAGE_ICON_CACHE.with(|cache| {
                                cache.draw_icon(
                                    gfx,
                                    rt,
                                    &tbr,
                                    LucideIcon::Trash,
                                    inner.left,
                                    inner.top,
                                    inner.width(),
                                    color_to_d2d(ColorF::rgba(1.0, 0.45, 0.45, 1.0)),
                                    1.8,
                                    false,
                                );
                            });
                        }
                    }
                    if resize_rc.width() > 1.0
                        && let Ok(acc_br) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
                    {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f(resize_rc.left, resize_rc.top, resize_rc.right, resize_rc.bottom), 3.0 * s), &acc_br);
                    }
                }
            }

            rt.PopAxisAlignedClip();
        }
        if let Some(out) = out_hover_action {
            *out = computed_hover;
        }

        // 4e. 舞台右下角缩放读数微胶囊
        let zoom_pct = (editor.view_zoom * 100.0).round() as i32;
        let zoom_txt = format!("{zoom_pct}%");
        let z_rc = RectF::new(
            stage_layout.stage_rect.right - 74.0 * s,
            stage_layout.stage_rect.bottom - 34.0 * s,
            stage_layout.stage_rect.right - 12.0 * s,
            stage_layout.stage_rect.bottom - 10.0 * s,
        );
        if let Ok(zbg) = rt.CreateSolidColorBrush(&color_to_d2d(palette.chip_bg), None) {
            rt.FillRoundedRectangle(&rounded_rect(rect_f(z_rc.left, z_rc.top, z_rc.right, z_rc.bottom), 6.0 * s), &zbg);
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &zoom_txt,
            z_rc,
            palette.muted_text,
            12.0 * s,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                font_family: Some("Consolas"),
                wrap: false,
                ellipsis: false,
                ..Default::default()
            },
        );

        // 5. 绘制所有顶栏/副栏/底栏按钮、色板与矢量三键
        for btn in &stage_layout.buttons {
            let is_hov = editor.hover_btn == Some(btn.id);
            let is_prs = editor.pressed_btn == Some(btn.id);
            if let Some(sw_idx) = btn.swatch {
                let c = swatch_color_for_bg(sw_idx);
                let cx = (btn.rect.left + btn.rect.right) * 0.5;
                let cy = (btn.rect.top + btn.rect.bottom) * 0.5;
                let r = btn.rect.width().min(btn.rect.height()) * 0.44;
                if let Ok(cbr) = rt.CreateSolidColorBrush(&color_to_d2d(c), None) {
                    rt.FillEllipse(&D2D1_ELLIPSE { point: pt(cx, cy), radiusX: r, radiusY: r }, &cbr);
                }
                let ring_col = if btn.active { palette.accent } else { palette.panel_border };
                if let Ok(rbr) = rt.CreateSolidColorBrush(&color_to_d2d(ring_col), None) {
                    rt.DrawEllipse(&D2D1_ELLIPSE { point: pt(cx, cy), radiusX: r + 1.0, radiusY: r + 1.0 }, &rbr, if btn.active { 2.0 * s } else { 1.0 }, None);
                }
                continue;
            }

            if matches!(btn.id, CollageBtnId::WinMin | CollageBtnId::WinMax | CollageBtnId::WinClose) {
                let bg = if btn.id == CollageBtnId::WinClose && (is_hov || is_prs) {
                    ColorF::rgba(0.90, 0.24, 0.24, 0.90)
                } else if is_prs {
                    palette.press_bg
                } else if is_hov {
                    palette.hover_bg
                } else {
                    ColorF::rgba(0.0, 0.0, 0.0, 0.0)
                };
                if bg.a > 0.01
                    && let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(bg), None)
                {
                    rt.FillRoundedRectangle(&rounded_rect(rect_f(btn.rect.left, btn.rect.top, btn.rect.right, btn.rect.bottom), 6.0 * s), &br);
                }
                let fg = if btn.id == CollageBtnId::WinClose && (is_hov || is_prs) {
                    ColorF::rgba(1.0, 1.0, 1.0, 1.0)
                } else {
                    palette.primary_text
                };
                let icon = match btn.id {
                    CollageBtnId::WinMin => LucideIcon::Minus,
                    CollageBtnId::WinMax => {
                        if editor.maximized {
                            LucideIcon::Restore
                        } else {
                            LucideIcon::Maximize
                        }
                    }
                    _ => LucideIcon::Close,
                };
                let icon_sz = (14.0 * s).min(btn.rect.width() - 8.0 * s);
                let ix = (btn.rect.left + btn.rect.right - icon_sz) * 0.5;
                let iy = (btn.rect.top + btn.rect.bottom - icon_sz) * 0.5;
                if let Ok(ibr) = rt.CreateSolidColorBrush(&color_to_d2d(fg), None) {
                    COLLAGE_ICON_CACHE.with(|cache| {
                        cache.draw_icon(
                            gfx,
                            rt,
                            &ibr,
                            icon,
                            ix,
                            iy,
                            icon_sz,
                            color_to_d2d(fg),
                            1.9,
                            false,
                        );
                    });
                }
                continue;
            }

            let bg = if btn.primary {
                if is_prs || is_hov {
                    ColorF::rgba(
                        (palette.accent.r * 0.88).clamp(0.0, 1.0),
                        (palette.accent.g * 0.88).clamp(0.0, 1.0),
                        (palette.accent.b * 0.88).clamp(0.0, 1.0),
                        1.0,
                    )
                } else {
                    palette.accent
                }
            } else if btn.active {
                ColorF::rgba(palette.accent.r, palette.accent.g, palette.accent.b, 0.20)
            } else if is_prs {
                palette.press_bg
            } else if is_hov {
                palette.hover_bg
            } else {
                palette.chip_bg
            };
            let rr = D2D1_ROUNDED_RECT {
                rect: rect_f(btn.rect.left, btn.rect.top, btn.rect.right, btn.rect.bottom),
                radiusX: 7.0 * s,
                radiusY: 7.0 * s,
            };
            if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(bg), None) {
                rt.FillRoundedRectangle(&rr, &br);
            }
            if (btn.outline || btn.active)
                && let Ok(obr) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
            {
                rt.DrawRoundedRectangle(&rr, &obr, 1.1 * s, None);
            }

            let fg = if btn.primary {
                palette.accent_text
            } else if btn.active || btn.outline {
                palette.accent
            } else {
                palette.primary_text
            };
            draw_themed_text_d2d(
                gfx,
                rt,
                &btn.label,
                btn.rect,
                fg,
                12.0 * s,
                if btn.primary || btn.active {
                    TextWeight::SemiBold
                } else {
                    TextWeight::Medium
                },
                TextAlign::Center,
                TextParaAlign::Center,
            );
        }

        // 6. 底部短暂 Toast 反馈胶囊
        if now_epoch_ms() < editor.toast_until_ms && !editor.toast_text.is_empty() {
            let measured_tw = measure_themed_text_width_px(
                gfx,
                &editor.toast_text,
                12.0 * s,
                TextWeight::SemiBold,
                None,
                true,
                true,
            );
            let tw = (measured_tw + 32.0 * s).clamp(140.0 * s, (w - 24.0 * s).max(140.0 * s));
            let th = 30.0 * s;
            let trc = RectF::new((w - tw) * 0.5, stage_layout.stage_rect.bottom - th - 14.0 * s, (w + tw) * 0.5, stage_layout.stage_rect.bottom - 14.0 * s);
            if let Ok(tbr) = rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) {
                rt.FillRoundedRectangle(&rounded_rect(rect_f(trc.left, trc.top, trc.right, trc.bottom), 8.0 * s), &tbr);
            }
            if let Ok(tbor) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) {
                rt.DrawRoundedRectangle(&rounded_rect(rect_f(trc.left, trc.top, trc.right, trc.bottom), 8.0 * s), &tbor, 1.0, None);
            }
            draw_themed_text_d2d(
                gfx,
                rt,
                &editor.toast_text,
                trc,
                palette.primary_text,
                12.0 * s,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
            );
        }

        // 7. 顶栏 / 副栏 / 底栏按钮悬停微晶玻璃 Tooltip 与快捷键键帽（零遮挡、严防出界）
        if editor.dragging_tile.is_none()
            && editor.resizing_tile.is_none()
            && editor.pressed_btn.is_none()
            && let Some(hov_id) = editor.hover_btn
            && let Some(hov_btn) = stage_layout.buttons.iter().find(|b| b.id == hov_id)
        {
            let tip = resolve_collage_btn_tooltip(hov_id, editor.maximized, i18n);
            if !tip.is_empty() {
                let metrics = measure_glass_tooltip(gfx, &tip, s, true);
                let pad_edge = 10.0 * s;
                let max_tip_w = (w - pad_edge * 2.0).max(80.0 * s);
                let tip_w = metrics.total_w.min(max_tip_w);
                let tip_h = metrics.total_h;
                let anchor_cx = (hov_btn.rect.left + hov_btn.rect.right) * 0.5;
                let tip_l = (anchor_cx - tip_w * 0.5)
                    .clamp(pad_edge, (w - pad_edge - tip_w).max(pad_edge));
                let is_footer_btn = hov_btn.rect.top >= stage_layout.footer_rect.top - 1.0;
                let gap = 6.0 * s;
                let mut tip_t = if is_footer_btn {
                    hov_btn.rect.top - tip_h - gap
                } else {
                    hov_btn.rect.bottom + gap
                };
                if tip_t < pad_edge {
                    tip_t = (hov_btn.rect.bottom + gap).min((h - pad_edge - tip_h).max(pad_edge));
                } else if tip_t + tip_h > h - pad_edge {
                    tip_t = (hov_btn.rect.top - tip_h - gap).max(pad_edge);
                }
                let tip_rc = RectF::new(tip_l, tip_t, tip_l + tip_w, tip_t + tip_h);
                draw_glass_tooltip_bubble(
                    gfx,
                    rt,
                    tip_rc,
                    &tip,
                    s,
                    palette,
                    floating_style,
                    gp_style.material,
                    snap.capabilities.transparency_enabled,
                    None,
                    true,
                );
            }
        }

        rt.SetTransform(&prev_tf);
    }
}

fn resolve_collage_btn_tooltip(
    id: CollageBtnId,
    maximized: bool,
    i18n: &OverlayI18n,
) -> String {
    match id {
        CollageBtnId::WinMin => i18n.tr("最小化", "Minimize"),
        CollageBtnId::WinMax => {
            if maximized {
                i18n.tr("还原窗口", "Restore Window")
            } else {
                i18n.tr("最大化窗口", "Maximize Window")
            }
        }
        CollageBtnId::WinClose => i18n.tr("关闭拼图工作台 (Esc)", "Close Collage (Esc)"),
        CollageBtnId::ModeVertical => i18n.tr("纵向无缝长拼", "Vertical Strip"),
        CollageBtnId::ModeHorizontal => i18n.tr("横向全景横拼", "Horizontal Strip"),
        CollageBtnId::ModeGrid2 => i18n.tr("2 列自动网格", "2-Column Grid"),
        CollageBtnId::ModeGrid3 => i18n.tr("3 列自动网格", "3-Column Grid"),
        CollageBtnId::ModeGrid4 => i18n.tr("4 列自动网格", "4-Column Grid"),
        CollageBtnId::ModeFreeform => i18n.tr("自由画布（可拖拽缩放与 8px 磁吸）", "Freeform Canvas (Drag & Snap)"),
        CollageBtnId::ToggleUniform => i18n.tr("切换统一等宽 / 等高对齐", "Toggle Uniform Alignment"),
        CollageBtnId::CycleGap => i18n.tr("循环切换图片间距", "Cycle Tile Spacing"),
        CollageBtnId::CyclePad => i18n.tr("循环切换画布外边距", "Cycle Outer Padding"),
        CollageBtnId::CycleRadius => i18n.tr("循环切换卡片圆角", "Cycle Corner Radius"),
        CollageBtnId::ToggleShadow => i18n.tr("开关卡片立体投影", "Toggle Drop Shadow"),
        CollageBtnId::BgSwatch(0) => i18n.tr("纯白画布背景", "White Background"),
        CollageBtnId::BgSwatch(1) => i18n.tr("深黑画布背景", "Dark Background"),
        CollageBtnId::BgSwatch(2) => i18n.tr("透明画布背景", "Transparent Background"),
        CollageBtnId::BgSwatch(3) => i18n.tr("天青渐变背景", "Sky Gradient Background"),
        CollageBtnId::BgSwatch(4) => i18n.tr("落日渐变背景", "Sunset Gradient Background"),
        CollageBtnId::BgSwatch(_) => i18n.tr("翡翠渐变背景", "Emerald Gradient Background"),
        CollageBtnId::AddCapture => i18n.tr("继续截取新区域加入拼图", "Capture another region into collage"),
        CollageBtnId::PasteClip => i18n.tr("粘贴剪贴板图片 (Ctrl+V)", "Paste Clipboard Image (Ctrl+V)"),
        CollageBtnId::PickImages => i18n.tr("从磁盘选择本地图片追加", "Pick local image files"),
        CollageBtnId::EnterMarkup => i18n.tr("进入截图标注工具精修 (Ctrl+E)", "Open in Markup Editor (Ctrl+E)"),
        CollageBtnId::Pin => i18n.tr("贴图置顶到桌面 (Ctrl+T)", "Pin to Desktop (Ctrl+T)"),
        CollageBtnId::SaveAs => i18n.tr("另存为高清图片 (Ctrl+S)", "Save Image As (Ctrl+S)"),
        CollageBtnId::CopyDone => i18n.tr("复制拼图并完成 (Ctrl+C / Enter)", "Copy & Done (Ctrl+C / Enter)"),
    }
}
