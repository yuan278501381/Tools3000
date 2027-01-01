// ─────────────────────────────────────────────────────────────────────────────
// theme.rs — Tools3000 Picasa 看图器跨进程主题、五档材质、离线自动主题、
//            WCAG AAA 高对比度、TextScaleFactor 与通用圆角双保险 (SSOT)
//
// 严格遵循：
//   - <= 20 ms 独立瞬开红线：纯 std + 动态惰性 Win32/dwmapi 探针，零阻塞 IPC，
//     零额外 crates.io 依赖；
//   - 只读读取数据目录 config.json（尊重 TOOLS3000_CONFIG_PATH / TOOLS3000_DATA_ROOT /
//     便携目录 / HKCU DataDir / %LOCALAPPDATA% SSOT）；
//   - 5 档材质 (solid / warm / mica / mica_alt / acrylic) + Win10/Server/WARP/高对比度降级；
//   - 离线 NOAA 日出日落 + 定时自动主题；
//   - CornerRadiusHelper（WS_CAPTION + Win11 DWM 成功时严禁叠加 SetWindowRgn）。
// ─────────────────────────────────────────────────────────────────────────────

use std::env;
use std::f64::consts::PI;
use std::ffi::c_void;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};
use std::time::SystemTime;
use windows::core::{HRESULT, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_NCRENDERING_ENABLED, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW,
    DWMSBT_TRANSIENTWINDOW, DWM_SYSTEMBACKDROP_TYPE, DWM_WINDOW_CORNER_PREFERENCE,
    DWMWCP_DONOTROUND, DWMWCP_ROUND,
};
use windows::Win32::Graphics::Gdi::{
    CreateRoundRectRgn, GetWindowRgnBox, SetWindowRgn, HRGN, RGN_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
    RRF_RT_REG_SZ,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::MARGINS;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, GetForegroundWindow, GetWindowLongW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindow, IsZoomed, SetForegroundWindow, SetWindowPos,
    ShowWindow, SystemParametersInfoW, GWL_STYLE, HWND_NOTOPMOST, HWND_TOPMOST,
    SPI_GETHIGHCONTRAST, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SW_SHOW, WM_DWMCOMPOSITIONCHANGED,
    WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WS_CAPTION,
};

pub const MIN_UI_FONT_SIZE_DIP: f32 = 11.8;
pub const WCAG_AAA_MIN_CONTRAST: f64 = 7.0;
pub const DEFAULT_ACCENT_MIN_CONTRAST: f64 = 5.5;
const MAX_HKCU_DATA_DIR_BYTES: u32 = 65_536;
const OFFICIAL_SOLAR_ZENITH_DEG: f64 = 90.833;
const DEG_TO_RAD: f64 = PI / 180.0;
const RAD_TO_DEG: f64 = 180.0 / PI;

// ── 1. 五档表面材质与系统能力 ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SurfaceMaterial {
    PurePorcelain,
    WarmPaper,
    #[default]
    Mica,
    MicaAlt,
    Acrylic,
}

