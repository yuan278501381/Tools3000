//! 跨进程主题同步、五档表面材质、DWM Backdrop 缓存与 WCAG AAA / TextScaleFactor 引擎 (`theme_sync.rs`)。
//!
//! 职责边界（对齐 SPEC §3）：
//! 1. 接收 P1 `theme:snapshotChanged` 与 `capabilities:changed` 事件，维护当前不可变 `VisualThemeSnapshot`；
//! 2. 联动 `t3k-graphics` 五档材质 (`solid`/`warm`/`mica`/`mica_alt`/`acrylic`)、6 款强调色、
//!    WCAG AAA 高对比度 (`>= 7.0:1` 纯实底) 与 `TextScaleFactor` (`>= 11.8px` 字号底线)；
//! 3. Per-HWND `DwmBackdropCache`：仅在 `Opaque <-> Translucent` 边界或材质模式变化时更新
//!    `DWMWA_SYSTEMBACKDROP_TYPE` / `DWMWA_USE_IMMERSIVE_DARK_MODE`，实现五档材质热切零闪烁；
//! 4. 统一接入 `t3k_graphics::corner_radius` (`apply_universal_rounded_corners` & `handle_frameless_non_client_message`)。

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, RwLock};

use serde::{Deserialize, Serialize};
use t3k_graphics::{
    CornerRadiusHelper, FloatingOverlayStyle, SurfaceMaterial, ThemePalette,
    WindowCornerAction, apply_universal_rounded_corners, handle_frameless_non_client_message,
};
use t3k_system::{
    BackdropTier, RuntimeCapabilitiesHub, RuntimeCapabilitiesSnapshot, SurfaceMaterialKind,
    VisualThemeSnapshot, clamp_text_scale_factor,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_SYSTEMBACKDROP_TYPE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_SYSTEMBACKDROP_TYPE,
    DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::{HRESULT, PCSTR, PCWSTR};

/// 界面最小允许字号底线（对齐工程规范 §3.2：`>= 11.8px`）。
pub const MIN_ACCESSIBLE_FONT_PX: f32 = 11.8;

/// DWM 表面材质模式（与 `DWM_SYSTEMBACKDROP_TYPE` 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DwmBackdropMode {
    #[default]
    None,
    MainWindow,
    TabbedWindow,
    TransientWindow,
}

impl DwmBackdropMode {
    pub const fn to_dwm_backdrop_type(self) -> DWM_SYSTEMBACKDROP_TYPE {
        match self {
            Self::None => DWMSBT_NONE,
            Self::MainWindow => DWMSBT_MAINWINDOW,
            Self::TabbedWindow => DWMSBT_TABBEDWINDOW,
            Self::TransientWindow => DWMSBT_TRANSIENTWINDOW,
        }
    }

    #[inline]
    pub const fn is_opaque(self) -> bool {
        matches!(self, Self::None)
    }
}

/// 将 `SurfaceMaterialKind` 映射至 `t3k-graphics::SurfaceMaterial`。
#[inline]
pub const fn to_graphics_material(kind: SurfaceMaterialKind) -> SurfaceMaterial {
    match kind {
        SurfaceMaterialKind::Solid => SurfaceMaterial::PurePorcelain,
        SurfaceMaterialKind::Warm => SurfaceMaterial::WarmPaper,
        SurfaceMaterialKind::Mica => SurfaceMaterial::Mica,
        SurfaceMaterialKind::MicaAlt => SurfaceMaterial::MicaAlt,
        SurfaceMaterialKind::Acrylic => SurfaceMaterial::Acrylic,
    }
}

/// 解析当前能力快照与材质偏好下应当应用到原生标准窗口的 `DwmBackdropMode`。
pub const fn resolve_window_backdrop_mode(
    material: SurfaceMaterialKind,
    caps: &RuntimeCapabilitiesSnapshot,
) -> DwmBackdropMode {
    if caps.high_contrast || matches!(caps.backdrop_tier, BackdropTier::HighContrast) {
        return DwmBackdropMode::None;
    }
    if !caps.supports_win11_backdrop() {
        return DwmBackdropMode::None;
    }
    match material {
        SurfaceMaterialKind::Solid | SurfaceMaterialKind::Warm => DwmBackdropMode::None,
        SurfaceMaterialKind::Mica => DwmBackdropMode::MainWindow,
        SurfaceMaterialKind::MicaAlt => DwmBackdropMode::TabbedWindow,
        SurfaceMaterialKind::Acrylic => DwmBackdropMode::TransientWindow,
    }
}

