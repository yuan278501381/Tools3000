// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners_stage.rs — Studio Display 极简 8 热区可视化舞台
//
// 设计原则（macOS System Settings × Apple Studio Display × Linear 极简克制美学）：
//   1. 全站单一事实源机身：直接复用 `ui_primitives::aluminum_monitor_mockup`，与「窗口分屏」
//      共享超窄阳极氧化深钛铝框、极简金属支架底座、底部 10px Win11 任务栏指示条及规格铭牌；
//   2. 零视觉冗余、释放 70%+ 中心呼吸留白：彻底移除屏中遮挡白卡、屏外 8 条引线/飘散卡片、
//      假窗口框剪影以及单条绑定冗余数字 `1` 徽章与触发方式小图标；
//   3. 8 热区（4 角 + 4 边）像素级镜像对称内嵌屏幕安全内缘，数学严格保障 0 重叠：
//      - 未配置热区：轻透半透明微晶胶囊 + 简短方位名，悬停立刻柔和亮起；
//      - 已配置热区：纯净微晶浮层 + 翡翠绿微点 + 完整动作名（仅 `>=2` 规则显示 `+N`）；
//      - 当前编辑热区：全场唯一系统主题强调色（`pal.accent`）焦点（1.5px 描边 + 通透 tint
//        + 柔和主题光晕 + 2.5px 贴角光学 L 折角 / 贴边光学短条），彻底消除蓝绿混用歧义；
//   4. 完整兼容横屏 (16:10 / 16:9 / 4:3)、带鱼屏 (21:9 / 32:9)、竖屏 (9:16)、窄窗、
//      深浅双主题、6 大动态主题色、高 DPI 缩放与阿拉伯语 RTL 镜像。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::{linear_color_stop, linear_gradient, point, BoxShadow, Entity, Hsla};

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

/// 与 `ui_primitives::aluminum_monitor_mockup` 底部仿真 Win11 任务栏高度严格 1:1 对齐
const MONITOR_TASKBAR_H: f32 = 10.0;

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
    /// 8 热区外侧统一安全内边距
    pub(super) inset: f32,
    /// 贴角 L 折角 / 贴边光学短条与胶囊之间的轨道偏移
    pub(super) rail_offset: f32,
    /// 4 角精密 L 形光学折角臂长
    pub(super) corner_arm_w: f32,
    pub(super) corner_arm_h: f32,
    /// 上下 / 左右贴边精密光学短条长度
    pub(super) h_edge_bar_w: f32,
    pub(super) v_edge_bar_h: f32,
    /// 胶囊高度（8 热区统一视觉基准高度）
    pub(super) capsule_h: f32,
    /// 4 角命中槽位尺寸（完全镜像对称）
    pub(super) corner_w: f32,
    pub(super) corner_h: f32,
    /// 上下 2 边命中槽位水平起点与尺寸（水平绝对居中）
    pub(super) tb_edge_x: f32,
    pub(super) tb_edge_w: f32,
    pub(super) tb_edge_h: f32,
    /// 左右 2 边命中槽位垂直起点与尺寸（垂直绝对居中）
    pub(super) lr_edge_y: f32,
    pub(super) lr_edge_w: f32,
    pub(super) lr_edge_h: f32,
}

