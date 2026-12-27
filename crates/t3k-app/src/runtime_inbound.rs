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
use t3k_extension_sdk::RpcRequest;
use t3k_gesture::{
    HotCornerConfig, HotZone, HotZoneGeometryParams, HotZoneTrigger, MonitorRectInfo, ScreenRect,
    TrackPoint,
};
use t3k_hooks::constants::HOTKEY_PREFIX_WORKFLOW;
use t3k_hooks::{
    HookHotkeyCallback, HotkeyDef, MouseHookEvent, OsHotkeyBackend, input_context_bits,
};
use t3k_ipc::{
    DEFAULT_INPUT_STREAM_CAPACITY, HostEnvelope, InputStreamRingView, OutboundPriority,
    SharedMemoryMapping, input_stream_shm_name, input_stream_shm_total_bytes,
};
use t3k_logging::{flush_global_logger, t3k_info, t3k_warn};
use t3k_search::SearchLifecycleTrigger;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetSystemMetrics, GetWindowTextW, GetWindowThreadProcessId, IDI_APPLICATION,
    IMAGE_ICON, IsWindowVisible, LR_DEFAULTCOLOR, LR_SHARED, LoadIconW, LoadImageW, SM_CXSMICON,
    SM_CYSMICON, WM_LBUTTONDOWN, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_RBUTTONDOWN,
};
use windows::core::{BOOL, PCWSTR};

