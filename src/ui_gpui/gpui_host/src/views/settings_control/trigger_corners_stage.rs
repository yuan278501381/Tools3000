// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners_stage.rs — 现代真实比例空间显示器 8 热区可视化舞台
//
// 设计目标（Apple / Raycast / BetterTouchTool 级空间交互体验）：
//   1. 真实物理宽高比显示器建模：横屏 [1.25, 2.35]（4:3 / 16:10 / 16:9 / 21:9 肉眼区分），
//      竖屏 [0.55, 0.85] 自动收窄拉高，无探测默认 16:10 (2560×1600)；
//   2. 真实物理热区形态：4 角 = 贴角 L 形双边发光折角 + 渐晕扇垫；4 边 = 贴边修长胶囊光条
//      （扩大隐形易点命中热区，严格零重叠且物理方位免疫阿拉伯语 RTL 镜像）；
//   3. 中央通透悬浮微晶焦点卡（Center HUD）：释放 65%+ 画面呼吸感，支持悬停即时预览与
//      多屏共享拼缝避让状态可视化；
//   4. 全量几何纯函数与图标资产自带单元测试，保障 0 重叠、0 裁切、0 缺图。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{linear_color_stop, linear_gradient, Entity, Hsla};
use gpui_kit::component::input::{InputState, TextareaState};

use super::*;
use super::trigger_corners::{
    format_hotcorner_action_label, HotCornerActionKind, ParsedHotCornerAction,
};
use super::trigger_corners_model::{
    collect_zone_bindings, detect_shared_boundary_zones, find_zone_spec, parse_hotzone_action,
    resolve_ignore_shared_edges, summarize_zone_bindings, DetectedMonitorItem, HotTriggerSpec,
    SharedBoundaryMask, HOT_ZONES, SHARED_MONITOR_SCOPE, UI_KEY_HOVER_ZONE, UI_KEY_TRIGGER,
    UI_KEY_ZONE,
};

/// 屏幕无探测时的默认逻辑物理尺寸（16:10 黄金比例）
pub(super) const DEFAULT_STAGE_MONITOR_W: u32 = 2560;
pub(super) const DEFAULT_STAGE_MONITOR_H: u32 = 1600;

/// 屏幕坐标内的轴对齐矩形（用于纯函数无重叠几何断言与绝对定位渲染）
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct StageRect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[cfg(test)]
impl StageRect {
    #[inline]
    pub(super) fn right(self) -> f32 {
        self.x + self.w
    }

    #[inline]
    pub(super) fn bottom(self) -> f32 {
        self.y + self.h
    }

    /// 严格开区间相交判定（允许紧邻或留隙，任何 >0.01px 的重叠均判为相交）
    pub(super) fn intersects(self, other: Self) -> bool {
        const EPS: f32 = 0.01;
        self.x + EPS < other.right()
            && other.x + EPS < self.right()
            && self.y + EPS < other.bottom()
            && other.y + EPS < self.bottom()
    }
}

/// 现代空间显示器舞台完整几何布局（全部由 `compute_monitor_stage_geometry` 确定性推导）
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MonitorStageGeometry {
    pub(super) raw_aspect: f32,
    pub(super) aspect: f32,
    pub(super) is_portrait: bool,
    pub(super) screen_w: f32,
    pub(super) screen_h: f32,
    pub(super) bezel_px: f32,
    pub(super) inset: f32,
    pub(super) corner_arm_w: f32,
    pub(super) corner_arm_h: f32,
    pub(super) corner_hit_w: f32,
    pub(super) corner_hit_h: f32,
    pub(super) top_bottom_edge_x: f32,
    pub(super) top_bottom_edge_w: f32,
    pub(super) top_bottom_edge_hit_h: f32,
    pub(super) left_right_edge_y: f32,
    pub(super) left_right_edge_h: f32,
    pub(super) left_right_edge_hit_w: f32,
    pub(super) hud_max_w: f32,
    pub(super) hud_max_h: f32,
    pub(super) stand_neck_w: f32,
    pub(super) stand_neck_h: f32,
    pub(super) stand_base_w: f32,
    pub(super) stand_base_h: f32,
}

impl MonitorStageGeometry {
    /// 返回指定热区在屏幕坐标系 `[0..screen_w] × [0..screen_h]` 内的精确点击命中矩形
    pub(super) fn zone_hit_rect(&self, zone_key: &str) -> StageRect {
        match zone_key {
            "topLeft" => StageRect {
                x: self.inset,
                y: self.inset,
                w: self.corner_hit_w,
                h: self.corner_hit_h,
            },
            "topRight" => StageRect {
                x: self.screen_w - self.inset - self.corner_hit_w,
                y: self.inset,
                w: self.corner_hit_w,
                h: self.corner_hit_h,
            },
            "bottomLeft" => StageRect {
                x: self.inset,
                y: self.screen_h - self.inset - self.corner_hit_h,
                w: self.corner_hit_w,
                h: self.corner_hit_h,
            },
            "bottomRight" => StageRect {
                x: self.screen_w - self.inset - self.corner_hit_w,
                y: self.screen_h - self.inset - self.corner_hit_h,
                w: self.corner_hit_w,
                h: self.corner_hit_h,
            },
            "topEdge" => StageRect {
                x: self.top_bottom_edge_x,
                y: self.inset,
                w: self.top_bottom_edge_w,
                h: self.top_bottom_edge_hit_h,
            },
            "bottomEdge" => StageRect {
                x: self.top_bottom_edge_x,
                y: self.screen_h - self.inset - self.top_bottom_edge_hit_h,
                w: self.top_bottom_edge_w,
                h: self.top_bottom_edge_hit_h,
            },
            "leftEdge" => StageRect {
                x: self.inset,
                y: self.left_right_edge_y,
                w: self.left_right_edge_hit_w,
                h: self.left_right_edge_h,
            },
            "rightEdge" => StageRect {
                x: self.screen_w - self.inset - self.left_right_edge_hit_w,
                y: self.left_right_edge_y,
                w: self.left_right_edge_hit_w,
                h: self.left_right_edge_h,
            },
            _ => StageRect { x: 0.0, y: 0.0, w: 0.0, h: 0.0 },
        }
    }
}

