// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners_stage.rs — Studio Display 贴角同心扇面 & 贴边磁吸岛舞台
//
// 设计原则（Apple macOS 触发角 × Studio Display × Dynamic Island 磁吸贴边 × Linear 克制质感）：
//   1. 全站单一事实源机身：直接复用 `ui_primitives::aluminum_monitor_mockup`，严格对齐数学同心
//      屏幕内圆角 `MONITOR_SCREEN_INNER_RADIUS` (`7.5px`)，顶画布与氛围层同步 `.rounded_t(7.5px)`，
//      彻底消灭 GPUI 直角溢出外框漏角问题；
//   2. 彻底告别游离 L 折线、悬浮细条与多层线框套娃，8 个热区全部与屏幕边框一体化融合：
//      - 4 个角落 → 贴角同心扇面口袋（Flush Concentric Corner Pockets）：零缝隙嵌合四角，
//        外角顺沿 `7.5px` 屏幕弧度、朝向屏心的内角采用 `14px` 优雅大圆弧，仅内侧双边保留发丝线；
//      - 4 条边缘 → 贴边磁吸感应岛（Flush Magnetic Edge Docks）：平齐锚定四条边框，内侧做 `10px`
//        柔滑半胶囊，并在贴边一侧内嵌极细 `2.5px` 居中微光感应条；
//   3. 三态克制分层 + 释放 70%+ 中心呼吸留白：
//      - 未配置热区：极静谧幽灵口袋（轻柔隐入桌面画布，悬停即刻柔和点亮）；
//      - 已配置热区：高透微晶磨砂浮面 + 翡翠绿微点 + 动作名（仅 `>=2` 规则显 `+N`）；
//      - 当前编辑热区：全场唯一系统主题强调色（`pal.accent`）柔光一体化口袋 + `1.5px` 锐利内描边；
//   4. 完整兼容横屏 (16:10 / 16:9 / 4:3)、带鱼屏 (21:9 / 32:9)、竖屏 (9:16)、窄窗、
//      深浅双主题、6 大动态主题色、高 DPI 缩放与阿拉伯语 RTL 镜像。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{linear_color_stop, linear_gradient, point, BoxShadow, Entity, Hsla};

use crate::ui_primitives::{MONITOR_SCREEN_INNER_RADIUS, MONITOR_TASKBAR_HEIGHT};

use super::trigger_corners::{
    format_hotcorner_action_label, HotCornerActionKind, ParsedHotCornerAction,
};
use super::trigger_corners_model::{
    collect_zone_bindings, detect_shared_boundary_zones, find_zone_spec, parse_hotzone_action,
    resolve_ignore_shared_edges, summarize_zone_bindings, DetectedMonitorItem, SharedBoundaryMask,
    HOT_ZONES, SHARED_MONITOR_SCOPE, UI_KEY_HOVER_ZONE, UI_KEY_TRIGGER, UI_KEY_ZONE,
};
use super::*;

/// 屏幕无探测时的默认逻辑物理尺寸（16:10 黄金比例）
pub(super) const DEFAULT_STAGE_MONITOR_W: u32 = 2560;
pub(super) const DEFAULT_STAGE_MONITOR_H: u32 = 1600;

