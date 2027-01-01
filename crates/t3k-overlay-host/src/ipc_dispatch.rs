//! P3 控制面全量 §4.1 IPC 路由与 UI 命令派发 (`ipc_dispatch.rs`)。
//!
//! 严格按 `(env.target.as_str(), env.method.as_str())` 精确路由全部 33 个热键与
//! `capture.*`, `pin.*`, `scroll.*`, `collage.*`, `studio.*`, `recording.*`, `ocr.*`,
//! `toast.*`, `pasteQueue.*`, `keycast.*`, `spotlight.*`, `annotator.*`, `gesture.*`,
//! `dialog.*`, `translate.*`, `fileLocksmith.*`, `quicklook.*` (含 `quicklook.videoState` 双向 RPC),
//! `window.*`, `windowManager.*` 与 `overlay.restoreLedger`。

use std::sync::{Mutex, OnceLock, mpsc::{self, Receiver, Sender}};

use serde_json::{Value, json};
use t3k_capture_record::{RecordScopeMode, RecordState};
use t3k_capture_scroll::CollageLayoutMode;
use t3k_gesture::{HotZone, TrackPoint};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use t3k_keycast::KeycastRect;
use t3k_logging::t3k_warn;
use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrResult};
use t3k_ocr::ui::result_window::{OcrInPlaceStyle, OcrViewMode};
use t3k_overlays::{AnnotatorTool, PasteQueueSnapshot};
use tools3000_ipc_client::HostEnvelope;

use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::live_window::screen_grab::enumerate_monitor_topology;
use crate::capture::live_window::{
    handle_ipc_edit_image_with_sidecar, handle_ipc_toolbar_config_changed,
    hide_capture_overlay_live, show_capture_overlay_live_for_role, switch_capture_to_recording_live,
};
use crate::capture::pin_windows::{
    arrange_all_pins, close_all_pins, close_pin_window, create_pin_from_shm_or_clipboard,
    hide_all_pins, set_pin_note, set_pin_opacity, set_pin_zoom,
    show_group_bar, start_pin_ole_drag_via_worker, toggle_all_pins_visibility,
    toggle_pin_click_through, toggle_pin_lock, undo_close_last_pin,
};
use crate::capture::scroll_overlay::{
    ScrollCaptureOverlay, ScrollOverlayMode, start_scroll_capture_live, stop_scroll_capture_live,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    capture_virtual_screen_bgra, now_epoch_ms, query_primary_work_area,
    query_virtual_screen_avoidance_rect,
};
use crate::overlays::annotator_overlay::global_screen_annotator;
use crate::overlays::dialog_and_tools::{
    global_dialog_ribbon, global_file_locksmith, global_quick_translate_popup,
    global_quicklook_host, global_screen_window_picker, global_selection_translate_badge,
};
use crate::overlays::gesture_hotzone::{
    GestureRenderCmd, GestureRenderEngine, GestureTrailVisualStyle, StandaloneToastIcon,
    global_hot_zone_indicator,
};
use crate::overlays::keycast_overlay::{global_keycast_overlay, query_active_monitor_work_area};
use crate::overlays::spotlight_zoom::global_spotlight_overlay;
use crate::overlays::toast_and_queue::{
    ClipboardHoverPreviewItem, global_clipboard_hover_preview, global_paste_queue_overlay,
    global_quick_region_marquee, global_shortcut_hint_overlay, global_toast_overlay,
};
use crate::studio_ocr::ocr_result::extras::{
    OcrShowResultPayload, build_ocr_image_from_payload, parse_ocr_show_result_payload,
};
use crate::studio_ocr::ocr_result::global_ocr_result_window;
use crate::studio_ocr::recording_indicator::{
    start_or_update_recording_indicator, stop_recording_and_hide, toggle_mic_muted,
    toggle_pause_recording, toggle_sys_muted, update_recording_telemetry,
};
use crate::studio_ocr::studio_preview::global_studio_preview;
use crate::studio_ocr::transient_overlay::TransientResultOverlay;
use crate::window_manager::runtime::{
    activate_runtime_on_main_thread, dispatch_runtime_command_on_main_thread,
};

pub enum OverlayUiCommand {
    ShowCaptureOverlay { is_recording: bool, is_ocr: bool },
    CaptureToggleRecording { scope: Option<String> },
    CaptureToggleQuickFullscreenRecording,
    CancelCaptureOverlay,
    CaptureSwitchToRecord,
    CaptureToolbarConfigChanged { payload: Value },
    EditPinWithSidecar { payload: Value },
    PinCreateOrPaste { payload: Value },
    PinOleDrag { pin_id: u64, format: String },
    PinClose { pin_id: u64 },
    PinCloseAll,
    PinToggleAll,
    PinHideAll,
    PinArrange,
    PinUndoClose,
    PinSetOpacity { pin_id: u64, opacity: f32 },
    PinSetZoom { pin_id: u64, zoom_scale: f32 },
    PinSetNote { pin_id: u64, note: String },
    PinToggleClickThrough { pin_id: u64 },
    PinToggleLock { pin_id: u64 },
    PinGroupBar { group_id: String, color: String, rect: RectI, count: usize },
    PinGroupControl { payload: Value },
    CaptureAction { action: String, payload: Value },
    PinUpdateMetadata { payload: Value },
    SetLanguage { language: String },
    ScrollStart { rect: RectI, mode: ScrollOverlayMode },
    ScrollStop,
    ScrollPushFrame,
    ScrollToggleDir,
    ScrollPause,
    CollageOpen { mode: CollageLayoutMode, paths: Vec<String> },
    CollageSetMode { mode: CollageLayoutMode },
    CollageClose,
    StudioOpenPreview { path: String, w: u32, h: u32, fast_preview: bool },
    StudioClosePreview,
    StudioSaveRecovery { dir: String },
    StudioRestoreRecovery { dir: String },
    StudioExportProgress { progress01: f32, state: String, error: String },
    RecordingStart { session_id: String, rect: RectI, countdown: u32 },
    RecordingStop,
    RecordingSnapshot,
    RecordingPauseToggle,
    RecordingUpdateTimer { elapsed_ms: u64, mic: f32, sys: f32 },
    RecordingToggleMic,
    RecordingToggleSys,
    RecordingKeycastToggle { enabled: Option<bool> },
    OcrShowResult {
        data: Box<OcrShowResultPayload>,
    },
    OcrResultReady { payload: Value },
    OcrOpenDirect {
        image: Box<OcrImage>,
        page: Box<OcrPageExtraction>,
        extras: Box<crate::studio_ocr::ocr_result::OcrExtractionExtras>,
        record_history: bool,
    },
    OcrSelectResultRange {
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
    },
    OcrSetViewMode { mode: OcrViewMode, inplace_style: Option<OcrInPlaceStyle> },
    OcrReplaceText { query: String, replacement: String },
    OcrCloseResult,
    OcrShowTransient { payload: Value },
    OcrHideTransient,
    ShowToast { text: String, duration_ms: Option<u64> },
    PasteQueueShow { snapshot: PasteQueueSnapshot },
    PasteQueueUpdateJson { payload: Value },
    PasteQueueHide,
    ShortcutHintShow { combo: String, desc: String },
    MarqueeShow { rect: RectI, label: String },
    MarqueeHide,
    KeycastPushKey { payload: Value },
    KeycastUpdateSettings { payload: Value },
    KeycastPreviewPosition { payload: Value },
    KeycastTrigger { payload: Value },
    KeycastSetDockingRegion { payload: Value },
    KeycastClear,
    KeycastToggle,
    SpotlightToggle,
    SpotlightUpdateSettings { payload: Value },
    SpotlightShow { x: i32, y: i32 },
    SpotlightHide,
    CinemaZoom { zoom: f32 },
    AnnotatorToggle,
    AnnotatorUpdateSettings { payload: Value },
    AnnotatorClear,
    AnnotatorSetTool { tool: AnnotatorTool },
    AnnotatorSelectLaser,
    HotZoneShow {
        zone: HotZone,
        monitor_rect: Option<RectI>,
        dpi_scale: Option<f32>,
    },
    HotZoneProgress {
        progress: f32,
    },
    HotZonePulse,
    HotZoneHide,
    HotZoneThemeRefresh,
    DialogRibbonShow {
        payload: Value,
    },
    DialogRibbonHide,
    DialogToggleInlineSearch,
    DialogOpenInlineSearchWithText { text: String },
    TranslateShowPopup {
        source: String,
        translated: String,
        zh_convert_dir: String,
        is_zh_convert: bool,
        to_traditional: Option<bool>,
        from_clipboard: bool,
        x: i32,
        y: i32,
    },
    TranslateSelectionOrb { text: String, x: i32, y: i32 },
    TranslateHideOrb,
    TranslateTogglePin,
    TranslateHidePopup,
    ClipboardHoverPreviewShow { payload: Value },
    ClipboardHoverPreviewReady {
        req_seq: u64,
        item: Box<ClipboardHoverPreviewItem>,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    },
    ClipboardHoverPreviewHide,
    ClipboardHoverPreviewSetSuppressed { suppressed: bool },
    FileLocksmithShow { path: String },
    FileLocksmithClose,
    WindowStartPick,
    WindowCancelPick,
    QuickLookDispatch {
        rpc_id: u64,
        trace_id: Option<String>,
        method: String,
        payload: Value,
    },
    WindowManagerDispatch { method: String, payload: Value },
}

static UI_CMD_TX: OnceLock<Mutex<Option<Sender<OverlayUiCommand>>>> = OnceLock::new();
static MAIN_UI_THREAD_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// 注册 P3 主消息泵线程 ID，使后台 IPC 投递指令时可即时通过 `WM_NULL` 0ms 唤醒空闲睡眠。
pub fn register_main_ui_thread_id(tid: u32) {
    MAIN_UI_THREAD_ID.store(tid, std::sync::atomic::Ordering::Release);
}

/// 判定当前线程是否偏离已注册的 P3 主 UI 消息循环线程（用于防御工作线程误建无消息泵 HWND）。
pub fn is_off_main_ui_thread() -> bool {
    let main_tid = MAIN_UI_THREAD_ID.load(std::sync::atomic::Ordering::Acquire);
    if main_tid == 0 {
        return false;
    }
    let cur_tid = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
    cur_tid != main_tid
}

pub fn init_ui_command_channel() -> Receiver<OverlayUiCommand> {
    let (tx, rx) = mpsc::channel();
    let slot = UI_CMD_TX.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(tx);
    }
    rx
}