const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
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
        let mut mapping = SharedMemoryMapping::create_named_rw(&name, total)?;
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
        view.push_overwrite(t3k_ipc::InputStreamSlot {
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

pub(crate) fn register_clipboard_fmt(name: &str) -> u32 {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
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

pub(crate) fn read_clipboard_bytes_locked(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        if IsClipboardFormatAvailable(fmt) == 0 {
            return None;
        }
        let h = GetClipboardData(fmt);
        if h.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        if size == 0 || size > 4 * 1024 * 1024 {
            return None;
        }
        let ptr = GlobalLock(h) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let slice = std::slice::from_raw_parts(ptr, size);
        let end = slice.iter().position(|&b| b == 0).unwrap_or(size);
        let out = slice[..end].to_vec();
        let _ = GlobalUnlock(h);
        Some(out)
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
use super::settings_compat_rpc::enumerate_system_monitors;

/// 处理常驻域 P2/P3 通过双工管道主动推送的 `event` / `cmd` / `rpc`。
pub(crate) fn handle_resident_inbound(
    coord: &Arc<P1RuntimeCoordinator>,
    role: ResidentRole,
    env: &HostEnvelope,
) {
    if role != ResidentRole::OverlayHost {
        return;
    }
    let target = env.target.as_str();
    let method = env.method.as_str();
    let now = monotonic_ms();

    if method == "capture.closed" || (target == "capture" && method == "closed") {
        let bits = input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::CAPTURE_FREEZE
            | input_context_bits::TEXT_EDIT;
        coord.arbitrator().set_context_bit(bits, false);
        let _ = coord.hotkeys().set_capture_modal_suspended(false);
        t3k_info!("Global hotkeys restored after closing capture overlay");
        return;
    }

    if method == "capture.opened" || (target == "capture" && method == "opened") {
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::CAPTURE_OVERLAY, true);
        let _ = coord.hotkeys().set_capture_modal_suspended(true);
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
        if coord.config_store().get_value("/capture/watermark").is_some() {
            let _ = coord
                .config_store()
                .set_value("/capture/watermark/enabled", json!(next));
        }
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

    if method == "recording.startConfirm" || (target == "recording" && method == "startConfirm") {
        coord.arbitrator().set_context_bit(
            input_context_bits::CAPTURE_OVERLAY | input_context_bits::CAPTURE_FREEZE,
            false,
        );
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::RECORDING, true);
        let _ = coord.hotkeys().set_capture_modal_suspended(false);
        let _ = coord.bridge().dispatch_sync(RpcRequest {
            method: "captureRecord.startSession".to_string(),
            trace_id: env.trace_id.clone().unwrap_or_default(),
            payload: env.payload.clone(),
        });
        coord.compliance().record_audit(
            "recording.startConfirm",
            "Tools3000_Overlay.exe",
            "confirmed",
            "L0",
        );
        return;
    }

    if method == "window.picked" || (target == "window" && method == "picked") {
        coord
            .arbitrator()
            .set_context_bit(input_context_bits::WINDOW_PICKER_MODAL, false);
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("window", "picked", env.payload.clone()),
            OutboundPriority::ControlHigh,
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
        };
        match coord.ledger().upsert_pin_with_bgra(record, &pixels, now) {
            Ok(mapping_name) => {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::event(
                        "pin",
                        "shmSynced",
                        json!({ "pinId": pin_id, "shmMappingName": mapping_name }),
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
            rec.note_text = env
                .payload
                .get("noteText")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let _ = coord.ledger().update_pin_metadata(rec, now);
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

    let _ = thread::Builder::new()
        .name(format!("t3k-p3-worker-{rpc_id}"))
        .spawn(move || {
            let result = dispatch_p4_worker_job(&reg, &data_dir, mode, job_payload);
            if rpc_id != 0 {
                let resp = HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: rpc_id,
                    target,
                    method,
                    payload: result,
                    trace_id,
                };
                let _ = reg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &resp,
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

fn handle_paste_queue_button_click(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let action = payload
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let rpc_method = match action.as_str() {
        "next" | "paste_next" => Some("clipboard.pasteQueueNext"),
        "toggle" | "toggle_recording" | "record" | "pause" | "resume" => {
            Some("clipboard.togglePasteQueueRecording")
        }
        "stop" | "clear" => Some("clipboard.clearPasteQueue"),
        _ => None,
    };
    if let Some(m) = rpc_method {
        let resp = coord.bridge().dispatch_sync(RpcRequest {
            method: m.to_string(),
            trace_id: String::new(),
            payload: payload.clone(),
        });
        push_paste_queue_overlay_sync(coord, resp.data);
    }
}

fn push_paste_queue_overlay_sync(coord: &Arc<P1RuntimeCoordinator>, state_opt: Option<Value>) {
    let state = state_opt.unwrap_or_else(|| {
        coord
            .bridge()
            .dispatch_sync(RpcRequest {
                method: "clipboard.getPasteQueueState".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            })
            .data
            .unwrap_or_else(|| json!({ "active": false }))
    });
    let active = state
        .get("active")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            state
                .get("recording")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || state
                    .get("count")
                    .and_then(Value::as_u64)
                    .is_some_and(|c| c > 0)
        });
    let now_ms = monotonic_ms();
    if active {
        let _ = coord.registry().ensure_resident(
            ResidentRole::OverlayHost,
            Some(Arc::clone(coord.bridge())),
            None,
            true,
            now_ms,
        );
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("pasteQueue", "show", state),
            OutboundPriority::ControlHigh,
        );
    } else {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("pasteQueue", "hide", json!({})),
            OutboundPriority::Normal,
        );
    }
}

struct FindTitleCtx {
    target_pid: u32,
    title_utf16: Vec<u16>,
    found: bool,
}

unsafe extern "system" fn find_visible_title_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut FindTitleCtx) };
    if ctx.found {
        return BOOL(0);
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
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
        ctx.found = true;
        return BOOL(0);
    }
    BOOL(1)
}

fn is_clipboard_window_currently_visible(gpui_pid: Option<u32>) -> bool {
    let Some(pid) = gpui_pid else {
        return false;
    };
    let mut ctx = FindTitleCtx {
        target_pid: pid,
        title_utf16: "Tools3000_ClipboardUi".encode_utf16().collect(),
        found: false,
    };
    let ptr = (&mut ctx as *mut FindTitleCtx) as isize;
    let _ = unsafe { EnumWindows(Some(find_visible_title_proc), LPARAM(ptr)) };
    ctx.found
}

/// 全局具名热键 + 动态 `"Workflow: <id>"` 触发路由（严格按 P2/P3/P5 隔离域分发）。
pub(crate) fn dispatch_named_hotkey_action(coord: &Arc<P1RuntimeCoordinator>, name: &str) {
    let now_ms = monotonic_ms();
    match name {
        "Toggle Search" | "Search In Current Folder" | "Takeover Win+S Search" => {
            let folder_scope = if name == "Search In Current Folder" {
                input_exec::query_active_explorer_folder_path()
            } else {
                None
            };
            let _ = coord.registry().ensure_resident(
                ResidentRole::SearchService,
                None,
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                true,
                now_ms,
            );
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                false,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(
                    "search",
                    "show",
                    json!({ "source": name, "folderScope": folder_scope }),
                ),
                OutboundPriority::ControlHigh,
            );
        }
        "Toggle Clipboard" => {
            let gpui_pid = coord.registry().resident_pid(ResidentRole::GpuiHost);
            if is_clipboard_window_currently_visible(gpui_pid) {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &HostEnvelope::cmd("clipboard", "hide", json!({ "source": "hotkey" })),
                    OutboundPriority::ControlHigh,
                );
            } else {
                let _ = coord.registry().ensure_resident(
                    ResidentRole::GpuiHost,
                    Some(Arc::clone(coord.bridge())),
                    None,
                    false,
                    now_ms,
                );
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &HostEnvelope::cmd(
                        "clipboard",
                        "show",
                        json!({ "source": "hotkey", "preserveFocus": false }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "Paste Queue Next" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.pasteQueueNext".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Toggle Paste Queue Recording" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.togglePasteQueueRecording".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Paste Queue Auto-Fill Tab" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "clipboard.pasteQueueAutoFillTab".to_string(),
                trace_id: String::new(),
                payload: json!({}),
            });
            push_paste_queue_overlay_sync(coord, resp.data);
        }
        "Open To Do" | "Quick Add Todo" | "Open Translator" | "Super Panel" => {
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let (target, method) = match name {
                "Open To Do" => ("todo", "show"),
                "Quick Add Todo" => ("todo", "quickAdd"),
                "Open Translator" => ("translator", "show"),
                _ => ("superpanel", "show"),
            };
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd(target, method, json!({ "source": name })),
                OutboundPriority::ControlHigh,
            );
        }
        "Pause Gestures" => {
            let next = !coord.tray().is_gesture_paused();
            coord.tray().set_gesture_paused(next);
            coord.gesture_shared().set_paused(next);
            coord
                .arbitrator()
                .set_context_bit(input_context_bits::PAUSED, next);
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
            let _ = coord.registry().ensure_resident(
                ResidentRole::OverlayHost,
                Some(Arc::clone(coord.bridge())),
                None,
                true,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("overlay", "hotkeyAction", json!({ "name": name })),
                OutboundPriority::ControlHigh,
            );
        }
    }
    coord
        .compliance()
        .record_audit("hotkey.triggered", name, "dispatched", "L0");
}