/// 屏幕可用工作区坐标内的轴对齐矩形（用于确定性无重叠断言与像素级绝对定位）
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

    /// 严格开区间相交判定（允许紧邻或留隙，任何 >0.01px 重叠均判为相交）
    pub(super) fn intersects(self, other: Self) -> bool {
        const EPS: f32 = 0.01;
        self.x + EPS < other.right()
            && other.x + EPS < self.right()
            && self.y + EPS < other.bottom()
            && other.y + EPS < self.bottom()
    }

    #[inline]
    pub(super) fn area(self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

/// Studio Display 8 热区舞台确定性几何布局（全部由 `compute_monitor_stage_geometry` 推导）
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MonitorStageGeometry {
    pub(super) raw_aspect: f32,
    pub(super) aspect: f32,
    pub(super) is_portrait: bool,
    pub(super) is_compact: bool,
    /// 传给 `aluminum_monitor_mockup` 的整屏宽度与高度（含底部 10px 任务栏）
    pub(super) stage_w: f32,
    pub(super) stage_h: f32,
    /// 屏幕工作区可用高度（严格扣除底部 10px 任务栏）
    pub(super) usable_h: f32,
    /// 顶角贴合显示器内框的数学同心外圆角（与 `MONITOR_SCREEN_INNER_RADIUS` 严格 1:1）
    pub(super) corner_outer_radius: f32,
    /// 4 个角落口袋朝向屏心的优雅大圆弧半径
    pub(super) corner_inner_radius: f32,
    /// 4 条边缘磁吸感应岛朝向屏心的柔和胶囊圆角半径
    pub(super) edge_inner_radius: f32,
    /// 4 角口袋与 4 边磁吸岛的最小视觉宽度（内容更长时在各自安全槽位内自适应伸展）
    pub(super) corner_min_w: f32,
    pub(super) tb_edge_min_w: f32,
    pub(super) lr_edge_min_w: f32,
    /// 4 角贴角口袋最大安全槽位尺寸（零缝隙贴边且严格镜像对称）
    pub(super) corner_w: f32,
    pub(super) corner_h: f32,
    /// 上下 2 边磁吸岛最大安全槽位水平起点与尺寸（水平绝对居中）
    pub(super) tb_edge_x: f32,
    pub(super) tb_edge_w: f32,
    pub(super) tb_edge_h: f32,
    /// 左右 2 边磁吸岛最大安全槽位垂直起点与尺寸（垂直绝对居中）
    pub(super) lr_edge_y: f32,
    pub(super) lr_edge_w: f32,
    pub(super) lr_edge_h: f32,
}

impl MonitorStageGeometry {
    /// 返回指定热区在屏幕工作区坐标系 `[0..stage_w] × [0..usable_h]` 内的精确贴边安全槽位矩形
    pub(super) fn zone_hit_rect(&self, zone_key: &str) -> StageRect {
        match zone_key {
            "topLeft" => StageRect {
                x: 0.0,
                y: 0.0,
                w: self.corner_w,
                h: self.corner_h,
            },
            "topRight" => StageRect {
                x: self.stage_w - self.corner_w,
                y: 0.0,
                w: self.corner_w,
                h: self.corner_h,
            },
            "bottomLeft" => StageRect {
                x: 0.0,
                y: self.usable_h - self.corner_h,
                w: self.corner_w,
                h: self.corner_h,
            },
            "bottomRight" => StageRect {
                x: self.stage_w - self.corner_w,
                y: self.usable_h - self.corner_h,
                w: self.corner_w,
                h: self.corner_h,
            },
            "topEdge" => StageRect {
                x: self.tb_edge_x,
                y: 0.0,
                w: self.tb_edge_w,
                h: self.tb_edge_h,
            },
            "bottomEdge" => StageRect {
                x: self.tb_edge_x,
                y: self.usable_h - self.tb_edge_h,
                w: self.tb_edge_w,
                h: self.tb_edge_h,
            },
            "leftEdge" => StageRect {
                x: 0.0,
                y: self.lr_edge_y,
                w: self.lr_edge_w,
                h: self.lr_edge_h,
            },
            "rightEdge" => StageRect {
                x: self.stage_w - self.lr_edge_w,
                y: self.lr_edge_y,
                w: self.lr_edge_w,
                h: self.lr_edge_h,
            },
            _ => StageRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
        }
    }

    /// 返回屏幕中央纯净无遮挡的桌面留白矩形（用于单测验证中心留白充裕无挤压）
    #[cfg(test)]
    pub(super) fn center_clear_rect(&self) -> StageRect {
        let left_bound = self.lr_edge_w;
        let right_bound = self.stage_w - self.lr_edge_w;
        let top_bound = self.tb_edge_h.max(self.corner_h);
        let bottom_bound = self.usable_h - self.tb_edge_h.max(self.corner_h);
        StageRect {
            x: left_bound,
            y: top_bound,
            w: (right_bound - left_bound).max(0.0),
            h: (bottom_bound - top_bound).max(0.0),
        }
    }
}

/// 纯函数：根据显示器真实物理分辨率与宿主容器尺寸预算，推导 Studio Display 舞台与 8 热区零重叠贴边几何。
/// - 无探测（`monitor_w == 0 || monitor_h == 0`）默认按 `16:10 (2560×1600)` 呈现；
/// - 横屏宽高比优雅钳制在 `[1.25, 2.35]`（清晰区分 4:3 / 16:10 / 16:9 / 21:9 带鱼屏，同时避免 32:9 压扁）；
/// - 竖屏宽高比优雅钳制在 `[0.62, 0.85]`（自然收窄拉高，并保障横向 3 热区零重叠）；
/// - 8 热区零缝隙锚定 `aluminum_monitor_mockup` 顶部可用画布 `[0..stage_w] × [0..usable_h]` 四角与四边。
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
        raw_aspect.clamp(0.62, 0.85)
    } else {
        raw_aspect.clamp(1.25, 2.35)
    };

    let safe_max_w = container_max_w.max(180.0);
    let safe_max_h = container_max_h.max(112.0);

    let mut w = safe_max_w;
    let mut h = w / aspect;
    if h > safe_max_h {
        h = safe_max_h;
        w = h * aspect;
    }

    // 取消 320/232 硬下限反超钳制：严守 container_max_w 上界，仅保底极限安全可读尺寸
    let stage_w = w.floor().clamp(180.0, safe_max_w);
    let stage_h = h.floor().clamp(112.0, safe_max_h);
    let usable_h = (stage_h - MONITOR_TASKBAR_HEIGHT).max(60.0);

    let is_compact = is_portrait || stage_w < 430.0 || usable_h < 200.0;
    let corner_outer_radius = MONITOR_SCREEN_INNER_RADIUS;
    let corner_inner_radius = if is_compact { 12.0 } else { 14.0 };
    let edge_inner_radius = if is_compact { 9.0 } else { 10.0 };

    let gap_x = if is_portrait || stage_w < 280.0 {
        6.0
    } else {
        (stage_w * 0.024).clamp(8.0, 16.0).round()
    };
    let gap_y = if usable_h < 140.0 {
        5.0
    } else {
        (usable_h * 0.036).clamp(8.0, 14.0).round()
    };

    // 4 角贴角口袋稳重优雅，上下 2 边磁吸岛略纤巧 2px 形成主次视觉节奏
    let corner_h: f32 = if usable_h >= 240.0 {
        35.0
    } else if usable_h >= 196.0 {
        33.0
    } else if usable_h >= 132.0 {
        31.0
    } else {
        30.0
    };
    let tb_edge_h: f32 = (corner_h - 2.0).max(28.0);

    // 水平可用净宽：严格保证 2*corner_w + tb_edge_w + 2*gap_x <= stage_w
    let avail_x = (stage_w - 2.0 * gap_x).max(stage_w * 0.85).max(168.0);
    let corner_w = (avail_x * 0.34).min(176.0).floor().max(56.0);
    let max_tb_w = (avail_x - 2.0 * corner_w).floor().max(56.0);
    let tb_edge_w = max_tb_w.min(168.0);
    let tb_edge_x = ((stage_w - tb_edge_w) * 0.5).floor();

    // 中排左右边缘：垂直绝对居中夹在上下角之间，且中央保留宽裕纯净桌面呼吸通道
    let mid_avail_h = (usable_h - 2.0 * (corner_h + gap_y)).max(30.0);
    let lr_edge_h = corner_h.min(mid_avail_h).floor();
    let lr_edge_y = ((usable_h - lr_edge_h) * 0.5).floor();

    let center_min_clear_w = if is_portrait {
        (stage_w * 0.16).max(32.0)
    } else {
        (stage_w * 0.30).max(36.0)
    };
    let max_lr_w = ((stage_w - center_min_clear_w) * 0.5).floor().max(56.0);
    let lr_edge_w = (stage_w * 0.27).clamp(56.0, 148.0).min(max_lr_w).floor();

    let corner_min_w = (if is_compact { 56.0_f32 } else { 84.0_f32 }).min(corner_w);
    let tb_edge_min_w = (if is_compact { 56.0_f32 } else { 78.0_f32 }).min(tb_edge_w);
    let lr_edge_min_w = (if is_compact { 56.0_f32 } else { 72.0_f32 }).min(lr_edge_w);

    MonitorStageGeometry {
        raw_aspect,
        aspect,
        is_portrait,
        is_compact,
        stage_w,
        stage_h,
        usable_h,
        corner_outer_radius,
        corner_inner_radius,
        edge_inner_radius,
        corner_min_w,
        tb_edge_min_w,
        lr_edge_min_w,
        corner_w,
        corner_h,
        tb_edge_x,
        tb_edge_w,
        tb_edge_h,
        lr_edge_y,
        lr_edge_w,
        lr_edge_h,
    }
}