/// 纯函数：根据显示器真实物理宽高与宿主容器上限，推导真实比例显示器与 8 热区零重叠几何。
/// - 无探测（`monitor_w == 0 || monitor_h == 0`）默认按 `16:10 (2560×1600)` 呈现；
/// - 横屏宽高比优雅钳制在 `[1.25, 2.35]`（清晰区分 4:3 / 16:10 / 16:9 / 21:9 带鱼屏）；
/// - 竖屏宽高比优雅钳制在 `[0.55, 0.85]`（自动收窄拉高）；
/// - 8 个热区严格按物理角落/边缘占比分布，同时受最小可点击下限与零重叠不变量保护。
pub(super) fn compute_monitor_stage_geometry(
    monitor_w: u32,
    monitor_h: u32,
    container_max_w: f32,
    container_max_h: f32,
) -> MonitorStageGeometry {
    let (eff_w, eff_h) = if monitor_w > 0 && monitor_h > 0 {
        (monitor_w, monitor_h)
    } else {
        (DEFAULT_STAGE_MONITOR_W, DEFAULT_STAGE_MONITOR_H)
    };
    let raw_aspect = eff_w as f32 / eff_h as f32;
    let is_portrait = eff_h > eff_w;
    let aspect = if is_portrait {
        raw_aspect.clamp(0.55, 0.85)
    } else {
        raw_aspect.clamp(1.25, 2.35)
    };

    let safe_max_w = container_max_w.max(200.0);
    let safe_max_h = container_max_h.max(180.0);

    let mut w = safe_max_w;
    let mut h = w / aspect;
    if h > safe_max_h {
        h = safe_max_h;
        w = h * aspect;
    }

    // 保障在极限小容器下仍保有最小可交互舞台尺寸
    let screen_w = w.round().max(if is_portrait { 196.0 } else { 280.0 });
    let screen_h = h.round().max(if is_portrait { 260.0 } else { 190.0 });

    let bezel_px = 5.0;
    let inset = if is_portrait { 5.0 } else { 6.0 };

    // 最小可点击热区与角-边安全呼吸间隙不变量
    const MIN_CORNER_HIT: f32 = 42.0;
    const MIN_EDGE_SPAN_X: f32 = 60.0;
    const MIN_EDGE_SPAN_Y: f32 = 56.0;
    const MIN_GAP: f32 = 6.0;

    // 4 角视觉折角臂长（对齐 C++ HotCornerGeometry.h 14% 角落避让比例并兼顾点击友好性）
    let target_arm_w = if is_portrait {
        (screen_w * 0.21).clamp(MIN_CORNER_HIT, 62.0)
    } else {
        (screen_w * 0.165).clamp(52.0, 92.0)
    };
    let target_arm_h = if is_portrait {
        (screen_h * 0.175).clamp(48.0, 70.0)
    } else {
        (screen_h * 0.225).clamp(44.0, 72.0)
    };

    let max_corner_w = ((screen_w - 2.0 * inset - MIN_EDGE_SPAN_X - 2.0 * MIN_GAP) * 0.5)
        .max(MIN_CORNER_HIT);
    let max_corner_h = ((screen_h - 2.0 * inset - MIN_EDGE_SPAN_Y - 2.0 * MIN_GAP) * 0.5)
        .max(MIN_CORNER_HIT);

    let corner_hit_w = target_arm_w.min(max_corner_w).round();
    let corner_hit_h = target_arm_h.min(max_corner_h).round();
    let corner_arm_w = corner_hit_w;
    let corner_arm_h = corner_hit_h;

    let gap_x = if is_portrait {
        (screen_w * 0.03).clamp(MIN_GAP, 10.0).round()
    } else {
        (screen_w * 0.026).clamp(8.0, 14.0).round()
    };
    let gap_y = if is_portrait {
        (screen_h * 0.032).clamp(8.0, 14.0).round()
    } else {
        (screen_h * 0.032).clamp(7.0, 12.0).round()
    };

    // 上下边缘热区：水平居中夹在左右两角之间，命中高度 >= 30px 极易点击
    let tb_x = inset + corner_hit_w + gap_x;
    let tb_w = (screen_w - 2.0 * tb_x).max(MIN_EDGE_SPAN_X).round();
    let tb_x_centered = ((screen_w - tb_w) * 0.5).round();
    let top_bottom_edge_hit_h = if screen_h < 220.0 { 30.0 } else { 34.0 };

    // 左右边缘热区：垂直居中夹在上下两角之间，命中宽度 >= 34px 极易点击
    let lr_y = inset + corner_hit_h + gap_y;
    let lr_h = (screen_h - 2.0 * lr_y).max(MIN_EDGE_SPAN_Y).round();
    let lr_y_centered = ((screen_h - lr_h) * 0.5).round();
    let left_right_edge_hit_w = if is_portrait { 34.0 } else { 38.0 };

    // 中央 HUD 悬浮状态卡安全留白包围盒（绝不侵入左右/上下边缘命中热区）
    let hud_side_pad = if is_portrait { 6.0 } else { 14.0 };
    let hud_vert_pad = if screen_h < 250.0 { 6.0 } else { 12.0 };
    let hud_max_w = (screen_w - 2.0 * (inset + left_right_edge_hit_w + hud_side_pad))
        .clamp(112.0, 324.0)
        .round();
    let hud_max_h = (screen_h - 2.0 * (inset + top_bottom_edge_hit_h + hud_vert_pad))
        .clamp(92.0, 190.0)
        .round();

    let stand_neck_w = (screen_w * 0.09).clamp(26.0, 44.0).round();
    let stand_neck_h = if is_portrait { 12.0 } else { 14.0 };
    let stand_base_w = (screen_w * 0.28).clamp(84.0, 144.0).round();
    let stand_base_h = 5.0;

    MonitorStageGeometry {
        raw_aspect,
        aspect,
        is_portrait,
        screen_w,
        screen_h,
        bezel_px,
        inset,
        corner_arm_w,
        corner_arm_h,
        corner_hit_w,
        corner_hit_h,
        top_bottom_edge_x: tb_x_centered,
        top_bottom_edge_w: tb_w,
        top_bottom_edge_hit_h,
        left_right_edge_y: lr_y_centered,
        left_right_edge_h: lr_h,
        left_right_edge_hit_w,
        hud_max_w,
        hud_max_h,
        stand_neck_w,
        stand_neck_h,
        stand_base_w,
        stand_base_h,
    }
}

/// 精简动作短文本（用于贴角紧凑标签与中央 HUD 胶囊，去除冗余类型前缀避免拥挤截断）
pub(super) fn format_zone_compact_action_chip(
    domains: &std::collections::HashMap<String, Value>,
    parsed: &ParsedHotCornerAction,
) -> String {
    match parsed.kind {
        HotCornerActionKind::None => i18n::t_or_str("", "未绑定", "Unbound"),
        HotCornerActionKind::Builtin => {
            let base = builtin_command_label(parsed.builtin_idx);
            let resolved = resolve_builtin_param_display(domains, parsed.builtin_idx, &parsed.param);
            if resolved.is_empty() {
                base
            } else {
                format!("{base} · {resolved}")
            }
        }
        HotCornerActionKind::Hotkey => parsed.hotkey.clone(),
        HotCornerActionKind::Run => parsed
            .program_path
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(parsed.program_path.as_str())
            .trim()
            .to_string(),
        HotCornerActionKind::Shell => {
            let first = parsed
                .shell_cmd
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Shell");
            let short: String = first.chars().take(18).collect();
            short
        }
        HotCornerActionKind::Lua => {
            let first = parsed
                .lua_script
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("Lua");
            let short: String = first.chars().take(18).collect();
            format!("Lua: {short}")
        }
    }
}

/// 返回 8 大热区对应的语义方向 Lucide 矢量图标名（100% 收录于 `Tools3000Assets`）
pub(super) fn zone_direction_icon(zone_key: &str) -> &'static str {
    match zone_key {
        "topLeft" | "topRight" | "bottomLeft" | "bottomRight" => "crosshair",
        "topEdge" => "arrow-up",
        "bottomEdge" => "arrow-down",
        "leftEdge" => "arrow-left",
        "rightEdge" => "arrow-right",
        _ => "monitor",
    }
}

/// 切换热区时需要同步水合的 5 个表单输入状态实体集合
#[derive(Clone)]
pub(super) struct StageSlotInputs {
    pub(super) param: Entity<InputState>,
    pub(super) run_path: Entity<InputState>,
    pub(super) run_args: Entity<InputState>,
    pub(super) shell: Entity<InputState>,
    pub(super) lua: Entity<TextareaState>,
}

/// 单个热区的渲染快照（与状态配色逻辑解耦）
struct ZoneVisualState {
    title: String,
    is_selected: bool,
    is_hovered: bool,
    is_shared_blocked: bool,
    binding_count: usize,
    compact_first_action: Option<String>,
    tooltip_text: SharedString,
}

impl ZoneVisualState {
    fn configured(&self) -> bool {
        self.binding_count > 0
    }
}

/// 统一计算热区视觉色彩（全量响应深浅色 + 6 大动态主题强调色 + 选中/悬停/已配置/拼缝避让态）
struct ZoneTone {
    stroke: Hsla,
    glow: Hsla,
    pad_bg: Hsla,
    badge_bg: Hsla,
    label_color: Hsla,
    label_opacity: f32,
}

