// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners_stage.rs — 现代 Studio Glass 空间显示器 8 热区舞台
//
// 设计目标（macOS Hot Corners + Studio Display + Raycast 融合美学）：
//   1. 悬浮星光钛银 / 深空石墨极窄双层玻璃机身：告别厚黑框与 T 字灰杠，采用柔光弥散
//      接地投影与极光氛围桌面壁纸（轻透微窗剪影 + 居中磨砂 Dock 轮廓），释放 75%+ 留白；
//   2. 屏内纯粹几何表达（零角内截断文字）：4 角 = 贴角精密光学 L 形折角 + 内弧光晕
//      + 极小计数微圆标；4 边 = 统一居中纤细贴边胶囊光轨（隐形大点击热区，零重叠）；
//   3. 屏外 macOS 式对称呼出标注胶囊（宽屏自动展开）：利用左右上下留白完整呈现已配置
//      热区的触发图标与完整动作名，彻底消灭「区域...」省略号截断，未配置项极简静默；
//   4. 屏内中央轻盈微晶焦点胶囊 + 底部唯一分辨率铭牌（消灭 3 处信息重复），全量兼容
//      横屏/带鱼屏/竖屏、窄窗自适应、深浅主题、6 大动态主题色与阿拉伯语 RTL。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::{linear_color_stop, linear_gradient, point, BoxShadow, Entity, Hsla};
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
    let safe_max_h = container_max_h.max(176.0);

    let mut w = safe_max_w;
    let mut h = w / aspect;
    if h > safe_max_h {
        h = safe_max_h;
        w = h * aspect;
    }

    // 保障在极限小容器下仍保有最小可交互舞台尺寸
    let screen_w = w.round().max(if is_portrait { 188.0 } else { 268.0 });
    let screen_h = h.round().max(if is_portrait { 248.0 } else { 182.0 });

    // 极纤细阳极氧化金属外框厚度（2px 铝边 + 1.5px 玻璃内收边）
    let bezel_px = 2.5;
    let inset = if is_portrait { 5.0 } else { 6.0 };

    // 最小可点击热区与角-边安全呼吸间隙不变量
    const MIN_CORNER_HIT: f32 = 42.0;
    const MIN_EDGE_SPAN_X: f32 = 60.0;
    const MIN_EDGE_SPAN_Y: f32 = 56.0;
    const MIN_GAP: f32 = 6.0;

    // 4 角点击命中盒：保留宽裕易点面积，视觉折角线条则收敛为精密 42%~58% 光学短臂
    let target_hit_w = if is_portrait {
        (screen_w * 0.23).clamp(MIN_CORNER_HIT, 54.0)
    } else {
        (screen_w * 0.145).clamp(46.0, 64.0)
    };
    let target_hit_h = if is_portrait {
        (screen_h * 0.175).clamp(44.0, 58.0)
    } else {
        (screen_h * 0.215).clamp(42.0, 58.0)
    };

    let max_corner_w = ((screen_w - 2.0 * inset - MIN_EDGE_SPAN_X - 2.0 * MIN_GAP) * 0.5)
        .max(MIN_CORNER_HIT);
    let max_corner_h = ((screen_h - 2.0 * inset - MIN_EDGE_SPAN_Y - 2.0 * MIN_GAP) * 0.5)
        .max(MIN_CORNER_HIT);

    let corner_hit_w = target_hit_w.min(max_corner_w).round();
    let corner_hit_h = target_hit_h.min(max_corner_h).round();
    // 精密 L 形折角视觉臂长（优雅克制，绝不显得笨重）
    let corner_arm_w = (corner_hit_w * 0.68).clamp(24.0, 38.0).round();
    let corner_arm_h = (corner_hit_h * 0.68).clamp(24.0, 36.0).round();

    let gap_x = if is_portrait {
        (screen_w * 0.032).clamp(MIN_GAP, 10.0).round()
    } else {
        (screen_w * 0.032).clamp(8.0, 14.0).round()
    };
    let gap_y = if is_portrait {
        (screen_h * 0.034).clamp(8.0, 14.0).round()
    } else {
        (screen_h * 0.036).clamp(7.0, 12.0).round()
    };

    // 上下边缘热区：水平居中夹在左右两角之间，命中高度 >= 30px 极易点中
    let tb_x = inset + corner_hit_w + gap_x;
    let tb_w = (screen_w - 2.0 * tb_x).max(MIN_EDGE_SPAN_X).round();
    let tb_x_centered = ((screen_w - tb_w) * 0.5).round();
    let top_bottom_edge_hit_h = if screen_h < 210.0 { 30.0 } else { 32.0 };

    // 左右边缘热区：垂直居中夹在上下两角之间，命中宽度 >= 34px 极易点中
    let lr_y = inset + corner_hit_h + gap_y;
    let lr_h = (screen_h - 2.0 * lr_y).max(MIN_EDGE_SPAN_Y).round();
    let lr_y_centered = ((screen_h - lr_h) * 0.5).round();
    let left_right_edge_hit_w = if is_portrait { 34.0 } else { 36.0 };

    // 屏内中央轻盈焦点胶囊安全留白包围盒（绝不侵入左右/上下边缘命中热区）
    let hud_side_pad = if is_portrait { 6.0 } else { 12.0 };
    let hud_vert_pad = if screen_h < 220.0 { 6.0 } else { 10.0 };
    let hud_max_w = (screen_w - 2.0 * (inset + left_right_edge_hit_w + hud_side_pad))
        .clamp(102.0, 260.0)
        .round();
    let hud_max_h = (screen_h - 2.0 * (inset + top_bottom_edge_hit_h + hud_vert_pad))
        .clamp(72.0, 132.0)
        .round();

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
    }
}

/// 精简动作短文本（用于屏外呼出胶囊与屏中焦点胶囊，去除冗余类型前缀避免拥挤截断）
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
            first.chars().take(18).collect()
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

/// 单个热区的渲染快照（屏内几何热区与屏外呼出胶囊共享同一事实源）
struct ZoneVisualState {
    title: String,
    is_selected: bool,
    is_hovered: bool,
    is_shared_blocked: bool,
    binding_count: usize,
    first_trigger_icon: Option<&'static str>,
    compact_first_action: Option<String>,
    tooltip_text: SharedString,
}

