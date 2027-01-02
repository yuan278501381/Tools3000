//! 历史剪贴板热键 Toggle 窗口探测（Z-Order 遮挡/最小化/虚拟桌面）与悬浮预览桥接。

use std::ffi::c_void;
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};
use t3k_clipboard::{
    ClipboardToggleAction, ClipboardToggleState, decide_clipboard_toggle_action,
};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_HWNDNEXT, GW_HWNDPREV, GWL_EXSTYLE, GetForegroundWindow, GetTopWindow,
    GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsChild, IsIconic, IsWindow, IsWindowVisible, WS_EX_NOACTIVATE, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, HRESULT, PCWSTR};

use super::super::managed_registry::ResidentRole;
use super::super::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};
use super::super::settings_compat_rpc::enumerate_system_monitors;

const DWMWA_CLOAKED_ATTR: u32 = 14;
const MAX_ZORDER_SCAN_STEPS: usize = 256;

struct FindClipboardHwndCtx {
    target_pid: u32,
    title_utf16: Vec<u16>,
    hwnd: Option<HWND>,
    rect: Option<(i32, i32, i32, i32)>,
}

unsafe extern "system" fn find_clipboard_hwnd_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut FindClipboardHwndCtx) };
    if ctx.hwnd.is_some() {
        return BOOL(0);
    }
    if ctx.target_pid != 0 {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != ctx.target_pid {
            return BOOL(1);
        }
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len > 0 && buf[..len as usize] == ctx.title_utf16[..] {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
            ctx.rect = Some((rc.left, rc.top, rc.right, rc.bottom));
        }
        ctx.hwnd = Some(hwnd);
        return BOOL(0);
    }
    BOOL(1)
}

pub(crate) fn find_clipboard_window_hwnd(gpui_pid: Option<u32>) -> Option<HWND> {
    let pid = gpui_pid?;
    let mut ctx = FindClipboardHwndCtx {
        target_pid: pid,
        title_utf16: "Tools3000_ClipboardUi".encode_utf16().collect(),
        hwnd: None,
        rect: None,
    };
    let ptr = (&mut ctx as *mut FindClipboardHwndCtx) as isize;
    let _ = unsafe { EnumWindows(Some(find_clipboard_hwnd_proc), LPARAM(ptr)) };
    ctx.hwnd
}

pub(crate) fn query_clipboard_window_rect(gpui_pid: Option<u32>) -> Option<(i32, i32, i32, i32)> {
    let hwnd = find_clipboard_window_hwnd(gpui_pid)?;
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }
    let mut rc = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut rc) }.ok()?;
    Some((rc.left, rc.top, rc.right, rc.bottom))
}

fn is_window_cloaked_dyn(hwnd: HWND) -> bool {
    type DwmGetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
    static DWM_GET_ATTR: OnceLock<Option<DwmGetWindowAttributeFn>> = OnceLock::new();

    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let Some(f) = *DWM_GET_ATTR.get_or_init(|| {
        let dwm_name: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            LoadLibraryExW(
                PCWSTR(dwm_name.as_ptr()),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        }
        .ok()?;
        let proc = unsafe { GetProcAddress(hmod, windows::core::s!("DwmGetWindowAttribute")) }?;
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, DwmGetWindowAttributeFn>(
                proc,
            )
        })
    }) else {
        return false;
    };
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        f(
            hwnd,
            DWMWA_CLOAKED_ATTR,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr.is_ok() && cloaked != 0
}

fn is_hwnd_on_current_virtual_desktop(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return true;
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let owned = hr == S_OK || hr == S_FALSE;
    let usable = owned || hr == RPC_E_CHANGED_MODE;
    if !usable {
        return true;
    }
    let on_current = unsafe {
        CoCreateInstance::<_, IVirtualDesktopManager>(&VirtualDesktopManager, None, CLSCTX_INPROC_SERVER)
            .ok()
            .and_then(|vdm| vdm.IsWindowOnCurrentVirtualDesktop(hwnd).ok())
            .map(|b| b.as_bool())
            .unwrap_or(true)
    };
    if owned {
        unsafe {
            CoUninitialize();
        }
    }
    on_current
}