fn resolve_zone_tone(st: &ZoneVisualState, pal: GpuiPalette) -> ZoneTone {
    let configured = st.configured();
    if st.is_selected {
        return ZoneTone {
            stroke: pal.accent,
            glow: hex_alpha(pal.accent_hex, if pal.dark { 0x4A } else { 0x36 }),
            pad_bg: hex_alpha(pal.accent_hex, if pal.dark { 0x26 } else { 0x1A }),
            badge_bg: pal.accent,
            label_color: pal.accent_text,
            label_opacity: 1.0,
        };
    }
    if st.is_shared_blocked {
        return ZoneTone {
            stroke: if st.is_hovered {
                pal.warning
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.22)
            } else {
                hex_alpha(0x18181B, 0x24)
            },
            glow: hsla(0.0, 0.0, 0.0, 0.0),
            pad_bg: if st.is_hovered {
                hex_alpha(0xF59E0B, if pal.dark { 0x1E } else { 0x16 })
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            },
            badge_bg: pal.text_muted,
            label_color: if st.is_hovered { pal.warning } else { pal.text_muted },
            label_opacity: if st.is_hovered { 0.92 } else { 0.64 },
        };
    }
    if configured {
        let success_hex = if pal.dark { 0x34D399 } else { 0x059669 };
        return ZoneTone {
            stroke: if st.is_hovered { pal.accent } else { pal.success },
            glow: if st.is_hovered {
                hex_alpha(pal.accent_hex, if pal.dark { 0x3A } else { 0x2A })
            } else {
                hex_alpha(success_hex, if pal.dark { 0x2E } else { 0x20 })
            },
            pad_bg: if st.is_hovered {
                hex_alpha(pal.accent_hex, if pal.dark { 0x20 } else { 0x14 })
            } else {
                hex_alpha(success_hex, if pal.dark { 0x1B } else { 0x12 })
            },
            badge_bg: if st.is_hovered { pal.accent } else { pal.success },
            label_color: if st.is_hovered { pal.accent_text } else { pal.text_primary },
            label_opacity: 1.0,
        };
    }
    if st.is_hovered {
        return ZoneTone {
            stroke: pal.accent_border,
            glow: hex_alpha(pal.accent_hex, if pal.dark { 0x2A } else { 0x1C }),
            pad_bg: hex_alpha(pal.accent_hex, if pal.dark { 0x18 } else { 0x10 }),
            badge_bg: pal.accent,
            label_color: pal.accent_text,
            label_opacity: 0.96,
        };
    }
    ZoneTone {
        stroke: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.20)
        } else {
            hex_alpha(0x18181B, 0x22)
        },
        glow: hsla(0.0, 0.0, 0.0, 0.0),
        pad_bg: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.025)
        } else {
            hex_alpha(0x18181B, 0x05)
        },
        badge_bg: pal.border_strong,
        label_color: pal.text_muted,
        label_opacity: 0.56,
    }
}

/// 屏幕内部柔和现代壁纸感斜向渐变（浅色冷瓷微雾 / 深色午夜曜石微雾）
fn screen_canvas_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (top_left, bottom_right) = if pal.dark {
        (calibrated_rgb(0x0E131F), calibrated_rgb(0x171D2E))
    } else {
        (calibrated_rgb(0xF5F7FC), calibrated_rgb(0xE8EEF8))
    };
    linear_gradient(
        135.0,
        linear_color_stop(top_left, 0.0),
        linear_color_stop(bottom_right, 1.0),
    )
}

/// 屏幕壁纸叠加极轻动态主题色斜向柔雾（呼应全局 6 大宝石主题强调色）
fn screen_accent_mist_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let mist_a = hex_alpha(pal.accent_hex, if pal.dark { 0x19 } else { 0x11 });
    let mist_b = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(
        145.0,
        linear_color_stop(mist_a, 0.0),
        linear_color_stop(mist_b, 0.68),
    )
}

/// 现代阳极氧化铝合金/曜石微边框渐变
fn monitor_bezel_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (top, bot) = if pal.dark {
        (calibrated_rgb(0x2A303E), calibrated_rgb(0x1B1F2A))
    } else {
        (calibrated_rgb(0x3B4252), calibrated_rgb(0x252A36))
    };
    linear_gradient(
        180.0,
        linear_color_stop(top, 0.0),
        linear_color_stop(bot, 1.0),
    )
}

/// 极简铝合金支架立柱拉丝渐变
fn monitor_stand_neck_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (top, bot) = if pal.dark {
        (calibrated_rgb(0x272C38), calibrated_rgb(0x3A4152))
    } else {
        (calibrated_rgb(0xAEB6C4), calibrated_rgb(0xCFD5DF))
    };
    linear_gradient(
        180.0,
        linear_color_stop(top, 0.0),
        linear_color_stop(bot, 1.0),
    )
}

/// 极简铝合金支架横托盘渐变
fn monitor_stand_base_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (top, bot) = if pal.dark {
        (calibrated_rgb(0x454D60), calibrated_rgb(0x2C3240))
    } else {
        (calibrated_rgb(0xDDE2EA), calibrated_rgb(0xB6BECA))
    };
    linear_gradient(
        180.0,
        linear_color_stop(top, 0.0),
        linear_color_stop(bot, 1.0),
    )
}