impl ZoneVisualState {
    fn configured(&self) -> bool {
        self.binding_count > 0
    }

    fn emphasized(&self) -> bool {
        self.is_selected || self.is_hovered
    }
}

/// 统一计算热区光学视觉色板（全量响应深浅色 + 6 大动态主题强调色 + 选中/悬停/已配置/拼缝避让态）
struct ZoneTone {
    stroke: Hsla,
    glow: Hsla,
    pad_bg: Hsla,
    badge_bg: Hsla,
    connector: Hsla,
    callout_bg: Hsla,
    callout_border: Hsla,
    callout_title: Hsla,
    callout_sub: Hsla,
}

fn resolve_zone_tone(st: &ZoneVisualState, pal: GpuiPalette) -> ZoneTone {
    let configured = st.configured();
    let success_hex = if pal.dark { 0x34D399 } else { 0x10B981 };

    if st.is_selected {
        return ZoneTone {
            stroke: pal.accent,
            glow: hex_alpha(pal.accent_hex, if pal.dark { 0x52 } else { 0x38 }),
            pad_bg: hex_alpha(pal.accent_hex, if pal.dark { 0x26 } else { 0x1A }),
            badge_bg: pal.accent,
            connector: hex_alpha(pal.accent_hex, if pal.dark { 0xAA } else { 0x88 }),
            callout_bg: pal.accent_soft,
            callout_border: pal.accent_border,
            callout_title: pal.accent_text,
            callout_sub: pal.accent_text,
        };
    }

    if st.is_shared_blocked {
        let warn_alpha = if st.is_hovered { 0x88 } else { 0x40 };
        return ZoneTone {
            stroke: if st.is_hovered {
                pal.warning
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.20)
            } else {
                hex_alpha(0x18181B, 0x20)
            },
            glow: hsla(0.0, 0.0, 0.0, 0.0),
            pad_bg: if st.is_hovered {
                hex_alpha(0xF59E0B, if pal.dark { 0x1E } else { 0x14 })
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            },
            badge_bg: pal.warning,
            connector: hex_alpha(0xF59E0B, warn_alpha),
            callout_bg: if st.is_hovered {
                hex_alpha(0xF59E0B, if pal.dark { 0x1C } else { 0x12 })
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            },
            callout_border: if st.is_hovered {
                hex_alpha(0xF59E0B, 0x58)
            } else {
                hsla(0.0, 0.0, 0.0, 0.0)
            },
            callout_title: if st.is_hovered { pal.warning } else { pal.text_muted },
            callout_sub: pal.warning,
        };
    }

    if configured {
        return ZoneTone {
            stroke: if st.is_hovered { pal.accent } else { pal.success },
            glow: if st.is_hovered {
                hex_alpha(pal.accent_hex, if pal.dark { 0x42 } else { 0x2C })
            } else {
                hex_alpha(success_hex, if pal.dark { 0x36 } else { 0x24 })
            },
            pad_bg: if st.is_hovered {
                hex_alpha(pal.accent_hex, if pal.dark { 0x20 } else { 0x14 })
            } else {
                hex_alpha(success_hex, if pal.dark { 0x1A } else { 0x12 })
            },
            badge_bg: if st.is_hovered { pal.accent } else { pal.success },
            connector: if st.is_hovered {
                hex_alpha(pal.accent_hex, if pal.dark { 0x99 } else { 0x7A })
            } else {
                hex_alpha(success_hex, if pal.dark { 0x76 } else { 0x66 })
            },
            callout_bg: if st.is_hovered {
                pal.accent_soft
            } else if pal.dark {
                hex_alpha(0x1E2536, 0xCC)
            } else {
                hex_alpha(0xFFFFFF, 0xEC)
            },
            callout_border: if st.is_hovered {
                pal.accent_border
            } else if pal.dark {
                hex_alpha(success_hex, 0x48)
            } else {
                hex_alpha(success_hex, 0x46)
            },
            callout_title: if st.is_hovered { pal.accent_text } else { pal.text_primary },
            callout_sub: if st.is_hovered { pal.accent_text } else { pal.text_secondary },
        };
    }

    if st.is_hovered {
        return ZoneTone {
            stroke: pal.accent,
            glow: hex_alpha(pal.accent_hex, if pal.dark { 0x34 } else { 0x22 }),
            pad_bg: hex_alpha(pal.accent_hex, if pal.dark { 0x18 } else { 0x10 }),
            badge_bg: pal.accent,
            connector: hex_alpha(pal.accent_hex, if pal.dark { 0x77 } else { 0x5E }),
            callout_bg: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.06)
            } else {
                hex_alpha(0xFFFFFF, 0xCC)
            },
            callout_border: pal.accent_border,
            callout_title: pal.accent_text,
            callout_sub: pal.text_muted,
        };
    }

    ZoneTone {
        stroke: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.22)
        } else {
            hex_alpha(0x334155, 0x28)
        },
        glow: hsla(0.0, 0.0, 0.0, 0.0),
        pad_bg: hsla(0.0, 0.0, 0.0, 0.0),
        badge_bg: pal.border_strong,
        connector: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.08)
        } else {
            hex_alpha(0x334155, 0x14)
        },
        callout_bg: hsla(0.0, 0.0, 0.0, 0.0),
        callout_border: hsla(0.0, 0.0, 0.0, 0.0),
        callout_title: pal.text_muted,
        callout_sub: pal.text_muted,
    }
}

/// 桌面极光氛围壁纸底层渐变（浅色晨雾星河 / 深色午夜极光）
fn wallpaper_base_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (a, b) = if pal.dark {
        (calibrated_rgb(0x0D1426), calibrated_rgb(0x18233C))
    } else {
        (calibrated_rgb(0xEBF1FC), calibrated_rgb(0xDFEAFA))
    };
    linear_gradient(135.0, linear_color_stop(a, 0.0), linear_color_stop(b, 1.0))
}

