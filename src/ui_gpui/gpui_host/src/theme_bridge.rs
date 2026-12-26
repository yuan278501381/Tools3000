// ─────────────────────────────────────────────────────────────────────────────
// theme_bridge.rs — Tools3000 现代宝石色盘 + 5 档世界级表面材质光学引擎
//
// 审美基准（融合 Studio Alabaster 瓷白 / Obsidian Atelier 曜石 / Windows 11 原生 DWM 云母与亚克力）：
//   1. 6 款 WebView2 同源现代宝石主题强调色：
//      宝石蓝 (#2563EB / #3B82F6)、冰川青 (#0891B2 / #06B6D4)、紫罗兰 (#7C3AED / #8B5CF6)、
//      翡翠绿 (#059669 / #10B981)、琥珀金 (#D97706 / #F59E0B)、珊瑚红 (#E11D48 / #F43F5E)，
//      并向后兼容 "emerald" -> "mint"、"rose" -> "coral" 旧 ID 映射；
//   2. 5 档正交表面材质（默认 `mica` · 方案 A：Win11 开箱原生云母，Win10 / 虚拟机自动平滑降级纯净瓷纸）：
//      - `mica`     云母轻透 (DWMSBT_MAINWINDOW)：外框/侧栏轻透壁纸色相，内容纸张高对比悬浮；
//      - `mica_alt` 深层云母 (DWMSBT_TABBEDWINDOW)：更浓郁温润的多标签云母氛围光晕；
//      - `acrylic`  磨砂亚克力 (DWMSBT_TRANSIENTWINDOW)：官方满帧零卡顿实时毛玻璃；
//      - `solid`    纯净瓷纸 (Studio Alabaster / Obsidian Atelier)：矿石微冷白瓷 / 曜石炭黑；
//      - `warm`     护眼暖纸 (Warm Editorial)：温润米杏宣纸 / 暖炭咖啡，零额外 GPU 开销；
//   3. 字体引擎零失真：O(1) DirectWrite 探针锁定单一合法字族，严禁传递 CSS 逗号栈。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};
use std::time::Duration;

use gpui_kit::component::scroll::ScrollbarMode;
use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{
    font, hsla, App, Hsla, SharedString, Window, WindowBackgroundAppearance, WindowId,
};
pub use crate::color_management::{calibrate_srgb_hsla, calibrated_rgb, calibrated_rgba};
use crate::typography::{
    current_prefer_hinted_cjk_font, current_ui_scale_factor, fpx, scaled_rem_size_px,
    set_ui_scale_pref, spx, sync_ui_scale_for_monitor, ui_scale_revision, TYPE_BODY,
};
use serde_json::Value;
use tools3000_design_tokens::ui_scale::{normalize_ui_scale_pref, DEFAULT_PREF};
use tools3000_design_tokens::{
    find_bundled_noto_sans_sc_font, preferred_font_stack_for_locale_and_scale,
};
use tools3000_win32_shell::{
    probe_backdrop_capabilities, resolve_effective_dwm_backdrop, DwmBackdropMode,
};

/// 5 档世界级表面材质（支持运行期热切换与跨系统安全降级）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SurfaceMaterial {
    Mica = 0,
    MicaAlt = 1,
    Acrylic = 2,
    Solid = 3,
    Warm = 4,
}

/// 材质缩略预览渲染原型（纯视觉风格描述，与具体材质枚举完全解耦）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialSwatchKind {
    /// 对角氛围渐变透底 + 半透玻璃内容层（适用于云母类壁纸吸色材质）
    AmbientGradient,
    /// 双光斑/渐变透底 + 磨砂晶粒霜面玻璃层（适用于亚克力/毛玻璃材质）
    FrostedGlass,
    /// 实体纸面底板 + 细描边双区卡片（适用于瓷纸/暖纸等高对比实底材质）
    OpaquePaper,
}

/// 单一明暗态下的材质缩略预览色板（全部采用 0xRRGGBB + Alpha 编码，支持 const 注册表）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialSwatchPalette {
    /// 底板起始色（渐变起点或实底背景色）
    pub bg_start_hex: u32,
    /// 底板终点色（与 `bg_start_hex` 相同时绘制纯净实底，不同时绘制平滑线性渐变）
    pub bg_end_hex: u32,
    /// 渐变角度（度）
    pub gradient_angle_deg: u16,
    /// 左侧微缩侧栏色与透明度
    pub sidebar_hex: u32,
    pub sidebar_alpha: u8,
    /// 右侧微缩主卡片色与透明度
    pub card_hex: u32,
    pub card_alpha: u8,
    /// 描边色与透明度（`border_alpha == 0` 时自动沿用 `pal.border_hairline`）
    pub border_hex: u32,
    pub border_alpha: u8,
    /// 底层折射光晕 A / B（供 `has_frosted_grain` / `FrostedGlass` 绘制柔和透光色斑）
    pub glow_a_hex: u32,
    pub glow_a_alpha: u8,
    pub glow_b_hex: u32,
    pub glow_b_alpha: u8,
}

/// 材质缩略预览统一元数据（承载浅深双态色板、渲染原型与磨砂点阵开关）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialPreviewSwatchSpec {
    pub kind: MaterialSwatchKind,
    pub has_frosted_grain: bool,
    pub light: MaterialSwatchPalette,
    pub dark: MaterialSwatchPalette,
}

#[derive(Debug, Clone, Copy)]
pub struct MaterialSpec {
    pub material: SurfaceMaterial,
    pub id: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub short_tag_zh: &'static str,
    pub short_tag_en: &'static str,
    pub desc_zh: &'static str,
    pub desc_en: &'static str,
    pub requires_win11_dwm: bool,
    pub preview_swatch_spec: MaterialPreviewSwatchSpec,
}

impl MaterialSpec {
    /// 当前活跃语种下的材质名称（自动查 16 语种词典，回退双语真源）
    pub fn localized_label(&self) -> SharedString {
        crate::i18n::t_or("", self.label_zh, self.label_en)
    }

    /// 当前活跃语种下的短特性标签
    pub fn localized_short_tag(&self) -> SharedString {
        crate::i18n::t_or("", self.short_tag_zh, self.short_tag_en)
    }

    /// 当前活跃语种下的完整材质说明
    pub fn localized_desc(&self) -> String {
        crate::i18n::t_or_str("", self.desc_zh, self.desc_en)
    }
}