/// 判断给定两个屏幕矩形是否存在实质重叠（严格相交：宽高均 > 0，仅边缘接壤返回 `false`）。
#[inline]
pub(crate) const fn rects_substantially_overlap(
    a: (i32, i32, i32, i32),
    b: (i32, i32, i32, i32),
) -> bool {
    let il = if a.0 > b.0 { a.0 } else { b.0 };
    let it = if a.1 > b.1 { a.1 } else { b.1 };
    let ir = if a.2 < b.2 { a.2 } else { b.2 };
    let ib = if a.3 < b.3 { a.3 } else { b.3 };
    ir > il && ib > it
}

#[inline]
pub(crate) const fn should_treat_foreground_topmost_as_occluder(
    fg_is_self_or_child: bool,
    fg_visible_uncloaked: bool,
    fg_is_topmost: bool,
    rects_overlap: bool,
) -> bool {
    !fg_is_self_or_child && fg_visible_uncloaked && fg_is_topmost && rects_overlap
}

fn is_candidate_occluding_window(candidate: HWND, self_hwnd: HWND, self_rect: (i32, i32, i32, i32)) -> bool {
    if candidate.0.is_null()
        || candidate == self_hwnd
        || unsafe { IsChild(self_hwnd, candidate).as_bool() }
    {
        return false;
    }
    if !unsafe { IsWindowVisible(candidate).as_bool() && !IsIconic(candidate).as_bool() } {
        return false;
    }
    if is_window_cloaked_dyn(candidate) {
        return false;
    }
    let ex = unsafe { GetWindowLongPtrW(candidate, GWL_EXSTYLE) } as u32;
    if (ex & WS_EX_TRANSPARENT.0) != 0 {
        return false;
    }
    let mut rc_prev = RECT::default();
    if unsafe { GetWindowRect(candidate, &mut rc_prev) }.is_err() {
        return false;
    }
    if (rc_prev.right - rc_prev.left) <= 4 || (rc_prev.bottom - rc_prev.top) <= 4 {
        return false;
    }
    rects_substantially_overlap(
        self_rect,
        (rc_prev.left, rc_prev.top, rc_prev.right, rc_prev.bottom),
    )
}

/// 沿 Z-Order 检测 `hwnd` 是否未被上方非穿透可见窗口（或重叠加压的前台 TopMost 窗）遮挡。
pub(super) fn is_hwnd_unoccluded_top_z_order(hwnd: HWND) -> bool {
    let mut rc_self = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc_self) }.is_err() {
        return false;
    }
    let self_tuple = (rc_self.left, rc_self.top, rc_self.right, rc_self.bottom);

    // 1. 前台 TopMost 重叠快路径兜底：当存在另一独立 WS_EX_TOPMOST 前台窗与剪贴板重叠时必判为被遮挡
    let fg = unsafe { GetForegroundWindow() };
    if !fg.0.is_null() {
        let fg_is_self_or_child = fg == hwnd || unsafe { IsChild(hwnd, fg).as_bool() };
        let fg_visible_uncloaked = unsafe {
            IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool()
        } && !is_window_cloaked_dyn(fg);
        let fg_ex = unsafe { GetWindowLongPtrW(fg, GWL_EXSTYLE) } as u32;
        let fg_is_topmost = (fg_ex & WS_EX_TOPMOST.0) != 0;
        let mut fg_rc = RECT::default();
        let fg_overlap = unsafe { GetWindowRect(fg, &mut fg_rc) }.is_ok()
            && rects_substantially_overlap(
                self_tuple,
                (fg_rc.left, fg_rc.top, fg_rc.right, fg_rc.bottom),
            );
        if should_treat_foreground_topmost_as_occluder(
            fg_is_self_or_child,
            fg_visible_uncloaked,
            fg_is_topmost,
            fg_overlap,
        ) {
            return false;
        }
    }

    // 2. 自顶向下扫描桌面 Z-Order 链直至遇到 hwnd（抗单侧 GW_HWNDPREV 断链）
    let mut saw_self = false;
    let mut top_cur = unsafe { GetTopWindow(None) }.ok();
    for _ in 0..(MAX_ZORDER_SCAN_STEPS * 2) {
        let Some(win) = top_cur else {
            break;
        };
        if win == hwnd {
            saw_self = true;
            break;
        }
        if is_candidate_occluding_window(win, hwnd, self_tuple) {
            return false;
        }
        top_cur = unsafe { GetWindow(win, GW_HWNDNEXT) }.ok();
    }
    if saw_self {
        return true;
    }

    // 3. 回退 GW_HWNDPREV 反向链检查
    let mut cur = unsafe { GetWindow(hwnd, GW_HWNDPREV) }.ok();
    for _ in 0..MAX_ZORDER_SCAN_STEPS {
        let Some(prev) = cur else {
            break;
        };
        if is_candidate_occluding_window(prev, hwnd, self_tuple) {
            return false;
        }
        cur = unsafe { GetWindow(prev, GW_HWNDPREV) }.ok();
    }
    true
}