impl SettingsAppView {
    /// 渲染「触发角与贴边」现代真实比例空间显示器热区可视化舞台（替代旧版 3×3 方块卡片）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_hotcorner_spatial_stage(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        hc_disabled: bool,
        mon_is_disabled: bool,
        sel_scope: &str,
        sel_zone: &'static str,
        sel_trig: &'static str,
        detected_monitors: &[DetectedMonitorItem],
        cur_monitor_info: Option<&DetectedMonitorItem>,
        inputs: StageSlotInputs,
        cx: &mut Context<Self>,
    ) -> Div {
        let domains_snap = self.domains.clone();
        let ignore_shared_edges = resolve_ignore_shared_edges(&domains_snap);

        // 确定舞台展示参考显示器：选中单屏用该屏；全部共用时优先主屏（无探测时按 16:10 回退）
        let primary_detected = detected_monitors
            .iter()
            .find(|m| m.is_primary)
            .or_else(|| detected_monitors.first());
        let reference_monitor = cur_monitor_info.or(primary_detected);

        let (pw, ph) = reference_monitor
            .filter(|m| m.width > 0 && m.height > 0)
            .map(|m| (m.width as u32, m.height as u32))
            .unwrap_or_else(|| {
                let (rw, rh) = crate::window_shell::primary_monitor_physical_resolution();
                if rw > 0 && rh > 0 {
                    (rw, rh)
                } else {
                    (DEFAULT_STAGE_MONITOR_W, DEFAULT_STAGE_MONITOR_H)
                }
            });

        let is_portrait_ref = ph > pw;
        let max_w = if is_narrow { 410.0 } else { 560.0 };
        let max_h = if is_portrait_ref {
            if is_narrow { 340.0 } else { 378.0 }
        } else if is_narrow {
            270.0
        } else {
            326.0
        };
        let geo = compute_monitor_stage_geometry(pw, ph, max_w, max_h);

        // 计算多屏共享边避让掩码（单屏、无拓扑坐标或 ignoreSharedEdges=false 时恒为全 false）
        let shared_mask: SharedBoundaryMask = reference_monitor
            .map(|m| detect_shared_boundary_zones(m, detected_monitors, ignore_shared_edges))
            .unwrap_or_default();

        let hovered_zone: Option<&'static str> = self
            .ui_strings
            .get(UI_KEY_HOVER_ZONE)
            .and_then(|k| HOT_ZONES.iter().find(|z| z.key == k.as_str()).map(|z| z.key));

        let aspect_badge = format_monitor_aspect_badge(pw, ph);
        let resolution_badge = ltr_isolate(&format!("{pw}×{ph} ({aspect_badge})"));

        // 构造单个热区的状态快照与 Tooltip
        let build_zone_state = |zkey: &'static str| -> ZoneVisualState {
            let zspec = find_zone_spec(zkey);
            let title = i18n::t_or_str("", zspec.label_zh, zspec.label_en);
            let is_selected = sel_zone == zkey;
            let is_hovered = hovered_zone == Some(zkey);
            let is_shared_blocked = shared_mask.is_blocked(zkey);
            let (binding_count, first_opt) = summarize_zone_bindings(&domains_snap, sel_scope, zkey);
            let compact_first_action = first_opt
                .as_ref()
                .map(|(_, parsed)| format_zone_compact_action_chip(&domains_snap, parsed));
            let tooltip_text: SharedString = if is_shared_blocked {
                let seam_tip = i18n::t_or_str(
                    "",
                    "位于多屏拼缝，已启用共享边避让",
                    "On shared monitor seam (bypassed)",
                );
                if let Some((ftrig, fparsed)) = first_opt {
                    let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                    let act = format_hotcorner_action_label(&domains_snap, &fparsed);
                    SharedString::from(format!("{title} · {seam_tip} ({t_lbl}: {act})"))
                } else {
                    SharedString::from(format!("{title} · {seam_tip}"))
                }
            } else if let Some((ftrig, fparsed)) = first_opt {
                let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                let act = format_hotcorner_action_label(&domains_snap, &fparsed);
                if binding_count > 1 {
                    SharedString::from(format!("{title} · {t_lbl}: {act} (+{})", binding_count - 1))
                } else {
                    SharedString::from(format!("{title} · {t_lbl}: {act}"))
                }
            } else {
                let unbound = i18n::t_or_str("", "未绑定动作，点击配置", "Unbound · Click to configure");
                SharedString::from(format!("{title} · {unbound}"))
            };

            ZoneVisualState {
                title,
                is_selected,
                is_hovered,
                is_shared_blocked,
                binding_count,
                compact_first_action,
                tooltip_text,
            }
        };

        // 统一点击选中 + 悬停实时预览事件绑定器（100% 保留原有状态联动与表单水合契约）
        let attach_zone_interactions = |el: Stateful<Div>,
                                        zkey: &'static str,
                                        tip: SharedString,
                                        cx: &mut Context<Self>|
         -> Stateful<Div> {
            let zspec = find_zone_spec(zkey);
            let scope_click = sel_scope.to_string();
            let domains_click = domains_snap.clone();
            let inputs_click = inputs.clone();

            el.cursor_pointer()
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    if *hovered {
                        if this.ui_strings.get(UI_KEY_HOVER_ZONE).map(String::as_str) != Some(zkey) {
                            this.ui_strings
                                .insert(UI_KEY_HOVER_ZONE.into(), zkey.to_string());
                            cx.notify();
                        }
                    } else if this.ui_strings.get(UI_KEY_HOVER_ZONE).map(String::as_str) == Some(zkey) {
                        this.ui_strings.remove(UI_KEY_HOVER_ZONE);
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.ui_strings.insert(UI_KEY_ZONE.into(), zkey.to_string());
                    if matches!(zkey, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
                        this.selected_hotcorner = zkey;
                    }
                    let (_, first_b) = summarize_zone_bindings(&domains_click, &scope_click, zkey);
                    let next_trig = first_b
                        .map(|(t, _)| t.key)
                        .unwrap_or_else(|| if zspec.is_corner { "hover" } else { "leftClick" });
                    this.ui_strings
                        .insert(UI_KEY_TRIGGER.into(), next_trig.to_string());
                    let parsed =
                        parse_hotzone_action(&domains_click, &scope_click, zkey, next_trig);
                    let next_slot = format!("{scope_click}:{zkey}:{next_trig}");
                    this.ui_strings
                        .insert(format!("hc_mode:{next_slot}"), parsed.mode_key().to_string());
                    this.lazy_input(super::LazyInputSlot::HotcornerKeystroke)
                        .update(cx, |s, cx| s.set_value(parsed.hotkey.clone(), window, cx));
                    let b_p = if parsed.kind == HotCornerActionKind::Builtin {
                        parsed.param.clone()
                    } else {
                        String::new()
                    };
                    let r_a = if parsed.kind == HotCornerActionKind::Run {
                        parsed.param.clone()
                    } else {
                        String::new()
                    };
                    inputs_click
                        .param
                        .update(cx, |s, cx| s.set_value(b_p.clone(), window, cx));
                    inputs_click
                        .run_path
                        .update(cx, |s, cx| s.set_value(parsed.program_path.clone(), window, cx));
                    inputs_click
                        .run_args
                        .update(cx, |s, cx| s.set_value(r_a.clone(), window, cx));
                    inputs_click
                        .shell
                        .update(cx, |s, cx| s.set_value(parsed.shell_cmd.clone(), window, cx));
                    inputs_click
                        .lua
                        .update(cx, |s, cx| s.set_value(parsed.lua_script.clone(), window, cx));
                    this.text_input_last_backend
                        .insert(format!("hc-cmd-param:{next_slot}"), b_p);
                    this.text_input_last_backend
                        .insert(format!("hc-run-path:{next_slot}"), parsed.program_path);
                    this.text_input_last_backend
                        .insert(format!("hc-run-args:{next_slot}"), r_a);
                    this.text_input_last_backend
                        .insert(format!("hc-shell-cmd:{next_slot}"), parsed.shell_cmd);
                    this.text_input_last_backend
                        .insert(format!("hc-lua-script:{next_slot}"), parsed.lua_script);
                    cx.notify();
                }))
        };

        // ── 4 个角落 L 形双边发光折角渲染器（严格物理四角坐标，免疫 RTL 镜像） ──
        let render_corner = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = matches!(zkey, "topLeft" | "topRight");
            let is_left = matches!(zkey, "topLeft" | "bottomLeft");
            let arm_thick = if st.is_selected {
                6.0
            } else if st.configured() || st.is_hovered {
                5.5
            } else {
                4.5
            };
            let glow_thick = arm_thick + 3.5;
            let show_glow = st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);
            let show_short_action = !geo.is_portrait && rect.w >= 76.0;

            let mut container = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .bg(tone.pad_bg)
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.46));

            // 外角贴合屏幕玻璃微弧，内角采用柔美大扇形圆角
            container = match zkey {
                "topLeft" => container
                    .rounded_tl(px(6.0))
                    .rounded_tr(px(6.0))
                    .rounded_bl(px(6.0))
                    .rounded_br(px(18.0)),
                "topRight" => container
                    .rounded_tr(px(6.0))
                    .rounded_tl(px(6.0))
                    .rounded_br(px(6.0))
                    .rounded_bl(px(18.0)),
                "bottomLeft" => container
                    .rounded_bl(px(6.0))
                    .rounded_tl(px(6.0))
                    .rounded_br(px(6.0))
                    .rounded_tr(px(18.0)),
                _ => container
                    .rounded_br(px(6.0))
                    .rounded_tr(px(6.0))
                    .rounded_bl(px(6.0))
                    .rounded_tl(px(18.0)),
            };

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            // 1. 折角柔和光晕背衬（仅选中 / 悬停 / 已配置）
            if show_glow {
                let mut h_glow = div()
                    .absolute()
                    .w(px(geo.corner_arm_w))
                    .h(px(glow_thick))
                    .rounded(px(99.0))
                    .bg(tone.glow);
                let mut v_glow = div()
                    .absolute()
                    .w(px(glow_thick))
                    .h(px(geo.corner_arm_h))
                    .rounded(px(99.0))
                    .bg(tone.glow);
                h_glow = if is_top { h_glow.top_0() } else { h_glow.bottom_0() };
                h_glow = if is_left { h_glow.left_0() } else { h_glow.right_0() };
                v_glow = if is_top { v_glow.top_0() } else { v_glow.bottom_0() };
                v_glow = if is_left { v_glow.left_0() } else { v_glow.right_0() };
                container = container.child(h_glow).child(v_glow);
            }

            // 2. L 形双边实心发光折角（水平臂 + 垂直臂在角顶点无缝融合）
            let mut h_arm = div()
                .absolute()
                .w(px(geo.corner_arm_w))
                .h(px(arm_thick))
                .rounded(px(99.0))
                .bg(tone.stroke);
            let mut v_arm = div()
                .absolute()
                .w(px(arm_thick))
                .h(px(geo.corner_arm_h))
                .rounded(px(99.0))
                .bg(tone.stroke);
            h_arm = if is_top { h_arm.top_0() } else { h_arm.bottom_0() };
            h_arm = if is_left { h_arm.left_0() } else { h_arm.right_0() };
            v_arm = if is_top { v_arm.top_0() } else { v_arm.bottom_0() };
            v_arm = if is_left { v_arm.left_0() } else { v_arm.right_0() };
            container = container.child(h_arm).child(v_arm);

            // 3. 角内侧紧凑状态标识（计数圆标 + 可选超精简动作短标签，绝不越界）
            let mut inner_box = div()
                .absolute()
                .max_w(px((rect.w - 12.0).max(24.0)))
                .overflow_hidden();
            inner_box = if is_top {
                inner_box.top(px(10.0))
            } else {
                inner_box.bottom(px(10.0))
            };
            inner_box = if is_left {
                inner_box.left(px(10.0))
            } else {
                inner_box.right(px(10.0))
            };

            if st.is_shared_blocked {
                let mut row = h_flex().items_center().gap(px(3.0));
                if !is_left {
                    row = row.justify_end();
                }
                row = row.child(lucide_svg("unlink", 12.0).text_color(tone.label_color));
                if st.configured() {
                    row = row.child(
                        div()
                            .h(px(17.0))
                            .min_w(px(17.0))
                            .px(px(4.5))
                            .rounded(px(99.0))
                            .bg(tone.badge_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .text_color(gpui_kit::white())
                            .child(st.binding_count.to_string()),
                    );
                }
                container = container.child(inner_box.child(row));
            } else if st.configured() {
                let count_pill = div()
                    .h(px(18.0))
                    .min_w(px(18.0))
                    .px(px(5.0))
                    .flex_shrink_0()
                    .rounded(px(99.0))
                    .bg(tone.badge_bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .tabular_nums()
                    .text_color(gpui_kit::white())
                    .child(st.binding_count.to_string());

                let mut row = h_flex().items_center().gap(px(4.0)).min_w_0();
                if !is_left {
                    row = row.justify_end();
                }
                let short_lbl = st.compact_first_action.clone().unwrap_or_default();
                if show_short_action && !short_lbl.is_empty() {
                    let lbl_el = div()
                        .min_w_0()
                        .max_w(px((rect.w - 36.0).max(28.0)))
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.label_color)
                        .child(short_lbl);
                    if is_left {
                        row = row.child(count_pill).child(lbl_el);
                    } else {
                        row = row.child(lbl_el).child(count_pill);
                    }
                } else {
                    row = row.child(count_pill);
                }
                container = container.child(inner_box.child(row));
            } else if st.is_selected || st.is_hovered {
                let mut row = h_flex().items_center().gap(px(4.0));
                if !is_left {
                    row = row.justify_end();
                }
                row = row.child(
                    div()
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(tone.label_color)
                        .child(st.title.clone()),
                );
                container = container.child(inner_box.child(row));
            }

            container
        };

        // ── 上 / 下贴边修长光条渲染器（视觉光条 7~9px，隐形命中热区 >= 30px 极易点中） ──
        let render_h_edge = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = zkey == "topEdge";
            let bar_h = if st.is_selected {
                9.0
            } else if st.configured() || st.is_hovered {
                8.0
            } else {
                6.5
            };
            let show_glow = st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);

            let show_pad = st.is_selected || st.is_hovered;
            let mut container = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_col()
                .items_center()
                .when(is_top, |d| {
                    d.justify_start()
                        .rounded_tl(px(5.0))
                        .rounded_tr(px(5.0))
                        .rounded_bl(px(12.0))
                        .rounded_br(px(12.0))
                })
                .when(!is_top, |d| {
                    d.justify_end()
                        .rounded_bl(px(5.0))
                        .rounded_br(px(5.0))
                        .rounded_tl(px(12.0))
                        .rounded_tr(px(12.0))
                })
                .when(show_pad, |d| d.bg(tone.pad_bg))
                .gap(px(2.5))
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.46));

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            // 贴边修长圆润胶囊光条（自带外发光环）
            let bar_wrap = div()
                .relative()
                .w_full()
                .h(px(bar_h))
                .flex()
                .items_center()
                .justify_center()
                .when(show_glow, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(-2.0))
                            .right(px(-2.0))
                            .top(px(-2.0))
                            .bottom(px(-2.0))
                            .rounded(px(99.0))
                            .bg(tone.glow),
                    )
                })
                .child(
                    div()
                        .w_full()
                        .h(px(bar_h))
                        .rounded(px(99.0))
                        .bg(tone.stroke),
                );

            // 贴条内侧的极简微标签（共享边显示拼缝避让；已配置显示胶囊；未配置极克制淡显）
            let label_el = if st.is_shared_blocked {
                h_dir()
                    .items_center()
                    .gap(px(4.0))
                    .opacity(tone.label_opacity)
                    .child(lucide_svg("unlink", 11.5).text_color(tone.label_color))
                    .child(
                        div()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tone.label_color)
                            .child(i18n::t_or_str("", "拼缝避让", "Shared Seam")),
                    )
                    .into_any_element()
            } else if st.configured() {
                let short_text = st
                    .compact_first_action
                    .as_deref()
                    .filter(|s| !s.is_empty() && !geo.is_portrait)
                    .map(|s| format!("{} · {}", st.title, s))
                    .unwrap_or_else(|| st.title.clone());
                h_dir()
                    .max_w(px((rect.w - 8.0).max(52.0)))
                    .items_center()
                    .gap(px(5.0))
                    .px(px(6.0))
                    .py(px(0.5))
                    .rounded(px(99.0))
                    .bg(tone.pad_bg)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tone.label_color)
                            .child(short_text),
                    )
                    .child(
                        div()
                            .h(px(16.0))
                            .min_w(px(16.0))
                            .px(px(4.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(tone.badge_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .text_color(gpui_kit::white())
                            .child(st.binding_count.to_string()),
                    )
                    .into_any_element()
            } else {
                div()
                    .opacity(tone.label_opacity)
                    .truncate()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(if st.is_selected || st.is_hovered {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(tone.label_color)
                    .child(st.title.clone())
                    .into_any_element()
            };

            if is_top {
                container.child(bar_wrap).child(label_el)
            } else {
                container.child(label_el).child(bar_wrap)
            }
        };

        // ── 左 / 右贴边垂直修长光条渲染器（视觉光条宽 7~9px，隐形命中热区 >= 34px 极易点中） ──
        let render_v_edge = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_left = zkey == "leftEdge";
            let bar_w = if st.is_selected {
                9.0
            } else if st.configured() || st.is_hovered {
                8.0
            } else {
                6.5
            };
            let show_glow = st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);

            // 严格物理水平排布（绝不走 h_dir() 防止 RTL 颠倒光条贴壁侧）
            let show_pad = st.is_selected || st.is_hovered;
            let mut container = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .items_center()
                .when(is_left, |d| {
                    d.justify_start()
                        .rounded_tl(px(5.0))
                        .rounded_bl(px(5.0))
                        .rounded_tr(px(12.0))
                        .rounded_br(px(12.0))
                })
                .when(!is_left, |d| {
                    d.justify_end()
                        .rounded_tr(px(5.0))
                        .rounded_br(px(5.0))
                        .rounded_tl(px(12.0))
                        .rounded_bl(px(12.0))
                })
                .when(show_pad, |d| d.bg(tone.pad_bg))
                .gap(px(5.0))
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.46));

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            let bar_wrap = div()
                .relative()
                .w(px(bar_w))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .when(show_glow, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(-2.0))
                            .right(px(-2.0))
                            .top(px(-2.0))
                            .bottom(px(-2.0))
                            .rounded(px(99.0))
                            .bg(tone.glow),
                    )
                })
                .child(
                    div()
                        .w(px(bar_w))
                        .h_full()
                        .rounded(px(99.0))
                        .bg(tone.stroke),
                );

            let side_indicator = if st.is_shared_blocked {
                v_flex()
                    .items_center()
                    .justify_center()
                    .gap(px(3.0))
                    .opacity(tone.label_opacity)
                    .child(lucide_svg("unlink", 12.0).text_color(tone.label_color))
                    .when(st.configured(), |col| {
                        col.child(
                            div()
                                .h(px(16.0))
                                .min_w(px(16.0))
                                .px(px(4.0))
                                .rounded(px(99.0))
                                .bg(tone.badge_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .tabular_nums()
                                .text_color(gpui_kit::white())
                                .child(st.binding_count.to_string()),
                        )
                    })
                    .into_any_element()
            } else if st.configured() {
                v_flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(
                        div()
                            .h(px(18.0))
                            .min_w(px(18.0))
                            .px(px(5.0))
                            .rounded(px(99.0))
                            .bg(tone.badge_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .text_color(gpui_kit::white())
                            .child(st.binding_count.to_string()),
                    )
                    .into_any_element()
            } else {
                div()
                    .opacity(if st.is_selected || st.is_hovered { 0.92 } else { 0.42 })
                    .child(
                        lucide_svg(if is_left { "arrow-left" } else { "arrow-right" }, 12.0)
                            .text_color(tone.label_color),
                    )
                    .into_any_element()
            };

            if is_left {
                container.child(bar_wrap).child(side_indicator)
            } else {
                container.child(side_indicator).child(bar_wrap)
            }
        };

        // ── 中央通透悬浮微晶焦点状态卡（先于 8 热区挂载，绝不遮挡任何边缘/角落点击） ──
        let hud_zone_key = hovered_zone.unwrap_or(sel_zone);
        let hud_is_preview = hovered_zone.is_some_and(|h| h != sel_zone);
        let hud_zone_spec = find_zone_spec(hud_zone_key);
        let hud_zone_title = i18n::t_or_str("", hud_zone_spec.label_zh, hud_zone_spec.label_en);
        let hud_bindings = collect_zone_bindings(&domains_snap, sel_scope, hud_zone_key);
        let hud_shared_blocked = shared_mask.is_blocked(hud_zone_key);
        let center_hud = render_center_hud_card(
            &domains_snap,
            &geo,
            hud_zone_key,
            &hud_zone_title,
            &resolution_badge,
            sel_trig,
            hud_is_preview,
            hud_shared_blocked,
            hc_disabled || mon_is_disabled,
            &hud_bindings,
            pal,
        );

        // ── 现代屏幕玻璃内壁（底部极淡 Dock 暗示线 + 中央 HUD + 8 物理热区） ──
        let show_subtle_dock = !geo.is_portrait && geo.screen_h >= 248.0;
        let screen_interior = div()
            .relative()
            .w(px(geo.screen_w))
            .h(px(geo.screen_h))
            .rounded(px(9.0))
            .overflow_hidden()
            .bg(screen_canvas_gradient(pal))
            .border_1()
            .border_color(if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.07)
            } else {
                hex_alpha(0x18181B, 0x0E)
            })
            // 极淡主题斜向壁纸氛围微雾
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(screen_accent_mist_gradient(pal)),
            )
            // 底部纤细现代桌面 Dock / 任务栏暗示线（浮于下边缘热区安全带之上，零点击干扰）
            .when(show_subtle_dock, |el| {
                el.child(
                    h_flex()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(geo.inset + geo.top_bottom_edge_hit_h + 2.0))
                        .justify_center()
                        .child(
                            h_flex()
                                .px(px(10.0))
                                .h(px(4.5))
                                .rounded(px(99.0))
                                .items_center()
                                .gap(px(5.0))
                                .bg(if pal.dark {
                                    hsla(0.0, 0.0, 1.0, 0.055)
                                } else {
                                    hex_alpha(0x18181B, 0x08)
                                })
                                .child(
                                    div()
                                        .w(px(12.0))
                                        .h(px(2.0))
                                        .rounded(px(99.0))
                                        .bg(hex_alpha(pal.accent_hex, if pal.dark { 0x66 } else { 0x55 })),
                                )
                                .child(
                                    div()
                                        .w(px(5.0))
                                        .h(px(2.0))
                                        .rounded(px(99.0))
                                        .bg(pal.border_strong),
                                )
                                .child(
                                    div()
                                        .w(px(5.0))
                                        .h(px(2.0))
                                        .rounded(px(99.0))
                                        .bg(pal.border_strong),
                                ),
                        ),
                )
            })
            // 中央通透悬浮微晶焦点状态卡（置于 8 热区下层，彻底零拦截）
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(center_hud),
            )
            // 4 个贴角 L 形双边发光折角 + 4 条贴边修长光条（顶层可交互层）
            .child(render_corner("topLeft", cx))
            .child(render_corner("topRight", cx))
            .child(render_corner("bottomLeft", cx))
            .child(render_corner("bottomRight", cx))
            .child(render_h_edge("topEdge", cx))
            .child(render_h_edge("bottomEdge", cx))
            .child(render_v_edge("leftEdge", cx))
            .child(render_v_edge("rightEdge", cx));

        // ── 底座铭牌与图例行 ──
        let scope_label = if let Some(m) = cur_monitor_info {
            format!("{} · {}", m.display_name, resolution_badge)
        } else if sel_scope == SHARED_MONITOR_SCOPE {
            let shared_prefix = i18n::t_or_str("", "全部显示器共用", "Shared (All Monitors)");
            format!("{shared_prefix} · {resolution_badge}")
        } else {
            resolution_badge.to_string()
        };

        render_modern_monitor_shell(
            &geo,
            screen_interior,
            scope_label,
            shared_mask.any_blocked(),
            pal,
        )
        .when(hc_disabled || mon_is_disabled, |el| el.opacity(0.58))
    }
}

