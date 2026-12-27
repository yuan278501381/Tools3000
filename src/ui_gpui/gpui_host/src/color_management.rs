//! GPUI adapter. The native capture plugin compiles the same display transform.
#[allow(clippy::needless_range_loop)]
#[path = "../../../color/display.rs"]
mod display;
use display::{resolve_transform_for_device, DisplayColorTransform};

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};

use gpui_kit::{rgb, rgba, Hsla, Rgba};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, HMONITOR, MONITORINFO, MONITORINFOEXW,
    MONITOR_DEFAULTTOPRIMARY, MONITOR_DEFAULTTONEAREST,
};

fn monitor_device_name(hmon: HMONITOR) -> String {
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe {
        GetMonitorInfoW(hmon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool()
    };
    if !ok {
        return String::new();
    }
    let end = mi
        .szDevice
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(mi.szDevice.len());
    String::from_utf16_lossy(&mi.szDevice[..end])
}

// ── 全局进程态 Per-Monitor 缓存与零开销快路径 ────────────────────────────────

struct ColorManagerState {
    active_device: String,
    active_transform: DisplayColorTransform,
    per_device_cache: HashMap<String, DisplayColorTransform>,
}

impl Default for ColorManagerState {
    fn default() -> Self {
        Self {
            active_device: String::new(),
            active_transform: DisplayColorTransform::identity("uninitialized"),
            per_device_cache: HashMap::new(),
        }
    }
}

/// 原子快路径开关：普通 sRGB / ACM / HDR / VM 显示器恒为 `false`，所有颜色调用 1 条分支指令零开销直通！
static CALIBRATION_ACTIVE: AtomicBool = AtomicBool::new(false);
/// 色彩配置单调递增版本号（跨屏触发 ICC 矩阵变化时递增，供主题桥接精准判重）
static COLOR_PROFILE_REVISION: AtomicU64 = AtomicU64::new(1);

#[inline]
pub fn color_profile_revision() -> u64 {
    COLOR_PROFILE_REVISION.load(Ordering::Acquire)
}

fn state_lock() -> &'static RwLock<ColorManagerState> {
    static STATE: OnceLock<RwLock<ColorManagerState>> = OnceLock::new();
    STATE.get_or_init(|| RwLock::new(ColorManagerState::default()))
}

fn apply_monitor_device(device_name: &str) -> bool {
    let Ok(mut st) = state_lock().write() else {
        return false;
    };
    if !device_name.is_empty() && st.active_device == device_name {
        return false;
    }
    let prev_reason = st.active_transform.reason.clone();
    let prev_identity = st.active_transform.is_identity;
    let next = st
        .per_device_cache
        .entry(device_name.to_string())
        .or_insert_with(|| resolve_transform_for_device(device_name))
        .clone();
    CALIBRATION_ACTIVE.store(!next.is_identity, Ordering::Release);
    let changed = prev_identity != next.is_identity || prev_reason != next.reason;
    if changed {
        COLOR_PROFILE_REVISION.fetch_add(1, Ordering::AcqRel);
    }
    st.active_device = device_name.to_string();
    st.active_transform = next;
    changed
}

fn clear_display_caches_and_bump_revision() {
    match state_lock().write() {
        Ok(mut st) => {
            st.per_device_cache.clear();
            st.active_device.clear();
        }
        Err(poisoned) => {
            let mut st = poisoned.into_inner();
            st.per_device_cache.clear();
            st.active_device.clear();
        }
    }
    COLOR_PROFILE_REVISION.fetch_add(1, Ordering::AcqRel);
}

/// 显示拓扑、ICC 配置文件或 HDR/ACM 状态发生热变更时清空全部显示器色彩缓存并立即重同步主显示器；
/// 每次调用均严格递增 `COLOR_PROFILE_REVISION`，确保下游即使新旧 reason 巧合一致也能感知变更。
pub fn invalidate_all_display_caches() -> bool {
    clear_display_caches_and_bump_revision();
    let _ = sync_to_primary_monitor();
    true
}

/// 清空全部显示器色彩缓存并立刻针对指定窗口所在显示器重同步（空句柄安全回退至主显示器）
pub fn invalidate_and_resync_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return invalidate_all_display_caches();
    }
    clear_display_caches_and_bump_revision();
    let _ = sync_to_hwnd(hwnd);
    true
}

