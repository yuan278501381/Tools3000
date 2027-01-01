//! P1 运行期下行/上行事件分派、33+动态热键动作路由、Worker 委托与触发角评估 (`runtime_inbound.rs`)。
//!
//! 从 `runtime_wiring.rs` 高内聚拆分，保持单文件 `<= 1800` 行，完整承载：
//! 1. P3 `Tools3000_Overlay.exe` 全量上行事件 (`capture.closed`, `capture.toggleWatermark`,
//!    `pin.upsertBgraFrame`, `pin.closed`, `recording.startConfirm`, `window.picked`,
//!    `pasteQueue.buttonClick`, `overlay.delegateWorker` 等)；
//! 2. 33 个全局具名热键 + PasteQueue 3 热键 + `"Toggle Spotlight"` + `"Toggle Clipboard"` +
//!    动态 `"Workflow: <id>"` 热键实时分发；
//! 3. `HotCornerState` 8 热区悬停微光提示与点击/滚轮零穿透拦截。

use std::collections::BTreeSet;
use std::ffi::c_void;
use std::ptr::{NonNull, null_mut};
use std::sync::{Arc, RwLock};
use std::thread;

use serde_json::{Value, json};
use t3k_clipboard::ScopedClipboardSession;
use t3k_extension_sdk::RpcRequest;
use t3k_gesture::{
    HotCornerConfig, HotZone, HotZoneGeometryParams, HotZoneTrigger, MonitorRectInfo, ScreenRect,
    TrackPoint,
};
use t3k_hooks::constants::{HOTKEY_PREFIX_WORKFLOW, TAG_INTERNAL_KB};
use t3k_hooks::{
    HookHotkeyCallback, HotkeyDef, MouseHookEvent, OsHotkeyBackend, input_context_bits,
};
use t3k_ipc::{
    DEFAULT_INPUT_STREAM_CAPACITY, HostEnvelope, InputStreamRingView, OutboundPriority,
    SharedMemoryMapping, input_stream_shm_name, input_stream_shm_total_bytes,
};
use t3k_logging::{flush_global_logger, t3k_info, t3k_warn};
use t3k_search::SearchLifecycleTrigger;
use windows::Win32::Foundation::HINSTANCE;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, IDI_APPLICATION, IMAGE_ICON, LR_DEFAULTCOLOR, LR_SHARED, LoadIconW,
    LoadImageW, SM_CXSMICON, SM_CYSMICON, WM_LBUTTONDOWN, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
};
use windows::core::PCWSTR;

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn GetClipboardSequenceNumber() -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalSize(hMem: *mut c_void) -> usize;
}

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn DragQueryFileW(hDrop: *mut c_void, iFile: u32, lpszFile: *mut u16, cch: u32) -> u32;
}

pub(crate) struct InputStreamRingHost {
    _mapping: SharedMemoryMapping,
    pub(crate) view: Box<InputStreamRingView>,
}

impl InputStreamRingHost {
    pub(crate) fn create(ns_prefix: &str, pid: u32) -> Result<Self, String> {
        let name = input_stream_shm_name(ns_prefix, pid, 1);
        let total = input_stream_shm_total_bytes(DEFAULT_INPUT_STREAM_CAPACITY);
        let mut mapping = SharedMemoryMapping::create_named_rw_exclusive(&name, total)?;
        let ptr = mapping
            .as_mut_ptr()
            .and_then(NonNull::new)
            .ok_or_else(|| "input stream SHM mapping pointer is null".to_string())?;
        let view = unsafe {
            InputStreamRingView::init_in_buffer(ptr, DEFAULT_INPUT_STREAM_CAPACITY as u32)
        }?;
        Ok(Self {
            _mapping: mapping,
            view: Box::new(view),
        })
    }

    pub(crate) unsafe fn sink_callback(
        ctx: *const c_void,
        event_kind: u32,
        vk_or_button: u32,
        x: i32,
        y: i32,
        delta: i32,
        timestamp_ms: u32,
    ) {
        if ctx.is_null() {
            return;
        }
        let view = unsafe { &*(ctx as *const InputStreamRingView) };
        let _ = view.try_push(t3k_ipc::InputStreamSlot {
            seq: timestamp_ms as u64,
            event_kind,
            vk_or_button,
            x,
            y,
            delta,
            timestamp_ms,
        });
    }
}

struct NoopOsHotkeyBackend;

impl OsHotkeyBackend for NoopOsHotkeyBackend {
    fn register_os_hotkey(&self, _id: i32, _def: &HotkeyDef) -> bool {
        true
    }
    fn unregister_os_hotkey(&self, _id: i32) {}
    fn probe_external_occupied(&self, _def: &HotkeyDef) -> bool {
        false
    }
    fn register_hook_hotkey(
        &self,
        _id: i32,
        _def: HotkeyDef,
        _name: &str,
        _callback: HookHotkeyCallback,
        _high_priority: bool,
        _allow_during_fullscreen: bool,
    ) {
    }
    fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}
    fn unregister_hook_hotkey(&self, _id: i32) {}
    fn set_hook_paused(&self, _paused: bool) {}
    fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
    fn set_hook_remote_suspended(&self, _suspended: bool) {}
}

/// 可热切换 OS 后端代理：先用离线无操作后端支撑冷启/RPC 装配，进入消息泵创建窗口后零脑裂切至 `Win32HotkeyBackend`。
pub struct SwitchableOsHotkeyBackend {
    inner: RwLock<Arc<dyn OsHotkeyBackend>>,
}

impl Default for SwitchableOsHotkeyBackend {
    fn default() -> Self {
        Self::with_deferred()
    }
}

impl SwitchableOsHotkeyBackend {
    pub fn with_deferred() -> Self {
        Self {
            inner: RwLock::new(Arc::new(NoopOsHotkeyBackend)),
        }
    }

    pub fn swap_backend(&self, backend: Arc<dyn OsHotkeyBackend>) {
        *self.inner.write().unwrap_or_else(|p| p.into_inner()) = backend;
    }

    fn current(&self) -> Arc<dyn OsHotkeyBackend> {
        Arc::clone(&*self.inner.read().unwrap_or_else(|p| p.into_inner()))
    }
}

impl OsHotkeyBackend for SwitchableOsHotkeyBackend {
    fn register_os_hotkey(&self, id: i32, def: &HotkeyDef) -> bool {
        self.current().register_os_hotkey(id, def)
    }
    fn unregister_os_hotkey(&self, id: i32) {
        self.current().unregister_os_hotkey(id);
    }
    fn last_os_error(&self) -> u32 {
        self.current().last_os_error()
    }
    fn probe_external_occupied(&self, def: &HotkeyDef) -> bool {
        self.current().probe_external_occupied(def)
    }
    fn register_hook_hotkey(
        &self,
        id: i32,
        def: HotkeyDef,
        name: &str,
        callback: HookHotkeyCallback,
        high_priority: bool,
        allow_during_fullscreen: bool,
    ) {
        self.current().register_hook_hotkey(
            id,
            def,
            name,
            callback,
            high_priority,
            allow_during_fullscreen,
        );
    }
    fn set_hook_allow_during_fullscreen(&self, id: i32, allow: bool) {
        self.current().set_hook_allow_during_fullscreen(id, allow);
    }
    fn unregister_hook_hotkey(&self, id: i32) {
        self.current().unregister_hook_hotkey(id);
    }
    fn set_hook_paused(&self, paused: bool) {
        self.current().set_hook_paused(paused);
    }
    fn set_hook_fullscreen_suspended(&self, suspended: bool) {
        self.current().set_hook_fullscreen_suspended(suspended);
    }
    fn set_hook_remote_suspended(&self, suspended: bool) {
        self.current().set_hook_remote_suspended(suspended);
    }
}