/// 将前景色按给定不透明度与底色做线性 sRGB 混合，并经由广色域 ICC 校准输出纯 `Hsla`
///（零额外子层叠色，彻底规避 GPUI 不对称圆角子层溢出）。
#[inline]
fn blend_calibrated_rgb(fg_hex: u32, bg_hex: u32, alpha: f32) -> Hsla {
    let a = alpha.clamp(0.0, 1.0);
    let mix = |shift: u32| -> u32 {
        let f = ((fg_hex >> shift) & 0xFF) as f32;
        let b = ((bg_hex >> shift) & 0xFF) as f32;
        (f * a + b * (1.0 - a)).round().clamp(0.0, 255.0) as u32
    };
    calibrated_rgb((mix(16) << 16) | (mix(8) << 8) | mix(0))
}

/// 精简动作短文本（用于热区口袋/感应岛与底座状态摘要，去除冗余类型前缀确保动作名称完整呈现）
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

/// 切换热区时需要同步水合的 5 个表单输入状态实体集合
#[derive(Clone)]
pub(super) struct StageSlotInputs {
    pub(super) param: Entity<InputState>,
    pub(super) run_path: Entity<InputState>,
    pub(super) run_args: Entity<InputState>,
    pub(super) shell: Entity<InputState>,
    pub(super) lua: Entity<TextareaState>,
}

/// 单个热区的渲染快照（驱动屏内贴角口袋/贴边感应岛与下方状态条）
#[derive(Clone)]
struct ZoneVisualState {
    title: String,
    is_selected: bool,
    is_hovered: bool,
    is_shared_blocked: bool,
    binding_count: usize,
    compact_action: Option<String>,
    tooltip_text: SharedString,
}

impl ZoneVisualState {
    #[inline]
    fn configured(&self) -> bool {
        self.binding_count > 0
    }
}

/// 单个热区口袋/感应岛的单一事实源视觉色板
struct ZoneCapsuleTone {
    /// 口袋 / 感应岛填充底色
    capsule_bg: Hsla,
    /// 朝向屏内的发丝描边色
    capsule_border: Hsla,
    /// 描边粗细（选中态 1.5px，其余 1.0px）
    capsule_border_w: f32,
    /// 柔和环境阴影（选中态主题柔光 / 已配置态轻盈微影 / 静默未绑定无阴影）
    capsule_shadows: Vec<BoxShadow>,
    /// 主文本色
    label_color: Hsla,
    /// 状态微点或禁用图标色
    indicator_color: Hsla,
    /// `+N` 多规则微标底色与字色
    extra_bg: Hsla,
    extra_fg: Hsla,
    /// 贴边磁吸感应岛内嵌微型光条色（不再外置游离短线）
    guide_stroke: Hsla,
}

/// 统一语义色彩解析（克制三态分层）：
/// - `Selected`：全场唯一使用 `pal.accent` 主题强调色，一体化柔光口袋 + 1.5px 锐利内描边；
/// - `SharedBlocked`：克制禁用态 + `unlink` 微标（悬停柔和琥珀提示）；
/// - `Configured`：高透微晶磨砂浮面 + 翡翠绿微点语义（不与选中主题色混用）；
/// - `Idle`：极静谧幽灵口袋（平时低调融于桌面，悬停即刻柔和点亮）。
fn resolve_zone_capsule_tone(st: &ZoneVisualState, pal: GpuiPalette) -> ZoneCapsuleTone {
    let success_hex = if pal.dark { 0x34D399 } else { 0x10B981 };

    // 1. 当前编辑焦点（全场唯一主题强调色焦点，纯 sRGB 混合实现零子层漏角）
    if st.is_selected {
        let bg = if pal.dark {
            blend_calibrated_rgb(pal.accent_hex, 0x172033, 0.24)
        } else {
            blend_calibrated_rgb(pal.accent_hex, 0xFFFFFF, 0.11)
        };
        let shadows = vec![
            BoxShadow {
                color: hex_alpha(pal.accent_hex, if pal.dark { 0x42 } else { 0x24 }),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(10.0),
                spread_radius: px(-1.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.26 } else { 0.05 }),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(3.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ];
        return ZoneCapsuleTone {
            capsule_bg: bg,
            capsule_border: pal.accent,
            capsule_border_w: 1.5,
            capsule_shadows: shadows,
            label_color: pal.accent_text,
            indicator_color: pal.accent,
            extra_bg: pal.accent_soft,
            extra_fg: pal.accent_text,
            guide_stroke: pal.accent,
        };
    }

    // 2. 跨屏共享边界被 `ignore_shared_edges` 屏蔽的禁用灰态
    if st.is_shared_blocked {
        return ZoneCapsuleTone {
            capsule_bg: if st.is_hovered {
                hex_alpha(0xF59E0B, if pal.dark { 0x1A } else { 0x14 })
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.03)
            } else {
                hex_alpha(0x64748B, 0x0C)
            },
            capsule_border: if st.is_hovered {
                hex_alpha(0xF59E0B, 0x6C)
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.09)
            } else {
                hex_alpha(0x64748B, 0x1C)
            },
            capsule_border_w: 1.0,
            capsule_shadows: Vec::new(),
            label_color: if st.is_hovered {
                pal.warning
            } else {
                pal.text_muted
            },
            indicator_color: if st.is_hovered {
                pal.warning
            } else {
                pal.text_muted
            },
            extra_bg: hex_alpha(0xF59E0B, if pal.dark { 0x26 } else { 0x1A }),
            extra_fg: pal.warning,
            guide_stroke: if st.is_hovered {
                pal.warning
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.16)
            } else {
                hex_alpha(0x64748B, 0x28)
            },
        };
    }

    // 3. 已配置但未选中：高透微晶磨砂口袋 + 翡翠绿微点语义
    if st.configured() {
        let shadows = vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.30 } else { 0.07 }),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(if st.is_hovered { 8.0 } else { 5.0 }),
            spread_radius: px(-1.0),
            inset: false,
        }];
        return ZoneCapsuleTone {
            capsule_bg: if pal.dark {
                if st.is_hovered {
                    hex_alpha(0x25324B, 0xF4)
                } else {
                    hex_alpha(0x1C2639, 0xE8)
                }
            } else if st.is_hovered {
                calibrated_rgb(0xFFFFFF)
            } else {
                hex_alpha(0xFFFFFF, 0xEE)
            },
            capsule_border: if st.is_hovered {
                hex_alpha(success_hex, if pal.dark { 0x99 } else { 0x8A })
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.14)
            } else {
                hex_alpha(0x0F172A, 0x15)
            },
            capsule_border_w: 1.0,
            capsule_shadows: shadows,
            label_color: pal.text_primary,
            indicator_color: pal.success,
            extra_bg: hex_alpha(success_hex, if pal.dark { 0x28 } else { 0x18 }),
            extra_fg: pal.success,
            guide_stroke: if st.is_hovered {
                pal.success
            } else {
                hex_alpha(success_hex, if pal.dark { 0x8C } else { 0x7A })
            },
        };
    }

    // 4. 未配置热区：悬停轻盈点亮，静默态为极低噪音幽灵口袋（绝不喧宾夺主）
    if st.is_hovered {
        let shadows = vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.22 } else { 0.05 }),
            offset: point(px(0.0), px(1.5)),
            blur_radius: px(5.0),
            spread_radius: px(-1.0),
            inset: false,
        }];
        return ZoneCapsuleTone {
            capsule_bg: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.10)
            } else {
                hex_alpha(0xFFFFFF, 0xDE)
            },
            capsule_border: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.24)
            } else {
                hex_alpha(0x334155, 0x2E)
            },
            capsule_border_w: 1.0,
            capsule_shadows: shadows,
            label_color: pal.text_primary,
            indicator_color: pal.text_secondary,
            extra_bg: pal.wash_strong,
            extra_fg: pal.text_secondary,
            guide_stroke: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.44)
            } else {
                hex_alpha(0x334155, 0x56)
            },
        };
    }

    ZoneCapsuleTone {
        capsule_bg: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.038)
        } else {
            hex_alpha(0x0F172A, 0x07)
        },
        capsule_border: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.095)
        } else {
            hex_alpha(0x334155, 0x16)
        },
        capsule_border_w: 1.0,
        capsule_shadows: Vec::new(),
        label_color: pal.text_muted,
        indicator_color: pal.text_muted,
        extra_bg: pal.wash,
        extra_fg: pal.text_muted,
        guide_stroke: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.20)
        } else {
            hex_alpha(0x64748B, 0x38)
        },
    }
}

