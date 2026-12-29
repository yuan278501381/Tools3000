//! OCR 结果工作台几何记忆与自适应定位策略 (`studio_ocr/ocr_result/geometry.rs`)。
//!
//! 1:1 对齐 `main:src/ocr/OcrResultGeometryPolicy.h` 与 `OcrResultWindowWorkbench.cpp`：
//! - 首次打开按 `/ocr/resultViewMode`（默认 `InPlace`）与源图长宽比自适应尺寸；
//! - 支持 `/ocr/rememberResultWindowSize`、`/ocr/resultWindowWidthDip`、`/ocr/resultWindowHeightDip`、
//!   `/ocr/resultWindowPlacementMode`、`posXRatio`/`posYRatio`/`monitor` 与同会话内存记忆缓存；
//! - 切入 `Split` 且窗宽 `< 680 DIP` 时就地温和微扩，切 Tab 自动复位画布缩放与平移；
//! - 拖动/缩放结束（`WM_EXITSIZEMOVE`）后经 RPC 与会话缓存双轨持久化几何增量。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};

use serde_json::{Value, json};
use t3k_ocr::policy::geometry::{
    InitialWindowRectInput, OcrGeometryDelta, OcrResultGeometryPolicy, OcrResultPlacementMode,
};
use t3k_ocr::policy::paragraph_merge::OcrLineBreakMode;
use t3k_ocr::types::PixelRect;
use t3k_ocr::ui::result_window::{OcrResultViewMath, OcrViewMode};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW, MonitorFromWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos,
};

use super::{MIN_WINDOW_H_DIP, MIN_WINDOW_W_DIP, OcrResultWindow};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{load_sandbox_config, query_primary_work_area};
use crate::theme_sync::apply_overlay_rounded_corners;

/// 同进程会话级几何记忆覆盖（即便 P1 尚未落盘配置，本次会话重开结果窗也可立刻复用上次尺寸与位置）。
#[derive(Debug, Clone, Default)]
struct SessionGeometryCache {
    has_size: bool,
    width_dip: i32,
    height_dip: i32,
    has_pos: bool,
    pos_x_ratio: f64,
    pos_y_ratio: f64,
    monitor_device: String,
    view_mode: Option<OcrViewMode>,
    deep_guide_dismissed: Option<bool>,
}

static SESSION_GEOM_CACHE: OnceLock<Mutex<SessionGeometryCache>> = OnceLock::new();

fn session_cache() -> &'static Mutex<SessionGeometryCache> {
    SESSION_GEOM_CACHE.get_or_init(|| Mutex::new(SessionGeometryCache::default()))
}

/// 读取用户配置的默认视图模式（1:1 对齐 `main`: 读 `/ocr/resultViewMode`，缺省 `InPlace`）。
pub fn resolve_preferred_view_mode() -> OcrViewMode {
    if let Ok(cache) = session_cache().lock()
        && let Some(m) = cache.view_mode
    {
        return m;
    }
    if cfg!(test) {
        return OcrViewMode::InPlace;
    }
    let cfg = load_sandbox_config();
    if let Some(raw) = cfg
        .get("ocr")
        .and_then(|o| o.get("resultViewMode"))
        .and_then(Value::as_str)
    {
        return OcrViewMode::parse(raw);
    }
    OcrViewMode::InPlace
}

/// 读取用户配置的换行模式（`/ocr/lineBreakMode`）。
pub fn resolve_configured_line_break_mode() -> OcrLineBreakMode {
    if cfg!(test) {
        return OcrLineBreakMode::Preserve;
    }
    let cfg = load_sandbox_config();
    cfg.get("ocr")
        .and_then(|o| o.get("lineBreakMode"))
        .and_then(Value::as_str)
        .map(OcrLineBreakMode::parse)
        .unwrap_or(OcrLineBreakMode::Preserve)
}

