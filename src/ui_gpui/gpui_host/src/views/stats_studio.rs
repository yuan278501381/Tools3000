// ─────────────────────────────────────────────────────────────────────────────
// stats_studio.rs — Tools3000 世界级按键统计工作台 & CNC 3D 机械键盘热力图引擎
//
// 核心工业设计与工程亮点：
//   1. 满宽自适应 CNC 双层铝壳 + 凹槽定位板 + 0.00px 绝对齐边（F 排自动解算 2:1:1 组距）；
//   2. 3D 双色注塑 PBT 物理键帽：3px 立体厚壁 + 顶面微弧釉光 + Alpha/Mod 双色分阶 +
//      F/J/Num5 盲打定位凸条 + 键帽内联敲击计数直显 + 硬件 NUM/CAPS/SCR 微发光灯牌；
//   3. 3 套 100% 不透明广色域 ICC 校准热力光谱（雅韵主题 / 紫焰霓虹 / 光学热感），
//      杜绝半透明叠灰发脏与彩虹拼盘冲突；
//   4. 双向联动交互：点击任意键帽或 Top 10 排行项同步锁定高亮并展开单键透视仪表条；
//   5. 0.00px 槽位同轴平滑面积趋势图 + 实时垂直准星引导线 + 标题实时详读（彻底消除大块矩形染块）。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, fill, hsla, linear_color_stop, linear_gradient, point, px, rgb, size, AnyElement,
    Bounds, BoxShadow, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, PathBuilder, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc_fire_and_forget;

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{
    cached_mono_font_family, calibrate_srgb_hsla, hex_alpha, GpuiPalette,
};
use crate::ui_primitives::{
    elevated_card, segmented_item, segmented_track, BTN_H_COMPACT, R_CHIP, R_CONTROL,
};

use super::{fmt_bilingual, std_button, t3k_btn_icon, SettingsAppView};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 数据模型与键盘物理规格常量（SSOT）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
pub(super) struct StatsAggregate {
    pub period_keys: u64,
    pub left_clicks: u64,
    pub right_clicks: u64,
    pub mouse_distance_px: f64,
    pub scrolls: u64,
    pub vk_counts: HashMap<u32, u64>,
}