/// 采集剪贴板窗口实时状态快照，供纯函数 `decide_clipboard_toggle_action` 裁决显隐。
pub(super) fn query_clipboard_toggle_state(
    gpui_pid: Option<u32>,
    pending_reveal: bool,
) -> ClipboardToggleState {
    let Some(hwnd) = find_clipboard_window_hwnd(gpui_pid) else {
        return ClipboardToggleState {
            visible: false,
            pending_reveal,
            on_current_virtual_desktop: true,
            ..Default::default()
        };
    };
    let is_valid = unsafe { IsWindow(Some(hwnd)).as_bool() };
    let is_visible = is_valid && unsafe { IsWindowVisible(hwnd).as_bool() };
    if !is_visible {
        return ClipboardToggleState {
            visible: false,
            pending_reveal,
            on_current_virtual_desktop: true,
            ..Default::default()
        };
    }
    let minimized = unsafe { IsIconic(hwnd).as_bool() };
    let on_current_virtual_desktop = is_hwnd_on_current_virtual_desktop(hwnd);
    let fg = unsafe { GetForegroundWindow() };
    let foreground_active =
        !fg.0.is_null() && (fg == hwnd || unsafe { IsChild(hwnd, fg).as_bool() });
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    let focus_preserving = (ex_style & WS_EX_NOACTIVATE.0) != 0;
    let top_z_order_or_unoccluded = !minimized && is_hwnd_unoccluded_top_z_order(hwnd);

    ClipboardToggleState {
        visible: true,
        minimized,
        pending_reveal,
        on_current_virtual_desktop,
        foreground_active,
        top_z_order_or_unoccluded,
        focus_preserving,
    }
}

/// 统一处理 `"Toggle Clipboard"` 热键：仅真正可见、未最小化、当前桌面且未被遮挡/在前台时隐藏；否则抬升前置。
pub(super) fn handle_clipboard_hotkey_toggle(coord: &Arc<P1RuntimeCoordinator>) {
    let gpui_pid = coord.registry().resident_pid(ResidentRole::GpuiHost);
    let pending_reveal = crate::clipboard_ui_bridge::is_clipboard_pending_reveal();
    let state = query_clipboard_toggle_state(gpui_pid, pending_reveal);
    match decide_clipboard_toggle_action(state) {
        ClipboardToggleAction::Hide => {
            crate::clipboard_ui_bridge::hide_clipboard_window_and_mark(coord, "hotkey");
        }
        ClipboardToggleAction::RaiseAndShow => {
            let preserve_focus = !coord
                .clipboard_mgr()
                .get_settings()
                .auto_focus_search_on_show;
            if !preserve_focus {
                let _ = coord
                    .registry()
                    .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
            }
            crate::clipboard_ui_bridge::show_clipboard_window_with_sync(
                coord,
                "hotkey",
                preserve_focus,
            );
        }
    }
}