/// 桌面极光第一柔光层（左上方主题宝石色微光漫射）
fn wallpaper_aurora_primary(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = hex_alpha(pal.accent_hex, if pal.dark { 0x36 } else { 0x26 });
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(140.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.62))
}

/// 桌面极光第二柔光层（右下方柔和暖霞/青雾层次）
fn wallpaper_aurora_secondary(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = if pal.dark {
        hex_alpha(0x38BDF8, 0x24)
    } else {
        hex_alpha(0x818CF8, 0x1C)
    };
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(320.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.58))
}

/// 阳极氧化星光钛银 / 深空石墨极窄外框渐变（告别廉价粗黑铁框）
fn studio_bezel_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (top, bot) = if pal.dark {
        (calibrated_rgb(0x3D465A), calibrated_rgb(0x232938))
    } else {
        (calibrated_rgb(0xE7ECF5), calibrated_rgb(0xC9D3E3))
    };
    linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0))
}

/// 悬浮显示器柔和多层空气投影 + 金属顶部 1px 高光反射
fn studio_display_shadows(pal: GpuiPalette) -> Vec<BoxShadow> {
    if pal.dark {
        vec![
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.56),
                offset: point(px(0.0), px(14.0)),
                blur_radius: px(32.0),
                spread_radius: px(-6.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, 0.30),
                offset: point(px(0.0), px(3.0)),
                blur_radius: px(8.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 1.0, 0.16),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
        ]
    } else {
        vec![
            BoxShadow {
                color: hex_alpha(0x0F172A, 0x1F),
                offset: point(px(0.0), px(14.0)),
                blur_radius: px(30.0),
                spread_radius: px(-8.0),
                inset: false,
            },
            BoxShadow {
                color: hex_alpha(0x0F172A, 0x0E),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(6.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 1.0, 0.90),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
        ]
    }
}

/// 轻盈浮空胶囊阴影（用于屏外选中/已配置标注胶囊与屏中微晶状态条）
fn subtle_pill_shadows(dark: bool) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: hsla(0.0, 0.0, 0.0, if dark { 0.32 } else { 0.07 }),
        offset: point(px(0.0), px(2.0)),
        blur_radius: px(8.0),
        spread_radius: px(-2.0),
        inset: false,
    }]
}