/// 渲染屏幕正中央的通透微晶悬浮焦点状态卡（支持横屏 / 21:9 扁屏 / 9:16 竖屏自适应排版）
#[allow(clippy::too_many_arguments)]
fn render_center_hud_card(
    domains: &std::collections::HashMap<String, Value>,
    geo: &MonitorStageGeometry,
    zone_key: &'static str,
    zone_title: &str,
    resolution_badge: &str,
    sel_trig: &'static str,
    is_preview: bool,
    is_shared_blocked: bool,
    stage_disabled: bool,
    bindings: &[(&'static HotTriggerSpec, ParsedHotCornerAction)],
    pal: GpuiPalette,
) -> Div {
    let is_ultra_short = !geo.is_portrait && geo.screen_h < 252.0;
    let is_compact = geo.is_portrait || is_ultra_short;
    let max_visible_chips: usize = if geo.is_portrait {
        2
    } else if is_ultra_short {
        3
    } else {
        4
    };

    let card_bg = if pal.dark {
        hex_alpha(0x181D2B, 0xD8)
    } else {
        hex_alpha(0xFFFFFF, 0xDF)
    };
    let card_border = if is_preview {
        pal.accent_border
    } else if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.12)
    } else {
        hex_alpha(0x18181B, 0x14)
    };

    let icon_badge = div()
        .size(px(24.0))
        .flex_shrink_0()
        .rounded(px(7.0))
        .bg(pal.accent_soft)
        .border_1()
        .border_color(pal.accent_border)
        .flex()
        .items_center()
        .justify_center()
        .child(lucide_svg(zone_direction_icon(zone_key), 13.0).text_color(pal.accent_text));

    let preview_pill = is_preview.then(|| {
        div()
            .px(px(6.0))
            .py(px(1.0))
            .flex_shrink_0()
            .rounded(px(99.0))
            .bg(pal.accent_soft)
            .border_1()
            .border_color(pal.accent_border)
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.accent_text)
            .child(i18n::t_or_str("", "预览", "Preview"))
    });

    let header = if geo.is_portrait {
        v_flex()
            .w_full()
            .min_w_0()
            .items_center()
            .gap(px(4.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .child(icon_badge)
                    .child(
                        div()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(zone_title.to_string()),
                    ),
            )
            .child(
                div()
                    .truncate()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .tabular_nums()
                    .text_color(pal.text_muted)
                    .child(resolution_badge.to_string()),
            )
            .into_any_element()
    } else {
        h_dir()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .gap(px(7.0))
                    .child(icon_badge)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.0))
                            .child(
                                h_dir()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(zone_title.to_string()),
                                    )
                                    .when_some(preview_pill, |row, pill| row.child(pill)),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(resolution_badge.to_string()),
                            ),
                    ),
            )
            .into_any_element()
    };

    let body = if bindings.is_empty() {
        let guide = if stage_disabled {
            i18n::t_or_str(
                "",
                "当前已暂停生效，可在下方预先配置动作",
                "Paused now · Pre-configure actions below",
            )
        } else if geo.is_portrait {
            i18n::t_or_str(
                "",
                "未绑定动作，在下方配置",
                "Unbound · Configure below",
            )
        } else {
            i18n::t_or_str(
                "",
                "当前热区未绑定动作，在下方选择交互方式即可配置",
                "No actions bound yet. Choose a trigger below to configure.",
            )
        };
        div()
            .id("hc-stage-center-summary")
            .w_full()
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .when(geo.is_portrait, |d| d.text_center())
            .child(guide)
            .into_any_element()
    } else {
        let overflow_count = bindings.len().saturating_sub(max_visible_chips);
        let visible = &bindings[..bindings.len().min(max_visible_chips)];
        h_dir()
            .id("hc-stage-center-summary")
            .w_full()
            .min_w_0()
            .flex_wrap()
            .when(geo.is_portrait, |r| r.justify_center())
            .gap(px(5.0))
            .children(visible.iter().map(|(trig, parsed)| {
                let trig_lbl = i18n::t_or_str("", trig.label_zh, trig.label_en);
                let act_lbl = format_zone_compact_action_chip(domains, parsed);
                let is_active_trig = !is_preview && trig.key == sel_trig;
                h_dir()
                    .max_w(px((geo.hud_max_w - 22.0).max(96.0)))
                    .px(px(7.0))
                    .py(px(3.0))
                    .gap(px(4.0))
                    .items_center()
                    .rounded(px(7.0))
                    .bg(if is_active_trig {
                        pal.accent_soft
                    } else if pal.dark {
                        hsla(0.0, 0.0, 1.0, 0.065)
                    } else {
                        hex_alpha(0x18181B, 0x06)
                    })
                    .border_1()
                    .border_color(if is_active_trig {
                        pal.accent_border
                    } else {
                        pal.border_hairline
                    })
                    .child(lucide_svg(trig.icon, 11.5).text_color(if is_active_trig {
                        pal.accent_text
                    } else {
                        pal.text_muted
                    }))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if is_active_trig {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_active_trig {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            })
                            .child(format!("{trig_lbl} · {act_lbl}")),
                    )
            }))
            .when(overflow_count > 0, |row| {
                row.child(
                    div()
                        .px(px(6.5))
                        .py(px(3.0))
                        .rounded(px(7.0))
                        .bg(pal.wash_strong)
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(pal.text_secondary)
                        .child(format!("+{overflow_count}")),
                )
            })
            .into_any_element()
    };

    v_flex()
        .w(px(geo.hud_max_w))
        .max_h(px(geo.hud_max_h))
        .overflow_hidden()
        .px(px(if is_compact { 9.0 } else { 13.0 }))
        .py(px(if is_compact { 7.0 } else { 10.0 }))
        .gap(px(if is_compact { 5.0 } else { 8.0 }))
        .rounded(px(12.0))
        .bg(card_bg)
        .border_1()
        .border_color(card_border)
        .shadow(floating_shadows(pal.dark))
        .child(header)
        .when(is_shared_blocked, |card| {
            card.child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(7.0))
                    .py(px(3.0))
                    .gap(px(5.0))
                    .items_center()
                    .rounded(px(6.0))
                    .bg(hex_alpha(0xF59E0B, if pal.dark { 0x20 } else { 0x14 }))
                    .child(lucide_svg("unlink", 11.5).text_color(pal.warning))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.warning)
                            .child(i18n::t_or_str(
                                "",
                                "多屏共享拼缝 · 已启用防误触避让",
                                "Shared monitor seam · Bypassed",
                            )),
                    ),
            )
        })
        .child(body)
}