impl SurfaceMaterial {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "solid" | "pure_porcelain" | "porcelain" => Self::PurePorcelain,
            "warm" | "warm_paper" => Self::WarmPaper,
            "mica_alt" | "micaalt" => Self::MicaAlt,
            "acrylic" => Self::Acrylic,
            _ => Self::Mica,
        }
    }

    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PurePorcelain => "solid",
            Self::WarmPaper => "warm",
            Self::Mica => "mica",
            Self::MicaAlt => "mica_alt",
            Self::Acrylic => "acrylic",
        }
    }

    pub const fn requires_opaque_window_surface(self) -> bool {
        matches!(self, Self::PurePorcelain | Self::WarmPaper)
    }

    pub const fn surface_tint(self, is_dark: bool) -> [f32; 4] {
        match self {
            Self::PurePorcelain => {
                if is_dark {
                    hex_rgba(0x181A20, 1.0)
                } else {
                    hex_rgba(0xFFFFFF, 1.0)
                }
            }
            Self::WarmPaper => {
                if is_dark {
                    hex_rgba(0x26211F, 1.0)
                } else {
                    hex_rgba(0xFFFDF8, 1.0)
                }
            }
            Self::MicaAlt => {
                if is_dark {
                    hex_rgba(0x161921, 0.955)
                } else {
                    hex_rgba(0xF4F7FC, 0.955)
                }
            }
            Self::Acrylic => {
                if is_dark {
                    hex_rgba(0x151820, 0.905)
                } else {
                    hex_rgba(0xFAFCFF, 0.905)
                }
            }
            Self::Mica => {
                if is_dark {
                    hex_rgba(0x181A20, 0.945)
                } else {
                    hex_rgba(0xFCFDFF, 0.945)
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DwmBackdropKind {
    #[default]
    None,
    Mica,
    MicaAlt,
    Acrylic,
}

impl DwmBackdropKind {
    pub const fn to_win32(self) -> DWM_SYSTEMBACKDROP_TYPE {
        match self {
            Self::None => DWMSBT_NONE,
            Self::Mica => DWMSBT_MAINWINDOW,
            Self::MicaAlt => DWMSBT_TABBEDWINDOW,
            Self::Acrylic => DWMSBT_TRANSIENTWINDOW,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerSystemCapabilities {
    pub os_build: u32,
    pub is_win11: bool,
    pub is_windows_server: bool,
    pub dwm_composition_enabled: bool,
    pub transparency_enabled: bool,
    pub high_contrast: bool,
    pub system_dark_theme: bool,
    pub text_scale_factor: f32,
    pub is_warp: bool,
}

impl Default for ViewerSystemCapabilities {
    fn default() -> Self {
        Self {
            os_build: 22621,
            is_win11: true,
            is_windows_server: false,
            dwm_composition_enabled: true,
            transparency_enabled: true,
            high_contrast: false,
            system_dark_theme: false,
            text_scale_factor: 1.0,
            is_warp: false,
        }
    }
}

impl ViewerSystemCapabilities {
    pub fn probe(is_warp: bool) -> Self {
        let (os_build, is_windows_server) = query_os_build_and_server();
        let is_win11 = !is_windows_server && os_build >= 22000;
        let dwm_composition_enabled = dyn_dwm_is_composition_enabled();
        let transparency_enabled = read_personalize_dword("EnableTransparency", 1) != 0;
        let system_dark_theme = read_personalize_dword("AppsUseLightTheme", 1) == 0;
        let high_contrast = query_high_contrast_enabled();
        let text_scale_factor = query_text_scale_factor();
        Self {
            os_build,
            is_win11,
            is_windows_server,
            dwm_composition_enabled,
            transparency_enabled,
            high_contrast,
            system_dark_theme,
            text_scale_factor,
            is_warp,
        }
    }

    pub const fn supports_dwm_backdrop(&self) -> bool {
        self.is_win11
            && !self.is_windows_server
            && self.dwm_composition_enabled
            && self.transparency_enabled
            && !self.high_contrast
            && !self.is_warp
    }
}

/// 纯策略：依据 5 档材质与系统能力计算窗口 DWM Backdrop 档位及是否强制实底不透明。
pub const fn resolve_material_backdrop(
    material: SurfaceMaterial,
    caps: &ViewerSystemCapabilities,
) -> (DwmBackdropKind, bool) {
    if material.requires_opaque_window_surface() || !caps.supports_dwm_backdrop() {
        return (DwmBackdropKind::None, true);
    }
    let kind = match material {
        SurfaceMaterial::Mica => DwmBackdropKind::Mica,
        SurfaceMaterial::MicaAlt => DwmBackdropKind::MicaAlt,
        SurfaceMaterial::Acrylic => DwmBackdropKind::Acrylic,
        SurfaceMaterial::PurePorcelain | SurfaceMaterial::WarmPaper => DwmBackdropKind::None,
    };
    (kind, false)
}

// ── 2. 6 款现代宝石强调色 & WCAG 2.1 AAA 引擎 ──────────────────────────────

#[derive(Debug, Clone, Copy)]
pub struct AccentPreset {
    pub id: &'static str,
    pub light_hex: u32,
    pub dark_hex: u32,
}

pub const ACCENT_PRESETS: &[AccentPreset] = &[
    AccentPreset { id: "blue", light_hex: 0x2563EB, dark_hex: 0x3B82F6 },
    AccentPreset { id: "cyan", light_hex: 0x0891B2, dark_hex: 0x06B6D4 },
    AccentPreset { id: "amber", light_hex: 0xD97706, dark_hex: 0xF59E0B },
    AccentPreset { id: "mint", light_hex: 0x059669, dark_hex: 0x10B981 },
    AccentPreset { id: "coral", light_hex: 0xE11D48, dark_hex: 0xF43F5E },
    AccentPreset { id: "violet", light_hex: 0x7C3AED, dark_hex: 0x8B5CF6 },
];

pub fn normalize_accent_id(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "cyan" => "cyan",
        "violet" | "purple" => "violet",
        "mint" | "emerald" | "green" => "mint",
        "amber" | "gold" | "orange" => "amber",
        "coral" | "rose" | "red" => "coral",
        _ => "blue",
    }
}

pub fn parse_hex_rgb(raw: &str) -> Option<[f32; 4]> {
    let trimmed = raw.trim();
    let hex = trimmed.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let val = u32::from_str_radix(hex, 16).ok()?;
    Some(hex_rgba(val, 1.0))
}

pub fn resolve_accent_color(accent_id_or_hex: &str, is_dark: bool) -> [f32; 4] {
    if let Some(c) = parse_hex_rgb(accent_id_or_hex) {
        return c;
    }
    let canonical = normalize_accent_id(accent_id_or_hex);
    let preset = ACCENT_PRESETS
        .iter()
        .find(|p| p.id == canonical)
        .unwrap_or(&ACCENT_PRESETS[0]);
    let hex = if is_dark { preset.dark_hex } else { preset.light_hex };
    hex_rgba(hex, 1.0)
}

#[inline]
pub const fn hex_rgba(hex: u32, alpha: f32) -> [f32; 4] {
    [
        ((hex >> 16) & 0xFF) as f32 / 255.0,
        ((hex >> 8) & 0xFF) as f32 / 255.0,
        (hex & 0xFF) as f32 / 255.0,
        alpha,
    ]
}

#[inline]
fn srgb_to_linear(c: f32) -> f64 {
    let v = (c as f64).clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
pub fn relative_luminance(rgb: [f32; 4]) -> f64 {
    0.2126 * srgb_to_linear(rgb[0])
        + 0.7152 * srgb_to_linear(rgb[1])
        + 0.0722 * srgb_to_linear(rgb[2])
}

#[inline]
pub fn wcag_contrast_ratio(fg: [f32; 4], bg: [f32; 4]) -> f64 {
    let la = relative_luminance(fg);
    let lb = relative_luminance(bg);
    let hi = la.max(lb);
    let lo = la.min(lb);
    (hi + 0.05) / (lo + 0.05)
}

pub fn contrasting_ink(bg: [f32; 4]) -> [f32; 4] {
    let black = [0.0, 0.0, 0.0, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    if wcag_contrast_ratio(black, bg) >= wcag_contrast_ratio(white, bg) {
        black
    } else {
        white
    }
}

/// 保证任意前景色在目标底板上恒定达到目标 WCAG 对比度（高对比度模式 >= 7.0:1）。
pub fn ensure_accessible_contrast(
    fg: [f32; 4],
    bg: [f32; 4],
    is_dark: bool,
    min_contrast: f64,
) -> [f32; 4] {
    let alpha = fg[3].clamp(0.0, 1.0);
    if wcag_contrast_ratio(fg, bg) >= min_contrast {
        return fg;
    }
    let blend_at = |t: f32| -> [f32; 4] {
        if is_dark {
            [
                fg[0] + (1.0 - fg[0]) * t,
                fg[1] + (1.0 - fg[1]) * t,
                fg[2] + (1.0 - fg[2]) * t,
                alpha,
            ]
        } else {
            let keep = 1.0 - t;
            [fg[0] * keep, fg[1] * keep, fg[2] * keep, alpha]
        }
    };
    if wcag_contrast_ratio(blend_at(1.0), bg) < min_contrast {
        let ink = contrasting_ink(bg);
        return [ink[0], ink[1], ink[2], alpha];
    }
    let mut lo = 0.0f32;
    let mut hi = 1.0f32;
    for _ in 0..16 {
        let mid = 0.5 * (lo + hi);
        if wcag_contrast_ratio(blend_at(mid), bg) >= min_contrast {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    blend_at(hi)
}

// ── 3. 离线 NOAA 日出日落与定时自动主题引擎 ─────────────────────────────────

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AutoThemeMode {
    #[default]
    Schedule,
    Sun,
}

impl AutoThemeMode {
    pub fn parse(raw: &str) -> Self {
        if raw.trim().eq_ignore_ascii_case("sun") {
            Self::Sun
        } else {
            Self::Schedule
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CityCoords {
    pub id: &'static str,
    pub lat: f64,
    pub lon: f64,
}

pub const BUILTIN_CITY_COORDS: &[CityCoords] = &[
    CityCoords { id: "beijing", lat: 39.9042, lon: 116.4074 },
    CityCoords { id: "shanghai", lat: 31.2304, lon: 121.4737 },
    CityCoords { id: "guangzhou", lat: 23.1291, lon: 113.2644 },
    CityCoords { id: "shenzhen", lat: 22.5431, lon: 114.0579 },
    CityCoords { id: "chengdu", lat: 30.5728, lon: 104.0668 },
    CityCoords { id: "hangzhou", lat: 30.2741, lon: 120.1551 },
    CityCoords { id: "hong_kong", lat: 22.3193, lon: 114.1694 },
    CityCoords { id: "taipei", lat: 25.0330, lon: 121.5654 },
    CityCoords { id: "tokyo", lat: 35.6762, lon: 139.6503 },
    CityCoords { id: "seoul", lat: 37.5665, lon: 126.9780 },
    CityCoords { id: "singapore", lat: 1.3521, lon: 103.8198 },
    CityCoords { id: "london", lat: 51.5074, lon: -0.1278 },
    CityCoords { id: "berlin", lat: 52.5200, lon: 13.4050 },
    CityCoords { id: "new_york", lat: 40.7128, lon: -74.0060 },
    CityCoords { id: "san_francisco", lat: 37.7749, lon: -122.4194 },
    CityCoords { id: "sydney", lat: -33.8688, lon: 151.2093 },
];

#[derive(Debug, Clone, PartialEq)]
pub struct AutoThemeSettings {
    pub enabled: bool,
    pub mode: AutoThemeMode,
    pub light_time: String,
    pub dark_time: String,
    pub city_id: String,
    pub latitude: f64,
    pub longitude: f64,
    pub sunrise_offset_min: i32,
    pub sunset_offset_min: i32,
}

impl Default for AutoThemeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: AutoThemeMode::Schedule,
            light_time: "07:00".to_string(),
            dark_time: "19:00".to_string(),
            city_id: "beijing".to_string(),
            latitude: 39.9042,
            longitude: 116.4074,
            sunrise_offset_min: 0,
            sunset_offset_min: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub tz_offset_minutes: i32,
}

pub fn parse_hh_mm(raw: &str) -> Option<i32> {
    let (h, m) = raw.trim().split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    let hh: i32 = h.parse().ok()?;
    let mm: i32 = m.parse().ok()?;
    if (0..=23).contains(&hh) && (0..=59).contains(&mm) {
        Some(hh * 60 + mm)
    } else {
        None
    }
}

#[inline]
pub const fn is_minute_in_dark_window(now_min: i32, light_min: i32, dark_min: i32) -> bool {
    if light_min == dark_min {
        return false;
    }
    if light_min < dark_min {
        now_min < light_min || now_min >= dark_min
    } else {
        now_min >= dark_min && now_min < light_min
    }
}

fn day_of_year(year: i32, month: u32, day: u32) -> i32 {
    const CUM: [i32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
    let leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
    let m_idx = (month.clamp(1, 12) - 1) as usize;
    CUM[m_idx] + day as i32 + if leap && month > 2 { 1 } else { 0 }
}

/// 纯离线 NOAA 太阳高度角日出/日落时间计算（返回当日分钟数 `[0, 1439]`）。
pub fn compute_noaa_sun_minutes(
    dt: LocalDateTime,
    lat_deg: f64,
    lon_deg: f64,
) -> Result<(i32, i32), bool> {
    let lat = lat_deg.clamp(-89.9, 89.9);
    let lon = lon_deg.clamp(-180.0, 180.0);
    let doy = day_of_year(dt.year, dt.month, dt.day) as f64;
    let gamma = (2.0 * PI / 365.0) * (doy - 1.0 + 0.5);
    let eq_time = 229.18
        * (0.000075
            + 0.001868 * gamma.cos()
            - 0.032077 * gamma.sin()
            - 0.014615 * (2.0 * gamma).cos()
            - 0.040849 * (2.0 * gamma).sin());
    let decl = 0.006918
        - 0.399912 * gamma.cos()
        + 0.070257 * gamma.sin()
        - 0.006758 * (2.0 * gamma).cos()
        + 0.000907 * (2.0 * gamma).sin()
        - 0.002697 * (3.0 * gamma).cos()
        + 0.001480 * (3.0 * gamma).sin();

    let lat_rad = lat * DEG_TO_RAD;
    let zenith_rad = OFFICIAL_SOLAR_ZENITH_DEG * DEG_TO_RAD;
    let cos_ha = (zenith_rad.cos() / (lat_rad.cos() * decl.cos())) - lat_rad.tan() * decl.tan();

    if cos_ha > 1.0 {
        return Err(true); // Polar night -> dark
    }
    if cos_ha < -1.0 {
        return Err(false); // Polar day -> light
    }

    let ha_deg = cos_ha.acos() * RAD_TO_DEG;
    let solar_noon_utc = 720.0 - 4.0 * lon - eq_time;
    let tz = dt.tz_offset_minutes as f64;
    let sunrise = (solar_noon_utc - 4.0 * ha_deg + tz).round() as i32;
    let sunset = (solar_noon_utc + 4.0 * ha_deg + tz).round() as i32;
    Ok((sunrise.rem_euclid(1440), sunset.rem_euclid(1440)))
}

pub fn evaluate_auto_theme_dark(cfg: &AutoThemeSettings, dt: LocalDateTime) -> bool {
    let now_min = (dt.hour.min(23) * 60 + dt.minute.min(59)) as i32;
    let fallback_light = parse_hh_mm(&cfg.light_time).unwrap_or(7 * 60);
    let fallback_dark = parse_hh_mm(&cfg.dark_time).unwrap_or(19 * 60);

    match cfg.mode {
        AutoThemeMode::Schedule => is_minute_in_dark_window(now_min, fallback_light, fallback_dark),
        AutoThemeMode::Sun => {
            let (lat, lon) = BUILTIN_CITY_COORDS
                .iter()
                .find(|c| c.id.eq_ignore_ascii_case(cfg.city_id.trim()))
                .map(|c| (c.lat, c.lon))
                .unwrap_or((cfg.latitude, cfg.longitude));
            match compute_noaa_sun_minutes(dt, lat, lon) {
                Ok((sr, ss)) => {
                    let eff_sr = (sr + cfg.sunrise_offset_min.clamp(-120, 120)).rem_euclid(1440);
                    let eff_ss = (ss + cfg.sunset_offset_min.clamp(-120, 120)).rem_euclid(1440);
                    is_minute_in_dark_window(now_min, eff_sr, eff_ss)
                }
                Err(polar_dark) => polar_dark,
            }
        }
    }
}

pub fn query_local_datetime() -> LocalDateTime {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTimeWin {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    #[repr(C)]
    struct TimeZoneInfo {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: SystemTimeWin,
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: SystemTimeWin,
        daylight_bias: i32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTimeWin);
        fn GetTimeZoneInformation(lp_time_zone_information: *mut TimeZoneInfo) -> u32;
    }

    let mut st = SystemTimeWin::default();
    let mut tzi: TimeZoneInfo = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut st);
    }
    let tz_id = unsafe { GetTimeZoneInformation(&mut tzi) };
    let extra_bias = if tz_id == 2 {
        tzi.daylight_bias
    } else {
        tzi.standard_bias
    };
    let tz_offset_minutes = -(tzi.bias + extra_bias);
    LocalDateTime {
        year: st.year as i32,
        month: st.month as u32,
        day: st.day as u32,
        hour: st.hour as u32,
        minute: st.minute as u32,
        tz_offset_minutes,
    }
}

// ── 4. 通用圆角双保险 (`CornerRadiusHelper`) ──────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowCornerPolicyInput {
    pub window_style: u32,
    pub is_win11: bool,
    pub is_windows_server: bool,
    pub dwm_composition_enabled: bool,
    pub dwm_corner_succeeded: bool,
    pub radius_px: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCornerAction {
    ClearToSquare,
    DwmHardwareOnlyClearRgn,
    DwmAndPopupRegionFallback,
    RegionFallbackOnly { redraw: bool },
}

#[inline]
pub const fn should_use_region_fallback_for_rounded_corners(
    window_style: u32,
    is_win11: bool,
    is_windows_server: bool,
    dwm_composition_enabled: bool,
    dwm_corner_succeeded: bool,
) -> bool {
    let has_caption = (window_style & WS_CAPTION.0) == WS_CAPTION.0;
    !(has_caption && is_win11 && !is_windows_server && dwm_composition_enabled && dwm_corner_succeeded)
}

pub const fn decide_window_corner_action(input: &WindowCornerPolicyInput) -> WindowCornerAction {
    if input.radius_px <= 0 {
        return WindowCornerAction::ClearToSquare;
    }
    let has_caption = (input.window_style & WS_CAPTION.0) == WS_CAPTION.0;
    if !should_use_region_fallback_for_rounded_corners(
        input.window_style,
        input.is_win11,
        input.is_windows_server,
        input.dwm_composition_enabled,
        input.dwm_corner_succeeded,
    ) {
        return WindowCornerAction::DwmHardwareOnlyClearRgn;
    }
    if !has_caption && input.is_win11 && !input.is_windows_server && input.dwm_corner_succeeded {
        return WindowCornerAction::DwmAndPopupRegionFallback;
    }
    WindowCornerAction::RegionFallbackOnly {
        redraw: !has_caption,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FramelessNcAction {
    PassToDefWindowProc,
    Return(isize),
    ExtendDwmFrameAndReturnZero,
}

pub const fn decide_frameless_nc_message(
    msg: u32,
    is_iconic: bool,
    dwm_nc_rendering_enabled: bool,
) -> FramelessNcAction {
    match msg {
        WM_NCCALCSIZE => FramelessNcAction::Return(0),
        WM_NCACTIVATE => {
            if is_iconic {
                FramelessNcAction::PassToDefWindowProc
            } else {
                FramelessNcAction::Return(1)
            }
        }
        WM_NCPAINT => {
            if is_iconic || dwm_nc_rendering_enabled {
                FramelessNcAction::PassToDefWindowProc
            } else {
                FramelessNcAction::Return(0)
            }
        }
        WM_DWMCOMPOSITIONCHANGED => FramelessNcAction::ExtendDwmFrameAndReturnZero,
        _ => FramelessNcAction::PassToDefWindowProc,
    }
}

pub fn apply_universal_rounded_corners(
    hwnd: HWND,
    width: i32,
    height: i32,
    radius: i32,
    caps: &ViewerSystemCapabilities,
) -> Option<WindowCornerAction> {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } || width <= 0 || height <= 0
    {
        return None;
    }
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let dwm_enabled = dyn_dwm_is_composition_enabled();
    let dwm_corner_ok = if radius <= 0 {
        dyn_dwm_set_corner_preference(hwnd, DWMWCP_DONOTROUND)
    } else {
        dyn_dwm_set_corner_preference(hwnd, DWMWCP_ROUND)
    };

    let action = decide_window_corner_action(&WindowCornerPolicyInput {
        window_style: style,
        is_win11: caps.is_win11,
        is_windows_server: caps.is_windows_server,
        dwm_composition_enabled: dwm_enabled,
        dwm_corner_succeeded: dwm_corner_ok,
        radius_px: radius,
    });

    match action {
        WindowCornerAction::ClearToSquare => clear_window_region_if_set(hwnd, true),
        WindowCornerAction::DwmHardwareOnlyClearRgn => clear_window_region_if_set(hwnd, false),
        WindowCornerAction::DwmAndPopupRegionFallback => {
            let rgn = unsafe {
                CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2)
            };
            if !rgn.is_invalid() {
                unsafe {
                    let _ = SetWindowRgn(hwnd, Some(rgn), true);
                }
            }
        }
        WindowCornerAction::RegionFallbackOnly { redraw } => {
            let rgn = unsafe {
                CreateRoundRectRgn(0, 0, width + 1, height + 1, radius * 2, radius * 2)
            };
            if !rgn.is_invalid() {
                unsafe {
                    let _ = SetWindowRgn(hwnd, Some(rgn), redraw);
                }
            }
        }
    }
    Some(action)
}

#[allow(dead_code)]
pub fn handle_frameless_non_client_message(
    hwnd: HWND,
    msg: u32,
    _wparam: WPARAM,
    _lparam: LPARAM,
) -> Option<LRESULT> {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let iconic = unsafe { IsIconic(hwnd).as_bool() };
    let dwm_nc = if msg == WM_NCPAINT {
        dyn_dwm_is_nc_rendering_enabled(hwnd)
    } else {
        false
    };
    match decide_frameless_nc_message(msg, iconic, dwm_nc) {
        FramelessNcAction::PassToDefWindowProc => None,
        FramelessNcAction::Return(v) => Some(LRESULT(v)),
        FramelessNcAction::ExtendDwmFrameAndReturnZero => {
            dyn_dwm_extend_frame(hwnd, &MARGINS {
                cxLeftWidth: 1,
                cxRightWidth: 1,
                cyTopHeight: 1,
                cyBottomHeight: 1,
            });
            Some(LRESULT(0))
        }
    }
}

/// 将基础字号按 `TextScaleFactor` 缩放并守卫 `>= 11.8px` 下限。
#[inline]
pub fn effective_ui_font_size(base_dip: f32, text_scale_factor: f32) -> f32 {
    let scaled = base_dip * text_scale_factor.clamp(1.0, 2.25);
    scaled.max(MIN_UI_FONT_SIZE_DIP)
}

// ── 5. 聚合视觉主题快照 & 只读 config.json SSOT 解析器 ─────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct ViewerThemeConfig {
    pub theme_mode: String,
    pub accent_color: String,
    pub surface_material: SurfaceMaterial,
    pub auto_theme: AutoThemeSettings,
}

impl Default for ViewerThemeConfig {
    fn default() -> Self {
        Self {
            theme_mode: "system".to_string(),
            accent_color: "blue".to_string(),
            surface_material: SurfaceMaterial::Mica,
            auto_theme: AutoThemeSettings::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewerVisualTheme {
    pub is_dark: bool,
    pub high_contrast: bool,
    pub is_opaque_surface: bool,
    pub surface_material: SurfaceMaterial,
    pub dwm_backdrop: DwmBackdropKind,
    pub windowed_bg: [f32; 4],
    pub panel_bg: [f32; 4],
    pub panel_border: [f32; 4],
    pub text_primary: [f32; 4],
    pub text_secondary: [f32; 4],
    pub accent: [f32; 4],
    pub text_scale_factor: f32,
}

impl Default for ViewerVisualTheme {
    fn default() -> Self {
        resolve_visual_theme(
            &ViewerThemeConfig {
                surface_material: SurfaceMaterial::PurePorcelain,
                ..ViewerThemeConfig::default()
            },
            &ViewerSystemCapabilities::default(),
            None,
        )
    }
}

pub fn resolve_visual_theme(
    cfg: &ViewerThemeConfig,
    caps: &ViewerSystemCapabilities,
    local_dt_override: Option<LocalDateTime>,
) -> ViewerVisualTheme {
    let is_dark = if cfg.auto_theme.enabled {
        let dt = local_dt_override.unwrap_or_else(query_local_datetime);
        evaluate_auto_theme_dark(&cfg.auto_theme, dt)
    } else {
        match cfg.theme_mode.trim().to_ascii_lowercase().as_str() {
            "dark" => true,
            "light" => false,
            _ => caps.system_dark_theme,
        }
    };

    let (dwm_backdrop, is_opaque_surface) = resolve_material_backdrop(cfg.surface_material, caps);
    let raw_accent = resolve_accent_color(&cfg.accent_color, is_dark);

    if caps.high_contrast {
        let bg = if is_dark {
            [0.0, 0.0, 0.0, 1.0]
        } else {
            [1.0, 1.0, 1.0, 1.0]
        };
        let panel_bg = if is_dark {
            [0.04, 0.04, 0.05, 1.0]
        } else {
            [0.97, 0.97, 0.98, 1.0]
        };
        let text_primary = if is_dark {
            [1.0, 1.0, 1.0, 1.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let text_secondary = ensure_accessible_contrast(
            if is_dark {
                [0.88, 0.90, 0.94, 1.0]
            } else {
                [0.12, 0.14, 0.18, 1.0]
            },
            bg,
            is_dark,
            WCAG_AAA_MIN_CONTRAST,
        );
        let panel_border = if is_dark {
            [1.0, 1.0, 1.0, 0.90]
        } else {
            [0.0, 0.0, 0.0, 0.90]
        };
        let accent = ensure_accessible_contrast(raw_accent, bg, is_dark, WCAG_AAA_MIN_CONTRAST);
        return ViewerVisualTheme {
            is_dark,
            high_contrast: true,
            is_opaque_surface: true,
            surface_material: cfg.surface_material,
            dwm_backdrop: DwmBackdropKind::None,
            windowed_bg: bg,
            panel_bg,
            panel_border,
            text_primary,
            text_secondary,
            accent,
            text_scale_factor: caps.text_scale_factor.clamp(1.0, 2.25),
        };
    }

    let mut windowed_bg = cfg.surface_material.surface_tint(is_dark);
    if is_opaque_surface {
        windowed_bg[3] = 1.0;
    }

    let (panel_bg, panel_border, text_primary, text_secondary) = if is_dark {
        let pbg = match cfg.surface_material {
            SurfaceMaterial::WarmPaper => [0.165, 0.145, 0.135, 0.94],
            _ => [0.085, 0.092, 0.11, 0.90],
        };
        (
            pbg,
            [1.0, 1.0, 1.0, 0.17],
            [0.96, 0.97, 0.98, 1.0],
            [0.78, 0.80, 0.84, 1.0],
        )
    } else {
        let pbg = match cfg.surface_material {
            SurfaceMaterial::WarmPaper => [0.995, 0.988, 0.968, 0.96],
            _ => [0.98, 0.985, 0.995, 0.94],
        };
        (
            pbg,
            [0.06, 0.09, 0.16, 0.14],
            [0.07, 0.09, 0.14, 1.0],
            [0.28, 0.34, 0.43, 1.0],
        )
    };

    let accent = ensure_accessible_contrast(
        raw_accent,
        [windowed_bg[0], windowed_bg[1], windowed_bg[2], 1.0],
        is_dark,
        DEFAULT_ACCENT_MIN_CONTRAST,
    );

    ViewerVisualTheme {
        is_dark,
        high_contrast: false,
        is_opaque_surface,
        surface_material: cfg.surface_material,
        dwm_backdrop,
        windowed_bg,
        panel_bg,
        panel_border,
        text_primary,
        text_secondary,
        accent,
        text_scale_factor: caps.text_scale_factor.clamp(1.0, 2.25),
    }
}

pub struct ViewerThemeTracker {
    config_path: Option<PathBuf>,
    last_mtime: Option<SystemTime>,
    pub config: ViewerThemeConfig,
    pub caps: ViewerSystemCapabilities,
    pub visual: ViewerVisualTheme,
}

impl ViewerThemeTracker {
    pub fn init(is_warp: bool) -> Self {
        let config_path = resolve_config_path();
        let (config, last_mtime) = match config_path.as_deref() {
            Some(p) => read_theme_config_from_file(p),
            None => (ViewerThemeConfig::default(), None),
        };
        let caps = ViewerSystemCapabilities::probe(is_warp);
        let visual = resolve_visual_theme(&config, &caps, None);
        Self {
            config_path,
            last_mtime,
            config,
            caps,
            visual,
        }
    }

    pub fn config_dir(&self) -> Option<&Path> {
        self.config_path.as_deref().and_then(|p| p.parent())
    }

    /// 刷新系统能力与 `config.json`（仅在 mtime 变化或系统设置变更时重算）；返回是否发生变化。
    pub fn refresh(&mut self, force_system_probe: bool, is_warp: bool) -> bool {
        let mut changed = false;
        if force_system_probe {
            let new_caps = ViewerSystemCapabilities::probe(is_warp);
            if new_caps != self.caps {
                self.caps = new_caps;
                changed = true;
            }
        }
        if let Some(ref p) = self.config_path {
            let mtime = fs::metadata(p).and_then(|m| m.modified()).ok();
            if mtime != self.last_mtime {
                let (new_cfg, new_mt) = read_theme_config_from_file(p);
                self.last_mtime = new_mt;
                if new_cfg != self.config {
                    self.config = new_cfg;
                    changed = true;
                }
            }
        }
        let new_visual = resolve_visual_theme(&self.config, &self.caps, None);
        if new_visual != self.visual {
            self.visual = new_visual;
            changed = true;
        }
        changed
    }
}

/// 为指定原生窗口应用 Win11 DWM 沉浸暗色标题栏 + 5 档 Backdrop + 客户端延伸边距（`solid`/`warm`/降级态清零）。
pub fn apply_window_dwm_theme(hwnd: HWND, visual: &ViewerVisualTheme, apply_backdrop: bool) {
    if hwnd.is_invalid() || unsafe { !IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    let dark_val: i32 = if visual.is_dark { 1 } else { 0 };
    dyn_dwm_set_i32_attr(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE.0 as u32, dark_val);

    if apply_backdrop {
        let backdrop_val = visual.dwm_backdrop.to_win32().0;
        let ok = dyn_dwm_set_i32_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE.0 as u32, backdrop_val);
        let margins = if ok && !visual.is_opaque_surface && visual.dwm_backdrop != DwmBackdropKind::None
        {
            MARGINS {
                cxLeftWidth: -1,
                cxRightWidth: -1,
                cyTopHeight: -1,
                cyBottomHeight: -1,
            }
        } else {
            MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            }
        };
        dyn_dwm_extend_frame(hwnd, &margins);
    } else {
        let _ = dyn_dwm_set_i32_attr(hwnd, DWMWA_SYSTEMBACKDROP_TYPE.0 as u32, DWMSBT_NONE.0);
        dyn_dwm_extend_frame(
            hwnd,
            &MARGINS {
                cxLeftWidth: 0,
                cxRightWidth: 0,
                cyTopHeight: 0,
                cyBottomHeight: 0,
            },
        );
    }
}

/// 单独同步看图器窗口的通用圆角双保险（必须在 `SetWindowPos` / `ShowWindow(SW_MAXIMIZE)`
/// 与 `WM_SIZE` / `WM_DPICHANGED` 之后调用，确保 `GetWindowRect` 与 `IsZoomed` 均为最新状态）。
pub fn sync_viewer_window_rounded_corners(
    hwnd: HWND,
    is_windowed: bool,
    theme: &ViewerThemeTracker,
) {
    if hwnd.is_invalid() {
        return;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        let radius = if is_windowed && unsafe { !IsZoomed(hwnd).as_bool() } {
            8
        } else {
            0
        };
        let _ = apply_universal_rounded_corners(
            hwnd,
            rc.right - rc.left,
            rc.bottom - rc.top,
            radius,
            &theme.caps,
        );
    }
}

/// 统一为看图器窗口施加 DWM 主题材质与通用圆角双保险。
pub fn apply_viewer_window_theme_and_corners(
    hwnd: HWND,
    is_windowed: bool,
    theme: &ViewerThemeTracker,
) {
    if hwnd.is_invalid() {
        return;
    }
    apply_window_dwm_theme(hwnd, &theme.visual, is_windowed);
    sync_viewer_window_rounded_corners(hwnd, is_windowed, theme);
}

/// 首次启动安全置前策略：先显现窗口，在 `--windowed` 模式下通过短暂 `TOPMOST -> NOTOPMOST`
/// 提拉 Z 序至所有普通窗最前并尝试破前景焦点锁激活，随后立即恢复非置顶普通窗行为。
pub fn raise_viewer_window_on_launch(hwnd: HWND, is_windowed: bool) {
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        if is_windowed {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let fg = GetForegroundWindow();
        if fg != hwnd && !fg.is_invalid() {
            let fg_tid = GetWindowThreadProcessId(fg, None);
            let cur_tid = GetCurrentThreadId();
            if fg_tid != 0 && fg_tid != cur_tid {
                let attached = AttachThreadInput(cur_tid, fg_tid, true).as_bool();
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(cur_tid, fg_tid, false);
                }
            }
        }
    }
}

/// 零轮询 `config.json` 目录变更监视句柄（RAII 自动释放）。
pub struct ConfigDirWatch(Option<HANDLE>);

impl ConfigDirWatch {
    pub fn open(dir: Option<&Path>) -> Self {
        let h = dir.filter(|d| d.is_dir()).and_then(|d| {
            let dir_w = to_wide(&d.to_string_lossy());
            unsafe {
                FindFirstChangeNotificationW(
                    PCWSTR(dir_w.as_ptr()),
                    false,
                    FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME,
                )
                .ok()
            }
        });
        Self(h)
    }

    pub fn raw_handle(&self) -> Option<HANDLE> {
        self.0
    }

    /// 重新挂起下一轮变更通知；若目录失效导致 `FindNextChangeNotification` 失败，
    /// 立即关闭并清空句柄停止监控，防止静止消息循环 `MsgWaitForMultipleObjectsEx` 100% CPU 空转。
    pub fn arm_next(&mut self) -> bool {
        let Some(h) = self.0 else {
            return false;
        };
        let ok = unsafe { FindNextChangeNotification(h).is_ok() };
        if !ok {
            if let Some(stale) = self.0.take() {
                unsafe {
                    let _ = FindCloseChangeNotification(stale);
                }
            }
            return false;
        }
        true
    }
}

impl Drop for ConfigDirWatch {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            unsafe {
                let _ = FindCloseChangeNotification(h);
            }
        }
    }
}

// ── 6. 数据目录 config.json 路径解析与轻量级零分配读取 ────────────────────────

pub fn resolve_config_path_with_roots(
    override_cfg: Option<&str>,
    override_data_root: Option<&str>,
    exe_dir: Option<&Path>,
    custom_data_dir: Option<&str>,
    local_app_data: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = override_cfg.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    if let Some(root) = override_data_root.map(str::trim).filter(|s| !s.is_empty()) {
        let root_path = PathBuf::from(root);
        if root_path.is_absolute() {
            return Some(root_path.join("config").join("config.json"));
        }
    }
    if let Some(dir) = exe_dir {
        for portable_root in [".tools3000", "data", "portable_data"] {
            let root_dir = dir.join(portable_root);
            if root_dir.is_dir() {
                let cfg_path = root_dir.join("config").join("config.json");
                if cfg_path.exists() {
                    return Some(cfg_path);
                }
                let legacy = dir.join("config.json");
                if legacy.exists() {
                    return Some(legacy);
                }
                return Some(cfg_path);
            }
        }
        let legacy = dir.join("config.json");
        if legacy.exists() {
            return Some(legacy);
        }
        if dir.join("portable.flag").is_file() && !dir.join("unins000.exe").exists() {
            return Some(dir.join("data").join("config").join("config.json"));
        }
    }
    if let Some(custom_dir) = custom_data_dir.and_then(validate_existing_custom_data_dir) {
        let cfg = custom_dir.join("config").join("config.json");
        if cfg.exists() {
            return Some(cfg);
        }
        let legacy = custom_dir.join("config.json");
        if legacy.exists() {
            return Some(legacy);
        }
        return Some(cfg);
    }
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let std_cfg = PathBuf::from(lad)
            .join("Tools3000")
            .join("config")
            .join("config.json");
        if std_cfg.exists() {
            return Some(std_cfg);
        }
        let legacy = PathBuf::from(lad).join("Tools3000").join("config.json");
        if legacy.exists() {
            return Some(legacy);
        }
        return Some(std_cfg);
    }
    None
}

pub fn resolve_config_path() -> Option<PathBuf> {
    let override_cfg = env::var("TOOLS3000_CONFIG_PATH").ok();
    let override_root = env::var("TOOLS3000_DATA_ROOT").ok();
    let exe_path = env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(|p| p.parent());
    let custom_dir = read_hkcu_custom_data_dir().map(|p| p.to_string_lossy().into_owned());
    let local_app_data = env::var("LOCALAPPDATA").ok();
    resolve_config_path_with_roots(
        override_cfg.as_deref(),
        override_root.as_deref(),
        exe_dir,
        custom_dir.as_deref(),
        local_app_data.as_deref(),
    )
}

fn read_theme_config_from_file(path: &Path) -> (ViewerThemeConfig, Option<SystemTime>) {
    let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
    let Ok(raw) = fs::read_to_string(path) else {
        return (ViewerThemeConfig::default(), mtime);
    };
    (parse_theme_config_json(&raw), mtime)
}

/// 零第三方依赖解析 `config.json` 中的 `/general/*` 主题与材质字段。
pub fn parse_theme_config_json(raw: &str) -> ViewerThemeConfig {
    let mut cfg = ViewerThemeConfig::default();
    let Some(general_obj) = extract_json_object_body(raw, "general") else {
        return cfg;
    };

    if let Some(v) = extract_json_string(general_obj, "theme") {
        cfg.theme_mode = v;
    }
    if let Some(v) = extract_json_string(general_obj, "accentColor") {
        cfg.accent_color = v;
    }
    if let Some(v) = extract_json_string(general_obj, "surfaceMaterial") {
        cfg.surface_material = SurfaceMaterial::parse(&v);
    }

    if let Some(b) = extract_json_bool(general_obj, "autoThemeEnabled") {
        cfg.auto_theme.enabled = b;
    }
    if let Some(v) = extract_json_string(general_obj, "autoThemeMode") {
        cfg.auto_theme.mode = AutoThemeMode::parse(&v);
    }
    if let Some(v) = extract_json_string(general_obj, "autoThemeLightTime") {
        cfg.auto_theme.light_time = v;
    }
    if let Some(v) = extract_json_string(general_obj, "autoThemeDarkTime") {
        cfg.auto_theme.dark_time = v;
    }
    if let Some(v) = extract_json_string(general_obj, "autoThemeCityId") {
        cfg.auto_theme.city_id = v;
    }
    if let Some(v) = extract_json_number(general_obj, "autoThemeLatitude") {
        cfg.auto_theme.latitude = v;
    }
    if let Some(v) = extract_json_number(general_obj, "autoThemeLongitude") {
        cfg.auto_theme.longitude = v;
    }
    if let Some(v) = extract_json_number(general_obj, "autoThemeSunriseOffsetMin") {
        cfg.auto_theme.sunrise_offset_min = v.round() as i32;
    }
    if let Some(v) = extract_json_number(general_obj, "autoThemeSunsetOffsetMin") {
        cfg.auto_theme.sunset_offset_min = v.round() as i32;
    }

    // 兼容嵌套 `/general/autoTheme/*` 结构
    if let Some(at_obj) = extract_json_object_body(general_obj, "autoTheme") {
        if let Some(b) = extract_json_bool(at_obj, "enabled") {
            cfg.auto_theme.enabled = b;
        }
        if let Some(v) = extract_json_string(at_obj, "mode") {
            cfg.auto_theme.mode = AutoThemeMode::parse(&v);
        }
        if let Some(v) = extract_json_string(at_obj, "lightTime") {
            cfg.auto_theme.light_time = v;
        }
        if let Some(v) = extract_json_string(at_obj, "darkTime") {
            cfg.auto_theme.dark_time = v;
        }
        if let Some(v) = extract_json_string(at_obj, "cityId") {
            cfg.auto_theme.city_id = v;
        }
        if let Some(v) = extract_json_number(at_obj, "latitude") {
            cfg.auto_theme.latitude = v;
        }
        if let Some(v) = extract_json_number(at_obj, "longitude") {
            cfg.auto_theme.longitude = v;
        }
        if let Some(v) = extract_json_number(at_obj, "sunriseOffsetMin") {
            cfg.auto_theme.sunrise_offset_min = v.round() as i32;
        }
        if let Some(v) = extract_json_number(at_obj, "sunsetOffsetMin") {
            cfg.auto_theme.sunset_offset_min = v.round() as i32;
        }
    }

    cfg
}

fn find_json_field_value_start(obj: &str, key: &str) -> Option<usize> {
    let bytes = obj.as_bytes();
    let n = bytes.len();
    let mut i = 0usize;
    let mut depth = 0i32;

    while i < n {
        let b = bytes[i];
        if b == b'"' {
            let str_start = i + 1;
            i += 1;
            while i < n {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    break;
                }
                i += 1;
            }
            let str_end = i;
            i += 1;
            if depth <= 1 && str_end <= n && obj.get(str_start..str_end) == Some(key) {
                while i < n && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                if i < n && bytes[i] == b':' {
                    i += 1;
                    while i < n && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    return Some(i);
                }
            }
            continue;
        }
        match b {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_json_object_body<'a>(src: &'a str, key: &str) -> Option<&'a str> {
    let start = find_json_field_value_start(src, key)?;
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'{') {
        return None;
    }
    let mut i = start;
    let mut depth = 0i32;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' => in_str = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return src.get(start..=i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn extract_json_string(obj: &str, key: &str) -> Option<String> {
    let start = find_json_field_value_start(obj, key)?;
    let bytes = obj.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut out = String::new();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            let esc = bytes[i + 1];
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                _ => {}
            }
            i += 2;
            continue;
        }
        if b == b'"' {
            return Some(out);
        }
        let ch = obj[i..].chars().next()?;
        out.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn extract_json_bool(obj: &str, key: &str) -> Option<bool> {
    let start = find_json_field_value_start(obj, key)?;
    if obj[start..].starts_with("true") {
        Some(true)
    } else if obj[start..].starts_with("false") {
        Some(false)
    } else {
        None
    }
}

fn extract_json_number(obj: &str, key: &str) -> Option<f64> {
    let start = find_json_field_value_start(obj, key)?;
    let slice = &obj[start..];
    let end = slice
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '+' | '.' | 'e' | 'E'))
        .unwrap_or(slice.len());
    if end == 0 {
        return None;
    }
    slice[..end].parse::<f64>().ok()
}

// ── 7. Win32 能力探测与 dwmapi.dll 动态解析实现 ───────────────────────────────

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn read_personalize_dword(value_name: &str, default_val: u32) -> u32 {
    unsafe {
        let sub = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return default_val;
        }
        let val_w = to_wide(value_name);
        let mut val: u32 = default_val;
        let mut sz = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut sz),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok { val } else { default_val }
    }
}

fn query_text_scale_factor() -> f32 {
    unsafe {
        let sub = to_wide("Software\\Microsoft\\Accessibility");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return 1.0;
        }
        let val_w = to_wide("TextScaleFactor");
        let mut val: u32 = 100;
        let mut sz = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            Some(&mut val as *mut u32 as *mut u8),
            Some(&mut sz),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok {
            (val as f32 / 100.0).clamp(1.0, 2.25)
        } else {
            1.0
        }
    }
}

fn query_high_contrast_enabled() -> bool {
    #[repr(C)]
    struct HighContrastW {
        cb_size: u32,
        dw_flags: u32,
        lpsz_default_scheme: *mut u16,
    }
    const HCF_HIGHCONTRASTON: u32 = 0x0000_0001;
    let mut hc = HighContrastW {
        cb_size: std::mem::size_of::<HighContrastW>() as u32,
        dw_flags: 0,
        lpsz_default_scheme: std::ptr::null_mut(),
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            hc.cb_size,
            Some((&mut hc as *mut HighContrastW).cast()),
            Default::default(),
        )
        .is_ok()
    };
    ok && (hc.dw_flags & HCF_HIGHCONTRASTON) != 0
}

fn query_os_build_and_server() -> (u32, bool) {
    #[repr(C)]
    struct OsVersionInfoExW {
        dw_os_version_info_size: u32,
        dw_major_version: u32,
        dw_minor_version: u32,
        dw_build_number: u32,
        dw_platform_id: u32,
        sz_csd_version: [u16; 128],
        w_service_pack_major: u16,
        w_service_pack_minor: u16,
        w_suite_mask: u16,
        w_product_type: u8,
        w_reserved: u8,
    }
    const VER_NT_WORKSTATION: u8 = 1;
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(lp_version_information: *mut OsVersionInfoExW) -> i32;
    }
    let mut info: OsVersionInfoExW = unsafe { std::mem::zeroed() };
    info.dw_os_version_info_size = std::mem::size_of::<OsVersionInfoExW>() as u32;
    let st = unsafe { RtlGetVersion(&mut info) };
    if st == 0 {
        (
            info.dw_build_number,
            info.w_product_type != VER_NT_WORKSTATION,
        )
    } else {
        (19045, false)
    }
}

fn read_hkcu_custom_data_dir() -> Option<PathBuf> {
    let sub_key = to_wide("Software\\Tools3000");
    let val_name = to_wide("DataDir");
    let mut cb_bytes: u32 = 0;
    let st_len = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(val_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut cb_bytes),
        )
    };
    if st_len.is_err() || !(2..=MAX_HKCU_DATA_DIR_BYTES).contains(&cb_bytes) {
        return None;
    }
    let mut buf = vec![0u16; (cb_bytes as usize).div_ceil(2)];
    let mut cb_read = (buf.len() * 2) as u32;
    let st_read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_key.as_ptr()),
            PCWSTR(val_name.as_ptr()),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut cb_read),
        )
    };
    if st_read.is_err() {
        return None;
    }
    let mut wlen = (cb_read as usize / 2).min(buf.len());
    while wlen > 0 && buf[wlen - 1] == 0 {
        wlen -= 1;
    }
    if wlen == 0 {
        return None;
    }
    let s = String::from_utf16_lossy(&buf[..wlen]).trim().to_string();
    if s.is_empty() { None } else { Some(PathBuf::from(s)) }
}