/// 窗口表面材质切换动作决策（确保零闪烁热切换）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropTransitionPlan {
    /// 与缓存一致，跳过 DWM 属性写入（0 闪烁、0 无谓重绘）。
    Unchanged,
    /// 同属性族或进入半透明：直接原子更新目标 Backdrop 与暗色属性。
    ApplyDirect {
        mode: DwmBackdropMode,
        dark: bool,
    },
    /// 半透明 -> 纯实底 (`Translucent -> Opaque`) 两阶段切换，避免透明瞬间闪黑框。
    DeferAfterOpaqueFrame {
        dark: bool,
    },
}

/// 纯策略：判定某窗口句柄是否需要执行 DWM Backdrop 热更新（防重复写入闪烁）。
pub const fn evaluate_backdrop_transition(
    cached: Option<(DwmBackdropMode, bool)>,
    target_mode: DwmBackdropMode,
    target_dark: bool,
) -> BackdropTransitionPlan {
    match cached {
        Some((prev_mode, prev_dark))
            if prev_mode as u8 == target_mode as u8 && prev_dark == target_dark =>
        {
            BackdropTransitionPlan::Unchanged
        }
        Some((prev_mode, _)) if !prev_mode.is_opaque() && target_mode.is_opaque() => {
            BackdropTransitionPlan::DeferAfterOpaqueFrame { dark: target_dark }
        }
        _ => BackdropTransitionPlan::ApplyDirect {
            mode: target_mode,
            dark: target_dark,
        },
    }
}

type FnDwmSetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> HRESULT;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct NativeDwmMargins {
    cx_left_width: i32,
    cx_right_width: i32,
    cy_top_height: i32,
    cy_bottom_height: i32,
}

type FnDwmExtendFrameIntoClientArea =
    unsafe extern "system" fn(HWND, *const NativeDwmMargins) -> HRESULT;

fn load_dwm_proc(proc_name: &std::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
    let dll_w: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
    let module = unsafe {
        GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
            .ok()?
    };
    unsafe { GetProcAddress(module, PCSTR(proc_name.as_ptr().cast())) }
}

fn load_dwm_set_attribute() -> Option<FnDwmSetWindowAttribute> {
    let proc = load_dwm_proc(c"DwmSetWindowAttribute")?;
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmSetWindowAttribute>(proc)
    })
}

fn load_dwm_extend_frame() -> Option<FnDwmExtendFrameIntoClientArea> {
    let proc = load_dwm_proc(c"DwmExtendFrameIntoClientArea")?;
    Some(unsafe {
        std::mem::transmute::<unsafe extern "system" fn() -> isize, FnDwmExtendFrameIntoClientArea>(
            proc,
        )
    })
}

/// Win11 `DWMWA_COLOR_NONE` (`0xFFFF_FFFE`)：禁止系统将 Windows 强调色涂抹到无边框窗口标题栏/顶框。
pub const DWMWA_COLOR_NONE_VALUE: u32 = 0xFFFF_FFFE;

/// 为无边框 DComp 窗口写入一次 `MARGINS(0, 0, 0, 0)`：
/// 永久禁绝 `MARGINS(-1)`（避免 Win11 DWM 在 `WS_THICKFRAME` + 激活态下重绘系统强调色顶部标题栏条带）。
pub fn apply_dwm_zero_glass_margins(hwnd: HWND) {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let Some(func) = load_dwm_extend_frame() else {
        return;
    };
    let margins = NativeDwmMargins {
        cx_left_width: 0,
        cx_right_width: 0,
        cy_top_height: 0,
        cy_bottom_height: 0,
    };
    unsafe {
        let _ = func(hwnd, &margins);
    }
}