pub(crate) fn resolve_high_dpi_tray_icon_handle_for_theme(theme_pref: &str, hwnd: usize) -> usize {
    #[cfg(windows)]
    {
        let h = t3k_tray::load_theme_tray_icon_win32(theme_pref, hwnd);
        if h != 0 {
            return h;
        }
    }
    #[cfg(not(windows))]
    let _ = (theme_pref, hwnd);
    resolve_high_dpi_tray_icon_handle()
}

pub(crate) fn resolve_high_dpi_tray_icon_handle() -> usize {
    unsafe {
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        if let Ok(hmod) = GetModuleHandleW(PCWSTR::null()) {
            let hinst = HINSTANCE(hmod.0);
            #[allow(clippy::manual_dangling_ptr)]
            let res_id_1 = PCWSTR(1usize as *const u16);
            if let Ok(h) = LoadImageW(
                Some(hinst),
                res_id_1,
                IMAGE_ICON,
                cx,
                cy,
                LR_DEFAULTCOLOR | LR_SHARED,
            ) && !h.is_invalid()
            {
                return h.0 as usize;
            }
        }
        LoadIconW(None, IDI_APPLICATION)
            .map(|h| h.0 as usize)
            .unwrap_or(0)
    }
}

pub(crate) fn read_clipboard_unicode_text_locked() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        if h.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        if size < 2 {
            return None;
        }
        let ptr = GlobalLock(h) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let max_u16 = size / 2;
        let slice = std::slice::from_raw_parts(ptr, max_u16);
        let len = slice.iter().position(|&c| c == 0).unwrap_or(max_u16);
        let text = String::from_utf16_lossy(&slice[..len]);
        let _ = GlobalUnlock(h);
        if text.is_empty() { None } else { Some(text) }
    }
}

pub(crate) fn read_clipboard_drop_paths_locked() -> Option<Vec<String>> {
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_HDROP);
        if h.is_null() {
            return None;
        }
        let count = DragQueryFileW(h, u32::MAX, null_mut(), 0);
        if count == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(count as usize);
        for idx in 0..count.min(256) {
            let len = DragQueryFileW(h, idx, null_mut(), 0);
            if len == 0 || len > 4096 {
                continue;
            }
            let mut buf = vec![0u16; (len as usize) + 1];
            let written = DragQueryFileW(h, idx, buf.as_mut_ptr(), buf.len() as u32);
            if written > 0 {
                out.push(String::from_utf16_lossy(&buf[..written as usize]));
            }
        }
        if out.is_empty() { None } else { Some(out) }
    }
}

use super::input_exec;
use super::managed_registry::{ResidentRole, WorkerMode};
use super::pin_session_ssot::{AlwaysOnTopRecord, LedgerRect, PinSessionRecord};
use super::rpc_domains::dispatch_p4_worker_job;
use super::runtime_wiring::{P1RuntimeCoordinator, monotonic_epoch_ms, monotonic_ms};
#[allow(unused_imports)]
use super::settings_compat_rpc::enumerate_system_monitors;
#[cfg(test)]
use clipboard_toggle::build_clipboard_hover_forward_payload;

/// 判断 `kind == "rpc"` 的上行信封是否已由 `handle_resident_inbound` 接管并自回 `rpc_resp`，
/// 避免 `DuplexPipeHostSession` 再次落入 `MessageBridge::dispatch_async` 抢发 `UNKNOWN_METHOD`。
pub(crate) fn is_resident_inbound_handled_rpc(env: &HostEnvelope) -> bool {
    if env.kind != "rpc" {
        return false;
    }
    let target = env.target.as_str();
    let method = env.method.as_str();
    method == "overlay.delegateWorker"
        || (target == "host" && method == "overlay.delegateWorker")
        || method == "overlay.cancelStudioExport"
        || (target == "host" && method == "overlay.cancelStudioExport")
        || method == "overlay.translateBatch"
        || (matches!(target, "host" | "overlay" | "translate") && method == "translateBatch")
        || (target == "host" && method == "overlay.translateBatch")
        || method == "translate.replaceInPlace"
        || (target == "translate" && method == "replaceInPlace")
        || method == "translate.getConfig"
        || (target == "translate" && method == "getConfig")
        || method == "translate.zhConvert"
        || (target == "translate" && method == "zhConvert")
        || method == "ocr.recognizeRegion"
        || (target == "ocr" && method == "recognizeRegion")
        || method == "pin.updateMetadata"
        || (target == "pin" && method == "updateMetadata")
        || recording_inbound::is_recording_inbound_handled_rpc(env)
}