fn validate_existing_custom_data_dir(raw: &str) -> Option<PathBuf> {
    let trimmed_outer = raw.trim();
    let trimmed = trimmed_outer
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .map(str::trim)
        .unwrap_or(trimmed_outer);
    if trimmed.is_empty() || trimmed.starts_with("//") || trimmed.starts_with("\\\\.\\") {
        return None;
    }
    let path = Path::new(trimmed);
    let mut has_disk = false;
    let mut has_root = false;
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if d.is_ascii_alphabetic() => {
                    has_disk = true;
                }
                _ => return None,
            },
            Component::RootDir => has_root = true,
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir => return None,
        }
    }
    if !has_disk || !has_root || !has_normal {
        return None;
    }
    let p = PathBuf::from(trimmed);
    if p.is_dir() { Some(p) } else { None }
}

type FnDwmSetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *const c_void, u32) -> HRESULT;
type FnDwmGetWindowAttribute =
    unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
type FnDwmIsCompositionEnabled = unsafe extern "system" fn(*mut i32) -> HRESULT;
type FnDwmExtendFrameIntoClientArea = unsafe extern "system" fn(HWND, *const MARGINS) -> HRESULT;

fn load_dwmapi_proc(c_symbol: &core::ffi::CStr) -> Option<unsafe extern "system" fn() -> isize> {
    let dll_w = to_wide("dwmapi.dll");
    let module = unsafe {
        GetModuleHandleW(PCWSTR(dll_w.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll_w.as_ptr())))
            .ok()?
    };
    unsafe { GetProcAddress(module, PCSTR(c_symbol.as_ptr().cast())) }
}