impl MonitorStageGeometry {
    /// 返回指定热区在屏幕工作区坐标系 `[0..stage_w] × [0..usable_h]` 内的精确安全槽位矩形
    pub(super) fn zone_hit_rect(&self, zone_key: &str) -> StageRect {
        match zone_key {
            "topLeft" => StageRect {
                x: self.inset,
                y: self.inset,
                w: self.corner_w,
                h: self.corner_h,
            },
            "topRight" => StageRect {
                x: self.stage_w - self.inset - self.corner_w,
                y: self.inset,
                w: self.corner_w,
                h: self.corner_h,
            },
            "bottomLeft" => StageRect {
                x: self.inset,
                y: self.usable_h - self.inset - self.corner_h,
                w: self.corner_w,
                h: self.corner_h,
            },
            "bottomRight" => StageRect {
                x: self.stage_w - self.inset - self.corner_w,
                y: self.usable_h - self.inset - self.corner_h,
                w: self.corner_w,
                h: self.corner_h,
            },
            "topEdge" => StageRect {
                x: self.tb_edge_x,
                y: self.inset,
                w: self.tb_edge_w,
                h: self.tb_edge_h,
            },
            "bottomEdge" => StageRect {
                x: self.tb_edge_x,
                y: self.usable_h - self.inset - self.tb_edge_h,
                w: self.tb_edge_w,
                h: self.tb_edge_h,
            },
            "leftEdge" => StageRect {
                x: self.inset,
                y: self.lr_edge_y,
                w: self.lr_edge_w,
                h: self.lr_edge_h,
            },
            "rightEdge" => StageRect {
                x: self.stage_w - self.inset - self.lr_edge_w,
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
        let left_bound = self.inset + self.lr_edge_w;
        let right_bound = self.stage_w - self.inset - self.lr_edge_w;
        let top_bound = self.inset + self.tb_edge_h;
        let bottom_bound = self.usable_h - self.inset - self.tb_edge_h;
        StageRect {
            x: left_bound,
            y: top_bound,
            w: (right_bound - left_bound).max(0.0),
            h: (bottom_bound - top_bound).max(0.0),
        }
    }
}

/// 纯函数：根据显示器真实物理分辨率与宿主容器尺寸预算，推导 Studio Display 舞台与 8 热区零重叠对称几何。
/// - 无探测（`monitor_w == 0 || monitor_h == 0`）默认按 `16:10 (2560×1600)` 呈现；
/// - 横屏宽高比优雅钳制在 `[1.25, 2.35]`（清晰区分 4:3 / 16:10 / 16:9 / 21:9 带鱼屏，同时避免 32:9 压扁）；
/// - 竖屏宽高比优雅钳制在 `[0.62, 0.85]`（自然收窄拉高，并保障横向 3 热区零重叠）；
/// - 8 热区全部严格落在 `aluminum_monitor_mockup` 顶部可用画布 `[0..stage_w] × [0..usable_h]` 内且像素级镜像对称。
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

    let safe_max_w = container_max_w.max(if is_portrait { 232.0 } else { 320.0 });
    let safe_max_h = container_max_h.max(if is_portrait { 300.0 } else { 184.0 });

    let mut w = safe_max_w;
    let mut h = w / aspect;
    if h > safe_max_h {
        h = safe_max_h;
        w = h * aspect;
    }

    // 保障在极限小容器下仍维持最小可读、零重叠的安全舞台尺寸
    let stage_w = w.round().max(if is_portrait { 232.0 } else { 320.0 });
    let stage_h = h.round().max(if is_portrait { 300.0 } else { 184.0 });
    let usable_h = (stage_h - MONITOR_TASKBAR_H).max(60.0);

    let is_compact = is_portrait || stage_w < 430.0 || usable_h < 200.0;
    let inset: f32 = if is_compact { 6.0 } else { 8.0 };
    let rail_offset: f32 = if is_compact { 4.5 } else { 5.5 };

    let gap_x = if is_portrait {
        6.0
    } else {
        (stage_w * 0.020).clamp(6.0, 12.0).round()
    };
    let gap_y = (usable_h * 0.032).clamp(6.0, 12.0).round();

    // 顶排（左上角/上边缘/右上角）与底排（左下角/下边缘/右下角）保持 100% 统一基线高度
    let capsule_h: f32 = if usable_h >= 240.0 {
        31.0
    } else if usable_h >= 196.0 {
        29.0
    } else {
        28.0
    };
    let corner_h = (capsule_h + rail_offset).ceil();
    let tb_edge_h = corner_h;

    // 水平可用净宽：严格保证 2*corner_w + tb_edge_w + 2*gap_x <= stage_w - 2*inset
    let avail_x = (stage_w - 2.0 * inset - 2.0 * gap_x).max(180.0);
    let corner_w = (avail_x * 0.34).min(176.0).floor().max(60.0);
    let max_tb_w = (avail_x - 2.0 * corner_w).floor().max(56.0);
    let tb_edge_w = max_tb_w.min(176.0);
    let tb_edge_x = ((stage_w - tb_edge_w) * 0.5).floor();

    // 中排左右边缘：垂直绝对居中夹在上下角之间，且中央保留宽裕纯净桌面呼吸通道
    let mid_avail_h = (usable_h - 2.0 * (inset + corner_h + gap_y)).max(capsule_h);
    let lr_edge_h = corner_h.min(mid_avail_h).floor();
    let lr_edge_y = ((usable_h - lr_edge_h) * 0.5).floor();

    let center_min_clear_w = if is_portrait {
        (stage_w * 0.16).max(32.0)
    } else {
        (stage_w * 0.34).max(104.0)
    };
    let max_lr_w = ((stage_w - 2.0 * inset - center_min_clear_w) * 0.5)
        .floor()
        .max(60.0);
    let lr_edge_w = (stage_w * 0.28).clamp(60.0, 152.0).min(max_lr_w).floor();

    // 精密贴角 L 折角与贴边短光条尺寸
    let corner_arm_w = if is_compact { 14.0 } else { 18.0 };
    let corner_arm_h = if is_compact { 12.0 } else { 15.0 };
    let h_edge_bar_w = (tb_edge_w * 0.30).clamp(24.0, 42.0).round();
    let v_edge_bar_h = (lr_edge_h * 0.58).clamp(18.0, 26.0).round();

    MonitorStageGeometry {
        raw_aspect,
        aspect,
        is_portrait,
        is_compact,
        stage_w,
        stage_h,
        usable_h,
        inset,
        rail_offset,
        corner_arm_w,
        corner_arm_h,
        h_edge_bar_w,
        v_edge_bar_h,
        capsule_h,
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

/// 精简动作短文本（用于热区胶囊与底座状态摘要，去除冗余类型前缀确保动作名称完整呈现）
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

/// 单个热区的渲染快照（驱动屏内胶囊、贴边光学折角与下方状态条）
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

/// 单个热区胶囊与贴角/贴边光学线的单一事实源视觉色板
struct ZoneCapsuleTone {
    /// 胶囊填充底色
    capsule_bg: Hsla,
    /// 胶囊边框色
    capsule_border: Hsla,
    /// 胶囊边框粗细（选中态 1.5px，其余 1.0px）
    capsule_border_w: f32,
    /// 胶囊浮层阴影（选中态主题柔和光晕 / 已配置态轻盈实影 / 静默态无阴影）
    capsule_shadows: Vec<BoxShadow>,
    /// 胶囊主文本色
    label_color: Hsla,
    /// 左侧状态微点或禁用图标色
    indicator_color: Hsla,
    /// `+N` 多规则微标底色与字色
    extra_bg: Hsla,
    extra_fg: Hsla,
    /// 贴角 L 折角 / 贴边光学短条实色与柔和光晕
    guide_stroke: Hsla,
    guide_glow: Option<Hsla>,
    guide_thick: f32,
}

/// 统一语义色彩解析：
/// - `Selected`：全场唯一使用 `pal.accent` 主题强调色，一眼锁定当前编辑焦点；
/// - `SharedBlocked`：清晰克制的禁用灰态 + `unlink` 微标；
/// - `Configured`：纯净微晶浮层 + 翡翠绿微点语义（不混用主题蓝）；
/// - `Idle`：轻透半透明微晶胶囊，悬停立刻柔和点亮提示可点击配置。
fn resolve_zone_capsule_tone(st: &ZoneVisualState, pal: GpuiPalette) -> ZoneCapsuleTone {
    let success_hex = if pal.dark { 0x34D399 } else { 0x10B981 };

    // 1. 当前编辑焦点（唯一主题强调色焦点）
    if st.is_selected {
        let bg = if pal.dark {
            hex_alpha(pal.accent_hex, 0x26)
        } else {
            // 浅色下在纯净白之上叠加轻盈主题 tint，确保高对比且通透不发脏
            calibrated_rgb(0xFFFFFF)
        };
        let shadows = vec![
            BoxShadow {
                color: hex_alpha(pal.accent_hex, if pal.dark { 0x44 } else { 0x2A }),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(10.0),
                spread_radius: px(-1.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.30 } else { 0.06 }),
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
            guide_glow: Some(hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x30 })),
            guide_thick: 2.5,
        };
    }

    // 2. 跨屏共享边界被 `ignore_shared_edges` 屏蔽的禁用灰态
    if st.is_shared_blocked {
        return ZoneCapsuleTone {
            capsule_bg: if st.is_hovered {
                hex_alpha(0xF59E0B, if pal.dark { 0x1A } else { 0x12 })
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.035)
            } else {
                hex_alpha(0x64748B, 0x10)
            },
            capsule_border: if st.is_hovered {
                hex_alpha(0xF59E0B, 0x68)
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.10)
            } else {
                hex_alpha(0x64748B, 0x22)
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
                hsla(0.0, 0.0, 1.0, 0.14)
            } else {
                hex_alpha(0x64748B, 0x24)
            },
            guide_glow: None,
            guide_thick: 1.5,
        };
    }

    // 3. 已配置但未选中：纯净微晶浮层 + 翡翠绿微点语义
    if st.configured() {
        let shadows = vec![
            BoxShadow {
                color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.34 } else { 0.08 }),
                offset: point(px(0.0), px(2.0)),
                blur_radius: px(if st.is_hovered { 8.0 } else { 6.0 }),
                spread_radius: px(-1.0),
                inset: false,
            },
            BoxShadow {
                color: hsla(0.0, 0.0, 1.0, if pal.dark { 0.08 } else { 0.85 }),
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
        ];
        return ZoneCapsuleTone {
            capsule_bg: if pal.dark {
                if st.is_hovered {
                    hex_alpha(0x253047, 0xF2)
                } else {
                    hex_alpha(0x1E2638, 0xE8)
                }
            } else if st.is_hovered {
                calibrated_rgb(0xFFFFFF)
            } else {
                hex_alpha(0xFFFFFF, 0xF4)
            },
            capsule_border: if st.is_hovered {
                hex_alpha(success_hex, if pal.dark { 0x99 } else { 0x88 })
            } else if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.14)
            } else {
                hex_alpha(0x0F172A, 0x16)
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
                hex_alpha(success_hex, if pal.dark { 0x88 } else { 0x7A })
            },
            guide_glow: st
                .is_hovered
                .then(|| hex_alpha(success_hex, if pal.dark { 0x36 } else { 0x22 })),
            guide_thick: 2.0,
        };
    }

    // 4. 未配置热区：悬停立刻柔和亮起，静默态克制半透微晶胶囊
    if st.is_hovered {
        let shadows = vec![BoxShadow {
            color: hsla(0.0, 0.0, 0.0, if pal.dark { 0.26 } else { 0.06 }),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(6.0),
            spread_radius: px(-1.0),
            inset: false,
        }];
        return ZoneCapsuleTone {
            capsule_bg: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.10)
            } else {
                hex_alpha(0xFFFFFF, 0xE6)
            },
            capsule_border: if pal.dark {
                hsla(0.0, 0.0, 1.0, 0.28)
            } else {
                hex_alpha(0x334155, 0x38)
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
                hex_alpha(0x334155, 0x52)
            },
            guide_glow: None,
            guide_thick: 2.0,
        };
    }

    ZoneCapsuleTone {
        capsule_bg: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.045)
        } else {
            hsla(0.0, 0.0, 1.0, 0.56)
        },
        capsule_border: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.11)
        } else {
            hex_alpha(0x334155, 0x1A)
        },
        capsule_border_w: 1.0,
        capsule_shadows: Vec::new(),
        label_color: pal.text_muted,
        indicator_color: pal.text_muted,
        extra_bg: pal.wash,
        extra_fg: pal.text_muted,
        guide_stroke: if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.16)
        } else {
            hex_alpha(0x475569, 0x26)
        },
        guide_glow: None,
        guide_thick: 1.5,
    }
}