/// 处理常驻域 P2/P3 通过双工管道主动推送的 `event` / `cmd` / `rpc`。
pub(crate) fn handle_resident_inbound(
    coord: &Arc<P1RuntimeCoordinator>,
    role: ResidentRole,
    env: &HostEnvelope,
) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    if role == ResidentRole::GpuiHost {
        let action_hint = env
            .payload
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("");
        if method == "clipboard.hoverPreviewShow"
            || (target == "clipboard"
                && (method == "hoverPreviewShow" || action_hint == "hoverPreviewShow"))
        {
            clipboard_toggle::handle_clipboard_hover_preview_show(coord, &env.payload);
            return;
        }
        if method == "clipboard.hoverPreviewHide"
            || (target == "clipboard"
                && (method == "hoverPreviewHide" || action_hint == "hoverPreviewHide"))
        {
            crate::clipboard_ui_bridge::set_active_hover_preview_image_id(0);
            if coord
                .registry()
                .resident_pid(ResidentRole::OverlayHost)
                .is_some()
            {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("clipboard", "hoverPreviewHide", json!({})),
                    OutboundPriority::ControlHigh,
                );
            }
            return;
        }
        crate::clipboard_ui_bridge::handle_gpui_inbound_event(coord, env);
        return;
    }
    if role != ResidentRole::OverlayHost {
        return;
    }
    let now = monotonic_ms();

    if super::overlay_translate_bridge::try_handle_inbound(coord, env) {
        return;
    }
    if super::pin_ledger_bridge::try_handle_inbound(coord, env) {
        return;
    }
    if capture_sync::try_handle_capture_sync_inbound(coord, env) {
        return;
    }
    if input_bridges::try_handle_extra_overlay_inbound(coord, env) {
        return;
    }
    if recording_inbound::try_handle_recording_inbound(coord, env) {
        return;
    }

    if method == "pin.neutralizeAltMenu" || (target == "pin" && method == "neutralizeAltMenu") {
        #[cfg(not(test))]
        t3k_hooks::suppress_alt_menu_activation();
        return;
    }
    if method == "pin.zoomTelemetry" || (target == "pin" && method == "zoomTelemetry") {
        if let Some(line) = env.payload.get("line").and_then(Value::as_str).filter(|s| s.starts_with("[PinZoom] ")) {
            t3k_info!("{line}");
        }
        return;
    }
    if method == "keycast.positionDragged" || (target == "keycast" && method == "positionDragged") {
        crate::keycast_bridge::handle_keycast_position_dragged_from_overlay(coord, &env.payload);
        return;
    }
    if method == "keycast.stateChanged" || (target == "keycast" && method == "stateChanged") {
        if let Some(en) = env.payload.get("enabled").and_then(Value::as_bool) {
            crate::keycast_bridge::handle_keycast_state_changed_from_overlay(coord, en);
        }
        return;
    }

    if method == "overlay.restoreLedgerCompleted"
        || (target == "overlay" && method == "restoreLedgerCompleted")
    {
        let pins = env.payload.get("pins").and_then(Value::as_u64).unwrap_or(0);
        let failed = env.payload.get("failed").and_then(Value::as_u64).unwrap_or(0);
        let aot = env.payload.get("aot").and_then(Value::as_u64).unwrap_or(0);
        let elapsed_us = env.payload.get("elapsedUs").and_then(Value::as_u64).unwrap_or(0);
        t3k_info!(
            "P3 原地重建账本完成: pins={}, failed={}, aot={}, elapsed={}us (zero_disk_decode=true)",
            pins,
            failed,
            aot,
            elapsed_us
        );
        flush_global_logger();
        return;
    }

    if method == "spotlight.stateChanged" || (target == "spotlight" && method == "stateChanged") {
        if let Some(zoom_active) = env.payload.get("cinemaZoomActive").and_then(Value::as_bool) {
            coord
                .arbitrator()
                .set_context_bit(input_context_bits::CINEMA_ZOOM_ACTIVE, zoom_active);
        }
        if env
            .payload
            .get("cinemaZoomEnded")
            .and_then(Value::as_bool)
            == Some(true)
        {
            coord
                .arbitrator()
                .set_context_bit(input_context_bits::CINEMA_ZOOM_ACTIVE, false);
            t3k_info!("[CinemaZoom] Session ended and reset to 1.0x cleanly");
            flush_global_logger();
        }
        return;
    }

    if method == "dialog.openSettings" || (target == "dialog" && method == "openSettings") {
        let _ = coord.registry().ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(coord.bridge())),
            None,
            false,
            now,
        );
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd(
                "settings",
                "show",
                json!({ "page": "dialog_enhancer", "navId": "dialog_enhancer" }),
            ),
            OutboundPriority::ControlHigh,
        );
        return;
    }

    if method == "translate.selectionOrbClicked"
        || (target == "translate" && method == "selectionOrbClicked")
    {
        let pt_x = env.payload.get("x").and_then(Value::as_i64).unwrap_or(480) as i32;
        let pt_y = env.payload.get("y").and_then(Value::as_i64).unwrap_or(320) as i32;
        let coord_bg = Arc::clone(coord);
        let _ = thread::Builder::new().name("t3k-orb-capture".into()).spawn(move || {
            let captured = capture_selection_text_nondestructive(&coord_bg);
            if !captured.trim().is_empty() {
                let _ = coord_bg.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd(
                        "translate",
                        "showQuickPopup",
                        json!({
                            "sourceText": captured,
                            "text": captured,
                            "x": pt_x,
                            "y": pt_y,
                        }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            }
        });
        return;
    }

    if method == "capture.closed" || (target == "capture" && method == "closed") {
        let bits = input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::CAPTURE_FREEZE
            | input_context_bits::TEXT_EDIT;
        coord.arbitrator().set_context_bit(bits, false);
        super::pin_ledger_bridge::sync_capture_modal_suspended_on_host_thread(coord, false);
        t3k_info!("Global hotkeys restored after closing capture overlay");
        return;
    }

    if method == "capture.opened" || (target == "capture" && method == "opened") {
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::CAPTURE_OVERLAY, true);
        super::pin_ledger_bridge::sync_capture_modal_suspended_on_host_thread(coord, true);
        return;
    }

    if method == "capture.toggleWatermark" || (target == "capture" && method == "toggleWatermark") {
        let cur = coord
            .config_store()
            .get_value("/capture/watermarkEnabled")
            .or_else(|| coord.config_store().get_value("/capture/watermark/enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let next = env
            .payload
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(!cur);
        let _ = coord
            .config_store()
            .set_value("/capture/watermarkEnabled", json!(next));
        let _ = coord.config_store().remove("/capture/watermark/enabled");
        coord.flush_persisted_config_now();
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("capture", "watermarkChanged", json!({ "enabled": next })),
            OutboundPriority::Normal,
        );
        t3k_info!("水印开关同步落盘: /capture/watermarkEnabled={next}");
        return;
    }

    if method == "overlay.delegateWorker" || (target == "host" && method == "overlay.delegateWorker")
    {
        handle_overlay_delegate_worker(coord, env);
        return;
    }

    if method == "overlay.cancelStudioExport" || (target == "host" && method == "overlay.cancelStudioExport") {
        let signaled = super::rpc_domains::cancel_active_studio_exports();
        if env.id != 0 {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: env.id,
                    target: env.target.clone(),
                    method: env.method.clone(),
                    payload: json!({ "success": true, "signaledCount": signaled }),
                    trace_id: env.trace_id.clone(),
                },
                OutboundPriority::ControlHigh,
            );
        }
        return;
    }

    if matches!(method, "window.picked" | "window.screenPicked")
        || (target == "window" && matches!(method, "picked" | "screenPicked"))
    {
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::WINDOW_PICKER_MODAL, false);
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("window", "picked", env.payload.clone()),
            OutboundPriority::ControlHigh,
        );
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("window", "screenPicked", env.payload.clone()),
            OutboundPriority::ControlHigh,
        );
        return;
    }

    if matches!(method, "window.pickCancelled" | "window.screenPickCancelled")
        || (target == "window" && matches!(method, "pickCancelled" | "screenPickCancelled"))
    {
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::WINDOW_PICKER_MODAL, false);
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("window", "screenPickCancelled", env.payload.clone()),
            OutboundPriority::ControlHigh,
        );
        return;
    }

    if target == "pasteQueue" && matches!(method, "clear" | "stopAutoFill") {
        if method == "clear" {
            let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
            crate::clipboard_win32_focus::cancel_serial_queue_delivery(true);
            coord.clipboard_mgr().paste_queue().clear();
            let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        } else {
            let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
        }
        return;
    }

    if target == "windowManager"
        && matches!(
            method,
            "editorResult"
                | "workspaceCaptured"
                | "dialogJump"
                | "quickSwitchBounds"
                | "openManager"
                | "runtimeState"
                | "alwaysOnTopResult"
        )
    {
        crate::window_manager_ctrl::handle_overlay_window_manager_event(
            coord,
            method,
            &env.payload,
            now,
        );
        return;
    }

    if method == "pasteQueue.buttonClick" || (target == "pasteQueue" && method == "buttonClick") {
        handle_paste_queue_button_click(coord, &env.payload);
        return;
    }

    if method == "pin.upsertBgraFrame" || (target == "pin" && method == "upsertBgraFrame") {
        let p = &env.payload;
        let pin_id = p.get("pinId").and_then(Value::as_u64).unwrap_or(0);
        let width = p.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        let height = p.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
        if pin_id == 0 || width == 0 || height == 0 {
            return;
        }
        let min_stride = width.saturating_mul(4);
        let stride = p
            .get("stride")
            .and_then(Value::as_u64)
            .map(|v| (v as u32).max(min_stride))
            .unwrap_or(min_stride);

        let pixels_opt = if let Some(b64) = p.get("bgraBase64").and_then(Value::as_str) {
            input_exec::decode_base64_bytes(b64).ok()
        } else if let Some(shm_name) = p.get("stagingShmName").and_then(Value::as_str) {
            input_exec::read_staging_bgra_shm(shm_name, stride, height)
        } else {
            None
        };
        let Some(pixels) = pixels_opt else {
            t3k_warn!("pin.upsertBgraFrame 缺少有效 BGRA 像素数据: pinId={pin_id}");
            return;
        };

        let rect_v = p.get("rect");
        let rect = LedgerRect {
            x: rect_v.and_then(|r| r.get("x")).and_then(Value::as_i64).unwrap_or(0) as i32,
            y: rect_v.and_then(|r| r.get("y")).and_then(Value::as_i64).unwrap_or(0) as i32,
            width: rect_v
                .and_then(|r| r.get("width"))
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(width)) as i32,
            height: rect_v
                .and_then(|r| r.get("height"))
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(height)) as i32,
        };
        let record = PinSessionRecord {
            pin_id,
            rect,
            dpi: p.get("dpi").and_then(Value::as_u64).unwrap_or(96) as u32,
            opacity: p.get("opacity").and_then(Value::as_f64).unwrap_or(1.0) as f32,
            zoom_scale: p.get("zoomScale").and_then(Value::as_f64).unwrap_or(1.0) as f32,
            collapsed: p.get("collapsed").and_then(Value::as_bool).unwrap_or(false),
            locked: p.get("locked").and_then(Value::as_bool).unwrap_or(false),
            click_through: p.get("clickThrough").and_then(Value::as_bool).unwrap_or(false),
            group_id: p
                .get("groupId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            note_text: p
                .get("noteText")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            shm_mapping_name: p
                .get("shmMappingName")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            sidecar_key: p
                .get("sidecarKey")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            width,
            height,
            stride,
            color_profile_crc: p
                .get("colorProfileCrc")
                .and_then(Value::as_u64)
                .unwrap_or(0) as u32,
            clipboard_item_id: p
                .get("clipboardItemId")
                .and_then(Value::as_u64)
                .unwrap_or(0),
            content_hash: p
                .get("contentHash")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            ..Default::default()
        };
        let prev_note_for_pin = coord
            .ledger()
            .snapshot()
            .pins
            .into_iter()
            .find(|r| r.pin_id == pin_id)
            .map(|r| r.note_text);
        let sync_clip_id = record.clipboard_item_id;
        let sync_hash = record.content_hash.clone();
        let sync_note = record.note_text.clone();
        match coord.ledger().upsert_pin_with_bgra(record, &pixels, now) {
            Ok(mapping_name) => {
                if prev_note_for_pin.as_deref().is_some_and(|old| old != sync_note) {
                    crate::pin_ledger_bridge::sync_pin_note_to_clipboard_and_siblings(
                        coord,
                        pin_id,
                        sync_clip_id,
                        &sync_hash,
                        &sync_note,
                    );
                }
                let staging_shm_name = p.get("stagingShmName").and_then(Value::as_str).unwrap_or("");
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::event(
                        "pin",
                        "shmSynced",
                        json!({ "pinId": pin_id, "shmMappingName": mapping_name, "stagingShmName": staging_shm_name }),
                    ),
                    OutboundPriority::Normal,
                );
            }
            Err(err) => t3k_warn!("写入 P1 Pin BGRA SHM 账本失败: pinId={pin_id}, err={err}"),
        }
        return;
    }

    if matches!(method, "pin.close" | "pin.closed")
        || (target == "pin" && matches!(method, "close" | "closed"))
    {
        if let Some(pin_id) = env.payload.get("pinId").and_then(Value::as_u64) {
            let _ = coord.ledger().remove_pin(pin_id, now);
        }
        return;
    }

    if method == "pin.closeAll" || (target == "pin" && method == "closeAll") {
        for p in coord.ledger().snapshot().pins {
            let _ = coord.ledger().remove_pin(p.pin_id, now);
        }
        return;
    }

    if method == "pin.setNote" || (target == "pin" && method == "setNote") {
        if let Some(pin_id) = env.payload.get("pinId").and_then(Value::as_u64)
            && let Some(mut rec) = coord
                .ledger()
                .snapshot()
                .pins
                .into_iter()
                .find(|r| r.pin_id == pin_id)
        {
            let next_note = env
                .payload
                .get("noteText")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let clip_id = rec.clipboard_item_id;
            let content_hash = rec.content_hash.clone();
            rec.note_text = next_note.clone();
            let _ = coord.ledger().update_pin_metadata(rec, now);
            crate::pin_ledger_bridge::sync_pin_note_to_clipboard_and_siblings(
                coord,
                pin_id,
                clip_id,
                &content_hash,
                &next_note,
            );
        }
        return;
    }

    if method == "alwaysOnTop.set" || (target == "alwaysOnTop" && method == "set") {
        let hwnd = env.payload.get("hwnd").and_then(Value::as_u64).unwrap_or(0) as usize;
        if hwnd != 0 {
            let enabled = env
                .payload
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let rec = AlwaysOnTopRecord {
                hwnd,
                opacity: env
                    .payload
                    .get("opacity")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0) as f32,
                title: env
                    .payload
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            coord.ledger().set_always_on_top(rec, enabled, now);
        }
    }
}