/// 从 `ConfigStore` 动态同步用户工作流热键 (`"Workflow: <id>"`) 到 `HotkeyManager`。
pub(crate) fn sync_workflow_hotkeys_from_config(coord: &Arc<P1RuntimeCoordinator>) {
    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();

    if let Some(Value::Object(hk_map)) = coord.config_store().get_value("/hotkeys") {
        for (k, v) in hk_map {
            let shortcut = v.as_str().unwrap_or("").trim().to_string();
            let id_opt = k
                .strip_prefix("workflow_")
                .or_else(|| k.strip_prefix("Workflow: "))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(id) = id_opt
                && seen_ids.insert(id.clone())
            {
                wanted.push((id, shortcut));
            }
        }
    }
    if let Some(Value::Array(wfs)) = coord.config_store().get_value("/actions/workflows") {
        for wf in wfs {
            if let Some(id) = wf.get("id").and_then(Value::as_str).map(str::trim)
                && !id.is_empty()
                && seen_ids.insert(id.to_string())
                && let Some(sc) = wf.get("hotkey").and_then(Value::as_str)
            {
                wanted.push((id.to_string(), sc.trim().to_string()));
            }
        }
    }

    let hk_mgr = coord.hotkeys();
    for (wf_id, shortcut) in wanted {
        let hk_name = format!("Workflow: {wf_id}");
        let def = if shortcut.is_empty() {
            HotkeyDef::default()
        } else {
            HotkeyDef::from_str_def(&shortcut).unwrap_or_default()
        };
        let existing = hk_mgr.snapshot_all().into_iter().find(|e| e.name == hk_name);
        if let Some(prev) = existing {
            if prev.def != def {
                let _ = hk_mgr.rebind_hotkey(&hk_name, def, false);
                if let Some(updated) = hk_mgr.snapshot_all().into_iter().find(|e| e.name == hk_name)
                {
                    t3k_info!(
                        "全局热键已注册: name={}, def={}, id={}, registered={}, hook={}",
                        updated.name,
                        updated.def.to_display_string(),
                        updated.id,
                        updated.registered,
                        updated.use_hook
                    );
                }
            }
        } else {
            let c_cb = Arc::clone(coord);
            let name_cb = hk_name.clone();
            let cb: HookHotkeyCallback = Arc::new(move || {
                dispatch_named_hotkey_action(&c_cb, &name_cb);
            });
            let ok = hk_mgr.register_hotkey(hk_name.clone(), def, cb, false, false);
            if let Some(created) = hk_mgr.snapshot_all().into_iter().find(|e| e.name == hk_name) {
                t3k_info!(
                    "全局热键已注册: name={}, def={}, id={}, registered={}, hook={}",
                    created.name,
                    created.def.to_display_string(),
                    created.id,
                    ok,
                    created.use_hook
                );
            }
        }
    }
    flush_global_logger();
}