impl SettingsAppView {
    /// 渲染「触发角与贴边」现代 Studio Glass 空间显示器 8 热区可视化舞台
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
        // 宽屏为屏外 macOS 式对称标注胶囊留出充裕呼吸感；窄屏收敛为单屏居中舞台
        let show_outer_callouts = !is_narrow;
        let max_w = if is_narrow {
            390.0
        } else if is_portrait_ref {
            218.0
        } else {
            396.0
        };
        let max_h = if is_portrait_ref {
            if is_narrow { 310.0 } else { 290.0 }
        } else if is_narrow {
            246.0
        } else {
            248.0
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

        // 构造单个热区的状态快照与 Tooltip（屏内热区与屏外呼出胶囊共享）
        let build_zone_state = |zkey: &'static str| -> ZoneVisualState {
            let zspec = find_zone_spec(zkey);
            let title = i18n::t_or_str("", zspec.label_zh, zspec.label_en);
            let is_selected = sel_zone == zkey;
            let is_hovered = hovered_zone == Some(zkey);
            let is_shared_blocked = shared_mask.is_blocked(zkey);
            let (binding_count, first_opt) = summarize_zone_bindings(&domains_snap, sel_scope, zkey);
            let first_trigger_icon = first_opt.as_ref().map(|(t, _)| t.icon);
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
                first_trigger_icon,
                compact_first_action,
                tooltip_text,
            }
        };

        // 统一点击选中 + 悬停联动绑定器（100% 保留既有状态联动与 5 表单实体水合契约）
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

        // ── 1. 屏内 4 个角落：纯几何精密光学 L 形折角 + 内弧光晕 + 极小徽章（零截断文字） ──
        let render_corner = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = matches!(zkey, "topLeft" | "topRight");
            let is_left = matches!(zkey, "topLeft" | "bottomLeft");

            let arm_thick = if st.is_selected {
                4.5
            } else if st.is_hovered {
                4.0
            } else if st.configured() {
                3.5
            } else {
                2.5
            };
            let glow_thick = arm_thick + 4.0;
            let show_glow =
                st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);
            let show_pad = st.is_selected || st.is_hovered || st.configured();

            let mut container = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .when(show_pad, |el| el.bg(tone.pad_bg))
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.48));

            // 外角紧贴屏幕内圆弧，内角柔和收束为大扇形微光
            container = match zkey {
                "topLeft" => container
                    .rounded_tl(px(7.0))
                    .rounded_tr(px(5.0))
                    .rounded_bl(px(5.0))
                    .rounded_br(px(22.0)),
                "topRight" => container
                    .rounded_tr(px(7.0))
                    .rounded_tl(px(5.0))
                    .rounded_br(px(5.0))
                    .rounded_bl(px(22.0)),
                "bottomLeft" => container
                    .rounded_bl(px(7.0))
                    .rounded_tl(px(5.0))
                    .rounded_br(px(5.0))
                    .rounded_tr(px(22.0)),
                _ => container
                    .rounded_br(px(7.0))
                    .rounded_tr(px(5.0))
                    .rounded_bl(px(5.0))
                    .rounded_tl(px(22.0)),
            };

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            // 折角柔光光晕背衬
            if show_glow {
                let mut h_glow = div()
                    .absolute()
                    .w(px(geo.corner_arm_w + 3.0))
                    .h(px(glow_thick))
                    .rounded(px(99.0))
                    .bg(tone.glow);
                let mut v_glow = div()
                    .absolute()
                    .w(px(glow_thick))
                    .h(px(geo.corner_arm_h + 3.0))
                    .rounded(px(99.0))
                    .bg(tone.glow);
                h_glow = if is_top { h_glow.top_0() } else { h_glow.bottom_0() };
                h_glow = if is_left { h_glow.left_0() } else { h_glow.right_0() };
                v_glow = if is_top { v_glow.top_0() } else { v_glow.bottom_0() };
                v_glow = if is_left { v_glow.left_0() } else { v_glow.right_0() };
                container = container.child(h_glow).child(v_glow);
            }

            // 精密 L 形双边实心光学折角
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

            // 角内侧仅保留极精致小圆点/计数微标（彻底拒绝截断文字）
            if st.is_shared_blocked || st.configured() {
                let mut marker_wrap = div().absolute();
                marker_wrap = if is_top {
                    marker_wrap.top(px(10.0))
                } else {
                    marker_wrap.bottom(px(10.0))
                };
                marker_wrap = if is_left {
                    marker_wrap.left(px(10.0))
                } else {
                    marker_wrap.right(px(10.0))
                };

                let marker = if st.is_shared_blocked {
                    div()
                        .size(px(18.0))
                        .rounded(px(99.0))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x30 } else { 0x22 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_svg("unlink", 11.0).text_color(pal.warning))
                        .into_any_element()
                } else {
                    div()
                        .h(px(17.0))
                        .min_w(px(17.0))
                        .px(px(4.5))
                        .rounded(px(99.0))
                        .bg(tone.badge_bg)
                        .shadow(subtle_pill_shadows(pal.dark))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(gpui_kit::white())
                        .child(st.binding_count.to_string())
                        .into_any_element()
                };
                container = container.child(marker_wrap.child(marker));
            }

            container
        };

        // ── 2. 屏内 4 条边缘：统一纤细居中光学光轨（彻底消除灰字与突兀箭头） ──
        let render_h_edge = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = zkey == "topEdge";
            let rail_w = (rect.w * 0.72).clamp(46.0, 172.0).round();
            let rail_h = if st.is_selected {
                5.0
            } else if st.is_hovered || st.configured() {
                4.0
            } else {
                3.0
            };
            let show_glow =
                st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);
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
                .gap(px(4.0))
                .when(is_top, |d| {
                    d.justify_start()
                        .rounded_tl(px(4.0))
                        .rounded_tr(px(4.0))
                        .rounded_bl(px(14.0))
                        .rounded_br(px(14.0))
                })
                .when(!is_top, |d| {
                    d.justify_end()
                        .rounded_bl(px(4.0))
                        .rounded_br(px(4.0))
                        .rounded_tl(px(14.0))
                        .rounded_tr(px(14.0))
                })
                .when(show_pad, |d| d.bg(tone.pad_bg))
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.48));

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            let rail = div()
                .relative()
                .w(px(rail_w))
                .h(px(6.0))
                .flex()
                .items_center()
                .justify_center()
                .when(show_glow, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(-3.0))
                            .right(px(-3.0))
                            .top(px(-1.5))
                            .bottom(px(-1.5))
                            .rounded(px(99.0))
                            .bg(tone.glow),
                    )
                })
                .child(div().w_full().h(px(rail_h)).rounded(px(99.0)).bg(tone.stroke));

            let badge = if st.is_shared_blocked {
                Some(
                    div()
                        .size(px(16.0))
                        .rounded(px(99.0))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x30 } else { 0x22 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_svg("unlink", 10.5).text_color(pal.warning))
                        .into_any_element(),
                )
            } else if st.configured() {
                Some(
                    div()
                        .h(px(16.0))
                        .min_w(px(16.0))
                        .px(px(4.5))
                        .rounded(px(99.0))
                        .bg(tone.badge_bg)
                        .shadow(subtle_pill_shadows(pal.dark))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(gpui_kit::white())
                        .child(st.binding_count.to_string())
                        .into_any_element(),
                )
            } else {
                None
            };

            if is_top {
                container.child(rail).when_some(badge, |c, b| c.child(b))
            } else {
                container.when_some(badge, |c, b| c.child(b)).child(rail)
            }
        };

        let render_v_edge = |zkey: &'static str, cx: &mut Context<Self>| {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_left = zkey == "leftEdge";
            let rail_h = (rect.h * 0.72).clamp(40.0, 128.0).round();
            let rail_w = if st.is_selected {
                5.0
            } else if st.is_hovered || st.configured() {
                4.0
            } else {
                3.0
            };
            let show_glow =
                st.is_selected || st.is_hovered || (st.configured() && !st.is_shared_blocked);
            let show_pad = st.is_selected || st.is_hovered;

            // 严格物理水平排布（免疫 RTL 镜像颠倒左右贴边光轨）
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
                .gap(px(5.0))
                .when(is_left, |d| {
                    d.justify_start()
                        .rounded_tl(px(4.0))
                        .rounded_bl(px(4.0))
                        .rounded_tr(px(14.0))
                        .rounded_br(px(14.0))
                })
                .when(!is_left, |d| {
                    d.justify_end()
                        .rounded_tr(px(4.0))
                        .rounded_br(px(4.0))
                        .rounded_tl(px(14.0))
                        .rounded_bl(px(14.0))
                })
                .when(show_pad, |d| d.bg(tone.pad_bg))
                .when(st.is_shared_blocked && !st.is_selected, |el| el.opacity(0.48));

            let tip = st.tooltip_text.clone();
            container = attach_zone_interactions(container, zkey, tip, cx);

            let rail = div()
                .relative()
                .w(px(6.0))
                .h(px(rail_h))
                .flex()
                .items_center()
                .justify_center()
                .when(show_glow, |el| {
                    el.child(
                        div()
                            .absolute()
                            .left(px(-1.5))
                            .right(px(-1.5))
                            .top(px(-3.0))
                            .bottom(px(-3.0))
                            .rounded(px(99.0))
                            .bg(tone.glow),
                    )
                })
                .child(div().w(px(rail_w)).h_full().rounded(px(99.0)).bg(tone.stroke));

            let badge = if st.is_shared_blocked {
                Some(
                    div()
                        .size(px(16.0))
                        .rounded(px(99.0))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x30 } else { 0x22 }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_svg("unlink", 10.5).text_color(pal.warning))
                        .into_any_element(),
                )
            } else if st.configured() {
                Some(
                    div()
                        .h(px(16.0))
                        .min_w(px(16.0))
                        .px(px(4.5))
                        .rounded(px(99.0))
                        .bg(tone.badge_bg)
                        .shadow(subtle_pill_shadows(pal.dark))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(gpui_kit::white())
                        .child(st.binding_count.to_string())
                        .into_any_element(),
                )
            } else {
                None
            };

            if is_left {
                container.child(rail).when_some(badge, |c, b| c.child(b))
            } else {
                container.when_some(badge, |c, b| c.child(b)).child(rail)
            }
        };

        // ── 3. 屏外 macOS 式对称呼出标注胶囊（完整显示动作名，零截断，双向悬停/点击联动） ──
        let render_outer_callout = |zkey: &'static str,
                                    side: CalloutSide,
                                    cx: &mut Context<Self>|
         -> Div {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_tone(&st, pal);
            let active_surface = st.is_selected || st.is_hovered || st.configured();

            let dot_color = if st.is_selected {
                pal.accent
            } else if st.is_shared_blocked {
                pal.warning
            } else if st.configured() {
                if st.is_hovered { pal.accent } else { pal.success }
            } else if st.is_hovered {
                pal.accent
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.20)
            } else {
                hex_alpha(0x334155, 0x26)
            };

            let status_dot = if st.is_shared_blocked {
                lucide_svg("unlink", 11.5)
                    .text_color(pal.warning)
                    .into_any_element()
            } else {
                div()
                    .size(px(7.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(if st.configured() || st.emphasized() { 7.0 } else { 5.5 }))
                            .rounded(px(99.0))
                            .bg(dot_color),
                    )
                    .into_any_element()
            };

            let is_horizontal_edge = matches!(side, CalloutSide::Top | CalloutSide::Bottom);

            let pill_content = if st.configured() {
                let action_text = st.compact_first_action.clone().unwrap_or_default();
                let extra = st.binding_count.saturating_sub(1);
                if is_horizontal_edge {
                    h_dir()
                        .min_w_0()
                        .items_center()
                        .gap(px(5.0))
                        .child(status_dot)
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(st.title.clone()),
                        )
                        .when_some(st.first_trigger_icon, |r, ic| {
                            r.child(lucide_svg(ic, 11.0).text_color(tone.callout_sub))
                        })
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(tone.callout_title)
                                .child(action_text),
                        )
                        .when(extra > 0, |r| {
                            r.child(
                                div()
                                    .px(px(4.5))
                                    .h(px(15.0))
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
                                    .child(format!("+{extra}")),
                            )
                        })
                        .into_any_element()
                } else {
                    v_flex()
                        .min_w_0()
                        .gap(px(2.0))
                        .when(matches!(side, CalloutSide::Left), |c| c.items_end())
                        .when(matches!(side, CalloutSide::Right), |c| c.items_start())
                        .child(
                            h_dir()
                                .min_w_0()
                                .items_center()
                                .gap(px(5.0))
                                .child(status_dot)
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if st.is_selected {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(st.title.clone()),
                                )
                                .when(extra > 0, |r| {
                                    r.child(
                                        div()
                                            .px(px(4.5))
                                            .h(px(15.0))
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
                                            .child(format!("+{extra}")),
                                    )
                                }),
                        )
                        .child(
                            h_dir()
                                .min_w_0()
                                .max_w(px(158.0))
                                .items_center()
                                .gap(px(4.0))
                                .when_some(st.first_trigger_icon, |r, ic| {
                                    r.child(lucide_svg(ic, 11.0).text_color(tone.callout_sub))
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(tone.callout_title)
                                        .child(action_text),
                                ),
                        )
                        .into_any_element()
                }
            } else {
                // 未配置热区保持极致轻盈低噪：仅柔和显示方位名与极小圆点
                h_dir()
                    .min_w_0()
                    .items_center()
                    .gap(px(5.0))
                    .child(status_dot)
                    .child(
                        div()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if st.emphasized() {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(tone.callout_title)
                            .child(st.title.clone()),
                    )
                    .into_any_element()
            };

            let mut pill = div()
                .id(SharedString::from(format!("hc-callout-{zkey}")))
                .px(px(9.0))
                .py(px(if st.configured() && !is_horizontal_edge {
                    5.5
                } else {
                    4.0
                }))
                .rounded(px(9.0))
                .bg(tone.callout_bg)
                .border_1()
                .border_color(tone.callout_border)
                .when(active_surface, |d| d.shadow(subtle_pill_shadows(pal.dark)))
                .when(!active_surface, |d| d.opacity(0.64))
                .child(pill_content);

            let tip = st.tooltip_text.clone();
            pill = attach_zone_interactions(pill, zkey, tip, cx);

            let h_connector = div()
                .w(px(14.0))
                .h(px(1.5))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(tone.connector);
            let v_connector = div()
                .w(px(1.5))
                .h(px(10.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(tone.connector);

            match side {
                CalloutSide::Left => h_flex()
                    .w_full()
                    .items_center()
                    .justify_end()
                    .gap(px(2.0))
                    .child(pill)
                    .child(h_connector),
                CalloutSide::Right => h_flex()
                    .w_full()
                    .items_center()
                    .justify_start()
                    .gap(px(2.0))
                    .child(h_connector)
                    .child(pill),
                CalloutSide::Top => v_flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(pill)
                    .child(v_connector),
                CalloutSide::Bottom => v_flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(v_connector)
                    .child(pill),
            }
        };

        // ── 4. 屏内中央极轻盈微晶焦点胶囊（释放 75%+ 极光桌面呼吸感，绝不重复分辨率） ──
        let hud_zone_key = hovered_zone.unwrap_or(sel_zone);
        let hud_is_preview = hovered_zone.is_some_and(|h| h != sel_zone);
        let hud_zone_spec = find_zone_spec(hud_zone_key);
        let hud_zone_title = i18n::t_or_str("", hud_zone_spec.label_zh, hud_zone_spec.label_en);
        let hud_bindings = collect_zone_bindings(&domains_snap, sel_scope, hud_zone_key);
        let hud_shared_blocked = shared_mask.is_blocked(hud_zone_key);
        let center_hud = render_center_glass_pill(
            &domains_snap,
            &geo,
            hud_zone_key,
            &hud_zone_title,
            sel_trig,
            hud_is_preview,
            hud_shared_blocked,
            hc_disabled || mon_is_disabled,
            &hud_bindings,
            pal,
        );

        // ── 5. 屏内桌面画布（双层极光壁纸 + 轻透微窗剪影 + 居中磨砂 Dock + 焦点胶囊 + 8 几何热区） ──
        let show_desktop_ambience = geo.screen_h >= 200.0 && geo.screen_w >= 230.0;
        let show_dock_pill = geo.screen_h >= 196.0;

        let screen_interior = div()
            .relative()
            .w(px(geo.screen_w))
            .h(px(geo.screen_h))
            .rounded(px(9.5))
            .overflow_hidden()
            .bg(wallpaper_base_gradient(pal))
            // 极光双层氛围柔雾
            .child(div().absolute().inset_0().bg(wallpaper_aurora_primary(pal)))
            .child(div().absolute().inset_0().bg(wallpaper_aurora_secondary(pal)))
            // 极淡抽象磨砂桌面窗口剪影（轻盈桌面氛围，绝不抢热区焦点）
            .when(show_desktop_ambience, |el| {
                let win_w = (geo.screen_w * 0.42).clamp(96.0, 164.0).round();
                let win_h = (geo.screen_h * 0.36).clamp(64.0, 96.0).round();
                let win_bg = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.045)
                } else {
                    hsla(0.0, 0.0, 1.0, 0.44)
                };
                let win_border = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.07)
                } else {
                    hsla(0.0, 0.0, 1.0, 0.72)
                };
                let dot_idle = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.16)
                } else {
                    hex_alpha(0x64748B, 0x38)
                };
                el.child(
                    div()
                        .absolute()
                        .left(px((geo.screen_w * 0.15).round()))
                        .top(px((geo.screen_h * 0.21).round()))
                        .w(px(win_w))
                        .h(px(win_h))
                        .rounded(px(8.0))
                        .bg(win_bg)
                        .border_1()
                        .border_color(win_border)
                        .p(px(6.0))
                        .child(
                            h_flex()
                                .gap(px(3.5))
                                .child(div().size(px(3.5)).rounded(px(99.0)).bg(dot_idle))
                                .child(div().size(px(3.5)).rounded(px(99.0)).bg(dot_idle))
                                .child(div().size(px(3.5)).rounded(px(99.0)).bg(dot_idle)),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .right(px((geo.screen_w * 0.14).round()))
                        .bottom(px((geo.screen_h * 0.23).round()))
                        .w(px((win_w * 0.76).round()))
                        .h(px((win_h * 0.72).round()))
                        .rounded(px(7.0))
                        .bg(if pal.dark {
                            hsla(0.0, 0.0, 1.0, 0.03)
                        } else {
                            hsla(0.0, 0.0, 1.0, 0.30)
                        })
                        .border_1()
                        .border_color(if pal.dark {
                            hsla(0.0, 0.0, 1.0, 0.05)
                        } else {
                            hsla(0.0, 0.0, 1.0, 0.54)
                        }),
                )
            })
            // 底部精致悬浮磨砂 Dock / 任务栏轮廓（严格置于下边缘安全带上方）
            .when(show_dock_pill, |el| {
                let dock_bg = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.075)
                } else {
                    hsla(0.0, 0.0, 1.0, 0.58)
                };
                let dock_border = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.10)
                } else {
                    hsla(0.0, 0.0, 1.0, 0.85)
                };
                let icon_muted = if pal.dark {
                    hsla(0.0, 0.0, 1.0, 0.18)
                } else {
                    hex_alpha(0x64748B, 0x38)
                };
                el.child(
                    h_flex()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(geo.inset + geo.top_bottom_edge_hit_h - 6.0))
                        .justify_center()
                        .child(
                            h_flex()
                                .px(px(7.0))
                                .h(px(11.0))
                                .rounded(px(99.0))
                                .items_center()
                                .gap(px(4.5))
                                .bg(dock_bg)
                                .border_1()
                                .border_color(dock_border)
                                .child(
                                    div()
                                        .size(px(5.0))
                                        .rounded(px(2.0))
                                        .bg(hex_alpha(pal.accent_hex, if pal.dark { 0xB8 } else { 0x9E })),
                                )
                                .child(div().size(px(5.0)).rounded(px(2.0)).bg(icon_muted))
                                .child(div().size(px(5.0)).rounded(px(2.0)).bg(icon_muted))
                                .child(div().size(px(5.0)).rounded(px(2.0)).bg(icon_muted))
                                .child(div().size(px(5.0)).rounded(px(2.0)).bg(icon_muted)),
                        ),
                )
            })
            // 屏内中央微晶焦点胶囊（置于 8 热区下层，彻底零拦截）
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(center_hud),
            )
            // 顶层 8 物理热区（4 精密光学折角 + 4 纤细贴边光轨）
            .child(render_corner("topLeft", cx))
            .child(render_corner("topRight", cx))
            .child(render_corner("bottomLeft", cx))
            .child(render_corner("bottomRight", cx))
            .child(render_h_edge("topEdge", cx))
            .child(render_h_edge("bottomEdge", cx))
            .child(render_v_edge("leftEdge", cx))
            .child(render_v_edge("rightEdge", cx));

        // ── 6. 悬浮星光钛银 / 深空石墨极窄双层机身 ──
        let monitor_body = div()
            .flex_shrink_0()
            .p(px(geo.bezel_px))
            .rounded(px(13.5))
            .bg(studio_bezel_gradient(pal))
            .border_1()
            .border_color(if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.14)
            } else {
                hex_alpha(0x0F172A, 0x1A)
            })
            .shadow(studio_display_shadows(pal))
            .child(
                // 极细 1.5px 屏幕玻璃收边过渡层
                div()
                    .p(px(1.5))
                    .rounded(px(11.0))
                    .bg(if pal.dark {
                        calibrated_rgb(0x090D16)
                    } else {
                        calibrated_rgb(0x1E2534)
                    })
                    .child(screen_interior),
            );

        // ── 7. 底座唯一铭牌与图例行（分辨率全局仅展示 1 次，告别 3 处重复） ──
        let scope_label = if let Some(m) = cur_monitor_info {
            format!("{} · {}", m.display_name, resolution_badge)
        } else if sel_scope == SHARED_MONITOR_SCOPE {
            let shared_prefix = i18n::t_or_str("", "全部显示器共用", "Shared (All Monitors)");
            format!("{shared_prefix} · {resolution_badge}")
        } else {
            resolution_badge.to_string()
        };

        let footer_legend = h_dir()
            .pt(crate::typography::spx(10.0))
            .w_full()
            .min_w_0()
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(14.0))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .tabular_nums()
                    .text_color(pal.text_secondary)
                    .child(scope_label),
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
            .when(shared_mask.any_blocked(), |row| {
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
            });

        // ── 8. 空间舞台总装（宽屏：屏外四向对称呼出胶囊；窄屏：纯净悬浮单屏） ──
        let stage_core = if show_outer_callouts {
            let monitor_outer_h = geo.screen_h + (geo.bezel_px + 1.5) * 2.0;
            v_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap(px(2.0))
                // 上边缘外置呼出胶囊
                .child(render_outer_callout("topEdge", CalloutSide::Top, cx))
                // 物理左外翼 + 悬浮显示器机身 + 物理右外翼（免疫 RTL 镜像，保持物理方向一一对应）
                .child(
                    h_flex()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_center()
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(124.0))
                                .max_w(px(196.0))
                                .h(px(monitor_outer_h))
                                .justify_between()
                                .py(px(4.0))
                                .child(render_outer_callout("topLeft", CalloutSide::Left, cx))
                                .child(render_outer_callout("leftEdge", CalloutSide::Left, cx))
                                .child(render_outer_callout("bottomLeft", CalloutSide::Left, cx)),
                        )
                        .child(monitor_body)
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(124.0))
                                .max_w(px(196.0))
                                .h(px(monitor_outer_h))
                                .justify_between()
                                .py(px(4.0))
                                .child(render_outer_callout("topRight", CalloutSide::Right, cx))
                                .child(render_outer_callout("rightEdge", CalloutSide::Right, cx))
                                .child(render_outer_callout("bottomRight", CalloutSide::Right, cx)),
                        ),
                )
                // 下边缘外置呼出胶囊
                .child(render_outer_callout("bottomEdge", CalloutSide::Bottom, cx))
                .into_any_element()
        } else {
            v_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .child(monitor_body)
                .into_any_element()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .py(px(8.0))
            .items_center()
            .child(stage_core)
            .child(footer_legend)
            .when(hc_disabled || mon_is_disabled, |el| el.opacity(0.58))
    }
}