/// 唤醒正在等待消息的 P3 主消息泵线程。
pub fn wake_main_ui_thread() {
    let tid = MAIN_UI_THREAD_ID.load(std::sync::atomic::Ordering::Acquire);
    if tid != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                tid,
                windows::Win32::UI::WindowsAndMessaging::WM_NULL,
                windows::Win32::Foundation::WPARAM(0),
                windows::Win32::Foundation::LPARAM(0),
            );
        }
    }
}

#[allow(unused_imports)]
pub use crate::ipc_client::{
    current_resource_profile_budgets, current_resource_profile_snapshot,
    is_system_drive_rotational, overlay_compositor_idle_release_ms,
    register_resource_profile_hook, register_trim_memory_hook, take_trim_memory_requested,
};

pub fn push_ui_command(cmd: OverlayUiCommand) {
    if let Some(slot) = UI_CMD_TX.get()
        && let Ok(g) = slot.lock()
        && let Some(tx) = g.as_ref()
    {
        let _ = tx.send(cmd);
        wake_main_ui_thread();
    }
}

fn parse_rect(v: Option<&Value>, fallback: RectI) -> RectI {
    crate::ipc_dispatch_extras::parse_rect_with_fallback(v, fallback)
}

fn parse_optional_ltrb_or_xywh_rect(v: Option<&Value>) -> Option<RectI> {
    crate::ipc_dispatch_extras::parse_ltrb_or_xywh_rect_opt(v)
}

#[allow(dead_code)]
fn parse_ltrb_or_xywh_rect(v: Option<&Value>, fallback: RectI) -> RectI {
    parse_optional_ltrb_or_xywh_rect(v).unwrap_or(fallback)
}