/// 将 `ConfigStore` 的 `/gesture`、`/plugins/gesture/enabled` 与 `/gesture/hotCorners` 同步至共享手势与触发角状态。
pub(crate) fn sync_gesture_and_hotcorner_from_config(coord: &P1RuntimeCoordinator) {
    let mut gesture_patch = coord
        .config_store()
        .get_value("/gesture")
        .unwrap_or_else(|| json!({}));
    if let Some(plugin_enabled) = coord
        .config_store()
        .get_value("/plugins/gesture/enabled")
        .and_then(|v| v.as_bool())
        && let Some(obj) = gesture_patch.as_object_mut()
    {
        obj.entry("enabled".to_string())
            .or_insert_with(|| json!(plugin_enabled));
    }
    if gesture_patch.is_object() {
        let _ = coord.bridge().dispatch_sync(RpcRequest {
            method: "gesture.updateSettings".to_string(),
            trace_id: String::new(),
            payload: gesture_patch,
        });
    }

    if let Some(hc_val) = coord
        .config_store()
        .get_value("/gesture/hotCorners")
        .or_else(|| coord.config_store().get_value("/hotCorners"))
        .or_else(|| coord.config_store().get_value("/hotCorner"))
        && hc_val.is_object()
    {
        let _ = coord.bridge().dispatch_sync(RpcRequest {
            method: "hotcorner.updateSettings".to_string(),
            trace_id: String::new(),
            payload: hc_val,
        });
    }

    if let Some(tok) = coord
        .config_store()
        .get_value("/search/pipeToken")
        .and_then(|v| v.as_str().map(str::to_string))
    {
        coord.registry().set_search_pipe_token(Some(tok));
    }
}

fn collect_monitor_rects() -> Vec<MonitorRectInfo> {
    enumerate_system_monitors()
        .into_iter()
        .filter_map(|m| {
            let id = m.get("id")?.as_str()?.to_string();
            let rc = m.get("rect")?;
            let x = rc.get("x")?.as_i64()? as i32;
            let y = rc.get("y")?.as_i64()? as i32;
            let w = rc.get("w")?.as_i64()? as i32;
            let h = rc.get("h")?.as_i64()? as i32;
            let scale = m.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
            let device_name = m
                .get("deviceName")
                .and_then(Value::as_str)
                .unwrap_or(&id)
                .to_string();
            let index = m.get("index").and_then(Value::as_i64).unwrap_or(0) as i32;
            let is_primary = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
            Some(MonitorRectInfo {
                id,
                device_name: device_name.clone(),
                display_name: device_name,
                index,
                is_primary,
                rc_monitor: ScreenRect::new(x, y, x + w, y + h),
                dpi_scale: scale,
            })
        })
        .collect()
}