/// 纯净双主题 Studio Display 桌面壁纸底色渐变（浅色清透晨雾白蓝 / 深色深空午夜蓝，零假窗口干扰）
fn desktop_canvas_base_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (a, b) = if pal.dark {
        (calibrated_rgb(0x0F1522), calibrated_rgb(0x172134))
    } else {
        (calibrated_rgb(0xFBFCFF), calibrated_rgb(0xEFF3FA))
    };
    linear_gradient(146.0, linear_color_stop(a, 0.0), linear_color_stop(b, 1.0))
}

/// 极克制左上方主题色柔光氛围层（显式同步顶圆角 7.5px 防溢出）
fn desktop_canvas_accent_mist(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = hex_alpha(pal.accent_hex, if pal.dark { 0x1A } else { 0x0C });
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(132.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.50))
}

/// 极克制右下方清冷景深微雾层（显式同步顶圆角 7.5px 防溢出）
fn desktop_canvas_secondary_mist(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = if pal.dark {
        hex_alpha(0x38BDF8, 0x12)
    } else {
        hex_alpha(0x94A3B8, 0x10)
    };
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(320.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.48))
}

impl SettingsAppView {
    /// 渲染「触发角与贴边」Studio Display 贴角同心扇面 & 贴边磁吸岛可视化舞台
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_hotcorner_spatial_stage(
        &self,
        pal: GpuiPalette,
        card_container_w: f32,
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

        // 确定舞台展示参考显示器：选中单屏用该屏；全部共用时优先主屏，无探测按 16:10 回退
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
        let (target_max_w, target_max_h) = if is_portrait_ref {
            (300.0_f32, 392.0_f32)
        } else {
            (560.0_f32, 336.0_f32)
        };
        let stage_layout = crate::responsive_primitives::solve_monitor_stage_layout(
            card_container_w,
            pw,
            ph,
            target_max_w,
            180.0,
            target_max_h,
            10.0,
            0.0,
            0.0,
            0.0,
        );
        let geo = compute_monitor_stage_geometry(
            pw,
            ph,
            stage_layout.stage_inner_width,
            stage_layout.stage_inner_height.max(112.0).min(target_max_h),
        );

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
        let monitor_caption = if let Some(m) = cur_monitor_info {
            format!("{} · {}", m.display_name, resolution_badge)
        } else if sel_scope == SHARED_MONITOR_SCOPE {
            let shared_prefix = i18n::t_or_str("", "全部显示器共用", "Shared (All Monitors)");
            format!("{shared_prefix} · {resolution_badge}")
        } else {
            resolution_badge.to_string()
        };

        // 构造单个热区的状态快照与完整原生 Tooltip
        let build_zone_state = |zkey: &'static str| -> ZoneVisualState {
            let zspec = find_zone_spec(zkey);
            let title = i18n::t_or_str("", zspec.label_zh, zspec.label_en);
            let is_selected = sel_zone == zkey;
            let is_hovered = hovered_zone == Some(zkey);
            let is_shared_blocked = shared_mask.is_blocked(zkey);
            let bindings = collect_zone_bindings(&domains_snap, sel_scope, zkey);
            let binding_count = bindings.len();

            // 选中热区优先呈现当前激活触发模态的动作（未绑定则回退至该热区首个动作）
            let display_binding = if is_selected {
                bindings
                    .iter()
                    .find(|(t, _)| t.key == sel_trig)
                    .or_else(|| bindings.first())
            } else {
                bindings.first()
            };

            let compact_action = display_binding
                .map(|(_, parsed)| format_zone_compact_action_chip(&domains_snap, parsed));

            let tooltip_text: SharedString = if is_shared_blocked {
                let seam_tip = i18n::t_or_str(
                    "",
                    "位于多屏拼缝，已启用共享边避让",
                    "On shared monitor seam (bypassed)",
                );
                if let Some((ftrig, fparsed)) = display_binding {
                    let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                    let act = format_hotcorner_action_label(&domains_snap, fparsed);
                    SharedString::from(format!("{title} · {seam_tip} ({t_lbl}: {act})"))
                } else {
                    SharedString::from(format!("{title} · {seam_tip}"))
                }
            } else if let Some((ftrig, fparsed)) = display_binding {
                let t_lbl = i18n::t_or_str("", ftrig.label_zh, ftrig.label_en);
                let act = format_hotcorner_action_label(&domains_snap, fparsed);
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
                compact_action,
                tooltip_text,
            }
        };

        // 统一点击选中 + 悬停反馈绑定器（100% 保留既有 5 表单状态同步与作用域联动契约）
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