/// 纯净双主题桌面壁纸底色渐变（浅色通透柔白微蓝 / 深色深空曜石柔光，零假窗口框干扰）
fn desktop_canvas_base_gradient(pal: GpuiPalette) -> gpui_kit::Background {
    let (a, b) = if pal.dark {
        (calibrated_rgb(0x111724), calibrated_rgb(0x172033))
    } else {
        (calibrated_rgb(0xF8FAFD), calibrated_rgb(0xEBF1FA))
    };
    linear_gradient(148.0, linear_color_stop(a, 0.0), linear_color_stop(b, 1.0))
}

/// 极克制左上方主题色微光氛围层
fn desktop_canvas_accent_mist(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = hex_alpha(pal.accent_hex, if pal.dark { 0x1E } else { 0x12 });
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(135.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.56))
}

/// 极克制右下方清冷柔和微雾层
fn desktop_canvas_secondary_mist(pal: GpuiPalette) -> gpui_kit::Background {
    let glow = if pal.dark {
        hex_alpha(0x38BDF8, 0x14)
    } else {
        hex_alpha(0x6366F1, 0x0E)
    };
    let clear = hsla(0.0, 0.0, 0.0, 0.0);
    linear_gradient(318.0, linear_color_stop(glow, 0.0), linear_color_stop(clear, 0.52))
}