fn map_worker_mode_from_delegation(worker_mode: &str, action: &str) -> WorkerMode {
    let wm = worker_mode.trim().to_ascii_lowercase();
    let act = action.trim().to_ascii_lowercase();
    if let Some(parsed) = WorkerMode::parse(&wm) {
        return parsed;
    }
    if act.contains("ole") || act.contains("drag") {
        WorkerMode::OleDrag
    } else if act.contains("appsfolder") || act.contains("apps_folder") || act.contains("apps-folder") {
        WorkerMode::ExtractAppsFolderIcon
    } else if act.contains("menu") || act.contains("properties") {
        WorkerMode::ShellMenu
    } else if act.contains("ocr") || act.contains("barcode") {
        WorkerMode::Ocr
    } else if act.contains("inpaint") {
        WorkerMode::Inpaint
    } else if act.contains("studio") {
        WorkerMode::StudioExport
    } else if act.contains("encode") || act.contains("record") {
        WorkerMode::RecordEncode
    } else if act.contains("probe") || act.contains("video") {
        WorkerMode::MediaProbe
    } else if act.contains("pdf") || act.contains("office") || act.contains("archive") {
        WorkerMode::OfficePdf
    } else {
        WorkerMode::ShellDialog
    }
}

fn handle_overlay_delegate_worker(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) {
    let worker_mode_str = env
        .payload
        .get("workerMode")
        .and_then(Value::as_str)
        .unwrap_or("worker");
    let action_str = env
        .payload
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("");
    let params = env
        .payload
        .get("params")
        .cloned()
        .unwrap_or_else(|| env.payload.clone());

    let mode = map_worker_mode_from_delegation(worker_mode_str, action_str);
    let mut job_payload = if params.is_object() {
        params
    } else {
        json!({ "value": params })
    };
    if !action_str.is_empty()
        && let Some(obj) = job_payload.as_object_mut()
    {
        obj.entry("action".to_string())
            .or_insert_with(|| json!(action_str));
    }

    let reg = Arc::clone(coord.registry());
    let data_dir = coord.data_dir().to_path_buf();
    let rpc_id = env.id;
    let target = env.target.clone();
    let method = env.method.clone();
    let trace_id = env.trace_id.clone();

    if mode == WorkerMode::Ocr {
        ocr_bridge::spawn_overlay_ocr_delegation(
            coord,
            rpc_id,
            target,
            method,
            trace_id,
            job_payload,
        );
        return;
    }

    if mode == WorkerMode::RecordEncode {
        recording_inbound::handle_record_encode_worker_delegation(
            coord,
            reg,
            rpc_id,
            target,
            method,
            trace_id,
            action_str,
            job_payload,
        );
        return;
    }

    let _ = thread::Builder::new().name(format!("t3k-p3-worker-{rpc_id}")).spawn(move || {
        let result = dispatch_p4_worker_job(&reg, &data_dir, mode, job_payload);
        if rpc_id != 0 {
            let _ = reg.send_resident_envelope(ResidentRole::OverlayHost, &HostEnvelope {
                kind: "rpc_resp".to_string(), id: rpc_id, target, method, payload: result, trace_id,
            }, OutboundPriority::ControlHigh);
        }
    });
}