/// 现代超窄边金属/曜石硬件显示器外壳 + 微摄像头点 + 极简铝合金支架底座 + 底部铭牌与图例
fn render_modern_monitor_shell(
    geo: &MonitorStageGeometry,
    screen_interior: Div,
    caption: String,
    has_shared_seam: bool,
    pal: GpuiPalette,
) -> Div {
    v_flex()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .py(px(6.0))
        .items_center()
        // 1. 现代超窄微圆角金属/曜石显示面板外框（顶部内嵌微摄像头点）
        .child(
            div()
                .relative()
                .p(px(geo.bezel_px))
                .rounded(px(13.0))
                .bg(monitor_bezel_gradient(pal))
                .border_1()
                .border_color(if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.14)
                } else {
                    hex_alpha(0x18181B, 0x2A)
                })
                .shadow(floating_shadows(pal.dark))
                // 顶部边框正中极简微摄像头点
                .child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(1.5))
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .size(px(3.5))
                                .rounded(px(99.0))
                                .bg(calibrated_rgb(0x111827))
                                .border_1()
                                .border_color(hsla(210.0 / 360.0, 0.45, 0.65, 0.35)),
                        ),
                )
                .child(screen_interior),
        )
        // 2. 极简铝合金窄颈支架
        .child(
            div()
                .w(px(geo.stand_neck_w))
                .h(px(geo.stand_neck_h))
                .bg(monitor_stand_neck_gradient(pal))
                .border_l_1()
                .border_r_1()
                .border_color(if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.08)
                } else {
                    hex_alpha(0x18181B, 0x14)
                }),
        )
        // 3. 纤细圆润铝合金水平底座托盘
        .child(
            div()
                .w(px(geo.stand_base_w))
                .h(px(geo.stand_base_h))
                .rounded(px(99.0))
                .bg(monitor_stand_base_gradient(pal))
                .border_t_1()
                .border_color(if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.16)
                } else {
                    hsla(0.0, 0.0, 1.0, 0.65)
                }),
        )
        // 4. 底座铭牌与极简状态图例（零 Emoji，纯矢量色点）
        .child(
            h_dir()
                .pt(crate::typography::spx(8.0))
                .w_full()
                .min_w_0()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .tabular_nums()
                        .text_color(pal.text_secondary)
                        .child(caption),
                )
                .child(stage_legend_dot(
                    pal.accent,
                    i18n::t_or_str("", "当前编辑", "Selected"),
                    pal,
                ))
                .child(stage_legend_dot(
                    pal.success,
                    i18n::t_or_str("", "已配置", "Configured"),
                    pal,
                ))
                .when(has_shared_seam, |row| {
                    row.child(
                        h_dir()
                            .items_center()
                            .gap(px(4.0))
                            .child(lucide_svg("unlink", 11.5).text_color(pal.warning))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or_str("", "拼缝避让", "Shared Seam")),
                            ),
                    )
                }),
        )
}