/// 为无边框 DComp 原生窗锁死中性描边色并屏蔽系统标题栏着色（1:1 对齐 GPUI `win32_shell::chrome`）。
pub fn apply_dwm_frameless_border_and_caption(hwnd: HWND, dark: bool) {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let Some(func) = load_dwm_set_attribute() else {
        return;
    };
    let border_color: COLORREF = if dark {
        COLORREF(0x0038_2E2B)
    } else {
        COLORREF(0x00DF_D7D4)
    };
    let caption_none: u32 = DWMWA_COLOR_NONE_VALUE;
    unsafe {
        let _ = func(
            hwnd,
            DWMWA_BORDER_COLOR.0 as u32,
            (&border_color as *const COLORREF).cast(),
            std::mem::size_of::<COLORREF>() as u32,
        );
        let _ = func(
            hwnd,
            DWMWA_CAPTION_COLOR.0 as u32,
            (&caption_none as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn apply_dwm_dark_and_backdrop(hwnd: HWND, mode: DwmBackdropMode, dark: bool) {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let Some(func) = load_dwm_set_attribute() else {
        return;
    };
    let dark_val: i32 = if dark { 1 } else { 0 };
    unsafe {
        let _ = func(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE.0 as u32,
            (&dark_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
    let backdrop_val: i32 = mode.to_dwm_backdrop_type().0;
    unsafe {
        let _ = func(
            hwnd,
            DWMWA_SYSTEMBACKDROP_TYPE.0 as u32,
            (&backdrop_val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
    }
}

/// 每窗口 `DwmBackdropMode` 缓存表，保证 5 档材质热切 0 闪烁与销毁零残留。
#[derive(Default)]
pub struct DwmBackdropCache {
    per_hwnd: Mutex<HashMap<isize, (DwmBackdropMode, bool)>>,
    zero_margins_applied: Mutex<std::collections::HashSet<isize>>,
}

impl DwmBackdropCache {
    pub fn global() -> &'static Self {
        static INST: OnceLock<DwmBackdropCache> = OnceLock::new();
        INST.get_or_init(Self::default)
    }

    pub fn sync_window(&self, hwnd: HWND, snap: &VisualThemeSnapshot) -> BackdropTransitionPlan {
        self.sync_window_internal(hwnd, snap, false)
    }

    /// 供无边框原生 DirectComposition 窗口（WindowKit 5 窗等）使用的零绿条完整同步入口：
    /// - 首次调用写入 1 次 `MARGINS(0, 0, 0, 0)`（永久禁绝 `MARGINS(-1)`）；
    /// - 状态变更时同步 `DWMWA_USE_IMMERSIVE_DARK_MODE`、`DWMWA_BORDER_COLOR`、`DWMWA_CAPTION_COLOR=NONE` 与 `DWMWA_SYSTEMBACKDROP_TYPE`。
    pub fn sync_frameless_dcomp_window(
        &self,
        hwnd: HWND,
        snap: &VisualThemeSnapshot,
    ) -> BackdropTransitionPlan {
        self.sync_window_internal(hwnd, snap, true)
    }

    fn sync_window_internal(
        &self,
        hwnd: HWND,
        snap: &VisualThemeSnapshot,
        frameless_dcomp: bool,
    ) -> BackdropTransitionPlan {
        if hwnd.is_invalid() {
            return BackdropTransitionPlan::Unchanged;
        }
        let key = hwnd.0 as isize;
        let target_mode = resolve_window_backdrop_mode(snap.surface_material, &snap.capabilities);
        let target_dark = snap.effective_dark;
        let plan = {
            let guard = self.per_hwnd.lock().unwrap_or_else(|p| p.into_inner());
            evaluate_backdrop_transition(guard.get(&key).copied(), target_mode, target_dark)
        };
        if frameless_dcomp {
            let need_zero_margins = {
                let mut zm = self
                    .zero_margins_applied
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                zm.insert(key)
            };
            if need_zero_margins {
                apply_dwm_zero_glass_margins(hwnd);
            }
        }
        match plan {
            BackdropTransitionPlan::Unchanged => {}
            BackdropTransitionPlan::ApplyDirect { mode, dark } => {
                if frameless_dcomp {
                    apply_dwm_frameless_border_and_caption(hwnd, dark);
                }
                apply_dwm_dark_and_backdrop(hwnd, mode, dark);
                let mut guard = self.per_hwnd.lock().unwrap_or_else(|p| p.into_inner());
                guard.insert(key, (mode, dark));
            }
            BackdropTransitionPlan::DeferAfterOpaqueFrame { dark } => {
                if frameless_dcomp {
                    apply_dwm_frameless_border_and_caption(hwnd, dark);
                }
                apply_dwm_dark_and_backdrop(hwnd, DwmBackdropMode::None, dark);
                let mut guard = self.per_hwnd.lock().unwrap_or_else(|p| p.into_inner());
                guard.insert(key, (DwmBackdropMode::None, dark));
            }
        }
        plan
    }

    pub fn forget_window(&self, hwnd: HWND) {
        if !hwnd.is_invalid() {
            let key = hwnd.0 as isize;
            self.per_hwnd
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&key);
            self.zero_margins_applied
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&key);
        }
    }
}

/// P3 统一视觉主题中枢（接收 P1 `VisualThemeSnapshot` 并派生渲染令牌与字号缩放）。
pub struct OverlayThemeHub {
    snapshot: RwLock<VisualThemeSnapshot>,
    has_host_snapshot: AtomicBool,
}

impl OverlayThemeHub {
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<OverlayThemeHub> = OnceLock::new();
        GLOBAL.get_or_init(|| Self {
            snapshot: RwLock::new(RuntimeCapabilitiesHub::global().visual_theme_snapshot()),
            has_host_snapshot: AtomicBool::new(false),
        })
    }

    /// 是否已收到来自 P1 主宿主的权威 `theme:snapshotChanged` 广播。
    #[inline]
    pub fn has_host_theme_snapshot(&self) -> bool {
        self.has_host_snapshot.load(Ordering::Acquire)
    }

    pub fn snapshot(&self) -> VisualThemeSnapshot {
        self.snapshot
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|p| p.into_inner().clone())
    }

    /// 响应 P1 `theme:snapshotChanged` 广播并原子更新快照（兼容完整快照与部分字段补丁，并同步语言配置）。
    pub fn apply_theme_snapshot_json(&self, payload: &serde_json::Value) -> bool {
        if let Some(lang) = payload.get("language").and_then(|x| x.as_str()) {
            crate::overlay_i18n::OverlayI18n::global().set_language(lang);
        } else {
            let cfg = crate::native_win::load_sandbox_config();
            if cfg.get("general").and_then(|g| g.get("language")).is_some() {
                crate::overlay_i18n::OverlayI18n::global().sync_from_config(&cfg);
            }
        }
        if let Ok(parsed) = serde_json::from_value::<VisualThemeSnapshot>(payload.clone()) {
            let mut g = self.snapshot.write().unwrap_or_else(|p| p.into_inner());
            let changed = !g.same_semantics_as(&parsed);
            *g = parsed;
            self.has_host_snapshot.store(true, Ordering::Release);
            return changed;
        }
        let Some(obj) = payload.as_object() else {
            return false;
        };
        let mut g = self.snapshot.write().unwrap_or_else(|p| p.into_inner());
        let prev = g.clone();
        if let Some(v) = obj.get("effectiveDark").and_then(|x| x.as_bool()) {
            g.effective_dark = v;
        }
        if let Some(v) = obj.get("accentId").and_then(|x| x.as_str()) {
            g.accent_id = v.to_string();
        }
        if let Some(v) = obj.get("surfaceMaterial").and_then(|x| x.as_str()) {
            g.surface_material = SurfaceMaterialKind::parse(v);
        }
        if let Some(caps_obj) = obj.get("capabilities").and_then(|x| x.as_object()) {
            if let Some(hc) = caps_obj.get("highContrast").and_then(|x| x.as_bool()) {
                g.capabilities.high_contrast = hc;
            }
            if let Some(ts) = caps_obj.get("textScaleFactor").and_then(|x| x.as_f64()) {
                g.capabilities.text_scale_factor = clamp_text_scale_factor(ts as f32);
            }
        }
        if g.capabilities.high_contrast {
            g.surface_material = SurfaceMaterialKind::Solid;
        }
        self.has_host_snapshot.store(true, Ordering::Release);
        !prev.same_semantics_as(&g)
    }

    /// 显式热切换 P3 活动语言设置（支持 `"auto"` / 16 语种 / `"custom:<id>"`）。
    #[allow(dead_code)]
    pub fn apply_language_setting(&self, raw_lang: &str) -> t3k_i18n::UiLanguage {
        let i18n = crate::overlay_i18n::OverlayI18n::global();
        i18n.set_language(raw_lang);
        i18n.current_language()
    }

    /// 响应 P1 `capabilities:changed` 广播并同步内部能力字段。
    pub fn apply_capabilities_json(&self, payload: &serde_json::Value) -> bool {
        let Ok(caps) = serde_json::from_value::<RuntimeCapabilitiesSnapshot>(payload.clone()) else {
            return false;
        };
        let mut g = self.snapshot.write().unwrap_or_else(|p| p.into_inner());
        let changed = !g.capabilities.same_capabilities_as(&caps);
        g.capabilities = caps;
        if caps.high_contrast {
            g.surface_material = SurfaceMaterialKind::Solid;
        }
        changed
    }

    /// 刷新本机动态环境能力与语言配置（响应启动与 `WM_SETTINGCHANGE` / `WM_DISPLAYCHANGE`）。
    pub fn refresh_local_environment(&self) -> VisualThemeSnapshot {
        let next = RuntimeCapabilitiesHub::global().refresh();
        let cfg = crate::native_win::load_sandbox_config();
        if cfg.get("general").and_then(|g| g.get("language")).is_some() {
            crate::overlay_i18n::OverlayI18n::global().sync_from_config(&cfg);
        }
        let mut g = self.snapshot.write().unwrap_or_else(|p| p.into_inner());
        g.capabilities = next;
        if next.high_contrast {
            g.surface_material = SurfaceMaterialKind::Solid;
        }
        g.clone()
    }

    /// 推导当前权威 `t3k_graphics::ThemePalette`（5 档材质 × 深浅主题 × WCAG AAA 高对比度）。
    pub fn current_palette(&self) -> ThemePalette {
        let snap = self.snapshot();
        ThemePalette::resolve_with_capabilities(
            snap.effective_dark,
            &snap.capabilities,
            to_graphics_material(snap.surface_material),
            &snap.accent_id,
        )
    }

    #[allow(dead_code)]
    #[inline]
    pub fn active_palette(&self) -> ThemePalette {
        self.current_palette()
    }

    #[inline]
    pub fn capabilities(&self) -> RuntimeCapabilitiesSnapshot {
        self.snapshot().capabilities
    }

    /// 推导当前悬浮风格（高对比度自动强制降级为 `Solid`）。
    pub fn current_floating_style(&self) -> FloatingOverlayStyle {
        let snap = self.snapshot();
        if snap.capabilities.high_contrast || !snap.capabilities.transparency_enabled {
            FloatingOverlayStyle::Solid
        } else {
            FloatingOverlayStyle::parse(&snap.floating_overlay_style)
        }
    }

    /// 计算受 `TextScaleFactor` 与 `MIN_ACCESSIBLE_FONT_PX (>= 11.8px)` 保护的安全文本字号。
    pub fn scaled_font_px(&self, base_dip: f32) -> f32 {
        let snap = self.snapshot();
        let factor = clamp_text_scale_factor(snap.capabilities.text_scale_factor);
        let safe_base = if base_dip.is_finite() {
            base_dip.max(MIN_ACCESSIBLE_FONT_PX)
        } else {
            MIN_ACCESSIBLE_FONT_PX
        };
        (safe_base * factor).max(MIN_ACCESSIBLE_FONT_PX)
    }
}

/// 统一无边框窗口圆角与非客户区处理入口（直接委托 `t3k-graphics::corner_radius` SSOT）。
#[inline]
pub fn apply_overlay_rounded_corners(
    hwnd: HWND,
    width: i32,
    height: i32,
    radius_px: i32,
) -> Option<WindowCornerAction> {
    apply_universal_rounded_corners(hwnd, width, height, radius_px)
}

#[inline]
pub fn handle_overlay_nc_message(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> Option<LRESULT> {
    handle_frameless_non_client_message(hwnd, msg, wparam, lparam)
}

/// 校验辅助导出：`CornerRadiusHelper` 在小窗上自动收敛可见度。
#[allow(dead_code)]
#[inline]
pub fn can_show_overlay_corner_handles(w: f32, h: f32, scale: f32) -> bool {
    CornerRadiusHelper::can_show_handles(w, h, scale, 48.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::wcag_contrast_ratio;
    use t3k_system::{RawRuntimeEnvironment, RuntimeChaosOverrides, resolve_runtime_capabilities};

    #[test]
    fn five_surface_materials_and_high_contrast_wcag_aaa_sync_correctly() {
        let win11_caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment {
                os_build: 22_631,
                dwm_composition_enabled: true,
                transparency_enabled: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::Solid, &win11_caps),
            DwmBackdropMode::None
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::Warm, &win11_caps),
            DwmBackdropMode::None
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::Mica, &win11_caps),
            DwmBackdropMode::MainWindow
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::MicaAlt, &win11_caps),
            DwmBackdropMode::TabbedWindow
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::Acrylic, &win11_caps),
            DwmBackdropMode::TransientWindow
        );

        // Win10 与高对比度强制降级为 DWMSBT_NONE 实底
        let hc_caps = resolve_runtime_capabilities(
            &RawRuntimeEnvironment {
                os_build: 22_631,
                high_contrast: true,
                ..Default::default()
            },
            &RuntimeChaosOverrides::default(),
        );
        assert_eq!(
            resolve_window_backdrop_mode(SurfaceMaterialKind::Acrylic, &hc_caps),
            DwmBackdropMode::None
        );

        // WCAG AAA >= 7.0:1 校验
        let pal_hc = ThemePalette::resolve_with_capabilities(
            false,
            &hc_caps,
            SurfaceMaterial::Acrylic,
            "blue",
        );
        assert!(pal_hc.is_high_contrast);
        assert!(wcag_contrast_ratio(pal_hc.primary_text, pal_hc.panel_bg) >= 7.0);
    }

    #[test]
    fn dwm_backdrop_cache_avoids_redundant_writes_and_defers_translucent_to_opaque() {
        assert_eq!(
            evaluate_backdrop_transition(
                Some((DwmBackdropMode::MainWindow, true)),
                DwmBackdropMode::MainWindow,
                true
            ),
            BackdropTransitionPlan::Unchanged
        );
        assert_eq!(
            evaluate_backdrop_transition(
                Some((DwmBackdropMode::MainWindow, true)),
                DwmBackdropMode::None,
                true
            ),
            BackdropTransitionPlan::DeferAfterOpaqueFrame { dark: true }
        );
        assert_eq!(
            evaluate_backdrop_transition(None, DwmBackdropMode::TransientWindow, false),
            BackdropTransitionPlan::ApplyDirect {
                mode: DwmBackdropMode::TransientWindow,
                dark: false
            }
        );
    }

    #[test]
    fn overlay_theme_hub_applies_snapshots_and_enforces_font_floor() {
        let hub = OverlayThemeHub {
            snapshot: RwLock::new(RuntimeCapabilitiesHub::global().visual_theme_snapshot()),
            has_host_snapshot: AtomicBool::new(false),
        };
        let mut target = hub.snapshot();
        target.effective_dark = true;
        target.theme_mode = "dark".to_string();
        target.accent_id = "cyan".to_string();
        target.surface_material = SurfaceMaterialKind::Warm;
        target.floating_overlay_style = "solid".to_string();
        target.airgap_mode = true;
        target.capabilities.text_scale_factor = 1.5;
        target.capabilities.high_contrast = false;
        target.revision = target.revision.wrapping_add(1);
        let payload = target.to_json();

        assert!(hub.apply_theme_snapshot_json(&payload));
        let pal = hub.current_palette();
        assert!(pal.is_dark);
        assert_eq!(pal.material, SurfaceMaterial::WarmPaper);
        assert!((hub.scaled_font_px(10.0) - 11.8 * 1.5).abs() < 1e-4);
    }
}