        // 构造热区内部文案行（严格遵守字号 >= 12px、字重 >= 500、零 Emoji、仅 >=2 规则显 `+N`）
        let build_zone_label_row = |st: &ZoneVisualState, tone: &ZoneCapsuleTone| -> Div {
            let show_action = st.configured() && (!st.is_shared_blocked || st.is_selected);
            let label_text = if show_action {
                st.compact_action
                    .clone()
                    .unwrap_or_else(|| st.title.clone())
            } else {
                st.title.clone()
            };
            let extra_count = if st.is_shared_blocked {
                0
            } else {
                st.binding_count.saturating_sub(1)
            };
            let show_dot = !st.is_shared_blocked && (st.is_selected || st.configured());

            h_dir()
                .relative()
                .min_w_0()
                .max_w_full()
                .items_center()
                .justify_center()
                .gap(px(if geo.is_compact { 4.5 } else { 6.0 }))
                .when(st.is_shared_blocked, |row| {
                    row.child(
                        lucide_svg("unlink", 12.0)
                            .flex_shrink_0()
                            .text_color(tone.indicator_color),
                    )
                })
                .when(show_dot, |row| {
                    row.child(
                        div()
                            .size(px(6.5))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(tone.indicator_color),
                    )
                })
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(if st.is_selected || st.configured() {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(tone.label_color)
                        .child(label_text),
                )
                .when(extra_count > 0, |row| {
                    row.child(
                        div()
                            .px(px(4.5))
                            .h(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(tone.extra_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .text_color(tone.extra_fg)
                            .child(format!("+{extra_count}")),
                    )
                })
        };

        // ── 1. 4 个屏幕角落：零缝隙贴角同心扇面口袋（外角同心 7.5px / 朝向屏心 14px 大圆弧，仅内侧双边描边） ──
        let render_corner = |zkey: &'static str, cx: &mut Context<Self>| -> Div {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = matches!(zkey, "topLeft" | "topRight");
            let is_left = matches!(zkey, "topLeft" | "bottomLeft");
            let bw = px(tone.capsule_border_w);
            let pad_x = if geo.is_compact { 9.0 } else { 12.0 };

            let mut pocket = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .relative()
                .h(px(rect.h))
                .min_w(px(geo.corner_min_w))
                .max_w_full()
                .px(px(pad_x))
                .overflow_hidden()
                .bg(tone.capsule_bg)
                .border_color(tone.capsule_border)
                .flex()
                .items_center()
                .justify_center()
                .when(!tone.capsule_shadows.is_empty(), |d| {
                    d.shadow(tone.capsule_shadows.clone())
                })
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.60)
                });

            // 严格按四个象限配置同心外角、屏心大圆弧与内侧双边描边（零游离 L 折线）
            pocket = match zkey {
                "topLeft" => pocket
                    .rounded_tl(px(geo.corner_outer_radius))
                    .rounded_br(px(geo.corner_inner_radius))
                    .border_r(bw)
                    .border_b(bw),
                "topRight" => pocket
                    .rounded_tr(px(geo.corner_outer_radius))
                    .rounded_bl(px(geo.corner_inner_radius))
                    .border_l(bw)
                    .border_b(bw),
                "bottomLeft" => pocket
                    .rounded_tr(px(geo.corner_inner_radius))
                    .border_r(bw)
                    .border_t(bw),
                "bottomRight" => pocket
                    .rounded_tl(px(geo.corner_inner_radius))
                    .border_l(bw)
                    .border_t(bw),
                _ => pocket,
            };

            pocket = attach_zone_interactions(pocket, zkey, st.tooltip_text.clone(), cx);