#[derive(Clone, Copy)]
enum CalloutSide {
    Left,
    Right,
    Top,
    Bottom,
}

/// 渲染屏内正中央的极轻盈通透毛玻璃焦点胶囊（告别厚重大白框与重复分辨率）
#[allow(clippy::too_many_arguments)]
fn render_center_glass_pill(
    domains: &std::collections::HashMap<String, Value>,
    geo: &MonitorStageGeometry,
    zone_key: &'static str,
    zone_title: &str,
    sel_trig: &'static str,
    is_preview: bool,
    is_shared_blocked: bool,
    stage_disabled: bool,
    bindings: &[(&'static HotTriggerSpec, ParsedHotCornerAction)],
    pal: GpuiPalette,
) -> Div {
    let pill_bg = if pal.dark {
        hex_alpha(0x111827, 0xCC)
    } else {
        hex_alpha(0xFFFFFF, 0xD8)
    };
    let pill_border = if is_preview {
        pal.accent_border
    } else if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.14)
    } else {
        hsla(0.0, 0.0, 1.0, 0.92)
    };

    let active_binding = bindings
        .iter()
        .find(|(t, _)| !is_preview && t.key == sel_trig)
        .or_else(|| bindings.first());
    let extra_count = bindings.len().saturating_sub(1);

    let title_row = h_dir()
        .min_w_0()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .child(
            div()
                .size(px(19.0))
                .flex_shrink_0()
                .rounded(px(6.0))
                .bg(pal.accent_soft)
                .flex()
                .items_center()
                .justify_center()
                .child(lucide_svg(zone_direction_icon(zone_key), 11.5).text_color(pal.accent_text)),
        )
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .child(zone_title.to_string()),
        )
        .when(is_preview, |row| {
            row.child(
                div()
                    .px(px(5.0))
                    .py(px(0.5))
                    .flex_shrink_0()
                    .rounded(px(99.0))
                    .bg(pal.accent_soft)
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent_text)
                    .child(i18n::t_or_str("", "预览", "Preview")),
            )
        });

    let detail_row = if is_shared_blocked {
        h_dir()
            .id("hc-stage-center-summary")
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .child(lucide_svg("unlink", 11.0).text_color(pal.warning))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.warning)
                    .child(i18n::t_or_str("", "拼缝避让", "Shared Seam")),
            )
            .into_any_element()
    } else if let Some((trig, parsed)) = active_binding {
        let trig_lbl = i18n::t_or_str("", trig.label_zh, trig.label_en);
        let act_lbl = format_zone_compact_action_chip(domains, parsed);
        h_dir()
            .id("hc-stage-center-summary")
            .min_w_0()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .child(lucide_svg(trig.icon, 11.0).text_color(pal.accent_text))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent_text)
                    .child(format!("{trig_lbl} · {act_lbl}")),
            )
            .when(extra_count > 0, |row| {
                row.child(
                    div()
                        .px(px(4.5))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(pal.accent_soft)
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .tabular_nums()
                        .text_color(pal.accent_text)
                        .child(format!("+{extra_count}")),
                )
            })
            .into_any_element()
    } else {
        let guide = if stage_disabled {
            i18n::t_or_str(
                "",
                "当前已暂停生效，可在下方预先配置动作",
                "Paused now · Pre-configure actions below",
            )
        } else {
            i18n::t_or_str("", "未绑定动作，在下方配置", "Unbound · Configure below")
        };
        div()
            .id("hc-stage-center-summary")
            .min_w_0()
            .truncate()
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_muted)
            .text_center()
            .child(guide)
            .into_any_element()
    };

    v_flex()
        .max_w(px(geo.hud_max_w))
        .max_h(px(geo.hud_max_h))
        .overflow_hidden()
        .px(px(12.0))
        .py(px(7.0))
        .gap(px(3.5))
        .items_center()
        .rounded(px(11.0))
        .bg(pill_bg)
        .border_1()
        .border_color(pill_border)
        .shadow(subtle_pill_shadows(pal.dark))
        .child(title_row)
        .child(detail_row)
}