impl SettingsAppView {
    /// 渲染「触发角与贴边」Studio Display 极简 8 热区可视化舞台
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
        let (max_w, max_h) = match (is_narrow, is_portrait_ref) {
            (false, false) => (560.0, 336.0),
            (false, true) => (300.0, 392.0),
            (true, false) => (408.0, 256.0),
            (true, true) => (264.0, 360.0),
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

        // 构造热区微晶胶囊本体（严格遵守字号 >= 12px、字重 >= 500、零 Emoji、仅 >=2 规则显 `+N`）
        let build_zone_capsule = |st: &ZoneVisualState, tone: &ZoneCapsuleTone| -> Div {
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
            let pad_x = if geo.is_compact { 7.0 } else { 10.0 };

            let mut capsule = div()
                .relative()
                .h(px(geo.capsule_h))
                .max_w_full()
                .px(px(pad_x))
                .rounded(px(8.0))
                .overflow_hidden()
                .bg(tone.capsule_bg)
                .border(px(tone.capsule_border_w))
                .border_color(tone.capsule_border)
                .flex()
                .items_center()
                .justify_center()
                .when(!tone.capsule_shadows.is_empty(), |d| {
                    d.shadow(tone.capsule_shadows.clone())
                });

            // 浅色选中态叠加极淡主题通透 tint 层，呈现纯粹微晶玻璃焦点感
            if st.is_selected && !pal.dark {
                capsule = capsule.child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hex_alpha(pal.accent_hex, 0x12)),
                );
            }