#[derive(Clone, Debug)]
pub(super) struct TrendBarPoint {
    pub axis_label: String,
    pub tooltip_title: String,
    pub keys: u64,
    pub clicks: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum KeyRole {
    Alpha,
    Modifier,
}

#[derive(Clone, Copy)]
struct KeyCapSpec {
    label: &'static str,
    full_name: &'static str,
    vks: &'static [u32],
    units: f32,
    role: KeyRole,
    homing: bool,
}

const fn kcap(
    label: &'static str,
    full_name: &'static str,
    vks: &'static [u32],
    units: f32,
    role: KeyRole,
    homing: bool,
) -> KeyCapSpec {
    KeyCapSpec {
        label,
        full_name,
        vks,
        units,
        role,
        homing,
    }
}

const KB_F_ESC: KeyCapSpec = kcap("Esc", "Escape", &[0x1B], 1.0, KeyRole::Modifier, false);
const KB_F_G1: &[KeyCapSpec] = &[
    kcap("F1", "F1", &[0x70], 1.0, KeyRole::Alpha, false),
    kcap("F2", "F2", &[0x71], 1.0, KeyRole::Alpha, false),
    kcap("F3", "F3", &[0x72], 1.0, KeyRole::Alpha, false),
    kcap("F4", "F4", &[0x73], 1.0, KeyRole::Alpha, false),
];
const KB_F_G2: &[KeyCapSpec] = &[
    kcap("F5", "F5", &[0x74], 1.0, KeyRole::Modifier, false),
    kcap("F6", "F6", &[0x75], 1.0, KeyRole::Modifier, false),
    kcap("F7", "F7", &[0x76], 1.0, KeyRole::Modifier, false),
    kcap("F8", "F8", &[0x77], 1.0, KeyRole::Modifier, false),
];
const KB_F_G3: &[KeyCapSpec] = &[
    kcap("F9", "F9", &[0x78], 1.0, KeyRole::Alpha, false),
    kcap("F10", "F10", &[0x79], 1.0, KeyRole::Alpha, false),
    kcap("F11", "F11", &[0x7A], 1.0, KeyRole::Alpha, false),
    kcap("F12", "F12", &[0x7B], 1.0, KeyRole::Alpha, false),
];

const KB_MAIN_ALPHA_ROWS: &[&[KeyCapSpec]] = &[
    // Row 1: Numbers (15.0u)
    &[
        kcap("`", "Backquote", &[0xC0], 1.0, KeyRole::Alpha, false),
        kcap("1", "1", &[0x31], 1.0, KeyRole::Alpha, false),
        kcap("2", "2", &[0x32], 1.0, KeyRole::Alpha, false),
        kcap("3", "3", &[0x33], 1.0, KeyRole::Alpha, false),
        kcap("4", "4", &[0x34], 1.0, KeyRole::Alpha, false),
        kcap("5", "5", &[0x35], 1.0, KeyRole::Alpha, false),
        kcap("6", "6", &[0x36], 1.0, KeyRole::Alpha, false),
        kcap("7", "7", &[0x37], 1.0, KeyRole::Alpha, false),
        kcap("8", "8", &[0x38], 1.0, KeyRole::Alpha, false),
        kcap("9", "9", &[0x39], 1.0, KeyRole::Alpha, false),
        kcap("0", "0", &[0x30], 1.0, KeyRole::Alpha, false),
        kcap("-", "Minus", &[0xBD], 1.0, KeyRole::Alpha, false),
        kcap("=", "Equals", &[0xBB], 1.0, KeyRole::Alpha, false),
        kcap("Bksp", "Backspace", &[0x08], 2.0, KeyRole::Modifier, false),
    ],
    // Row 2: QWERTY (15.0u)
    &[
        kcap("Tab", "Tab", &[0x09], 1.5, KeyRole::Modifier, false),
        kcap("Q", "Q", &[0x51], 1.0, KeyRole::Alpha, false),
        kcap("W", "W", &[0x57], 1.0, KeyRole::Alpha, false),
        kcap("E", "E", &[0x45], 1.0, KeyRole::Alpha, false),
        kcap("R", "R", &[0x52], 1.0, KeyRole::Alpha, false),
        kcap("T", "T", &[0x54], 1.0, KeyRole::Alpha, false),
        kcap("Y", "Y", &[0x59], 1.0, KeyRole::Alpha, false),
        kcap("U", "U", &[0x55], 1.0, KeyRole::Alpha, false),
        kcap("I", "I", &[0x49], 1.0, KeyRole::Alpha, false),
        kcap("O", "O", &[0x4F], 1.0, KeyRole::Alpha, false),
        kcap("P", "P", &[0x50], 1.0, KeyRole::Alpha, false),
        kcap("[", "Left Bracket", &[0xDB], 1.0, KeyRole::Alpha, false),
        kcap("]", "Right Bracket", &[0xDD], 1.0, KeyRole::Alpha, false),
        kcap("\\", "Backslash", &[0xDC], 1.5, KeyRole::Modifier, false),
    ],
    // Row 3: ASDF (15.0u)
    &[
        kcap("Caps", "Caps Lock", &[0x14], 1.75, KeyRole::Modifier, false),
        kcap("A", "A", &[0x41], 1.0, KeyRole::Alpha, false),
        kcap("S", "S", &[0x53], 1.0, KeyRole::Alpha, false),
        kcap("D", "D", &[0x44], 1.0, KeyRole::Alpha, false),
        kcap("F", "F", &[0x46], 1.0, KeyRole::Alpha, true),
        kcap("G", "G", &[0x47], 1.0, KeyRole::Alpha, false),
        kcap("H", "H", &[0x48], 1.0, KeyRole::Alpha, false),
        kcap("J", "J", &[0x4A], 1.0, KeyRole::Alpha, true),
        kcap("K", "K", &[0x4B], 1.0, KeyRole::Alpha, false),
        kcap("L", "L", &[0x4C], 1.0, KeyRole::Alpha, false),
        kcap(";", "Semicolon", &[0xBA], 1.0, KeyRole::Alpha, false),
        kcap("'", "Quote", &[0xDE], 1.0, KeyRole::Alpha, false),
        kcap("Enter", "Enter", &[0x0D], 2.25, KeyRole::Modifier, false),
    ],
    // Row 4: ZXCV (15.0u)
    &[
        kcap("Shift", "Left Shift", &[0xA0, 0x10], 2.25, KeyRole::Modifier, false),
        kcap("Z", "Z", &[0x5A], 1.0, KeyRole::Alpha, false),
        kcap("X", "X", &[0x58], 1.0, KeyRole::Alpha, false),
        kcap("C", "C", &[0x43], 1.0, KeyRole::Alpha, false),
        kcap("V", "V", &[0x56], 1.0, KeyRole::Alpha, false),
        kcap("B", "B", &[0x42], 1.0, KeyRole::Alpha, false),
        kcap("N", "N", &[0x4E], 1.0, KeyRole::Alpha, false),
        kcap("M", "M", &[0x4D], 1.0, KeyRole::Alpha, false),
        kcap(",", "Comma", &[0xBC], 1.0, KeyRole::Alpha, false),
        kcap(".", "Period", &[0xBE], 1.0, KeyRole::Alpha, false),
        kcap("/", "Slash", &[0xBF], 1.0, KeyRole::Alpha, false),
        kcap("Shift", "Right Shift", &[0xA1], 2.75, KeyRole::Modifier, false),
    ],
    // Row 5: Bottom (15.0u)
    &[
        kcap("Ctrl", "Left Ctrl", &[0xA2, 0x11], 1.25, KeyRole::Modifier, false),
        kcap("Win", "Left Win", &[0x5B], 1.25, KeyRole::Modifier, false),
        kcap("Alt", "Left Alt", &[0xA4, 0x12], 1.25, KeyRole::Modifier, false),
        kcap("Space", "Space", &[0x20], 6.25, KeyRole::Alpha, false),
        kcap("Alt", "Right Alt", &[0xA5], 1.25, KeyRole::Modifier, false),
        kcap("Win", "Right Win", &[0x5C], 1.25, KeyRole::Modifier, false),
        kcap("Menu", "Menu", &[0x5D], 1.25, KeyRole::Modifier, false),
        kcap("Ctrl", "Right Ctrl", &[0xA3], 1.25, KeyRole::Modifier, false),
    ],
];

const KB_NAV_SYS_ROW: &[KeyCapSpec] = &[
    kcap("Prt", "Print Screen", &[0x2C], 1.0, KeyRole::Modifier, false),
    kcap("Scr", "Scroll Lock", &[0x91], 1.0, KeyRole::Modifier, false),
    kcap("Pau", "Pause", &[0x13], 1.0, KeyRole::Modifier, false),
];

const KB_NAV_EDIT_ROWS: &[&[KeyCapSpec]] = &[
    &[
        kcap("Ins", "Insert", &[0x2D], 1.0, KeyRole::Modifier, false),
        kcap("Home", "Home", &[0x24], 1.0, KeyRole::Modifier, false),
        kcap("PgUp", "Page Up", &[0x21], 1.0, KeyRole::Modifier, false),
    ],
    &[
        kcap("Del", "Delete", &[0x2E], 1.0, KeyRole::Modifier, false),
        kcap("End", "End", &[0x23], 1.0, KeyRole::Modifier, false),
        kcap("PgDn", "Page Down", &[0x22], 1.0, KeyRole::Modifier, false),
    ],
];

const KB_NAV_ARROW_UP: KeyCapSpec = kcap("↑", "Up Arrow", &[0x26], 1.0, KeyRole::Modifier, false);
const KB_NAV_ARROW_LEFT: KeyCapSpec = kcap("←", "Left Arrow", &[0x25], 1.0, KeyRole::Modifier, false);
const KB_NAV_ARROW_DOWN: KeyCapSpec = kcap("↓", "Down Arrow", &[0x28], 1.0, KeyRole::Modifier, false);
const KB_NAV_ARROW_RIGHT: KeyCapSpec = kcap("→", "Right Arrow", &[0x27], 1.0, KeyRole::Modifier, false);

const KB_NAV_ARROW_ALL: &[KeyCapSpec] = &[
    KB_NAV_ARROW_UP,
    KB_NAV_ARROW_LEFT,
    KB_NAV_ARROW_DOWN,
    KB_NAV_ARROW_RIGHT,
];

const KB_NUMPAD_ROW1: &[KeyCapSpec] = &[
    kcap("Num", "Num Lock", &[0x90], 1.0, KeyRole::Modifier, false),
    kcap("/", "Numpad /", &[0x6F], 1.0, KeyRole::Modifier, false),
    kcap("*", "Numpad *", &[0x6A], 1.0, KeyRole::Modifier, false),
    kcap("-", "Numpad -", &[0x6D], 1.0, KeyRole::Modifier, false),
];

const KB_NUMPAD_LEFT_ROWS: &[&[KeyCapSpec]] = &[
    &[
        kcap("7", "Numpad 7", &[0x67], 1.0, KeyRole::Alpha, false),
        kcap("8", "Numpad 8", &[0x68], 1.0, KeyRole::Alpha, false),
        kcap("9", "Numpad 9", &[0x69], 1.0, KeyRole::Alpha, false),
    ],
    &[
        kcap("4", "Numpad 4", &[0x64], 1.0, KeyRole::Alpha, false),
        kcap("5", "Numpad 5", &[0x65], 1.0, KeyRole::Alpha, true),
        kcap("6", "Numpad 6", &[0x66], 1.0, KeyRole::Alpha, false),
    ],
    &[
        kcap("1", "Numpad 1", &[0x61], 1.0, KeyRole::Alpha, false),
        kcap("2", "Numpad 2", &[0x62], 1.0, KeyRole::Alpha, false),
        kcap("3", "Numpad 3", &[0x63], 1.0, KeyRole::Alpha, false),
    ],
    &[
        kcap("0", "Numpad 0", &[0x60], 2.0, KeyRole::Alpha, false),
        kcap(".", "Numpad .", &[0x6E], 1.0, KeyRole::Alpha, false),
    ],
];

const KB_NUMPAD_PLUS: KeyCapSpec = kcap("+", "Numpad +", &[0x6B], 1.0, KeyRole::Modifier, false);
const KB_NUMPAD_ENTER: KeyCapSpec = kcap("Ent", "Numpad Enter", &[0x10D], 1.0, KeyRole::Modifier, false);

// ─────────────────────────────────────────────────────────────────────────────
// 2. 精密 CNC 键盘几何引擎（保证 0.00px 齐边 + 全屏/窄屏弹性自适应）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
pub(super) struct KeyboardGeometry {
    pub unit_px: f32,
    pub gap_px: f32,
    pub key_h: f32,
    pub f_row_h: f32,
    pub cluster_gap: f32,
    pub section_gap: f32,
    pub bezel_pad: f32,
    pub plate_pad: f32,
    pub f_gap_esc: f32,
    pub f_gap_mid: f32,
    pub f_gap_right: f32,
    pub main_width: f32,
}

impl KeyboardGeometry {
    pub fn unit_w(&self, units: f32) -> f32 {
        units * self.unit_px + (units - 1.0) * self.gap_px
    }
}

/// 根据容器可用宽度精确反解键盘单位尺寸，保证 104/87/60 三种规格皆饱满舒展且 F 排 0.00px 绝对齐边
pub(super) fn compute_keyboard_geometry(available_w: f32, layout: &str) -> KeyboardGeometry {
    let bezel_pad = 5.0f32;
    let plate_pad = if available_w >= 760.0 { 10.0 } else { 7.0 };
    let gap_px = if available_w >= 820.0 { 3.5 } else { 2.8 };
    let cluster_gap = if layout == "60" {
        0.0
    } else if available_w >= 860.0 {
        13.0
    } else {
        9.0
    };
    let section_gap = if layout == "60" {
        0.0
    } else if available_w >= 860.0 {
        9.0
    } else {
        7.0
    };

    let (total_units, total_gaps, cluster_gaps_count, max_u, cap_w) = match layout {
        "87" => (18.0f32, 16.0f32, 1.0f32, 42.0f32, 860.0f32),
        "60" => (15.0f32, 14.0f32, 0.0f32, 46.0f32, 740.0f32),
        _ => (22.0f32, 19.0f32, 2.0f32, 40.0f32, 980.0f32),
    };

    let target_w = (available_w - 6.0).clamp(520.0, cap_w);
    let chrome_w = 2.0 * (bezel_pad + plate_pad) + cluster_gaps_count * cluster_gap + total_gaps * gap_px;
    let unit_px = ((target_w - chrome_w) / total_units).clamp(22.0, max_u);
    let key_h = (unit_px * 1.12).clamp(30.0, 44.0);
    let f_row_h = (key_h * 0.84).clamp(25.0, 36.0);

    // 数学锁死 F 排总宽 == 主区 15u 总宽（0.00px 误差）
    let main_width = 15.0 * unit_px + 14.0 * gap_px;
    let f_keys_and_inner_gaps = 13.0 * unit_px + 9.0 * gap_px;
    let rem = (main_width - f_keys_and_inner_gaps).max(0.0);
    let f_gap_esc = rem * 0.50;
    let f_gap_mid = rem * 0.25;
    let f_gap_right = rem - f_gap_esc - f_gap_mid;

    KeyboardGeometry {
        unit_px,
        gap_px,
        key_h,
        f_row_h,
        cluster_gap,
        section_gap,
        bezel_pad,
        plate_pad,
        f_gap_esc,
        f_gap_mid,
        f_gap_right,
        main_width,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 3 套 100% 不透明广色域校准 PBT 热力色阶引擎
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy)]
struct KeyCapVisual {
    face_top: Hsla,
    face_bot: Hsla,
    skirt: Hsla,
    border: Hsla,
    fg: Hsla,
    sub_fg: Hsla,
    glow: Option<Hsla>,
}

fn srgb_hex(hex: u32) -> Hsla {
    calibrate_srgb_hsla(Hsla::from(rgb(hex)))
}

fn srgb_hsl(h: f32, s: f32, l: f32, a: f32) -> Hsla {
    calibrate_srgb_hsla(hsla(h.rem_euclid(1.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0), a))
}

/// 从 hex RGB 提取精确 HSL (h ∈ [0,1], s ∈ [0,1], l ∈ [0,1])
fn hex_to_hsl_tuple(hex: u32) -> (f32, f32, f32) {
    let r = ((hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (hex & 0xFF) as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0.60, 0.0, l);
    }
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h_deg = if (max - r).abs() < 1e-5 {
        60.0 * (((g - b) / d) % 6.0)
    } else if (max - g).abs() < 1e-5 {
        60.0 * (((b - r) / d) + 2.0)
    } else {
        60.0 * (((r - g) / d) + 4.0)
    };
    ((h_deg / 360.0).rem_euclid(1.0), s, l)
}

/// 计算 5 阶图例预览色块（100% 不透明，与键盘本体严格同源）
fn compute_legend_swatches(mode: &str, pal: GpuiPalette) -> [Hsla; 5] {
    let sample_counts: [u64; 5] = [0, 8, 30, 68, 100];
    let mut out = [pal.kbd_bg; 5];
    for (i, &c) in sample_counts.iter().enumerate() {
        out[i] = compute_keycap_visual(c, 100, KeyRole::Alpha, mode, pal).face_top;
    }
    out
}

/// 工业级 3D PBT 键帽色板：100% 不透明分阶 + 双色 Alpha/Mod 闲置底色 + 全广色域 ICC 校准
fn compute_keycap_visual(
    count: u64,
    max_hits: u64,
    role: KeyRole,
    palette_mode: &str,
    pal: GpuiPalette,
) -> KeyCapVisual {
    // 0 次敲击：GMK / Keychron 经典双色 PBT 实体键帽（字母象牙瓷白 vs 修饰冷钛灰）
    if count == 0 || max_hits == 0 {
        if pal.dark {
            return match role {
                KeyRole::Alpha => KeyCapVisual {
                    face_top: srgb_hex(0x2B303D),
                    face_bot: srgb_hex(0x242834),
                    skirt: srgb_hex(0x161922),
                    border: srgb_hex(0x3A4050),
                    fg: srgb_hex(0xD4D8E4),
                    sub_fg: srgb_hex(0x8B93A7),
                    glow: None,
                },
                KeyRole::Modifier => KeyCapVisual {
                    face_top: srgb_hex(0x222631),
                    face_bot: srgb_hex(0x1C2029),
                    skirt: srgb_hex(0x12151C),
                    border: srgb_hex(0x303646),
                    fg: srgb_hex(0x9BA3B6),
                    sub_fg: srgb_hex(0x737B8E),
                    glow: None,
                },
            };
        }
        return match role {
            KeyRole::Alpha => KeyCapVisual {
                face_top: srgb_hex(0xFFFFFF),
                face_bot: srgb_hex(0xF6F7FA),
                skirt: srgb_hex(0xCFD5E0),
                border: srgb_hex(0xDCE0E8),
                fg: srgb_hex(0x3F4452),
                sub_fg: srgb_hex(0x8890A0),
                glow: None,
            },
            KeyRole::Modifier => KeyCapVisual {
                face_top: srgb_hex(0xF1F3F7),
                face_bot: srgb_hex(0xE8EBF1),
                skirt: srgb_hex(0xC2C9D6),
                border: srgb_hex(0xD5DBE6),
                fg: srgb_hex(0x555C6E),
                sub_fg: srgb_hex(0x848C9D),
                glow: None,
            },
        };
    }

    let intensity = (count as f32 / max_hits.max(1) as f32).clamp(0.0, 1.0);
    let s = intensity.powf(0.48);

    // 将连续 s ∈ (0, 1] 映射到 4 个精密光学热阶
    let tier = if s < 0.30 {
        1
    } else if s < 0.58 {
        2
    } else if s < 0.84 {
        3
    } else {
        4
    };

    match palette_mode {
        // 方案 2：紫焰霓虹（客制化 RGB 高级深紫 → 绛红 → 熔金）
        "nebula" => {
            if pal.dark {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hex(0x352B5C),
                        face_bot: srgb_hex(0x2C234D),
                        skirt: srgb_hex(0x1D1635),
                        border: srgb_hex(0x5B479C),
                        fg: srgb_hex(0xE9D5FF),
                        sub_fg: srgb_hex(0xC4B5FD),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hex(0x6D28D9),
                        face_bot: srgb_hex(0x5B21B6),
                        skirt: srgb_hex(0x3B1278),
                        border: srgb_hex(0x8B5CF6),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xE9D5FF),
                        glow: Some(hex_alpha(0x8B5CF6, 0x38)),
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hex(0xC026D3),
                        face_bot: srgb_hex(0xA21CAF),
                        skirt: srgb_hex(0x6B1074),
                        border: srgb_hex(0xE879F9),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFAE8FF),
                        glow: Some(hex_alpha(0xD946EF, 0x45)),
                    },
                    _ => KeyCapVisual {
                        face_top: srgb_hex(0xE11D48),
                        face_bot: srgb_hex(0xBE123C),
                        skirt: srgb_hex(0x7A0B26),
                        border: srgb_hex(0xFB7185),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFFE4E6),
                        glow: Some(hex_alpha(0xF43F5E, 0x58)),
                    },
                }
            } else {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hex(0xF3ECFF),
                        face_bot: srgb_hex(0xE7DAFF),
                        skirt: srgb_hex(0xC5B0EE),
                        border: srgb_hex(0xD5C3FA),
                        fg: srgb_hex(0x4C1D95),
                        sub_fg: srgb_hex(0x6D28D9),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hex(0xD9C2FF),
                        face_bot: srgb_hex(0xC6A4FF),
                        skirt: srgb_hex(0x9E76E8),
                        border: srgb_hex(0xB48DF8),
                        fg: srgb_hex(0x3B0764),
                        sub_fg: srgb_hex(0x581C87),
                        glow: None,
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hex(0x9333EA),
                        face_bot: srgb_hex(0x7E22CE),
                        skirt: srgb_hex(0x581C87),
                        border: srgb_hex(0xA855F7),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xF3E8FF),
                        glow: Some(hex_alpha(0x9333EA, 0x35)),
                    },
                    _ => KeyCapVisual {
                        face_top: srgb_hex(0xDB2777),
                        face_bot: srgb_hex(0xBE185D),
                        skirt: srgb_hex(0x831843),
                        border: srgb_hex(0xF472B6),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFCE7F3),
                        glow: Some(hex_alpha(0xDB2777, 0x45)),
                    },
                }
            }
        }
        // 方案 3：光学热感（专业仪器级：青瓷 → 湖蓝 → 琥珀 → 朱红）
        "thermal" => {
            if pal.dark {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hex(0x1A3A4A),
                        face_bot: srgb_hex(0x15303E),
                        skirt: srgb_hex(0x0D1E28),
                        border: srgb_hex(0x285B72),
                        fg: srgb_hex(0xCFFAFE),
                        sub_fg: srgb_hex(0x67E8F9),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hex(0x0E7490),
                        face_bot: srgb_hex(0x155E75),
                        skirt: srgb_hex(0x0B3B4B),
                        border: srgb_hex(0x22D3EE),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xCFFAFE),
                        glow: None,
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hex(0xD97706),
                        face_bot: srgb_hex(0xB45309),
                        skirt: srgb_hex(0x78350F),
                        border: srgb_hex(0xFBBF24),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFEF3C7),
                        glow: Some(hex_alpha(0xF59E0B, 0x40)),
                    },
                    _ => KeyCapVisual {
                        face_top: srgb_hex(0xDC2626),
                        face_bot: srgb_hex(0xB91C1C),
                        skirt: srgb_hex(0x7F1D1D),
                        border: srgb_hex(0xF87171),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFEE2E2),
                        glow: Some(hex_alpha(0xEF4444, 0x52)),
                    },
                }
            } else {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hex(0xE0F7FA),
                        face_bot: srgb_hex(0xCEF0F5),
                        skirt: srgb_hex(0x9FD2DC),
                        border: srgb_hex(0xB2E4EE),
                        fg: srgb_hex(0x155E75),
                        sub_fg: srgb_hex(0x0E7490),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hex(0xBAE6FD),
                        face_bot: srgb_hex(0x9AD9FA),
                        skirt: srgb_hex(0x6EB4DA),
                        border: srgb_hex(0x7DD3FC),
                        fg: srgb_hex(0x0C4A6E),
                        sub_fg: srgb_hex(0x0369A1),
                        glow: None,
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hex(0xF59E0B),
                        face_bot: srgb_hex(0xD97706),
                        skirt: srgb_hex(0xA16207),
                        border: srgb_hex(0xFBBF24),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFEF3C7),
                        glow: Some(hex_alpha(0xF59E0B, 0x32)),
                    },
                    _ => KeyCapVisual {
                        face_top: srgb_hex(0xDC2626),
                        face_bot: srgb_hex(0xB91C1C),
                        skirt: srgb_hex(0x7F1D1D),
                        border: srgb_hex(0xF87171),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFEE2E2),
                        glow: Some(hex_alpha(0xDC2626, 0x42)),
                    },
                }
            }
        }
        // 方案 1（默认）：雅韵主题单色精密光谱（顺应全局强调色色相，GitHub/Linear 级高雅一体感）
        _ => {
            let (h, sat_raw, _) = hex_to_hsl_tuple(pal.accent_hex);
            let sat = sat_raw.clamp(0.58, 0.86);
            if pal.dark {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.50, 0.24, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.50, 0.20, 1.0),
                        skirt: srgb_hsl(h, sat * 0.45, 0.13, 1.0),
                        border: srgb_hsl(h, sat * 0.62, 0.34, 1.0),
                        fg: srgb_hsl(h, sat * 0.35, 0.88, 1.0),
                        sub_fg: srgb_hsl(h, sat * 0.32, 0.68, 1.0),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.72, 0.35, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.72, 0.30, 1.0),
                        skirt: srgb_hsl(h, sat * 0.68, 0.20, 1.0),
                        border: srgb_hsl(h, sat * 0.82, 0.48, 1.0),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hsl(h, sat * 0.30, 0.86, 1.0),
                        glow: None,
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.88, 0.47, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.88, 0.41, 1.0),
                        skirt: srgb_hsl(h, sat * 0.84, 0.28, 1.0),
                        border: srgb_hsl(h, sat * 0.94, 0.60, 1.0),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hsl(h, sat * 0.25, 0.92, 1.0),
                        glow: Some(hex_alpha(pal.accent_hex, 0x36)),
                    },
                    _ => {
                        let is_warm_bright_hue = (0.08..=0.22).contains(&h);
                        let l_top = if is_warm_bright_hue { 0.48 } else { 0.56 };
                        let l_bot = if is_warm_bright_hue { 0.41 } else { 0.49 };
                        KeyCapVisual {
                            face_top: srgb_hsl(h, (sat * 0.96).min(0.95), l_top, 1.0),
                            face_bot: srgb_hsl(h, (sat * 0.96).min(0.95), l_bot, 1.0),
                            skirt: srgb_hsl(h, sat * 0.90, 0.30, 1.0),
                            border: srgb_hsl(h, sat * 0.85, 0.72, 1.0),
                            fg: srgb_hex(0xFFFFFF),
                            sub_fg: srgb_hex(0xFFFFFF),
                            glow: Some(hex_alpha(pal.accent_hex, 0x52)),
                        }
                    },
                }
            } else {
                match tier {
                    1 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.82, 0.94, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.80, 0.89, 1.0),
                        skirt: srgb_hsl(h, sat * 0.62, 0.76, 1.0),
                        border: srgb_hsl(h, sat * 0.70, 0.83, 1.0),
                        fg: srgb_hsl(h, sat * 0.85, 0.28, 1.0),
                        sub_fg: srgb_hsl(h, sat * 0.65, 0.44, 1.0),
                        glow: None,
                    },
                    2 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.86, 0.82, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.84, 0.76, 1.0),
                        skirt: srgb_hsl(h, sat * 0.72, 0.61, 1.0),
                        border: srgb_hsl(h, sat * 0.78, 0.70, 1.0),
                        fg: srgb_hsl(h, sat * 0.90, 0.21, 1.0),
                        sub_fg: srgb_hsl(h, sat * 0.75, 0.33, 1.0),
                        glow: None,
                    },
                    3 => KeyCapVisual {
                        face_top: srgb_hsl(h, sat * 0.90, 0.56, 1.0),
                        face_bot: srgb_hsl(h, sat * 0.90, 0.49, 1.0),
                        skirt: srgb_hsl(h, sat * 0.85, 0.36, 1.0),
                        border: srgb_hsl(h, sat * 0.88, 0.62, 1.0),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hsl(h, sat * 0.35, 0.92, 1.0),
                        glow: Some(hex_alpha(pal.accent_hex, 0x26)),
                    },
                    _ => KeyCapVisual {
                        face_top: srgb_hsl(h, (sat * 0.96).min(0.95), 0.44, 1.0),
                        face_bot: srgb_hsl(h, (sat * 0.96).min(0.95), 0.37, 1.0),
                        skirt: srgb_hsl(h, sat * 0.92, 0.25, 1.0),
                        border: srgb_hsl(h, sat * 0.90, 0.52, 1.0),
                        fg: srgb_hex(0xFFFFFF),
                        sub_fg: srgb_hex(0xFFFFFF),
                        glow: Some(hex_alpha(pal.accent_hex, 0x42)),
                    },
                }
            }
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. SettingsAppView 按键统计工作台主渲染入口
// ─────────────────────────────────────────────────────────────────────────────