fn stage_legend_dot(color: Hsla, label: String, pal: GpuiPalette) -> Div {
    h_dir()
        .items_center()
        .gap(px(5.0))
        .child(div().size(px(6.5)).rounded(px(99.0)).bg(color))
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
                r.x >= 0.0
                    && r.y >= 0.0
                    && r.right() <= geo.screen_w + 0.01
                    && r.bottom() <= geo.screen_h + 0.01,
                "{label}: zone {key} rect {r:?} overflows screen ({}x{})",
                geo.screen_w,
                geo.screen_h
            );
            if matches!(key, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
                assert!(
                    r.w >= 42.0 && r.h >= 42.0,
                    "{label}: corner {key} hit box {r:?} below minimum clickable floor 42x42"
                );
                assert!(
                    geo.corner_arm_w <= r.w && geo.corner_arm_h <= r.h,
                    "{label}: visual corner arms ({}x{}) exceed hit box ({}x{})",
                    geo.corner_arm_w,
                    geo.corner_arm_h,
                    r.w,
                    r.h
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

        // 中央焦点胶囊留白区域与上下/左右边缘热区严格分离
        let left_r = geo.zone_hit_rect("leftEdge");
        let right_r = geo.zone_hit_rect("rightEdge");
        let top_r = geo.zone_hit_rect("topEdge");
        let bottom_r = geo.zone_hit_rect("bottomEdge");
        assert!(
            left_r.right() + geo.hud_max_w <= right_r.x + 0.01,
            "{label}: center pill width {} collides with left/right edge hit bands",
            geo.hud_max_w
        );
        assert!(
            top_r.bottom() + geo.hud_max_h <= bottom_r.y + 0.01,
            "{label}: center pill height {} collides with top/bottom edge hit bands",
            geo.hud_max_h
        );
    }

    #[test]
    fn true_aspect_ratio_distinguishes_standard_ultrawide_and_portrait_monitors() {
        // 1. 16:9 标准 QHD（Studio Glass 宽屏尺寸预算）
        let g16_9 = compute_monitor_stage_geometry(2560, 1440, 396.0, 248.0);
        assert!(!g16_9.is_portrait);
        assert!((g16_9.aspect - 16.0 / 9.0).abs() < 0.01);
        assert!(g16_9.screen_w >= 350.0 && g16_9.screen_w <= 396.0);
        assert!(g16_9.screen_h >= 200.0 && g16_9.screen_h <= 248.0);
        assert_all_eight_zones_valid_and_disjoint(&g16_9, "16:9");

        // 2. 16:10 笔记本高分屏 (如 Dell XPS 3456×2160)
        let g16_10 = compute_monitor_stage_geometry(3456, 2160, 396.0, 248.0);
        assert!(!g16_10.is_portrait);
        assert!((g16_10.aspect - 1.6).abs() < 0.01);
        assert!(
            g16_10.screen_h > g16_9.screen_h || g16_10.screen_w < g16_9.screen_w,
            "16:10 must visibly differ in proportion from 16:9"
        );
        assert_all_eight_zones_valid_and_disjoint(&g16_10, "16:10");

        // 3. 21:9 带鱼屏（肉眼显著修长，钳制在 <= 2.35）
        let g21_9 = compute_monitor_stage_geometry(3440, 1440, 396.0, 248.0);
        assert!(!g21_9.is_portrait);
        assert!((g21_9.aspect - 2.35).abs() < 0.001);
        assert!(
            g21_9.screen_h < g16_9.screen_h - 30.0,
            "21:9 ultrawide should be noticeably sleeker"
        );
        assert_all_eight_zones_valid_and_disjoint(&g21_9, "21:9");

        // 4. 4:3 传统屏（钳制在 >= 1.25）
        let g4_3 = compute_monitor_stage_geometry(1600, 1200, 396.0, 248.0);
        assert!(!g4_3.is_portrait);
        assert!((g4_3.aspect - 4.0 / 3.0).abs() < 0.01);
        assert!(g4_3.screen_w < g16_10.screen_w - 40.0);
        assert_all_eight_zones_valid_and_disjoint(&g4_3, "4:3");

        // 5. 9:16 竖屏副屏（自动收窄拉高，钳制在 [0.55, 0.85]）
        let g9_16 = compute_monitor_stage_geometry(1080, 1920, 218.0, 290.0);
        assert!(g9_16.is_portrait);
        assert!(g9_16.aspect >= 0.55 && g9_16.aspect <= 0.85);
        assert!(g9_16.screen_h > g9_16.screen_w);
        assert_all_eight_zones_valid_and_disjoint(&g9_16, "9:16 portrait");

        // 6. 极窄竖屏与极端 32:9 超宽屏安全钳制 + 零重叠
        let g_extreme_tall = compute_monitor_stage_geometry(720, 2400, 218.0, 290.0);
        assert!((g_extreme_tall.aspect - 0.55).abs() < 0.001);
        assert_all_eight_zones_valid_and_disjoint(&g_extreme_tall, "extreme tall");

        let g_extreme_wide = compute_monitor_stage_geometry(5120, 1440, 390.0, 246.0);
        assert!((g_extreme_wide.aspect - 2.35).abs() < 0.001);
        assert_all_eight_zones_valid_and_disjoint(&g_extreme_wide, "32:9 narrow container");

        // 7. 无探测 (0, 0) 默认回退 16:10 (2560×1600)
        let g_fallback = compute_monitor_stage_geometry(0, 0, 396.0, 248.0);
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