            let content = h_dir()
                .relative()
                .min_w_0()
                .max_w_full()
                .items_center()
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
                });

            capsule.child(content)
        };

        // ── 1. 4 个屏幕角落：贴角精密光学 L 折角 + 镜像对称内嵌微晶胶囊 ──
        let render_corner = |zkey: &'static str, cx: &mut Context<Self>| -> Stateful<Div> {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = matches!(zkey, "topLeft" | "topRight");
            let is_left = matches!(zkey, "topLeft" | "bottomLeft");

            let mut slot = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .when(is_left, |d| d.justify_start().pl(px(geo.rail_offset)))
                .when(!is_left, |d| d.justify_end().pr(px(geo.rail_offset)))
                .when(is_top, |d| d.items_start().pt(px(geo.rail_offset)))
                .when(!is_top, |d| d.items_end().pb(px(geo.rail_offset)))
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.58)
                });

            slot = attach_zone_interactions(slot, zkey, st.tooltip_text.clone(), cx);

            // 贴角精密光学 L 折角柔光层（选中态/已配置悬停态）
            if let Some(glow) = tone.guide_glow {
                let glow_thick = tone.guide_thick + 3.0;
                let mut h_glow = div()
                    .absolute()
                    .w(px(geo.corner_arm_w + 2.0))
                    .h(px(glow_thick))
                    .rounded(px(99.0))
                    .bg(glow);
                let mut v_glow = div()
                    .absolute()
                    .w(px(glow_thick))
                    .h(px(geo.corner_arm_h + 2.0))
                    .rounded(px(99.0))
                    .bg(glow);
                h_glow = if is_top { h_glow.top_0() } else { h_glow.bottom_0() };
                h_glow = if is_left { h_glow.left_0() } else { h_glow.right_0() };
                v_glow = if is_top { v_glow.top_0() } else { v_glow.bottom_0() };
                v_glow = if is_left { v_glow.left_0() } else { v_glow.right_0() };
                slot = slot.child(h_glow).child(v_glow);
            }

            // 贴角精密 2px 光学 L 折角双臂
            let mut h_arm = div()
                .absolute()
                .w(px(geo.corner_arm_w))
                .h(px(tone.guide_thick))
                .rounded(px(99.0))
                .bg(tone.guide_stroke);
            let mut v_arm = div()
                .absolute()
                .w(px(tone.guide_thick))
                .h(px(geo.corner_arm_h))
                .rounded(px(99.0))
                .bg(tone.guide_stroke);
            h_arm = if is_top { h_arm.top_0() } else { h_arm.bottom_0() };
            h_arm = if is_left { h_arm.left_0() } else { h_arm.right_0() };
            v_arm = if is_top { v_arm.top_0() } else { v_arm.bottom_0() };
            v_arm = if is_left { v_arm.left_0() } else { v_arm.right_0() };

            slot.child(h_arm)
                .child(v_arm)
                .child(build_zone_capsule(&st, &tone))
        };

        // ── 2. 上下 2 条边缘：居中精密水平光学短条 + 镜像对称内嵌微晶胶囊 ──
        let render_h_edge = |zkey: &'static str, cx: &mut Context<Self>| -> Stateful<Div> {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_top = zkey == "topEdge";
            let bar_left = ((rect.w - geo.h_edge_bar_w) * 0.5).round();

            let mut slot = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .justify_center()
                .when(is_top, |d| d.items_start().pt(px(geo.rail_offset)))
                .when(!is_top, |d| d.items_end().pb(px(geo.rail_offset)))
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.58)
                });

            slot = attach_zone_interactions(slot, zkey, st.tooltip_text.clone(), cx);

            if let Some(glow) = tone.guide_glow {
                let mut bar_glow = div()
                    .absolute()
                    .left(px(bar_left - 2.0))
                    .w(px(geo.h_edge_bar_w + 4.0))
                    .h(px(tone.guide_thick + 3.0))
                    .rounded(px(99.0))
                    .bg(glow);
                bar_glow = if is_top {
                    bar_glow.top_0()
                } else {
                    bar_glow.bottom_0()
                };
                slot = slot.child(bar_glow);
            }

            let mut bar = div()
                .absolute()
                .left(px(bar_left))
                .w(px(geo.h_edge_bar_w))
                .h(px(tone.guide_thick))
                .rounded(px(99.0))
                .bg(tone.guide_stroke);
            bar = if is_top { bar.top_0() } else { bar.bottom_0() };

            slot.child(bar).child(build_zone_capsule(&st, &tone))
        };

        // ── 3. 左右 2 条边缘：垂直居中精密光学短条 + 镜像对称内嵌微晶胶囊（物理左右免疫 RTL 反转） ──
        let render_v_edge = |zkey: &'static str, cx: &mut Context<Self>| -> Stateful<Div> {
            let st = build_zone_state(zkey);
            let tone = resolve_zone_capsule_tone(&st, pal);
            let rect = geo.zone_hit_rect(zkey);
            let is_left = zkey == "leftEdge";
            let bar_top = ((rect.h - geo.v_edge_bar_h) * 0.5).round();

            let mut slot = div()
                .id(SharedString::from(format!("hc-zone-{zkey}")))
                .absolute()
                .left(px(rect.x))
                .top(px(rect.y))
                .w(px(rect.w))
                .h(px(rect.h))
                .flex()
                .flex_row()
                .items_center()
                .when(is_left, |d| d.justify_start().pl(px(geo.rail_offset)))
                .when(!is_left, |d| d.justify_end().pr(px(geo.rail_offset)))
                .when(st.is_shared_blocked && !st.is_selected && !st.is_hovered, |d| {
                    d.opacity(0.58)
                });

            slot = attach_zone_interactions(slot, zkey, st.tooltip_text.clone(), cx);

            if let Some(glow) = tone.guide_glow {
                let mut bar_glow = div()
                    .absolute()
                    .top(px(bar_top - 2.0))
                    .w(px(tone.guide_thick + 3.0))
                    .h(px(geo.v_edge_bar_h + 4.0))
                    .rounded(px(99.0))
                    .bg(glow);
                bar_glow = if is_left {
                    bar_glow.left_0()
                } else {
                    bar_glow.right_0()
                };
                slot = slot.child(bar_glow);
            }

            let mut bar = div()
                .absolute()
                .top(px(bar_top))
                .w(px(tone.guide_thick))
                .h(px(geo.v_edge_bar_h))
                .rounded(px(99.0))
                .bg(tone.guide_stroke);
            bar = if is_left { bar.left_0() } else { bar.right_0() };

            slot.child(bar).child(build_zone_capsule(&st, &tone))
        };

        // ── 4. 屏内纯净桌面画布（零中央白卡 / 零假窗口框，由 aluminum_monitor_mockup 自带底部 10px 任务栏） ──
        let inner_canvas = div()
            .relative()
            .w(px(geo.stage_w))
            .h(px(geo.usable_h))
            .overflow_hidden()
            .bg(desktop_canvas_base_gradient(pal))
            .child(div().absolute().inset_0().bg(desktop_canvas_accent_mist(pal)))
            .child(
                div()
                    .absolute()
                    .inset_0()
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

    fn assert_all_eight_zones_valid_symmetric_and_disjoint(
        geo: &MonitorStageGeometry,
        label: &str,
    ) {
        let rects: Vec<(&'static str, StageRect)> = HOT_ZONES
            .iter()
            .map(|z| (z.key, geo.zone_hit_rect(z.key)))
            .collect();
        assert_eq!(rects.len(), 8, "{label}: must cover all 8 hot zones");

        // 1. 全部严格落在顶部工作区安全内边距内（绝不侵入底部 10px 任务栏或溢出边框）
        for &(key, r) in &rects {
            assert!(
                r.x >= geo.inset - 0.01
                    && r.y >= geo.inset - 0.01
                    && r.right() <= geo.stage_w - geo.inset + 0.01
                    && r.bottom() <= geo.usable_h - geo.inset + 0.01,
                "{label}: zone {key} rect {r:?} exceeds usable safe area ({}x{}, inset={})",
                geo.stage_w,
                geo.usable_h,
                geo.inset
            );
            assert!(
                r.w >= 56.0 && r.h >= 28.0,
                "{label}: zone {key} rect {r:?} below legible capsule minimum"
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

        // 3. 像素级镜像对称校验（左右镜像 + 上下镜像，允许 floor 产生的 <= 1px 整数对齐误差）
        let tl = geo.zone_hit_rect("topLeft");
        let tr = geo.zone_hit_rect("topRight");
        let bl = geo.zone_hit_rect("bottomLeft");
        let br = geo.zone_hit_rect("bottomRight");
        let te = geo.zone_hit_rect("topEdge");
        let be = geo.zone_hit_rect("bottomEdge");
        let le = geo.zone_hit_rect("leftEdge");
        let re = geo.zone_hit_rect("rightEdge");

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
        assert_eq!(tl.h, te.h, "{label}: top row corners and edge must align in height");
        assert_eq!(bl.h, be.h, "{label}: bottom row corners and edge must align in height");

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
}