impl SettingsAppView {
    pub(super) fn render_stats_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let agg = self.aggregate_stats_view();
        let all_time_keys = self
            .stats_perf.stats_total
            .get("totalKeystrokes")
            .or_else(|| self.stats_perf.stats_total.get("totalKeys"))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            .max(agg.period_keys);
        let total_clicks = agg.left_clicks.saturating_add(agg.right_clicks);
        let mouse_meters = agg.mouse_distance_px * (0.0254 / 96.0);
        let mouse_px_rounded = agg.mouse_distance_px.round().max(0.0) as u64;
        let mouse_dist_tip = fmt_bilingual(
            "累计移动 {{px}} 像素（按 96 DPI 折合 {{meters}} 米 · 滚轮 {{scrolls}} 次）",
            "Moved {{px}} px total (~{{meters}} m at 96 DPI · {{scrolls}} scrolls)",
            &[
                ("px", &format_thousands(mouse_px_rounded)),
                ("meters", &format!("{mouse_meters:.2}")),
                ("scrolls", &format_thousands(agg.scrolls)),
            ],
        );
        let total_vk_hits: u64 = agg.vk_counts.values().copied().sum();

        let top_keys = build_top_keys_ranking(&agg.vk_counts);
        let max_top_hits = top_keys.first().map(|(_, _, c)| *c).unwrap_or(1).max(1);
        let top_key_summary = top_keys
            .first()
            .map(|(_, name, c)| format!("{} ({})", ltr_isolate(name), format_thousands(*c)))
            .unwrap_or_else(|| i18n::t_or_str("", "暂无记录", "No records yet"));

        let period_kpi_label = match self.stats_perf.stats_range {
            "7d" => i18n::t_or("", "近 7 天敲击", "7-Day Keystrokes"),
            "month" => i18n::t_or("", "本月敲击", "Monthly Keystrokes"),
            "year" => i18n::t_or("", "本年敲击", "Yearly Keystrokes"),
            _ => i18n::t_or("", "今日敲击", "Today's Keystrokes"),
        };

        let (trend_points, natural_days) =
            build_trend_series_calendar_filled(&self.stats_perf.stats_history, &self.stats_perf.stats_today, self.stats_perf.stats_range);
        let trend_total: u64 = trend_points.iter().map(|p| p.keys).sum();
        let denom_days = natural_days.max(1);
        let trend_avg: u64 = (trend_total + denom_days / 2) / denom_days;
        let trend_peak: u64 = trend_points.iter().map(|p| p.keys).max().unwrap_or(0);
        let trend_title = match self.stats_perf.stats_range {
            "year" => i18n::t_or("", "本年 12 个月敲击趋势", "12-Month Keystroke Trend"),
            "month" => i18n::t_or("", "本月每日敲击趋势", "Daily Keystroke Trend This Month"),
            _ => i18n::t_or("", "近 7 个自然日敲击趋势", "7-Day Keystroke Trend"),
        };

        // 实时推算卡片内容区可用宽度（严格匹配 settings_view 侧栏 + max_w(1160) + 内边距，零溢出且满宽舒展）
        let vp_w: f32 = window.viewport_size().width.into();
        let sidebar_collapsed = self.sidebar_user_collapsed.unwrap_or(vp_w < 900.0);
        let sidebar_w = if sidebar_collapsed { 56.0 } else { 224.0 };
        let paper_w = (vp_w - sidebar_w - 4.0).max(560.0);
        let inner_pad = if is_narrow { 40.0 } else { 56.0 };
        let content_stage_w = (paper_w.min(1160.0) - inner_pad - 34.0).clamp(520.0, 1060.0);

        let left_ratio = if total_clicks > 0 {
            (agg.left_clicks as f32 / total_clicks as f32).clamp(0.05, 0.95)
        } else {
            0.5
        };

        let hovered_trend_pt = self
            .stats_perf.stats_trend_hover_idx
            .and_then(|idx| trend_points.get(idx));

        let mono = cached_mono_font_family();