fn dispatch_hot_corner_action(coord: &Arc<P1RuntimeCoordinator>, cfg: HotCornerConfig) {
    let raw = cfg.action.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("none") {
        return;
    }
    if let Some(keys) = raw.strip_prefix("keys:") {
        let keys_str = keys.to_string();
        thread::spawn(move || {
            if let Some((mods, vk)) = t3k_remapper::parse_combo_string(&keys_str) {
                input_exec::send_combo(
                    mods,
                    0,
                    vk,
                    t3k_hooks::constants::TAG_REMAPPER_OUTPUT,
                );
            }
        });
        return;
    }
    if let Some(prog) = raw.strip_prefix("run:") {
        let prog_str = prog.to_string();
        thread::spawn(move || {
            input_exec::launch_program_spec(&t3k_remapper::ProgramLaunchSpec {
                path: prog_str,
                ..Default::default()
            });
        });
        return;
    }
    let norm = raw.strip_prefix("builtin:").unwrap_or(raw).trim();
    let hk_opt = match norm.to_ascii_lowercase().as_str() {
        "capture" | "screenshot" => Some("Screenshot"),
        "record" | "recording" => Some("Record"),
        "search" => Some("Toggle Search"),
        "clipboard" => Some("Toggle Clipboard"),
        "todo" => Some("Open To Do"),
        "translate" | "translator" => Some("Open Translator"),
        "spotlight" => Some("Toggle Spotlight"),
        "ocr" => Some("OCR"),
        "pin" => Some("Pin From Clipboard"),
        _ => None,
    };
    if let Some(hk_name) = hk_opt {
        dispatch_named_hotkey_action(coord, hk_name);
        return;
    }
    let bus = Arc::clone(coord.actions_bus());
    let br = Arc::clone(coord.bridge());
    let cmd = norm.to_string();
    let param = cfg.command_param;
    thread::spawn(move || {
        input_exec::execute_builtin_command_code(&cmd, &param, &bus, &br);
    });
}

/// 挂接屏幕触发角点击/滚轮拦截器（零焦点提示条交互不穿透底层窗）并评估悬停热区。
pub(crate) fn wire_hot_corner_interceptor(coord: &Arc<P1RuntimeCoordinator>) {
    let c_hz = Arc::clone(coord);
    coord
        .mouse_hook()
        .set_hot_zone_interceptor(Some(Arc::new(move |ev: &MouseHookEvent| {
            let state = c_hz.gesture_shared().hot_corner_snapshot();
            if !state.enabled {
                return false;
            }
            let monitors = c_hz.cached_monitors_snapshot(collect_monitor_rects);
            if monitors.is_empty() {
                return false;
            }
            let fullscreen = c_hz
                .arbitrator()
                .is_silenced(input_context_bits::FULLSCREEN);
            let params = HotZoneGeometryParams::default();
            let mut tracker = c_hz.hot_corner_tracker_lock();
            let mut eval_state = state.clone();
            eval_state.active_zone = tracker.active_zone;
            eval_state.active_monitor_id = tracker.active_monitor_id.clone();
            eval_state.entered_at_ms = tracker.entered_at_ms;
            eval_state.hover_fired_for_entry = tracker.hover_fired_for_entry;
            let _ = eval_state.on_pointer_tick(
                TrackPoint::new(ev.x, ev.y),
                monotonic_epoch_ms(),
                &monitors,
                fullscreen,
                &params,
            );
            tracker.active_zone = eval_state.active_zone;
            tracker.active_monitor_id = eval_state.active_monitor_id.clone();
            tracker.entered_at_ms = eval_state.entered_at_ms;
            tracker.hover_fired_for_entry = eval_state.hover_fired_for_entry;

            let trigger_opt = match ev.msg {
                WM_LBUTTONDOWN => Some(HotZoneTrigger::LeftClick),
                WM_RBUTTONDOWN => Some(HotZoneTrigger::RightClick),
                WM_MOUSEWHEEL => {
                    let delta = ((ev.mouse_data >> 16) as i16) as i32;
                    if delta > 0 {
                        Some(HotZoneTrigger::WheelUp)
                    } else if delta < 0 {
                        Some(HotZoneTrigger::WheelDown)
                    } else {
                        None
                    }
                }
                WM_MOUSEHWHEEL => None,
                _ => None,
            };
            let Some(trig) = trigger_opt else {
                return false;
            };
            if eval_state.active_zone == HotZone::None {
                return false;
            }
            let prof = t3k_gesture::resolve_effective_hot_zone_profile(
                &eval_state.shared,
                &eval_state.monitors,
                &eval_state.active_monitor_id,
            );
            if let Some(cfg) = prof.and_then(|p| p.get(eval_state.active_zone, trig))
                && !cfg.is_empty()
            {
                let cfg_owned = cfg.clone();
                drop(tracker);
                let c_exec = Arc::clone(&c_hz);
                thread::spawn(move || dispatch_hot_corner_action(&c_exec, cfg_owned));
                return true;
            }
            eval_state.show_zone_indicator
        })));
}