#[allow(dead_code)]
fn parse_string_vec(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_gesture_visual_style_from_payload(payload: &Value) -> GestureTrailVisualStyle {
    let mut style = GestureTrailVisualStyle::default();
    if let Some(v) = payload.get("showTrail").and_then(Value::as_bool) {
        style.show_trail = v;
    }
    if let Some(v) = payload.get("showActionHint").and_then(Value::as_bool) {
        style.show_action_hint = v;
    }
    if let Some(v) = payload.get("fadeEnabled").and_then(Value::as_bool) {
        style.fade_enabled = v;
    }
    if let Some(v) = payload.get("hudPosition").and_then(Value::as_str) {
        style.hud_position = t3k_gesture::GestureHudPosition::parse(v);
    }
    if let Some(v) = payload.get("trailColorMode").and_then(Value::as_str) {
        style.trail_color_mode = if v.trim().eq_ignore_ascii_case("custom") {
            "custom".to_string()
        } else {
            "auto".to_string()
        };
    }
    if let Some(v) = payload.get("trailColor").and_then(Value::as_str)
        && !v.trim().is_empty()
    {
        style.trail_color_hex = v.trim().to_string();
    }
    if let Some(v) = payload.get("trailWidth").and_then(Value::as_f64) {
        style.line_width_dip = t3k_gesture::clamp_trail_width(v as f32);
    }
    if let Some(v) = payload.get("trailOutlineWidth").and_then(Value::as_f64) {
        style.outline_width_dip = t3k_gesture::clamp_trail_outline_width(v as f32);
    }
    style
}

fn query_cursor_pos_or(fallback: (i32, i32)) -> (i32, i32) {
    let mut pt = windows::Win32::Foundation::POINT::default();
    if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok() {
        (pt.x, pt.y)
    } else {
        fallback
    }
}

/// 严格按 §4.1 `(target, method)` 双维精准路由全部 33 个热键与全域命令。
pub fn dispatch_host_command(env: &HostEnvelope) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    let payload = &env.payload;

    // 1. 优先响应双向 RPC 查询 `("quicklook", "videoState")`
    if (target == "quicklook" && method == "videoState") || method == "quicklook.videoState" {
        let resp_payload = global_quicklook_host()
            .lock()
            .map(|g| g.video_state_json())
            .unwrap_or_else(|_| {
                json!({
                    "ok": true,
                    "playing": false,
                    "positionMs": 0,
                    "durationMs": 0,
                    "muted": false
                })
            });
        let resp = HostEnvelope {
            kind: "rpc_resp".to_string(),
            id: env.id,
            target: "quicklook".to_string(),
            method: "videoState".to_string(),
            payload: resp_payload,
            trace_id: env.trace_id.clone(),
        };
        let _ = OverlayIpcClient::global().send_raw_envelope(&resp);
        return;
    }

    // 2. 全局热键动作透传 (`hotkeyAction`)
    if method == "hotkeyAction" {
        let name = payload.get("name").and_then(|v| v.as_str()).unwrap_or("");
        dispatch_named_hotkey_from_host(name, payload);
        return;
    }

    // 3. 完整 `(target, method)` + 兼容点分 `method` 路由
    match (target, method) {
        ("capture", "start" | "triggerScreenshot") | (_, "capture.start" | "capture.triggerScreenshot") => {
            let mode = payload.get("mode").and_then(|v| v.as_str()).unwrap_or("");
            push_ui_command(OverlayUiCommand::ShowCaptureOverlay {
                is_recording: mode.eq_ignore_ascii_case("record"),
                is_ocr: mode.eq_ignore_ascii_case("ocr"),
            });
        }
        ("capture", "toggleRecording") | (_, "capture.toggleRecording") => {
            let scope = payload.get("scope").and_then(|v| v.as_str()).map(str::to_string);
            push_ui_command(OverlayUiCommand::CaptureToggleRecording { scope });
        }
        ("capture", "toggleQuickFullscreenRecording")
        | (_, "capture.toggleQuickFullscreenRecording") => {
            push_ui_command(OverlayUiCommand::CaptureToggleQuickFullscreenRecording);
        }
        ("recording", "startOverlay") | (_, "recording.startOverlay") => {
            let scope = payload.get("scope").and_then(|v| v.as_str()).map(str::to_string);
            push_ui_command(OverlayUiCommand::CaptureToggleRecording { scope });
        }
        ("capture", "cancel") | (_, "capture.cancel") => {
            push_ui_command(OverlayUiCommand::CancelCaptureOverlay);
        }
        ("capture", "switchToRecord") | (_, "capture.switchToRecord") => {
            push_ui_command(OverlayUiCommand::CaptureSwitchToRecord);
        }
        ("capture", "showHint") | (_, "capture.showHint") => {
            let combo = payload.get("combo").and_then(|v| v.as_str()).unwrap_or("Ctrl+F1").to_string();
            let desc = payload.get("desc").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::ShortcutHintShow { combo, desc });
        }
        ("capture", "hideMarquee") | (_, "capture.hideMarquee") => {
            push_ui_command(OverlayUiCommand::MarqueeHide);
        }
        ("capture", "editImageWithSidecar")
        | ("history", "editMarkup")
        | (_, "capture.editImageWithSidecar" | "history.editMarkup") => {
            push_ui_command(OverlayUiCommand::EditPinWithSidecar {
                payload: payload.clone(),
            });
        }
        ("capture", "pinImageFile" | "pinGifFile" | "pasteAsPin")
        | (_, "capture.pinImageFile" | "capture.pinGifFile" | "capture.pasteAsPin") => {
            push_ui_command(OverlayUiCommand::PinCreateOrPaste {
                payload: payload.clone(),
            });
        }
        ("capture", "toolbarConfigChanged") | (_, "capture.toolbarConfigChanged") => {
            push_ui_command(OverlayUiCommand::CaptureToolbarConfigChanged {
                payload: payload.clone(),
            });
        }
        ("capture", "showHistory") | (_, "capture.showHistory") => {
            push_ui_command(OverlayUiCommand::ShowCaptureOverlay { is_recording: false, is_ocr: false });
        }
        ("capture", "undoClosePin") | (_, "capture.undoClosePin") => {
            push_ui_command(OverlayUiCommand::PinUndoClose);
        }
        ("capture", "triggerOcr" | "startOcr" | "triggerActiveWindow" | "triggerFullscreen" | "triggerDelayed" | "triggerWithRegion" | "runRegionWorkflow" | "scrollCaptureE2eControl")
        | (_, "capture.triggerOcr" | "capture.startOcr" | "capture.triggerActiveWindow" | "capture.triggerFullscreen" | "capture.triggerDelayed" | "capture.triggerWithRegion" | "capture.runRegionWorkflow" | "capture.scrollCaptureE2eControl") => {
            push_ui_command(OverlayUiCommand::CaptureAction {
                action: method.to_string(),
                payload: payload.clone(),
            });
        }
        ("capture", "pinGroupControl") | (_, "capture.pinGroupControl") => {
            if payload.get("action").and_then(|v| v.as_str()) == Some("status") {
                return;
            }
            const KEYS: &[&str] = &[
                "createNewGroup", "autoGroupUngrouped", "arrangeGroup", "dissolveGroup",
                "closeGroup", "filterGroup", "arrangeAll", "toggleHideAll", "hideAll",
                "closeAll", "resetGroupMeta", "resetAllGroupMeta", "updateGroupMeta",
                "renameGroup", "recolorGroup", "setGroupBarMode",
            ];
            if KEYS.iter().any(|k| payload.get(*k).is_some()) {
                push_ui_command(OverlayUiCommand::PinGroupControl { payload: payload.clone() });
            }
        }

        ("pin", "createFromShm" | "pasteClipboard") | (_, "pin.createFromShm" | "pin.pasteClipboard") => {
            push_ui_command(OverlayUiCommand::PinCreateOrPaste {
                payload: payload.clone(),
            });
        }
        ("pin", "oleDrag") | (_, "pin.oleDrag") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            let format = payload.get("format").and_then(|v| v.as_str()).unwrap_or("png").to_string();
            push_ui_command(OverlayUiCommand::PinOleDrag { pin_id, format });
        }
        ("pin", "close") | (_, "pin.close") => {
            if let Some(pin_id) = payload.get("pinId").and_then(|v| v.as_u64()) {
                push_ui_command(OverlayUiCommand::PinClose { pin_id });
            }
        }
        ("pin", "closeAll") | (_, "pin.closeAll") => push_ui_command(OverlayUiCommand::PinCloseAll),
        ("pin", "toggleAll") | (_, "pin.toggleAll") => push_ui_command(OverlayUiCommand::PinToggleAll),
        ("pin", "hideAll") | (_, "pin.hideAll") => push_ui_command(OverlayUiCommand::PinHideAll),
        ("pin", "arrange") | (_, "pin.arrange") => push_ui_command(OverlayUiCommand::PinArrange),
        ("pin", "undoClose") | (_, "pin.undoClose") => push_ui_command(OverlayUiCommand::PinUndoClose),
        ("pin", "setOpacity") | (_, "pin.setOpacity") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            let opacity = payload.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            push_ui_command(OverlayUiCommand::PinSetOpacity { pin_id, opacity });
        }
        ("pin", "setZoom") | (_, "pin.setZoom") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            let zoom_scale = payload.get("zoomScale").and_then(|v| v.as_f64()).unwrap_or(1.0) as f32;
            push_ui_command(OverlayUiCommand::PinSetZoom { pin_id, zoom_scale });
        }
        ("pin", "setNote") | (_, "pin.setNote") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            let note = payload.get("noteText").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::PinSetNote { pin_id, note });
        }
        ("pin", "toggleClickThrough") | (_, "pin.toggleClickThrough") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            push_ui_command(OverlayUiCommand::PinToggleClickThrough { pin_id });
        }
        ("pin", "toggleLock") | (_, "pin.toggleLock") => {
            let pin_id = payload.get("pinId").and_then(|v| v.as_u64()).unwrap_or(0);
            push_ui_command(OverlayUiCommand::PinToggleLock { pin_id });
        }
        ("pin", "showGroupBar") | (_, "pin.showGroupBar") => {
            let gid = payload.get("groupId").and_then(|v| v.as_str()).unwrap_or("default").to_string();
            let color = payload.get("color").and_then(|v| v.as_str()).unwrap_or("#3b82f6").to_string();
            let rect = parse_rect(payload.get("rect"), RectI::new(100, 60, 320, 96));
            let count = payload.get("count").and_then(|v| v.as_u64()).unwrap_or(1) as usize;
            push_ui_command(OverlayUiCommand::PinGroupBar { group_id: gid, color, rect, count });
        }
        ("pin", "updateMetadata") | (_, "pin.updateMetadata") => {
            push_ui_command(OverlayUiCommand::PinUpdateMetadata {
                payload: payload.clone(),
            });
        }
        ("pin", "shmSynced") | (_, "pin.shmSynced") => {
            if let Some(name) = payload
                .get("stagingShmName")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
            {
                crate::capture::pin_windows::release_pin_staging_shm(name);
            }
        }
        ("i18n", "setLanguage" | "languageChanged")
        | ("general", "languageChanged")
        | ("ui", "languageChanged")
        | (
            _,
            "i18n.setLanguage"
                | "i18n.languageChanged"
                | "general.languageChanged"
                | "language:changed",
        ) => {
            let lang = payload
                .get("language")
                .or_else(|| payload.get("value"))
                .and_then(|v| v.as_str())
                .unwrap_or("auto")
                .to_string();
            crate::overlay_i18n::OverlayI18n::global().set_language(&lang);
            push_ui_command(OverlayUiCommand::SetLanguage { language: lang });
        }

        ("scroll", "start") | (_, "scroll.start") => {
            let rect = parse_rect(
                payload.get("rect").or_else(|| payload.get("frameRect")),
                RectI::new(200, 140, 820, 740),
            );
            let mode = parse_scroll_mode_str(payload.get("mode").and_then(|v| v.as_str()));
            push_ui_command(OverlayUiCommand::ScrollStart { rect, mode });
        }
        ("scroll", "stop") | (_, "scroll.stop") => push_ui_command(OverlayUiCommand::ScrollStop),
        ("scroll", "pushFrame") | (_, "scroll.pushFrame") => {
            push_ui_command(OverlayUiCommand::ScrollPushFrame);
        }
        ("scroll", "toggleDirection") | (_, "scroll.toggleDirection") => {
            push_ui_command(OverlayUiCommand::ScrollToggleDir);
        }
        ("scroll", "pause") | (_, "scroll.pause") => push_ui_command(OverlayUiCommand::ScrollPause),

        ("collage", "open") | (_, "collage.open") => {
            let mode = parse_collage_mode_str(payload.get("mode").and_then(|v| v.as_str()));
            let paths = extract_string_array(payload, &["imagePaths", "paths", "files", "images"]);
            push_ui_command(OverlayUiCommand::CollageOpen { mode, paths });
        }
        ("collage", "setMode") | (_, "collage.setMode") => {
            let mode = parse_collage_mode_str(payload.get("mode").and_then(|v| v.as_str()));
            push_ui_command(OverlayUiCommand::CollageSetMode { mode });
        }
        ("collage", "close") | (_, "collage.close") => push_ui_command(OverlayUiCommand::CollageClose),

        ("studio", "openPreview") | (_, "studio.openPreview") => {
            let path = payload
                .get("rawVideoPath")
                .or_else(|| payload.get("path"))
                .and_then(|v| v.as_str())
                .unwrap_or("recording.mp4")
                .to_string();
            let w = payload.get("width").and_then(|v| v.as_u64()).unwrap_or(1280) as u32;
            let h = payload.get("height").and_then(|v| v.as_u64()).unwrap_or(720) as u32;
            let fast_preview = payload
                .get("fastPreview")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            push_ui_command(OverlayUiCommand::StudioOpenPreview {
                path,
                w,
                h,
                fast_preview,
            });
        }
        ("studio", "closePreview") | (_, "studio.closePreview") => {
            push_ui_command(OverlayUiCommand::StudioClosePreview);
        }
        ("studio", "saveRecovery") | (_, "studio.saveRecovery") => {
            let dir = payload.get("dir").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::StudioSaveRecovery { dir });
        }
        ("studio", "restoreRecovery") | (_, "studio.restoreRecovery") => {
            let dir = payload.get("dir").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::StudioRestoreRecovery { dir });
        }
        ("studio", "exportProgress") | (_, "studio.exportProgress") => {
            let progress01 = payload.get("progress01").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let state = payload.get("state").and_then(|v| v.as_str()).unwrap_or("running").to_string();
            let error = payload.get("error").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::StudioExportProgress {
                progress01,
                state,
                error,
            });
        }

        ("recording", "start" | "countdown") | (_, "recording.start" | "recording.countdown") => {
            let sid = payload.get("sessionId").and_then(|v| v.as_str()).unwrap_or("rec_1").to_string();
            let rect = parse_rect(payload.get("rect"), RectI::new(120, 120, 1280, 820));
            let countdown = payload.get("countdownSec").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
            push_ui_command(OverlayUiCommand::RecordingStart {
                session_id: sid,
                rect,
                countdown,
            });
        }
        ("recording", "stop") | (_, "recording.stop") => push_ui_command(OverlayUiCommand::RecordingStop),
        ("recording", "pause" | "resume") | (_, "recording.pause" | "recording.resume") => {
            push_ui_command(OverlayUiCommand::RecordingPauseToggle);
        }
        ("recording", "updateTimer") | (_, "recording.updateTimer") => {
            let elapsed_ms = payload.get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0);
            let mic = payload.get("micLevel").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            let sys = payload.get("sysLevel").and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
            push_ui_command(OverlayUiCommand::RecordingUpdateTimer { elapsed_ms, mic, sys });
        }
        ("recording", "keycastToggle") | (_, "recording.keycastToggle") => {
            let enabled = payload.get("enabled").and_then(|v| v.as_bool());
            push_ui_command(OverlayUiCommand::RecordingKeycastToggle { enabled });
        }

        ("ocr", "resultReady") | (_, "ocr.resultReady") => {
            push_ui_command(OverlayUiCommand::OcrResultReady {
                payload: payload.clone(),
            });
        }
        ("ocr", "showResult" | "openResultWindow")
        | (_, "ocr.showResult" | "ocr.openResultWindow") => {
            let parsed = parse_ocr_show_result_payload(payload);
            push_ui_command(OverlayUiCommand::OcrShowResult {
                data: Box::new(parsed),
            });
        }
        ("ocr", "closeResult" | "closeResultWindow")
        | (_, "ocr.closeResult" | "ocr.closeResultWindow") => {
            push_ui_command(OverlayUiCommand::OcrCloseResult);
        }
        ("ocr", "selectResultRange") | (_, "ocr.selectResultRange") => {
            let start_line = payload.get("startLine").and_then(Value::as_u64).unwrap_or(0) as usize;
            let start_col = payload.get("startCol").and_then(Value::as_u64).unwrap_or(0) as usize;
            let end_line = payload
                .get("endLine")
                .and_then(Value::as_u64)
                .unwrap_or(start_line as u64) as usize;
            let end_col = payload
                .get("endCol")
                .and_then(Value::as_u64)
                .unwrap_or(start_col as u64) as usize;
            push_ui_command(OverlayUiCommand::OcrSelectResultRange {
                start_line,
                start_col,
                end_line,
                end_col,
            });
        }
        ("ocr", "setViewMode") | (_, "ocr.setViewMode") => {
            let mode = match payload.get("mode").and_then(|v| v.as_str()) {
                Some("inPlace") => OcrViewMode::InPlace,
                Some("text") => OcrViewMode::Text,
                _ => OcrViewMode::Split,
            };
            let inplace_style = match payload.get("inplaceStyle").and_then(|v| v.as_str()) {
                Some("clean" | "cleanLayout") => Some(OcrInPlaceStyle::CleanLayout),
                Some("overlay") => Some(OcrInPlaceStyle::Overlay),
                _ => None,
            };
            push_ui_command(OverlayUiCommand::OcrSetViewMode { mode, inplace_style });
        }
        ("ocr", "replaceText") | (_, "ocr.replaceText") => {
            let query = payload.get("query").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let replacement = payload.get("replacement").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::OcrReplaceText { query, replacement });
        }
        ("ocr", "showTransient") | (_, "ocr.showTransient") => {
            push_ui_command(OverlayUiCommand::OcrShowTransient {
                payload: payload.clone(),
            });
        }
        ("ocr", "hideTransient") | (_, "ocr.hideTransient") => push_ui_command(OverlayUiCommand::OcrHideTransient),

        ("toast", "show") | (_, "toast.show") => {
            let text = payload.get("text").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let duration_ms = payload.get("durationMs").or_else(|| payload.get("holdMs")).and_then(Value::as_u64);
            if !text.is_empty() {
                push_ui_command(OverlayUiCommand::ShowToast { text, duration_ms });
            }
        }
        ("pasteQueue", "show" | "update") | (_, "pasteQueue.show" | "pasteQueue.update") => {
            push_ui_command(OverlayUiCommand::PasteQueueUpdateJson {
                payload: payload.clone(),
            });
        }
        ("pasteQueue", "hide") | (_, "pasteQueue.hide") => push_ui_command(OverlayUiCommand::PasteQueueHide),

        ("keycast", "pushKey") | (_, "keycast.pushKey") => {
            push_ui_command(OverlayUiCommand::KeycastPushKey { payload: payload.clone() });
        }
        ("keycast", "updateSettings") | (_, "keycast.updateSettings") => {
            push_ui_command(OverlayUiCommand::KeycastUpdateSettings { payload: payload.clone() });
        }
        ("keycast", "previewPosition") | (_, "keycast.previewPosition") => {
            push_ui_command(OverlayUiCommand::KeycastPreviewPosition { payload: payload.clone() });
        }
        ("keycast", "trigger") | (_, "keycast.trigger") => {
            push_ui_command(OverlayUiCommand::KeycastTrigger { payload: payload.clone() });
        }
        ("keycast", "setDockingRegion") | (_, "keycast.setDockingRegion") => {
            push_ui_command(OverlayUiCommand::KeycastSetDockingRegion { payload: payload.clone() });
        }
        ("keycast", "clear") | (_, "keycast.clear") => push_ui_command(OverlayUiCommand::KeycastClear),
        ("keycast", "toggle") | (_, "keycast.toggle") => push_ui_command(OverlayUiCommand::KeycastToggle),

        ("spotlight", "toggle") | (_, "spotlight.toggle") => {
            if let Some(settings) = payload.get("spotlightSettings").cloned().or_else(|| {
                (payload.get("doubleCtrlMode").is_some()
                    || payload.get("mode").is_some()
                    || payload.get("zoomFactor").is_some())
                .then(|| payload.clone())
            }) {
                push_ui_command(OverlayUiCommand::SpotlightUpdateSettings { payload: settings });
            }
            push_ui_command(OverlayUiCommand::SpotlightToggle);
        }
        ("spotlight", "updateSettings") | (_, "spotlight.updateSettings") => {
            push_ui_command(OverlayUiCommand::SpotlightUpdateSettings {
                payload: payload.clone(),
            });
        }
        ("spotlight", "show") | (_, "spotlight.show") => {
            if payload.get("doubleCtrlMode").is_some()
                || payload.get("mode").is_some()
                || payload.get("radius").is_some()
                || payload.get("dimOpacity").is_some()
                || payload.get("zoomFactor").is_some()
            {
                push_ui_command(OverlayUiCommand::SpotlightUpdateSettings {
                    payload: payload.clone(),
                });
            }
            let fallback = query_cursor_pos_or((960, 540));
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.0);
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.1);
            push_ui_command(OverlayUiCommand::SpotlightShow { x, y });
        }
        ("spotlight", "hide") | (_, "spotlight.hide") => push_ui_command(OverlayUiCommand::SpotlightHide),
        ("spotlight", "cinemaZoom") | (_, "spotlight.cinemaZoom") => {
            let zoom = payload.get("zoom").and_then(|v| v.as_f64()).unwrap_or(2.0) as f32;
            push_ui_command(OverlayUiCommand::CinemaZoom { zoom });
        }

        ("annotator" | "screenAnnotator", "toggle")
        | (_, "annotator.toggle" | "screenAnnotator.toggle") => {
            if let Some(settings) = payload.get("annotatorSettings").cloned() {
                push_ui_command(OverlayUiCommand::AnnotatorUpdateSettings { payload: settings });
            }
            push_ui_command(OverlayUiCommand::AnnotatorToggle);
        }
        ("annotator" | "screenAnnotator", "updateSettings")
        | (_, "annotator.updateSettings" | "screenAnnotator.updateSettings") => {
            push_ui_command(OverlayUiCommand::AnnotatorUpdateSettings {
                payload: payload.clone(),
            });
        }
        ("annotator" | "screenAnnotator", "clear")
        | (_, "annotator.clear" | "screenAnnotator.clear") => {
            push_ui_command(OverlayUiCommand::AnnotatorClear);
        }
        ("annotator" | "screenAnnotator", "setTool")
        | (_, "annotator.setTool" | "screenAnnotator.setTool") => {
            if payload.get("tool").and_then(|v| v.as_str()) == Some("laser") {
                push_ui_command(OverlayUiCommand::AnnotatorSelectLaser);
            } else {
                let tool = match payload.get("tool").and_then(|v| v.as_str()) {
                    Some("arrow") => AnnotatorTool::Arrow,
                    Some("rect") => AnnotatorTool::Rect,
                    Some("ellipse") => AnnotatorTool::Ellipse,
                    Some("line") => AnnotatorTool::Line,
                    Some("highlighter") => AnnotatorTool::Highlighter,
                    Some("text") => AnnotatorTool::Text,
                    Some("eraser") => AnnotatorTool::Eraser,
                    _ => AnnotatorTool::Pen,
                };
                push_ui_command(OverlayUiCommand::AnnotatorSetTool { tool });
            }
        }

        ("gesture", "configure") | (_, "gesture.configure") => {
            let style = parse_gesture_visual_style_from_payload(payload);
            let keep_warm = payload
                .get("keepWarm")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            GestureRenderEngine::global().send(GestureRenderCmd::Configure { style, keep_warm });
        }
        ("gesture", "trailBegin") | (_, "gesture.trailBegin") => {
            let pts: Vec<TrackPoint> = payload
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let pair = p.as_array()?;
                            Some(TrackPoint {
                                x: pair.first()?.as_i64()? as i32,
                                y: pair.get(1)?.as_i64()? as i32,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let epoch = payload.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
            let code = payload.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let hud_label = payload.get("hudLabel").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let recognized = payload
                .get("recognized")
                .and_then(|v| v.as_bool())
                .unwrap_or(!hud_label.trim().is_empty());
            let has_style_fields = payload.get("trailWidth").is_some()
                || payload.get("trailColorMode").is_some()
                || payload.get("hudPosition").is_some()
                || payload.get("showTrail").is_some()
                || payload.get("showActionHint").is_some();
            let style_override = has_style_fields.then(|| parse_gesture_visual_style_from_payload(payload));
            // 零主循环排队：从高优管道读线程直投独立 MMCSS + DComp 手势渲染线程！
            GestureRenderEngine::global().send(GestureRenderCmd::Begin {
                epoch,
                points: pts,
                code,
                hud_label,
                recognized,
                style_override,
            });
        }
        ("gesture", "trailPoint") | (_, "gesture.trailPoint") => {
            let pts: Vec<TrackPoint> = payload
                .get("points")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|p| {
                            let pair = p.as_array()?;
                            Some(TrackPoint {
                                x: pair.first()?.as_i64()? as i32,
                                y: pair.get(1)?.as_i64()? as i32,
                            })
                        })
                        .collect()
                })
                .unwrap_or_default();
            let epoch = payload.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
            let code = payload.get("code").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let hud_label = payload.get("hudLabel").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let recognized = payload.get("recognized").and_then(|v| v.as_bool()).unwrap_or(false);
            let cancelled = payload.get("cancelled").and_then(|v| v.as_bool()).unwrap_or(false);
            GestureRenderEngine::global().send(GestureRenderCmd::Points {
                epoch,
                points: pts,
                code,
                hud_label,
                recognized,
                cancelled,
            });
        }
        ("gesture", "trailEnd") | (_, "gesture.trailEnd") => {
            let epoch = payload.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
            let code = payload
                .get("code")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let hud_label = payload
                .get("hudLabel")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let recognized = payload.get("recognized").and_then(|v| v.as_bool()).unwrap_or(true);
            let cancelled = payload.get("cancelled").and_then(|v| v.as_bool()).unwrap_or(false);
            let fade_enabled = payload
                .get("fadeEnabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            GestureRenderEngine::global().send(GestureRenderCmd::End {
                epoch,
                code,
                hud_label,
                recognized,
                cancelled,
                fade_enabled,
            });
        }
        ("gesture", "trailHideImmediate") | (_, "gesture.trailHideImmediate") => {
            let epoch = payload.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
            GestureRenderEngine::global().hide_immediate_and_sync(epoch, 80);
        }
        ("gesture", "trailCancel" | "clear" | "hide")
        | (_, "gesture.trailCancel" | "gesture.clear" | "gesture.hide") => {
            let epoch = payload.get("epoch").and_then(|v| v.as_u64()).unwrap_or(0);
            GestureRenderEngine::global().send(GestureRenderCmd::Cancel { epoch });
        }
        ("gesture", "standaloneToast" | "showStandaloneToast")
        | (_, "gesture.standaloneToast" | "gesture.showStandaloneToast") => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if !text.trim().is_empty() {
                let icon = payload
                    .get("icon")
                    .and_then(Value::as_str)
                    .map(StandaloneToastIcon::from_key)
                    .unwrap_or(StandaloneToastIcon::None);
                let hold_ms = payload
                    .get("holdMs")
                    .or_else(|| payload.get("durationMs"))
                    .and_then(Value::as_u64)
                    .unwrap_or(900) as u32;
                let fade_out_ms = payload
                    .get("fadeOutMs")
                    .and_then(Value::as_u64)
                    .unwrap_or(280) as u32;
                GestureRenderEngine::global().show_standalone_toast(text, icon, hold_ms, fade_out_ms);
            }
        }
        ("gesture", "setScreenRecordBanner") | (_, "gesture.setScreenRecordBanner") => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("bannerText"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            GestureRenderEngine::global().set_screen_record_banner(text);
        }
        ("gesture", "finishScreenRecordBanner") | (_, "gesture.finishScreenRecordBanner") => {
            let label = payload
                .get("capturedLabel")
                .or_else(|| payload.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            GestureRenderEngine::global().finish_screen_record_banner(label);
        }
        ("gesture", "clearTrailForScreenRecord") | (_, "gesture.clearTrailForScreenRecord") => {
            GestureRenderEngine::global().clear_trail_for_screen_record();
        }
        ("gesture", "hotZoneShow") | (_, "gesture.hotZoneShow") => {
            let zstr = payload.get("zone").and_then(|v| v.as_str()).unwrap_or("topRight");
            let zone = HotZone::from_key(zstr).unwrap_or(HotZone::TopRight);
            let monitor_rect = parse_optional_ltrb_or_xywh_rect(payload.get("monitorRect"));
            let dpi_scale = payload.get("dpiScale").and_then(Value::as_f64).map(|v| v as f32);
            push_ui_command(OverlayUiCommand::HotZoneShow {
                zone,
                monitor_rect,
                dpi_scale,
            });
        }
        ("gesture", "hotZoneProgress") | (_, "gesture.hotZoneProgress") => {
            let progress = payload
                .get("progress")
                .or_else(|| payload.get("dwellProgress"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32;
            push_ui_command(OverlayUiCommand::HotZoneProgress { progress });
        }
        ("gesture", "hotZonePulse") | (_, "gesture.hotZonePulse") => {
            push_ui_command(OverlayUiCommand::HotZonePulse);
        }
        ("gesture", "hotZoneHide") | (_, "gesture.hotZoneHide") => push_ui_command(OverlayUiCommand::HotZoneHide),

        ("dialog", "showRibbon") | (_, "dialog.showRibbon") => {
            push_ui_command(OverlayUiCommand::DialogRibbonShow {
                payload: payload.clone(),
            });
        }
        ("dialog", "hideRibbon") | (_, "dialog.hideRibbon") => push_ui_command(OverlayUiCommand::DialogRibbonHide),
        ("dialog", "toggleInlineSearch") | (_, "dialog.toggleInlineSearch") => {
            push_ui_command(OverlayUiCommand::DialogToggleInlineSearch);
        }
        ("dialog", "openInlineSearchWithText") | (_, "dialog.openInlineSearchWithText") => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("initialText"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            push_ui_command(OverlayUiCommand::DialogOpenInlineSearchWithText { text });
        }

        ("translate", "showQuickPopup") | (_, "translate.showQuickPopup") => {
            let source = payload
                .get("sourceText")
                .or_else(|| payload.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mode = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let converted = payload
                .get("convertedText")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let translated_raw = payload
                .get("translatedText")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let zh_convert_dir = payload
                .get("zhConvertDirection")
                .or_else(|| payload.get("direction"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            let is_zh_convert = mode.eq_ignore_ascii_case("zh_convert") || !zh_convert_dir.is_empty();
            let translated = if is_zh_convert && !converted.is_empty() {
                converted
            } else {
                translated_raw
            };
            let to_traditional = payload.get("toTraditional").and_then(|v| v.as_bool());
            let from_clipboard = payload
                .get("fromClipboard")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let fallback = query_cursor_pos_or((480, 320));
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.0);
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.1);
            push_ui_command(OverlayUiCommand::TranslateShowPopup {
                source,
                translated,
                zh_convert_dir,
                is_zh_convert,
                to_traditional,
                from_clipboard,
                x,
                y,
            });
        }
        ("translate", "selectionOrb" | "showSelectionOrb")
        | (_, "translate.selectionOrb" | "translate.showSelectionOrb") => {
            let text = payload
                .get("text")
                .or_else(|| payload.get("selectedText"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let fallback = query_cursor_pos_or((480, 320));
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.0);
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(fallback.1);
            push_ui_command(OverlayUiCommand::TranslateSelectionOrb { text, x, y });
        }
        ("translate", "hideSelectionOrb") | (_, "translate.hideSelectionOrb") => {
            push_ui_command(OverlayUiCommand::TranslateHideOrb);
        }
        ("translate", "togglePin") | (_, "translate.togglePin") => {
            push_ui_command(OverlayUiCommand::TranslateTogglePin);
        }
        ("translate", "hideQuickPopup" | "stopTts" | "speakTts")
        | (_, "translate.hideQuickPopup" | "translate.stopTts" | "translate.speakTts") => {
            if method.ends_with("hideQuickPopup") {
                push_ui_command(OverlayUiCommand::TranslateHidePopup);
            }
        }

        ("clipboard", "hoverPreviewShow") | (_, "clipboard.hoverPreviewShow") => {
            push_ui_command(OverlayUiCommand::ClipboardHoverPreviewShow {
                payload: payload.clone(),
            });
        }
        ("clipboard", "hoverPreviewHide") | (_, "clipboard.hoverPreviewHide") => {
            push_ui_command(OverlayUiCommand::ClipboardHoverPreviewHide);
        }
        ("clipboard", "hoverPreviewSetSuppressed")
        | (_, "clipboard.hoverPreviewSetSuppressed") => {
            let suppressed = payload
                .get("suppressed")
                .or_else(|| payload.get("value"))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            push_ui_command(OverlayUiCommand::ClipboardHoverPreviewSetSuppressed { suppressed });
        }

        ("fileLocksmith", "show" | "open") | (_, "fileLocksmith.show" | "fileLocksmith.open") => {
            let path = payload.get("path").and_then(|v| v.as_str()).unwrap_or("").to_string();
            push_ui_command(OverlayUiCommand::FileLocksmithShow { path });
        }
        ("fileLocksmith", "close") | (_, "fileLocksmith.close") => {
            push_ui_command(OverlayUiCommand::FileLocksmithClose);
        }

        ("window", "startScreenPick") | (_, "window.startScreenPick") => {
            push_ui_command(OverlayUiCommand::WindowStartPick);
        }
        ("window", "cancelScreenPick") | (_, "window.cancelScreenPick") => {
            push_ui_command(OverlayUiCommand::WindowCancelPick);
        }
        ("window", "execAction")
        | ("windowManager" | "quickSwitch" | "snapZones" | "focusBorder" | "layoutHub" | "workspaceHub", _) => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: method.to_string(),
                payload: payload.clone(),
            });
        }

        ("quicklook", _)
        | (
            _,
            "quicklook.open"
                | "quicklook.close"
                | "quicklook.videoPlay"
                | "quicklook.videoPause"
                | "quicklook.setOfficeViewModeForHwnd"
                | "quicklook.syncNativeHostRect"
                | "quicklook.videoStart"
                | "quicklook.videoControl"
                | "quicklook.openExternal",
        ) => {
            push_ui_command(OverlayUiCommand::QuickLookDispatch {
                rpc_id: env.id,
                trace_id: env.trace_id.clone(),
                method: method.to_string(),
                payload: payload.clone(),
            });
        }
        _ => {}
    }
}

