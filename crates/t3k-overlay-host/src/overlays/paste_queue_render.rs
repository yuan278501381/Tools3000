//! 粘贴队列悬浮胶囊纯 D2D 渲染与实时文案生成子模块 (`paste_queue_render.rs`)。
//!
//! 1:1 复刻 `main:src/ui/PasteQueueOverlay.cpp`：
//! - 左侧实底高亮状态徽章（录制态红底 + 白色呼吸圆点 + `REC N`；常规态主题强调色实底白字 `i/N` / 循环态 `i/N L`）；
//! - 中部主行直显下一条待贴预览（无冗余「粘贴队列」/「下一条:」前缀），副行按 `PasteQueueDisplayConfig` 与悬停目标展示实时热键提示（`Tab 连续自动填表 (Esc 停止)`）；
//! - 右侧 4 枚纯矢量按钮（`PasteNext` 实心右指播放三角、`AutoFillTab` `->|` 制表符 / 运行态红底实心停止方块、`Skip` `>|`、`Close` `X`）；
//! - 全字号走 `overlay_dpi_scaled_font_px(base, s)`，High-DPI 100%~200%+ 排版严丝合缝。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette,
};
use t3k_overlays::{PasteQueueButtonId, PasteQueueOverlay, PasteQueueSnapshot};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows_numerics::Vector2;

use super::PasteQueueSceneModel;
use crate::native_win::{color_to_d2d, load_sandbox_config};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_dwrite_text, draw_glass_capsule_d2d, draw_line, draw_rounded_rect, fill_ellipse,
    fill_rounded_rect, overlay_dpi_scaled_font_px, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 粘贴队列副行热键提示与展示配置（1:1 对齐 `main:PasteQueueOverlay::DisplayConfig`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasteQueueDisplayConfig {
    pub show_overlay: bool,
    pub hijack_ctrl_v: bool,
    pub paste_hotkey: String,
}

impl Default for PasteQueueDisplayConfig {
    fn default() -> Self {
        Self {
            show_overlay: true,
            hijack_ctrl_v: true,
            paste_hotkey: "Alt+Q".to_string(),
        }
    }
}