/// 在后台/前景巡检周期中评估当前光标的触发角/贴边悬停状态，并驱动 P3 `Tools3000_HotZoneIndicator`。
pub(crate) fn poll_hot_corner_hover_tick(coord: &P1RuntimeCoordinator) {
    let state = coord.gesture_shared().hot_corner_snapshot();
    if !state.enabled {
        return;
    }
    let Some((x, y)) = coord.latest_cursor_pos() else {
        return;
    };
    let monitors = coord.cached_monitors_snapshot(collect_monitor_rects);
    if monitors.is_empty() {
        return;
    }
    let fullscreen = coord
        .arbitrator()
        .is_silenced(input_context_bits::FULLSCREEN);
    let params = HotZoneGeometryParams::default();
    let now = monotonic_epoch_ms();

    let (triggered_opt, next_zone, prev_zone) = {
        let mut tracker = coord.hot_corner_tracker_lock();
        let mut eval_state = state.clone();
        eval_state.active_zone = tracker.active_zone;
        eval_state.active_monitor_id = tracker.active_monitor_id.clone();
        eval_state.entered_at_ms = tracker.entered_at_ms;
        eval_state.hover_fired_for_entry = tracker.hover_fired_for_entry;

        let triggered = eval_state.on_pointer_tick(
            TrackPoint::new(x, y),
            now,
            &monitors,
            fullscreen,
            &params,
        );
        tracker.active_zone = eval_state.active_zone;
        tracker.active_monitor_id = eval_state.active_monitor_id.clone();
        tracker.entered_at_ms = eval_state.entered_at_ms;
        tracker.hover_fired_for_entry = eval_state.hover_fired_for_entry;
        let prev = tracker.last_notified_zone;
        let next = if state.show_zone_indicator {
            eval_state.active_zone
        } else {
            HotZone::None
        };
        tracker.last_notified_zone = next;
        (triggered, next, prev)
    };

    if let Some(triggered_cfg) = triggered_opt {
        let raw = triggered_cfg.action.trim();
        if !raw.is_empty() && !raw.eq_ignore_ascii_case("none") {
            let bus = Arc::clone(coord.actions_bus());
            let br = Arc::clone(coord.bridge());
            let reg = Arc::clone(coord.registry());
            let cmd = raw.to_string();
            let param = triggered_cfg.command_param;
            thread::spawn(move || {
                if let Some(keys) = cmd.strip_prefix("keys:") {
                    if let Some((mods, vk)) = t3k_remapper::parse_combo_string(keys) {
                        input_exec::send_combo(
                            mods,
                            0,
                            vk,
                            t3k_hooks::constants::TAG_REMAPPER_OUTPUT,
                        );
                    }
                    return;
                }
                if let Some(prog) = cmd.strip_prefix("run:") {
                    input_exec::launch_program_spec(&t3k_remapper::ProgramLaunchSpec {
                        path: prog.to_string(),
                        ..Default::default()
                    });
                    return;
                }
                let norm = cmd.strip_prefix("builtin:").unwrap_or(&cmd).trim();
                let target_hotkey = match norm.to_ascii_lowercase().as_str() {
                    "capture" | "screenshot" => Some("Screenshot"),
                    "record" | "recording" => Some("Record"),
                    "search" => Some("Toggle Search"),
                    "clipboard" => Some("Toggle Clipboard"),
                    "todo" => Some("Open To Do"),
                    "translate" | "translator" => Some("Open Translator"),
                    "spotlight" => Some("Toggle Spotlight"),
                    "ocr" => Some("OCR"),
                    "pin" => Some("Pin From Clipboard"),
                    _ => None,
                };
                if let Some(hk) = target_hotkey {
                    let _ = reg.ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(&br)),
                        None,
                        true,
                        monotonic_ms(),
                    );
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("overlay", "hotkeyAction", json!({ "name": hk })),
                        OutboundPriority::ControlHigh,
                    );
                } else {
                    input_exec::execute_builtin_command_code(norm, &param, &bus, &br);
                }
            });
        }
    }

    if next_zone != prev_zone {
        if next_zone == HotZone::None {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("gesture", "hotZoneHide", json!({})),
                OutboundPriority::Normal,
            );
        } else {
            let reg_bg = Arc::clone(coord.registry());
            let br_bg = Arc::clone(coord.bridge());
            let zone_key = next_zone.as_key().to_string();
            let ts = monotonic_ms();
            let _ = thread::Builder::new().name("t3k-hz-show".into()).spawn(move || {
                let _ = reg_bg.ensure_resident(
                    ResidentRole::OverlayHost,
                    Some(br_bg),
                    None,
                    true,
                    ts,
                );
                let _ = reg_bg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("gesture", "hotZoneShow", json!({ "zone": zone_key })),
                    OutboundPriority::Normal,
                );
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{HostBootConfig, HostCompositionRoot};
    use t3k_isolation::RuntimeNamespace;

    #[test]
    fn inbound_overlay_events_and_dynamic_workflow_hotkeys_integrate_cleanly() {
        let dir = std::env::temp_dir().join(format!("t3k_inbound_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kInbound_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 1. capture.toggleWatermark 更新配置存储
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("capture", "toggleWatermark", json!({ "enabled": true })),
        );
        assert_eq!(root.config().get_value("/capture/watermarkEnabled"), Some(json!(true)));

        // 2. recording.startConfirm 与 window.picked 正确维护仲裁位
        coord.arbitrator().set_context_bit(
            input_context_bits::CAPTURE_OVERLAY | input_context_bits::WINDOW_PICKER_MODAL,
            true,
        );
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("recording", "startConfirm", json!({})),
        );
        assert!(!coord.arbitrator().is_silenced(input_context_bits::CAPTURE_OVERLAY));
        assert!(coord.arbitrator().is_silenced(input_context_bits::RECORDING));

        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("window", "picked", json!({ "hwnd": 1234 })),
        );
        assert!(!coord.arbitrator().is_silenced(input_context_bits::WINDOW_PICKER_MODAL));

        // 3. workflow.setHotkey 动态注册 "Workflow: <id>" 热键
        let res = root.dispatch_rpc(RpcRequest {
            method: "workflow.setHotkey".to_string(),
            trace_id: "t-wf-hk".to_string(),
            payload: json!({ "id": "wf_demo", "hotkey": "Ctrl+Alt+F9" }),
        });
        assert!(res.ok);
        let registered = root.hotkeys().snapshot_all();
        assert!(registered.iter().any(|h| h.name == "Workflow: wf_demo"));

        // 4. capture.closed 恢复全局热键并清除 CAPTURE_OVERLAY / CAPTURE_FREEZE 位；pin.upsertBgraFrame 写入 BGRA SHM 账本
        coord.arbitrator().set_context_bit(
            input_context_bits::CAPTURE_OVERLAY | input_context_bits::CAPTURE_FREEZE,
            true,
        );
        let _ = root.hotkeys().set_capture_modal_suspended(true);
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event("capture", "capture.closed", json!({})),
        );
        assert_eq!(
            coord.arbitrator().context_bits()
                & (input_context_bits::CAPTURE_OVERLAY | input_context_bits::CAPTURE_FREEZE),
            0
        );
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "pin.upsertBgraFrame",
                json!({
                    "pinId": 42,
                    "width": 2,
                    "height": 2,
                    "stride": 8,
                    "bgraBase64": "AAAAAAAAAAAAAAAAAAAAAA==",
                    "noteText": "from-p3",
                }),
            ),
        );
        assert!(coord.ledger().is_pin_shm_alive(42));
        assert_eq!(coord.ledger().active_sticky_count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