/// 读取离线高精度 OCR 升级胶囊是否已被用户主动关闭（`/ocr/deepGuideDismissed`）。
pub fn resolve_deep_guide_dismissed() -> bool {
    if let Ok(cache) = session_cache().lock()
        && let Some(d) = cache.deep_guide_dismissed
    {
        return d;
    }
    if cfg!(test) {
        return false;
    }
    let cfg = load_sandbox_config();
    cfg.get("ocr")
        .and_then(|o| o.get("deepGuideDismissed").or_else(|| o.get("modelGuideDismissed")))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// 记忆本次会话关闭离线引导胶囊的状态。
pub fn mark_deep_guide_dismissed_in_session() {
    if let Ok(mut cache) = session_cache().lock() {
        cache.deep_guide_dismissed = Some(true);
    }
}

/// 记忆并异步上报视图模式变更（`/ocr/resultViewMode`）。
pub fn persist_view_mode_preference(mode: OcrViewMode) {
    if let Ok(mut cache) = session_cache().lock() {
        cache.view_mode = Some(mode);
    }
    if !cfg!(test) && OverlayIpcClient::global().has_pipe_session() {
        let mode_str = mode.as_str().to_string();
        let _ = std::thread::Builder::new()
            .name("t3k-ocr-vmode".to_string())
            .spawn(move || {
                let _ = OverlayIpcClient::global().call_host_rpc_sync(
                    "ocr",
                    "ocr.saveResultViewMode",
                    json!({ "viewMode": mode_str }),
                    1500,
                );
            });
    }
}

/// 获取指定窗口所在显示器的工作区与设备名（用于跨屏几何记忆）。
pub fn query_monitor_work_and_device(hwnd: HWND) -> (PixelRect, String) {
    if !cfg!(test) && !hwnd.is_invalid() && !hwnd.0.is_null() {
        unsafe {
            let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mi = MONITORINFOEXW::default();
            mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut MONITORINFO).as_bool() {
                let r = mi.monitorInfo.rcWork;
                let end = mi
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(mi.szDevice.len());
                let dev = String::from_utf16_lossy(&mi.szDevice[..end]);
                return (
                    PixelRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top),
                    dev,
                );
            }
        }
    }
    let r = query_primary_work_area();
    (
        PixelRect::new(r.left, r.top, r.width(), r.height()),
        String::new(),
    )
}

/// 根据源图尺寸、视图模式、已保存尺寸与定位策略计算首次打开时的自适应窗口矩形。
pub fn compute_adaptive_initial_rect(
    win: &OcrResultWindow,
    work_area: PixelRect,
    anchor_rect: Option<PixelRect>,
) -> PixelRect {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let margin = (24.0 * s).round() as i32;
    let (img_w, img_h) = win
        .image
        .as_ref()
        .map(|im| (im.width as f32, im.height as f32))
        .unwrap_or((800.0, 520.0));

    let (base_w_dip, base_h_dip) = match win.view_mode {
        OcrViewMode::Split => {
            let aspect = (img_w / img_h.max(1.0)).clamp(0.55, 2.4);
            let w = (880.0 + (aspect - 1.0).max(0.0) * 180.0).clamp(860.0, 1180.0);
            let h = (580.0 + (1.4 - aspect).max(0.0) * 140.0).clamp(560.0, 760.0);
            (w, h)
        }
        OcrViewMode::InPlace => {
            let max_w = ((work_area.width as f32) / s * 0.78).clamp(540.0, 1160.0);
            let max_h = ((work_area.height as f32) / s * 0.78).clamp(400.0, 780.0);
            let target_w = (img_w / s + 64.0).clamp(560.0, max_w);
            let target_h = (img_h / s + 136.0).clamp(420.0, max_h);
            (target_w, target_h)
        }
        OcrViewMode::Text => (640.0, 520.0),
    };
    let adaptive_w = (base_w_dip * s).round() as i32;
    let adaptive_h = (base_h_dip * s).round() as i32;

    let mut remember_size = true;
    let mut saved_w_dip = 0;
    let mut saved_h_dip = 0;
    let mut placement_mode = OcrResultPlacementMode::Remember;
    let mut saved_pos_valid = false;
    let mut saved_pos_x_ratio = 0.5;
    let mut saved_pos_y_ratio = 0.5;

    if !cfg!(test) {
        let cfg = load_sandbox_config();
        if let Some(ocr) = cfg.get("ocr") {
            remember_size = ocr
                .get("rememberResultWindowSize")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            saved_w_dip = ocr
                .get("resultWindowWidthDip")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            saved_h_dip = ocr
                .get("resultWindowHeightDip")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            if let Some(pm) = ocr
                .get("resultWindowPlacementMode")
                .and_then(Value::as_str)
            {
                placement_mode = OcrResultPlacementMode::parse(pm);
            }
            saved_pos_valid = ocr
                .get("resultWindowPosValid")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            saved_pos_x_ratio = ocr
                .get("resultWindowPosXRatio")
                .and_then(Value::as_f64)
                .unwrap_or(0.5);
            saved_pos_y_ratio = ocr
                .get("resultWindowPosYRatio")
                .and_then(Value::as_f64)
                .unwrap_or(0.5);
        }
    }

    // 优先合并当前进程内已记录的拖拽几何
    if let Ok(cache) = session_cache().lock() {
        if cache.has_size {
            saved_w_dip = cache.width_dip;
            saved_h_dip = cache.height_dip;
        }
        if cache.has_pos {
            saved_pos_valid = true;
            saved_pos_x_ratio = cache.pos_x_ratio;
            saved_pos_y_ratio = cache.pos_y_ratio;
        }
    }

    OcrResultGeometryPolicy::resolve_initial_window_rect(&InitialWindowRectInput {
        work_area,
        scale: s,
        margin_px: margin,
        anchor_rect,
        remember_size,
        saved_width_dip: saved_w_dip,
        saved_height_dip: saved_h_dip,
        adaptive_width_px: adaptive_w,
        adaptive_height_px: adaptive_h,
        dock_beside_anchor: false,
        placement_mode,
        saved_pos_valid,
        saved_pos_x_ratio,
        saved_pos_y_ratio,
    })
}