impl PasteQueueDisplayConfig {
    /// 从沙箱持久化 `config.json` 兜底读取粘贴队列热键与 `Ctrl+V` 接管状态。
    pub fn load_from_sandbox() -> Self {
        let mut cfg = Self::default();
        let root = load_sandbox_config();
        let clip = root.get("clipboard");
        let get_bool = |k: &str| -> Option<bool> {
            clip.and_then(|c| c.get(k))
                .or_else(|| root.get(k))
                .and_then(serde_json::Value::as_bool)
        };
        let get_str = |k: &str| -> Option<String> {
            clip.and_then(|c| c.get(k))
                .or_else(|| root.get(k))
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        if let Some(v) = get_bool("pasteQueueShowOverlay").or_else(|| get_bool("showOverlay")) {
            cfg.show_overlay = v;
        }
        if let Some(v) = get_bool("pasteQueueHijackCtrlV").or_else(|| get_bool("hijackCtrlV")) {
            cfg.hijack_ctrl_v = v;
        }
        if let Some(hk) = get_str("pasteQueuePasteHotkey").or_else(|| get_str("pasteHotkey")) {
            cfg.paste_hotkey = hk;
        }
        cfg
    }

    /// 合并单次 `pasteQueue.show`/`update` JSON 载荷中的实时配置字段。
    pub fn apply_payload_overrides(&mut self, payload: &serde_json::Value) {
        if let Some(v) = payload
            .get("showOverlay")
            .or_else(|| payload.get("pasteQueueShowOverlay"))
            .and_then(serde_json::Value::as_bool)
        {
            self.show_overlay = v;
        }
        if let Some(v) = payload
            .get("hijackCtrlV")
            .or_else(|| payload.get("pasteQueueHijackCtrlV"))
            .and_then(serde_json::Value::as_bool)
        {
            self.hijack_ctrl_v = v;
        }
        if let Some(hk) = payload
            .get("pasteHotkey")
            .or_else(|| payload.get("pasteQueuePasteHotkey"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            self.paste_hotkey = hk.to_string();
        }
    }
}

#[derive(Debug, Clone)]
pub struct PasteQueueRenderExtras {
    pub pressed_button: PasteQueueButtonId,
    pub loop_mode: bool,
    pub display_config: PasteQueueDisplayConfig,
}

impl Default for PasteQueueRenderExtras {
    fn default() -> Self {
        Self {
            pressed_button: PasteQueueButtonId::None,
            loop_mode: false,
            display_config: PasteQueueDisplayConfig::default(),
        }
    }
}

/// P0-PQ-2: 1:1 复刻 `main:PasteQueueOverlay.cpp:76-159` 按钮纯矢量图元（实心右指播放三角 / `->|` Tab 符与停止方块 / `>|` 跳过 / `X` 关闭）。
fn draw_paste_queue_button_glyph_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    btn_id: PasteQueueButtonId,
    rect: RectF,
    s: f32,
    auto_filling: bool,
    color: ColorF,
) {
    let cx = (rect.left + rect.right) * 0.5;
    let cy = (rect.top + rect.bottom) * 0.5;
    let stroke = (1.55 * s).max(1.35);

    match btn_id {
        PasteQueueButtonId::PasteNext => {
            // 实心右指播放三角（立即粘贴下一条）
            let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
                return;
            };
            let Ok(sink) = (unsafe { geo.Open() }) else {
                return;
            };
            let rx = 4.6 * s;
            let ry = 5.2 * s;
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        x: cx - rx * 0.72,
                        y: cy - ry,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                sink.AddLine(Vector2 { x: cx + rx, y: cy });
                sink.AddLine(Vector2 {
                    x: cx - rx * 0.72,
                    y: cy + ry,
                });
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok()
                    && let Ok(brush) = rt.CreateSolidColorBrush(&color_to_d2d(color), None)
                {
                    rt.FillGeometry(&geo, &brush, None);
                }
            }
        }
        PasteQueueButtonId::AutoFillTab => {
            if auto_filling {
                // 自动连填运行态：实心圆角停止方块
                let half = 4.2 * s;
                fill_rounded_rect(
                    rt,
                    RectF::new(cx - half, cy - half, cx + half, cy + half),
                    1.8 * s,
                    color,
                );
            } else {
                // Tab 连续填表符号：右箭头 + 右侧竖线 (->|)
                let left_x = cx - 5.2 * s;
                let mid_x = cx + 2.0 * s;
                let bar_x = cx + 5.0 * s;
                let arrow_h = 3.2 * s;
                draw_line(
                    rt,
                    PointF::new(left_x, cy),
                    PointF::new(mid_x, cy),
                    stroke,
                    color,
                );
                draw_line(
                    rt,
                    PointF::new(mid_x - arrow_h, cy - arrow_h),
                    PointF::new(mid_x, cy),
                    stroke,
                    color,
                );
                draw_line(
                    rt,
                    PointF::new(mid_x - arrow_h, cy + arrow_h),
                    PointF::new(mid_x, cy),
                    stroke,
                    color,
                );
                draw_line(
                    rt,
                    PointF::new(bar_x, cy - 4.5 * s),
                    PointF::new(bar_x, cy + 4.5 * s),
                    stroke,
                    color,
                );
            }
        }
        PasteQueueButtonId::Skip => {
            // 跳过符号：右向实心小三角 + 右侧竖线 (>|)
            if let Ok(geo) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
                && let Ok(sink) = unsafe { geo.Open() }
            {
                let tri_left = cx - 4.8 * s;
                let tri_right = cx + 1.4 * s;
                let ry = 4.4 * s;
                unsafe {
                    sink.BeginFigure(
                        Vector2 {
                            x: tri_left,
                            y: cy - ry,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    sink.AddLine(Vector2 {
                        x: tri_right,
                        y: cy,
                    });
                    sink.AddLine(Vector2 {
                        x: tri_left,
                        y: cy + ry,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok()
                        && let Ok(brush) = rt.CreateSolidColorBrush(&color_to_d2d(color), None)
                    {
                        rt.FillGeometry(&geo, &brush, None);
                    }
                }
            }
            let bar_x = cx + 4.2 * s;
            draw_line(
                rt,
                PointF::new(bar_x, cy - 4.4 * s),
                PointF::new(bar_x, cy + 4.4 * s),
                stroke,
                color,
            );
        }
        PasteQueueButtonId::Close => {
            let d = 4.1 * s;
            draw_line(
                rt,
                PointF::new(cx - d, cy - d),
                PointF::new(cx + d, cy + d),
                stroke,
                color,
            );
            draw_line(
                rt,
                PointF::new(cx + d, cy - d),
                PointF::new(cx - d, cy + d),
                stroke,
                color,
            );
        }
        _ => {}
    }
}

/// P1-PQ-1: 按实时快照、悬停目标与 `PasteQueueDisplayConfig` 生成主行与副行文案（1:1 对齐 `main:803-852`）。
pub fn build_paste_queue_lines(
    snap: &PasteQueueSnapshot,
    hovered_button: PasteQueueButtonId,
    cfg: &PasteQueueDisplayConfig,
    i18n: &OverlayI18n,
) -> (String, String) {
    let trimmed_preview = snap.next_preview_text.trim().replace(['\r', '\n'], " ");
    let title = if snap.has_pending() {
        if trimmed_preview.is_empty() {
            i18n.tr("待粘贴条目", "Queued item")
        } else {
            trimmed_preview
        }
    } else if snap.recording {
        i18n.tr("正在录制粘贴队列", "Recording Paste Queue")
    } else {
        i18n.tr("粘贴队列", "Paste Queue")
    };

    let paste_key = if cfg.paste_hotkey.trim().is_empty() {
        "Alt+Q"
    } else {
        cfg.paste_hotkey.trim()
    };
    let has_pending = snap.has_pending();

    let sub = if hovered_button == PasteQueueButtonId::Badge && snap.recording {
        i18n.tr("点击停止录制并保留当前队列", "Click to stop recording")
    } else if hovered_button == PasteQueueButtonId::PasteNext {
        if has_pending {
            i18n.tr_fmt("粘贴下一条 ({0})", "Paste next ({0})", &[paste_key])
        } else {
            i18n.tr(
                "队列为空，先按 Ctrl+C 复制内容入队",
                "Queue empty - press Ctrl+C to enqueue",
            )
        }
    } else if hovered_button == PasteQueueButtonId::AutoFillTab {
        if snap.auto_filling {
            i18n.tr("停止 Tab 自动连填", "Stop Tab auto-fill")
        } else if has_pending {
            i18n.tr(
                "Tab 连续自动填表 (Esc 停止)",
                "Auto-fill fields with Tab (Esc stops)",
            )
        } else {
            i18n.tr(
                "队列为空，先按 Ctrl+C 复制内容入队",
                "Queue empty - press Ctrl+C to enqueue",
            )
        }
    } else if hovered_button == PasteQueueButtonId::Skip {
        if has_pending {
            i18n.tr("跳过当前条目", "Skip current item")
        } else {
            i18n.tr(
                "队列为空，先按 Ctrl+C 复制内容入队",
                "Queue empty - press Ctrl+C to enqueue",
            )
        }
    } else if hovered_button == PasteQueueButtonId::Close {
        i18n.tr("关闭并清空粘贴队列", "Close and clear queue")
    } else if snap.auto_filling {
        i18n.tr(
            "正在 Tab 自动连填... 按 Esc 急停",
            "Auto-filling with Tab... Esc to stop",
        )
    } else if snap.recording {
        i18n.tr_fmt(
            "连续 Ctrl+C 入队 · {0} 粘贴 · 点 REC 停录",
            "Ctrl+C to enqueue · {0} paste · Click REC to stop",
            &[paste_key],
        )
    } else if cfg.hijack_ctrl_v {
        i18n.tr_fmt(
            "Ctrl+V / {0} 顺序粘贴 · Esc 恢复普通粘贴",
            "Ctrl+V / {0} next · Esc restores normal paste",
            &[paste_key],
        )
    } else {
        i18n.tr_fmt(
            "{0} 粘贴下一条 · Ctrl+V 仍可普通粘贴",
            "{0} paste next · Ctrl+V stays normal",
            &[paste_key],
        )
    };

    (title, sub)
}

/// 纯 D2D 渲染 PasteQueue 粘贴队列胶囊场景（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_paste_queue_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &PasteQueueSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    render_paste_queue_scene_ext_d2d(
        gfx,
        rt,
        rect_w,
        rect_h,
        model,
        &PasteQueueRenderExtras::default(),
        palette,
        style,
        bg_ctx,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn render_paste_queue_scene_ext_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &PasteQueueSceneModel,
    extras: &PasteQueueRenderExtras,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.clamp(0.75, 4.0);
    let container = RectF::new(0.0, 0.0, rect_w, rect_h);
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let layout = &model.layout;
    let snap = &model.snapshot;

    let cap = rtl_rect(container, layout.capsule_rect, rtl);
    draw_glass_capsule_d2d(rt, cap, layout.corner_radius, palette, style, bg_ctx, true);

    // 1. 左侧/RTL右侧 实底高亮计数或录制脉冲徽章（1:1 对齐 main:763-799）
    let badge_rect = rtl_rect(container, layout.badge_rect, rtl);
    let rec_col = ColorF::rgba(0.94, 0.27, 0.34, 0.96);
    let badge_hovered = snap.recording && model.hovered_button == PasteQueueButtonId::Badge;
    let badge_pressed = snap.recording && extras.pressed_button == PasteQueueButtonId::Badge;
    let badge_fill = if snap.recording {
        if badge_pressed {
            ColorF::rgba(0.82, 0.19, 0.26, 0.98)
        } else if badge_hovered {
            ColorF::rgba(0.98, 0.34, 0.40, 0.98)
        } else {
            rec_col
        }
    } else if snap.auto_filling {
        palette.accent.with_alpha(0.88)
    } else {
        palette.accent
    };
    let badge_r = badge_rect.height() * 0.5;
    fill_rounded_rect(rt, badge_rect, badge_r, badge_fill);
    if badge_hovered {
        draw_rounded_rect(
            rt,
            badge_rect,
            badge_r,
            1.0 * s,
            ColorF::rgba(1.0, 1.0, 1.0, 0.45),
        );
    } else if palette.is_high_contrast {
        draw_rounded_rect(
            rt,
            badge_rect.inset(0.5, 0.5),
            (badge_r - 0.5).max(1.0),
            1.4,
            palette.panel_outer_border,
        );
    }

    let count_text = if snap.recording {
        format!("REC {}", snap.total_count)
    } else {
        let cur_one = if snap.total_count > 0 {
            (snap.current_index + 1).min(snap.total_count)
        } else {
            0
        };
        if extras.loop_mode {
            format!("{cur_one}/{} L", snap.total_count)
        } else {
            format!("{cur_one}/{}", snap.total_count)
        }
    };

    if snap.recording {
        let dot_r = 3.3 * s;
        let pulse = 0.65 + 0.35 * model.pulse_phase.sin();
        let dot_x = if rtl {
            badge_rect.right - 11.0 * s
        } else {
            badge_rect.left + 11.0 * s
        };
        let dot_y = badge_rect.top + badge_rect.height() * 0.5;
        fill_ellipse(
            rt,
            PointF::new(dot_x, dot_y),
            dot_r,
            dot_r,
            ColorF::rgba(1.0, 1.0, 1.0, pulse.clamp(0.25, 1.0)),
        );
    }

    let badge_fg = if snap.recording {
        ColorF::rgba(1.0, 1.0, 1.0, 0.98)
    } else {
        palette.on_accent
    };
    let badge_text_rect = if snap.recording {
        if rtl {
            RectF::new(
                badge_rect.left + 3.0 * s,
                badge_rect.top,
                badge_rect.right - 15.0 * s,
                badge_rect.bottom,
            )
        } else {
            RectF::new(
                badge_rect.left + 15.0 * s,
                badge_rect.top,
                badge_rect.right - 3.0 * s,
                badge_rect.bottom,
            )
        }
    } else {
        badge_rect
    };
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(12.2, s),
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &count_text, &fmt, badge_text_rect, badge_fg);
    }