fn dispatch_named_hotkey_from_host(name: &str, payload: &Value) {
    match name {
        "Screenshot"
        | "Repeat Last Capture"
        | "Delayed Capture"
        | "Quick Fullscreen Capture"
        | "Quick Window Capture" => {
            push_ui_command(OverlayUiCommand::ShowCaptureOverlay { is_recording: false, is_ocr: false });
        }
        "OCR" => {
            push_ui_command(OverlayUiCommand::ShowCaptureOverlay { is_recording: false, is_ocr: true });
        }
        _ if name.starts_with("Quick Region Capture") => {
            push_ui_command(OverlayUiCommand::MarqueeShow {
                rect: RectI::new(240, 180, 640, 480),
                label: name.to_string(),
            });
        }
        "Record" => {
            push_ui_command(OverlayUiCommand::CaptureToggleRecording { scope: None });
        }
        "Quick Fullscreen Record" => {
            push_ui_command(OverlayUiCommand::CaptureToggleQuickFullscreenRecording);
        }
        "Record Pause" => push_ui_command(OverlayUiCommand::RecordingPauseToggle),
        "Record Stop" => push_ui_command(OverlayUiCommand::RecordingStop),
        "Record Snapshot" => push_ui_command(OverlayUiCommand::RecordingSnapshot),
        "Record Toggle Mic" | "Mute Microphone" => push_ui_command(OverlayUiCommand::RecordingToggleMic),
        "Record Toggle SysAudio" | "Mute System Audio" => {
            push_ui_command(OverlayUiCommand::RecordingToggleSys);
        }
        "Pin From Clipboard" | "Pin Paste" => {
            push_ui_command(OverlayUiCommand::PinCreateOrPaste {
                payload: payload.clone(),
            });
        }
        "Pin Toggle All" | "Pin Toggle" => push_ui_command(OverlayUiCommand::PinToggleAll),
        "Pin Hide All" => push_ui_command(OverlayUiCommand::PinHideAll),
        "Pin Arrange" => push_ui_command(OverlayUiCommand::PinArrange),
        "Pin Undo Close" => push_ui_command(OverlayUiCommand::PinUndoClose),
        "Capture Scroll" => {
            let rect = RectI::new(220, 140, 820, 720);
            push_ui_command(OverlayUiCommand::ScrollStart {
                rect,
                mode: ScrollOverlayMode::Vertical1D,
            });
        }
        "Quick Translate"
        | "Quick Screen Translate"
        | "Translate Selection"
        | "Translate In-Place"
        | "QuickTranslateZhConvert" => {
            let mut cursor_pt = windows::Win32::Foundation::POINT { x: 560, y: 360 };
            unsafe {
                let _ = windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor_pt);
            }
            let x = payload
                .get("x")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(cursor_pt.x);
            let y = payload
                .get("y")
                .and_then(|v| v.as_i64())
                .map(|v| v as i32)
                .unwrap_or(cursor_pt.y);
            let src = payload
                .get("sourceText")
                .or_else(|| payload.get("text"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let mode = payload
                .get("mode")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let converted = payload
                .get("convertedText")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let translated_raw = payload
                .get("translatedText")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let zh_convert_dir = payload
                .get("zhConvertDirection")
                .or_else(|| payload.get("direction"))
                .and_then(|v| v.as_str())
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| {
                    if name == "QuickTranslateZhConvert" || mode.eq_ignore_ascii_case("zh_convert") {
                        "auto".to_string()
                    } else {
                        String::new()
                    }
                });
            let is_zh_convert = name == "QuickTranslateZhConvert"
                || mode.eq_ignore_ascii_case("zh_convert")
                || !zh_convert_dir.is_empty();
            let translated = if is_zh_convert && !converted.is_empty() {
                converted
            } else {
                translated_raw
            };
            let to_traditional = payload.get("toTraditional").and_then(|v| v.as_bool());
            let from_clipboard = payload
                .get("fromClipboard")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            push_ui_command(OverlayUiCommand::TranslateShowPopup {
                source: src,
                translated,
                zh_convert_dir,
                is_zh_convert,
                to_traditional,
                from_clipboard,
                x,
                y,
            });
        }
        "Spotlight Toggle" | "Toggle Spotlight" => {
            if let Some(settings) = payload.get("spotlightSettings").cloned() {
                push_ui_command(OverlayUiCommand::SpotlightUpdateSettings { payload: settings });
            }
            push_ui_command(OverlayUiCommand::SpotlightToggle);
        }
        "Annotator Toggle" | "Screen Annotator" | "Toggle Screen Annotator" => {
            if let Some(settings) = payload.get("annotatorSettings").cloned() {
                push_ui_command(OverlayUiCommand::AnnotatorUpdateSettings { payload: settings });
            }
            push_ui_command(OverlayUiCommand::AnnotatorToggle);
        }
        "Keycast Toggle" | "Toggle Keycast" => {
            push_ui_command(OverlayUiCommand::KeycastToggle);
        }
        "Quick Switch" => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: "toggleQuickSwitch".to_string(),
                payload: payload.clone(),
            });
        }
        "Snap Zones Toggle" => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: "showSnapZones".to_string(),
                payload: payload.clone(),
            });
        }
        "Layout Hub" => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: "openLayoutHub".to_string(),
                payload: payload.clone(),
            });
        }
        "Workspace Hub" => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: "openWorkspaceHub".to_string(),
                payload: payload.clone(),
            });
        }
        "Always On Top Toggle" => {
            push_ui_command(OverlayUiCommand::WindowManagerDispatch {
                method: "Always On Top Toggle".to_string(),
                payload: payload.clone(),
            });
        }
        "Paste Queue Next" | "Toggle Paste Queue Recording" | "Paste Queue Auto-Fill Tab" => {
            let snap = PasteQueueSnapshot {
                active: true,
                recording: name == "Toggle Paste Queue Recording",
                auto_filling: name == "Paste Queue Auto-Fill Tab",
                next_preview_text: name.to_string(),
                ..Default::default()
            };
            push_ui_command(OverlayUiCommand::PasteQueueShow { snapshot: snap });
        }
        "Window Pick" => push_ui_command(OverlayUiCommand::WindowStartPick),
        _ => {}
    }
}