fn resolve_hover_work_area_and_scale(popup_rect: (i32, i32, i32, i32)) -> ((i32, i32, i32, i32), f64) {
    let cx = popup_rect.0.saturating_add(popup_rect.2) / 2;
    let cy = popup_rect.1.saturating_add(popup_rect.3) / 2;
    let monitors = enumerate_system_monitors();
    let picked = monitors
        .iter()
        .find(|m| {
            let Some(rc) = m.get("rect") else {
                return false;
            };
            let x = rc.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
            let y = rc.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
            let w = rc.get("w").and_then(Value::as_i64).unwrap_or(0) as i32;
            let h = rc.get("h").and_then(Value::as_i64).unwrap_or(0) as i32;
            cx >= x && cx < x + w && cy >= y && cy < y + h
        })
        .or_else(|| {
            monitors
                .iter()
                .find(|m| m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false))
        })
        .or_else(|| monitors.first());
    if let Some(m) = picked {
        let scale = m
            .get("scale")
            .and_then(Value::as_f64)
            .unwrap_or(1.0)
            .clamp(0.75, 4.0);
        if let Some(wa) = m.get("workArea") {
            let x = wa.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
            let y = wa.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
            let w = wa.get("w").and_then(Value::as_i64).unwrap_or(1920) as i32;
            let h = wa.get("h").and_then(Value::as_i64).unwrap_or(1040) as i32;
            return ((x, y, x + w.max(1), y + h.max(1)), scale);
        }
    }
    ((0, 0, 1920, 1040), 1.0)
}

pub(super) fn build_clipboard_hover_forward_payload(
    item_json: Value,
    popup_rect: (i32, i32, i32, i32),
    anchor_y_dip: f64,
    anchor_y_px_override: Option<i32>,
    work_area: (i32, i32, i32, i32),
    dpi_scale: f64,
) -> Value {
    let anchor_y_px = anchor_y_px_override
        .unwrap_or_else(|| popup_rect.1 + (anchor_y_dip * dpi_scale).round() as i32);
    json!({
        "item": item_json,
        "popupRect": {
            "left": popup_rect.0,
            "top": popup_rect.1,
            "right": popup_rect.2,
            "bottom": popup_rect.3,
        },
        "anchorYDip": anchor_y_dip,
        "anchorYPx": anchor_y_px,
        "workArea": {
            "left": work_area.0,
            "top": work_area.1,
            "right": work_area.2,
            "bottom": work_area.3,
        },
        "dpiScale": dpi_scale,
    })
}

pub(crate) fn hydrate_clipboard_hover_item_paths(
    mut item_json: Value,
    blobs_dir: &std::path::Path,
) -> Value {
    if let Some(obj) = item_json.as_object_mut()
        && obj
            .get("imagePath")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        && let Some(rel) = obj
            .get("imageFile")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        let p = std::path::Path::new(rel);
        let resolved = if p.is_absolute() {
            p.to_path_buf()
        } else {
            crate::clipboard_win32::resolve_blob_path(blobs_dir, rel)
        };
        obj.insert("imagePath".to_string(), json!(resolved.to_string_lossy()));
    }
    item_json
}

/// 为剪贴板悬停预览转发载荷附加宿主窗口句柄 (`hostHwnd`/`anchorHwnd`/`popupHwnd`)，激活 `#567` 遮挡看门狗。
pub(crate) fn attach_hover_host_hwnd(forward: &mut Value, host_hwnd: usize) {
    if host_hwnd != 0
        && let Some(obj) = forward.as_object_mut()
    {
        obj.insert("hostHwnd".to_string(), json!(host_hwnd as u64));
        obj.insert("anchorHwnd".to_string(), json!(host_hwnd as u64));
        obj.insert("popupHwnd".to_string(), json!(host_hwnd as u64));
    }
}