fn dyn_dwm_set_i32_attr(hwnd: HWND, attr: u32, val: i32) -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmSetWindowAttribute") else {
        return false;
    };
    let func: FnDwmSetWindowAttribute = unsafe { std::mem::transmute(proc) };
    let hr = unsafe {
        func(
            hwnd,
            attr,
            (&val as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr.is_ok()
}

fn dyn_dwm_set_corner_preference(hwnd: HWND, pref: DWM_WINDOW_CORNER_PREFERENCE) -> bool {
    dyn_dwm_set_i32_attr(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE.0 as u32, pref.0)
}

fn dyn_dwm_is_composition_enabled() -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmIsCompositionEnabled") else {
        return false;
    };
    let func: FnDwmIsCompositionEnabled = unsafe { std::mem::transmute(proc) };
    let mut enabled: i32 = 0;
    let hr = unsafe { func(&mut enabled) };
    hr.is_ok() && enabled != 0
}

#[allow(dead_code)]
fn dyn_dwm_is_nc_rendering_enabled(hwnd: HWND) -> bool {
    let Some(proc) = load_dwmapi_proc(c"DwmGetWindowAttribute") else {
        return false;
    };
    let func: FnDwmGetWindowAttribute = unsafe { std::mem::transmute(proc) };
    let mut enabled: i32 = 0;
    let hr = unsafe {
        func(
            hwnd,
            DWMWA_NCRENDERING_ENABLED.0 as u32,
            (&mut enabled as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
    };
    hr.is_ok() && enabled != 0
}

fn dyn_dwm_extend_frame(hwnd: HWND, margins: &MARGINS) {
    let Some(proc) = load_dwmapi_proc(c"DwmExtendFrameIntoClientArea") else {
        return;
    };
    let func: FnDwmExtendFrameIntoClientArea = unsafe { std::mem::transmute(proc) };
    let _ = unsafe { func(hwnd, margins) };
}

fn clear_window_region_if_set(hwnd: HWND, redraw: bool) {
    let mut box_rc = RECT::default();
    let kind = unsafe { GetWindowRgnBox(hwnd, &mut box_rc) };
    if kind != RGN_ERROR {
        unsafe {
            let _ = SetWindowRgn(hwnd, Some(HRGN::default()), redraw);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{WS_OVERLAPPEDWINDOW, WS_POPUP};

    #[test]
    fn five_surface_materials_map_dwm_backdrops_and_degrade_cleanly() {
        let win11 = ViewerSystemCapabilities::default();
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::PurePorcelain, &win11),
            (DwmBackdropKind::None, true)
        );
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::WarmPaper, &win11),
            (DwmBackdropKind::None, true)
        );
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::Mica, &win11),
            (DwmBackdropKind::Mica, false)
        );
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::MicaAlt, &win11),
            (DwmBackdropKind::MicaAlt, false)
        );
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::Acrylic, &win11),
            (DwmBackdropKind::Acrylic, false)
        );

        // Win10 / WinServer / WARP / HighContrast 一律降级为纯实底
        let win10 = ViewerSystemCapabilities {
            os_build: 19045,
            is_win11: false,
            ..win11
        };
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::Mica, &win10),
            (DwmBackdropKind::None, true)
        );
        let server = ViewerSystemCapabilities {
            is_windows_server: true,
            is_win11: false,
            ..win11
        };
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::Acrylic, &server),
            (DwmBackdropKind::None, true)
        );
        let warp = ViewerSystemCapabilities {
            is_warp: true,
            ..win11
        };
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::MicaAlt, &warp),
            (DwmBackdropKind::None, true)
        );
        let hc = ViewerSystemCapabilities {
            high_contrast: true,
            ..win11
        };
        assert_eq!(
            resolve_material_backdrop(SurfaceMaterial::Mica, &hc),
            (DwmBackdropKind::None, true)
        );
    }

    #[test]
    fn high_contrast_enforces_wcag_aaa_seven_to_one_and_opaque_surface() {
        let cfg = ViewerThemeConfig {
            theme_mode: "dark".to_string(),
            accent_color: "#7C3AED".to_string(),
            surface_material: SurfaceMaterial::Acrylic,
            auto_theme: AutoThemeSettings::default(),
        };
        let caps = ViewerSystemCapabilities {
            high_contrast: true,
            text_scale_factor: 1.75,
            ..Default::default()
        };
        let vis = resolve_visual_theme(&cfg, &caps, None);
        assert!(vis.high_contrast);
        assert!(vis.is_opaque_surface);
        assert_eq!(vis.dwm_backdrop, DwmBackdropKind::None);
        assert!((vis.windowed_bg[3] - 1.0).abs() < 1e-6);
        assert!(wcag_contrast_ratio(vis.text_primary, vis.windowed_bg) >= WCAG_AAA_MIN_CONTRAST);
        assert!(wcag_contrast_ratio(vis.text_secondary, vis.windowed_bg) >= WCAG_AAA_MIN_CONTRAST);
        assert!(wcag_contrast_ratio(vis.accent, vis.windowed_bg) >= WCAG_AAA_MIN_CONTRAST);
    }

    #[test]
    fn offline_auto_theme_handles_schedule_sun_and_polar() {
        let sched = AutoThemeSettings {
            enabled: true,
            mode: AutoThemeMode::Schedule,
            light_time: "07:00".to_string(),
            dark_time: "19:00".to_string(),
            ..Default::default()
        };
        let noon = LocalDateTime {
            year: 2026,
            month: 6,
            day: 21,
            hour: 12,
            minute: 0,
            tz_offset_minutes: 480,
        };
        let midnight = LocalDateTime {
            hour: 23,
            minute: 30,
            ..noon
        };
        assert!(!evaluate_auto_theme_dark(&sched, noon));
        assert!(evaluate_auto_theme_dark(&sched, midnight));

        let sun = AutoThemeSettings {
            enabled: true,
            mode: AutoThemeMode::Sun,
            city_id: "beijing".to_string(),
            ..Default::default()
        };
        assert!(!evaluate_auto_theme_dark(&sun, noon));
        assert!(evaluate_auto_theme_dark(&sun, midnight));

        // 极地夏至极昼与冬至极夜不崩溃
        let polar_summer = LocalDateTime {
            year: 2026,
            month: 6,
            day: 21,
            hour: 12,
            minute: 0,
            tz_offset_minutes: 120,
        };
        assert_eq!(compute_noaa_sun_minutes(polar_summer, 78.22, 15.65), Err(false));
        let polar_winter = LocalDateTime {
            month: 12,
            day: 21,
            ..polar_summer
        };
        assert_eq!(compute_noaa_sun_minutes(polar_winter, 78.22, 15.65), Err(true));
    }

    #[test]
    fn corner_radius_policy_never_stacks_rgn_on_win11_caption_dwm() {
        // 1. Win11 + WS_CAPTION + DWM DWMWCP_ROUND 成功 -> 严禁 SetWindowRgn
        assert_eq!(
            decide_window_corner_action(&WindowCornerPolicyInput {
                window_style: WS_OVERLAPPEDWINDOW.0,
                is_win11: true,
                is_windows_server: false,
                dwm_composition_enabled: true,
                dwm_corner_succeeded: true,
                radius_px: 8,
            }),
            WindowCornerAction::DwmHardwareOnlyClearRgn
        );

        // 2. 无 WS_CAPTION 的 WS_POPUP 浮层 -> DWMWCP_ROUND + SetWindowRgn 双保险
        assert_eq!(
            decide_window_corner_action(&WindowCornerPolicyInput {
                window_style: WS_POPUP.0,
                is_win11: true,
                is_windows_server: false,
                dwm_composition_enabled: true,
                dwm_corner_succeeded: true,
                radius_px: 8,
            }),
            WindowCornerAction::DwmAndPopupRegionFallback
        );

        // 3. Win10 / WinServer / DWM 失败 -> RGN 降级
        assert_eq!(
            decide_window_corner_action(&WindowCornerPolicyInput {
                window_style: WS_OVERLAPPEDWINDOW.0,
                is_win11: false,
                is_windows_server: false,
                dwm_composition_enabled: true,
                dwm_corner_succeeded: false,
                radius_px: 8,
            }),
            WindowCornerAction::RegionFallbackOnly { redraw: false }
        );

        // 4. 最大化或 radius <= 0 -> 切回直角并清理 RGN
        assert_eq!(
            decide_window_corner_action(&WindowCornerPolicyInput {
                window_style: WS_OVERLAPPEDWINDOW.0,
                is_win11: true,
                is_windows_server: false,
                dwm_composition_enabled: true,
                dwm_corner_succeeded: true,
                radius_px: 0,
            }),
            WindowCornerAction::ClearToSquare
        );
    }

    #[test]
    fn text_scale_factor_preserves_minimum_floor() {
        assert!((effective_ui_font_size(12.0, 1.0) - 12.0).abs() < 1e-4);
        assert!((effective_ui_font_size(10.0, 1.0) - MIN_UI_FONT_SIZE_DIP).abs() < 1e-4);
        assert!((effective_ui_font_size(12.4, 1.75) - 21.7).abs() < 1e-3);
        assert!((effective_ui_font_size(12.4, 3.5) - 27.9).abs() < 1e-3);
    }

    #[test]
    fn config_json_parser_and_root_resolution_honor_ssot() {
        let json = r#"{
            "general": {
                "theme": "dark",
                "accentColor": "violet",
                "surfaceMaterial": "warm",
                "autoThemeEnabled": true,
                "autoThemeMode": "sun",
                "autoThemeCityId": "tokyo",
                "autoThemeSunriseOffsetMin": -15
            }
        }"#;
        let parsed = parse_theme_config_json(json);
        assert_eq!(parsed.theme_mode, "dark");
        assert_eq!(parsed.accent_color, "violet");
        assert_eq!(parsed.surface_material, SurfaceMaterial::WarmPaper);
        assert!(parsed.auto_theme.enabled);
        assert_eq!(parsed.auto_theme.mode, AutoThemeMode::Sun);
        assert_eq!(parsed.auto_theme.city_id, "tokyo");
        assert_eq!(parsed.auto_theme.sunrise_offset_min, -15);

        let p = resolve_config_path_with_roots(
            None,
            Some(r"D:\T3K_Sandbox"),
            None,
            None,
            Some(r"C:\Users\u\AppData\Local"),
        )
        .unwrap();
        assert_eq!(p, PathBuf::from(r"D:\T3K_Sandbox\config\config.json"));
    }

    #[test]
    fn config_dir_watch_stops_cleanly_when_empty_or_unarmed() {
        let mut watch = ConfigDirWatch::open(None);
        assert!(watch.raw_handle().is_none());
        assert!(!watch.arm_next());
        assert!(watch.raw_handle().is_none());
    }
}