#[cfg(test)]
pub(crate) use crate::audio_bridge::build_record_encode_init_params;

#[cfg(windows)]
pub(crate) fn create_duplex_named_pipe_server(
    pipe_name: &str,
    sddl: &str,
) -> Result<windows::Win32::Foundation::HANDLE, String> {
    use windows::Win32::Foundation::{INVALID_HANDLE_VALUE, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateNamedPipeW(
            lpName: *const u16,
            dwOpenMode: u32,
            dwPipeMode: u32,
            nMaxInstances: u32,
            nOutBufferSize: u32,
            nInBufferSize: u32,
            nDefaultTimeOut: u32,
            lpSecurityAttributes: *const SECURITY_ATTRIBUTES,
        ) -> windows::Win32::Foundation::HANDLE;
    }

    let wide_name: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let sa_opt = if !sddl.is_empty() {
        let wide_sddl: Vec<u16> = sddl.encode_utf16().chain(std::iter::once(0)).collect();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide_sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .is_ok()
        {
            Some(SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: windows::core::BOOL(0),
            })
        } else {
            None
        }
    } else {
        None
    };

    const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    let h = unsafe {
        CreateNamedPipeW(
            wide_name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            256 * 1024,
            256 * 1024,
            5_000,
            sa_opt.as_ref().map_or(std::ptr::null(), |a| a),
        )
    };
    if !sd.0.is_null() {
        unsafe { let _ = LocalFree(Some(windows::Win32::Foundation::HLOCAL(sd.0))); }
    }
    if h == INVALID_HANDLE_VALUE || h.is_invalid() {
        return Err(format!("CreateNamedPipeW failed for {pipe_name}"));
    }
    Ok(h)
}

#[cfg(windows)]
pub(crate) fn accept_duplex_named_pipe(h: windows::Win32::Foundation::HANDLE) -> Result<std::fs::File, String> {
    use std::os::windows::io::FromRawHandle;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ConnectNamedPipe(hNamedPipe: windows::Win32::Foundation::HANDLE, lpOverlapped: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_NO_DATA: u32 = 232;
    let ok = unsafe { ConnectNamedPipe(h, std::ptr::null_mut()) };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        if err != ERROR_PIPE_CONNECTED && err != ERROR_NO_DATA {
            unsafe { let _ = windows::Win32::Foundation::CloseHandle(h); }
            return Err(format!("ConnectNamedPipe failed (win32={err})"));
        }
    }
    Ok(unsafe { std::fs::File::from_raw_handle(h.0) })
}

pub(crate) const SELECTION_COPY_POLL_STEP_MS: u64 = 15;
pub(crate) const SELECTION_COPY_MAX_WAIT_MS: u64 = 600;
#[cfg(test)]
pub(crate) const SELECTION_COPY_MAX_POLL_ITERS: usize =
    (SELECTION_COPY_MAX_WAIT_MS / SELECTION_COPY_POLL_STEP_MS) as usize;

/// 按固定步进与最大时间预算轮询剪贴板序列号变化（支持早到早退与无选区零泄漏）。
pub(crate) fn poll_selection_clipboard_with_budget<FCheck, FRead>(
    seq_before: u32,
    poll_step: std::time::Duration,
    max_wait: std::time::Duration,
    mut current_seq: FCheck,
    mut read_text: FRead,
) -> (bool, String, usize)
where
    FCheck: FnMut() -> u32,
    FRead: FnMut() -> Option<String>,
{
    let step_ms = poll_step.as_millis().max(1);
    let max_iters = max_wait.as_millis().div_ceil(step_ms).max(1) as usize;
    for iter in 1..=max_iters {
        thread::sleep(poll_step);
        if current_seq() != seq_before {
            return (true, read_text().unwrap_or_default(), iter);
        }
    }
    (false, String::new(), max_iters)
}