        v_flex()
            .gap(px(14.0))
            // 1. 顶部周期切换与数据工具栏
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        segmented_track(pal).children(
                            [
                                ("today", "今日", "Today"),
                                ("7d", "近 7 天", "7 Days"),
                                ("month", "本月", "This Month"),
                                ("year", "本年", "This Year"),
                            ]
                            .into_iter()
                            .map(|(rid, lbl_zh, lbl_en)| {
                                let active = self.stats_perf.stats_range == rid;
                                segmented_item(
                                    SharedString::from(format!("stats-rng-{rid}")),
                                    i18n::t_or("", lbl_zh, lbl_en),
                                    active,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.stats_perf.stats_range = rid;
                                    this.stats_perf.stats_clear_confirm = false;
                                    this.stats_perf.stats_selected_vk = None;
                                    this.stats_perf.stats_trend_hover_idx = None;
                                    this.fetch_domain_for_page("stats", cx);
                                    cx.notify();
                                }))
                            }),
                        ),
                    )
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("stats-refresh", i18n::t_or("", "刷新数据", "Refresh"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_domain_for_page("stats", cx);
                                        this.toast_text = Some((
                                            i18n::t_or_str("", "已刷新按键与鼠标统计数据", "Keyboard and mouse statistics refreshed"),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("stats-clear-today", i18n::t_or("", "清空今日", "Clear Today"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_confirm_modal(
                                            i18n::t_or_str("", "清空今日按键与鼠标统计", "Clear Today's Input Statistics"),
                                            i18n::t_or_str(
                                                "",
                                                "确认要清空今日记录的全部键盘敲击、鼠标点击、滚轮与移动距离吗？此前历史日期的统计数据不会被删除。",
                                                "Clear all keyboard hits, mouse clicks, scrolls, and pointer distance recorded today? Previous days' history will be kept.",
                                            ),
                                            i18n::t_or_str("", "确认清空今日", "Clear Today"),
                                            true,
                                            "stats.clearToday",
                                            json!({}),
                                            i18n::t_or_str("", "已清空今日敲击与鼠标统计数据", "Today's input statistics cleared"),
                                            "stats",
                                            cx,
                                        );
                                    })),
                            )
                            .child(self.render_stats_clear_all_button(cx)),
                    ),
            )
            // 1.5 本机键鼠统计采集策略与长按连发控制条
            .child(self.render_stats_policy_bar(pal, is_narrow, cx))
            // 2. 4 张高定 KPI 数据瓷卡（微晶图标盒 + 等宽主数 + 左右键比例微条）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .child(render_kpi_card(
                        "stats-kpi-all",
                        i18n::t_or("", "历史累计敲击", "All-Time Keystrokes"),
                        "layers",
                        format_thousands(all_time_keys),
                        i18n::t_or_str("", "跨日全量统计总和", "Cumulative total across all days"),
                        true,
                        None,
                        pal,
                    ))
                    .child(render_kpi_card(
                        "stats-kpi-period",
                        period_kpi_label,
                        "keyboard",
                        format_thousands(agg.period_keys),
                        fmt_bilingual("最高频：{{key}}", "Top key: {{key}}", &[("key", &top_key_summary)]),
                        false,
                        None,
                        pal,
                    ))
                    .child(render_kpi_card(
                        "stats-kpi-clicks",
                        i18n::t_or("", "鼠标点击次数", "Mouse Clicks"),
                        "mouse-pointer-click",
                        format_thousands(total_clicks),
                        fmt_bilingual(
                            "左 {{left}} · 右 {{right}}",
                            "Left {{left}} · Right {{right}}",
                            &[
                                ("left", &format_thousands(agg.left_clicks)),
                                ("right", &format_thousands(agg.right_clicks)),
                            ],
                        ),
                        false,
                        Some(left_ratio),
                        pal,
                    ))
                    .child(
                        div()
                            .id("stats-kpi-mouse-dist")
                            .flex_1()
                            .min_w(px(130.0))
                            .flex()
                            .cursor_pointer()
                            .tooltip(move |w, cx| Tooltip::new(mouse_dist_tip.clone()).build(w, cx))
                            .child(render_kpi_card(
                                "stats-kpi-dist-inner",
                                i18n::t_or("", "鼠标移动距离", "Mouse Distance"),
                                "navigation",
                                format!("{mouse_meters:.1} m"),
                                fmt_bilingual(
                                    "{{px}} px · 滚轮 {{scrolls}} 次",
                                    "{{px}} px · {{scrolls}} scrolls",
                                    &[
                                        ("px", &format_compact_axis(mouse_px_rounded)),
                                        ("scrolls", &format_thousands(agg.scrolls)),
                                    ],
                                ),
                                false,
                                None,
                                pal,
                            )),
                    ),
            )
            // 3. CNC 阳极氧化 3D 机械键盘热力图工作台
            .child(self.render_keyboard_heatmap_card(
                &agg.vk_counts,
                &top_keys,
                total_vk_hits,
                content_stage_w,
                pal,
                cx,
            ))
            // 4. 底部双栏：0.00px 同轴平滑面积趋势图 + 双向联动 Top 10 高频按键排行
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(12.0))
                    // 左栏：平滑面积趋势图
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .min_w_0()
                            .p(px(16.0))
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .h(px(26.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .overflow_hidden()
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(24.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(6.0))
                                                    .bg(pal.accent_soft)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(lucide_svg("chart-column", 13.0).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(trend_title),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .h(px(26.0))
                                            .items_center()
                                            .justify_end()
                                            .overflow_hidden()
                                            .child(if let Some(hpt) = hovered_trend_pt {
                                                h_dir()
                                                    .h(px(24.0))
                                                    .min_w_0()
                                                    .max_w_full()
                                                    .px(px(8.0))
                                                    .rounded(px(R_CHIP))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .whitespace_nowrap()
                                                            .font_family(mono.clone())
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.accent_text)
                                                            .child(ltr_isolate(&hpt.tooltip_title)),
                                                    )
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(fmt_bilingual(
                                                                "敲击 {{keys}} · 点击 {{clicks}}",
                                                                "Keys {{keys}} · Clicks {{clicks}}",
                                                                &[
                                                                    ("keys", &format_thousands(hpt.keys)),
                                                                    ("clicks", &format_thousands(hpt.clicks)),
                                                                ],
                                                            )),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                h_dir()
                                                    .h(px(24.0))
                                                    .min_w_0()
                                                    .max_w_full()
                                                    .px(px(4.0))
                                                    .border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .items_center()
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(fmt_bilingual(
                                                                "总计 {{total}} · 日均 {{avg}} ({{days}}天) · 峰值 {{peak}}",
                                                                "Total {{total}} · Avg {{avg}}/d ({{days}}d) · Peak {{peak}}",
                                                                &[
                                                                    ("total", &format_thousands(trend_total)),
                                                                    ("avg", &format_thousands(trend_avg)),
                                                                    ("days", &denom_days.to_string()),
                                                                    ("peak", &format_thousands(trend_peak)),
                                                                ],
                                                            )),
                                                    )
                                                    .into_any_element()
                                            }),
                                    ),
                            )
                            .child(self.render_smooth_area_chart(&trend_points, trend_peak, pal, cx)),
                    )
                    // 右栏：双向联动 Top 10 高频按键排行
                    .child(
                        elevated_card(pal)
                            .flex_1()
                            .min_w_0()
                            .p(px(16.0))
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .size(px(24.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(6.0))
                                                    .bg(pal.accent_soft)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(lucide_svg("trophy", 13.0).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "Top 10 高频按键排行", "Top 10 Most Used Keys")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(fmt_bilingual(
                                                "{{count}} 键有记录 · 点击定位键帽",
                                                "{{count}} keys recorded · Click to highlight",
                                                &[(
                                                    "count",
                                                    &agg.vk_counts.values().filter(|&&c| c > 0).count().to_string(),
                                                )],
                                            )),
                                    ),
                            )
                            .child(if top_keys.is_empty() {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .h(px(196.0))
                                    .px(px(12.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_center()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "暂无按键频次明细", "No key frequency details yet")),
                                    )
                                    .into_any_element()
                            } else {
                                let top_visual_peak = compute_keycap_visual(
                                    100,
                                    100,
                                    KeyRole::Alpha,
                                    self.stats_perf.stats_heatmap_palette,
                                    pal,
                                );
                                let top_visual_mid = compute_keycap_visual(
                                    55,
                                    100,
                                    KeyRole::Alpha,
                                    self.stats_perf.stats_heatmap_palette,
                                    pal,
                                );
                                let top_visual_low = compute_keycap_visual(
                                    32,
                                    100,
                                    KeyRole::Alpha,
                                    self.stats_perf.stats_heatmap_palette,
                                    pal,
                                );
                                v_flex()
                                    .gap(px(4.0))
                                    .children(top_keys.iter().take(10).enumerate().map(
                                        |(rank, (canon_vk, name, cnt))| {
                                            let bar_ratio =
                                                (*cnt as f32 / max_top_hits as f32).clamp(0.05, 1.0);
                                            let share_pct = if total_vk_hits > 0 {
                                                (*cnt as f64 / total_vk_hits as f64) * 100.0
                                            } else {
                                                0.0
                                            };
                                            let is_top3 = rank < 3;
                                            let is_selected = self.stats_perf.stats_selected_vk == Some(*canon_vk);
                                            let click_vk = *canon_vk;
                                            let bar_col = if rank == 0 {
                                                top_visual_peak.face_top
                                            } else if is_top3 {
                                                top_visual_mid.face_top
                                            } else if pal.dark {
                                                top_visual_low.border
                                            } else {
                                                top_visual_low.skirt
                                            };
                                            h_dir()
                                                .id(SharedString::from(format!("stats-top-row-{rank}")))
                                                .px(px(6.0))
                                                .py(px(3.0))
                                                .rounded(px(R_CONTROL))
                                                .gap(px(8.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if is_selected {
                                                    pal.accent_soft
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .border_1()
                                                .border_color(if is_selected {
                                                    pal.accent_border
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .hover(|s| s.bg(pal.wash))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if this.stats_perf.stats_selected_vk == Some(click_vk) {
                                                        this.stats_perf.stats_selected_vk = None;
                                                    } else {
                                                        this.stats_perf.stats_selected_vk = Some(click_vk);
                                                    }
                                                    cx.notify();
                                                }))
                                                // 排名徽标
                                                .child(
                                                    div()
                                                        .w(px(24.0))
                                                        .flex_shrink_0()
                                                        .font_family(mono.clone())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if is_top3 {
                                                            FontWeight::BOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if rank == 0 {
                                                            pal.accent_text
                                                        } else if is_top3 {
                                                            pal.text_primary
                                                        } else {
                                                            pal.text_muted
                                                        })
                                                        .child(ltr_isolate(&format!("#{}", rank + 1))),
                                                )
                                                // 统一对齐迷你 3D PBT 键帽
                                                .child(
                                                    div()
                                                        .w(px(76.0))
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .when(is_rtl(), |d| d.justify_end())
                                                        .child(render_mini_pbt_badge(name, is_selected, pal)),
                                                )
                                                // 细腻阶梯圆角进度条
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .min_w(px(36.0))
                                                        .h(px(5.5))
                                                        .rounded(px(99.0))
                                                        .bg(pal.control_track)
                                                        .overflow_hidden()
                                                        .flex()
                                                        .when(is_rtl(), |d| d.justify_end())
                                                        .child(
                                                            div()
                                                                .w(gpui_kit::relative(bar_ratio))
                                                                .h_full()
                                                                .rounded(px(99.0))
                                                                .bg(bar_col),
                                                        ),
                                                )
                                                // 等宽统计数值与占比（保持数字 LTR 防倒序）
                                                .child(
                                                    h_flex()
                                                        .w(px(96.0))
                                                        .flex_shrink_0()
                                                        .when(is_rtl(), |d| d.justify_start())
                                                        .when(!is_rtl(), |d| d.justify_end())
                                                        .gap(px(4.0))
                                                        .items_baseline()
                                                        .child(
                                                            div()
                                                                .font_family(mono.clone())
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child(ltr_isolate(&format_thousands(*cnt))),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family(mono.clone())
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(ltr_isolate(&format!("{share_pct:.1}%"))),
                                                        ),
                                                )
                                        },
                                    ))
                                    .into_any_element()
                            }),
                    ),
            )
    }

    // ── CNC 阳极氧化 3D 机械键盘热力图工作台 ─────────────────────────────────
    fn render_keyboard_heatmap_card(
        &self,
        vk_counts: &HashMap<u32, u64>,
        top_keys: &[(u32, String, u64)],
        total_vk_hits: u64,
        stage_w: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let layout = self.stats_perf.stats_layout;
        let palette_mode = self.stats_perf.stats_heatmap_palette;
        let show_f_and_nav = layout != "60";
        let show_numpad = layout == "104";
        let geo = compute_keyboard_geometry(stage_w, layout);
        let mono = cached_mono_font_family();

        let mut max_hits = 0u64;
        let mut peak_key: Option<(u32, &'static str, &'static str, u64)> = None;
        let mut selected_key_info: Option<(&'static str, &'static str, u64, usize)> = None;
        let selected_vk = self.stats_perf.stats_selected_vk;

        let rank_of_vks = |vks: &[u32]| -> usize {
            for vk in vks {
                let (canon, _) = vk_to_canonical_entry(*vk);
                if let Some(pos) = top_keys.iter().position(|(c, _, _)| *c == canon) {
                    return pos + 1;
                }
            }
            0
        };

        let mut inspect_spec = |spec: KeyCapSpec| {
            let c: u64 = spec.vks.iter().map(|vk| vk_counts.get(vk).copied().unwrap_or(0)).sum();
            let primary_canon = spec
                .vks
                .first()
                .map(|vk| vk_to_canonical_entry(*vk).0)
                .unwrap_or(0);
            if c > max_hits {
                max_hits = c;
                peak_key = Some((primary_canon, spec.label, spec.full_name, c));
            }
            if let Some(sel) = selected_vk {
                if spec.vks.iter().any(|vk| vk_to_canonical_entry(*vk).0 == sel) {
                    selected_key_info = Some((spec.label, spec.full_name, c, rank_of_vks(spec.vks)));
                }
            }
        };

        inspect_spec(KB_F_ESC);
        for spec in KB_F_G1.iter().chain(KB_F_G2.iter()).chain(KB_F_G3.iter()) {
            inspect_spec(*spec);
        }
        for row in KB_MAIN_ALPHA_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        for spec in KB_NAV_SYS_ROW {
            inspect_spec(*spec);
        }
        for row in KB_NAV_EDIT_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        for spec in KB_NAV_ARROW_ALL {
            inspect_spec(*spec);
        }
        for spec in KB_NUMPAD_ROW1 {
            inspect_spec(*spec);
        }
        for row in KB_NUMPAD_LEFT_ROWS {
            for spec in *row {
                inspect_spec(*spec);
            }
        }
        inspect_spec(KB_NUMPAD_PLUS);
        inspect_spec(KB_NUMPAD_ENTER);

        let peak_full_name = peak_key.map(|(_, _, full, _)| full);
        let lock_num = self.stats_perf.stats_lock_states.get("numLock").and_then(Value::as_bool).unwrap_or(false);
        let lock_caps = self.stats_perf.stats_lock_states.get("capsLock").and_then(Value::as_bool).unwrap_or(false);
        let lock_scr = self.stats_perf.stats_lock_states.get("scrollLock").and_then(Value::as_bool).unwrap_or(false);

        let show_inline_counts = geo.key_h >= 34.0 && geo.unit_px >= 28.0;

        let render_cap = |spec: KeyCapSpec, custom_h: f32, is_f_row: bool, cx: &mut Context<Self>| -> AnyElement {
            let count: u64 = spec.vks.iter().map(|vk| vk_counts.get(vk).copied().unwrap_or(0)).sum();
            let pct = if total_vk_hits > 0 {
                (count as f64 / total_vk_hits as f64) * 100.0
            } else {
                0.0
            };
            let primary_canon = spec
                .vks
                .first()
                .map(|vk| vk_to_canonical_entry(*vk).0)
                .unwrap_or(0);
            let is_peak = peak_full_name == Some(spec.full_name) && count > 0;
            let is_selected = selected_vk.is_some()
                && spec
                    .vks
                    .iter()
                    .any(|vk| Some(vk_to_canonical_entry(*vk).0) == selected_vk);
            let is_locked_on = (spec.full_name == "Caps Lock" && lock_caps)
                || (spec.full_name == "Num Lock" && lock_num)
                || (spec.full_name == "Scroll Lock" && lock_scr);

            let vis = compute_keycap_visual(count, max_hits, spec.role, palette_mode, pal);
            let cap_w = geo.unit_w(spec.units);
            let char_len = spec.label.chars().count();
            let label_px = if char_len <= 1 {
                if is_f_row {
                    11.0
                } else if geo.unit_px >= 34.0 {
                    12.5
                } else {
                    11.2
                }
            } else if char_len == 2 {
                if geo.unit_px >= 34.0 { 11.0 } else { 10.0 }
            } else if spec.units >= 1.5 {
                if geo.unit_px >= 34.0 { 11.2 } else { 10.2 }
            } else if geo.unit_px >= 34.0 {
                9.8
            } else {
                8.8
            };

            let peak_suffix = if is_peak {
                i18n::t_or_str("", " · 周期最高频", " · Period Peak")
            } else {
                String::new()
            };
            let lock_suffix = if is_locked_on {
                i18n::t_or_str("", " · 硬件锁定开启", " · Lock Active")
            } else {
                String::new()
            };
            let tip = fmt_bilingual(
                "{{key}} · 敲击 {{count}} 次 · 占比 {{pct}}%{{peak}}{{lock}}",
                "{{key}} · {{count}} hits · {{pct}}%{{peak}}{{lock}}",
                &[
                    ("key", spec.full_name),
                    ("count", &format_thousands(count)),
                    ("pct", &format!("{pct:.1}")),
                    ("peak", &peak_suffix),
                    ("lock", &lock_suffix),
                ],
            );

            // 3D PBT 物理键帽立体阴影（底壁厚影 + 高频柔光 + 选中聚焦光环）
            let mut shadows = vec![BoxShadow {
                color: if pal.dark {
                    hsla(0.0, 0.0, 0.0, 0.42)
                } else {
                    hsla(220.0 / 360.0, 0.18, 0.16, 0.11)
                },
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(2.5),
                spread_radius: px(0.0),
                inset: false,
            }];
            if let Some(g) = vis.glow {
                shadows.push(BoxShadow {
                    color: g,
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(8.0),
                    spread_radius: px(0.0),
                    inset: false,
                });
            }
            if is_selected {
                shadows.push(BoxShadow {
                    color: hex_alpha(pal.accent_hex, 0x66),
                    offset: point(px(0.0), px(0.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(2.0),
                    inset: false,
                });
            }

            let outer_border = if is_selected {
                pal.accent
            } else if is_peak {
                srgb_hex(0xF59E0B)
            } else {
                vis.border
            };

            let show_sub_count = show_inline_counts && !is_f_row && count > 0 && cap_w >= 26.0;
            let compact_cnt = if show_sub_count {
                format_keycap_compact_count(count)
            } else {
                String::new()
            };

            // 顶面微弧光釉面渐变 + 顶部精致高光棱（还原 Cherry/GMK 双色注塑 PBT 立体阶梯键帽）
            let face_bg = linear_gradient(
                180.0,
                linear_color_stop(vis.face_top, 0.0),
                linear_color_stop(vis.face_bot, 1.0),
            );
            let top_specular = if pal.dark {
                hsla(0.0, 0.0, 1.0, if count > 0 { 0.22 } else { 0.10 })
            } else {
                hsla(0.0, 0.0, 1.0, if count > 0 { 0.34 } else { 0.85 })
            };
            let skirt_pb = if is_f_row { 2.5 } else { 3.5 };

            div()
                .id(SharedString::from(format!("kb-cap-{}", spec.full_name)))
                .relative()
                .w(px(cap_w))
                .h(px(custom_h))
                .rounded(px(6.0))
                .bg(vis.skirt)
                .border_1()
                .border_color(outer_border)
                .pt(px(0.5))
                .px(px(1.0))
                .pb(px(skirt_pb))
                .shadow(shadows)
                .overflow_hidden()
                .cursor_pointer()
                .hover(|s| s.border_color(pal.accent))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.stats_perf.stats_selected_vk == Some(primary_canon) {
                        this.stats_perf.stats_selected_vk = None;
                    } else {
                        this.stats_perf.stats_selected_vk = Some(primary_canon);
                    }
                    cx.notify();
                }))
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                // 内嵌 PBT 顶面釉面（露出 3.5px 立体深色斜切裙边 + 1px 侧壁 + 顶部微高光棱）
                .child(
                    div()
                        .size_full()
                        .rounded(px(4.5))
                        .bg(face_bg)
                        .border_t_1()
                        .border_color(top_specular)
                        .px(px(1.5))
                        .py(px(1.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(0.5))
                        .child({
                            let glyph_icon: Option<&'static str> = match spec.label {
                                "Win" => Some("key-win"),
                                "Bksp" => Some("key-backspace"),
                                "↑" => Some("arrow-up"),
                                "↓" => Some("arrow-down"),
                                "←" => Some("arrow-left"),
                                "→" => Some("arrow-right"),
                                _ => None,
                            };
                            if let Some(icon_name) = glyph_icon {
                                let icon_px: f32 = if icon_name == "key-win" {
                                    (label_px + 1.0f32).clamp(11.0, 14.0)
                                } else {
                                    (label_px + 2.5f32).clamp(12.0, 15.5)
                                };
                                lucide_svg(icon_name, icon_px)
                                    .text_color(vis.fg)
                                    .into_any_element()
                            } else {
                                div()
                                    .font_family(mono.clone())
                                    .text_size(crate::typography::fpx(label_px))
                                    .line_height(px(label_px + 2.0))
                                    .font_weight(if count > 0 {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::SEMIBOLD
                                    })
                                    .text_color(vis.fg)
                                    .child(ltr_isolate(spec.label))
                                    .into_any_element()
                            }
                        })
                        .when(show_sub_count, |col| {
                            col.child(
                                div()
                                    .font_family(mono.clone())
                                    .text_size(px(crate::typography::TYPE_HARDWARE_SILKSCREEN))
                                    .line_height(px(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(vis.sub_fg)
                                    .child(ltr_isolate(&compact_cnt)),
                            )
                        }),
                )
                // F / J / Num5 物理盲打定位凸条（极细高定微工艺）
                .when(spec.homing && !show_sub_count, |el| {
                    el.child(
                        div()
                            .absolute()
                            .bottom(px(3.5))
                            .left(px((cap_w - 9.0) * 0.5))
                            .w(px(9.0))
                            .h(px(1.5))
                            .rounded(px(1.0))
                            .bg(vis.sub_fg),
                    )
                })
                // 最高频峰值优雅熔金光点（右上角，0 遮挡字符）
                .when(is_peak, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .right(px(3.0))
                            .size(px(5.0))
                            .rounded(px(99.0))
                            .bg(srgb_hex(0xFDE047))
                            .border_1()
                            .border_color(srgb_hex(0xEA580C)),
                    )
                })
                // 硬件锁定微光灯（Caps / Num / Scroll 开启态）
                .when(is_locked_on, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .left(px(3.0))
                            .size(px(4.5))
                            .rounded(px(99.0))
                            .bg(srgb_hex(0x10B981)),
                    )
                })
                .into_any_element()
        };

        let layout_subtitle = match layout {
            "87" => i18n::t_or_str("", "87 键紧凑 TKL", "87-Key TKL"),
            "60" => i18n::t_or_str("", "60 键极简布局", "60-Key Compact"),
            _ => i18n::t_or_str("", "104 键全尺寸机械键盘", "104-Key Full Size"),
        };
        let tall_h = geo.key_h * 2.0 + geo.gap_px;
        let legend_swatches = compute_legend_swatches(palette_mode, pal);

        // CNC 阳极氧化铝双层外壳色板
        let (bezel_top, bezel_bot, bezel_border, plate_bg, plate_border) = if pal.dark {
            (
                srgb_hex(0x212530),
                srgb_hex(0x171A22),
                srgb_hex(0x323848),
                srgb_hex(0x0E1016),
                srgb_hex(0x252A36),
            )
        } else {
            (
                srgb_hex(0xECEEF3),
                srgb_hex(0xE1E5ED),
                srgb_hex(0xCFD5E0),
                srgb_hex(0xD3D8E3),
                srgb_hex(0xC2C9D6),
            )
        };

        elevated_card(pal)
            .p(px(16.0))
            .gap(px(14.0))
            // 卡片顶部：标题 + 配色方案 3 色点切换 + 104/87/60 规格分段器
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(26.0))
                                    .flex_shrink_0()
                                    .rounded(px(7.0))
                                    .bg(pal.accent_soft)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("keyboard", 14.0).text_color(pal.accent_text)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(fmt_bilingual(
                                        "物理机械键盘热力图 · {{layout}}",
                                        "Mechanical Keyboard Heatmap · {{layout}}",
                                        &[("layout", &layout_subtitle)],
                                    )),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            // 3 款世界级热谱一键切换
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("theme", "雅韵主题", "Theme", pal.accent_hex),
                                        ("nebula", "紫焰霓虹", "Nebula", 0x9333EA),
                                        ("thermal", "光学热感", "Thermal", 0xD97706),
                                    ]
                                    .into_iter()
                                    .map(|(pid, plbl_zh, plbl_en, dot_hex)| {
                                        let active = palette_mode == pid;
                                        h_dir()
                                            .id(SharedString::from(format!("stats-kb-pal-{pid}")))
                                            .h(px(24.0))
                                            .px(px(8.0))
                                            .gap(px(5.0))
                                            .rounded(px(5.5))
                                            .flex_shrink_0()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if active {
                                                pal.surface_bg
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                pal.border_subtle
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!active, |el| el.hover(|s| s.bg(pal.wash)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stats_perf.stats_heatmap_palette = pid;
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "config.set",
                                                        json!({ "key": "/stats/heatmapPalette", "value": pid }),
                                                    );
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(7.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(99.0))
                                                    .bg(srgb_hex(dot_hex)),
                                            )
                                            .child(
                                                div()
                                                    .whitespace_nowrap()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .child(i18n::t_or("", plbl_zh, plbl_en)),
                                            )
                                    }),
                                ),
                            )
                            // 104 / 87 / 60 物理规格切换
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("104", "104 全键盘", "104 Full"),
                                        ("87", "87 TKL", "87 TKL"),
                                        ("60", "60 紧凑", "60 Compact"),
                                    ]
                                        .into_iter()
                                        .map(|(lid, lbl_zh, lbl_en)| {
                                            let active = self.stats_perf.stats_layout == lid;
                                            segmented_item(
                                                SharedString::from(format!("stats-kb-lay-{lid}")),
                                                i18n::t_or("", lbl_zh, lbl_en),
                                                active,
                                                24.0,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.stats_perf.stats_layout = lid;
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "config.set",
                                                        json!({ "key": "/stats/keyboardLayout", "value": lid }),
                                                    );
                                                }
                                                cx.notify();
                                            }))
                                        }),
                                ),
                            ),
                    ),
            )
            // 键盘主体：双层 CNC 阳极氧化铝外壳 + 内凹定位板
            .child(
                div().w_full().flex().justify_center().child(
                    div()
                        .p(px(geo.bezel_pad))
                        .rounded(px(14.0))
                        .bg(linear_gradient(
                            180.0,
                            linear_color_stop(bezel_top, 0.0),
                            linear_color_stop(bezel_bot, 1.0),
                        ))
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_b(px(3.0))
                        .border_color(bezel_border)
                        .shadow(vec![BoxShadow {
                            color: if pal.dark {
                                hsla(0.0, 0.0, 0.0, 0.48)
                            } else {
                                hsla(220.0 / 360.0, 0.22, 0.14, 0.10)
                            },
                            offset: point(px(0.0), px(6.0)),
                            blur_radius: px(16.0),
                            spread_radius: px(-2.0),
                            inset: false,
                        }])
                        .child(
                            h_flex()
                                .p(px(geo.plate_pad))
                                .rounded(px(10.0))
                                .bg(plate_bg)
                                .border_1()
                                .border_color(plate_border)
                                .gap(px(geo.cluster_gap))
                                .items_start()
                                // 1. 主键区（精确 15u 宽，F 排 0.00px 绝对齐边）
                                .child(
                                    v_flex()
                                        .w(px(geo.main_width))
                                        .gap(px(geo.gap_px))
                                        .when(show_f_and_nav, |col| {
                                            col.child(
                                                h_flex()
                                                    .w(px(geo.main_width))
                                                    .items_center()
                                                    .child(render_cap(KB_F_ESC, geo.f_row_h, true, cx))
                                                    .child(div().w(px(geo.f_gap_esc)).h(px(geo.f_row_h)))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(geo.gap_px))
                                                            .children(KB_F_G1.iter().map(|s| {
                                                                render_cap(*s, geo.f_row_h, true, cx)
                                                            })),
                                                    )
                                                    .child(div().w(px(geo.f_gap_mid)).h(px(geo.f_row_h)))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(geo.gap_px))
                                                            .children(KB_F_G2.iter().map(|s| {
                                                                render_cap(*s, geo.f_row_h, true, cx)
                                                            })),
                                                    )
                                                    .child(div().w(px(geo.f_gap_right)).h(px(geo.f_row_h)))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(geo.gap_px))
                                                            .children(KB_F_G3.iter().map(|s| {
                                                                render_cap(*s, geo.f_row_h, true, cx)
                                                            })),
                                                    ),
                                            )
                                            .child(div().h(px(geo.section_gap)))
                                        })
                                        .children(KB_MAIN_ALPHA_ROWS.iter().map(|row| {
                                            h_flex()
                                                .gap(px(geo.gap_px))
                                                .items_center()
                                                .children(row.iter().map(|spec| {
                                                    render_cap(*spec, geo.key_h, false, cx)
                                                }))
                                        })),
                                )
                                // 2. 编辑与倒 T 方向键区（3u）
                                .when(show_f_and_nav, |chassis| {
                                    chassis.child(
                                        v_flex()
                                            .gap(px(geo.gap_px))
                                            .child(
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .children(KB_NAV_SYS_ROW.iter().map(|spec| {
                                                        render_cap(*spec, geo.f_row_h, true, cx)
                                                    })),
                                            )
                                            .child(div().h(px(geo.section_gap)))
                                            .children(KB_NAV_EDIT_ROWS.iter().map(|row| {
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .children(row.iter().map(|spec| {
                                                        render_cap(*spec, geo.key_h, false, cx)
                                                    }))
                                            }))
                                            // 经典 1 行留白分隔编辑区与倒 T 方向键
                                            .child(div().h(px(geo.key_h)))
                                            .child(
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .child(div().w(px(geo.unit_px)).h(px(geo.key_h)))
                                                    .child(render_cap(KB_NAV_ARROW_UP, geo.key_h, false, cx))
                                                    .child(div().w(px(geo.unit_px)).h(px(geo.key_h))),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .child(render_cap(KB_NAV_ARROW_LEFT, geo.key_h, false, cx))
                                                    .child(render_cap(KB_NAV_ARROW_DOWN, geo.key_h, false, cx))
                                                    .child(render_cap(KB_NAV_ARROW_RIGHT, geo.key_h, false, cx)),
                                            ),
                                    )
                                })
                                // 3. 数字小键盘区 + CNC 凹槽金属灯牌（4u）
                                .when(show_numpad, |chassis| {
                                    let led_item = |lbl: &'static str, on: bool| {
                                        let led_col = if on {
                                            srgb_hex(0x10B981)
                                        } else if pal.dark {
                                            srgb_hex(0x363D4E)
                                        } else {
                                            srgb_hex(0xB4BCCB)
                                        };
                                        v_flex()
                                            .items_center()
                                            .justify_center()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .w(px(10.0))
                                                    .h(px(3.0))
                                                    .rounded(px(99.0))
                                                    .bg(led_col)
                                                    .when(on, |d| {
                                                        d.shadow(vec![BoxShadow {
                                                            color: hex_alpha(0x10B981, 0x80),
                                                            offset: point(px(0.0), px(0.0)),
                                                            blur_radius: px(5.0),
                                                            spread_radius: px(0.5),
                                                            inset: false,
                                                        }])
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .font_family(mono.clone())
                                                    .text_size(px(crate::typography::TYPE_HARDWARE_SILKSCREEN))
                                                    .line_height(px(9.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(if on {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .child(lbl),
                                            )
                                    };

                                    chassis.child(
                                        v_flex()
                                            .gap(px(geo.gap_px))
                                            // CNC 凹槽金属状态灯牌（与 F 排精确等高）
                                            .child(
                                                h_flex()
                                                    .w(px(geo.unit_w(4.0)))
                                                    .h(px(geo.f_row_h))
                                                    .px(px(10.0))
                                                    .rounded(px(5.5))
                                                    .bg(if pal.dark {
                                                        srgb_hex(0x151820)
                                                    } else {
                                                        srgb_hex(0xE2E6EF)
                                                    })
                                                    .border_1()
                                                    .border_color(plate_border)
                                                    .items_center()
                                                    .justify_around()
                                                    .child(led_item("NUM", lock_num))
                                                    .child(led_item("CAPS", lock_caps))
                                                    .child(led_item("SCR", lock_scr)),
                                            )
                                            .child(div().h(px(geo.section_gap)))
                                            .child(
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .children(KB_NUMPAD_ROW1.iter().map(|spec| {
                                                        render_cap(*spec, geo.key_h, false, cx)
                                                    })),
                                            )
                                            .child(
                                                h_flex()
                                                    .gap(px(geo.gap_px))
                                                    .items_start()
                                                    .child(
                                                        v_flex()
                                                            .gap(px(geo.gap_px))
                                                            .children(KB_NUMPAD_LEFT_ROWS.iter().map(
                                                                |row| {
                                                                    h_flex().gap(px(geo.gap_px)).children(
                                                                        row.iter().map(|spec| {
                                                                            render_cap(
                                                                                *spec, geo.key_h,
                                                                                false, cx,
                                                                            )
                                                                        }),
                                                                    )
                                                                },
                                                            )),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .gap(px(geo.gap_px))
                                                            .child(render_cap(
                                                                KB_NUMPAD_PLUS,
                                                                tall_h,
                                                                false,
                                                                cx,
                                                            ))
                                                            .child(render_cap(
                                                                KB_NUMPAD_ENTER,
                                                                tall_h,
                                                                false,
                                                                cx,
                                                            )),
                                                    ),
                                            ),
                                    )
                                }),
                        ),
                ),
            )
            // 底部图例 + 交互式单键透视仪表条
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "低频", "Low")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(3.0))
                                    .items_center()
                                    .children(legend_swatches.into_iter().map(|col| {
                                        div()
                                            .w(px(18.0))
                                            .h(px(8.0))
                                            .rounded(px(2.5))
                                            .bg(col)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "高频峰值", "Peak")),
                            ),
                    )
                    .child(if let Some((lbl, full_name, cnt, rank)) = selected_key_info {
                        let pct = if total_vk_hits > 0 {
                            (cnt as f64 / total_vk_hits as f64) * 100.0
                        } else {
                            0.0
                        };
                        let rank_txt = if rank > 0 {
                            fmt_bilingual(
                                " · 排名 #{{rank}}",
                                " · Rank #{{rank}}",
                                &[("rank", &rank.to_string())],
                            )
                        } else {
                            String::new()
                        };
                        h_dir()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(render_mini_pbt_badge(lbl, true, pal))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(fmt_bilingual(
                                        "{{key}} · {{count}} 次 · {{pct}}%{{rank}}",
                                        "{{key}} · {{count}} hits · {{pct}}%{{rank}}",
                                        &[
                                            ("key", full_name),
                                            ("count", &format_thousands(cnt)),
                                            ("pct", &format!("{pct:.1}")),
                                            ("rank", &rank_txt),
                                        ],
                                    )),
                            )
                            .child(
                                div()
                                    .id("stats-clear-selected-vk")
                                    .px(px(5.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stats_perf.stats_selected_vk = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::t_or("", "取消选中", "Clear")),
                            )
                            .into_any_element()
                    } else if let Some((_, lbl, full_name, cnt)) = peak_key {
                        let pct = if total_vk_hits > 0 {
                            (cnt as f64 / total_vk_hits as f64) * 100.0
                        } else {
                            0.0
                        };
                        h_dir()
                            .px(px(10.0))
                            .py(px(4.0))
                            .rounded(px(R_CHIP))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(7.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .size(px(7.0))
                                    .flex_shrink_0()
                                    .rounded(px(99.0))
                                    .bg(srgb_hex(0xF59E0B)),
                            )
                            .child(render_mini_pbt_badge(lbl, false, pal))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(fmt_bilingual(
                                        "周期最高频：{{key}} · {{count}} 次 · {{pct}}%（点击任意键可透视详情）",
                                        "Peak key: {{key}} · {{count}} hits · {{pct}}% (Click any key for details)",
                                        &[
                                            ("key", full_name),
                                            ("count", &format_thousands(cnt)),
                                            ("pct", &format!("{pct:.1}")),
                                        ],
                                    )),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "当前周期暂无按键记录，点击或悬停任意键帽查看详情",
                                "No keystrokes recorded in this period. Click or hover any key for details.",
                            ))
                            .into_any_element()
                    }),
            )
    }

    // ── 0.00px 槽位同轴平滑面积趋势图（含实时垂直准星线，零矩形块污染）──────
    fn render_smooth_area_chart(
        &self,
        points: &[TrendBarPoint],
        trend_peak: u64,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if points.is_empty() {
            return div()
                .w_full()
                .min_w_0()
                .h(px(196.0))
                .px(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_center()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .text_color(pal.text_muted)
                        .child(i18n::t_or(
                            "",
                            "暂无历史趋势样本，日常使用后将自动按日汇总",
                            "No trend history yet. Daily summaries will appear automatically as you type.",
                        )),
                )
                .into_any_element();
        }

        let y_max = compute_nice_axis_max(trend_peak);
        let y_ticks: [u64; 4] = [y_max, (y_max * 2) / 3, y_max / 3, 0];
        let n = points.len();
        let label_step = if n <= 12 {
            1
        } else if n <= 22 {
            2
        } else {
            4
        };

        let ratios: Vec<f32> = points
            .iter()
            .map(|p| (p.keys as f32 / y_max.max(1) as f32).clamp(0.0, 1.0))
            .collect();
        let peak_idx = if trend_peak > 0 {
            points.iter().position(|p| p.keys == trend_peak)
        } else {
            None
        };
        let hover_idx = self.stats_perf.stats_trend_hover_idx.filter(|&i| i < n);

        let stroke_col = pal.accent;
        let fill_top = hex_alpha(pal.accent_hex, if pal.dark { 0x48 } else { 0x2E });
        let fill_bot = hex_alpha(pal.accent_hex, 0x03);
        let grid_col = pal.divider;
        let guide_col = hex_alpha(pal.accent_hex, if pal.dark { 0x70 } else { 0x55 });
        let surface_dot = pal.surface_bg;
        let halo_col = hex_alpha(pal.accent_hex, if pal.dark { 0x42 } else { 0x2A });
        let peak_halo = hex_alpha(0xF59E0B, if pal.dark { 0x44 } else { 0x32 });
        let peak_col = srgb_hex(0xD97706);
        let mono = cached_mono_font_family();

        let chart_canvas = canvas(
            |_bounds, _w, _cx| (),
            move |bounds: Bounds<Pixels>, _, window, _cx| {
                let x0 = f32::from(bounds.origin.x);
                let y0 = f32::from(bounds.origin.y);
                let w = f32::from(bounds.size.width).max(8.0);
                let h = f32::from(bounds.size.height).max(8.0);
                let pad_top = 24.0f32;
                let pad_bot = 8.0f32;
                let usable_h = (h - pad_top - pad_bot).max(8.0);

                // 1. 4 档极轻水平参考网格线
                for g in 0..4 {
                    let gy = y0 + pad_top + (g as f32 / 3.0) * usable_h;
                    window.paint_quad(fill(
                        Bounds::new(point(px(x0), px(gy)), size(px(w), px(1.0))),
                        grid_col,
                    ));
                }

                // 2. 0.00px 槽位中心对齐算法（与下方 n 个 flex_1 日期列严格同轴）
                let coords: Vec<(f32, f32)> = ratios
                    .iter()
                    .enumerate()
                    .map(|(i, &r)| {
                        let cx = compute_chart_slot_center_x(x0, w, n, i);
                        let cy = y0 + pad_top + (1.0 - r) * usable_h;
                        (cx, cy)
                    })
                    .collect();

                let base_y = y0 + pad_top + usable_h;

                if coords.len() >= 2 {
                    let m = coords.len();
                    let mut deltas = vec![0.0f32; m - 1];
                    let mut h_dx = vec![1.0f32; m - 1];
                    for i in 0..(m - 1) {
                        let dx = (coords[i + 1].0 - coords[i].0).max(1e-3);
                        h_dx[i] = dx;
                        deltas[i] = (coords[i + 1].1 - coords[i].1) / dx;
                    }
                    let mut tangents = vec![0.0f32; m];
                    tangents[0] = deltas[0];
                    tangents[m - 1] = deltas[m - 2];
                    for i in 1..(m - 1) {
                        if deltas[i - 1] * deltas[i] <= 0.0 {
                            tangents[i] = 0.0;
                        } else {
                            tangents[i] = 0.5 * (deltas[i - 1] + deltas[i]);
                        }
                    }
                    for i in 0..(m - 1) {
                        let d = deltas[i];
                        if d.abs() < 1e-6 {
                            tangents[i] = 0.0;
                            tangents[i + 1] = 0.0;
                        } else {
                            let alpha = tangents[i] / d;
                            let beta = tangents[i + 1] / d;
                            let sq = alpha * alpha + beta * beta;
                            if sq > 9.0 {
                                let tau = 3.0 / sq.sqrt();
                                tangents[i] = tau * alpha * d;
                                tangents[i + 1] = tau * beta * d;
                            }
                        }
                    }

                    // 渐变面积填充
                    let mut area = PathBuilder::fill();
                    area.move_to(point(px(coords[0].0), px(base_y)));
                    area.line_to(point(px(coords[0].0), px(coords[0].1)));
                    for i in 0..(m - 1) {
                        let dx = h_dx[i];
                        let c1x = coords[i].0 + dx / 3.0;
                        let c1y = (coords[i].1 + tangents[i] * dx / 3.0).clamp(y0 + pad_top, base_y);
                        let c2x = coords[i + 1].0 - dx / 3.0;
                        let c2y = (coords[i + 1].1 - tangents[i + 1] * dx / 3.0).clamp(y0 + pad_top, base_y);
                        area.cubic_bezier_to(
                            point(px(coords[i + 1].0), px(coords[i + 1].1)),
                            point(px(c1x), px(c1y)),
                            point(px(c2x), px(c2y)),
                        );
                    }
                    area.line_to(point(px(coords[m - 1].0), px(base_y)));
                    area.close();
                    if let Ok(path) = area.build() {
                        window.paint_path(
                            path,
                            linear_gradient(
                                180.0,
                                linear_color_stop(fill_top, 0.0),
                                linear_color_stop(fill_bot, 1.0),
                            ),
                        );
                    }

                    // 悬停精致 1px 垂直准星线（彻底取代丑陋块状矩形）
                    if let Some(hi) = hover_idx {
                        let hx = coords[hi].0;
                        window.paint_quad(fill(
                            Bounds::new(point(px(hx - 0.5), px(y0 + pad_top - 4.0)), size(px(1.0), px(usable_h + 4.0))),
                            guide_col,
                        ));
                    }

                    // 平滑主趋势描边
                    let mut stroke = PathBuilder::stroke(px(2.2));
                    stroke.move_to(point(px(coords[0].0), px(coords[0].1)));
                    for i in 0..(m - 1) {
                        let dx = h_dx[i];
                        let c1x = coords[i].0 + dx / 3.0;
                        let c1y = (coords[i].1 + tangents[i] * dx / 3.0).clamp(y0 + pad_top, base_y);
                        let c2x = coords[i + 1].0 - dx / 3.0;
                        let c2y = (coords[i + 1].1 - tangents[i + 1] * dx / 3.0).clamp(y0 + pad_top, base_y);
                        stroke.cubic_bezier_to(
                            point(px(coords[i + 1].0), px(coords[i + 1].1)),
                            point(px(c1x), px(c1y)),
                            point(px(c2x), px(c2y)),
                        );
                    }
                    if let Ok(path) = stroke.build() {
                        window.paint_path(path, stroke_col);
                    }
                }

                // 3. 数据节点圆点（悬停点与峰值点绘制精致双环）
                for (i, &(cx_pt, cy_pt)) in coords.iter().enumerate() {
                    let is_hovered = hover_idx == Some(i);
                    let is_peak = peak_idx == Some(i);
                    if is_hovered {
                        let r_halo = 8.5f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_halo), px(cy_pt - r_halo)), size(px(r_halo * 2.0), px(r_halo * 2.0))),
                                halo_col,
                            )
                            .corner_radii(px(r_halo)),
                        );
                        let r_out = 4.6f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_out), px(cy_pt - r_out)), size(px(r_out * 2.0), px(r_out * 2.0))),
                                stroke_col,
                            )
                            .corner_radii(px(r_out)),
                        );
                        let r_in = 2.0f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_in), px(cy_pt - r_in)), size(px(r_in * 2.0), px(r_in * 2.0))),
                                surface_dot,
                            )
                            .corner_radii(px(r_in)),
                        );
                    } else if is_peak {
                        let r_halo = 7.0f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_halo), px(cy_pt - r_halo)), size(px(r_halo * 2.0), px(r_halo * 2.0))),
                                peak_halo,
                            )
                            .corner_radii(px(r_halo)),
                        );
                        let r_out = 4.0f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_out), px(cy_pt - r_out)), size(px(r_out * 2.0), px(r_out * 2.0))),
                                peak_col,
                            )
                            .corner_radii(px(r_out)),
                        );
                        let r_in = 1.8f32;
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_in), px(cy_pt - r_in)), size(px(r_in * 2.0), px(r_in * 2.0))),
                                surface_dot,
                            )
                            .corner_radii(px(r_in)),
                        );
                    } else if n <= 14 || ratios[i] > 0.0 {
                        let r_out = if n <= 12 { 3.2f32 } else { 2.2f32 };
                        window.paint_quad(
                            fill(
                                Bounds::new(point(px(cx_pt - r_out), px(cy_pt - r_out)), size(px(r_out * 2.0), px(r_out * 2.0))),
                                stroke_col,
                            )
                            .corner_radii(px(r_out)),
                        );
                        if n <= 12 {
                            let r_in = 1.5f32;
                            window.paint_quad(
                                fill(
                                    Bounds::new(point(px(cx_pt - r_in), px(cy_pt - r_in)), size(px(r_in * 2.0), px(r_in * 2.0))),
                                    surface_dot,
                                )
                                .corner_radii(px(r_in)),
                            );
                        }
                    }
                }
            },
        )
        .size_full();

        v_flex()
            .gap(px(6.0))
            .child(
                h_flex()
                    .h(px(172.0))
                    .w_full()
                    .gap(px(8.0))
                    .items_stretch()
                    // 左侧 4 档等宽 Y 轴刻度
                    .child(
                        v_flex()
                            .w(px(40.0))
                            .h_full()
                            .pt(px(18.0))
                            .pb(px(4.0))
                            .justify_between()
                            .items_end()
                            .children(y_ticks.into_iter().map(|val| {
                                div()
                                    .font_family(mono.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(&format_compact_axis(val)))
                            })),
                    )
                    // 右侧画布 + 透明无染块悬停探测列（外层容器双保险：鼠标任意速度滑出均立即清零准星）
                    .child(
                        div()
                            .id("stats-curve-stage")
                            .relative()
                            .flex_1()
                            .h_full()
                            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                                if !*hovered && this.stats_perf.stats_trend_hover_idx.is_some() {
                                    this.stats_perf.stats_trend_hover_idx = None;
                                    cx.notify();
                                }
                            }))
                            .child(chart_canvas)
                            .child(
                                h_flex()
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .children(points.iter().enumerate().map(|(idx, pt)| {
                                        let is_peak = peak_idx == Some(idx);
                                        let is_hov = hover_idx == Some(idx);
                                        let show_badge = is_hov || (hover_idx.is_none() && is_peak);
                                        div()
                                            .id(SharedString::from(format!("stats-curve-hit-{idx}")))
                                            .flex_1()
                                            .h_full()
                                            .cursor_pointer()
                                            .flex()
                                            .flex_col()
                                            .items_center()
                                            .justify_start()
                                            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                                                if *hovered {
                                                    if this.stats_perf.stats_trend_hover_idx != Some(idx) {
                                                        this.stats_perf.stats_trend_hover_idx = Some(idx);
                                                        cx.notify();
                                                    }
                                                } else if this.stats_perf.stats_trend_hover_idx == Some(idx) {
                                                    this.stats_perf.stats_trend_hover_idx = None;
                                                    cx.notify();
                                                }
                                            }))
                                            .when(show_badge, |col| {
                                                col.child(
                                                    div()
                                                        .mt(px(1.0))
                                                        .h(px(18.0))
                                                        .px(px(6.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .whitespace_nowrap()
                                                        .rounded(px(99.0))
                                                        .bg(if is_hov {
                                                            pal.accent_soft
                                                        } else {
                                                            hex_alpha(0xD97706, if pal.dark { 0x34 } else { 0x1A })
                                                        })
                                                        .border_1()
                                                        .border_color(if is_hov {
                                                            pal.accent_border
                                                        } else {
                                                            hex_alpha(0xD97706, if pal.dark { 0x60 } else { 0x3A })
                                                        })
                                                        .font_family(mono.clone())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(if is_hov {
                                                            pal.accent_text
                                                        } else {
                                                            srgb_hex(if pal.dark { 0xFBBF24 } else { 0xB45309 })
                                                        })
                                                        .child(ltr_isolate(&format_compact_axis(pt.keys))),
                                                )
                                            })
                                    })),
                            ),
                    ),
            )
            // 底部 0.00px 同轴 X 轴日期标签（恒定单行高，字体粗细切换零垂直位移）
            .child(
                h_flex()
                    .pl(px(48.0))
                    .w_full()
                    .h(px(18.0))
                    .items_center()
                    .overflow_hidden()
                    .children(points.iter().enumerate().map(|(idx, pt)| {
                        let is_active = hover_idx == Some(idx) || (hover_idx.is_none() && peak_idx == Some(idx));
                        let show_label = idx == 0
                            || idx + 1 == n
                            || (idx % label_step == 0 && (n - 1 - idx) >= (label_step / 2).max(1));
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .font_family(mono.clone())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if is_active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .text_color(if is_active { pal.text_primary } else { pal.text_muted })
                            .child(if show_label {
                                ltr_isolate(&pt.axis_label)
                            } else {
                                SharedString::default()
                            })
                    })),
            )
            .into_any_element()
    }

    pub(super) fn aggregate_stats_view(&self) -> StatsAggregate {
        let mut agg = StatsAggregate::default();
        match self.stats_perf.stats_range {
            "today" => {
                accumulate_day_stats(&self.stats_perf.stats_today, &mut agg);
                if agg.period_keys == 0 && agg.left_clicks == 0 && agg.right_clicks == 0 {
                    if let Some(last) = self.stats_perf.stats_history.last() {
                        accumulate_day_stats(last, &mut agg);
                    }
                }
            }
            "7d" => {
                let start = self.stats_perf.stats_history.len().saturating_sub(7);
                for day in &self.stats_perf.stats_history[start..] {
                    accumulate_day_stats(day, &mut agg);
                }
                if self.stats_perf.stats_history.is_empty() {
                    accumulate_day_stats(&self.stats_perf.stats_today, &mut agg);
                }
            }
            "month" => {
                let ym_prefix = self
                    .stats_perf.stats_history
                    .last()
                    .and_then(|d| d.get("date").and_then(Value::as_str))
                    .and_then(|s| s.get(..7))
                    .unwrap_or("");
                let mut matched = 0usize;
                for day in &self.stats_perf.stats_history {
                    let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
                    if ym_prefix.is_empty() || dstr.starts_with(ym_prefix) {
                        accumulate_day_stats(day, &mut agg);
                        matched += 1;
                    }
                }
                if matched == 0 {
                    accumulate_day_stats(&self.stats_perf.stats_today, &mut agg);
                }
            }
            "year" => {
                let y_prefix = self
                    .stats_perf.stats_history
                    .last()
                    .and_then(|d| d.get("date").and_then(Value::as_str))
                    .and_then(|s| s.get(..4))
                    .unwrap_or("");
                let mut matched = 0usize;
                for day in &self.stats_perf.stats_history {
                    let dstr = day.get("date").and_then(Value::as_str).unwrap_or("");
                    if y_prefix.is_empty() || dstr.starts_with(y_prefix) {
                        accumulate_day_stats(day, &mut agg);
                        matched += 1;
                    }
                }
                if matched == 0 {
                    accumulate_day_stats(&self.stats_perf.stats_today, &mut agg);
                }
            }
            _ => {
                for day in &self.stats_perf.stats_history {
                    accumulate_day_stats(day, &mut agg);
                }
            }
        }
        agg
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 5. 高定原子子件（KPI 瓷卡 / 迷你 3D PBT 键帽徽章）与纯数学辅助函数
// ─────────────────────────────────────────────────────────────────────────────

fn render_kpi_card(
    id: &'static str,
    label: impl Into<SharedString>,
    icon_name: &'static str,
    value: String,
    subtitle: String,
    accent_value: bool,
    split_ratio: Option<f32>,
    pal: GpuiPalette,
) -> impl IntoElement {
    let mono = cached_mono_font_family();
    elevated_card(pal)
        .id(id)
        .flex_1()
        .min_w(px(130.0))
        .p(px(14.0))
        .gap(px(8.0))
        .child(
            h_dir()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(label.into()),
                )
                .child(
                    div()
                        .size(px(26.0))
                        .flex_shrink_0()
                        .rounded(px(7.0))
                        .bg(if accent_value { pal.accent_soft } else { pal.control_track })
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(lucide_svg(icon_name, 13.5).text_color(if accent_value {
                            pal.accent_text
                        } else {
                            pal.text_muted
                        })),
                ),
        )
        .child(
            div()
                .w_full()
                .text_start_dir()
                .font_family(mono)
                .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                .line_height(crate::typography::spx(26.0))
                .font_weight(FontWeight::BOLD)
                .text_color(if accent_value { pal.accent_text } else { pal.text_primary })
                .child(ltr_isolate(&value)),
        )
        .child(
            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(4.5))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .truncate()
                        .child(subtitle),
                )
                .when_some(split_ratio, |col, ratio| {
                    col.child(
                        div()
                            .w_full()
                            .h(px(3.5))
                            .rounded(px(99.0))
                            .bg(pal.control_track)
                            .overflow_hidden()
                            .flex()
                            .when(is_rtl(), |d| d.justify_end())
                            .child(
                                div()
                                    .w(gpui_kit::relative(ratio))
                                    .h_full()
                                    .rounded(px(99.0))
                                    .bg(pal.accent),
                            ),
                    )
                }),
        )
}