pub fn process_ui_command_on_main_thread(cmd: OverlayUiCommand) {
    let work = query_primary_work_area();
    match cmd {
        OverlayUiCommand::ShowCaptureOverlay { is_recording, is_ocr } => {
            if let Ok(mut t) = global_toast_overlay().lock() { t.set_capture_active(true); }
            if let Ok(mut pq) = global_paste_queue_overlay().lock() { pq.set_capture_active(true); }
            if let Err(err) = show_capture_overlay_live_for_role(is_recording, is_ocr) {
                t3k_warn!("P3 Overlay display failed: {err}");
            }
            let active = crate::capture::live_window::is_capture_overlay_active();
            if let Ok(mut t) = global_toast_overlay().lock() { t.set_capture_active(active); }
            if let Ok(mut pq) = global_paste_queue_overlay().lock() { pq.set_capture_active(active); }
        }
        OverlayUiCommand::CaptureToggleRecording { scope } => {
            if crate::studio_ocr::recording_indicator::is_recording_active() {
                crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
                let _ = stop_recording_and_hide();
            } else if let Err(err) = crate::capture::live_window::show_recording_overlay_with_scope(scope.as_deref()) {
                t3k_warn!("P3 Recording overlay display failed: {err}");
            }
        }
        OverlayUiCommand::CaptureToggleQuickFullscreenRecording => {
            crate::capture::live_window::toolbar_dispatch::toggle_quick_fullscreen_recording_live();
        }
        OverlayUiCommand::CancelCaptureOverlay => {
            hide_capture_overlay_live();
            if let Ok(mut t) = global_toast_overlay().lock() {
                t.set_capture_active(false);
            }
            if let Ok(mut pq) = global_paste_queue_overlay().lock() {
                pq.set_capture_active(false);
            }
        }
        OverlayUiCommand::CaptureSwitchToRecord => {
            let _ = switch_capture_to_recording_live();
        }
        OverlayUiCommand::CaptureToolbarConfigChanged { payload } => {
            handle_ipc_toolbar_config_changed(&payload);
        }
        OverlayUiCommand::EditPinWithSidecar { payload } => {
            let resolved = crate::ipc_dispatch_extras::resolve_edit_markup_payload(&payload);
            handle_ipc_edit_image_with_sidecar(&resolved);
        }
        OverlayUiCommand::PinCreateOrPaste { payload } => {
            if let Err(err) = create_pin_from_shm_or_clipboard(&payload) {
                t3k_warn!("P3 create_pin_from_shm_or_clipboard skipped: {err}");
            }
        }
        OverlayUiCommand::PinOleDrag { pin_id, format } => {
            let _ = start_pin_ole_drag_via_worker(pin_id, &format);
        }
        OverlayUiCommand::PinClose { pin_id } => {
            let _ = close_pin_window(pin_id);
        }
        OverlayUiCommand::PinCloseAll => close_all_pins(),
        OverlayUiCommand::PinToggleAll => toggle_all_pins_visibility(),
        OverlayUiCommand::PinHideAll => hide_all_pins(),
        OverlayUiCommand::PinArrange => arrange_all_pins(),
        OverlayUiCommand::PinUndoClose => {
            let _ = undo_close_last_pin();
        }
        OverlayUiCommand::PinSetOpacity { pin_id, opacity } => set_pin_opacity(pin_id, opacity),
        OverlayUiCommand::PinSetZoom { pin_id, zoom_scale } => set_pin_zoom(pin_id, zoom_scale),
        OverlayUiCommand::PinSetNote { pin_id, note } => set_pin_note(pin_id, note),
        OverlayUiCommand::PinToggleClickThrough { pin_id } => toggle_pin_click_through(pin_id),
        OverlayUiCommand::PinToggleLock { pin_id } => toggle_pin_lock(pin_id),
        OverlayUiCommand::PinGroupBar { group_id, color, rect, count } => {
            show_group_bar(&group_id, &color, rect, count);
        }
        OverlayUiCommand::PinGroupControl { payload } => {
            crate::capture::pin_windows::dispatch_ipc_pin_group_control_on_main_thread(&payload);
        }
        OverlayUiCommand::CaptureAction { action, payload } => {
            crate::capture::pin_windows::dispatch_ipc_capture_action_on_main_thread(&action, &payload);
        }
        OverlayUiCommand::PinUpdateMetadata { payload } => {
            if let Some(pin_id) = payload.get("pinId").and_then(|v| v.as_u64()) {
                if let Some(opacity) = payload.get("opacity").and_then(|v| v.as_f64()) {
                    set_pin_opacity(pin_id, opacity as f32);
                }
                if let Some(zoom) = payload.get("zoomScale").and_then(|v| v.as_f64()) {
                    set_pin_zoom(pin_id, zoom as f32);
                }
                if let Some(note) = payload.get("noteText").and_then(|v| v.as_str()) {
                    set_pin_note(pin_id, note.to_string());
                }
            }
        }
        OverlayUiCommand::SetLanguage { language } => {
            crate::overlay_i18n::OverlayI18n::global().set_language(&language);
        }
        OverlayUiCommand::ScrollStart { rect, mode } => {
            let _ = start_scroll_capture_live(rect, mode);
        }
        OverlayUiCommand::ScrollStop => stop_scroll_capture_live(),
        OverlayUiCommand::ScrollPushFrame => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock()
                && g.visible
                && let Some(frame) = capture_virtual_screen_bgra(g.capture_frame_rect)
            {
                let _ = g.push_frame(&frame);
            }
        }
        OverlayUiCommand::ScrollToggleDir => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.toggle_mode();
            }
        }
        OverlayUiCommand::ScrollPause => {
            if let Ok(mut g) = ScrollCaptureOverlay::global().lock() {
                g.toggle_pause();
            }
        }
        OverlayUiCommand::CollageOpen { mode, paths } => {
            let mut tiles: Vec<ImageBuf> = paths.iter().filter_map(|p| decode_image_file_wic(p)).collect();
            if tiles.is_empty()
                && let Some(sample) = ImageBuf::new_zeroed(320, 240, PixelFormat::Bgra8Straight)
            {
                tiles.push(sample);
            }
            crate::capture::collage_editor::open_collage_editor_unlocked(tiles, mode);
        }
        OverlayUiCommand::CollageSetMode { mode } => {
            crate::capture::collage_editor::set_collage_editor_mode_unlocked(mode);
        }
        OverlayUiCommand::CollageClose => {
            crate::capture::collage_editor::close_collage_editor_unlocked();
        }
        OverlayUiCommand::StudioOpenPreview {
            path,
            w,
            h,
            fast_preview,
        } => {
            crate::studio_ocr::studio_preview::open_studio_session_unlocked(
                path,
                w,
                h,
                fast_preview,
                None,
            );
        }
        OverlayUiCommand::StudioClosePreview => {
            if let Ok(mut g) = global_studio_preview().lock() {
                g.close_window();
            }
        }
        OverlayUiCommand::StudioSaveRecovery { dir } => {
            if !dir.is_empty()
                && let Ok(g) = global_studio_preview().lock()
            {
                let _ = g.save_recovery_snapshot(std::path::Path::new(&dir));
            }
        }
        OverlayUiCommand::StudioRestoreRecovery { dir } => {
            if !dir.is_empty()
                && let Ok(mut g) = global_studio_preview().lock()
            {
                let _ = g.evaluate_startup_recovery(std::path::Path::new(&dir));
            }
        }
        OverlayUiCommand::StudioExportProgress {
            progress01,
            state,
            error,
        } => {
            if let Ok(mut g) = global_studio_preview().lock() {
                let pct = (progress01.clamp(0.0, 1.0)) * 100.0;
                let norm_state = match state.as_str() {
                    "cancelled" | "canceled" => "canceled",
                    other => other,
                };
                let finished = match norm_state {
                    "done_ok" => Some((true, g.export_result_path.clone(), String::new())),
                    "done_fail" => Some((false, String::new(), error)),
                    "canceled" => Some((false, g.export_result_path.clone(), String::new())),
                    _ => None,
                };
                g.on_export_progress(pct, norm_state, finished);
            }
        }
        OverlayUiCommand::RecordingStart { session_id, rect, countdown } => {
            let rec_state = if countdown > 0 {
                RecordState::Countdown
            } else {
                RecordState::Recording
            };
            let _ = start_or_update_recording_indicator(
                session_id,
                rect,
                RecordScopeMode::Region,
                rec_state,
                countdown,
            );
        }
        OverlayUiCommand::RecordingStop => {
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
            let _ = stop_recording_and_hide();
        }
        OverlayUiCommand::RecordingSnapshot => {
            let _ = crate::studio_ocr::recording_indicator::take_recording_snapshot();
        }
        OverlayUiCommand::RecordingPauseToggle => {
            let _ = toggle_pause_recording();
        }
        OverlayUiCommand::RecordingUpdateTimer { elapsed_ms, mic, sys } => {
            update_recording_telemetry(elapsed_ms, mic, sys);
        }
        OverlayUiCommand::RecordingToggleMic => {
            let _ = toggle_mic_muted();
        }
        OverlayUiCommand::RecordingToggleSys => {
            let _ = toggle_sys_muted();
        }
        OverlayUiCommand::RecordingKeycastToggle { enabled } => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let active_work = query_active_monitor_work_area(work);
                let target_on = enabled.unwrap_or(!g.machine.settings().enabled);
                g.show_status_capsule(target_on, active_work);
            }
        }
        OverlayUiCommand::OcrShowResult { data } => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                let img = build_ocr_image_from_payload(
                    data.width,
                    data.height,
                    &data.image_path,
                    &data.image_base64,
                );
                let final_lines = if !data.lines.is_empty() {
                    data.lines
                } else if !data.text.is_empty() {
                    data.text
                        .lines()
                        .map(|ln| OcrResult {
                            text: ln.to_string(),
                            ..Default::default()
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                let page = OcrPageExtraction {
                    lines: final_lines,
                    active_engine: data.active_engine,
                    elapsed_ms: data.elapsed_ms,
                    ..Default::default()
                };
                let _ = g.open_with_extraction_extras(img, page, data.extras);
            }
        }
        OverlayUiCommand::OcrOpenDirect {
            image,
            page,
            extras,
            record_history,
        } => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                let _ = g.load_extraction_internal(*image, *page, *extras, record_history);
            }
        }
        OverlayUiCommand::OcrSelectResultRange {
            start_line,
            start_col,
            end_line,
            end_col,
        } => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                g.select_result_range(start_line, start_col, end_line, end_col);
            }
        }
        OverlayUiCommand::OcrSetViewMode { mode, inplace_style } => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                if let Some(st) = inplace_style {
                    g.set_inplace_style(st);
                }
                g.set_view_mode(mode);
            }
        }
        OverlayUiCommand::OcrReplaceText { query, replacement } => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                let _ = g.apply_search_replace(&query, &replacement);
            }
        }
        OverlayUiCommand::OcrCloseResult => {
            if let Ok(mut g) = global_ocr_result_window().lock() {
                g.close();
            }
        }
        OverlayUiCommand::OcrShowTransient { payload } => {
            let _ = TransientResultOverlay::global().spawn_overlay_from_ipc_payload(&payload);
        }
        OverlayUiCommand::OcrResultReady { payload } => {
            crate::ipc_dispatch_extras::dispatch_ocr_result_ready_on_main_thread(&payload);
        }
        OverlayUiCommand::OcrHideTransient => TransientResultOverlay::global().close_all(),
        OverlayUiCommand::ShowToast { text, duration_ms } => {
            let cursor = query_cursor_pos_or((work.left + work.width() / 2, work.top + work.height() / 2));
            let toast_work = crate::overlays::shared_ui::query_monitor_work_area_at_point((cursor.0, cursor.1));
            if let Ok(mut guard) = global_toast_overlay().lock() {
                let _ = guard.show_with_duration(&text, toast_work, duration_ms);
            }
        }
        OverlayUiCommand::PasteQueueShow { snapshot } => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                g.update_and_show(snapshot, work);
            }
        }
        OverlayUiCommand::PasteQueueUpdateJson { payload } => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                g.update_and_show_from_json(&payload, work);
            }
        }
        OverlayUiCommand::PasteQueueHide => {
            if let Ok(mut g) = global_paste_queue_overlay().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::ShortcutHintShow { combo, desc } => {
            if let Ok(mut g) = global_shortcut_hint_overlay().lock() {
                g.show(&combo, &desc, work);
            }
        }
        OverlayUiCommand::MarqueeShow { rect, label } => {
            if let Ok(mut g) = global_quick_region_marquee().lock() {
                g.update_drag_box(rect, &label);
            }
        }
        OverlayUiCommand::MarqueeHide => {
            if let Ok(mut g) = global_quick_region_marquee().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::KeycastPushKey { payload } => {
            let combo = payload.get("combo").and_then(|v| v.as_str()).unwrap_or("");
            if !combo.is_empty()
                && let Ok(mut g) = global_keycast_overlay().lock()
            {
                let mut fg = g.last_foreground_context().clone();
                if let Some(p) = payload.get("processName").and_then(|v| v.as_str())
                    && !p.is_empty()
                {
                    fg.process_name = p.to_string();
                }
                if let Some(cls) = payload.get("windowClass").and_then(|v| v.as_str())
                    && !cls.is_empty()
                {
                    fg.window_class = cls.to_string();
                }
                if let Some(fs) = payload.get("isFullscreenExclusive").and_then(|v| v.as_bool()) {
                    fg.is_fullscreen_exclusive = fs;
                }
                // P3 动画时钟统一使用本进程 epoch 时钟 (now_epoch_ms)，杜绝与 P1 GetTickCount64 跨时钟域差 56 年致首帧瞬淡
                let ts_ms = now_epoch_ms();
                let pre_filtered = payload.get("preFiltered").and_then(|v| v.as_bool()).unwrap_or(false);
                let ev = crate::overlays::keycast_overlay::build_keycast_event_from_ipc_payload(combo, &payload);
                let active_work = query_active_monitor_work_area(work);
                let _ = g.push_key_event_with_filter_hint(&ev, ts_ms, &fg, active_work, pre_filtered);
            }
        }
        OverlayUiCommand::KeycastUpdateSettings { payload } => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let active_work = query_active_monitor_work_area(work);
                g.apply_settings_patch(&payload, active_work);
            }
        }
        OverlayUiCommand::KeycastPreviewPosition { payload } => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let active_work = query_active_monitor_work_area(work);
                let _ = g.preview_position(&payload, active_work);
            }
        }
        OverlayUiCommand::KeycastTrigger { payload } => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let combo = payload.get("combo").and_then(|v| v.as_str()).unwrap_or("Win + E");
                let force = payload.get("force").and_then(|v| v.as_bool()).unwrap_or(true);
                let active_work = query_active_monitor_work_area(work);
                let _ = g.trigger_demo(combo, force, active_work);
            }
        }
        OverlayUiCommand::KeycastSetDockingRegion { payload } => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let active = payload.get("active").and_then(|v| v.as_bool()).unwrap_or(false);
                let region = if active {
                    let x = payload.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let y = payload.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let w = payload.get("width").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    let h = payload.get("height").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
                    Some(KeycastRect::new(x, y, x + w, y + h))
                } else {
                    None
                };
                let active_work = query_active_monitor_work_area(work);
                g.set_docking_region(region, active_work);
            }
        }
        OverlayUiCommand::KeycastClear => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                g.clear_all();
            }
        }
        OverlayUiCommand::KeycastToggle => {
            if let Ok(mut g) = global_keycast_overlay().lock() {
                let active_work = query_active_monitor_work_area(work);
                let _ = g.toggle_and_sync_state(active_work);
            }
        }
        OverlayUiCommand::SpotlightToggle => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                if g.is_any_active() {
                    g.dismiss_spotlight_graceful();
                } else {
                    let virt = query_virtual_screen_avoidance_rect();
                    g.update_virtual_desktop(virt, 16384);
                    let fallback = (work.left + work.width() / 2, work.top + work.height() / 2);
                    let cursor_pt = query_cursor_pos_or(fallback);
                    let _ = g.toggle_by_hotkey(cursor_pt);
                }
            }
        }
        OverlayUiCommand::SpotlightUpdateSettings { payload } => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                g.sync_settings_json(&payload);
            }
        }
        OverlayUiCommand::SpotlightShow { x, y } => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                let virt = query_virtual_screen_avoidance_rect();
                g.update_virtual_desktop(virt, 16384);
                let _ = g.show_by_configured_mode((x, y));
            }
        }
        OverlayUiCommand::SpotlightHide => {
            if let Ok(mut guard) = global_spotlight_overlay().lock() {
                guard.dismiss_spotlight_graceful();
            }
        }
        OverlayUiCommand::CinemaZoom { zoom } => {
            if let Ok(mut g) = global_spotlight_overlay().lock() {
                let _ = g.trigger_cinema_zoom(zoom);
            }
        }
        OverlayUiCommand::AnnotatorToggle => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                let virt = query_virtual_screen_avoidance_rect();
                g.update_virtual_desktop(virt);
                let _ = g.toggle();
            }
        }
        OverlayUiCommand::AnnotatorUpdateSettings { payload } => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.sync_settings_json(&payload);
            }
        }
        OverlayUiCommand::AnnotatorClear => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.clear_strokes();
            }
        }
        OverlayUiCommand::AnnotatorSetTool { tool } => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.select_tool(tool);
            }
        }
        OverlayUiCommand::AnnotatorSelectLaser => {
            if let Ok(mut g) = global_screen_annotator().lock() {
                g.select_laser();
            }
        }
        OverlayUiCommand::HotZoneShow { zone, monitor_rect, dpi_scale } => {
            if let Ok(mut g) = global_hot_zone_indicator().lock() {
                let mon = monitor_rect
                    .filter(|r| r.is_valid())
                    .unwrap_or_else(|| {
                        let virt = crate::native_win::query_virtual_screen_full_rect();
                        let topo = enumerate_monitor_topology(virt);
                        let cursor = query_cursor_pos_or((
                            work.left + work.width() / 2,
                            work.top + work.height() / 2,
                        ));
                        topo.monitor_rects
                            .iter()
                            .copied()
                            .find(|r| {
                                cursor.0 >= r.left
                                    && cursor.0 < r.right
                                    && cursor.1 >= r.top
                                    && cursor.1 < r.bottom
                            })
                            .or_else(|| topo.monitor_rects.first().copied())
                            .unwrap_or(virt)
                    });
                g.show_zone_with_dpi(zone, mon, dpi_scale);
            }
        }
        OverlayUiCommand::HotZoneProgress { progress } => {
            if let Ok(mut g) = global_hot_zone_indicator().lock() {
                g.set_dwell_progress(progress);
            }
        }
        OverlayUiCommand::HotZonePulse => {
            if let Ok(mut g) = global_hot_zone_indicator().lock() {
                g.pulse_trigger();
            }
        }
        OverlayUiCommand::HotZoneHide => {
            if let Ok(mut g) = global_hot_zone_indicator().lock() {
                g.dismiss_graceful();
            }
        }
        OverlayUiCommand::HotZoneThemeRefresh => {
            if let Ok(mut g) = global_hot_zone_indicator().lock() {
                g.refresh_theme_if_visible();
            }
        }
        OverlayUiCommand::DialogRibbonShow { payload } => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.apply_show_ribbon_payload(&payload, work);
            }
        }
        OverlayUiCommand::DialogRibbonHide => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::DialogToggleInlineSearch => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.toggle_inline_search();
            }
        }
        OverlayUiCommand::DialogOpenInlineSearchWithText { text } => {
            if let Ok(mut g) = global_dialog_ribbon().lock() {
                g.open_inline_search_with_text(&text);
            }
        }
        OverlayUiCommand::TranslateShowPopup {
            source,
            translated,
            zh_convert_dir,
            is_zh_convert,
            to_traditional,
            from_clipboard,
            x,
            y,
        } => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.from_clipboard = from_clipboard;
                if is_zh_convert {
                    if !translated.is_empty() {
                        g.show_preconverted_zh_at_cursor(
                            &source,
                            &translated,
                            &zh_convert_dir,
                            to_traditional,
                            (x, y),
                            work,
                        );
                    } else {
                        let dir = if !zh_convert_dir.is_empty() {
                            zh_convert_dir.as_str()
                        } else if to_traditional == Some(true) {
                            "trad"
                        } else if to_traditional == Some(false) {
                            "simp"
                        } else {
                            "auto"
                        };
                        g.show_zh_convert_at_cursor(&source, dir, (x, y), work);
                    }
                } else if !translated.is_empty() {
                    g.show_pretranslated_at_cursor(&source, &translated, (x, y), work);
                } else {
                    g.show_at_cursor(&source, (x, y), work);
                }
            }
        }
        OverlayUiCommand::TranslateSelectionOrb { text, x, y } => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                let pt = if x == 0 && y == 0 {
                    query_cursor_pos_or((work.left + work.width() / 2, work.top + work.height() / 2))
                } else {
                    (x, y)
                };
                g.show_near_selection(pt, work, &text);
            }
        }
        OverlayUiCommand::TranslateHideOrb => {
            if let Ok(mut g) = global_selection_translate_badge().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::TranslateTogglePin => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.toggle_pin();
            }
        }
        OverlayUiCommand::TranslateHidePopup => {
            if let Ok(mut g) = global_quick_translate_popup().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::ClipboardHoverPreviewShow { payload } => {
            if let Ok(mut g) = global_clipboard_hover_preview().lock() {
                g.show_from_payload(&payload, work);
            }
        }
        OverlayUiCommand::ClipboardHoverPreviewReady {
            req_seq,
            item,
            popup_rect,
            anchor_y_px,
            work_area,
        } => {
            if let Ok(mut g) = global_clipboard_hover_preview().lock() {
                g.show_decoded_if_current(req_seq, *item, popup_rect, anchor_y_px, work_area);
            }
        }
        OverlayUiCommand::ClipboardHoverPreviewHide => {
            if let Ok(mut g) = global_clipboard_hover_preview().lock() {
                g.hide();
            }
        }
        OverlayUiCommand::ClipboardHoverPreviewSetSuppressed { suppressed } => {
            if let Ok(mut g) = global_clipboard_hover_preview().lock() {
                g.set_suppressed(suppressed);
            }
        }
        OverlayUiCommand::FileLocksmithShow { path } => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                g.open_and_scan(&path);
            }
        }
        OverlayUiCommand::FileLocksmithClose => {
            if let Ok(mut g) = global_file_locksmith().lock() {
                g.close();
            }
        }
        OverlayUiCommand::WindowStartPick => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                let virt = query_virtual_screen_avoidance_rect();
                g.start(virt);
            }
        }
        OverlayUiCommand::WindowCancelPick => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_or_finish();
            }
        }
        OverlayUiCommand::QuickLookDispatch {
            rpc_id,
            trace_id,
            method,
            payload,
        } => {
            let resp_opt = global_quicklook_host()
                .lock()
                .ok()
                .and_then(|mut g| g.handle_ipc_dispatch(&method, &payload, work));
            if rpc_id != 0
                && let Some(resp_payload) = resp_opt
            {
                let norm = method.strip_prefix("quicklook.").unwrap_or(&method);
                let resp = HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: rpc_id,
                    target: "quicklook".to_string(),
                    method: norm.to_string(),
                    payload: resp_payload,
                    trace_id,
                };
                let _ = OverlayIpcClient::global().send_raw_envelope(&resp);
            }
        }
        OverlayUiCommand::WindowManagerDispatch { method, payload } => {
            let _ = activate_runtime_on_main_thread;
            dispatch_runtime_command_on_main_thread(&method, &payload);
        }
    }
}