pub(super) fn handle_clipboard_hover_preview_show(
    coord: &Arc<P1RuntimeCoordinator>,
    payload: &Value,
) {
    if !crate::clipboard_ui_bridge::is_clipboard_ready_for_hover_preview() {
        return;
    }
    let Some(item_id) = payload
        .get("id")
        .and_then(|v| v.as_u64().or_else(|| v.as_i64().filter(|&n| n >= 0).map(|n| n as u64)))
    else {
        return;
    };
    let Some(raw_item_json) = coord.clipboard_mgr().get_item_json(item_id) else {
        return;
    };
    let is_image_item = raw_item_json
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| k.eq_ignore_ascii_case("image"));
    crate::clipboard_ui_bridge::set_active_hover_preview_image_id(if is_image_item {
        item_id
    } else {
        0
    });
    let item_json =
        hydrate_clipboard_hover_item_paths(raw_item_json, &coord.clipboard_mgr().blobs_dir());
    let gpui_pid = coord.registry().resident_pid(ResidentRole::GpuiHost);
    let host_hwnd = find_clipboard_window_hwnd(gpui_pid).map_or(0usize, |h| h.0 as usize);
    let popup_rect = query_clipboard_window_rect(gpui_pid).unwrap_or((120, 120, 540, 680));
    let (work_area, scale) = resolve_hover_work_area_and_scale(popup_rect);
    let anchor_y_dip = payload
        .get("anchorYDip")
        .and_then(Value::as_f64)
        .unwrap_or(96.0);
    let anchor_y_px_override = payload
        .get("anchorYPx")
        .and_then(Value::as_i64)
        .map(|v| v as i32);
    let mut forward = build_clipboard_hover_forward_payload(
        item_json,
        popup_rect,
        anchor_y_dip,
        anchor_y_px_override,
        work_area,
        scale,
    );
    attach_hover_host_hwnd(&mut forward, host_hwnd);
    let _ = coord.registry().ensure_resident(
        ResidentRole::OverlayHost,
        Some(Arc::clone(coord.bridge())),
        None,
        true,
        monotonic_ms(),
    );
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("clipboard", "hoverPreviewShow", forward),
        OutboundPriority::ControlHigh,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_substantially_overlap_detects_occlusion_and_ignores_tiny_touches() {
        let clip = (100, 100, 520, 660);
        // 完全不重叠
        assert!(!rects_substantially_overlap(clip, (600, 100, 900, 500)));
        // 仅接壤（交集宽=0）
        assert!(!rects_substantially_overlap(clip, (520, 100, 900, 500)));
        // 2px 边缘重叠也应准确识别为遮挡
        assert!(rects_substantially_overlap(clip, (518, 100, 900, 500)));
        // 实质重叠（例如另一置顶设置窗压住剪贴板）
        assert!(rects_substantially_overlap(clip, (300, 200, 1100, 800)));

        // 前台独立 WS_EX_TOPMOST 重叠窗必判定为遮挡
        assert!(should_treat_foreground_topmost_as_occluder(
            false, true, true, true
        ));
        assert!(!should_treat_foreground_topmost_as_occluder(
            true, true, true, true
        ));
        assert!(!should_treat_foreground_topmost_as_occluder(
            false, true, false, true
        ));
    }

    #[test]
    fn hydrate_clipboard_hover_item_paths_resolves_sharded_blob_path() {
        let root = std::env::temp_dir().join(format!(
            "t3k_hover_sharded_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        let rel = "5738991eca9854d135bc7e5c847d3117.png";
        let sharded = t3k_clipboard::resolve_blob_write_path(&root, rel).unwrap();
        std::fs::create_dir_all(sharded.parent().unwrap()).unwrap();
        std::fs::write(&sharded, b"\x89PNG\r\n\x1a\nTEST").unwrap();

        let hydrated = hydrate_clipboard_hover_item_paths(
            json!({ "id": 1352, "kind": "image", "imageFile": rel }),
            &root,
        );
        assert_eq!(
            hydrated.get("imagePath").and_then(Value::as_str),
            Some(sharded.to_string_lossy().as_ref())
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