fn stage_legend_dot(color: Hsla, label: String, pal: GpuiPalette) -> Div {
    h_dir()
        .items_center()
        .gap(px(4.5))
        .child(div().size(px(7.0)).rounded(px(99.0)).bg(color))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child(label),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::trigger_corners_model::HOT_TRIGGERS;

    fn assert_all_eight_zones_valid_and_disjoint(geo: &MonitorStageGeometry, label: &str) {
        let rects: Vec<(&'static str, StageRect)> = HOT_ZONES
            .iter()
            .map(|z| (z.key, geo.zone_hit_rect(z.key)))
            .collect();
        assert_eq!(rects.len(), 8, "{label}: must cover all 8 hot zones");

        for &(key, r) in &rects {
            assert!(
                r.x >= 0.0 && r.y >= 0.0 && r.right() <= geo.screen_w + 0.01 && r.bottom() <= geo.screen_h + 0.01,
                "{label}: zone {key} rect {r:?} overflows screen ({}x{})",
                geo.screen_w,
                geo.screen_h
            );
            if matches!(key, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
                assert!(
                    r.w >= 42.0 && r.h >= 42.0,
                    "{label}: corner {key} hit box {r:?} below minimum clickable floor 42x42"
                );
            } else if matches!(key, "topEdge" | "bottomEdge") {
                assert!(
                    r.h >= 30.0 && r.w >= 60.0,
                    "{label}: horizontal edge {key} hit box {r:?} below minimum clickable floor"
                );
            } else {
                assert!(
                    r.w >= 34.0 && r.h >= 56.0,
                    "{label}: vertical edge {key} hit box {r:?} below minimum clickable floor"
                );
            }
        }

        for i in 0..rects.len() {
            for j in (i + 1)..rects.len() {
                let (ka, ra) = rects[i];
                let (kb, rb) = rects[j];
                assert!(
                    !ra.intersects(rb),
                    "{label}: zone {ka} ({ra:?}) overlaps zone {kb} ({rb:?})"
                );
            }
        }

        // 中央 HUD 留白区域与上下/左右边缘热区严格分离
        let left_r = geo.zone_hit_rect("leftEdge");
        let right_r = geo.zone_hit_rect("rightEdge");
        let top_r = geo.zone_hit_rect("topEdge");
        let bottom_r = geo.zone_hit_rect("bottomEdge");
        assert!(
            left_r.right() + geo.hud_max_w <= right_r.x + 0.01,
            "{label}: center HUD width {} collides with left/right edge hit bands",
            geo.hud_max_w
        );
        assert!(
            top_r.bottom() + geo.hud_max_h <= bottom_r.y + 0.01,
            "{label}: center HUD height {} collides with top/bottom edge hit bands",
            geo.hud_max_h
        );
    }

    #[test]
    fn true_aspect_ratio_distinguishes_standard_ultrawide_and_portrait_monitors() {
        // 1. 16:9 标准 QHD
        let g16_9 = compute_monitor_stage_geometry(2560, 1440, 560.0, 326.0);
        assert!(!g16_9.is_portrait);
        assert!((g16_9.aspect - 16.0 / 9.0).abs() < 0.01);
        assert!(g16_9.screen_w >= 460.0 && g16_9.screen_w <= 560.0);
        assert!(g16_9.screen_h >= 250.0 && g16_9.screen_h <= 330.0);
        assert_all_eight_zones_valid_and_disjoint(&g16_9, "16:9");

        // 2. 16:10 笔记本高分屏
        let g16_10 = compute_monitor_stage_geometry(2560, 1600, 560.0, 326.0);
        assert!(!g16_10.is_portrait);
        assert!((g16_10.aspect - 1.6).abs() < 0.01);
        assert!(
            g16_10.screen_h > g16_9.screen_h || g16_10.screen_w < g16_9.screen_w,
            "16:10 must visibly differ in proportion from 16:9"
        );
        assert_all_eight_zones_valid_and_disjoint(&g16_10, "16:10");

        // 3. 21:9 带鱼屏（肉眼显著修长，钳制在 <= 2.35）
        let g21_9 = compute_monitor_stage_geometry(3440, 1440, 560.0, 326.0);
        assert!(!g21_9.is_portrait);
        assert!((g21_9.aspect - 2.35).abs() < 0.001);
        assert!(g21_9.screen_h < g16_9.screen_h - 40.0, "21:9 ultrawide should be noticeably sleeker");
        assert_all_eight_zones_valid_and_disjoint(&g21_9, "21:9");

        // 4. 4:3 传统屏（钳制在 >= 1.25）
        let g4_3 = compute_monitor_stage_geometry(1600, 1200, 560.0, 326.0);
        assert!(!g4_3.is_portrait);
        assert!((g4_3.aspect - 4.0 / 3.0).abs() < 0.01);
        assert!(g4_3.screen_w < g16_10.screen_w - 40.0);
        assert_all_eight_zones_valid_and_disjoint(&g4_3, "4:3");

        // 5. 9:16 竖屏副屏（自动收窄拉高，钳制在 [0.55, 0.85]）
        let g9_16 = compute_monitor_stage_geometry(1080, 1920, 560.0, 378.0);
        assert!(g9_16.is_portrait);
        assert!(g9_16.aspect >= 0.55 && g9_16.aspect <= 0.85);
        assert!(g9_16.screen_h > g9_16.screen_w);
        assert_all_eight_zones_valid_and_disjoint(&g9_16, "9:16 portrait");

        // 6. 极窄竖屏与极端 32:9 超宽屏安全钳制 + 零重叠
        let g_extreme_tall = compute_monitor_stage_geometry(720, 2400, 410.0, 340.0);
        assert!((g_extreme_tall.aspect - 0.55).abs() < 0.001);
        assert_all_eight_zones_valid_and_disjoint(&g_extreme_tall, "extreme tall");

        let g_extreme_wide = compute_monitor_stage_geometry(5120, 1440, 410.0, 270.0);
        assert!((g_extreme_wide.aspect - 2.35).abs() < 0.001);
        assert_all_eight_zones_valid_and_disjoint(&g_extreme_wide, "32:9 narrow container");

        // 7. 无探测 (0, 0) 默认回退 16:10 (2560×1600)
        let g_fallback = compute_monitor_stage_geometry(0, 0, 560.0, 326.0);
        assert_eq!(g_fallback.screen_w, g16_10.screen_w);
        assert_eq!(g_fallback.screen_h, g16_10.screen_h);
        assert_all_eight_zones_valid_and_disjoint(&g_fallback, "fallback 16:10");
    }

    #[test]
    fn stage_and_trigger_lucide_icons_all_exist_in_embedded_assets() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        for z in HOT_ZONES {
            let icon = zone_direction_icon(z.key);
            let path = t3k_icon_path(icon);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "zone '{}' direction icon '{}' missing from Tools3000Assets",
                z.key,
                icon
            );
        }
        for trig in HOT_TRIGGERS {
            let path = t3k_icon_path(trig.icon);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "trigger '{}' icon '{}' missing from Tools3000Assets",
                trig.key,
                trig.icon
            );
        }
        for extra in ["unlink", "layers", "monitor", "arrow-left", "arrow-right"] {
            let path = t3k_icon_path(extra);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "stage icon '{}' missing from Tools3000Assets",
                extra
            );
        }
    }

    #[test]
    fn compact_action_chip_formats_all_action_modes_cleanly() {
        let domains = std::collections::HashMap::new();
        let hk = ParsedHotCornerAction {
            kind: HotCornerActionKind::Hotkey,
            hotkey: "VolumeUp".into(),
            ..ParsedHotCornerAction::none()
        };
        assert_eq!(format_zone_compact_action_chip(&domains, &hk), "VolumeUp");

        let run = ParsedHotCornerAction {
            kind: HotCornerActionKind::Run,
            program_path: r"C:\Windows\System32\notepad.exe".into(),
            ..ParsedHotCornerAction::none()
        };
        assert_eq!(format_zone_compact_action_chip(&domains, &run), "notepad.exe");

        let sh = ParsedHotCornerAction {
            kind: HotCornerActionKind::Shell,
            shell_cmd: "wt.exe -w 0".into(),
            ..ParsedHotCornerAction::none()
        };
        assert_eq!(format_zone_compact_action_chip(&domains, &sh), "wt.exe -w 0");
    }
}