fn render_mini_pbt_badge(label: &str, active: bool, pal: GpuiPalette) -> impl IntoElement {
    let mono = cached_mono_font_family();
    let (bg, border, fg) = if active {
        (pal.accent, pal.accent_border, pal.on_accent)
    } else if pal.dark {
        (srgb_hex(0x272B36), srgb_hex(0x3B4152), srgb_hex(0xE4E7F0))
    } else {
        (srgb_hex(0xFFFFFF), srgb_hex(0xD4D9E3), srgb_hex(0x272A34))
    };
    div()
        .h(px(22.0))
        .min_w(px(26.0))
        .px(px(7.0))
        .rounded(px(5.0))
        .bg(bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(border)
        .flex()
        .items_center()
        .justify_center()
        .font_family(mono)
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(ltr_isolate(label))
}

pub(super) fn compute_chart_slot_center_x(x0: f32, w: f32, n: usize, idx: usize) -> f32 {
    if n == 0 {
        return x0 + w * 0.5;
    }
    x0 + ((idx as f32 + 0.5) / n as f32) * w
}

fn format_keycap_compact_count(n: u64) -> String {
    if n >= 100_000 {
        format!("{}k", n / 1_000)
    } else if n >= 10_000 {
        format!("{:.0}k", n as f64 / 1_000.0)
    } else if n >= 1_000 {
        format!("{:.1}k", n as f64 / 1_000.0)
    } else {
        n.to_string()
    }
}

pub(super) fn compute_nice_axis_max(peak: u64) -> u64 {
    if peak == 0 {
        return 100;
    }
    let exp = (peak as f64).log10().floor().max(0.0);
    let base = 10f64.powf(exp);
    let frac = peak as f64 / base;
    let nice = if frac <= 1.2 {
        1.2
    } else if frac <= 1.5 {
        1.5
    } else if frac <= 2.0 {
        2.0
    } else if frac <= 3.0 {
        3.0
    } else if frac <= 5.0 {
        5.0
    } else if frac <= 7.5 {
        7.5
    } else {
        10.0
    };
    ((nice * base).ceil() as u64).max(peak).max(3)
}

pub(super) fn format_compact_axis(n: u64) -> String {
    if n >= 1_000_000 {
        let v = n as f64 / 1_000_000.0;
        if v >= 10.0 {
            format!("{v:.0}M")
        } else {
            format!("{v:.1}M")
        }
    } else if n >= 1_000 {
        let v = n as f64 / 1_000.0;
        if v >= 100.0 {
            format!("{v:.0}k")
        } else {
            format!("{v:.1}k")
        }
    } else {
        n.to_string()
    }
}

pub(super) fn format_thousands(n: u64) -> String {
    let s = n.to_string();
    let bytes = s.as_bytes();
    let len = bytes.len();
    if len <= 3 {
        return s;
    }
    let mut out = String::with_capacity(len + (len - 1) / 3);
    for (i, &b) in bytes.iter().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push(',');
        }
        out.push(b as char);
    }
    out
}