    // 2. 中部主行（直显下一条预览）与副行（实时快捷键/悬停提示）
    let text_rect = rtl_rect(container, layout.text_area_rect, rtl);
    let mid_y = (text_rect.top + text_rect.bottom) * 0.5 + 1.0 * s;
    let (title_line, sub_line) =
        build_paste_queue_lines(snap, model.hovered_button, &extras.display_config, i18n);

    let title_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    if let Ok(fmt_title) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(13.0, s),
        TextWeight::SemiBold,
        if rtl {
            TextAlign::Trailing
        } else {
            TextAlign::Leading
        },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(
            rt,
            &title_line,
            &fmt_title,
            RectF::new(text_rect.left, text_rect.top, text_rect.right, mid_y),
            title_fg,
        );
    }

    let sub_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
    if let Ok(fmt_sub) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(12.0, s),
        TextWeight::Medium,
        if rtl {
            TextAlign::Trailing
        } else {
            TextAlign::Leading
        },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(
            rt,
            &sub_line,
            &fmt_sub,
            RectF::new(text_rect.left, mid_y, text_rect.right, text_rect.bottom),
            sub_fg,
        );
    }

    // 3. 右侧 4 个纯矢量微晶按钮（1:1 对齐 main:867-898 视觉语义与悬停反馈）
    let is_dark = palette.panel_bg.r < 0.35;
    let btn_bg_idle = if palette.is_high_contrast {
        palette.panel_bg
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.06)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.05)
    };
    let btn_bg_hover = if palette.is_high_contrast {
        palette.hover_bg
    } else if is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.16)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.12)
    };
    let icon_col = title_fg;
    let icon_muted = if palette.is_high_contrast {
        palette.muted_text
    } else {
        sub_fg.with_alpha((sub_fg.a * 0.45).clamp(0.25, 0.6))
    };

    let buttons = [
        PasteQueueButtonId::PasteNext,
        PasteQueueButtonId::AutoFillTab,
        PasteQueueButtonId::Skip,
        PasteQueueButtonId::Close,
    ];
    for (idx, btn_id) in buttons.iter().enumerate() {
        let r = rtl_rect(container, layout.button_rects[idx], rtl);
        let enabled = PasteQueueOverlay::is_button_interactive(snap, *btn_id);
        let hovered = enabled && model.hovered_button == *btn_id;
        let pressed = enabled && extras.pressed_button == *btn_id;
        let draw_rc = if pressed { r.inset(0.8 * s, 0.8 * s) } else { r };
        let btn_r = (8.0 * s).min(draw_rc.height() * 0.5);

        let bg = if *btn_id == PasteQueueButtonId::AutoFillTab && snap.auto_filling {
            if hovered {
                rec_col
            } else {
                rec_col.with_alpha(0.85)
            }
        } else if *btn_id == PasteQueueButtonId::PasteNext && hovered {
            palette.accent.with_alpha(if pressed { 0.95 } else { 0.86 })
        } else if *btn_id == PasteQueueButtonId::Close && hovered {
            rec_col.with_alpha(if pressed { 0.90 } else { 0.78 })
        } else if hovered {
            if pressed {
                btn_bg_hover.with_alpha((btn_bg_hover.a * 1.3).min(1.0))
            } else {
                btn_bg_hover
            }
        } else {
            btn_bg_idle
        };

        fill_rounded_rect(rt, draw_rc, btn_r, bg);
        if palette.is_high_contrast {
            draw_rounded_rect(
                rt,
                draw_rc.inset(0.5, 0.5),
                (btn_r - 0.5).max(1.0),
                1.2,
                if hovered {
                    palette.accent_border
                } else {
                    palette.chip_border
                },
            );
        }

        let glyph_col = if !enabled {
            icon_muted
        } else if (*btn_id == PasteQueueButtonId::AutoFillTab && snap.auto_filling)
            || (*btn_id == PasteQueueButtonId::PasteNext && hovered)
            || (*btn_id == PasteQueueButtonId::Close && hovered)
        {
            ColorF::rgba(1.0, 1.0, 1.0, 0.98)
        } else {
            icon_col
        };

        draw_paste_queue_button_glyph_d2d(
            gfx,
            rt,
            *btn_id,
            draw_rc,
            s,
            snap.auto_filling,
            glyph_col,
        );
    }
}