pub const MATERIAL_PRESETS: &[MaterialSpec] = &[
    MaterialSpec {
        material: SurfaceMaterial::Mica,
        id: "mica",
        label_zh: "云母轻透",
        label_en: "Mica",
        short_tag_zh: "推荐",
        short_tag_en: "Recommended",
        desc_zh: "Win11 原生柔和吸取壁纸色相，静谧高级",
        desc_en: "Native Windows 11 backdrop gently tinted by your desktop wallpaper",
        requires_win11_dwm: true,
        preview_swatch_spec: MaterialPreviewSwatchSpec {
            kind: MaterialSwatchKind::AmbientGradient,
            has_frosted_grain: false,
            light: MaterialSwatchPalette {
                bg_start_hex: 0xE6ECF4,
                bg_end_hex: 0xECE9F4,
                gradient_angle_deg: 135,
                sidebar_hex: 0xFFFFFF,
                sidebar_alpha: 0x70,
                card_hex: 0xFFFFFF,
                card_alpha: 0xDE,
                border_hex: 0x000000,
                border_alpha: 0,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
            dark: MaterialSwatchPalette {
                bg_start_hex: 0x1E2532,
                bg_end_hex: 0x262234,
                gradient_angle_deg: 135,
                sidebar_hex: 0x94A3B8,
                sidebar_alpha: 0x1E,
                card_hex: 0x1A1E29,
                card_alpha: 0xC2,
                border_hex: 0x000000,
                border_alpha: 0,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
        },
    },
    MaterialSpec {
        material: SurfaceMaterial::MicaAlt,
        id: "mica_alt",
        label_zh: "深层云母",
        label_en: "Mica Alt",
        short_tag_zh: "浓郁",
        short_tag_en: "Rich",
        desc_zh: "更丰富的壁纸氛围层次，多窗沉浸感拉满",
        desc_en: "Deeper wallpaper-tinted tabbed surface with richer ambient depth",
        requires_win11_dwm: true,
        preview_swatch_spec: MaterialPreviewSwatchSpec {
            kind: MaterialSwatchKind::AmbientGradient,
            has_frosted_grain: false,
            light: MaterialSwatchPalette {
                bg_start_hex: 0xD2DFEE,
                bg_end_hex: 0xDDD5EC,
                gradient_angle_deg: 135,
                sidebar_hex: 0xFFFFFF,
                sidebar_alpha: 0x48,
                card_hex: 0xFFFFFF,
                card_alpha: 0xA8,
                border_hex: 0x182032,
                border_alpha: 0x1C,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
            dark: MaterialSwatchPalette {
                bg_start_hex: 0x1D2D44,
                bg_end_hex: 0x302348,
                gradient_angle_deg: 135,
                sidebar_hex: 0x9BB2D6,
                sidebar_alpha: 0x26,
                card_hex: 0x1C2130,
                card_alpha: 0x94,
                border_hex: 0xDCE8FF,
                border_alpha: 0x22,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
        },
    },
    MaterialSpec {
        material: SurfaceMaterial::Acrylic,
        id: "acrylic",
        label_zh: "磨砂亚克力",
        label_en: "Acrylic",
        short_tag_zh: "毛玻璃",
        short_tag_en: "Frosted",
        desc_zh: "实时透出背后窗口光影的霜面玻璃质感",
        desc_en: "Frosted translucent glass revealing soft light from windows behind",
        requires_win11_dwm: true,
        preview_swatch_spec: MaterialPreviewSwatchSpec {
            kind: MaterialSwatchKind::FrostedGlass,
            has_frosted_grain: true,
            light: MaterialSwatchPalette {
                bg_start_hex: 0xD4E8F8,
                bg_end_hex: 0xEAE0F5,
                gradient_angle_deg: 120,
                sidebar_hex: 0xFFFFFF,
                sidebar_alpha: 0x62,
                card_hex: 0xFFFFFF,
                card_alpha: 0xAE,
                border_hex: 0x162036,
                border_alpha: 0x22,
                glow_a_hex: 0x60A5FA,
                glow_a_alpha: 0x48,
                glow_b_hex: 0xC084FC,
                glow_b_alpha: 0x38,
            },
            dark: MaterialSwatchPalette {
                bg_start_hex: 0x143242,
                bg_end_hex: 0x2A1F3D,
                gradient_angle_deg: 120,
                sidebar_hex: 0x121622,
                sidebar_alpha: 0x60,
                card_hex: 0x202638,
                card_alpha: 0x8E,
                border_hex: 0xDCEAFF,
                border_alpha: 0x2A,
                glow_a_hex: 0x38BDF8,
                glow_a_alpha: 0x46,
                glow_b_hex: 0xA855F7,
                glow_b_alpha: 0x3A,
            },
        },
    },
    MaterialSpec {
        material: SurfaceMaterial::Solid,
        id: "solid",
        label_zh: "纯净瓷纸",
        label_en: "Solid Ceramic",
        short_tag_zh: "锐利",
        short_tag_en: "Crisp",
        desc_zh: "矿石白瓷与曜石炭黑实底，零干扰最高对比",
        desc_en: "Opaque mineral ceramic & obsidian surface for maximum contrast",
        requires_win11_dwm: false,
        preview_swatch_spec: MaterialPreviewSwatchSpec {
            kind: MaterialSwatchKind::OpaquePaper,
            has_frosted_grain: false,
            light: MaterialSwatchPalette {
                bg_start_hex: 0xEEF0F4,
                bg_end_hex: 0xEEF0F4,
                gradient_angle_deg: 0,
                sidebar_hex: 0xFFFFFF,
                sidebar_alpha: 0xFF,
                card_hex: 0xFFFFFF,
                card_alpha: 0xFF,
                border_hex: 0x18181B,
                border_alpha: 0x14,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
            dark: MaterialSwatchPalette {
                bg_start_hex: 0x0E1014,
                bg_end_hex: 0x0E1014,
                gradient_angle_deg: 0,
                sidebar_hex: 0x1B1E26,
                sidebar_alpha: 0xFF,
                card_hex: 0x1B1E26,
                card_alpha: 0xFF,
                border_hex: 0xFFFFFF,
                border_alpha: 0x14,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
        },
    },
    MaterialSpec {
        material: SurfaceMaterial::Warm,
        id: "warm",
        label_zh: "护眼暖纸",
        label_en: "Warm Paper",
        short_tag_zh: "柔和",
        short_tag_en: "Soft",
        desc_zh: "米杏宣纸与暖炭咖啡人因色调，久看不累眼",
        desc_en: "Warm editorial ivory & espresso paper tones for long reading comfort",
        requires_win11_dwm: false,
        preview_swatch_spec: MaterialPreviewSwatchSpec {
            kind: MaterialSwatchKind::OpaquePaper,
            has_frosted_grain: false,
            light: MaterialSwatchPalette {
                bg_start_hex: 0xEFECE4,
                bg_end_hex: 0xEFECE4,
                gradient_angle_deg: 0,
                sidebar_hex: 0xFFFDF9,
                sidebar_alpha: 0xFF,
                card_hex: 0xFFFDF9,
                card_alpha: 0xFF,
                border_hex: 0x292524,
                border_alpha: 0x1A,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
            dark: MaterialSwatchPalette {
                bg_start_hex: 0x161310,
                bg_end_hex: 0x161310,
                gradient_angle_deg: 0,
                sidebar_hex: 0x25211C,
                sidebar_alpha: 0xFF,
                card_hex: 0x25211C,
                card_alpha: 0xFF,
                border_hex: 0xF5F0E8,
                border_alpha: 0x18,
                glow_a_hex: 0x000000,
                glow_a_alpha: 0,
                glow_b_hex: 0x000000,
                glow_b_alpha: 0,
            },
        },
    },
];

/// 单一事实源材质规格检索（新增材质只需在 `MATERIAL_PRESETS` 注册，业务层 0 枚举硬编码）
pub fn find_material_spec(material: SurfaceMaterial) -> &'static MaterialSpec {
    MATERIAL_PRESETS
        .iter()
        .find(|spec| spec.material == material)
        .unwrap_or(&MATERIAL_PRESETS[0])
}

/// 按规范 ID 或别名检索材质规格（兼容旧 ID 自动归一）
#[allow(dead_code)]
pub fn find_material_spec_by_id(id: &str) -> &'static MaterialSpec {
    find_material_spec(SurfaceMaterial::from_id(id))
}

impl SurfaceMaterial {
    pub fn from_id(id: &str) -> Self {
        match id.trim().to_ascii_lowercase().as_str() {
            "mica" | "auto" | "" => Self::Mica,
            "mica_alt" | "mica-alt" | "micaalt" => Self::MicaAlt,
            "acrylic" | "frosted" | "glass" => Self::Acrylic,
            "solid" | "ceramic" | "opaque" | "paper" => Self::Solid,
            "warm" | "warm_tint" | "editorial" => Self::Warm,
            _ => Self::Mica,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
            Self::Solid => "solid",
            Self::Warm => "warm",
        }
    }

    pub const fn dwm_mode(self) -> DwmBackdropMode {
        match self {
            Self::Mica => DwmBackdropMode::Mica,
            Self::MicaAlt => DwmBackdropMode::MicaAlt,
            Self::Acrylic => DwmBackdropMode::Acrylic,
            Self::Solid | Self::Warm => DwmBackdropMode::None,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::Mica,
            1 => Self::MicaAlt,
            2 => Self::Acrylic,
            3 => Self::Solid,
            4 => Self::Warm,
            _ => Self::Mica,
        }
    }
}

/// 进程级当前激活材质（默认方案 A：`SurfaceMaterial::Mica`，全 5 窗实时共享单一事实源）
static ACTIVE_SURFACE_MATERIAL: AtomicU8 = AtomicU8::new(SurfaceMaterial::Mica as u8);
/// 进程级当前激活明暗模式单一事实源（0=未初始化, 1=浅色, 2=深色），防止重开窗口误用过期闭包副本
static ACTIVE_DARK_MODE: AtomicU8 = AtomicU8::new(0);
/// 进程级当前激活强调色单一事实源
static ACTIVE_ACCENT_ID: OnceLock<RwLock<String>> = OnceLock::new();

#[inline]
pub fn current_surface_material() -> SurfaceMaterial {
    SurfaceMaterial::from_u8(ACTIVE_SURFACE_MATERIAL.load(Ordering::Acquire))
}

#[inline]
pub fn set_current_surface_material(material: SurfaceMaterial) {
    ACTIVE_SURFACE_MATERIAL.store(material as u8, Ordering::Release);
}

#[inline]
pub fn current_effective_dark_mode(fallback: bool) -> bool {
    match ACTIVE_DARK_MODE.load(Ordering::Acquire) {
        1 => false,
        2 => true,
        _ => fallback,
    }
}

#[inline]
pub fn current_effective_accent_id(fallback: &str) -> String {
    ACTIVE_ACCENT_ID
        .get()
        .and_then(|lock| lock.read().ok().map(|s| s.clone()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| normalize_accent_id(fallback).to_string())
}

/// 纯函数：按材质与 Win11 DWM 能力裁决 GPUI 主应用窗的背景清除模式：
/// - 实体材质（纯净瓷纸 / 护眼暖纸）恒定返回 `Opaque`，解锁 GPUI 内置的 Windows DirectWrite
///   ClearType 3x 水平次像素抗锯齿（杜绝 Win11 1080p@100% 下被迫退化为纯灰度发糊）；
/// - 半透材质在 Win11 精确映射硬件材质枚举（`Mica` / `Acrylic` -> `MicaBackdrop`，
///   `MicaAlt` -> `MicaAltBackdrop`，均为预乘透明清屏），在 Win10 / 虚拟机 / RDP 安全降级为 `Opaque`。
#[inline]
pub const fn desired_gpui_background_appearance_for_capability(
    material: SurfaceMaterial,
    supports_win11_backdrop: bool,
) -> WindowBackgroundAppearance {
    if !supports_win11_backdrop {
        return WindowBackgroundAppearance::Opaque;
    }
    match material {
        SurfaceMaterial::Solid | SurfaceMaterial::Warm => WindowBackgroundAppearance::Opaque,
        SurfaceMaterial::MicaAlt => WindowBackgroundAppearance::MicaAltBackdrop,
        SurfaceMaterial::Mica | SurfaceMaterial::Acrylic => {
            WindowBackgroundAppearance::MicaBackdrop
        }
    }
}

/// 纯函数：判断 GPUI 主窗是否真正跨越了「实底 ClearType (`Opaque`) <-> 半透透明清屏 (`!Opaque`)」边界。
///
/// 零闪烁核心原理：
///   - GPUI + D3D11 内部仅区分 `Opaque`（不透明清屏 + ClearType）与非 `Opaque`（透明清屏 + 灰度抗锯齿）；
///   - 任意两种半透材质互切（`Mica <-> MicaAlt <-> Acrylic`）或半透下切换深浅色时，绝不再调用
///     `win.set_background_appearance(...)`，彻底消灭 GPUI 私自向 Win32 重写 `DWMSBT_MAINWINDOW(2)`
///     引发的双重 DWM 乒乓闪烁以及与 `win32_shell::dwm_backdrop_cache` 脱节！
#[inline]
pub const fn should_sync_gpui_background_appearance(
    current: WindowBackgroundAppearance,
    target: WindowBackgroundAppearance,
) -> bool {
    matches!(current, WindowBackgroundAppearance::Opaque)
        != matches!(target, WindowBackgroundAppearance::Opaque)
}

/// 纯函数：推导 GPUI `set_background_appearance` 直接写入 Win32 `DWMWA_SYSTEMBACKDROP_TYPE` 的对应材质
#[inline]
pub const fn gpui_written_dwm_backdrop_mode(
    appearance: WindowBackgroundAppearance,
) -> Option<DwmBackdropMode> {
    match appearance {
        WindowBackgroundAppearance::MicaBackdrop => Some(DwmBackdropMode::Mica),
        WindowBackgroundAppearance::MicaAltBackdrop => Some(DwmBackdropMode::MicaAlt),
        _ => None,
    }
}

/// 返回 GPUI D3D11 主应用窗（设置中心 / 搜索 / To Do / 翻译 / QuickLook）创建时应使用的背景清除模式
pub fn desired_gpui_background_appearance(material: SurfaceMaterial) -> WindowBackgroundAppearance {
    let cap = probe_backdrop_capabilities();
    desired_gpui_background_appearance_for_capability(material, cap.supports_win11_backdrop)
}

static MAIN_APP_WINDOW_BG: OnceLock<Mutex<HashMap<WindowId, WindowBackgroundAppearance>>> =
    OnceLock::new();

/// 登记主应用窗口 ID 及其创建时的初始 GPUI 背景模式（设置 / 搜索 / To Do / 翻译 / QuickLook），
/// 使其仅在真正跨越「实底 <-> 半透」边界时同步切换 GPUI 背景模式，绝不误触透明悬浮弹窗与同态重刷
pub fn register_main_window_id(id: WindowId) {
    let initial_bg = desired_gpui_background_appearance(current_surface_material());
    if let Ok(mut guard) = MAIN_APP_WINDOW_BG
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
    {
        guard.insert(id, initial_bg);
    }
}

fn sync_main_windows_gpui_background_appearance(
    target: WindowBackgroundAppearance,
    current_window: Option<&mut Window>,
    cx: &mut App,
) -> usize {
    let live_ids: HashSet<WindowId> = cx.windows().into_iter().map(|h| h.window_id()).collect();
    let windows_to_update: HashSet<WindowId> = {
        let lock = MAIN_APP_WINDOW_BG.get_or_init(|| Mutex::new(HashMap::new()));
        let Ok(mut guard) = lock.lock() else {
            return 0;
        };
        guard.retain(|id, _| live_ids.contains(id));
        guard
            .iter()
            .filter_map(|(&id, &cur_bg)| {
                should_sync_gpui_background_appearance(cur_bg, target).then_some(id)
            })
            .collect()
    };
    if windows_to_update.is_empty() {
        return 0;
    }

    let mut updated_ids: Vec<WindowId> = Vec::with_capacity(windows_to_update.len());
    let skip_id = if let Some(w) = current_window {
        let wid = w.window_handle().window_id();
        if windows_to_update.contains(&wid) {
            w.set_background_appearance(target);
            updated_ids.push(wid);
        }
        Some(wid)
    } else {
        None
    };

    for handle in cx.windows() {
        let wid = handle.window_id();
        if Some(wid) == skip_id || !windows_to_update.contains(&wid) {
            continue;
        }
        if handle
            .update(cx, |_, win, _| {
                win.set_background_appearance(target);
            })
            .is_ok()
        {
            updated_ids.push(wid);
        }
    }

    if !updated_ids.is_empty() {
        if let Ok(mut guard) = MAIN_APP_WINDOW_BG
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
        {
            for wid in &updated_ids {
                guard.insert(*wid, target);
            }
        }
        if let Some(written_mode) = gpui_written_dwm_backdrop_mode(target) {
            invoke_external_backdrop_mode_hook(written_mode);
        }
    }
    updated_ids.len()
}

/// 返回全窗悬浮弹窗（托盘右键菜单 / 超级面板）创建时应使用的背景清除模式：
/// - Win11 硬件材质主机恒定采用 `MicaBackdrop`（配合 `DWMWCP_ROUND` 与 `DWMWA_SYSTEMBACKDROP_TYPE` 真硬件 5 档材质）；
/// - Win10 / 虚拟机 / RDP 安全降级主机恒定采用 `Transparent`（保留无边框软件圆角实体壳）。
pub fn desired_gpui_popup_background_appearance() -> WindowBackgroundAppearance {
    let cap = probe_backdrop_capabilities();
    if cap.supports_win11_backdrop {
        WindowBackgroundAppearance::MicaBackdrop
    } else {
        WindowBackgroundAppearance::Transparent
    }
}

/// 零闪烁 2 阶段 DWM 切换时序裁决结果（防止半透明 <-> 实底切换出现 1 帧透底黑洞或重复玻璃刷新）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropTransitionOrder {
    /// 目标 DWM 态未变（如 瓷纸 <-> 暖纸、仅切换强调色或 IPC 回声）：跳过全量 DWM 变更
    SkipDwm,
    /// 先原子更新 Win11 DWM 底层材质，再刷 GPUI 新帧（适用于首次初始化、不透明 -> 半透明、半透明 -> 半透明、深浅色变化）
    SyncDwmBeforeTheme,
    /// 先呈递 100% 不透明新帧覆盖前缓冲，延迟 ~2 帧 vsync 后在实底画面背后静默关闭 `DWMSBT_NONE`
    /// （适用于 半透明 -> 纯净瓷纸/护眼暖纸，彻底消灭撤掉云母时暴露旧 alpha=0x2A 残帧的黑/白瞬闪）
    DeferDwmAfterOpaqueFrame,
}

/// 纯函数：根据前后有效 DWM 材质与深浅色，裁决零闪烁 DWM/D3D11 切换顺序
#[inline]
pub const fn resolve_backdrop_transition_order(
    prev: Option<(bool, DwmBackdropMode)>,
    next_dark: bool,
    next_effective: DwmBackdropMode,
) -> BackdropTransitionOrder {
    match prev {
        None => BackdropTransitionOrder::SyncDwmBeforeTheme,
        Some((prev_dark, prev_mode)) => {
            let mode_same = matches!(
                (prev_mode, next_effective),
                (DwmBackdropMode::None, DwmBackdropMode::None)
                    | (DwmBackdropMode::Mica, DwmBackdropMode::Mica)
                    | (DwmBackdropMode::Acrylic, DwmBackdropMode::Acrylic)
                    | (DwmBackdropMode::MicaAlt, DwmBackdropMode::MicaAlt)
            );
            if prev_dark == next_dark && mode_same {
                BackdropTransitionOrder::SkipDwm
            } else if !matches!(prev_mode, DwmBackdropMode::None)
                && matches!(next_effective, DwmBackdropMode::None)
            {
                BackdropTransitionOrder::DeferDwmAfterOpaqueFrame
            } else {
                BackdropTransitionOrder::SyncDwmBeforeTheme
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedThemeSignature {
    dark: bool,
    accent: String,
    material: SurfaceMaterial,
    icc_rev: u64,
    ui_scale_bits: u32,
    ui_scale_rev: u64,
    prefer_hinted_cjk: bool,
}

static LAST_APPLIED_THEME: OnceLock<Mutex<Option<AppliedThemeSignature>>> = OnceLock::new();
static LAST_DWM_BROADCAST: OnceLock<Mutex<Option<(bool, DwmBackdropMode)>>> = OnceLock::new();
static BACKDROP_TRANSITION_GEN: AtomicU64 = AtomicU64::new(0);
static UI_SCALE_BOOTSTRAPPED: AtomicBool = AtomicBool::new(false);

/// 定位 Tools3000 权威配置文件 `<appData>/config/config.json`（与 C++ `WinUtils::getAppDataDirectory` 100% 对齐）
pub fn resolve_tools3000_config_path() -> Option<std::path::PathBuf> {
    let root = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()?;
    Some(root.join("config").join("config.json"))
}

/// 纯函数：从 `config.json` 原文解析 `/general/uiScale` 并归一化为 `"auto"` 或 `"85".."150"`
pub fn parse_ui_scale_pref_from_config_json(raw: &str) -> String {
    let Ok(root) = serde_json::from_str::<Value>(raw) else {
        return DEFAULT_PREF.to_string();
    };
    let Some(val) = root.pointer("/general/uiScale") else {
        return DEFAULT_PREF.to_string();
    };
    if let Some(s) = val.as_str() {
        return normalize_ui_scale_pref(s);
    }
    if let Some(n) = val.as_f64() {
        return normalize_ui_scale_pref(&n.to_string());
    }
    DEFAULT_PREF.to_string()
}

/// 读取当前用户落盘配置中的 `/general/uiScale`（失败或缺失安全回退 `"auto"`）
pub fn read_ui_scale_pref_from_config() -> String {
    let Some(path) = resolve_tools3000_config_path() else {
        return DEFAULT_PREF.to_string();
    };
    match std::fs::read_to_string(path) {
        Ok(raw) => parse_ui_scale_pref_from_config_json(&raw),
        Err(_) => DEFAULT_PREF.to_string(),
    }
}

#[link(name = "shcore")]
extern "system" {
    fn GetDpiForMonitor(
        hmonitor: *mut core::ffi::c_void,
        dpi_type: u32,
        dpi_x: *mut u32,
        dpi_y: *mut u32,
    ) -> i32;
}

/// 探测当前活动显示器（光标所在显示器，回退主显示器）真实物理分辨率与 DPI 倍率（无 `window_shell` 反向依赖）
pub fn query_active_monitor_physical_metrics() -> (i32, i32, f32) {
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{
        EnumDisplaySettingsW, GetMonitorInfoW, MonitorFromPoint, DEVMODEW, ENUM_CURRENT_SETTINGS,
        MONITORINFO, MONITORINFOEXW, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};

    unsafe {
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        if !hmon.0.is_null() {
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            let got_info = GetMonitorInfoW(
                hmon,
                &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO,
            )
            .as_bool();

            let mut dpi_x: u32 = 96;
            let mut dpi_y: u32 = 96;
            let hr = GetDpiForMonitor(hmon.0, 0, &mut dpi_x, &mut dpi_y);
            let dpi_scale = if hr == 0 && dpi_x >= 96 {
                (dpi_x as f32 / 96.0).clamp(1.0, 4.0)
            } else {
                1.0
            };

            if got_info {
                let mut dm = DEVMODEW {
                    dmSize: std::mem::size_of::<DEVMODEW>() as u16,
                    ..Default::default()
                };
                if EnumDisplaySettingsW(
                    PCWSTR(mi.szDevice.as_ptr()),
                    ENUM_CURRENT_SETTINGS,
                    &mut dm,
                )
                .as_bool()
                    && dm.dmPelsWidth > 0
                    && dm.dmPelsHeight > 0
                {
                    return (dm.dmPelsWidth as i32, dm.dmPelsHeight as i32, dpi_scale);
                }
                let rw = (mi.monitorInfo.rcMonitor.right - mi.monitorInfo.rcMonitor.left).max(0);
                let rh = (mi.monitorInfo.rcMonitor.bottom - mi.monitorInfo.rcMonitor.top).max(0);
                if rw > 0 && rh > 0 {
                    return (rw, rh, dpi_scale);
                }
            }
        }
        let sw = GetSystemMetrics(SM_CXSCREEN).max(1920);
        let sh = GetSystemMetrics(SM_CYSCREEN).max(1080);
        (sw, sh, 1.0)
    }
}

/// 启动一次性初始化：读取 `config.json` `/general/uiScale` 并立即按当前活动显示器解析初始缩放倍率
pub fn ensure_ui_scale_initialized_from_config() -> f32 {
    if UI_SCALE_BOOTSTRAPPED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let pref = read_ui_scale_pref_from_config();
        set_ui_scale_pref(&pref);
        let (phys_w, phys_h, dpi_scale) = query_active_monitor_physical_metrics();
        return sync_ui_scale_for_monitor(phys_w, phys_h, dpi_scale);
    }
    current_ui_scale_factor()
}

/// 幂等同步单个 GPUI 窗口的 `rem_size` 至当前全局 UI 缩放倍率（整数像素对齐）
#[inline]
pub fn sync_window_rem_size(window: &mut Window) {
    let target = scaled_rem_size_px();
    if window.rem_size() != target {
        window.set_rem_size(target);
    }
}

/// 同步当前窗口与进程内其余全部已打开 GPUI 窗口的 `rem_size`（避开正在可变借用的窗口防重入）
fn sync_all_windows_rem_size(window: Option<&mut Window>, cx: &mut App) {
    let skip_id = if let Some(w) = window {
        sync_window_rem_size(w);
        Some(w.window_handle().window_id())
    } else {
        None
    };
    for handle in cx.windows() {
        if Some(handle.window_id()) == skip_id {
            continue;
        }
        let _ = handle.update(cx, |_, win, _| {
            sync_window_rem_size(win);
        });
    }
}

/// 格式化缩放即时反馈提示文案（供 `Ctrl+=`/`Ctrl+-`/`Ctrl+0` 快捷缩放后的 Toast / 状态条复用）
pub fn format_ui_scale_toast_label(pref: &str, resolved_factor: f32) -> String {
    let norm = normalize_ui_scale_pref(pref);
    let pct = (resolved_factor * 100.0).round().clamp(85.0, 150.0) as i32;
    let pct_s = pct.to_string();
    if norm == DEFAULT_PREF {
        let tmpl = crate::i18n::t_or_str(
            "",
            "界面缩放：自动 ({{pct}}%)",
            "UI Scale: Auto ({{pct}}%)",
        );
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[("pct", pct_s.as_str())],
            crate::i18n::is_rtl(),
        )
    } else {
        let tmpl = crate::i18n::t_or_str("", "界面缩放：{{pct}}%", "UI Scale: {{pct}}%");
        tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[("pct", pct_s.as_str())],
            crate::i18n::is_rtl(),
        )
    }
}

/// `main.rs` 与全部视图统一的 UI 缩放热更新入口：
/// - 归一化并持久化内存偏好 -> 基于当前活动显示器即时重算解析倍率 -> 刷新全局 GPUI `Theme` 字号与全 8 窗 `rem_size` 并触发全窗重绘。
pub fn apply_appearance_ui_scale_update(pref: &str, window: Option<&mut Window>, cx: &mut App) {
    UI_SCALE_BOOTSTRAPPED.store(true, Ordering::Release);
    set_ui_scale_pref(pref);
    let (phys_w, phys_h, dpi_scale) = query_active_monitor_physical_metrics();
    let _ = sync_ui_scale_for_monitor(phys_w, phys_h, dpi_scale);
    let dark = current_effective_dark_mode(detect_system_dark_mode());
    let accent = current_effective_accent_id("blue");
    apply_gpui_theme(dark, &accent, window, cx);
    cx.refresh_windows();
}

#[path = "../../../color/accents.rs"]
mod accents;
pub use accents::{find_accent_spec, normalize_accent_id, ACCENT_PRESETS};

#[inline]
pub fn hex_alpha(hex: u32, alpha_u8: u8) -> Hsla {
    calibrated_rgba(hex, alpha_u8)
}

#[derive(Debug, Clone, Copy)]
pub struct GpuiPalette {
    pub dark: bool,
    #[allow(dead_code)]
    pub material: SurfaceMaterial,
    pub translucent_active: bool,
    /// 外壳底色（与标题栏、侧栏无缝一体；Mica/Acrylic 下透出系统 DWM 质感，浅色亚克力补足 WinUI 3 乳白柔光层杜绝透暗发脏）
    pub window_bg: Hsla,
    /// 全窗悬浮浮层底板（托盘右键菜单、超级面板等无次级 `paper_bg` 的独立浮窗）：
    /// 浅色亚克力采用 Fluent 2 亮乳白高雾化柔光基底，确保压在深色壁纸/终端之上依然洁净通透
    pub floating_glass_bg: Hsla,
    pub titlebar_bg: Hsla,
    pub sidebar_bg: Hsla,
    /// 嵌入式主内容区纸张底色
    pub paper_bg: Hsla,
    /// 底部 24px 极细状态栏底色
    pub status_bar_bg: Hsla,
    /// 卡片 / 分组框纯净平面
    pub surface_bg: Hsla,
    /// 次级微抬平面（键帽/次级徽章/空态）
    pub surface_elevated: Hsla,
    /// 柔和中性悬停面
    #[allow(dead_code)]
    pub surface_hover: Hsla,
    /// 侧栏选中态浮片底色（浅色为纯白浮起瓷片，深色为微亮浮雕曜石片）
    pub nav_active_bg: Hsla,
    /// 居中二级/三级模态弹窗主体面（配套 `modal_scrim` 背幕，随 5 档材质四阶微晶透光与色温自适应）
    pub overlay_bg: Hsla,
    /// 无背幕直浮于正文之上的弹出卡/右键菜单面（顶栏语言与外观浮卡、ToDo 日历/菜单、搜索浮卡；高阻光微晶态防透字重影）
    pub popover_bg: Hsla,
    /// 居中模态弹窗全屏背幕遮罩（半透材质下清透烟蓝轻幕不压死背后的磨砂玻璃，暖纸为温润茶影幕）
    pub modal_scrim: Hsla,
    /// 浮层与模态弹窗专属微晶轮廓边框（强化 5 档材质悬浮景深）
    pub overlay_border: Hsla,
    /// 输入框平面
    pub input_bg: Hsla,
    /// 分段控制器中性底槽
    pub control_track: Hsla,
    /// 分段控制器激活块纯净底面
    pub control_active: Hsla,
    /// 极轻中性洗色（hover / 弱激活）
    pub wash: Hsla,
    /// 强中性洗色（pressed / 强调微灰）
    pub wash_strong: Hsla,
    /// 极细隔线（行间/状态栏边）
    pub divider: Hsla,
    pub border_hairline: Hsla,
    pub border_subtle: Hsla,
    pub border_strong: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub accent_hex: u32,
    /// 主强调色（用于 Switch、指示条、主确认按钮、选定边框）
    pub accent: Hsla,
    pub accent_hover: Hsla,
    /// 文字态强调色（深色下更高明度通透可读）
    pub accent_text: Hsla,
    pub accent_soft: Hsla,
    pub accent_border: Hsla,
    pub on_accent: Hsla,
    pub kbd_bg: Hsla,
    pub success: Hsla,
    pub warning: Hsla,
    pub danger: Hsla,
    /// 托盘 Bento 凹槽底色（随半透玻璃与暖纸/瓷纸色温自适应，消除业务视图硬编码材质特判）
    pub tray_well_bg: Hsla,
    /// 托盘高对比内嵌子井底色（贴图分组等二级控制槽）
    pub tray_pill_bg: Hsla,
    /// 托盘浮起瓷片/触发头表面底色
    pub tray_pill_surface: Hsla,
    /// 托盘未激活瓷片与控制行悬停底色
    pub tray_row_hover_bg: Hsla,
    /// 正文卡片轻盈投影色调（暖纸带温润茶影，其余为纯净中性投影）
    pub card_shadow_warm_tint: Hsla,
    /// 3D PBT 实体键帽光学色板（键面、顶侧边、底壁、印字、录制槽底/悬停）
    pub keycap_face_bg: Hsla,
    pub keycap_border: Hsla,
    pub keycap_wall_bottom: Hsla,
    pub keycap_text: Hsla,
    pub keycap_slot_bg: Hsla,
    pub keycap_slot_hover_bg: Hsla,
}

/// 纯函数：裁决单个窗口当前是否允许依赖 Win11 DWM 半透材质（`Mica` / `MicaAlt` / `Acrylic`）。
/// 正常窗口态与标准工作区最大化态保持原生硬件半透质感；一旦窗口通过任何路径进入真全屏或覆盖整块显示器物理边界
/// （Win11 DWM 可能撤销 SystemBackdrop 暴露 DirectComposition `(0,0,0,0)` 纯黑底色），自动降级为同明暗不透明色板，
/// 100% 杜绝浅色模式下露出 `#000000` 纯黑吞掉深灰文字。
#[inline]
pub const fn resolve_effective_translucent_for_window(
    supports_win11_backdrop: bool,
    fullscreen_or_full_monitor: bool,
) -> bool {
    supports_win11_backdrop && !fullscreen_or_full_monitor
}

impl GpuiPalette {
    /// 读取进程当前激活材质并构建完整光学色板（零侵入兼容全部既有调用点）
    pub fn from_tokens(dark: bool, accent_id: &str) -> Self {
        Self::from_tokens_with_material(dark, accent_id, current_surface_material())
    }

    /// 面向主应用窗口的防黑底安全色板构建入口：
    /// 正常态与标准工作区最大化态完整保留 5 档材质；若窗口覆盖整块显示器物理边界或进入真全屏，
    /// 立即回退为同明暗不透明瓷纸/暖纸色板，彻底封死浅色黑底错觉。
    pub fn from_tokens_with_fullscreen_guard(
        dark: bool,
        accent_id: &str,
        fullscreen_or_full_monitor: bool,
    ) -> Self {
        let material = current_surface_material();
        let supports_dwm = probe_backdrop_capabilities().supports_win11_backdrop;
        let allow_translucent =
            resolve_effective_translucent_for_window(supports_dwm, fullscreen_or_full_monitor);
        Self::build_palette(dark, accent_id, material, allow_translucent)
    }

    /// 显式指定材质与主机能力构建色板（供材质预览卡与确定性单元测试复用）
    pub fn from_tokens_with_material(
        dark: bool,
        accent_id: &str,
        material: SurfaceMaterial,
    ) -> Self {
        let supports_dwm = probe_backdrop_capabilities().supports_win11_backdrop;
        Self::build_palette(dark, accent_id, material, supports_dwm)
    }

    pub fn build_palette(
        dark: bool,
        accent_id: &str,
        material: SurfaceMaterial,
        supports_win11_backdrop: bool,
    ) -> Self {
        let spec = find_accent_spec(accent_id);
        let accent_hex = if dark { spec.dark_hex } else { spec.hex };
        let accent_hover_hex = if dark { spec.dark_hover_hex } else { spec.hover_hex };
        let accent_text_hex = if dark {
            spec.dark_text_hex
        } else {
            spec.light_text_hex
        };

        let accent = calibrated_rgb(accent_hex);
        let accent_hover = calibrated_rgb(accent_hover_hex);
        let accent_text = calibrated_rgb(accent_text_hex);
        let on_accent = calibrated_rgb(0xFFFFFF);

        let effective_dwm = resolve_effective_dwm_backdrop(material.dwm_mode(), supports_win11_backdrop);
        let translucent_active = effective_dwm != DwmBackdropMode::None;

        if dark {
            let (
                window_bg,
                paper_bg,
                surface_bg,
                surface_elevated,
                nav_active_bg,
                overlay_bg,
                popover_bg,
                modal_scrim,
                overlay_border,
                input_bg,
                control_active,
                text_primary,
                text_secondary,
                text_muted,
                kbd_bg,
            ) = match (material, translucent_active) {
                // 1. 深色 · 云母轻透 (Obsidian Mica：顶栏/侧栏轻盈透出壁纸微光，右侧主画布柔和漫射、卡片清晰浮起)
                (SurfaceMaterial::Mica, true) => (
                    hex_alpha(0x101218, 0x14),
                    hex_alpha(0x151822, 0x96),
                    hex_alpha(0x1E222E, 0xBC),
                    hex_alpha(0x262B3A, 0xC8),
                    hsla(0.0, 0.0, 1.0, 0.11),
                    calibrated_rgb(0x1C202B),
                    calibrated_rgb(0x1E222E),
                    hex_alpha(0x060912, 0x78),
                    hsla(220.0 / 360.0, 0.24, 0.84, 0.16),
                    hex_alpha(0x0E1016, 0xAA),
                    hex_alpha(0x2A2F3D, 0xDC),
                    calibrated_rgb(0xF4F4F6),
                    calibrated_rgb(0xADB2C0),
                    calibrated_rgb(0x828898),
                    hex_alpha(0x252935, 0xD8),
                ),
                // 2. 深色 · 深层云母 (Obsidian Mica Alt：近裸吃 DWMSBT_TABBEDWINDOW，右侧主画布显著提透，壁纸氛围漫射全窗)
                (SurfaceMaterial::MicaAlt, true) => (
                    hex_alpha(0x0E1118, 0x0A),
                    hex_alpha(0x141824, 0x62),
                    hex_alpha(0x1E2332, 0x96),
                    hex_alpha(0x272D40, 0xA8),
                    hsla(0.0, 0.0, 1.0, 0.13),
                    calibrated_rgb(0x181C2A),
                    calibrated_rgb(0x1A1E2D),
                    hex_alpha(0x060912, 0x74),
                    hsla(225.0 / 360.0, 0.28, 0.86, 0.18),
                    hex_alpha(0x0E1016, 0x98),
                    hex_alpha(0x2A2F3E, 0xD2),
                    calibrated_rgb(0xF5F6FA),
                    calibrated_rgb(0xBAC0CE),
                    calibrated_rgb(0x9299AC),
                    hex_alpha(0x252A36, 0xD0),
                ),
                // 3. 深色 · 磨砂亚克力 (Fluent 2 Layered Dark Acrylic 光学分层配方：
                //    Win11 DWMSBT_TRANSIENTWINDOW 深色自身已叠加系统级 ~60% 深灰雾化，GPUI 层改为「轻护栏 32% + 极轻透光沟槽 19% + 霜面浮卡 55%」：
                //    既能在背后垫纯白网页时稳守 AAA 正文对比度，又让卡片缝隙/页头/侧栏实时流动背后窗口的红绿蓝光影，与纯净瓷纸一秒区分！)
                (SurfaceMaterial::Acrylic, true) => (
                    hex_alpha(0x111520, 0x52),
                    hex_alpha(0x151A28, 0x30),
                    hex_alpha(0x202638, 0x8C),
                    hex_alpha(0x2A3248, 0x9E),
                    hsla(0.0, 0.0, 1.0, 0.15),
                    calibrated_rgb(0x1A202E),
                    calibrated_rgb(0x1C2232),
                    hex_alpha(0x060912, 0x68),
                    hsla(215.0 / 360.0, 0.36, 0.90, 0.24),
                    hex_alpha(0x0E121B, 0x96),
                    hex_alpha(0x2E3548, 0xD6),
                    calibrated_rgb(0xF7F8FA),
                    calibrated_rgb(0xCFD4E0),
                    calibrated_rgb(0xA8B0C4),
                    hex_alpha(0x282E3E, 0xD2),
                ),
                // 4. 深色 · 护眼暖纸 (Warm Espresso Obsidian：烘培浓缩咖啡低蓝光暖黑，全层级统一暖调)
                (SurfaceMaterial::Warm, _) => (
                    calibrated_rgb(0x171410),
                    calibrated_rgb(0x1F1B16),
                    calibrated_rgb(0x28231D),
                    calibrated_rgb(0x322C24),
                    calibrated_rgb(0x342E26),
                    calibrated_rgb(0x26221C),
                    calibrated_rgb(0x26221C),
                    hex_alpha(0x0E0B07, 0x99),
                    calibrated_rgb(0x3F372D),
                    calibrated_rgb(0x191612),
                    calibrated_rgb(0x39322A),
                    calibrated_rgb(0xF5F0E8),
                    calibrated_rgb(0xBDB3A6),
                    calibrated_rgb(0x8F8579),
                    calibrated_rgb(0x312C25),
                ),
                // 5. 深色 · 纯净瓷纸 / Win10 降级 (Obsidian Atelier，1:1 对齐 WebView2 曜石工坊)
                _ => (
                    calibrated_rgb(0x0E1014),
                    calibrated_rgb(0x13151B),
                    calibrated_rgb(0x1A1D25),
                    calibrated_rgb(0x222631),
                    calibrated_rgb(0x242834),
                    calibrated_rgb(0x1D2029),
                    calibrated_rgb(0x1D2029),
                    hex_alpha(0x000000, 0x94),
                    calibrated_rgb(0x363D4E),
                    calibrated_rgb(0x111319),
                    calibrated_rgb(0x2B303E),
                    calibrated_rgb(0xF4F4F6),
                    calibrated_rgb(0xA8ACB8),
                    calibrated_rgb(0x787D8C),
                    calibrated_rgb(0x252935),
                ),
            };

            // 零重复叠涂铁律：半透材质下仅由窗口根容器涂 1 层 window_bg，顶栏/侧栏/底栏严格透明以释放 100% DWM 硬件质感
            let chrome_layer_bg = if translucent_active {
                hsla(0.0, 0.0, 0.0, 0.0)
            } else {
                window_bg
            };

            let (
                tray_well_bg,
                tray_pill_bg,
                tray_pill_surface,
                tray_row_hover_bg,
                card_shadow_warm_tint,
                keycap_face_bg,
                keycap_border,
                keycap_wall_bottom,
                keycap_text,
                keycap_slot_bg,
                keycap_slot_hover_bg,
            ) = match material {
                SurfaceMaterial::Warm => (
                    hsla(0.0, 0.0, 0.0, 0.34),
                    hsla(0.0, 0.0, 0.0, 0.34),
                    calibrated_rgb(0x282420),
                    hsla(0.0, 0.0, 1.0, 0.055),
                    hex_alpha(0x160F08, 0x42),
                    calibrated_rgb(0x2F2A24),
                    calibrated_rgb(0x4C443B),
                    calibrated_rgb(0x15120F),
                    calibrated_rgb(0xF4EEE6),
                    calibrated_rgb(0x171411),
                    calibrated_rgb(0x1D1A16),
                ),
                _ => (
                    if translucent_active {
                        hsla(0.0, 0.0, 0.0, 0.22)
                    } else {
                        hsla(0.0, 0.0, 0.0, 0.34)
                    },
                    hsla(0.0, 0.0, 0.0, 0.34),
                    calibrated_rgb(0x1E222D),
                    hsla(0.0, 0.0, 1.0, 0.05),
                    hsla(0.0, 0.0, 0.0, 0.24),
                    calibrated_rgb(0x272D3C),
                    calibrated_rgb(0x3E475D),
                    calibrated_rgb(0x0F121A),
                    calibrated_rgb(0xEAF0FA),
                    calibrated_rgb(0x12151E),
                    calibrated_rgb(0x171B26),
                ),
            };

            let floating_glass_bg = if matches!(material, SurfaceMaterial::Acrylic) && translucent_active {
                // 深色亚克力托盘菜单与超级面板无次级 paper_bg 衬底：52.5% 深曜石霜面，既能压住纯白网页保 AAA 可读，又保留实时毛玻璃流动感
                hex_alpha(0x131724, 0x86)
            } else {
                window_bg
            };

            let (border_hairline, border_subtle, border_strong) =
                match (material, translucent_active) {
                    (SurfaceMaterial::Acrylic, true) => (
                        hsla(215.0 / 360.0, 0.34, 0.92, 0.11),
                        hsla(215.0 / 360.0, 0.36, 0.92, 0.165),
                        hsla(215.0 / 360.0, 0.38, 0.94, 0.28),
                    ),
                    (SurfaceMaterial::MicaAlt, true) => (
                        hsla(220.0 / 360.0, 0.24, 0.92, 0.088),
                        hsla(220.0 / 360.0, 0.26, 0.92, 0.125),
                        hsla(220.0 / 360.0, 0.28, 0.94, 0.22),
                    ),
                    _ => (
                        hsla(0.0, 0.0, 1.0, 0.072),
                        hsla(0.0, 0.0, 1.0, 0.095),
                        hsla(0.0, 0.0, 1.0, 0.175),
                    ),
                };

            Self {
                dark: true,
                material,
                translucent_active,
                window_bg,
                floating_glass_bg,
                titlebar_bg: chrome_layer_bg,
                sidebar_bg: chrome_layer_bg,
                paper_bg,
                status_bar_bg: chrome_layer_bg,
                surface_bg,
                surface_elevated,
                surface_hover: hsla(0.0, 0.0, 1.0, 0.055),
                nav_active_bg,
                overlay_bg,
                popover_bg,
                modal_scrim,
                overlay_border,
                input_bg,
                control_track: hsla(0.0, 0.0, 1.0, 0.068),
                control_active,
                wash: hsla(0.0, 0.0, 1.0, 0.048),
                wash_strong: hsla(0.0, 0.0, 1.0, 0.095),
                divider: hsla(0.0, 0.0, 1.0, 0.062),
                border_hairline,
                border_subtle,
                border_strong,
                text_primary,
                text_secondary,
                text_muted,
                accent_hex,
                accent,
                accent_hover,
                accent_text,
                accent_soft: hex_alpha(accent_hex, 0x26),
                accent_border: hex_alpha(accent_text_hex, 0x5C),
                on_accent,
                kbd_bg,
                success: calibrated_rgb(0x34D399),
                warning: calibrated_rgb(0xFBBF24),
                danger: calibrated_rgb(0xF87171),
                tray_well_bg,
                tray_pill_bg,
                tray_pill_surface,
                tray_row_hover_bg,
                card_shadow_warm_tint,
                keycap_face_bg,
                keycap_border,
                keycap_wall_bottom,
                keycap_text,
                keycap_slot_bg,
                keycap_slot_hover_bg,
            }
        } else {
            let (
                window_bg,
                paper_bg,
                surface_bg,
                surface_elevated,
                nav_active_bg,
                overlay_bg,
                popover_bg,
                modal_scrim,
                overlay_border,
                input_bg,
                control_active,
                ink_hex,
                text_primary,
                text_secondary,
                text_muted,
                kbd_bg,
            ) = match (material, translucent_active) {
                // 1. 浅色 · 云母轻透 (Studio Mica：外框无损承接原生云母，主画布轻透 73% 保持克制可读与柔光呼吸)
                (SurfaceMaterial::Mica, true) => (
                    hex_alpha(0xF6F7FA, 0x0C),
                    hex_alpha(0xFCFCFD, 0xBA),
                    hex_alpha(0xFFFFFF, 0xE2),
                    hex_alpha(0xF4F5F8, 0xDC),
                    hex_alpha(0xFFFFFF, 0xDE),
                    calibrated_rgb(0xF8FAFD),
                    calibrated_rgb(0xF9FBFE),
                    hex_alpha(0x121826, 0x36),
                    hex_alpha(0x182238, 0x1E),
                    hex_alpha(0xFFFFFF, 0xEA),
                    hex_alpha(0xFFFFFF, 0xEC),
                    0x18181Bu32,
                    calibrated_rgb(0x18181B),
                    calibrated_rgb(0x4E4E58),
                    calibrated_rgb(0x6B6B76),
                    hex_alpha(0xF4F4F5, 0xE4),
                ),
                // 2. 浅色 · 深层云母 (Studio Mica Alt：近裸 DWMSBT_TABBEDWINDOW + 48% 轻雾画布 + 74% 丝绒卡，壁纸色温漫射全窗)
                (SurfaceMaterial::MicaAlt, true) => (
                    hex_alpha(0xF4F6FC, 0x02),
                    hex_alpha(0xF9FAFE, 0x7A),
                    hex_alpha(0xFFFFFF, 0xBC),
                    hex_alpha(0xF2F4F9, 0xB2),
                    hex_alpha(0xFFFFFF, 0xC6),
                    calibrated_rgb(0xF4F6FC),
                    calibrated_rgb(0xF6F7FD),
                    hex_alpha(0x121826, 0x34),
                    hex_alpha(0x1E2542, 0x22),
                    hex_alpha(0xFFFFFF, 0xD8),
                    hex_alpha(0xFFFFFF, 0xDC),
                    0x18181Bu32,
                    calibrated_rgb(0x16161B),
                    calibrated_rgb(0x3F3F4B),
                    calibrated_rgb(0x5B5B68),
                    hex_alpha(0xF4F5F8, 0xD6),
                ),
                // 3. 浅色 · 磨砂亚克力 (Fluent 2 Layered Frosted Glass：
                //    Win11 DWMSBT_TRANSIENTWINDOW 浅色自身自带系统级雾化，GPUI 层采用「38% 冰霜护栏 + 18% 透光玻璃槽 + 65% 霜面浮卡」，
                //    既消除纯黑背景穿透时的左侧泥灰感、令侧栏清透洁净，又保持 <=49% 的低复合阻光让背后光影实时流动，极端纯黑背景下仍稳守 AAA 可读！)
                (SurfaceMaterial::Acrylic, true) => (
                    hex_alpha(0xF8FAFE, 0x60),
                    hex_alpha(0xFFFFFF, 0x2E),
                    hex_alpha(0xFFFFFF, 0xA6),
                    hex_alpha(0xF4F7FC, 0x9C),
                    hex_alpha(0xFFFFFF, 0xBA),
                    calibrated_rgb(0xF3F6FA),
                    calibrated_rgb(0xF5F8FC),
                    hex_alpha(0x121826, 0x2C),
                    hex_alpha(0x142038, 0x26),
                    hex_alpha(0xFFFFFF, 0xC8),
                    hex_alpha(0xFFFFFF, 0xD6),
                    0x18181Bu32,
                    calibrated_rgb(0x111116),
                    calibrated_rgb(0x2E2E38),
                    calibrated_rgb(0x464652),
                    hex_alpha(0xF4F5F8, 0xD2),
                ),
                // 4. 浅色 · 护眼暖纸 (Warm Editorial：Notion / Things 3 温润米杏宣纸感，全层级零冷白)
                (SurfaceMaterial::Warm, _) => (
                    calibrated_rgb(0xE9E3D8),
                    calibrated_rgb(0xF6F2E9),
                    calibrated_rgb(0xFFFDF8),
                    calibrated_rgb(0xEFEAE0),
                    calibrated_rgb(0xFFFDF8),
                    calibrated_rgb(0xFBF7EE),
                    calibrated_rgb(0xFCF8EE),
                    hex_alpha(0x2A2014, 0x44),
                    calibrated_rgb(0xDFD5C3),
                    calibrated_rgb(0xFFFDF8),
                    calibrated_rgb(0xFFFDF8),
                    0x292524u32,
                    calibrated_rgb(0x1F1D1A),
                    calibrated_rgb(0x55504A),
                    calibrated_rgb(0x756E67),
                    calibrated_rgb(0xF0EBE1),
                ),
                // 5. 浅色 · 纯净瓷纸 / Win10 降级 (Studio Alabaster：1:1 对齐 WebView2 Zinc 温润瓷白三层表面)
                _ => (
                    calibrated_rgb(0xF2F3F5),
                    calibrated_rgb(0xFAFAFA),
                    calibrated_rgb(0xFFFFFF),
                    calibrated_rgb(0xF4F4F5),
                    calibrated_rgb(0xFFFFFF),
                    calibrated_rgb(0xFFFFFF),
                    calibrated_rgb(0xFFFFFF),
                    hex_alpha(0x0F1117, 0x4D),
                    calibrated_rgb(0xD8DCE6),
                    calibrated_rgb(0xFFFFFF),
                    calibrated_rgb(0xFFFFFF),
                    0x18181Bu32,
                    calibrated_rgb(0x18181B),
                    calibrated_rgb(0x52525B),
                    calibrated_rgb(0x71717A),
                    calibrated_rgb(0xF4F4F5),
                ),
            };

            // 零重复叠涂铁律：半透材质下仅由窗口根容器涂 1 层 window_bg，顶栏/侧栏/底栏严格透明以释放 100% DWM 硬件质感
            let chrome_layer_bg = if translucent_active {
                hsla(0.0, 0.0, 0.0, 0.0)
            } else {
                window_bg
            };

            let floating_glass_bg = if matches!(material, SurfaceMaterial::Acrylic) && translucent_active {
                // 托盘菜单与超级面板无次级 paper_bg 衬底：49.4% 冰霜乳白，轻透流动且深墨菜单字在任意纯黑背景下稳守 AAA 对比度
                hex_alpha(0xF9FBFF, 0x7E)
            } else {
                window_bg
            };

            let (
                tray_well_bg,
                tray_pill_bg,
                tray_pill_surface,
                tray_row_hover_bg,
                card_shadow_warm_tint,
                keycap_face_bg,
                keycap_border,
                keycap_wall_bottom,
                keycap_text,
                keycap_slot_bg,
                keycap_slot_hover_bg,
            ) = match material {
                SurfaceMaterial::Warm => (
                    hex_alpha(0x292524, 0x0C),
                    hex_alpha(0x292524, 0x0C),
                    calibrated_rgb(0xFFFDF9),
                    hex_alpha(0xFFFDF9, 0xB8),
                    hex_alpha(0x3B2B1A, 0x0C),
                    calibrated_rgb(0xFDFBF7),
                    calibrated_rgb(0xDDD5C8),
                    calibrated_rgb(0xC6BCAC),
                    calibrated_rgb(0x2F281F),
                    calibrated_rgb(0xEFECE4),
                    calibrated_rgb(0xF5F2EB),
                ),
                _ => (
                    if translucent_active {
                        hex_alpha(0x18181B, 0x07)
                    } else {
                        hex_alpha(0x18181B, 0x0A)
                    },
                    hex_alpha(0x18181B, 0x0A),
                    calibrated_rgb(0xFFFFFF),
                    hex_alpha(0xFFFFFF, 0xA6),
                    hsla(0.0, 0.0, 0.0, 0.038),
                    calibrated_rgb(0xFCFDFE),
                    calibrated_rgb(0xD5DCE7),
                    calibrated_rgb(0xBDC6D7),
                    calibrated_rgb(0x262E3D),
                    calibrated_rgb(0xEDF1F7),
                    calibrated_rgb(0xF3F6FB),
                ),
            };

            let (border_hairline, border_subtle, border_strong) =
                match (material, translucent_active) {
                    (SurfaceMaterial::Acrylic, true) => (
                        hex_alpha(0x162036, 0x15),
                        hex_alpha(0x162036, 0x1E),
                        hex_alpha(0x162036, 0x34),
                    ),
                    (SurfaceMaterial::MicaAlt, true) => (
                        hex_alpha(0x182032, 0x12),
                        hex_alpha(0x182032, 0x19),
                        hex_alpha(0x182032, 0x2E),
                    ),
                    _ => (
                        hex_alpha(ink_hex, 0x10),
                        hex_alpha(ink_hex, 0x15),
                        hex_alpha(ink_hex, 0x2A),
                    ),
                };

            Self {
                dark: false,
                material,
                translucent_active,
                window_bg,
                floating_glass_bg,
                titlebar_bg: chrome_layer_bg,
                sidebar_bg: chrome_layer_bg,
                paper_bg,
                status_bar_bg: chrome_layer_bg,
                surface_bg,
                surface_elevated,
                surface_hover: hex_alpha(ink_hex, 0x0A),
                nav_active_bg,
                overlay_bg,
                popover_bg,
                modal_scrim,
                overlay_border,
                input_bg,
                control_track: hex_alpha(ink_hex, 0x0C),
                control_active,
                wash: hex_alpha(ink_hex, 0x09),
                wash_strong: hex_alpha(ink_hex, 0x13),
                divider: hex_alpha(ink_hex, 0x0E),
                border_hairline,
                border_subtle,
                border_strong,
                text_primary,
                text_secondary,
                text_muted,
                accent_hex,
                accent,
                accent_hover,
                accent_text,
                accent_soft: hex_alpha(accent_hex, 0x16),
                accent_border: hex_alpha(accent_hex, 0x36),
                on_accent,
                kbd_bg,
                success: calibrated_rgb(0x047857),
                warning: calibrated_rgb(0xB45309),
                danger: calibrated_rgb(0xDC2626),
                tray_well_bg,
                tray_pill_bg,
                tray_pill_surface,
                tray_row_hover_bg,
                card_shadow_warm_tint,
                keycap_face_bg,
                keycap_border,
                keycap_wall_bottom,
                keycap_text,
                keycap_slot_bg,
                keycap_slot_hover_bg,
            }
        }
    }
}

/// 探测当前 Windows 系统应用是否处于深色模式（读取注册表 AppsUseLightTheme）
pub fn detect_system_dark_mode() -> bool {
    use windows::core::PCWSTR;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey.as_ptr()),
            PCWSTR(value.as_ptr()),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut data as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok()
    };
    if ok { data == 0 } else { false }
}

/// 使用 Windows 原生 DirectWrite IDWriteFactory5::UnpackFontFile(DWRITE_CONTAINER_TYPE_WOFF2)
/// 零第三方依赖地将内置 WOFF2 思源黑体 500 内存无损还原为 TrueType SFNT 字节流。
fn decode_woff2_to_sfnt(woff2_bytes: &[u8]) -> Option<Vec<u8>> {
    if woff2_bytes.len() < 4 || &woff2_bytes[0..4] != b"wOF2" {
        return None;
    }
    use windows::Win32::Graphics::DirectWrite::{
        DWriteCreateFactory, IDWriteFactory5, DWRITE_CONTAINER_TYPE_WOFF2,
        DWRITE_FACTORY_TYPE_SHARED,
    };
    unsafe {
        let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
        let stream = factory
            .UnpackFontFile(
                DWRITE_CONTAINER_TYPE_WOFF2,
                woff2_bytes.as_ptr() as *const std::ffi::c_void,
                woff2_bytes.len() as u32,
            )
            .ok()?;
        let file_size = stream.GetFileSize().ok()?;
        if file_size == 0 || file_size > 64 * 1024 * 1024 {
            return None;
        }
        let mut frag_start: *mut std::ffi::c_void = std::ptr::null_mut();
        let mut frag_ctx: *mut std::ffi::c_void = std::ptr::null_mut();
        stream
            .ReadFileFragment(&mut frag_start, 0, file_size, &mut frag_ctx)
            .ok()?;
        if frag_start.is_null() {
            stream.ReleaseFileFragment(frag_ctx);
            return None;
        }
        let bytes = std::slice::from_raw_parts(frag_start as *const u8, file_size as usize).to_vec();
        stream.ReleaseFileFragment(frag_ctx);
        Some(bytes)
    }
}

/// 后台线程无阻塞预读内置单文件字体字节（支持 TTF/OTF 与 WOFF2 无损解码，绝不在主线程阻塞首帧渲染）
pub fn read_bundled_font_bytes() -> Option<(String, Vec<u8>)> {
    let path = find_bundled_noto_sans_sc_font()?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let raw = std::fs::read(&path).ok()?;
    if ext == "ttf" || ext == "otf" {
        return Some((path.display().to_string(), raw));
    }
    if ext == "woff2" {
        let sfnt = decode_woff2_to_sfnt(&raw)?;
        return Some((path.display().to_string(), sfnt));
    }
    None
}

/// 全局 UI 字体解析缓存（按 `(locale_code, prefer_hinted_cjk, family)` 缓存，语种/DPI 档位切换或字体加载时自动失效刷新）
static UI_FONT_CACHE: OnceLock<RwLock<Option<(String, bool, SharedString)>>> = OnceLock::new();

/// 检查主机是否已本地安装首选现代中文无衬线字族（若已安装直接本地白嫖，0 磁盘读取与重复注册）
pub fn has_preferred_cjk_font_installed(cx: &App) -> bool {
    ["Noto Sans SC", "Source Han Sans SC", "HarmonyOS Sans SC"]
        .iter()
        .any(|family| family_is_installed(cx, family))
}

/// 将已预读的内置字体字节注入 GPUI DirectWrite 文本系统，并热刷新全局 UI 字体与活跃窗口
pub fn register_bundled_font_bytes(cx: &mut App, bytes: Vec<u8>) {
    let _ = cx.text_system().add_fonts(vec![bytes.into()]);
    invalidate_ui_font_cache();
    sync_theme_font_for_current_locale(cx);
}

/// 清空语种字体缓存（注册内置字体或切换语种时调用）
pub fn invalidate_ui_font_cache() {
    if let Ok(mut guard) = UI_FONT_CACHE.get_or_init(|| RwLock::new(None)).write() {
        *guard = None;
    }
}

/// 依据当前活跃 16 语种热刷新全局 GPUI 主题字族并触发全 7 窗重绘（阿语 Segoe UI / 日语 Yu Gothic UI / 韩语 Malgun Gothic / 中文 Noto Sans SC）
pub fn sync_theme_font_for_current_locale(cx: &mut App) {
    invalidate_ui_font_cache();
    let next_font = resolved_ui_font_family(cx);
    if cx.has_global::<Theme>() {
        Theme::update(cx, |theme| {
            theme.font_family = next_font.clone();
        });
        cx.refresh_windows();
    }
}

/// O(1) DirectWrite 字体存在性探测：与不可能存在的哨兵名对比解析 ID，避免全盘枚举耗时
fn family_is_installed(cx: &App, family: &str) -> bool {
    let ts = cx.text_system();
    let sentinel = ts.resolve_font(&font("__tools3000_nonexistent_font_sentinel__"));
    let probed = ts.resolve_font(&font(family));
    probed != sentinel
}

/// 按当前活跃语种与当前屏幕 DPI 档位解析全局唯一合法 UI 字体名（96 DPI 低分屏中文优先带 TrueType Hinting 的微软雅黑防发虚）
pub fn resolved_ui_font_family(cx: &App) -> SharedString {
    let cur_locale = crate::i18n::locale_code();
    let prefer_hinted = current_prefer_hinted_cjk_font();
    let lock = UI_FONT_CACHE.get_or_init(|| RwLock::new(None));
    if let Ok(guard) = lock.read() {
        if let Some((cached_loc, cached_hinted, cached_font)) = guard.as_ref() {
            if cached_loc == &cur_locale && *cached_hinted == prefer_hinted {
                return cached_font.clone();
            }
        }
    }
    let candidates = preferred_font_stack_for_locale_and_scale(&cur_locale, prefer_hinted);
    let resolved = candidates
        .iter()
        .find(|&&candidate| family_is_installed(cx, candidate))
        .map(|&s| SharedString::from(s))
        .unwrap_or_else(|| SharedString::from(".SystemUIFont"));

    if let Ok(mut guard) = lock.write() {
        *guard = Some((cur_locale, prefer_hinted, resolved.clone()));
    }
    resolved
}

/// 模块级等宽字体缓存，保证无 `&App` 上下文的纯视觉原语（如全局 3D 实体键帽）也能 0 开销使用同一等宽字族
static CACHED_MONO_FONT: OnceLock<SharedString> = OnceLock::new();

/// 解析全局唯一合法等宽字体名（用于键帽、路径、PID、数据指标）
pub fn resolved_mono_font_family(cx: &App) -> SharedString {
    CACHED_MONO_FONT
        .get_or_init(|| {
            for candidate in ["Cascadia Mono", "Cascadia Code", "Consolas"] {
                if family_is_installed(cx, candidate) {
                    return SharedString::from(candidate);
                }
            }
            SharedString::from("Consolas")
        })
        .clone()
}

/// 获取已缓存的全局等宽字体名（启动首帧主题同步后即命中真实 Cascadia Mono / Code；单测冷态安全回退 Consolas）
pub fn cached_mono_font_family() -> SharedString {
    CACHED_MONO_FONT
        .get()
        .cloned()
        .unwrap_or_else(|| SharedString::from("Consolas"))
}

/// 依赖倒置钩子：由上层宿主 (`main.rs`) 注入全窗口 DWM 材质同步回调，
/// 彻底消除 `theme_bridge -> window_shell` 的循环反向依赖。
static BACKDROP_SYNC_HOOK: OnceLock<fn(bool, SurfaceMaterial)> = OnceLock::new();
static EXTERNAL_BACKDROP_MODE_HOOK: OnceLock<fn(DwmBackdropMode)> = OnceLock::new();

pub fn register_backdrop_sync_hook(hook: fn(bool, SurfaceMaterial)) {
    let _ = BACKDROP_SYNC_HOOK.set(hook);
}

pub fn register_external_backdrop_mode_hook(hook: fn(DwmBackdropMode)) {
    let _ = EXTERNAL_BACKDROP_MODE_HOOK.set(hook);
}

#[inline]
fn invoke_backdrop_sync_hook(dark: bool, material: SurfaceMaterial) {
    if let Some(hook) = BACKDROP_SYNC_HOOK.get() {
        hook(dark, material);
    }
}

#[inline]
fn invoke_external_backdrop_mode_hook(mode: DwmBackdropMode) {
    if let Some(hook) = EXTERNAL_BACKDROP_MODE_HOOK.get() {
        hook(mode);
    }
}

/// 全站微晶按钮物理表面色板令牌（SSOT：5 档材质 × 深浅双态，彻底杜绝半透亚克力/云母下按钮糊成透明一团）
#[derive(Debug, Clone, Copy)]
pub struct ButtonThemeSurfaceTokens {
    pub bg: Hsla,
    pub hover: Hsla,
    pub active: Hsla,
    pub border: Hsla,
    pub primary_active: Hsla,
}

/// 根据当前色板与表面材质计算精雕按钮实体色板（浅色白瓷 / 深色暗钛，100% 独立实体按键感）
pub fn button_theme_surface_tokens(pal: GpuiPalette) -> ButtonThemeSurfaceTokens {
    let primary_active = hsla(
        pal.accent_hover.h,
        pal.accent_hover.s,
        (pal.accent_hover.l - 0.06).max(0.14),
        pal.accent_hover.a,
    );
    if pal.dark {
        match pal.material {
            SurfaceMaterial::Warm => ButtonThemeSurfaceTokens {
                bg: calibrated_rgb(0x322C24),
                hover: calibrated_rgb(0x3C352C),
                active: calibrated_rgb(0x27221B),
                border: hsla(34.0 / 360.0, 0.18, 0.85, 0.24),
                primary_active,
            },
            _ => ButtonThemeSurfaceTokens {
                // 深色微浮暗钛实体底色（不透明/高感知层次，区别于卡片底板）
                bg: hsla(220.0 / 360.0, 0.16, 1.0, 0.095),
                hover: hsla(220.0 / 360.0, 0.18, 1.0, 0.15),
                active: hsla(220.0 / 360.0, 0.14, 1.0, 0.055),
                border: hsla(220.0 / 360.0, 0.20, 0.92, 0.22),
                primary_active,
            },
        }
    } else {
        match pal.material {
            SurfaceMaterial::Warm => ButtonThemeSurfaceTokens {
                bg: calibrated_rgb(0xFFFDF8),
                hover: calibrated_rgb(0xF6F0E4),
                active: calibrated_rgb(0xEDE4D4),
                border: hex_alpha(0x292524, 0x36),
                primary_active,
            },
            SurfaceMaterial::Acrylic => ButtonThemeSurfaceTokens {
                // 浅色亚克力下保持清脆独立白瓷实体按键感与清晰 1px 微描边
                bg: hsla(0.0, 0.0, 1.0, 0.94),
                hover: hsla(220.0 / 360.0, 0.24, 0.985, 0.98),
                active: hsla(220.0 / 360.0, 0.18, 0.935, 0.96),
                border: hex_alpha(0x18181B, 0x34),
                primary_active,
            },
            _ => ButtonThemeSurfaceTokens {
                bg: hsla(0.0, 0.0, 1.0, 0.94),
                hover: hsla(220.0 / 360.0, 0.20, 0.98, 0.98),
                active: hsla(220.0 / 360.0, 0.16, 0.93, 0.96),
                border: hex_alpha(0x18181B, 0x2C),
                primary_active,
            },
        }
    }
}

/// 将 Tools3000 宝石色盘、5 档表面材质与 Win11 DWM 硬件背景零闪烁同步至 GPUI 全局主题与全部主窗
///
/// 零闪烁 4 重架构保障：
///   1. 签名幂等早退：`(dark, accent, material, icc_rev)` 与当前已生效态一致时跳过全局 `refresh_windows()`，
///      仅对可能刚打开的新主窗执行 O(1) 每 HWND 幂等 DWM 补齐（已同步窗口 0 次 Win32 调用）；
///   2. 严格边界守卫：仅在主窗真正跨越「实底 ClearType (`Opaque`) <-> 半透透明清屏 (`!Opaque`)」边界时
///      才调用一次 `win.set_background_appearance(...)` 并同步校准 `dwm_backdrop_cache`，半透互切
///      （云母 <-> 深层云母 <-> 亚克力）与实底互切 0 次 GPUI 重写，彻底消灭双写乒乓闪；
///   3. 同明暗下仅调用单次 `Theme::update(...)`，避免 `Theme::change` 重置默认配色引发双刷新瞬闪；
///   4. 半透明 -> 实体实底采用 2 阶段零闪烁时序（`DeferDwmAfterOpaqueFrame`），待不透明新帧呈现后先设
///      `DWMSBT_NONE` 再切 `Opaque`，彻底消除 `SetWindowCompositionAttribute` 与活跃 DWM 材质冲突引发的瞬闪！
pub fn apply_gpui_theme(dark: bool, accent_id: &str, window: Option<&mut Window>, cx: &mut App) {
    let _ = ensure_ui_scale_initialized_from_config();
    let material = current_surface_material();
    let canonical_accent = normalize_accent_id(accent_id);
    ACTIVE_DARK_MODE.store(if dark { 2 } else { 1 }, Ordering::Release);
    if let Ok(mut g) = ACTIVE_ACCENT_ID
        .get_or_init(|| RwLock::new(String::new()))
        .write()
    {
        if g.as_str() != canonical_accent {
            *g = canonical_accent.to_string();
        }
    }
    let icc_rev = crate::color_management::color_profile_revision();
    let ui_scale_bits = current_ui_scale_factor().to_bits();
    let ui_scale_rev = ui_scale_revision();
    let prefer_hinted_cjk = current_prefer_hinted_cjk_font();
    let next_sig = AppliedThemeSignature {
        dark,
        accent: canonical_accent.to_string(),
        material,
        icc_rev,
        ui_scale_bits,
        ui_scale_rev,
        prefer_hinted_cjk,
    };

    let theme_lock = LAST_APPLIED_THEME.get_or_init(|| Mutex::new(None));
    let same_theme = theme_lock
        .lock()
        .ok()
        .and_then(|g| g.clone())
        .as_ref()
        == Some(&next_sig);
    if same_theme && cx.has_global::<Theme>() {
        // 主题与材质均未变化：对新打开的窗口补齐 rem_size 与幂等 DWM（已同步窗口内部 0 次 Win32 DWM 调用）
        if let Some(w) = window {
            sync_window_rem_size(w);
        }
        invoke_backdrop_sync_hook(dark, material);
        return;
    }

    let cap = probe_backdrop_capabilities();
    let next_effective = resolve_effective_dwm_backdrop(material.dwm_mode(), cap.supports_win11_backdrop);
    let dwm_lock = LAST_DWM_BROADCAST.get_or_init(|| Mutex::new(None));
    let prev_dwm = dwm_lock.lock().ok().and_then(|g| *g);
    let order = resolve_backdrop_transition_order(prev_dwm, dark, next_effective);
    let gen = BACKDROP_TRANSITION_GEN.fetch_add(1, Ordering::AcqRel) + 1;

    // 阶段 1（前置 DWM）：非「半透明 -> 不透明」转换且需变更 DWM 时，先切回透明背景清除并设好底层材质再绘新帧
    let mut current_win = window;
    if matches!(order, BackdropTransitionOrder::SyncDwmBeforeTheme) {
        let target_bg = desired_gpui_background_appearance_for_capability(
            material,
            cap.supports_win11_backdrop,
        );
        if target_bg != WindowBackgroundAppearance::Opaque {
            sync_main_windows_gpui_background_appearance(target_bg, current_win.as_deref_mut(), cx);
        }
        invoke_backdrop_sync_hook(dark, material);
        if let Ok(mut g) = dwm_lock.lock() {
            *g = Some((dark, next_effective));
        }
    } else if matches!(order, BackdropTransitionOrder::DeferDwmAfterOpaqueFrame) {
        // 若同时切了深浅色，先保持旧半透材质仅同步沉浸暗色属性，绝不提前撤销云母
        if let Some((prev_dark, prev_mode)) = prev_dwm {
            if prev_dark != dark {
                let keep_mat = match prev_mode {
                    DwmBackdropMode::Mica => SurfaceMaterial::Mica,
                    DwmBackdropMode::MicaAlt => SurfaceMaterial::MicaAlt,
                    DwmBackdropMode::Acrylic => SurfaceMaterial::Acrylic,
                    DwmBackdropMode::None => material,
                };
                invoke_backdrop_sync_hook(dark, keep_mat);
            }
        }
    }

    let mode = if dark { ThemeMode::Dark } else { ThemeMode::Light };
    let need_mode_reset = !cx.has_global::<Theme>() || cx.global::<Theme>().mode != mode;
    if need_mode_reset {
        Theme::change(mode, None, cx);
    }

    let pal = GpuiPalette::from_tokens_with_material(dark, canonical_accent, material);
    let btn_tokens = button_theme_surface_tokens(pal);
    let ui_font = resolved_ui_font_family(cx);
    let mono_font = resolved_mono_font_family(cx);

    Theme::update(cx, |theme| {
        theme.mode = mode;
        // 关键零叠涂：半透材质下令 gpui-component Root 背景完全透明，防止 Root + View Root + TitleBar/Sidebar 3 层叠涂糊死硬件云母/亚克力；
        // 实体材质（纯净瓷纸/护眼暖纸）则保持 100% 不透明 pal.window_bg，确保零透底。
        theme.colors.background = if pal.translucent_active {
            hsla(0.0, 0.0, 0.0, 0.0)
        } else {
            pal.window_bg
        };
        theme.colors.foreground = pal.text_primary;
        theme.colors.popover = pal.popover_bg;
        theme.colors.popover_foreground = pal.text_primary;
        theme.colors.muted = pal.control_track;
        theme.colors.muted_foreground = pal.text_secondary;
        theme.colors.secondary = pal.surface_elevated;
        theme.colors.secondary_foreground = pal.text_primary;
        theme.colors.secondary_hover = pal.wash_strong;
        theme.colors.secondary_active = pal.wash_strong;
        theme.colors.button = btn_tokens.bg;
        theme.colors.button_foreground = pal.text_primary;
        theme.colors.button_hover = btn_tokens.hover;
        theme.colors.button_active = btn_tokens.active;
        theme.colors.primary = pal.accent;
        theme.colors.primary_hover = pal.accent_hover;
        theme.colors.primary_active = btn_tokens.primary_active;
        theme.colors.primary_foreground = pal.on_accent;
        theme.colors.button_primary = pal.accent;
        theme.colors.button_primary_hover = pal.accent_hover;
        theme.colors.button_primary_active = btn_tokens.primary_active;
        theme.colors.button_primary_foreground = pal.on_accent;
        theme.colors.sidebar = pal.sidebar_bg;
        theme.colors.sidebar_foreground = pal.text_primary;
        theme.colors.sidebar_border = pal.border_hairline;
        theme.colors.sidebar_accent = pal.nav_active_bg;
        theme.colors.sidebar_accent_foreground = pal.text_primary;
        theme.colors.sidebar_primary = pal.accent;
        theme.colors.sidebar_primary_foreground = pal.on_accent;
        theme.colors.accent = pal.wash;
        theme.colors.accent_foreground = pal.text_primary;
        theme.colors.ring = pal.accent;
        theme.colors.caret = pal.accent;
        theme.colors.border = pal.border_subtle;
        theme.colors.input = btn_tokens.border;
        theme.colors.group_box = pal.surface_bg;
        theme.colors.group_box_foreground = pal.text_primary;
        theme.colors.list = pal.paper_bg;
        theme.colors.list_active = pal.nav_active_bg;
        theme.colors.list_active_border = pal.border_subtle;
        theme.colors.list_hover = pal.wash;
        theme.colors.switch = if dark {
            hsla(0.0, 0.0, 1.0, 0.22)
        } else {
            hex_alpha(0x18181B, 0x30)
        };
        theme.colors.switch_thumb = pal.on_accent;
        theme.colors.tab_bar = pal.control_track;
        theme.colors.tab_bar_segmented = pal.control_track;
        theme.colors.tab = hsla(0.0, 0.0, 0.0, 0.0);
        theme.colors.tab_foreground = pal.text_secondary;
        theme.colors.tab_active = pal.control_active;
        theme.colors.tab_active_foreground = pal.text_primary;
        theme.colors.title_bar = pal.titlebar_bg;
        theme.colors.title_bar_border = pal.border_hairline;
        theme.colors.status_bar = pal.status_bar_bg;
        theme.colors.status_bar_border = pal.border_hairline;
        theme.colors.scrollbar = hsla(0.0, 0.0, 0.0, 0.0);
        theme.colors.scrollbar_thumb = if dark {
            hsla(0.0, 0.0, 1.0, 0.16)
        } else {
            hex_alpha(0x18181B, 0x20)
        };
        theme.colors.scrollbar_thumb_hover = if dark {
            hsla(0.0, 0.0, 1.0, 0.28)
        } else {
            hex_alpha(0x18181B, 0x38)
        };
        theme.colors.danger = pal.danger;
        theme.colors.success = pal.success;
        theme.colors.warning = pal.warning;

        theme.font_family = ui_font;
        theme.mono_font_family = mono_font;
        theme.font_size = fpx(TYPE_BODY);
        theme.mono_font_size = fpx(12.0);
        theme.radius = spx(8.0);
        theme.radius_lg = spx(10.0);
        theme.shadow = true;
        theme.focus_ring = false;
        theme.scrollbar_mode = ScrollbarMode::Scrolling;
    });

    sync_all_windows_rem_size(current_win, cx);

    if let Ok(mut g) = theme_lock.lock() {
        *g = Some(next_sig);
    }

    // 阶段 2（后置 DWM）：
    //   - `DeferDwmAfterOpaqueFrame`（半透明 -> 纯净瓷纸/护眼暖纸）：
    //     等待 ~36ms（约 2 帧 vsync，确保 D3D11 100% 不透明新帧已呈现上屏）后再在实底背后静默撤掉 DWM 材质；
    //   - `SkipDwm`：对可能刚打开的窗口做 O(1) 幂等补齐（已同步窗口 0 次 Win32 调用）。
    match order {
        BackdropTransitionOrder::DeferDwmAfterOpaqueFrame => {
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(36))
                    .await;
                if BACKDROP_TRANSITION_GEN.load(Ordering::Acquire) != gen {
                    return;
                }
                let latest_mat = current_surface_material();
                let latest_cap = probe_backdrop_capabilities();
                let latest_eff = resolve_effective_dwm_backdrop(
                    latest_mat.dwm_mode(),
                    latest_cap.supports_win11_backdrop,
                );
                if latest_eff == DwmBackdropMode::None {
                    let _ = cx.update(|cx| {
                        // 先原子关闭 Win11 硬件 DWM 材质 (DWMSBT_NONE)，再切 GPUI `Opaque` 启用 ClearType，
                        // 防止 Win10 遗留 `SetWindowCompositionAttribute(ACCENT_DISABLED)` 打断活跃云母/亚克力导致闪屏
                        invoke_backdrop_sync_hook(dark, latest_mat);
                        let changed = sync_main_windows_gpui_background_appearance(
                            WindowBackgroundAppearance::Opaque,
                            None,
                            cx,
                        );
                        if changed > 0 {
                            cx.refresh_windows();
                        }
                    });
                    if let Some(lock) = LAST_DWM_BROADCAST.get() {
                        if let Ok(mut g) = lock.lock() {
                            *g = Some((dark, DwmBackdropMode::None));
                        }
                    }
                }
            })
            .detach();
        }
        BackdropTransitionOrder::SkipDwm => {
            invoke_backdrop_sync_hook(dark, material);
            if let Ok(mut g) = dwm_lock.lock() {
                *g = Some((dark, next_effective));
            }
        }
        BackdropTransitionOrder::SyncDwmBeforeTheme => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gemstone_accents_match_webview2_modern_palette_and_normalize_legacy_ids() {
        let blue = find_accent_spec("blue");
        assert_eq!(blue.swatch_hex, 0x3B82F6);
        assert_eq!(blue.hex, 0x2563EB);
        assert_eq!(blue.light_text_hex, 0x2563EB);
        assert_eq!(blue.dark_hex, 0x3B82F6);
        assert_eq!(blue.label_zh, "深海蓝");
        let mint = find_accent_spec("mint");
        assert_eq!(mint.swatch_hex, 0x10B981);
        assert_eq!(mint.hex, 0x059669);
        assert_eq!(normalize_accent_id("emerald"), "mint");
        assert_eq!(normalize_accent_id("rose"), "coral");
        assert_eq!(find_accent_spec("emerald").id, "mint");
        assert_eq!(find_accent_spec("rose").id, "coral");
    }

    #[test]
    fn surface_materials_build_translucent_layers_on_win11_and_degrade_safely_on_win10() {
        let mica_win11 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Mica, true);
        let mica_alt_win11 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::MicaAlt, true);
        let acrylic_light = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Acrylic, true);
        assert!(mica_win11.translucent_active);
        assert!(mica_win11.window_bg.a < 0.20);
        assert!(mica_win11.surface_bg.a > 0.80);
        // 零重复叠涂铁律：半透材质下顶栏/侧栏/状态栏背景必须全透明，仅根容器涂唯一 1 层
        assert_eq!(mica_win11.titlebar_bg.a, 0.0);
        assert_eq!(mica_win11.sidebar_bg.a, 0.0);
        assert_eq!(mica_win11.status_bar_bg.a, 0.0);
        assert_eq!(acrylic_light.titlebar_bg.a, 0.0);
        assert_eq!(acrylic_light.sidebar_bg.a, 0.0);
        // 光学分层与通透阶梯铁律（Win11 DWM 自身已带系统级 Tint+Luminosity，GPUI 严禁三层厚涂糊死毛玻璃）：
        // - Mica / MicaAlt：外框低阻光（MicaAlt 更通透），且主画布 paper_bg 必须拉开 >= 20% 视觉档差，杜绝浅灰壁纸下两档雷同；
        // - Light Acrylic (DWMSBT_TRANSIENTWINDOW)：GPUI 层采用「冰霜护栏 window_bg (0.32~0.42) + 透光槽 paper_bg (0.14~0.24) + 霜面卡 surface_bg (0.60~0.72)」，
        //   复合底板阻光控制在 <= 0.52（兼顾纯黑背景下侧栏洁净冰霜感与真毛玻璃穿透流动），独立悬浮窗 floating_glass_bg 稳定在 0.44~0.56。
        assert!(mica_alt_win11.window_bg.a < mica_win11.window_bg.a);
        assert!(mica_win11.paper_bg.a - mica_alt_win11.paper_bg.a >= 0.20);
        assert!(mica_alt_win11.surface_bg.a < mica_win11.surface_bg.a);
        assert!(acrylic_light.window_bg.a >= 0.32 && acrylic_light.window_bg.a <= 0.42);
        assert!(acrylic_light.paper_bg.a >= 0.14 && acrylic_light.paper_bg.a <= 0.24);
        assert!(acrylic_light.surface_bg.a >= 0.60 && acrylic_light.surface_bg.a <= 0.72);
        assert!(acrylic_light.floating_glass_bg.a >= 0.44 && acrylic_light.floating_glass_bg.a <= 0.56);
        let acrylic_paper_effective_a =
            1.0 - (1.0 - acrylic_light.window_bg.a) * (1.0 - acrylic_light.paper_bg.a);
        let mica_paper_effective_a =
            1.0 - (1.0 - mica_win11.window_bg.a) * (1.0 - mica_win11.paper_bg.a);
        let mica_alt_paper_effective_a =
            1.0 - (1.0 - mica_alt_win11.window_bg.a) * (1.0 - mica_alt_win11.paper_bg.a);
        assert!(acrylic_paper_effective_a <= 0.52, "light acrylic paper too opaque: {acrylic_paper_effective_a}");
        assert!(acrylic_paper_effective_a < mica_paper_effective_a);
        assert!(mica_alt_paper_effective_a < mica_paper_effective_a);
        // 玻璃折射边框分层：亚克力与深层云母应具备更清晰的边界刻画
        assert!(acrylic_light.border_subtle.a > mica_win11.border_subtle.a);
        assert!(mica_alt_win11.border_subtle.a > mica_win11.border_subtle.a);
        // 同窗二/三级模态与浮卡零透字红线：100% 不透明物理隔绝主页面文字，同时 5 档材质色温各异、背幕随材质通透呼吸
        assert!((mica_win11.overlay_bg.a - 1.0).abs() < 0.001);
        assert!((mica_alt_win11.overlay_bg.a - 1.0).abs() < 0.001);
        assert!((acrylic_light.overlay_bg.a - 1.0).abs() < 0.001);
        assert!((acrylic_light.popover_bg.a - 1.0).abs() < 0.001);
        assert_ne!(acrylic_light.overlay_bg, mica_win11.overlay_bg);
        assert_ne!(mica_alt_win11.overlay_bg, mica_win11.overlay_bg);
        assert!(acrylic_light.modal_scrim.a < mica_win11.modal_scrim.a);

        let mica_win10 = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Mica, false);
        assert!(!mica_win10.translucent_active);
        assert!((mica_win10.window_bg.a - 1.0).abs() < 0.01);
        assert!((mica_win10.sidebar_bg.a - 1.0).abs() < 0.01);
        assert!((mica_win10.overlay_bg.a - 1.0).abs() < 0.01);
        assert!((mica_win10.popover_bg.a - 1.0).abs() < 0.01);
        assert_ne!(acrylic_light.overlay_bg, mica_win10.overlay_bg);

        let acrylic_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::Acrylic, true);
        let mica_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::Mica, true);
        let mica_alt_dark = GpuiPalette::build_palette(true, "violet", SurfaceMaterial::MicaAlt, true);
        assert!(acrylic_dark.translucent_active);
        // 深色亚克力光学分层红线：
        // Win11 DWMSBT_TRANSIENTWINDOW 深色自身带 ~60% 暗雾，GPUI 严禁叠加 >60% 死黑导致退化成纯净瓷纸；
        // 锁定 window_bg 0.28~0.38、paper_bg 0.14~0.24、surface_bg 0.50~0.62、floating_glass_bg 0.46~0.58，
        // 复合底板阻光 <= 0.52（彻底根治深色磨砂亚克力与纯净瓷纸肉眼难分），同时保留精致玻璃折射微亮边线！
        assert!(acrylic_dark.window_bg.a >= 0.28 && acrylic_dark.window_bg.a <= 0.38);
        assert!(acrylic_dark.paper_bg.a >= 0.14 && acrylic_dark.paper_bg.a <= 0.24);
        assert!(acrylic_dark.surface_bg.a >= 0.50 && acrylic_dark.surface_bg.a <= 0.62);
        assert!(acrylic_dark.floating_glass_bg.a >= 0.46 && acrylic_dark.floating_glass_bg.a <= 0.58);
        let acrylic_dark_paper_eff =
            1.0 - (1.0 - acrylic_dark.window_bg.a) * (1.0 - acrylic_dark.paper_bg.a);
        let mica_dark_paper_eff =
            1.0 - (1.0 - mica_dark.window_bg.a) * (1.0 - mica_dark.paper_bg.a);
        let mica_alt_dark_paper_eff =
            1.0 - (1.0 - mica_alt_dark.window_bg.a) * (1.0 - mica_alt_dark.paper_bg.a);
        assert!(acrylic_dark_paper_eff <= 0.52, "dark acrylic paper too opaque: {acrylic_dark_paper_eff}");
        assert!(acrylic_dark_paper_eff < mica_dark_paper_eff);
        assert!(mica_dark_paper_eff - mica_alt_dark_paper_eff >= 0.18);
        assert!(acrylic_dark.border_subtle.a > mica_dark.border_subtle.a);
        assert!(mica_alt_dark.border_subtle.a > mica_dark.border_subtle.a);
        assert!((acrylic_dark.overlay_bg.a - 1.0).abs() < 0.001);
        assert!((acrylic_dark.popover_bg.a - 1.0).abs() < 0.001);
        assert_ne!(acrylic_dark.overlay_bg, mica_dark.overlay_bg);

        let warm_light = GpuiPalette::build_palette(false, "amber", SurfaceMaterial::Warm, true);
        assert!(!warm_light.translucent_active);
        assert!((warm_light.window_bg.a - 1.0).abs() < 0.01);
        assert!((warm_light.overlay_bg.a - 1.0).abs() < 0.01);
        assert!((warm_light.popover_bg.a - 1.0).abs() < 0.01);
        assert_ne!(warm_light.window_bg, mica_win10.window_bg);
        assert_ne!(warm_light.overlay_bg, mica_win10.overlay_bg);
        assert_ne!(warm_light.popover_bg, mica_win10.popover_bg);
    }

    #[test]
    fn backdrop_transition_order_eliminates_flash_on_all_material_switches() {
        // 首次初始化：先 DWM 后 Theme
        assert_eq!(
            resolve_backdrop_transition_order(None, false, DwmBackdropMode::Mica),
            BackdropTransitionOrder::SyncDwmBeforeTheme
        );
        // 半透明 -> 实底（云母/亚克力 -> 瓷纸/暖纸）：必须先呈递不透明帧，再延迟撤 DWM 防止黑闪
        assert_eq!(
            resolve_backdrop_transition_order(
                Some((false, DwmBackdropMode::Mica)),
                false,
                DwmBackdropMode::None
            ),
            BackdropTransitionOrder::DeferDwmAfterOpaqueFrame
        );
        assert_eq!(
            resolve_backdrop_transition_order(
                Some((true, DwmBackdropMode::Acrylic)),
                true,
                DwmBackdropMode::None
            ),
            BackdropTransitionOrder::DeferDwmAfterOpaqueFrame
        );
        // 实底 -> 半透明（瓷纸/暖纸 -> 云母/亚克力）：先开启 DWM（被实底遮挡不可见）再绘半透帧
        assert_eq!(
            resolve_backdrop_transition_order(
                Some((false, DwmBackdropMode::None)),
                false,
                DwmBackdropMode::Acrylic
            ),
            BackdropTransitionOrder::SyncDwmBeforeTheme
        );
        // 实底 <-> 实底（纯净瓷纸 <-> 护眼暖纸）或同材质换强调色：零 DWM 变更
        assert_eq!(
            resolve_backdrop_transition_order(
                Some((false, DwmBackdropMode::None)),
                false,
                DwmBackdropMode::None
            ),
            BackdropTransitionOrder::SkipDwm
        );
        assert_eq!(
            resolve_backdrop_transition_order(
                Some((false, DwmBackdropMode::Mica)),
                false,
                DwmBackdropMode::Mica
            ),
            BackdropTransitionOrder::SkipDwm
        );
    }

    #[test]
    fn material_presets_ocp_registry_is_complete_unique_and_builds_all_palettes() {
        use std::collections::HashSet;

        assert!(!MATERIAL_PRESETS.is_empty());
        let mut seen_ids = HashSet::new();
        for spec in MATERIAL_PRESETS {
            assert!(!spec.id.trim().is_empty(), "material id must not be empty");
            assert!(seen_ids.insert(spec.id), "duplicate material id: {}", spec.id);
            assert!(!spec.label_zh.trim().is_empty(), "label_zh empty for {}", spec.id);
            assert!(!spec.label_en.trim().is_empty(), "label_en empty for {}", spec.id);
            assert!(!spec.short_tag_zh.trim().is_empty(), "short_tag_zh empty for {}", spec.id);
            assert!(!spec.short_tag_en.trim().is_empty(), "short_tag_en empty for {}", spec.id);
            assert!(!spec.desc_zh.trim().is_empty(), "desc_zh empty for {}", spec.id);
            assert!(!spec.desc_en.trim().is_empty(), "desc_en empty for {}", spec.id);

            assert_eq!(SurfaceMaterial::from_id(spec.id), spec.material);
            assert_eq!(spec.material.as_str(), spec.id);
            assert_eq!(find_material_spec(spec.material).id, spec.id);
            assert_eq!(find_material_spec_by_id(spec.id).id, spec.id);
            assert!(!spec.localized_label().is_empty());
            assert!(!spec.localized_short_tag().is_empty());
            assert!(!spec.localized_desc().is_empty());

            // 预览色板浅深双态完整性校验
            for sw in [spec.preview_swatch_spec.light, spec.preview_swatch_spec.dark] {
                assert!(sw.sidebar_alpha > 0, "sidebar_alpha must be > 0 for {}", spec.id);
                assert!(sw.card_alpha > 0, "card_alpha must be > 0 for {}", spec.id);
            }

            // 全部明暗 × Win11 DWM 能力组合均可无 panic 生成完整语义色板
            for dark in [false, true] {
                for supports_dwm in [false, true] {
                    let pal = GpuiPalette::build_palette(dark, "blue", spec.material, supports_dwm);
                    assert_eq!(pal.dark, dark);
                    assert_eq!(pal.material, spec.material);
                    assert!((pal.overlay_bg.a - 1.0).abs() < 0.001);
                    assert!((pal.popover_bg.a - 1.0).abs() < 0.001);
                    assert!(pal.tray_well_bg.a > 0.0);
                    assert!(pal.tray_pill_bg.a > 0.0);
                    assert!(pal.tray_pill_surface.a > 0.9);
                    assert!(pal.tray_row_hover_bg.a > 0.0);
                    assert!(pal.card_shadow_warm_tint.a > 0.0);
                    assert!(pal.keycap_face_bg.a > 0.9);
                    assert!(pal.keycap_slot_bg.a > 0.9);

                    // 微晶实体按钮色板在全部 5 档材质 × 深浅双态下绝不透明发糊，边框清晰可见
                    let btn = button_theme_surface_tokens(pal);
                    if dark {
                        assert!(btn.bg.a >= 0.085, "dark button bg too faint for {}", spec.id);
                        assert!(btn.border.a >= 0.20, "dark button border too faint for {}", spec.id);
                    } else {
                        assert!(btn.bg.a >= 0.92, "light button bg must stay crisp porcelain for {}", spec.id);
                        assert!(btn.border.a >= 0.16, "light button border too faint for {}", spec.id);
                    }
                    assert!(btn.primary_active.l <= pal.accent_hover.l);
                }
            }
        }
    }

    #[test]
    fn config_json_ui_scale_parser_handles_auto_explicit_numeric_and_malformed_inputs() {
        assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"125"}}"#), "125");
        assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"115%"}}"#), "115");
        assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":1.1}}"#), "110");
        assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{"uiScale":"auto"}}"#), "auto");
        assert_eq!(parse_ui_scale_pref_from_config_json(r#"{"general":{}}"#), "auto");
        assert_eq!(parse_ui_scale_pref_from_config_json("not-json"), "auto");

        let auto_lbl = format_ui_scale_toast_label("auto", 1.12);
        assert!(auto_lbl.contains("112%"));
        let fixed_lbl = format_ui_scale_toast_label("125", 1.25);
        assert!(fixed_lbl.contains("125%"));
    }

    #[test]
    fn opaque_materials_unlock_gpui_cleartype_while_translucent_materials_keep_mica_backdrop() {
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::Solid, true),
            WindowBackgroundAppearance::Opaque
        );
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::Warm, true),
            WindowBackgroundAppearance::Opaque
        );
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::Mica, true),
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::MicaAlt, true),
            WindowBackgroundAppearance::MicaAltBackdrop
        );
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::Acrylic, true),
            WindowBackgroundAppearance::MicaBackdrop
        );
        assert_eq!(
            desired_gpui_background_appearance_for_capability(SurfaceMaterial::Mica, false),
            WindowBackgroundAppearance::Opaque
        );
    }

    #[test]
    fn zero_flash_gpui_background_guard_skips_redundant_writes_within_same_opacity_class() {
        let all = [
            SurfaceMaterial::Mica,
            SurfaceMaterial::MicaAlt,
            SurfaceMaterial::Acrylic,
            SurfaceMaterial::Solid,
            SurfaceMaterial::Warm,
        ];
        for from in all {
            for to in all {
                let cur = desired_gpui_background_appearance_for_capability(from, true);
                let next = desired_gpui_background_appearance_for_capability(to, true);
                let from_opaque = matches!(from, SurfaceMaterial::Solid | SurfaceMaterial::Warm);
                let to_opaque = matches!(to, SurfaceMaterial::Solid | SurfaceMaterial::Warm);
                assert_eq!(
                    should_sync_gpui_background_appearance(cur, next),
                    from_opaque != to_opaque,
                    "unexpected GPUI background sync decision for {from:?} -> {to:?}"
                );
            }
        }
        assert_eq!(
            gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::MicaBackdrop),
            Some(DwmBackdropMode::Mica)
        );
        assert_eq!(
            gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::MicaAltBackdrop),
            Some(DwmBackdropMode::MicaAlt)
        );
        assert_eq!(
            gpui_written_dwm_backdrop_mode(WindowBackgroundAppearance::Opaque),
            None
        );
    }

    #[test]
    fn fullscreen_backdrop_safety_guard_prevents_black_void_across_all_materials_and_modes() {
        assert!(resolve_effective_translucent_for_window(true, false));
        assert!(!resolve_effective_translucent_for_window(true, true));
        assert!(!resolve_effective_translucent_for_window(false, false));
        assert!(!resolve_effective_translucent_for_window(false, true));

        // 浅色/深色 × 全部 5 档材质在触发全屏边界安全保底 (fullscreen_or_full_monitor = true) 时：
        // 1. 根底板、顶栏、侧边栏、状态栏必须 100% 不透明 (alpha == 1.0)，绝不透出 DirectComposition (0,0,0,0) 纯黑；
        // 2. 浅色模式下底板亮度 (l > 0.85) 保持浅亮瓷纸/暖纸，深色模式下保持深邃暗底 (l < 0.15)，绝不串明暗！
        for spec in MATERIAL_PRESETS {
            let allow_fs = resolve_effective_translucent_for_window(true, true);
            let light_fs = GpuiPalette::build_palette(false, "blue", spec.material, allow_fs);
            assert!(!light_fs.translucent_active);
            assert!((light_fs.window_bg.a - 1.0).abs() < 0.001, "light fullscreen window_bg must be opaque for {}", spec.id);
            assert!((light_fs.titlebar_bg.a - 1.0).abs() < 0.001, "light fullscreen titlebar_bg must be opaque for {}", spec.id);
            assert!((light_fs.sidebar_bg.a - 1.0).abs() < 0.001, "light fullscreen sidebar_bg must be opaque for {}", spec.id);
            assert!((light_fs.status_bar_bg.a - 1.0).abs() < 0.001, "light fullscreen status_bar_bg must be opaque for {}", spec.id);
            assert!(light_fs.window_bg.l > 0.85, "light fullscreen window_bg must remain bright for {}", spec.id);

            let dark_fs = GpuiPalette::build_palette(true, "blue", spec.material, allow_fs);
            assert!(!dark_fs.translucent_active);
            assert!((dark_fs.window_bg.a - 1.0).abs() < 0.001, "dark fullscreen window_bg must be opaque for {}", spec.id);
            assert!((dark_fs.titlebar_bg.a - 1.0).abs() < 0.001, "dark fullscreen titlebar_bg must be opaque for {}", spec.id);
            assert!((dark_fs.sidebar_bg.a - 1.0).abs() < 0.001, "dark fullscreen sidebar_bg must be opaque for {}", spec.id);
            assert!((dark_fs.status_bar_bg.a - 1.0).abs() < 0.001, "dark fullscreen status_bar_bg must be opaque for {}", spec.id);
            assert!(dark_fs.window_bg.l < 0.15, "dark fullscreen window_bg must remain dark for {}", spec.id);
        }
    }

    #[test]
    fn acrylic_layered_surfaces_keep_wcag_readability_under_extreme_backdrops() {
        fn hsla_to_srgb(c: Hsla) -> (f32, f32, f32) {
            let rgba = gpui_kit::Rgba::from(c);
            (rgba.r, rgba.g, rgba.b)
        }
        fn composite_over(bg: (f32, f32, f32), fg: Hsla) -> (f32, f32, f32) {
            let (fr, fg_c, fb) = hsla_to_srgb(fg);
            let a = fg.a.clamp(0.0, 1.0);
            (
                fr * a + bg.0 * (1.0 - a),
                fg_c * a + bg.1 * (1.0 - a),
                fb * a + bg.2 * (1.0 - a),
            )
        }
        fn rel_lum((r, g, b): (f32, f32, f32)) -> f32 {
            let lin = |ch: f32| {
                if ch <= 0.03928 {
                    ch / 12.92
                } else {
                    ((ch + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
        }
        fn contrast(a: (f32, f32, f32), b: (f32, f32, f32)) -> f32 {
            let la = rel_lum(a);
            let lb = rel_lum(b);
            let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
            (hi + 0.05) / (lo + 0.05)
        }

        // 模拟 Win11 DWMSBT_TRANSIENTWINDOW 在最极端背后窗口（浅色压纯黑终端 / 深色压纯白网页）下
        // 系统自带 Acrylic Tint+Luminosity 后的近似底层基色：
        // - 浅色压纯黑：系统 Light Acrylic 约 ~55% 雾化白（~#9498A0）
        // - 深色压纯白：系统 Dark Acrylic 约 ~60% 暗灰雾（~#5C606A）
        let light_acrylic = GpuiPalette::build_palette(false, "blue", SurfaceMaterial::Acrylic, true);
        let dwm_light_over_black = (0.58_f32, 0.595_f32, 0.625_f32);
        let light_chrome_bg = composite_over(dwm_light_over_black, light_acrylic.window_bg);
        let light_paper_bg = composite_over(light_chrome_bg, light_acrylic.paper_bg);
        let light_card_bg = composite_over(light_paper_bg, light_acrylic.surface_bg);
        let light_floating_bg = composite_over(dwm_light_over_black, light_acrylic.floating_glass_bg);

        assert!(
            contrast(hsla_to_srgb(light_acrylic.text_primary), light_chrome_bg) >= 7.0,
            "light acrylic sidebar/chrome primary text must stay WCAG AAA over black window"
        );
        assert!(
            contrast(hsla_to_srgb(light_acrylic.text_primary), light_paper_bg) >= 8.0,
            "light acrylic paper primary text must stay WCAG AAA over black window"
        );
        assert!(
            contrast(hsla_to_srgb(light_acrylic.text_secondary), light_paper_bg) >= 5.5,
            "light acrylic paper secondary text must stay well above WCAG AA"
        );
        assert!(
            contrast(hsla_to_srgb(light_acrylic.text_primary), light_card_bg) >= 10.0,
            "light acrylic card primary text must stay ultra-crisp"
        );
        assert!(
            contrast(hsla_to_srgb(light_acrylic.text_primary), light_floating_bg) >= 8.5,
            "light acrylic floating glass text must stay WCAG AAA"
        );

        let dark_acrylic = GpuiPalette::build_palette(true, "blue", SurfaceMaterial::Acrylic, true);
        let dwm_dark_over_white = (0.36_f32, 0.375_f32, 0.415_f32);
        let dark_chrome_bg = composite_over(dwm_dark_over_white, dark_acrylic.window_bg);
        let dark_paper_bg = composite_over(dark_chrome_bg, dark_acrylic.paper_bg);
        let dark_card_bg = composite_over(dark_paper_bg, dark_acrylic.surface_bg);
        let dark_floating_bg = composite_over(dwm_dark_over_white, dark_acrylic.floating_glass_bg);

        assert!(
            contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_chrome_bg) >= 7.0,
            "dark acrylic sidebar/chrome primary text must stay WCAG AAA over white window"
        );
        assert!(
            contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_paper_bg) >= 8.0,
            "dark acrylic paper primary text must stay WCAG AAA over white window"
        );
        assert!(
            contrast(hsla_to_srgb(dark_acrylic.text_secondary), dark_paper_bg) >= 5.5,
            "dark acrylic paper secondary text must stay well above WCAG AA"
        );
        assert!(
            contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_card_bg) >= 10.0,
            "dark acrylic card primary text must stay ultra-crisp"
        );
        assert!(
            contrast(hsla_to_srgb(dark_acrylic.text_primary), dark_floating_bg) >= 8.5,
            "dark acrylic floating glass text must stay WCAG AAA"
        );
    }
}