/// 无损抓取当前选区文本：
/// 1. 优先通过 Win32 原生编辑控件 (`EM_GETSEL` + `WM_GETTEXT`) 直接零污染读取；
/// 2. 回退 `Ctrl+C` 抓取前先完整备份剪贴板（文本 / PNG 图片 / `CF_HDROP` 文件 / 空剪贴板），
///    在 `600ms` 慢拷贝自适应窗口内以 `15ms` 步进早到早退读取，抓取结束后原样无损恢复！
pub(crate) fn capture_selection_text_nondestructive(coord: &P1RuntimeCoordinator) -> String {
    if let Some(direct) = selection_translate::try_read_native_edit_selection_direct()
        && !direct.trim().is_empty()
    {
        return direct;
    }

    enum ClipboardBackup {
        Empty,
        ImagePng(Vec<u8>),
        Files(Vec<String>),
        Text(String),
    }

    let fmts = crate::clipboard_win32::registered_formats();
    coord.clipboard_mgr().begin_internal_clipboard_bypass();
    let backup = {
        let mut s = ScopedClipboardSession::new_win32();
        if s.open(coord.bound_hwnd_raw() as usize, 3, 10, None) {
            if let Some(paths) = read_clipboard_drop_paths_locked() {
                ClipboardBackup::Files(paths)
            } else if let Some(img) =
                crate::clipboard_win32::read_clipboard_image_png_locked(fmts.png)
            {
                ClipboardBackup::ImagePng(img.png_bytes)
            } else if let Some(txt) = read_clipboard_unicode_text_locked() {
                ClipboardBackup::Text(txt)
            } else {
                ClipboardBackup::Empty
            }
        } else {
            ClipboardBackup::Empty
        }
    };

    // 发送 Ctrl+C 前释放热键可能残留的 Alt/Shift/Win，防止 Chrome/IDE 误把 Alt+Ctrl+C 当其他快捷键
    let seq_before = unsafe { GetClipboardSequenceNumber() };
    let copy_inputs = {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
            KEYEVENTF_KEYUP, MAP_VIRTUAL_KEY_TYPE, MapVirtualKeyW, VIRTUAL_KEY, VK_CONTROL,
            VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let is_down = |vk: VIRTUAL_KEY| (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0;
        let mut v = Vec::with_capacity(12);
        let mut push = |vk: u16, flags: KEYBD_EVENT_FLAGS| {
            let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAP_VIRTUAL_KEY_TYPE(0)) } as u16;
            v.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(vk),
                        wScan: scan,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: TAG_INTERNAL_KB,
                    },
                },
            });
        };
        if is_down(VK_MENU) {
            push(t3k_hooks::constants::VK_NONAME as u16, KEYBD_EVENT_FLAGS(0));
            push(t3k_hooks::constants::VK_NONAME as u16, KEYEVENTF_KEYUP);
            push(VK_MENU.0, KEYEVENTF_KEYUP);
        }
        if is_down(VK_SHIFT) {
            push(VK_SHIFT.0, KEYEVENTF_KEYUP);
        }
        if is_down(VK_LWIN) {
            push(VK_LWIN.0, KEYEVENTF_KEYUP);
        }
        if is_down(VK_RWIN) {
            push(VK_RWIN.0, KEYEVENTF_KEYUP);
        }
        push(VK_CONTROL.0, KEYBD_EVENT_FLAGS(0));
        push(b'C' as u16, KEYBD_EVENT_FLAGS(0));
        push(b'C' as u16, KEYEVENTF_KEYUP);
        push(VK_CONTROL.0, KEYEVENTF_KEYUP);
        v
    };
    unsafe {
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::SendInput(
            &copy_inputs,
            std::mem::size_of::<windows::Win32::UI::Input::KeyboardAndMouse::INPUT>() as i32,
        );
    }

    let bound_hwnd = coord.bound_hwnd_raw() as usize;
    let (_seq_changed, captured, _polls) = poll_selection_clipboard_with_budget(
        seq_before,
        std::time::Duration::from_millis(SELECTION_COPY_POLL_STEP_MS),
        std::time::Duration::from_millis(SELECTION_COPY_MAX_WAIT_MS),
        || unsafe { GetClipboardSequenceNumber() },
        || {
            let mut s = ScopedClipboardSession::new_win32();
            if s.open(bound_hwnd, 3, 10, None) {
                read_clipboard_unicode_text_locked()
            } else {
                None
            }
        },
    );

    if unsafe { GetClipboardSequenceNumber() } != seq_before {
        match backup {
            ClipboardBackup::ImagePng(png_bytes) => {
                let _ = crate::clipboard_win32::write_image_png_to_os_clipboard(
                    coord.clipboard_mgr(),
                    &png_bytes,
                );
            }
            ClipboardBackup::Files(paths) => {
                let _ = crate::clipboard_win32::write_files_to_os_clipboard(
                    coord.clipboard_mgr(),
                    &paths,
                );
            }
            ClipboardBackup::Text(orig) => {
                let _ = crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
                    coord.clipboard_mgr(),
                    &orig,
                    None,
                    None,
                );
            }
            ClipboardBackup::Empty => {
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn EmptyClipboard() -> i32;
                }
                let mut s = ScopedClipboardSession::new_win32();
                if s.open(coord.bound_hwnd_raw() as usize, 3, 10, None) {
                    unsafe {
                        let _ = EmptyClipboard();
                    }
                }
            }
        }
    }
    let final_seq = unsafe { GetClipboardSequenceNumber() };
    coord.clipboard_mgr().end_internal_clipboard_bypass(final_seq);
    captured
}

/// 异步执行划词快捷翻译 / 原位静默翻译替换 / 简繁互转热键动作（1:1 对齐 `main:main.cpp:2584-2620`）。
pub(crate) fn trigger_selection_translate_action(
    coord: &Arc<P1RuntimeCoordinator>,
    mode: &str,
) {
    let coord_bg = Arc::clone(coord);
    let mode_owned = mode.to_string();
    let _ = thread::Builder::new()
        .name(format!("t3k-sel-tr-{mode}"))
        .spawn(move || {
            let mut pt = windows::Win32::Foundation::POINT::default();
            let _ = unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) };
            let fg_hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
            let captured = capture_selection_text_nondestructive(&coord_bg);
            if captured.trim().is_empty() {
                return;
            }
            match mode_owned.as_str() {
                "Translate In-Place" | "in_place" => {
                    let resp = coord_bg.bridge().dispatch_sync(RpcRequest {
                        method: "translate.translate".to_string(),
                        trace_id: "hk-tr-inplace".to_string(),
                        payload: json!({ "text": captured }),
                    });
                    let translated = resp
                        .data
                        .as_ref()
                        .and_then(|d| {
                            d.get("translatedText")
                                .or_else(|| d.get("text"))
                                .and_then(Value::as_str)
                        })
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !translated.is_empty()
                        && crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
                            coord_bg.clipboard_mgr(),
                            &translated,
                            None,
                            None,
                        )
                    {
                        crate::clipboard_win32_focus::schedule_synthetic_ctrl_v_paste_v2(
                            fg_hwnd.0 as isize,
                            false,
                            Some(Arc::clone(coord_bg.keyboard_hook())),
                        );
                    }
                }
                "QuickTranslateZhConvert" | "Convert Chinese Script" | "zh_convert" => {
                    let profile_raw = coord_bg
                        .config_store()
                        .get_value("/translate/zhConvertProfile")
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "standard".to_string());
                    let res = crate::opencc::convert_chinese_script(
                        &captured,
                        crate::opencc::ChineseConvertDirection::Auto,
                        crate::opencc::ChineseConvertProfile::parse(&profile_raw),
                    );
                    let _ = coord_bg.registry().ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(coord_bg.bridge())),
                        None,
                        false,
                        monotonic_ms(),
                    );
                    let dir_tag = if res.to_traditional { "s2t" } else { "t2s" };
                    let _ = coord_bg.registry().send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd(
                            "translate",
                            "showQuickPopup",
                            json!({
                                "sourceText": captured,
                                "text": captured,
                                "translatedText": res.text,
                                "zhConvertDirection": dir_tag,
                                "direction": dir_tag,
                                "mode": "zh_convert",
                                "convertedText": res.text,
                                "toTraditional": res.to_traditional,
                                "profile": res.profile.as_str(),
                                "x": pt.x,
                                "y": pt.y,
                            }),
                        ),
                        OutboundPriority::ControlHigh,
                    );
                }
                _ => {
                    let _ = coord_bg.registry().ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(coord_bg.bridge())),
                        None,
                        false,
                        monotonic_ms(),
                    );
                    let _ = coord_bg.registry().send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd(
                            "translate",
                            "showQuickPopup",
                            json!({
                                "sourceText": captured,
                                "text": captured,
                                "x": pt.x,
                                "y": pt.y,
                            }),
                        ),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
        });
}