fn parse_scroll_mode_str(raw: Option<&str>) -> ScrollOverlayMode {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("2d" | "omni" | "pan" | "pan2d" | "pancasvas2d" | "pancanvas2d") => {
            ScrollOverlayMode::PanCanvas2D
        }
        Some("horizontal" | "horizontal1d" | "horiz" | "h1d" | "1d_h") => {
            ScrollOverlayMode::Horizontal1D
        }
        _ => ScrollOverlayMode::Vertical1D,
    }
}

fn parse_collage_mode_str(raw: Option<&str>) -> CollageLayoutMode {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("grid3" | "grid_3") => CollageLayoutMode::Grid3,
        Some("grid4" | "grid_4") => CollageLayoutMode::Grid4,
        Some("horizontal" | "horiz") => CollageLayoutMode::Horizontal,
        Some("vertical" | "vert") => CollageLayoutMode::Vertical,
        Some("freeform" | "free") => CollageLayoutMode::Freeform,
        _ => CollageLayoutMode::Grid2,
    }
}

fn extract_string_array(payload: &Value, keys: &[&str]) -> Vec<String> {
    for k in keys {
        if let Some(arr) = payload.get(*k).and_then(Value::as_array) {
            let out: Vec<String> = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            if !out.is_empty() {
                return out;
            }
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::studio_ocr::ocr_result::extras::{decode_base64_bytes, parse_ocr_lines_payload};
    use t3k_ocr::types::PixelRect;

    #[test]
    fn phase3_payload_parsers_support_full_modes_and_ocr_lines() {
        assert_eq!(parse_scroll_mode_str(Some("horizontal")), ScrollOverlayMode::Horizontal1D);
        assert_eq!(parse_scroll_mode_str(Some("horizontal1d")), ScrollOverlayMode::Horizontal1D);
        assert_eq!(parse_scroll_mode_str(Some("2d")), ScrollOverlayMode::PanCanvas2D);
        assert_eq!(parse_scroll_mode_str(Some("vertical")), ScrollOverlayMode::Vertical1D);

        assert_eq!(parse_collage_mode_str(Some("grid3")), CollageLayoutMode::Grid3);
        assert_eq!(parse_collage_mode_str(Some("freeform")), CollageLayoutMode::Freeform);

        let payload = json!({
            "activeEngine": "ppocr_v6_medium",
            "elapsedMs": 42,
            "statusBadge": "PP-OCR v6",
            "autoOpenTranslated": true,
            "initialTranslation": ["行 A", "行 B"],
            "qrCodes": [
                { "text": "https://tools3000.dev", "boundingBox": { "x": 1, "y": 2, "width": 30, "height": 30 } }
            ],
            "lines": [
                {
                    "text": "Line A",
                    "confidence": 0.99,
                    "boxRect": { "x": 10, "y": 20, "width": 100, "height": 24 },
                    "charBoxes": [{ "x": 10, "y": 20, "width": 14, "height": 24 }]
                },
                { "text": "Line B", "confidence": 0.91, "rect": { "left": 10, "top": 52, "right": 140, "bottom": 76 } }
            ]
        });
        let lines = parse_ocr_lines_payload(&payload, "");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, "Line A");
        assert_eq!(lines[0].box_rect, PixelRect::new(10, 20, 100, 24));
        assert_eq!(lines[0].char_boxes.len(), 1);
        assert_eq!(lines[1].box_rect, PixelRect::new(10, 52, 130, 24));

        let parsed = parse_ocr_show_result_payload(&payload);
        assert_eq!(parsed.extras.qr_codes.len(), 1);
        assert_eq!(parsed.extras.status_badge, "PP-OCR v6");
        assert!(parsed.extras.auto_open_translated);
        assert_eq!(parsed.extras.initial_translation, vec!["行 A", "行 B"]);

        // 4x4 BGRA = 64 bytes -> base64
        let raw_b64 = "Zm9vYmFy";
        assert_eq!(decode_base64_bytes(raw_b64).as_deref(), Some(b"foobar".as_slice()));
    }

    #[test]
    fn phase4_negative_multimonitor_rect_and_dispatch_parsers_preserve_coordinates() {
        let neg_rect = parse_optional_ltrb_or_xywh_rect(Some(&json!({
            "left": -1920,
            "top": -120,
            "right": 0,
            "bottom": 960
        })))
        .expect("negative multi-monitor rect should be accepted");
        assert_eq!(neg_rect, RectI::new(-1920, -120, 0, 960));

        let folders = parse_string_vec(Some(&json!([
            "C:\\Work",
            "  ",
            "D:\\Media"
        ])));
        assert_eq!(folders, vec!["C:\\Work".to_string(), "D:\\Media".to_string()]);
    }

    #[test]
    fn capture_pin_image_file_dispatches_to_pin_create_or_paste() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let rx = init_ui_command_channel();
        dispatch_host_command(&HostEnvelope {
            kind: "cmd".to_string(),
            id: 0,
            target: "capture".to_string(),
            method: "pinImageFile".to_string(),
            payload: json!({ "path": "C:\\demo\\shot.png" }),
            trace_id: None,
        });
        let cmd = rx.try_recv().expect("PinCreateOrPaste command");
        match cmd {
            OverlayUiCommand::PinCreateOrPaste { payload } => {
                assert_eq!(payload["path"], json!("C:\\demo\\shot.png"));
            }
            _ => panic!("unexpected command variant for capture.pinImageFile"),
        }
    }
}