fn accumulate_day_stats(v: &Value, dst: &mut StatsAggregate) {
    dst.period_keys = dst.period_keys.saturating_add(
        v.get("totalKeys")
            .or_else(|| v.get("keyCount"))
            .or_else(|| v.get("totalKeystrokes"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
    );
    dst.left_clicks = dst
        .left_clicks
        .saturating_add(v.get("leftClicks").and_then(Value::as_u64).unwrap_or(0));
    dst.right_clicks = dst
        .right_clicks
        .saturating_add(v.get("rightClicks").and_then(Value::as_u64).unwrap_or(0));
    dst.mouse_distance_px += v
        .get("mouseDistance")
        .and_then(Value::as_f64)
        .filter(|d| d.is_finite() && *d >= 0.0)
        .unwrap_or(0.0);
    dst.scrolls = dst
        .scrolls
        .saturating_add(v.get("scrolls").and_then(Value::as_u64).unwrap_or(0));

    if let Some(obj) = v
        .get("keyMap")
        .or_else(|| v.get("keyCounts"))
        .and_then(Value::as_object)
    {
        for (k, c) in obj {
            if let (Ok(vk), Some(cnt)) = (k.parse::<u32>(), c.as_u64()) {
                if cnt > 0 && vk <= 511 {
                    let entry = dst.vk_counts.entry(vk).or_insert(0);
                    *entry = entry.saturating_add(cnt);
                }
            }
        }
    }
}

fn is_leap_year(y: i32) -> bool {
    (y % 4 == 0 && y % 100 != 0) || (y % 400 == 0)
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(y) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m64 = m as u64;
    let doy = (153 * (if m64 > 2 { m64 - 3 } else { m64 + 9 }) + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as u32, d as u32)
}

fn parse_ymd(s: &str) -> Option<(i32, u32, u32)> {
    let bytes = s.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let y = s.get(0..4)?.parse::<i32>().ok()?;
    let m = s.get(5..7)?.parse::<u32>().ok()?;
    let d = s.get(8..10)?.parse::<u32>().ok()?;
    if !(1..=12).contains(&m) || d == 0 || d > days_in_month(y, m) {
        return None;
    }
    Some((y, m, d))
}

fn format_ymd(y: i32, m: u32, d: u32) -> String {
    format!("{y:04}-{m:02}-{d:02}")
}

fn local_anchor_ymd(history: &[Value], today: &Value) -> (i32, u32, u32) {
    if let Some(s) = today.get("date").and_then(Value::as_str) {
        if let Some(ymd) = parse_ymd(s) {
            return ymd;
        }
    }
    let sys_days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() as i64 + 8 * 3600) / 86_400)
        .unwrap_or(0);
    let sys_ymd = civil_from_days(sys_days);
    if let Some(last_s) = history.last().and_then(|d| d.get("date").and_then(Value::as_str)) {
        if let Some(last_ymd) = parse_ymd(last_s) {
            if days_from_civil(last_ymd.0, last_ymd.1, last_ymd.2)
                > days_from_civil(sys_ymd.0, sys_ymd.1, sys_ymd.2)
            {
                return last_ymd;
            }
        }
    }
    sys_ymd
}