            div()
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .when(is_left, |d| d.justify_start())
                .when(!is_left, |d| d.justify_end())
                .when(is_top, |d| d.items_start())
                .when(!is_top, |d| d.items_end())
                .child(pocket.child(build_zone_label_row(&st, &tone)))
        };

        // ── 2. 上下 2 条边缘：居中贴边磁吸感应岛（外侧平齐贴边、内侧 10px 柔滑半胶囊 + 内嵌微光感应条） ──
        let render_h_edge = |zkey: &'static str, cx: &mut Context<Self>| -> Div {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = zkey == "topEdge";
            let bw = px(tone.capsule_border_w);
            let pad_x = if geo.is_compact { 9.0 } else { 13.0 };

            let grip_bar = div()
                .w(px(if geo.is_compact { 14.0 } else { 18.0 }))
                .h(px(2.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(tone.guide_stroke);

            let mut dock = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .relative()
                .h(px(rect.h))
                .min_w(px(geo.tb_edge_min_w))
                .max_w_full()
                .px(px(pad_x))
                .overflow_hidden()
                .bg(tone.capsule_bg)
                .border_color(tone.capsule_border)
                .border_l(bw)
                .border_r(bw)
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.5))
                .when(is_top, |d| {
                    d.rounded_b(px(geo.edge_inner_radius))
                        .border_b(bw)
                        .pt(px(2.0))
                        .pb(px(3.0))
                })
                .when(!is_top, |d| {
                    d.rounded_t(px(geo.edge_inner_radius))
                        .border_t(bw)
                        .pt(px(3.0))
                        .pb(px(2.0))
                })
                .when(!tone.capsule_shadows.is_empty(), |d| {
                    d.shadow(tone.capsule_shadows.clone())
                })
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.60)
                });

            dock = attach_zone_interactions(dock, zkey, st.tooltip_text.clone(), cx);
            dock = if is_top {
                dock.child(grip_bar).child(build_zone_label_row(&st, &tone))
            } else {
                dock.child(build_zone_label_row(&st, &tone)).child(grip_bar)
            };

            div()
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .justify_center()
                .when(is_top, |d| d.items_start())
                .when(!is_top, |d| d.items_end())
                .child(dock)
        };

        // ── 3. 左右 2 条边缘：垂直居中贴边磁吸感应岛（物理左右免疫 RTL 反转 + 内嵌竖向微光感应条） ──
        let render_v_edge = |zkey: &'static str, cx: &mut Context<Self>| -> Div {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_left = zkey == "leftEdge";
            let bw = px(tone.capsule_border_w);

            let grip_bar = div()
                .w(px(2.0))
                .h(px(if geo.is_compact { 12.0 } else { 14.0 }))
                .flex_shrink_0()
                .rounded(px(99.0))
                .bg(tone.guide_stroke);

            let mut dock = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .relative()
                .h(px(rect.h))
                .min_w(px(geo.lr_edge_min_w))
                .max_w_full()
                .overflow_hidden()
                .bg(tone.capsule_bg)
                .border_color(tone.capsule_border)
                .border_t(bw)
                .border_b(bw)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(if geo.is_compact { 5.0 } else { 7.0 }))
                .when(is_left, |d| {
                    d.rounded_r(px(geo.edge_inner_radius))
                        .border_r(bw)
                        .pl(px(if geo.is_compact { 4.5 } else { 5.5 }))
                        .pr(px(if geo.is_compact { 9.0 } else { 11.0 }))
                })
                .when(!is_left, |d| {
                    d.rounded_l(px(geo.edge_inner_radius))
                        .border_l(bw)
                        .pl(px(if geo.is_compact { 9.0 } else { 11.0 }))
                        .pr(px(if geo.is_compact { 4.5 } else { 5.5 }))
                })
                .when(!tone.capsule_shadows.is_empty(), |d| {
                    d.shadow(tone.capsule_shadows.clone())
                })
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.60)
                });

            dock = attach_zone_interactions(dock, zkey, st.tooltip_text.clone(), cx);
            dock = if is_left {
                dock.child(grip_bar).child(build_zone_label_row(&st, &tone))
            } else {
                dock.child(build_zone_label_row(&st, &tone)).child(grip_bar)
            };

            div()
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .items_center()
                .when(is_left, |d| d.justify_start())
                .when(!is_left, |d| d.justify_end())
                .child(dock)
        };

        // ── 4. 屏内纯净桌面画布（画布及两层柔光氛围均显式同步 7.5px 同心顶圆角，彻底零漏角） ──
        let top_r = px(geo.corner_outer_radius);
        let inner_canvas = div()
            .relative()
            .w(px(geo.stage_w))
            .h(px(geo.usable_h))
            .rounded_t(top_r)
            .overflow_hidden()
            .bg(desktop_canvas_base_gradient(pal))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_t(top_r)
                    .bg(desktop_canvas_accent_mist(pal)),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_t(top_r)
                    .bg(desktop_canvas_secondary_mist(pal)),
            )
            .child(render_corner("topLeft", cx))
            .child(render_corner("topRight", cx))
            .child(render_corner("bottomLeft", cx))
            .child(render_corner("bottomRight", cx))
            .child(render_h_edge("topEdge", cx))
            .child(render_h_edge("bottomEdge", cx))
            .child(render_v_edge("leftEdge", cx))
            .child(render_v_edge("rightEdge", cx));

        // ── 5. 复用全站单一事实源 Studio Display 阳极氧化铝合金显示器外壳与底座 ──
        let monitor_mockup = aluminum_monitor_mockup(
            geo.stage_w,
            geo.stage_h,
            Some(monitor_caption),
            inner_canvas,
            pal,
        );

        // ── 6. 显示器底座下方精炼状态/图例条（绝不遮挡屏幕，支持 RTL 逻辑镜像与窄窗折行） ──
        let active_st = build_zone_state(sel_zone);
        let active_extra = active_st.binding_count.saturating_sub(1);
        let (active_status_text, active_status_color, active_status_weight) =
            if active_st.is_shared_blocked {
                (
                    i18n::t_or_str("", "拼缝避让", "Shared Seam"),
                    pal.warning,
                    FontWeight::MEDIUM,
                )
            } else if let Some(act) = active_st.compact_action.clone() {
                let txt = if active_extra > 0 {
                    format!("{act} (+{active_extra})")
                } else {
                    act
                };
                (txt, pal.accent_text, FontWeight::SEMIBOLD)
            } else {
                (
                    i18n::t_or_str("", "未绑定", "Unbound"),
                    pal.text_muted,
                    FontWeight::MEDIUM,
                )
            };

        let status_legend_bar = h_dir()
            .w_full()
            .max_w(px(geo.stage_w.max(420.0)))
            .min_w_0()
            .mt(px(8.0))
            .px(px(12.0))
            .py(px(6.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            // 左侧：当前编辑热区简洁状态摘要
            .child(
                h_dir()
                    .min_w_0()
                    .items_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .size(px(6.5))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(pal.accent),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or_str("", "当前编辑：", "Editing:")),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(active_st.title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child("·"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(active_status_weight)
                            .text_color(active_status_color)
                            .child(active_status_text),
                    ),
            )
            // 右侧：清晰直观的两点图例（多屏拼缝避让生效时自动追加第三项）
            .child(
                h_dir()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(12.0))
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
                                .child(lucide_svg("unlink", 12.0).text_color(pal.warning))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or_str("", "拼缝避让", "Shared Seam")),
                                ),
                        )
                    }),
            );

        v_flex()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .py(px(4.0))
            .items_center()
            .child(monitor_mockup)
            .child(status_legend_bar)
            .when(hc_disabled || mon_is_disabled, |el| el.opacity(0.58))
    }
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
    use super::super::trigger_corners_model::HOT_TRIGGERS;
    use super::*;
    use crate::ui_primitives::{MONITOR_BEZEL_OUTER_RADIUS, MONITOR_BEZEL_PADDING};

    fn assert_all_eight_zones_valid_symmetric_and_disjoint(
        geo: &MonitorStageGeometry,
        label: &str,
    ) {
        let rects: Vec<(&'static str, StageRect)> = HOT_ZONES
            .iter()
            .map(|z| (z.key, geo.zone_hit_rect(z.key)))
            .collect();
        assert_eq!(rects.len(), 8, "{label}: must cover all 8 hot zones");

        // 1. 全部严格落在顶部工作区内（零缝隙贴边且绝不侵入底部 10px 任务栏或溢出边框）
        for &(key, r) in &rects {
            assert!(
                r.x >= -0.01
                    && r.y >= -0.01
                    && r.right() <= geo.stage_w + 0.01
                    && r.bottom() <= geo.usable_h + 0.01,
                "{label}: zone {key} rect {r:?} exceeds usable canvas ({}x{})",
                geo.stage_w,
                geo.usable_h,
            );
            assert!(
                r.w >= 56.0 && r.h >= 28.0,
                "{label}: zone {key} rect {r:?} below legible pocket/dock minimum"
            );
        }

        // 2. 8 热区两两严格零重叠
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

        // 3. 零缝隙贴边 + 像素级镜像对称校验
        let tl = geo.zone_hit_rect("topLeft");
        let tr = geo.zone_hit_rect("topRight");
        let bl = geo.zone_hit_rect("bottomLeft");
        let br = geo.zone_hit_rect("bottomRight");
        let te = geo.zone_hit_rect("topEdge");
        let be = geo.zone_hit_rect("bottomEdge");
        let le = geo.zone_hit_rect("leftEdge");
        let re = geo.zone_hit_rect("rightEdge");

        assert_eq!(tl.x, 0.0, "{label}: topLeft must sit flush on left bezel");
        assert_eq!(tl.y, 0.0, "{label}: topLeft must sit flush on top bezel");
        assert_eq!(tr.y, 0.0, "{label}: topRight must sit flush on top bezel");
        assert!(
            (tr.right() - geo.stage_w).abs() <= 0.01,
            "{label}: topRight must sit flush on right bezel"
        );
        assert_eq!(bl.x, 0.0, "{label}: bottomLeft must sit flush on left bezel");
        assert!(
            (bl.bottom() - geo.usable_h).abs() <= 0.01,
            "{label}: bottomLeft must sit flush on taskbar seam"
        );
        assert!(
            (br.right() - geo.stage_w).abs() <= 0.01 && (br.bottom() - geo.usable_h).abs() <= 0.01,
            "{label}: bottomRight must sit flush on right bezel & taskbar seam"
        );
        assert_eq!(te.y, 0.0, "{label}: topEdge must anchor flush on top bezel");
        assert!(
            (be.bottom() - geo.usable_h).abs() <= 0.01,
            "{label}: bottomEdge must anchor flush on taskbar seam"
        );
        assert_eq!(le.x, 0.0, "{label}: leftEdge must anchor flush on left bezel");
        assert!(
            (re.right() - geo.stage_w).abs() <= 0.01,
            "{label}: rightEdge must anchor flush on right bezel"
        );

        assert!(
            ((tl.x + tr.right()) - geo.stage_w).abs() <= 1.01,
            "{label}: topLeft/topRight not horizontally mirrored"
        );
        assert!(
            ((bl.x + br.right()) - geo.stage_w).abs() <= 1.01,
            "{label}: bottomLeft/bottomRight not horizontally mirrored"
        );
        assert!(
            ((le.x + re.right()) - geo.stage_w).abs() <= 1.01,
            "{label}: leftEdge/rightEdge not horizontally mirrored"
        );
        assert!(
            ((te.x + te.right()) - geo.stage_w).abs() <= 1.01,
            "{label}: topEdge not horizontally centered"
        );
        assert!(
            ((be.x + be.right()) - geo.stage_w).abs() <= 1.01,
            "{label}: bottomEdge not horizontally centered"
        );
        assert!(
            ((tl.y + bl.bottom()) - geo.usable_h).abs() <= 1.01,
            "{label}: topLeft/bottomLeft not vertically mirrored"
        );
        assert!(
            ((te.y + be.bottom()) - geo.usable_h).abs() <= 1.01,
            "{label}: topEdge/bottomEdge not vertically mirrored"
        );
        assert!(
            ((le.y + le.bottom()) - geo.usable_h).abs() <= 1.01,
            "{label}: leftEdge not vertically centered"
        );
        assert!(
            ((re.y + re.bottom()) - geo.usable_h).abs() <= 1.01,
            "{label}: rightEdge not vertically centered"
        );
        assert!(
            te.h <= tl.h && te.h >= 28.0 && be.h == te.h,
            "{label}: edge dock height should be balanced relative to corner pocket height"
        );

        // 4. 屏幕中心纯净留白区必须为正且与全部 8 热区不相交
        let center = geo.center_clear_rect();
        assert!(
            center.w >= 30.0 && center.h >= 36.0,
            "{label}: center breathing area too cramped: {center:?}"
        );
        for &(key, r) in &rects {
            assert!(
                !center.intersects(r),
                "{label}: center clear rect {center:?} intersects zone {key} ({r:?})"
            );
        }

        // 5. 常规横屏保证 65%+ 屏幕桌面留白（8 热区总槽位面积不超过 35%）
        if !geo.is_portrait && geo.stage_w >= 480.0 && geo.usable_h >= 240.0 {
            let total_screen = geo.stage_w * geo.usable_h;
            let total_zones: f32 = rects.iter().map(|(_, r)| r.area()).sum();
            let free_ratio = 1.0 - (total_zones / total_screen);
            assert!(
                free_ratio >= 0.65,
                "{label}: expected >=65% free canvas breathing space, got {:.1}%",
                free_ratio * 100.0
            );
        }
    }

    #[test]
    fn concentric_monitor_screen_radius_prevents_bezel_corner_bleed() {
        let g = compute_monitor_stage_geometry(3456, 2160, 560.0, 336.0);
        assert!(
            ((MONITOR_BEZEL_OUTER_RADIUS - MONITOR_BEZEL_PADDING) - MONITOR_SCREEN_INNER_RADIUS)
                .abs()
                < 0.001,
            "inner screen radius must be mathematically concentric with outer aluminum bezel"
        );
        assert_eq!(
            g.corner_outer_radius, MONITOR_SCREEN_INNER_RADIUS,
            "top corner pockets must hug the exact 7.5px concentric screen radius"
        );
        assert!(
            g.corner_inner_radius > g.corner_outer_radius,
            "inner quarter-arch should feel generous and sculptural"
        );
    }

    #[test]
    fn studio_display_geometry_covers_all_aspect_ratios_and_narrow_windows_without_overlap() {
        // 1. 16:10 高分屏（如 3456×2160）宽窗
        let g16_10 = compute_monitor_stage_geometry(3456, 2160, 560.0, 336.0);
        assert!(!g16_10.is_portrait);
        assert!((g16_10.aspect - 1.6).abs() < 0.01);
        assert!(g16_10.stage_w >= 500.0 && g16_10.stage_w <= 560.0);
        assert!(g16_10.stage_h >= 300.0 && g16_10.stage_h <= 336.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g16_10, "16:10 wide");

        // 2. 16:9 标准 QHD (2560×1440) 宽窗
        let g16_9 = compute_monitor_stage_geometry(2560, 1440, 560.0, 336.0);
        assert!(!g16_9.is_portrait);
        assert!((g16_9.aspect - 16.0 / 9.0).abs() < 0.01);
        assert!(
            g16_10.stage_h > g16_9.stage_h || g16_10.stage_w < g16_9.stage_w,
            "16:10 and 16:9 proportions should visibly differ"
        );
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g16_9, "16:9 wide");

        // 3. 21:9 带鱼屏 (3440×1440) 宽窗
        let g21_9 = compute_monitor_stage_geometry(3440, 1440, 560.0, 336.0);
        assert!(!g21_9.is_portrait);
        assert!((g21_9.aspect - 2.35).abs() < 0.001);
        assert!(
            g21_9.stage_h < g16_9.stage_h - 40.0,
            "21:9 ultrawide should be noticeably sleeker than 16:9"
        );
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g21_9, "21:9 ultrawide");

        // 4. 32:9 超宽带鱼屏 (5120×1440) 宽窗与窄窗
        let g32_9_wide = compute_monitor_stage_geometry(5120, 1440, 560.0, 336.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g32_9_wide, "32:9 wide");
        let g32_9_narrow = compute_monitor_stage_geometry(5120, 1440, 408.0, 256.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g32_9_narrow, "32:9 narrow");

        // 5. 4:3 传统屏 (1600×1200)
        let g4_3 = compute_monitor_stage_geometry(1600, 1200, 560.0, 336.0);
        assert!(!g4_3.is_portrait);
        assert!((g4_3.aspect - 4.0 / 3.0).abs() < 0.01);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g4_3, "4:3");

        // 6. 9:16 竖屏副屏 (1080×1920) 宽窗与窄窗
        let g9_16 = compute_monitor_stage_geometry(1080, 1920, 300.0, 392.0);
        assert!(g9_16.is_portrait);
        assert!(g9_16.stage_h > g9_16.stage_w);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g9_16, "9:16 portrait wide");

        let g9_16_narrow = compute_monitor_stage_geometry(1080, 1920, 264.0, 360.0);
        assert!(g9_16_narrow.is_portrait);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g9_16_narrow, "9:16 portrait narrow");

        // 7. 极端瘦高竖屏 (720×2400)
        let g_extreme_tall = compute_monitor_stage_geometry(720, 2400, 264.0, 360.0);
        assert!((g_extreme_tall.aspect - 0.62).abs() < 0.001);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g_extreme_tall, "extreme tall");

        // 8. 窄窗下的 16:10 / 16:9 / 极限小容器兜底
        let g16_10_narrow = compute_monitor_stage_geometry(3456, 2160, 408.0, 256.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g16_10_narrow, "16:10 narrow");

        let g16_9_narrow = compute_monitor_stage_geometry(1920, 1080, 408.0, 256.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g16_9_narrow, "16:9 narrow");

        let g_tiny = compute_monitor_stage_geometry(1920, 1080, 200.0, 120.0);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g_tiny, "tiny container floor");

        // 9. 无探测 (0, 0) 默认回退 16:10 (2560×1600)
        let g_fallback = compute_monitor_stage_geometry(0, 0, 560.0, 336.0);
        assert_eq!(g_fallback.stage_w, g16_10.stage_w);
        assert_eq!(g_fallback.stage_h, g16_10.stage_h);
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g_fallback, "fallback 16:10");
    }

    #[test]
    fn stage_and_trigger_lucide_icons_all_exist_in_embedded_assets() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        for trig in HOT_TRIGGERS {
            let path = t3k_icon_path(trig.icon);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "trigger '{}' icon '{}' missing from Tools3000Assets",
                trig.key,
                trig.icon
            );
        }
        for extra in ["unlink", "layers", "monitor"] {
            let path = t3k_icon_path(extra);
            assert!(
                Tools3000Assets.load(path.as_ref()).expect("load ok").is_some(),
                "stage icon '{}' missing from Tools3000Assets",
                extra
            );
        }
    }

    #[test]
    fn zone_capsule_tone_enforces_single_accent_focus_and_emerald_configured_semantics() {
        let pal = GpuiPalette::from_tokens(false, "sapphire");
        let base = ZoneVisualState {
            title: "左上角".into(),
            is_selected: false,
            is_hovered: false,
            is_shared_blocked: false,
            binding_count: 0,
            compact_action: None,
            tooltip_text: SharedString::from(""),
        };

        // 未选中 + 未配置：不使用主题色边框
        let idle = resolve_zone_capsule_tone(&base, pal);
        assert_ne!(idle.capsule_border, pal.accent);
        assert_eq!(idle.capsule_border_w, 1.0);

        // 未选中 + 已配置：翡翠绿指示点，不使用主题强调色抢焦
        let bound = resolve_zone_capsule_tone(
            &ZoneVisualState {
                binding_count: 1,
                compact_action: Some("区域截图".into()),
                ..base.clone()
            },
            pal,
        );
        assert_eq!(bound.indicator_color, pal.success);
        assert_ne!(bound.capsule_border, pal.accent);

        // 当前选中（无论未配置还是已配置）：唯一使用 pal.accent 描边与 1.5px 强调边框
        let selected_unbound = resolve_zone_capsule_tone(
            &ZoneVisualState {
                is_selected: true,
                ..base.clone()
            },
            pal,
        );
        assert_eq!(selected_unbound.capsule_border, pal.accent);
        assert_eq!(selected_unbound.capsule_border_w, 1.5);
        assert_eq!(selected_unbound.guide_stroke, pal.accent);

        let selected_bound = resolve_zone_capsule_tone(
            &ZoneVisualState {
                is_selected: true,
                binding_count: 2,
                compact_action: Some("呼出全局搜索".into()),
                ..base
            },
            pal,
        );
        assert_eq!(selected_bound.capsule_border, pal.accent);
        assert_eq!(selected_bound.indicator_color, pal.accent);
        assert_eq!(selected_bound.guide_stroke, pal.accent);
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
        assert_eq!(
            format_zone_compact_action_chip(&domains, &run),
            "notepad.exe"
        );

        let sh = ParsedHotCornerAction {
            kind: HotCornerActionKind::Shell,
            shell_cmd: "wt.exe -w 0".into(),
            ..ParsedHotCornerAction::none()
        };
        assert_eq!(format_zone_compact_action_chip(&domains, &sh), "wt.exe -w 0");
    }

    #[test]
    fn narrow_260px_container_never_overflows_stage_upper_bound() {
        let bezel_w = 10.0_f32;
        let container_max_w = 260.0_f32 - bezel_w; // 250px 内屏预算
        let g_land = compute_monitor_stage_geometry(1920, 1080, container_max_w, 336.0);
        assert!(
            g_land.stage_w <= container_max_w + 0.01,
            "landscape stage_w {} exceeded narrow container budget {}",
            g_land.stage_w,
            container_max_w
        );
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g_land, "narrow 260px landscape");

        let g_port = compute_monitor_stage_geometry(1080, 1920, container_max_w, 392.0);
        assert!(
            g_port.stage_w <= container_max_w + 0.01,
            "portrait stage_w {} exceeded narrow container budget {}",
            g_port.stage_w,
            container_max_w
        );
        assert_all_eight_zones_valid_symmetric_and_disjoint(&g_port, "narrow 260px portrait");
    }
}