/// 进程冷启动时同步至主显示器色彩配置（耗时 < 1ms，失败自动安全直通）
pub fn sync_to_primary_monitor() -> bool {
    let hmon = unsafe {
        MonitorFromPoint(
            windows::Win32::Foundation::POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        )
    };
    let dev = monitor_device_name(hmon);
    apply_monitor_device(&dev)
}

/// 窗口打开 / 跨屏移动 / 获焦时同步至该窗口所在显示器；仅当色域变换实际变更时返回 `true`
pub fn sync_to_hwnd(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let dev = monitor_device_name(hmon);
    apply_monitor_device(&dev)
}

// ── 公开零侵入色彩校准原语（全 5 窗统一单一事实源入口）────────────────────────

/// 将 sRGB `0xRRGGBB` 校准为当前显示器物理帧缓冲 RGB（普通 sRGB / ACM / HDR 下 1 条分支零开销直通）
#[inline]
pub fn calibrate_srgb_rgb24(hex: u32) -> u32 {
    if !CALIBRATION_ACTIVE.load(Ordering::Relaxed) {
        return hex & 0x00FF_FFFF;
    }
    if let Ok(st) = state_lock().read() {
        st.active_transform.map_srgb_rgb24(hex)
    } else {
        hex & 0x00FF_FFFF
    }
}

/// 从 sRGB `0xRRGGBB` 生成经当前显示器色彩管理校准的 `Hsla`
#[inline]
pub fn calibrated_rgb(hex: u32) -> Hsla {
    Hsla::from(rgb(calibrate_srgb_rgb24(hex)))
}

/// 从 sRGB `0xRRGGBB` + `alpha_u8` 生成经当前显示器色彩管理校准的 `Hsla`
#[inline]
pub fn calibrated_rgba(hex: u32, alpha_u8: u8) -> Hsla {
    let mapped = calibrate_srgb_rgb24(hex);
    Hsla::from(rgba((mapped << 8) | (alpha_u8 as u32)))
}

/// 将任意 sRGB `Hsla`（例如内联 `hsla(h, s, l, a)`）校准至当前显示器物理空间，完整保留 alpha
#[inline]
pub fn calibrate_srgb_hsla(color: Hsla) -> Hsla {
    if !CALIBRATION_ACTIVE.load(Ordering::Relaxed) || color.s < 0.005 {
        return color;
    }
    let rgba_in: Rgba = color.into();
    if let Ok(st) = state_lock().read() {
        let (r, g, b) = st.active_transform.map_srgb_f32(rgba_in.r, rgba_in.g, rgba_in.b);
        Hsla::from(Rgba {
            r,
            g,
            b,
            a: rgba_in.a,
        })
    } else {
        color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidate_caches_monotonically_bumps_revision_and_keeps_fast_path_safe() {
        let rev0 = color_profile_revision();
        assert!(invalidate_all_display_caches());
        let rev1 = color_profile_revision();
        assert!(
            rev1 > rev0,
            "color_profile_revision must strictly increase after invalidate_all_display_caches ({rev0} -> {rev1})"
        );

        assert!(invalidate_and_resync_hwnd(HWND(std::ptr::null_mut())));
        let rev2 = color_profile_revision();
        assert!(
            rev2 > rev1,
            "color_profile_revision must strictly increase after invalidate_and_resync_hwnd ({rev1} -> {rev2})"
        );

        // 验证校准快路径在缓存失效重同步后安全无崩溃、输出合法 24-bit RGB 并完整保留 alpha
        let mapped = calibrate_srgb_rgb24(0xFF25_63EB);
        assert!(mapped <= 0x00FF_FFFF);

        let c_rgb = calibrated_rgb(0x25_63EB);
        assert!(c_rgb.h.is_finite() && c_rgb.s.is_finite() && c_rgb.l.is_finite());

        let c_rgba = calibrated_rgba(0x25_63EB, 0xCC);
        assert!((c_rgba.a - (0xCC as f32 / 255.0)).abs() < 0.01);

        let c_hsla = calibrate_srgb_hsla(c_rgba);
        assert!((c_hsla.a - c_rgba.a).abs() < 0.001);
        assert!(c_hsla.h.is_finite() && c_hsla.s.is_finite() && c_hsla.l.is_finite());
    }
}