pub(super) fn build_trend_series_calendar_filled(
    history: &[Value],
    today: &Value,
    range: &str,
) -> (Vec<TrendBarPoint>, u64) {
    let read_pair = |day: &Value| -> (u64, u64) {
        let k = day
            .get("totalKeys")
            .or_else(|| day.get("keyCount"))
            .or_else(|| day.get("totalKeystrokes"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let c = day.get("leftClicks").and_then(Value::as_u64).unwrap_or(0)
            + day.get("rightClicks").and_then(Value::as_u64).unwrap_or(0);
        (k, c)
    };

    let (ay, am, ad) = local_anchor_ymd(history, today);
    let anchor_str = format_ymd(ay, am, ad);

    let mut by_date: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for day in history {
        if let Some(dstr) = day.get("date").and_then(Value::as_str) {
            if dstr.len() >= 10 {
                by_date.insert(dstr[..10].to_string(), read_pair(day));
            }
        }
    }
    let (tk, tc) = read_pair(today);
    if tk > 0 || tc > 0 {
        let entry = by_date.entry(anchor_str).or_insert((0, 0));
        entry.0 = entry.0.max(tk);
        entry.1 = entry.1.max(tc);
    }

    if range == "year" {
        let mut by_month: HashMap<u32, (u64, u64)> = HashMap::new();
        for (dstr, &(k, c)) in &by_date {
            if let Some((y, m, _)) = parse_ymd(dstr) {
                if y == ay {
                    let slot = by_month.entry(m).or_insert((0, 0));
                    slot.0 = slot.0.saturating_add(k);
                    slot.1 = slot.1.saturating_add(c);
                }
            }
        }
        let mut pts = Vec::with_capacity(12);
        let loc = i18n::locale_code();
        const EN_MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun",
            "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        for m in 1..=12u32 {
            let (k, c) = by_month.get(&m).copied().unwrap_or((0, 0));
            let axis_label = match loc.as_str() {
                "zh" | "zh-TW" | "ja" => format!("{m}月"),
                "ko" => format!("{m}월"),
                _ => EN_MONTHS[(m - 1) as usize].to_string(),
            };
            pts.push(TrendBarPoint {
                axis_label,
                tooltip_title: format!("{ay:04}-{m:02}"),
                keys: k,
                clicks: c,
            });
        }
        let jan1 = days_from_civil(ay, 1, 1);
        let cur = days_from_civil(ay, am, ad);
        let elapsed_days = (cur - jan1 + 1).max(1) as u64;
        return (pts, elapsed_days);
    }

    if range == "month" {
        let mut pts = Vec::with_capacity(ad as usize);
        for d in 1..=ad {
            let key = format_ymd(ay, am, d);
            let (k, c) = by_date.get(&key).copied().unwrap_or((0, 0));
            pts.push(TrendBarPoint {
                axis_label: format!("{d}"),
                tooltip_title: key,
                keys: k,
                clicks: c,
            });
        }
        return (pts, (ad as u64).max(1));
    }

    let end_day = days_from_civil(ay, am, ad);
    let mut pts = Vec::with_capacity(7);
    for offset in (0..7i64).rev() {
        let (y, m, d) = civil_from_days(end_day - offset);
        let key = format_ymd(y, m, d);
        let (k, c) = by_date.get(&key).copied().unwrap_or((0, 0));
        pts.push(TrendBarPoint {
            axis_label: format!("{m:02}-{d:02}"),
            tooltip_title: key,
            keys: k,
            clicks: c,
        });
    }
    (pts, 7)
}

pub(super) fn vk_to_canonical_entry(vk: u32) -> (u32, String) {
    match vk {
        0x08 => (0x08, "Backspace".to_string()),
        0x09 => (0x09, "Tab".to_string()),
        0x0D => (0x0D, "Enter".to_string()),
        0x10D => (0x10D, "NumEnter".to_string()),
        0x13 => (0x13, "Pause".to_string()),
        0x14 => (0x14, "CapsLock".to_string()),
        0x1B => (0x1B, "Esc".to_string()),
        0x20 => (0x20, "Space".to_string()),
        0x21 => (0x21, "PgUp".to_string()),
        0x22 => (0x22, "PgDn".to_string()),
        0x23 => (0x23, "End".to_string()),
        0x24 => (0x24, "Home".to_string()),
        0x25 => (0x25, "Left".to_string()),
        0x26 => (0x26, "Up".to_string()),
        0x27 => (0x27, "Right".to_string()),
        0x28 => (0x28, "Down".to_string()),
        0x2C => (0x2C, "PrtSc".to_string()),
        0x2D => (0x2D, "Insert".to_string()),
        0x2E => (0x2E, "Delete".to_string()),
        0x30..=0x39 => (vk, char::from_u32(vk).unwrap_or('0').to_string()),
        0x41..=0x5A => (vk, char::from_u32(vk).unwrap_or('A').to_string()),
        0x5B => (0x5B, "LWin".to_string()),
        0x5C => (0x5C, "RWin".to_string()),
        0x5D => (0x5D, "Menu".to_string()),
        0x60..=0x69 => (vk, format!("Num {}", vk - 0x60)),
        0x6A => (0x6A, "Num *".to_string()),
        0x6B => (0x6B, "Num +".to_string()),
        0x6D => (0x6D, "Num -".to_string()),
        0x6E => (0x6E, "Num .".to_string()),
        0x6F => (0x6F, "Num /".to_string()),
        0x70..=0x7B => (vk, format!("F{}", vk - 0x6F)),
        0x90 => (0x90, "NumLock".to_string()),
        0x91 => (0x91, "ScrLock".to_string()),
        0x10 | 0xA0 => (0xA0, "LShift".to_string()),
        0xA1 => (0xA1, "RShift".to_string()),
        0x11 | 0xA2 => (0xA2, "LCtrl".to_string()),
        0xA3 => (0xA3, "RCtrl".to_string()),
        0x12 | 0xA4 => (0xA4, "LAlt".to_string()),
        0xA5 => (0xA5, "RAlt".to_string()),
        0xBA => (0xBA, ";".to_string()),
        0xBB => (0xBB, "=".to_string()),
        0xBC => (0xBC, ",".to_string()),
        0xBD => (0xBD, "-".to_string()),
        0xBE => (0xBE, ".".to_string()),
        0xBF => (0xBF, "/".to_string()),
        0xC0 => (0xC0, "`".to_string()),
        0xDB => (0xDB, "[".to_string()),
        0xDC => (0xDC, "\\".to_string()),
        0xDD => (0xDD, "]".to_string()),
        0xDE => (0xDE, "'".to_string()),
        other => (other, format!("VK_{other}")),
    }
}

pub(super) fn build_top_keys_ranking(vk_counts: &HashMap<u32, u64>) -> Vec<(u32, String, u64)> {
    let mut merged: HashMap<u32, (String, u64)> = HashMap::new();
    for (&vk, &cnt) in vk_counts {
        if cnt == 0 {
            continue;
        }
        let (canon, label) = vk_to_canonical_entry(vk);
        merged
            .entry(canon)
            .and_modify(|(_, sum)| *sum = sum.saturating_add(cnt))
            .or_insert((label, cnt));
    }
    let mut list: Vec<(u32, String, u64)> = merged
        .into_iter()
        .map(|(canon, (lbl, cnt))| (canon, lbl, cnt))
        .collect();
    list.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f_row_aligns_to_zero_subpixel_error_with_all_five_alpha_rows() {
        for &(stage_w, layout) in &[(780.0f32, "104"), (1024.0, "104"), (840.0, "87"), (660.0, "60")] {
            let geo = compute_keyboard_geometry(stage_w, layout);
            let f_total = 13.0 * geo.unit_px + 9.0 * geo.gap_px + geo.f_gap_esc + geo.f_gap_mid + geo.f_gap_right;
            assert!((f_total - geo.main_width).abs() < 0.01, "F-row mismatch on {layout} @ {stage_w}");
            for row in KB_MAIN_ALPHA_ROWS {
                let row_w: f32 = row.iter().map(|k| geo.unit_w(k.units)).sum::<f32>()
                    + (row.len().saturating_sub(1) as f32) * geo.gap_px;
                assert!((row_w - geo.main_width).abs() < 0.01, "Alpha row mismatch on {layout}");
            }
        }
    }

    #[test]
    fn keycap_heat_palettes_are_fully_opaque_and_distinguish_idle_alpha_vs_mod() {
        for dark in [false, true] {
            let pal = GpuiPalette::from_tokens(dark, "blue");
            let idle_a = compute_keycap_visual(0, 200, KeyRole::Alpha, "theme", pal);
            let idle_m = compute_keycap_visual(0, 200, KeyRole::Modifier, "theme", pal);
            assert_ne!(idle_a.face_top, idle_m.face_top);
            for mode in ["theme", "nebula", "thermal"] {
                for cnt in [0u64, 10, 60, 140, 200] {
                    let v = compute_keycap_visual(cnt, 200, KeyRole::Alpha, mode, pal);
                    assert!((v.face_top.a - 1.0).abs() < 1e-4, "opaque face required for {mode}");
                    assert!((v.skirt.a - 1.0).abs() < 1e-4, "opaque skirt required for {mode}");
                }
            }
        }
    }

    #[test]
    fn chart_slot_centers_align_exactly_with_flex_columns() {
        let w = 700.0f32;
        assert!((compute_chart_slot_center_x(10.0, w, 7, 0) - 60.0).abs() < 0.01);
        assert!((compute_chart_slot_center_x(10.0, w, 7, 6) - 660.0).abs() < 0.01);
        assert_eq!(format_keycap_compact_count(235), "235");
        assert_eq!(format_keycap_compact_count(1_540), "1.5k");
        assert_eq!(format_keycap_compact_count(22_400), "22k");
    }
}