fn handle_paste_queue_button_click(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let action = payload
        .get("action")
        .or_else(|| payload.get("button"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if action == "skip" {
        let _ = coord.clipboard_mgr().paste_queue().skip_next();
        let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        return;
    }
    if action == "step_back" || action == "prev" || action == "back" {
        let _ = coord.clipboard_mgr().paste_queue().step_back();
        let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        return;
    }
    if action == "close" || action == "dismiss" {
        let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
        crate::clipboard_win32_focus::cancel_serial_queue_delivery(true);
        coord.clipboard_mgr().paste_queue().clear();
        let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        return;
    }
    match action.as_str() {
        "next" | "paste_next" | "pastenext" => {
            let _ = crate::clipboard_ui_bridge::execute_paste_queue_next(coord, payload);
        }
        "toggle" | "toggle_recording" | "record" | "pause" | "resume" | "badge" => {
            let _ = coord.clipboard_mgr().paste_queue().toggle_recording();
            let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        }
        "auto_fill" | "autofill" | "auto_fill_tab" | "autofilltab" => {
            if coord.clipboard_mgr().paste_queue().is_auto_filling_fast() {
                let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
            } else {
                let _ = crate::clipboard_ui_bridge::execute_paste_queue_auto_fill_tab(coord, payload);
            }
        }
        "stop_auto_fill" | "stopautofill" => {
            let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
        }
        "stop" | "clear" => {
            let _ = crate::clipboard_ui_bridge::stop_paste_queue_auto_fill(coord);
            coord.clipboard_mgr().paste_queue().clear();
            let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
        }
        _ => {}
    }
}

fn push_paste_queue_overlay_sync(coord: &Arc<P1RuntimeCoordinator>, _state_opt: Option<Value>) {
    let _ = crate::clipboard_ui_bridge::sync_paste_queue_state_everywhere(coord);
}

/// 判断归属 P3 `OverlayHost` 的全局热键是否需要前台键盘交互焦点。
///
/// 截图、录屏、OCR、屏幕标注（`Screen Annotator` / `Toggle Screen Annotator`）、聚光灯（`Toggle Spotlight`）、
/// 滚动截屏及窗口管理模态弹窗返回 `true`，在唤起前授予 `AllowSetForegroundWindow(overlay_pid)` 以支持合法夺焦及直接按 `Esc` 退出；
/// 按键回显、贴图粘贴/显隐切换等被动/防抢焦动作严格返回 `false`，严守 `preserve_focus=true` 契约。
pub(crate) fn overlay_hotkey_requires_foreground(name: &str) -> bool {
    matches!(
        name,
        "Screenshot"
            | "Repeat Last Capture"
            | "Delayed Capture"
            | "Quick Fullscreen Capture"
            | "Quick Window Capture"
            | "OCR"
            | "Record"
            | "Quick Fullscreen Record"
            | "Screen Annotator"
            | "Toggle Screen Annotator"
            | "Annotator Toggle"
            | "Toggle Spotlight"
            | "Spotlight Toggle"
            | "Capture Scroll"
            | "Quick Switch"
            | "Snap Zones Toggle"
            | "Layout Hub"
            | "Workspace Hub"
            | "Window Pick"
    )
}

/// 分发 P3 `OverlayHost` 模态/非模态热键前的统一进程常驻与 `AllowSetForegroundWindow` 前台授权对齐入口。
#[cfg(test)]
pub(crate) fn prepare_overlay_hotkey_resident(
    registry: &crate::managed_registry::ManagedChildRegistry,
    bridge: Option<Arc<t3k_ipc::MessageBridge>>,
    hotkey_name: &str,
    now_ms: u64,
) -> bool {
    let requires_fg = overlay_hotkey_requires_foreground(hotkey_name);
    let _ = prepare_overlay_hotkey_resident_checked(registry, bridge, hotkey_name, now_ms);
    requires_fg
}

pub(crate) fn prepare_overlay_hotkey_resident_checked(
    registry: &crate::managed_registry::ManagedChildRegistry,
    bridge: Option<Arc<t3k_ipc::MessageBridge>>,
    hotkey_name: &str,
    now_ms: u64,
) -> Result<bool, String> {
    let requires_fg = overlay_hotkey_requires_foreground(hotkey_name);
    let preserve_focus = !requires_fg;
    if requires_fg && registry.resident_pid(ResidentRole::OverlayHost).is_some() {
        let _ = registry.grant_foreground_if_needed(ResidentRole::OverlayHost, false);
    }
    registry
        .ensure_resident(
            ResidentRole::OverlayHost,
            bridge,
            None,
            preserve_focus,
            now_ms,
        )
        .map_err(|e| format!("OverlayHost ensure_resident failed for {hotkey_name}: {e}"))?;
    if requires_fg {
        let _ = registry.grant_foreground_if_needed(ResidentRole::OverlayHost, false);
    }
    Ok(requires_fg)
}

/// 全局具名热键 + 动态 `"Workflow: <id>"` 触发路由（严格按 P2/P3/P5 隔离域分发）。
pub(crate) fn dispatch_named_hotkey_action(coord: &Arc<P1RuntimeCoordinator>, name: &str) {
    if let Err(err) = try_dispatch_named_hotkey_action(coord, name) {
        t3k_warn!("[DIAG] dispatch_named_hotkey_action failed name={name}: {err}");
    }
}

/// 可返回失败明细的具名热键动作分发入口（供 `tray.action` 透传真值失败）。
pub(crate) fn try_dispatch_named_hotkey_action(
    coord: &Arc<P1RuntimeCoordinator>,
    name: &str,
) -> Result<(), String> {
    let now_ms = monotonic_ms();
    t3k_info!("[DIAG] dispatch_named_hotkey_action name={}", name);
    match name {
        "Toggle Search" | "Search In Current Folder" | "Takeover Win+S Search" => {
            let fg_hwnd = unsafe {
                windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow().0 as usize
            };
            let auto_scope = coord
                .config_store()
                .get_value("/search/autoFolderScope")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let want_scope = name == "Search In Current Folder" || auto_scope;
            let folder_scope = if want_scope {
                input_exec::query_active_folder_for_window(fg_hwnd)
                    .or_else(input_exec::query_active_explorer_folder_path)
            } else {
                None
            };
            // P2-PERF-4: 优先 0ms 呼出 GPUI 搜索窗，SCM 搜索服务延后异步唤醒且严格保留 DEMAND_START 契约
            let _ = coord.check_and_recover_hung_resident(ResidentRole::GpuiHost, now_ms);
            coord
                .registry()
                .ensure_resident(
                    ResidentRole::GpuiHost,
                    Some(Arc::clone(coord.bridge())),
                    Some(SearchLifecycleTrigger::ExplicitUserQuery),
                    false,
                    now_ms,
                )
                .map_err(|e| format!("GpuiHost ensure_resident failed: {e}"))?;
            let _ = coord
                .registry()
                .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
            let sent = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(
                    "search",
                    "show",
                    json!({
                        "source": name,
                        "folderScope": folder_scope,
                        "syncFolderScope": want_scope,
                    }),
                ),
                OutboundPriority::ControlHigh,
            );
            if !sent {
                return Err(format!("send_resident_envelope failed for '{name}'"));
            }
            let _ = coord
                .registry()
                .ensure_search_service_async(SearchLifecycleTrigger::ExplicitUserQuery, now_ms);
        }
        "Toggle Clipboard" => {
            clipboard_toggle::handle_clipboard_hotkey_toggle(coord);
        }
        "Paste Queue Next" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.pasteQueueNext".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            if !resp.ok {
                return Err("clipboard.pasteQueueNext failed".to_string());
            }
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Toggle Paste Queue Recording" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.togglePasteQueueRecording".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            if !resp.ok {
                return Err("clipboard.togglePasteQueueRecording failed".to_string());
            }
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Paste Queue Auto-Fill Tab" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.pasteQueueAutoFillTab".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            if !resp.ok {
                return Err("clipboard.pasteQueueAutoFillTab failed".to_string());
            }
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Super Panel" => {
            let show_payload = superpanel_ctx::capture_and_recommend_superpanel_payload(coord, name);
            coord
                .registry()
                .ensure_resident(
                    ResidentRole::GpuiHost,
                    Some(Arc::clone(coord.bridge())),
                    None,
                    false,
                    now_ms,
                )
                .map_err(|e| format!("GpuiHost ensure_resident failed: {e}"))?;
            let sent = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("superpanel", "show", show_payload),
                OutboundPriority::ControlHigh,
            );
            if !sent {
                return Err(format!("send_resident_envelope failed for '{name}'"));
            }
        }
        "Open To Do" | "Quick Add Todo" | "Open Translator" => {
            coord
                .registry()
                .ensure_resident(
                    ResidentRole::GpuiHost,
                    Some(Arc::clone(coord.bridge())),
                    None,
                    false,
                    now_ms,
                )
                .map_err(|e| format!("GpuiHost ensure_resident failed: {e}"))?;
            let (target, method) = match name {
                "Open To Do" => ("todo", "show"),
                "Quick Add Todo" => ("todo", "quickAdd"),
                _ => ("translator", "show"),
            };
            let sent = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(target, method, json!({ "source": name })),
                OutboundPriority::ControlHigh,
            );
            if !sent {
                return Err(format!("send_resident_envelope failed for '{name}'"));
            }
        }
        "Pause Gestures" => {
            let next = !coord.tray().is_gesture_paused();
            coord.tray().set_gesture_paused(next);
            coord.gesture_shared().set_paused(next);
            coord
                .arbitrator()
                .set_context_bit(input_context_bits::PAUSED, next);
        }
        "Translate Selection"
        | "Translate In-Place"
        | "QuickTranslateZhConvert"
        | "Convert Chinese Script" => {
            trigger_selection_translate_action(coord, name);
        }
        "Toggle Keycast" | "Keycast Toggle" => {
            crate::keycast_bridge::toggle_keycast_from_hotkey(coord);
        }
        _ if name.starts_with("Workflow: ") || name.starts_with(HOTKEY_PREFIX_WORKFLOW) => {
            let wf_id = name
                .strip_prefix("Workflow: ")
                .or_else(|| name.strip_prefix(HOTKEY_PREFIX_WORKFLOW))
                .unwrap_or("")
                .trim()
                .to_string();
            if !wf_id.is_empty() {
                let br = Arc::clone(coord.bridge());
                let _ = thread::Builder::new()
                    .name(format!("t3k-wf-hk-{wf_id}"))
                    .spawn(move || {
                        let _ = br.dispatch_sync(RpcRequest {
                            method: "workflow.execute".to_string(),
                            trace_id: String::new(),
                            payload: json!({ "id": wf_id }),
                        });
                    });
            }
        }
        _ => {
            if matches!(name, "Pin Paste" | "Pin From Clipboard")
                && crate::clipboard_ui_bridge::try_consume_contextual_clipboard_pin_paste(coord)
            {
                coord.compliance().record_audit(
                    "hotkey.triggered",
                    name,
                    "dispatched_clipboard_context_pin",
                    "L0",
                );
                return Ok(());
            }
            let _requires_fg = prepare_overlay_hotkey_resident_checked(
                coord.registry(),
                Some(Arc::clone(coord.bridge())),
                name,
                now_ms,
            )?;
            if matches!(
                name,
                "Toggle Spotlight"
                    | "Spotlight Toggle"
                    | "Screen Annotator"
                    | "Toggle Screen Annotator"
                    | "Annotator Toggle"
            ) {
                sync_overlay_tool_settings_from_config(coord);
            }
            let mut action_payload = json!({ "name": name });
            if let Some(obj) = action_payload.as_object_mut() {
                if matches!(name, "Toggle Spotlight" | "Spotlight Toggle")
                    && let Some(sp) = coord.config_store().get_value("/spotlight")
                {
                    obj.insert("spotlightSettings".to_string(), sp);
                }
                if matches!(
                    name,
                    "Screen Annotator" | "Toggle Screen Annotator" | "Annotator Toggle"
                ) && let Some(an) = coord.config_store().get_value("/screenAnnotator")
                {
                    obj.insert("annotatorSettings".to_string(), an);
                }
                if matches!(name, "Pin Paste" | "Pin From Clipboard") {
                    let pin_hk = coord
                        .config_store()
                        .get_value("/hotkeys/Pin Paste")
                        .or_else(|| coord.config_store().get_value("/hotkeys/pinPaste"))
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| "F3".to_string());
                    let uses_shift = pin_hk
                        .split('+')
                        .any(|tok| tok.trim().eq_ignore_ascii_case("shift"));
                    obj.insert("hotkeyUsesShift".to_string(), json!(uses_shift));
                }
            }
            let sent = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("overlay", "hotkeyAction", action_payload),
                OutboundPriority::ControlHigh,
            );
            if !sent {
                return Err(format!("send_resident_envelope failed for OverlayHost hotkey '{name}'"));
            }
        }
    }
    coord
        .compliance()
        .record_audit("hotkey.triggered", name, "dispatched", "L0");
    Ok(())
}

pub(crate) mod capture_sync;
pub(crate) mod clipboard_toggle;
pub(crate) mod dialog_sync;
pub(crate) mod input_bridges;
pub(crate) mod lua_bridge;
pub(crate) mod ocr_bridge;
pub(crate) mod recording_inbound;
pub(crate) mod superpanel_ctx;

mod hot_corner;
pub(crate) use hot_corner::{
    poll_hot_corner_hover_tick, sync_gesture_and_hotcorner_from_config,
    sync_workflow_hotkeys_from_config, wire_hot_corner_interceptor,
};

pub(crate) mod selection_translate;
pub(crate) use selection_translate::{
    publish_visual_snapshot_and_broadcast,
    sync_overlay_tool_settings_from_config, wire_selection_translate_slot,
    wire_triple_space_translate_slot,
};


#[cfg(test)]
mod tests;