/// 切 Tab 原地锁位：仅当切入 `Split` 且当前窗宽 `< 680 DIP` 时温和微扩，绝不跳屏。
pub fn apply_tab_switch_geometry(win: &mut OcrResultWindow, target_mode: OcrViewMode) {
    if win.maximized {
        return;
    }
    let hwnd = HWND(win.hwnd_raw as *mut c_void);
    let (work, _) = query_monitor_work_and_device(hwnd);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let margin = (12.0 * s).round() as i32;
    let next_rect = OcrResultGeometryPolicy::resolve_tab_switch_rect(
        win.window_rect,
        work,
        s,
        margin,
        target_mode == OcrViewMode::Split,
    );
    if next_rect != win.window_rect {
        win.window_rect = next_rect;
        win.restore_rect = next_rect;
        if !cfg!(test) && !hwnd.is_invalid() && !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)).as_bool() } {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    next_rect.x,
                    next_rect.y,
                    next_rect.width.max(MIN_WINDOW_W_DIP),
                    next_rect.height.max(MIN_WINDOW_H_DIP),
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            let radius = (10.0 * s).round() as i32;
            let _ = apply_overlay_rounded_corners(hwnd, next_rect.width, next_rect.height, radius);
        }
    }
}

/// 计算并持久化用户拖移/缩放后的几何增量（DIP 尺寸 + 工作区 `[0,1]` 比例 + 显示器设备名）。
pub fn persist_window_geometry_delta(win: &OcrResultWindow, prev_rect: PixelRect) {
    if win.maximized || win.window_rect.is_empty() {
        return;
    }
    let hwnd = HWND(win.hwnd_raw as *mut c_void);
    let (work, monitor_dev) = query_monitor_work_and_device(hwnd);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let margin = (24.0 * s).round() as i32;

    let mut delta = OcrGeometryDelta::default();
    if let Some((w_dip, h_dip)) = OcrResultGeometryPolicy::compute_user_resized_dip_size(
        prev_rect.width,
        prev_rect.height,
        win.window_rect.width,
        win.window_rect.height,
        s,
    ) {
        delta.has_size = true;
        delta.width_dip = w_dip;
        delta.height_dip = h_dip;
    }
    if let Some((rx, ry)) = OcrResultGeometryPolicy::compute_user_moved_position_ratio(
        prev_rect.x,
        prev_rect.y,
        win.window_rect,
        work,
        margin,
    ) {
        delta.has_position = true;
        delta.pos_x_ratio = rx;
        delta.pos_y_ratio = ry;
        delta.monitor_device = monitor_dev.clone();
    }

    // 即便未检测到相对增量，也刷新会话内存缓存确保同会话二次弹出记住用户当前布局
    let cur_w_dip = ((win.window_rect.width as f32) / s).round() as i32;
    let cur_h_dip = ((win.window_rect.height as f32) / s).round() as i32;
    let (clamped_w, clamped_h) = OcrResultGeometryPolicy::clamp_saved_dip_size(cur_w_dip, cur_h_dip);
    if let Ok(mut cache) = session_cache().lock() {
        if delta.has_size || !cache.has_size {
            cache.has_size = true;
            cache.width_dip = if delta.has_size { delta.width_dip } else { clamped_w };
            cache.height_dip = if delta.has_size { delta.height_dip } else { clamped_h };
        }
        if delta.has_position {
            cache.has_pos = true;
            cache.pos_x_ratio = delta.pos_x_ratio;
            cache.pos_y_ratio = delta.pos_y_ratio;
            cache.monitor_device = delta.monitor_device.clone();
        }
    }

    if delta.is_empty() || cfg!(test) || !OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let payload = json!({
        "hasSize": delta.has_size,
        "widthDip": delta.width_dip,
        "heightDip": delta.height_dip,
        "hasPosition": delta.has_position,
        "posXRatio": delta.pos_x_ratio,
        "posYRatio": delta.pos_y_ratio,
        "monitorDevice": delta.monitor_device,
        "x": win.window_rect.x,
        "y": win.window_rect.y,
        "width": win.window_rect.width,
        "height": win.window_rect.height,
    });
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-geom".to_string())
        .spawn(move || {
            let _ = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "ocr.saveResultWindowGeometry",
                payload,
                1500,
            );
        });
}
