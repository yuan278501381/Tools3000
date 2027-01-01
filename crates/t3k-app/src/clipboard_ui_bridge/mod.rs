//! P1 <-> P2 (`Tools3000_GpuiHost.exe`) 剪贴板面板数据/事件总线、粘贴队列执行器、
//! 双向备注同步 (`ClipboardNoteSync`)、托盘锚点与 SuperPanel 桥接 (`clipboard_ui_bridge.rs`)。
//!
//! 职责边界：
//! 1. 呼出剪贴板窗口 (`show_clipboard_window_with_sync`) 时，向 P2 完整推送
//!    `setBlobsDir` / `setAppearance` / `setSettings` / `setGroups` / `setQueueState`（完整队列芯片） /
//!    `upsertAppMeta` / `setItemsSnapshot`，并同步 `splitRatio` 与 `uiScale`；
//! 2. 完整承接 P2 `ClipboardAppView` 上行全量 38 条协议事件（查询/回收站/全文详情/全格式粘贴/仅复制/
//!    `Shift+Enter` 纯文本/`promoteOnPaste`/屏幕贴图/OCR/翻译/再标注/队列 13 动作/置顶四元调序/
//!    分栏宽度自适应/失焦隐藏/位置尺寸记忆/固定落位/方案 A `nativeDragFinished` 智能落点粘贴/
//!    三入口拖出贴图/色值路径复制/看图/另存/打开目录/备注双向同步/5 秒撤销条）；
//! 3. 统一全局热键、P3 悬浮胶囊与 GPUI 面板三端粘贴队列执行与双端实时同步；
//! 4. 订阅 `ClipboardHistoryChangedEvent`，窗口可见态下实时增量刷新并严格保留用户当前搜索词/分类/分组。

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_clipboard::{ClipboardSettings, DebounceDecision};
use t3k_extension_sdk::RpcRequest;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_warn;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetCursorPos, GetForegroundWindow, IsIconic,
};

use crate::clipboard_win32::{
    ClipboardCaptureOutcome, ImageOpenStrategy, build_app_meta_map_for_sources,
    capture_clipboard_update_into_manager_ex, ensure_app_meta_loaded_from_disk,
    open_folder_and_select, resolve_blob_path, resolve_image_open_strategy,
    write_history_item_to_os_clipboard, write_text_and_rich_to_os_clipboard,
};
use crate::clipboard_win32_focus::{
    active_clipboard_popup_hwnd, cancel_serial_queue_delivery,
    enqueue_serial_queue_auto_fill_tab, enqueue_serial_queue_single_paste, is_clipboard_popup_hwnd,
    normalize_valid_target_hwnd, notify_popup_show_epoch_hint, resolve_paste_target_hwnd,
    schedule_synthetic_ctrl_v_paste_v2, set_active_clipboard_popup_hwnd,
};
use crate::input_exec;
use crate::managed_registry::ResidentRole;
use crate::runtime_inbound::clipboard_toggle::{
    find_clipboard_window_hwnd, query_clipboard_window_rect,
};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};
use crate::settings_compat_rpc::enumerate_system_monitors;

pub mod overlay_nav;
pub(crate) mod sidecar_probe;
pub mod smart_drop_paste;
pub(crate) mod tray_native;

const CLIPBOARD_FIRST_PAINT_LIMIT: usize = 48;
const CLIPBOARD_DEFAULT_QUERY_LIMIT: usize = 5000;
const CLIPBOARD_MAX_QUERY_LIMIT: usize = 5000;
const PASTE_AFTER_HIDE_DELAY_MS: u64 = 35;
const CLIPBOARD_PENDING_REVEAL_TIMEOUT_MS: u64 = 1500;
const CLIPBOARD_OPEN_RETRY_DELAYS_MS: [u32; 5] = [45, 90, 160, 260, 420];

static CLIPBOARD_SHOW_EPOCH: AtomicU64 = AtomicU64::new(1);
static CLIPBOARD_OPEN_RETRY_COUNT: AtomicU32 = AtomicU32::new(0);

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetClipboardSequenceNumber() -> u32;
}

/// 剪贴板面板运行期会话状态（保留用户当前筛选态、窗口态、前序前景窗与拖拽态）。
#[derive(Debug)]
pub(crate) struct ClipboardBridgeUiState {
    pub(crate) visible: bool,
    pub(crate) focused: bool,
    pub(crate) pending_reveal: bool,
    pub(crate) pending_reveal_since_ms: u64,
    pub(crate) show_time_ms: u64,
    pub(crate) last_native_drag_end_ms: u64,
    pub(crate) last_paste_keep_open_ms: u64,
    pub(crate) pinned: bool,
    pub(crate) maximized: bool,
    pub(crate) trash_mode: bool,
    pub(crate) last_query: String,
    pub(crate) last_kind: String,
    pub(crate) last_group_id: String,
    pub(crate) last_limit: usize,
    pub(crate) active_preview_image_id: u64,
    pub(crate) active_hover_preview_image_id: u64,
    pub(crate) previous_foreground_hwnd: isize,
    pub(crate) current_show_epoch: u64,
    pub(crate) in_native_drag: bool,
    pub(crate) in_size_move: bool,
    pub(crate) in_modal_dialog: bool,
    pub(crate) drag_session_hold: bool,
    pub(crate) last_window_rect: Option<(i32, i32, i32, i32)>,
    pub(crate) last_window_dpi: u32,
    pub(crate) sent_app_keys: HashSet<String>,
    pub(crate) auto_fill_cancel: Arc<AtomicBool>,
}

impl Default for ClipboardBridgeUiState {
    fn default() -> Self {
        Self {
            visible: false,
            focused: false,
            pending_reveal: false,
            pending_reveal_since_ms: 0,
            show_time_ms: 0,
            last_native_drag_end_ms: 0,
            last_paste_keep_open_ms: 0,
            pinned: false,
            maximized: false,
            trash_mode: false,
            last_query: String::new(),
            last_kind: "all".to_string(),
            last_group_id: String::new(),
            last_limit: CLIPBOARD_DEFAULT_QUERY_LIMIT,
            active_preview_image_id: 0,
            active_hover_preview_image_id: 0,
            previous_foreground_hwnd: 0,
            current_show_epoch: 0,
            in_native_drag: false,
            in_size_move: false,
            in_modal_dialog: false,
            drag_session_hold: false,
            last_window_rect: None,
            last_window_dpi: 96,
            sent_app_keys: HashSet::new(),
            auto_fill_cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

pub(crate) fn bridge_ui_state() -> &'static Mutex<ClipboardBridgeUiState> {
    static STATE: OnceLock<Mutex<ClipboardBridgeUiState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ClipboardBridgeUiState::default()))
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 纯函数：判断给定查询分类在「其他分类隐藏置顶」开启时是否应过滤置顶项。
/// 铁律：切到 `"pinned"` 分类时绝不排除置顶项；`"all"` / `"text"` / `"image"` / `"files"` / `"color"` 遵循设置。
#[inline]
pub fn should_exclude_pinned_for_query(
    kind: &str,
    hide_pinned_in_other_categories: bool,
    explicit_override: Option<bool>,
) -> bool {
    if kind.eq_ignore_ascii_case("pinned") {
        return false;
    }
    explicit_override.unwrap_or(hide_pinned_in_other_categories)
}

/// 纯函数：判断显示载荷是否允许自动聚焦搜索框（`preserve_focus = true` 时严禁抢焦）。
#[inline]
pub const fn should_auto_focus_search_on_show(
    auto_focus_search_setting: bool,
    preserve_focus: bool,
) -> bool {
    auto_focus_search_setting && !preserve_focus
}

/// 查询当前是否处于 `show` 指令在途、尚未收到 P2 `showAck`/`windowActivated`/`windowReady` 的挂起阶段。
pub(crate) fn is_clipboard_pending_reveal() -> bool {
    let now = monotonic_ms();
    let Ok(mut g) = bridge_ui_state().lock() else {
        return false;
    };
    if !g.pending_reveal {
        return false;
    }
    if now.saturating_sub(g.pending_reveal_since_ms) >= CLIPBOARD_PENDING_REVEAL_TIMEOUT_MS {
        g.pending_reveal = false;
        return false;
    }
    true
}

pub(crate) fn clear_clipboard_pending_reveal(epoch_opt: Option<u64>) {
    if let Ok(mut g) = bridge_ui_state().lock() {
        let should_clear = match epoch_opt {
            Some(ep) if ep != 0 && g.current_show_epoch != 0 => ep >= g.current_show_epoch,
            _ => true,
        };
        if should_clear {
            g.pending_reveal = false;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonitorGeometry {
    pub device_name: String,
    pub rect: (i32, i32, i32, i32),
    pub work_area: (i32, i32, i32, i32),
    pub dpi: u32,
    pub is_primary: bool,
}

/// 解析 `enumerate_system_monitors()` 返回的监视器描述（兼容嵌套 `rect`/`workArea.{x,y,w,h}` 与旧扁平键）。
pub(crate) fn parse_monitor_geometry(m: &Value) -> Option<MonitorGeometry> {
    let rect_obj = m.get("rect").filter(|v| v.is_object());
    let l = rect_obj
        .and_then(|r| r.get("x").or_else(|| r.get("left")))
        .or_else(|| m.get("left"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let t = rect_obj
        .and_then(|r| r.get("y").or_else(|| r.get("top")))
        .or_else(|| m.get("top"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let w = rect_obj
        .and_then(|r| r.get("w").or_else(|| r.get("width")))
        .or_else(|| m.get("width"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let h = rect_obj
        .and_then(|r| r.get("h").or_else(|| r.get("height")))
        .or_else(|| m.get("height"))
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    if w <= 0 || h <= 0 {
        return None;
    }

    let wa_obj = m.get("workArea").filter(|v| v.is_object());
    let wl = wa_obj
        .and_then(|wa| wa.get("x").or_else(|| wa.get("left")))
        .or_else(|| m.get("workLeft"))
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(l);
    let wt = wa_obj
        .and_then(|wa| wa.get("y").or_else(|| wa.get("top")))
        .or_else(|| m.get("workTop"))
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(t);
    let wr = wa_obj
        .and_then(|wa| wa.get("right").and_then(Value::as_i64).map(|v| v as i32))
        .or_else(|| {
            wa_obj
                .and_then(|wa| wa.get("w").or_else(|| wa.get("width")))
                .and_then(Value::as_i64)
                .map(|vw| wl + (vw as i32))
        })
        .or_else(|| m.get("workRight").and_then(Value::as_i64).map(|v| v as i32))
        .or_else(|| {
            m.get("workWidth")
                .and_then(Value::as_i64)
                .map(|vw| wl + (vw as i32))
        })
        .unwrap_or(l + w);
    let wb = wa_obj
        .and_then(|wa| wa.get("bottom").and_then(Value::as_i64).map(|v| v as i32))
        .or_else(|| {
            wa_obj
                .and_then(|wa| wa.get("h").or_else(|| wa.get("height")))
                .and_then(Value::as_i64)
                .map(|vh| wt + (vh as i32))
        })
        .or_else(|| m.get("workBottom").and_then(Value::as_i64).map(|v| v as i32))
        .or_else(|| {
            m.get("workHeight")
                .and_then(Value::as_i64)
                .map(|vh| wt + (vh as i32))
        })
        .unwrap_or(t + h);
    let dpi = m
        .get("dpi")
        .and_then(Value::as_u64)
        .map(|v| v as u32)
        .or_else(|| {
            m.get("scale")
                .and_then(Value::as_f64)
                .map(|s| (s * 96.0).round() as u32)
        })
        .unwrap_or(96)
        .max(96);
    let device_name = m
        .get("deviceName")
        .or_else(|| m.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let is_primary = m
        .get("isPrimary")
        .and_then(Value::as_bool)
        .unwrap_or(l == 0 && t == 0);

    Some(MonitorGeometry {
        device_name,
        rect: (l, t, l + w, t + h),
        work_area: (wl, wt, wr.max(wl + 1), wb.max(wt + 1)),
        dpi,
        is_primary,
    })
}

/// 查询当前光标位置、所在监视器工作区 (`left, top, right, bottom`) 与有效 DPI（零额外 DLL 导入）。
pub(crate) fn query_cursor_monitor_metrics() -> ((i32, i32), (i32, i32, i32, i32), u32) {
    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let monitors = enumerate_system_monitors();
    let parsed: Vec<MonitorGeometry> = monitors.iter().filter_map(parse_monitor_geometry).collect();
    let chosen = parsed
        .iter()
        .find(|g| pt.x >= g.rect.0 && pt.x < g.rect.2 && pt.y >= g.rect.1 && pt.y < g.rect.3)
        .or_else(|| parsed.first());
    if let Some(g) = chosen {
        return ((pt.x, pt.y), g.work_area, g.dpi);
    }
    ((pt.x, pt.y), (0, 0, 1920, 1040), 96)
}

fn resolve_monitor_device_for_point(x: i32, y: i32) -> (String, (i32, i32, i32, i32), u32) {
    let monitors = enumerate_system_monitors();
    for m in &monitors {
        if let Some(g) = parse_monitor_geometry(m)
            && x >= g.rect.0
            && x < g.rect.2
            && y >= g.rect.1
            && y < g.rect.3
        {
            return (g.device_name, g.work_area, g.dpi);
        }
    }
    let (_, work, dpi) = query_cursor_monitor_metrics();
    (String::new(), work, dpi)
}

/// 构建带真实显示器工作区与 DPI 缩放的托盘右键弹出锚点载荷。
#[allow(dead_code)]
pub(crate) fn build_tray_anchor_payload(anchor_x: i32, anchor_y: i32) -> Value {
    let ((cx, cy), (wl, wt, wr, wb), dpi) = query_cursor_monitor_metrics();
    let ax = if anchor_x != 0 || anchor_y != 0 {
        anchor_x
    } else {
        cx
    };
    let ay = if anchor_x != 0 || anchor_y != 0 {
        anchor_y
    } else {
        cy
    };
    json!({
        "anchorX": ax,
        "anchorY": ay,
        "workLeft": wl,
        "workTop": wt,
        "workRight": wr,
        "workBottom": wb,
        "scale": (dpi as f64) / 96.0,
    })
}

/// 纯函数：依据工作区、光标点、DPI 与配置宽高计算屏幕安全钳制的剪贴板弹出物理矩形（委托 `overlay_nav::resolve_target_placement`）。
pub fn compute_clipboard_popup_rect(
    cursor: (i32, i32),
    work: (i32, i32, i32, i32),
    dpi: u32,
    width_dip: i32,
    height_dip: i32,
    position_mode: &str,
    fixed_anchor: Option<(i32, i32)>,
) -> (i32, i32, i32, i32) {
    let mon = MonitorGeometry {
        device_name: "PRIMARY".to_string(),
        rect: work,
        work_area: work,
        dpi: dpi.max(96),
        is_primary: true,
    };
    let input = overlay_nav::PlacementInput {
        mode: position_mode.to_string(),
        width_dip,
        height_dip,
        has_anchor: fixed_anchor.is_some(),
        anchor_x: fixed_anchor.map_or(0, |p| p.0),
        anchor_y: fixed_anchor.map_or(0, |p| p.1),
        anchor_rel_x: 0.5,
        anchor_rel_y: 0.38,
        anchor_monitor_device: String::new(),
        has_cursor_pos: true,
        cursor_x: cursor.0,
        cursor_y: cursor.1,
    };
    overlay_nav::resolve_target_placement(&input, &[mon], "PRIMARY").rect
}

pub(crate) fn try_send_clipboard_cmd(
    coord: &P1RuntimeCoordinator,
    method: &str,
    payload: Value,
) -> bool {
    coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::cmd("clipboard", method, payload),
        OutboundPriority::ControlHigh,
    )
}

pub(crate) fn send_clipboard_cmd(coord: &P1RuntimeCoordinator, method: &str, payload: Value) {
    let _ = try_send_clipboard_cmd(coord, method, payload);
}

/// 将 `ClipboardSettings` 持久化增量合并写回 `ConfigStore` (`/clipboard`，使用 RFC 7396 `merge_patch`
/// 严防抹除 `/clipboard/dlp` 与 `fixedRelX`/`fixedRelY`/`lastRelX`/`lastRelY`)，
/// 并同步 `/plugins/clipboard/enabled`、`domain_sync` 与 P2 GPUI 面板。
pub fn persist_and_broadcast_clipboard_settings(
    coord: &P1RuntimeCoordinator,
    settings: &ClipboardSettings,
) {
    if let Ok(val) = serde_json::to_value(settings) {
        let _ = coord
            .config_store()
            .merge_patch(&json!({ "clipboard": val }), "/clipboard");
        coord.notify_domain_sync("/clipboard");
    }
    if coord
        .config_store()
        .get_value("/plugins/clipboard/enabled")
        .and_then(|v| v.as_bool())
        != Some(settings.enabled)
    {
        let _ = coord
            .config_store()
            .set_value("/plugins/clipboard/enabled", json!(settings.enabled));
        coord.notify_domain_sync("/plugins/clipboard/enabled");
    }
    push_clipboard_settings_to_gpui(coord);
}

pub fn push_clipboard_settings_to_gpui(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        send_clipboard_cmd(coord, "setSettings", build_clipboard_settings_payload(coord));
        send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
        send_clipboard_cmd(
            coord,
            "setQueueState",
            coord.clipboard_mgr().paste_queue().to_json(),
        );
    }
}

/// 语言或主题热切换后，向活跃 P2 `GpuiHost` 推送完整 `clipboard.setAppearance`
/// （携带 `dark`、`accentColor`、`surfaceMaterial`、`uiScale`、`languageTag`、`isRtl`，绝不覆盖冲掉暗黑模式）。
pub fn push_clipboard_appearance_to_gpui(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd(
                "clipboard",
                "setAppearance",
                build_clipboard_appearance_payload(coord),
            ),
            OutboundPriority::ControlHigh,
        );
    }
}

fn build_clipboard_settings_payload(coord: &P1RuntimeCoordinator) -> Value {
    let s = coord.clipboard_mgr().get_settings();
    let pin_hk = coord
        .config_store()
        .get_value("/hotkeys/Pin Paste")
        .or_else(|| coord.config_store().get_value("/hotkeys/pinPaste"))
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "F3".to_string());
    let invoke_hk = coord
        .config_store()
        .get_value("/hotkeys/Clipboard")
        .or_else(|| coord.config_store().get_value("/hotkeys/clipboard"))
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "Alt+V".to_string());
    json!({
        "autoPaste": s.auto_paste,
        "plainTextByDefault": s.plain_text_by_default,
        "hidePinnedInOtherCategories": s.hide_pinned_in_other_categories,
        "hideOnBlur": s.hide_on_blur,
        "hideOnPaste": s.hide_on_paste,
        "hideOnPin": s.hide_on_pin,
        "keepOpenAfterDrag": s.keep_open_after_drag,
        "singleClickPaste": s.single_click_paste,
        "autoFocusSearchOnShow": s.auto_focus_search_on_show,
        "listDensity": s.list_density,
        "rememberDensityPerCategory": s.remember_density_per_category,
        "densityScopeHintDismissed": s.density_scope_hint_dismissed,
        "listDensityByCategory": s.list_density_by_category,
        "showPreviewPane": s.show_preview_pane,
        "minimalMode": s.minimal_mode,
        "hoverPreviewMode": s.hover_preview_mode,
        "windowPositionMode": s.window_position_mode,
        "lockWindowBounds": s.lock_window_bounds,
        "windowWidthDip": s.window_width_dip,
        "windowHeightDip": s.window_height_dip,
        "singlePaneWidthDip": s.single_pane_width_dip,
        "splitPaneWidthDip": s.split_pane_width_dip,
        "pasteQueueShowOverlay": s.paste_queue_show_overlay,
        "pasteQueuePasteHotkey": s.paste_queue_paste_hotkey,
        "pasteQueueRecordHotkey": s.paste_queue_record_hotkey,
        "pasteQueueAutoFillHotkey": s.paste_queue_auto_fill_hotkey,
        "pasteQueueHijackCtrlV": s.paste_queue_hijack_ctrl_v,
        "pasteQueueTabDelayMs": s.paste_queue_tab_delay_ms,
        "pinPasteHotkey": pin_hk,
        "hotkey": invoke_hk,
        "trashRetentionDays": s.trash_retention_days,
    })
}

fn build_window_state_payload(coord: &P1RuntimeCoordinator) -> Value {
    let s = coord.clipboard_mgr().get_settings();
    let (pinned, maximized) = bridge_ui_state()
        .lock()
        .map(|g| (g.pinned, g.maximized))
        .unwrap_or((false, false));
    let fixed_locked = s.window_position_mode == "fixed" && s.has_fixed_anchor;
    let lock_bounds = s.lock_window_bounds && fixed_locked;
    json!({
        "pinned": pinned,
        "maximized": maximized,
        "positionMode": s.window_position_mode,
        "fixedLocked": fixed_locked,
        "lockBounds": lock_bounds,
        "sizeLocked": s.lock_window_bounds,
    })
}

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        hkey: isize,
        lp_sub_key: *const u16,
        lp_value: *const u16,
        dw_flags: u32,
        pdw_type: *mut u32,
        pv_data: *mut c_void,
        pcb_data: *mut u32,
    ) -> i32;
}

fn detect_windows_apps_dark_mode() -> bool {
    const HKEY_CURRENT_USER: isize = -2147483647isize; // 0x80000001
    const RRF_RT_REG_DWORD: u32 = 0x0000_0010;
    let sub: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val: Vec<u16> = "AppsUseLightTheme"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut data: u32 = 1;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            sub.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut data as *mut u32).cast::<c_void>(),
            &mut size,
        )
    };
    status == 0 && data == 0
}

fn read_configured_ui_scale(coord: &P1RuntimeCoordinator) -> f32 {
    coord
        .config_store()
        .get_value("/general/uiScale")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v >= 0.75 && *v <= 2.0)
        .map(|v| v as f32)
        .unwrap_or(1.0)
}

fn build_clipboard_appearance_payload(coord: &P1RuntimeCoordinator) -> Value {
    let cfg = coord.config_store();
    let theme = cfg
        .get_value("/general/theme")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "system".to_string());
    let dark = match theme.as_str() {
        "dark" => true,
        "light" => false,
        _ => detect_windows_apps_dark_mode(),
    };
    let accent = cfg
        .get_value("/general/accentColor")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "blue".to_string());
    let ui_scale = read_configured_ui_scale(coord);
    let raw_lang = cfg
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "auto".to_string());
    let (resolved_lang, is_rtl) = if raw_lang.trim().is_empty()
        || raw_lang.eq_ignore_ascii_case("auto")
    {
        let i18n_resp = coord.bridge().dispatch_sync(RpcRequest {
            method: "i18n.getState".to_string(),
            trace_id: "clip-appear".to_string(),
            payload: json!({}),
        });
        let data = i18n_resp.data.unwrap_or_else(|| json!({}));
        let tag = data
            .get("resolvedLanguage")
            .or_else(|| data.get("currentLanguage"))
            .or_else(|| data.get("language"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty() && !s.eq_ignore_ascii_case("auto"))
            .unwrap_or("zh-CN")
            .to_string();
        let rtl = data
            .get("isRtl")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| tag.eq_ignore_ascii_case("ar"));
        (tag, rtl)
    } else {
        let rtl = raw_lang.eq_ignore_ascii_case("ar");
        (raw_lang, rtl)
    };
    let surface_material = cfg
        .get_value("/general/surfaceMaterial")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "mica".to_string());
    json!({
        "dark": dark,
        "accentColor": accent,
        "surfaceMaterial": surface_material,
        "fontFamily": "auto",
        "languageTag": resolved_lang,
        "isRtl": is_rtl,
        "uiScale": ui_scale,
    })
}

/// 全量推送粘贴队列状态至 P2 GPUI 面板与 P3 悬浮胶囊（唯一事实源：`PasteQueueEngine::to_json()`，双写 `nextPreviewText` 兼容 P3）。
pub fn sync_paste_queue_state_everywhere(coord: &Arc<P1RuntimeCoordinator>) -> Value {
    let mut state = coord.clipboard_mgr().paste_queue().to_json();
    if let Some(obj) = state.as_object_mut() {
        let next_preview = obj
            .get("nextItem")
            .and_then(|n| n.get("preview"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        obj.entry("nextPreviewText".to_string())
            .or_insert_with(|| json!(next_preview));
    }
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_some()
    {
        send_clipboard_cmd(coord, "setQueueState", state.clone());
    }
    let show_overlay = coord.clipboard_mgr().get_settings().paste_queue_show_overlay;
    let active = state.get("active").and_then(Value::as_bool).unwrap_or(false);
    if active && show_overlay {
        let _ = coord.registry().ensure_resident(
            ResidentRole::OverlayHost,
            Some(Arc::clone(coord.bridge())),
            None,
            true,
            monotonic_ms(),
        );
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("pasteQueue", "show", state.clone()),
            OutboundPriority::ControlHigh,
        );
    } else if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_some()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("pasteQueue", "hide", json!({})),
            OutboundPriority::Normal,
        );
    }
    state
}

pub(crate) fn sidecar_exists_for_image(coord: &P1RuntimeCoordinator, item: &Value) -> bool {
    sidecar_probe::sidecar_exists_for_image_item(coord, item)
}

fn push_unseen_app_meta_for_snapshot(coord: &P1RuntimeCoordinator, snapshot: &Value) {
    ensure_app_meta_loaded_from_disk(coord.clipboard_mgr().data_dir());
    let Some(items) = snapshot.get("items").and_then(Value::as_array) else {
        return;
    };
    let mut unseen_raw: Vec<String> = Vec::new();
    {
        let guard = bridge_ui_state().lock().unwrap_or_else(|p| p.into_inner());
        for it in items {
            if let Some(src) = it.get("sourceApp").and_then(Value::as_str) {
                let k = t3k_clipboard::normalize_process_key(src);
                if !k.is_empty() && !guard.sent_app_keys.contains(&k) {
                    unseen_raw.push(src.to_string());
                }
            }
        }
    }
    if unseen_raw.is_empty() {
        return;
    }
    let reg = Arc::clone(coord.registry());
    let _ = thread::Builder::new()
        .name("t3k-clip-appmeta".to_string())
        .spawn(move || {
            let meta_map = build_app_meta_map_for_sources(&unseen_raw);
            if meta_map.is_empty() {
                return;
            }
            if let Ok(mut guard) = bridge_ui_state().lock() {
                for k in meta_map.keys() {
                    guard.sent_app_keys.insert(k.clone());
                }
            }
            let _ = reg.send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("clipboard", "upsertAppMeta", json!({ "apps": meta_map })),
                OutboundPriority::Normal,
            );
        });
}

/// 为下发至 P2 GPUI 的列表快照补齐富文本真实哈希 `htmlFile`（不污染底层 `store::query_json` 精简契约），
/// 确保用户点击/起拖富文本条目在首帧即拿到完整 `HTML Format` 文件名。
pub(crate) fn hydrate_snapshot_rich_text_html_files(
    coord: &P1RuntimeCoordinator,
    snapshot: &mut Value,
) {
    let Some(items) = snapshot.get_mut("items").and_then(Value::as_array_mut) else {
        return;
    };
    for item in items.iter_mut() {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        if !obj.get("hasRichText").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        if obj
            .get("htmlFile")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        {
            continue;
        }
        if let Some(id) = obj.get("id").and_then(Value::as_u64)
            && let Some(full) = coord.clipboard_mgr().get_item_json(id)
            && let Some(html_file) = full.get("htmlFile").and_then(Value::as_str)
            && !html_file.is_empty()
        {
            obj.insert("htmlFile".to_string(), json!(html_file));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_items_snapshot(
    coord: &P1RuntimeCoordinator,
    query: &str,
    kind: &str,
    group_id: &str,
    limit: usize,
    offset: usize,
    explicit_exclude_pinned: Option<bool>,
    request_seq: u64,
) {
    let s = coord.clipboard_mgr().get_settings();
    let exclude_pinned =
        should_exclude_pinned_for_query(kind, s.hide_pinned_in_other_categories, explicit_exclude_pinned);
    let mut snapshot = coord.clipboard_mgr().query_items_json(
        query,
        kind,
        group_id,
        limit.clamp(1, CLIPBOARD_MAX_QUERY_LIMIT),
        offset,
        exclude_pinned,
    );
    sidecar_probe::hydrate_snapshot_sidecar_flags(coord, &mut snapshot);
    hydrate_snapshot_rich_text_html_files(coord, &mut snapshot);
    push_unseen_app_meta_for_snapshot(coord, &snapshot);
    send_clipboard_cmd(
        coord,
        "setItemsSnapshot",
        json!({ "requestSeq": request_seq, "snapshot": snapshot }),
    );
}

fn push_groups_snapshot(coord: &P1RuntimeCoordinator) {
    let groups = coord.clipboard_mgr().list_groups_json();
    send_clipboard_cmd(coord, "setGroups", groups);
}

/// 按用户当前保存的搜索词、分类、分组或回收站状态刷新列表（绝不强行冲回 `("", "all", "")`）。
pub fn refresh_current_clipboard_view(coord: &P1RuntimeCoordinator, request_seq: u64) {
    let (trash_mode, query, kind, group_id, limit) = bridge_ui_state()
        .lock()
        .map(|g| {
            (
                g.trash_mode,
                g.last_query.clone(),
                g.last_kind.clone(),
                g.last_group_id.clone(),
                g.last_limit,
            )
        })
        .unwrap_or((
            false,
            String::new(),
            "all".to_string(),
            String::new(),
            CLIPBOARD_DEFAULT_QUERY_LIMIT,
        ));
    if trash_mode {
        let snap = coord
            .clipboard_mgr()
            .query_trash_json(&query, 0, limit.clamp(1, CLIPBOARD_MAX_QUERY_LIMIT));
        send_clipboard_cmd(
            coord,
            "setTrashSnapshot",
            json!({ "requestSeq": request_seq, "snapshot": snap }),
        );
    } else {
        push_items_snapshot(coord, &query, &kind, &group_id, limit, 0, None, request_seq);
    }
}

/// 当底层 `ClipboardHistoryChangedEvent` 触发时，若剪贴板面板可见则实时刷新列表与分组。
pub fn on_clipboard_history_changed_live(coord: &P1RuntimeCoordinator) {
    let visible = bridge_ui_state()
        .lock()
        .map(|g| g.visible)
        .unwrap_or(false);
    if !visible {
        return;
    }
    if coord
        .registry()
        .resident_pid(ResidentRole::GpuiHost)
        .is_none()
    {
        return;
    }
    refresh_current_clipboard_view(coord, 0);
    push_groups_snapshot(coord);
}

/// 唤起剪贴板或切换录制前强制追平一次系统剪贴板序列号，杜绝刚复制完秒按 Alt+V 漏采最新一条。
pub fn sync_system_clipboard_if_needed(coord: &Arc<P1RuntimeCoordinator>) {
    if coord
        .compliance()
        .should_suppress_clipboard_capture(coord.arbitrator(), coord.config_store())
    {
        return;
    }
    let seq = unsafe { GetClipboardSequenceNumber() };
    let dec = coord
        .clipboard_mgr()
        .evaluate_clipboard_update(seq, monotonic_ms().saturating_add(200));
    if matches!(dec, DebounceDecision::Accept) {
        let hwnd_raw = coord.bound_hwnd_raw() as usize;
        if let Some((_id, _)) = crate::clipboard_win32::capture_clipboard_update_into_manager(
            coord.clipboard_mgr(),
            hwnd_raw,
        ) && coord.clipboard_mgr().paste_queue().is_recording_fast()
        {
            let _ = sync_paste_queue_state_everywhere(coord);
        }
    }
}

/// 统一处理 `WM_CLIPBOARDUPDATE` 与 5 级非阻塞退避重试（`{45, 90, 160, 260, 420}ms`，绝不在主线程 `Sleep`）。
pub fn handle_clipboard_update_with_retry(coord: &Arc<P1RuntimeCoordinator>, from_timer: bool) {
    if coord
        .compliance()
        .should_suppress_clipboard_capture(coord.arbitrator(), coord.config_store())
    {
        return;
    }
    let hwnd_raw = coord.bound_hwnd_raw();
    if from_timer && hwnd_raw != 0 {
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::KillTimer(
                Some(HWND(hwnd_raw as *mut c_void)),
                crate::message_loop::TIMER_ID_CLIPBOARD_DEBOUNCE,
            );
        }
    } else if !from_timer {
        CLIPBOARD_OPEN_RETRY_COUNT.store(0, Ordering::Release);
    }

    let seq = unsafe { GetClipboardSequenceNumber() };
    match coord
        .clipboard_mgr()
        .evaluate_clipboard_update(seq, monotonic_ms())
    {
        DebounceDecision::Accept => {}
        DebounceDecision::Debounced { retry_after_ms } => {
            if hwnd_raw != 0 {
                let delay = retry_after_ms.saturating_add(10).clamp(15, 250) as u32;
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        crate::message_loop::TIMER_ID_CLIPBOARD_DEBOUNCE,
                        delay,
                        None,
                    );
                }
            }
            return;
        }
        DebounceDecision::SuppressedInternal | DebounceDecision::DuplicateSequence => {
            return;
        }
    }

    let coord_cb = Arc::clone(coord);
    let outcome = capture_clipboard_update_into_manager_ex(
        coord.clipboard_mgr(),
        hwnd_raw as usize,
        Some(Arc::new(move |_id| {
            if coord_cb.clipboard_mgr().paste_queue().is_recording_fast() {
                let _ = sync_paste_queue_state_everywhere(&coord_cb);
            }
        })),
    );
    match outcome {
        ClipboardCaptureOutcome::BusyRetryNeeded => {
            // 关键：OpenClipboard 瞬时被占时必须回滚刚才登记的 seq 与时间戳，
            // 否则 45ms 后定时器重入会命中 DuplicateSequence 永久吞掉该条剪贴板记录！
            coord.clipboard_mgr().rollback_clipboard_update_for_retry(seq);
            let idx = CLIPBOARD_OPEN_RETRY_COUNT.fetch_add(1, Ordering::AcqRel) as usize;
            if idx < CLIPBOARD_OPEN_RETRY_DELAYS_MS.len() && hwnd_raw != 0 {
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::SetTimer(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        crate::message_loop::TIMER_ID_CLIPBOARD_DEBOUNCE,
                        CLIPBOARD_OPEN_RETRY_DELAYS_MS[idx],
                        None,
                    );
                }
            } else {
                CLIPBOARD_OPEN_RETRY_COUNT.store(0, Ordering::Release);
            }
        }
        ClipboardCaptureOutcome::Captured { .. } => {
            CLIPBOARD_OPEN_RETRY_COUNT.store(0, Ordering::Release);
            if coord.clipboard_mgr().paste_queue().is_recording_fast() {
                let _ = sync_paste_queue_state_everywhere(coord);
            }
        }
        ClipboardCaptureOutcome::DeferredImageScheduled | ClipboardCaptureOutcome::Skipped => {
            CLIPBOARD_OPEN_RETRY_COUNT.store(0, Ordering::Release);
        }
    }
}

/// 呼出并全量同步 P2 GPUI 剪贴板窗口（唤起前追平剪贴板 + 首屏 48 条快路径 + 异步全量 5000 条 + 多屏混合 DPI 求解）。
pub fn show_clipboard_window_with_sync(
    coord: &Arc<P1RuntimeCoordinator>,
    source: &str,
    preserve_focus: bool,
) {
    let _ = try_show_clipboard_window_with_sync(coord, source, preserve_focus);
}

/// 可向调用方返回失败原因的剪贴板窗口呼出同步入口。
pub(crate) fn try_show_clipboard_window_with_sync(
    coord: &Arc<P1RuntimeCoordinator>,
    source: &str,
    preserve_focus: bool,
) -> Result<(), String> {
    ensure_app_meta_loaded_from_disk(coord.clipboard_mgr().data_dir());
    sync_system_clipboard_if_needed(coord);

    let now_ms = monotonic_ms();
    if active_clipboard_popup_hwnd() == 0
        && let Some(clip_hwnd) =
            find_clipboard_window_hwnd(coord.registry().resident_pid(ResidentRole::GpuiHost))
    {
        set_active_clipboard_popup_hwnd(clip_hwnd.0 as isize);
    }
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let valid_fg = normalize_valid_target_hwnd(fg_hwnd, None);
    let epoch = CLIPBOARD_SHOW_EPOCH.fetch_add(1, Ordering::AcqRel);
    notify_popup_show_epoch_hint(epoch);

    let (pinned, maximized, trash_mode, last_query, last_kind, last_group_id) =
        if let Ok(mut g) = bridge_ui_state().lock() {
            g.visible = true;
            g.focused = !preserve_focus;
            g.pending_reveal = true;
            g.pending_reveal_since_ms = now_ms;
            g.show_time_ms = now_ms;
            g.current_show_epoch = epoch;
            g.in_size_move = false;
            if let Some(vh) = valid_fg {
                g.previous_foreground_hwnd = vh.0 as isize;
            } else if g.previous_foreground_hwnd != 0 {
                let prev = HWND(g.previous_foreground_hwnd as *mut c_void);
                if normalize_valid_target_hwnd(prev, None).is_none() {
                    g.previous_foreground_hwnd = 0;
                }
            }
            g.drag_session_hold = false;
            (
                g.pinned,
                g.maximized,
                g.trash_mode,
                g.last_query.clone(),
                g.last_kind.clone(),
                g.last_group_id.clone(),
            )
        } else {
            (false, false, false, String::new(), "all".to_string(), String::new())
        };
    overlay_nav::clear_cached_modal_typing();
    if preserve_focus {
        overlay_nav::invalidate_pending_focus_requests();
    }
    overlay_nav::set_keyboard_nav_armed(preserve_focus);
    overlay_nav::arm_interactive_focus_grace(if preserve_focus {
        0
    } else {
        overlay_nav::INTERACTIVE_FOCUS_GRACE_MS
    });
    overlay_nav::clear_consumed_nav_vks();

    if let Err(err) = coord.registry().ensure_resident(
        ResidentRole::GpuiHost,
        Some(Arc::clone(coord.bridge())),
        None,
        preserve_focus,
        now_ms,
    ) {
        if let Ok(mut g) = bridge_ui_state().lock() {
            g.visible = false;
            g.pending_reveal = false;
        }
        overlay_nav::set_keyboard_nav_armed(false);
        t3k_warn!("拉起 GpuiHost 以显示剪贴板失败: {err}");
        return Err(format!("GpuiHost ensure_resident failed: {err}"));
    }

    let blobs_dir = coord.clipboard_mgr().blobs_dir();
    send_clipboard_cmd(
        coord,
        "setBlobsDir",
        json!({ "blobsDir": blobs_dir.display().to_string() }),
    );
    send_clipboard_cmd(
        coord,
        "setAppearance",
        build_clipboard_appearance_payload(coord),
    );
    send_clipboard_cmd(coord, "setSettings", build_clipboard_settings_payload(coord));
    push_groups_snapshot(coord);
    send_clipboard_cmd(
        coord,
        "setQueueState",
        coord.clipboard_mgr().paste_queue().to_json(),
    );

    // 首屏快路径：先秒推前 48 条，立即弹出窗口，随后后台异步补齐至最多 5000 条
    if trash_mode {
        refresh_current_clipboard_view(coord, 0);
    } else {
        push_items_snapshot(
            coord,
            &last_query,
            &last_kind,
            &last_group_id,
            CLIPBOARD_FIRST_PAINT_LIMIT,
            0,
            None,
            0,
        );
    }

    let s = coord.clipboard_mgr().get_settings();
    let ui_scale = read_configured_ui_scale(coord);
    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let monitors: Vec<MonitorGeometry> = enumerate_system_monitors()
        .iter()
        .filter_map(parse_monitor_geometry)
        .collect();
    let active_dev = monitors
        .iter()
        .find(|m| pt.x >= m.rect.0 && pt.x < m.rect.2 && pt.y >= m.rect.1 && pt.y < m.rect.3)
        .map(|m| m.device_name.clone())
        .unwrap_or_default();

    let eff_w_dip = ((overlay_nav::resolve_effective_width_dip(&s) as f32) * ui_scale)
        .round()
        .max(380.0) as i32;
    let eff_h_dip = ((s.window_height_dip.clamp(360, 1600) as f32) * ui_scale)
        .round()
        .max(360.0) as i32;
    let cfg_store = coord.config_store();
    let (has_anchor, anchor_x, anchor_y, anchor_rel_x, anchor_rel_y, anchor_dev) =
        if s.window_position_mode == "fixed" {
            let rx = cfg_store
                .get_value("/clipboard/fixedRelX")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.5);
            let ry = cfg_store
                .get_value("/clipboard/fixedRelY")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.38);
            (
                s.has_fixed_anchor,
                s.fixed_x,
                s.fixed_y,
                rx,
                ry,
                s.fixed_monitor_device.clone(),
            )
        } else if s.window_position_mode == "remember_last" {
            if s.has_last_anchor {
                let rx = cfg_store
                    .get_value("/clipboard/lastRelX")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.5);
                let ry = cfg_store
                    .get_value("/clipboard/lastRelY")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.38);
                (true, s.last_x, s.last_y, rx, ry, s.last_monitor_device.clone())
            } else if s.has_fixed_anchor {
                let rx = cfg_store
                    .get_value("/clipboard/fixedRelX")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.5);
                let ry = cfg_store
                    .get_value("/clipboard/fixedRelY")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.38);
                (
                    true,
                    s.fixed_x,
                    s.fixed_y,
                    rx,
                    ry,
                    s.fixed_monitor_device.clone(),
                )
            } else {
                (false, 0, 0, 0.5, 0.38, String::new())
            }
        } else {
            (false, 0, 0, 0.5, 0.38, String::new())
        };

    let placement = overlay_nav::resolve_target_placement(
        &overlay_nav::PlacementInput {
            mode: s.window_position_mode.clone(),
            width_dip: eff_w_dip,
            height_dip: eff_h_dip,
            has_anchor,
            anchor_x,
            anchor_y,
            anchor_rel_x,
            anchor_rel_y,
            anchor_monitor_device: anchor_dev,
            has_cursor_pos: true,
            cursor_x: pt.x,
            cursor_y: pt.y,
        },
        &monitors,
        &active_dev,
    );
    let (left, top, right, bottom) = placement.rect;
    let dpi = placement.target_dpi;
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.last_window_rect = Some((left, top, right, bottom));
        g.last_window_dpi = dpi.max(96);
        g.active_hover_preview_image_id = 0;
    }
    let fixed_locked = s.window_position_mode == "fixed" && s.has_fixed_anchor;
    if !preserve_focus {
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
    }
    if !try_send_clipboard_cmd(
        coord,
        "show",
        json!({
            "source": source,
            "rect": { "left": left, "top": top, "right": right, "bottom": bottom },
            "dpi": dpi,
            "preserveFocus": preserve_focus,
            "autoFocusSearch": should_auto_focus_search_on_show(s.auto_focus_search_on_show, preserve_focus),
            "pinned": pinned,
            "maximized": maximized,
            "positionMode": s.window_position_mode,
            "fixedLocked": fixed_locked,
            "lockBounds": s.lock_window_bounds && fixed_locked,
            "sizeLocked": s.lock_window_bounds,
            "splitRatio": s.split_ratio,
            "uiScale": ui_scale,
            "showEpoch": epoch,
        }),
    ) {
        return Err("send clipboard show envelope failed".to_string());
    }

    // 阶段 2：后台补推全量列表（最多 5000 条），避免阻塞首屏弹出延迟
    if !trash_mode {
        let c_bg = Arc::clone(coord);
        let q_bg = last_query;
        let k_bg = last_kind;
        let g_bg = last_group_id;
        let _ = thread::Builder::new()
            .name("t3k-clip-full-sync".to_string())
            .spawn(move || {
                thread::sleep(Duration::from_millis(24));
                let still_same = bridge_ui_state()
                    .lock()
                    .map(|g| {
                        g.visible
                            && !g.trash_mode
                            && g.current_show_epoch == epoch
                            && g.last_query == q_bg
                            && g.last_kind == k_bg
                            && g.last_group_id == g_bg
                    })
                    .unwrap_or(false);
                if still_same {
                    push_items_snapshot(
                        &c_bg,
                        &q_bg,
                        &k_bg,
                        &g_bg,
                        CLIPBOARD_DEFAULT_QUERY_LIMIT,
                        0,
                        None,
                        0,
                    );
                }
            });
    }
    Ok(())
}

/// 捕获当前剪贴板窗口几何作为固定落位锚点（供设置页 `clipboard.captureFixedPlacement` 调用）。
pub fn capture_fixed_placement_from_live_window(
    coord: &P1RuntimeCoordinator,
) -> (bool, ClipboardSettings) {
    let live_rect = bridge_ui_state()
        .lock()
        .ok()
        .and_then(|g| g.visible.then_some((g.last_window_rect, g.last_window_dpi)))
        .and_then(|(r, dpi)| r.map(|rect| (rect, dpi)));
    let Some(((left, top, right, bottom), dpi)) = live_rect else {
        return (false, coord.clipboard_mgr().get_settings());
    };
    let (dev, _, mon_dpi) = resolve_monitor_device_for_point((left + right) / 2, (top + bottom) / 2);
    let eff_dpi = dpi.max(mon_dpi).max(96);
    let scale = (eff_dpi as f32) / 96.0;
    let w_dip = (((right - left) as f32) / scale).round().clamp(380.0, 2400.0) as i32;
    let h_dip = (((bottom - top) as f32) / scale).round().clamp(360.0, 1600.0) as i32;

    let mut s = coord.clipboard_mgr().get_settings();
    s.window_position_mode = "fixed".to_string();
    s.has_fixed_anchor = true;
    s.fixed_x = left;
    s.fixed_y = top;
    s.fixed_monitor_device = dev;
    s.window_width_dip = w_dip;
    s.window_height_dip = h_dip;
    if s.show_preview_pane && !s.minimal_mode {
        s.split_pane_width_dip = w_dip;
    } else {
        s.single_pane_width_dip = w_dip;
    }
    let updated = coord.clipboard_mgr().update_settings(s);
    persist_and_broadcast_clipboard_settings(coord, &updated);
    send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
    (true, updated)
}

fn parse_u64_ids(payload: &Value) -> Vec<u64> {
    payload
        .get("ids")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

fn parse_auto_paste_flag(payload: &Value, default_auto_paste: bool) -> bool {
    if let Some(copy_only) = payload.get("copyOnly").and_then(Value::as_bool)
        && copy_only
    {
        return false;
    }
    payload
        .get("autoPaste")
        .and_then(Value::as_bool)
        .unwrap_or(default_auto_paste)
}

pub fn hide_clipboard_window_and_mark(coord: &P1RuntimeCoordinator, source: &str) {
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.visible = false;
        g.focused = false;
        g.pending_reveal = false;
        g.in_size_move = false;
        g.active_hover_preview_image_id = 0;
    }
    overlay_nav::invalidate_pending_focus_requests();
    overlay_nav::clear_cached_modal_typing();
    overlay_nav::arm_interactive_focus_grace(0);
    overlay_nav::set_keyboard_nav_armed(false);
    overlay_nav::clear_consumed_nav_vks();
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
    send_clipboard_cmd(coord, "hide", json!({ "source": source }));
}

pub(crate) fn set_active_hover_preview_image_id(image_id: u64) {
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.active_hover_preview_image_id = image_id;
    }
}

pub(crate) fn is_clipboard_ready_for_hover_preview() -> bool {
    bridge_ui_state()
        .lock()
        .map(|g| g.visible && !g.in_size_move && !g.in_native_drag && !g.in_modal_dialog)
        .unwrap_or(false)
}

/// 纯策略：判定剪贴板窗口当前上下文是否应直接消费 `F3` 贴图热键（1:1 对齐 `v1.7.25`）。
pub const fn should_consume_contextual_clipboard_pin_paste(
    visible: bool,
    pinned: bool,
    focused: bool,
    active_preview_image_id: u64,
) -> Option<u64> {
    if visible && active_preview_image_id != 0 && (!pinned || focused) {
        Some(active_preview_image_id)
    } else {
        None
    }
}

/// 当历史剪贴板可见且当前聚焦/非置顶选中了图片项时，消费全局 `F3` 贴图热键直接贴出该选中图片。
pub fn try_consume_contextual_clipboard_pin_paste(coord: &Arc<P1RuntimeCoordinator>) -> bool {
    let target_id = bridge_ui_state()
        .lock()
        .ok()
        .and_then(|g| {
            should_consume_contextual_clipboard_pin_paste(
                g.visible,
                g.pinned,
                g.focused,
                g.active_preview_image_id,
            )
        });
    let Some(item_id) = target_id else {
        return false;
    };
    dispatch_pin_clipboard_item_to_overlay(coord, item_id, false, false, None);
    true
}

fn arm_paste_keep_open_grace() {
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.last_paste_keep_open_ms = monotonic_ms();
    }
}

fn parse_plain_text_flag(payload: &Value, default_plain: bool) -> bool {
    payload
        .get("plainTextOnly")
        .or_else(|| payload.get("plainText"))
        .and_then(Value::as_bool)
        .unwrap_or(default_plain)
}

/// 纯策略（1:1 复刻 `main:SlintClipboardWindow::resolveTargetForPaste`）：
/// 当剪贴板面板此前曾获取焦点（`was_focused == true`）且 `prev_valid_unminimized` 有效时，
/// 优先归焦前序目标窗，防止面板隐藏瞬间 Windows 将前景随机切换至其它后台窗导致误贴。
#[inline]
pub(crate) const fn resolve_clipboard_paste_target_priority(
    explicit_target: isize,
    was_focused: bool,
    prev_valid_unminimized: isize,
    fallback_target: isize,
) -> isize {
    if explicit_target != 0 {
        return explicit_target;
    }
    if was_focused && prev_valid_unminimized != 0 {
        return prev_valid_unminimized;
    }
    fallback_target
}

fn resolve_target_for_clipboard_paste(payload: &Value, was_focused: bool) -> isize {
    let explicit = payload
        .get("targetHwnd")
        .and_then(Value::as_i64)
        .unwrap_or(0) as isize;
    if explicit != 0 {
        return explicit;
    }
    let prev = bridge_ui_state()
        .lock()
        .map(|g| g.previous_foreground_hwnd)
        .unwrap_or(0);
    let prev_valid_unminimized = if prev != 0 {
        let h = HWND(prev as *mut c_void);
        normalize_valid_target_hwnd(h, None)
            .filter(|vh| !unsafe { IsIconic(*vh).as_bool() })
            .map_or(0, |vh| vh.0 as isize)
    } else {
        0
    };
    let fallback = resolve_paste_target_hwnd(prev, None).map_or(prev, |h| h.0 as isize);
    resolve_clipboard_paste_target_priority(explicit, was_focused, prev_valid_unminimized, fallback)
}

fn handle_clipboard_paste_item(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0);
    if id == 0 {
        return;
    }
    let Some(item) = coord.clipboard_mgr().get_item_json(id) else {
        return;
    };
    let s = coord.clipboard_mgr().get_settings();
    let auto_paste = parse_auto_paste_flag(payload, s.auto_paste);
    let plain_text = parse_plain_text_flag(payload, s.plain_text_by_default);
    let (pinned, state_focused) = bridge_ui_state()
        .lock()
        .map(|g| (g.pinned, g.focused))
        .unwrap_or((false, false));
    let hide_after = if !auto_paste {
        false
    } else {
        payload
            .get("hideAfter")
            .and_then(Value::as_bool)
            .unwrap_or(s.hide_on_paste && !pinned)
    };
    let fg_is_self = {
        let fg = unsafe { GetForegroundWindow() };
        !fg.0.is_null() && is_clipboard_popup_hwnd(fg)
    };
    let payload_was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let was_focused = state_focused || payload_was_focused || fg_is_self;

    let written = write_history_item_to_os_clipboard(coord.clipboard_mgr(), &item, plain_text);
    if !written {
        t3k_warn!("ClipboardPaste: 写入条目 id={id} 到系统剪贴板失败，跳过自动粘贴");
    }
    if written && s.promote_on_paste {
        let _ = coord.clipboard_mgr().touch_item(id, now_unix_ms());
    }
    let target_hwnd = if written && auto_paste {
        resolve_target_for_clipboard_paste(payload, was_focused)
    } else {
        0
    };
    if hide_after {
        hide_clipboard_window_and_mark(coord, "pasteItem");
    } else if written && auto_paste {
        // 置顶/不关窗粘贴：武装 1200ms 宽限期并暂时退回无焦点态，归焦目标窗安全发键
        arm_paste_keep_open_grace();
        overlay_nav::arm_interactive_focus_grace(0);
        if let Ok(mut g) = bridge_ui_state().lock() {
            g.focused = false;
        }
        send_clipboard_cmd(coord, "setNoActivate", json!({ "noActivate": true }));
    }
    if written && auto_paste {
        if was_focused && target_hwnd != 0 {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
        }
        schedule_synthetic_ctrl_v_paste_v2(
            target_hwnd,
            was_focused,
            Some(Arc::clone(coord.keyboard_hook())),
        );
    }
}

fn handle_clipboard_paste_items(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let ids = parse_u64_ids(payload);
    if ids.is_empty() {
        return;
    }
    let sep = payload
        .get("separator")
        .and_then(Value::as_str)
        .unwrap_or("\n");
    let s = coord.clipboard_mgr().get_settings();
    let auto_paste = parse_auto_paste_flag(payload, s.auto_paste);
    let (pinned, state_focused) = bridge_ui_state()
        .lock()
        .map(|g| (g.pinned, g.focused))
        .unwrap_or((false, false));
    let hide_after = if !auto_paste {
        false
    } else {
        payload
            .get("hideAfter")
            .and_then(Value::as_bool)
            .unwrap_or(s.hide_on_paste && !pinned)
    };
    let fg_is_self = {
        let fg = unsafe { GetForegroundWindow() };
        !fg.0.is_null() && is_clipboard_popup_hwnd(fg)
    };
    let payload_was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let was_focused = state_focused || payload_was_focused || fg_is_self;

    let mut parts = Vec::with_capacity(ids.len());
    let mut included_ids = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(item) = coord.clipboard_mgr().get_item_json(id)
            && let Some(t) = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|x| !x.is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
            && !t.is_empty()
        {
            parts.push(t.to_string());
            included_ids.push(id);
        }
    }
    if parts.is_empty() {
        return;
    }
    let joined = parts.join(sep);
    let written = write_text_and_rich_to_os_clipboard(coord.clipboard_mgr(), &joined, None, None);
    if !written {
        t3k_warn!(
            "ClipboardPaste: 写入批量合并文本 ({} 条) 到系统剪贴板失败，跳过自动粘贴",
            included_ids.len()
        );
    }
    if written && s.promote_on_paste {
        let base_ms = now_unix_ms();
        for (idx, &id) in included_ids.iter().rev().enumerate() {
            let _ = coord
                .clipboard_mgr()
                .touch_item(id, base_ms.saturating_add(idx as u64 + 1));
        }
    }
    let target_hwnd = if written && auto_paste {
        resolve_target_for_clipboard_paste(payload, was_focused)
    } else {
        0
    };
    if hide_after {
        hide_clipboard_window_and_mark(coord, "pasteItemsBatch");
    } else if written && auto_paste {
        arm_paste_keep_open_grace();
        overlay_nav::arm_interactive_focus_grace(0);
        if let Ok(mut g) = bridge_ui_state().lock() {
            g.focused = false;
        }
        send_clipboard_cmd(coord, "setNoActivate", json!({ "noActivate": true }));
    }
    if written && auto_paste {
        if was_focused && target_hwnd != 0 {
            unsafe {
                let _ = AllowSetForegroundWindow(ASFW_ANY);
            }
        }
        schedule_synthetic_ctrl_v_paste_v2(
            target_hwnd,
            was_focused,
            Some(Arc::clone(coord.keyboard_hook())),
        );
    }
}

/// 统一执行「粘贴下一条队列项」（供热键、P3 胶囊与 GPUI 面板三端共用，经单后台串行 worker 投递防覆盖）。
pub fn execute_paste_queue_next(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) -> Value {
    let (popped, completed) = coord.clipboard_mgr().paste_queue().consume_next();
    let hide_after = payload
        .get("hideAfter")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if let Some(item) = popped {
        let s = coord.clipboard_mgr().get_settings();
        let plain = parse_plain_text_flag(payload, s.plain_text_by_default);
        let target_hwnd = resolve_target_for_clipboard_paste(payload, was_focused);
        if hide_after {
            hide_clipboard_window_and_mark(coord, "queuePasteNext");
        } else {
            arm_paste_keep_open_grace();
        }
        enqueue_serial_queue_single_paste(
            Arc::clone(coord),
            item,
            plain,
            target_hwnd,
            if hide_after { PASTE_AFTER_HIDE_DELAY_MS } else { 0 },
        );
        if completed {
            let c_toast = Arc::clone(coord);
            let _ = thread::Builder::new()
                .name("t3k-pq-done-toast".to_string())
                .spawn(move || {
                    if c_toast.registry().resident_pid(ResidentRole::OverlayHost).is_some() {
                        let _ = c_toast.registry().send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd(
                                "toast",
                                "show",
                                json!({ "text": "粘贴队列已全部贴完" }),
                            ),
                            OutboundPriority::Normal,
                        );
                    }
                });
        }
    }
    sync_paste_queue_state_everywhere(coord)
}

/// 统一执行「Tab 自动连续填表」（单后台串行 worker 逐条推进，可被 `Esc` 或 `queueStopAutoFill` 毫秒急停）。
pub fn execute_paste_queue_auto_fill_tab(
    coord: &Arc<P1RuntimeCoordinator>,
    payload: &Value,
) -> Value {
    let hide_after = payload
        .get("hideAfter")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let snap = coord.clipboard_mgr().paste_queue().snapshot();
    if !snap.has_pending() {
        return sync_paste_queue_state_everywhere(coord);
    }
    let s = coord.clipboard_mgr().get_settings();
    let target_hwnd = resolve_target_for_clipboard_paste(payload, was_focused);
    if hide_after {
        hide_clipboard_window_and_mark(coord, "queueAutoFillTab");
    } else {
        arm_paste_keep_open_grace();
    }
    let _ = enqueue_serial_queue_auto_fill_tab(
        Arc::clone(coord),
        s.plain_text_by_default,
        target_hwnd,
        s.paste_queue_tab_delay_ms,
        if hide_after { PASTE_AFTER_HIDE_DELAY_MS } else { 25 },
    );
    sync_paste_queue_state_everywhere(coord)
}

/// 停止正在运行的队列自动连填。
pub fn stop_paste_queue_auto_fill(coord: &Arc<P1RuntimeCoordinator>) -> Value {
    cancel_serial_queue_delivery(false);
    if let Ok(g) = bridge_ui_state().lock() {
        g.auto_fill_cancel.store(true, Ordering::Release);
    }
    coord.clipboard_mgr().paste_queue().set_auto_filling(false);
    sync_paste_queue_state_everywhere(coord)
}

/// `ClipboardNoteSync`（剪贴板 -> 贴图）：将历史条目的备注变更实时推送至匹配的屏幕贴图窗口与 P1 账本。
pub fn sync_clipboard_note_to_pins(coord: &P1RuntimeCoordinator, item_id: u64, note: &str) {
    let content_hash = coord
        .clipboard_mgr()
        .get_item_json(item_id)
        .and_then(|it| {
            it.get("contentHash")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_default();

    let pins = coord.ledger().snapshot().pins;
    let now = monotonic_ms();
    for mut pin in pins {
        let matched = (pin.clipboard_item_id != 0 && pin.clipboard_item_id == item_id)
            || (!content_hash.is_empty() && pin.content_hash == content_hash);
        if !matched || pin.note_text == note {
            continue;
        }
        let pid = pin.pin_id;
        pin.note_text = note.to_string();
        let _ = coord.ledger().update_pin_metadata(pin, now);
        if coord
            .registry()
            .resident_pid(ResidentRole::OverlayHost)
            .is_some()
        {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd(
                    "pin",
                    "setNote",
                    json!({ "pinId": pid, "noteText": note }),
                ),
                OutboundPriority::Normal,
            );
        }
    }
}

/// 将剪贴板条目投递至 P3 屏幕贴图（支持图片 / 文本 / 颜色 + 自动 OCR / 自动翻译 + 拖出落点坐标）。
fn dispatch_pin_clipboard_item_to_overlay(
    coord: &Arc<P1RuntimeCoordinator>,
    item_id: u64,
    auto_ocr: bool,
    auto_translate: bool,
    drop_point: Option<(i32, i32)>,
) {
    let Some(item) = coord.clipboard_mgr().get_item_json(item_id) else {
        return;
    };
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("text");
    let note = item.get("note").and_then(Value::as_str).unwrap_or("");
    let content_hash = item
        .get("contentHash")
        .and_then(Value::as_str)
        .unwrap_or("");

    let mut payload = json!({
        "clipboardItemId": item_id,
        "contentHash": content_hash,
        "noteText": note,
        "autoOcr": auto_ocr,
        "autoTranslate": auto_translate,
        "kind": kind,
    });
    if let Some((dx, dy)) = drop_point {
        payload["dropX"] = json!(dx);
        payload["dropY"] = json!(dy);
    }

    match kind {
        "image" => {
            let rel = item
                .get("imageFile")
                .or_else(|| item.get("imagePath"))
                .or_else(|| item.get("blobFile"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if rel.is_empty() {
                return;
            }
            let full = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), rel);
            payload["imagePath"] = json!(full.display().to_string());
        }
        "text" | "color" => {
            let txt = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
                .or_else(|| item.get("colorHex").and_then(Value::as_str))
                .unwrap_or("");
            if txt.is_empty() {
                return;
            }
            payload["text"] = json!(txt);
            if kind == "color" {
                payload["colorHex"] = json!(item.get("colorHex").and_then(Value::as_str).unwrap_or(""));
            }
        }
        _ => return,
    }

    let _ = coord.registry().ensure_resident(
        ResidentRole::OverlayHost,
        Some(Arc::clone(coord.bridge())),
        None,
        true,
        monotonic_ms(),
    );
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("pin", "createFromShm", payload),
        OutboundPriority::ControlHigh,
    );

    let s = coord.clipboard_mgr().get_settings();
    let pinned = bridge_ui_state().lock().map(|g| g.pinned).unwrap_or(false);
    let should_hide = if drop_point.is_some() {
        overlay_nav::should_hide_clipboard_after_pin(s.hide_on_pin, pinned, auto_ocr, auto_translate)
            && !s.keep_open_after_drag
    } else {
        overlay_nav::should_hide_clipboard_after_pin(s.hide_on_pin, pinned, auto_ocr, auto_translate)
    };
    if should_hide {
        hide_clipboard_window_and_mark(coord, "pinItem");
    } else {
        arm_paste_keep_open_grace();
    }
}

/// 切换预览栏 / 简洁模式时按 `singlePaneWidthDip` / `splitPaneWidthDip` 自动调整窗口宽度。
fn apply_adaptive_mode_width_resize(coord: &P1RuntimeCoordinator, settings: &ClipboardSettings) {
    if settings.lock_window_bounds {
        return;
    }
    let (mut rect_opt, dpi, maximized) = bridge_ui_state()
        .lock()
        .map(|g| (g.last_window_rect, g.last_window_dpi, g.maximized))
        .unwrap_or((None, 96, false));
    if maximized {
        return;
    }
    if rect_opt.is_none() {
        rect_opt = query_clipboard_window_rect(coord.registry().resident_pid(ResidentRole::GpuiHost));
    }
    let Some((left, top, _right, bottom)) = rect_opt else {
        return;
    };
    let single_mode = settings.minimal_mode || !settings.show_preview_pane;
    let target_w_dip = if single_mode {
        settings.single_pane_width_dip.clamp(380, 1200)
    } else {
        settings.split_pane_width_dip.clamp(540, 2400)
    };
    let (_, work, mon_dpi) = resolve_monitor_device_for_point(left + 20, top + 20);
    let eff_dpi = dpi.max(mon_dpi).max(96);
    let scale = (eff_dpi as f32) / 96.0;
    let new_w = ((target_w_dip as f32) * scale)
        .round()
        .clamp(380.0, (work.2 - work.0 - 24).max(380) as f32) as i32;
    let new_left = left.clamp(work.0 + 8, (work.2 - new_w - 8).max(work.0 + 8));
    let new_right = new_left + new_w;
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.last_window_rect = Some((new_left, top, new_right, bottom));
    }
    send_clipboard_cmd(
        coord,
        "applyBounds",
        json!({
            "left": new_left,
            "top": top,
            "right": new_right,
            "bottom": bottom,
            "maximized": false,
        }),
    );
}

fn push_undo_toast_if_soft_deleted(coord: &P1RuntimeCoordinator, ids: Vec<u64>) {
    if ids.is_empty() {
        return;
    }
    if coord.clipboard_mgr().get_settings().trash_retention_days == 0 {
        return;
    }
    let count = ids.len();
    overlay_nav::arm_undo_toast_deadline(5500);
    send_clipboard_cmd(
        coord,
        "showUndoToast",
        json!({ "ids": ids, "count": count }),
    );
}

/// 构造 P4 `--worker=shell-dialog` 保存图片作业载荷（严格对齐 `ShellDialogRequest` 契约）。
pub(crate) fn build_save_image_shell_dialog_job(default_file_name: &str) -> Value {
    json!({
        "mode": "save_file",
        "title": "Save Image As",
        "defaultFileName": default_file_name,
        "defaultExtension": "png",
        "filters": [
            { "label": "PNG Image", "pattern": "*.png" },
            { "label": "All Files", "pattern": "*.*" },
        ],
    })
}

/// 解析 P4 `--worker=shell-dialog` 输出结果路径（兼容 `selectedPath` / `selectedPaths` / `path`）。
pub(crate) fn parse_shell_dialog_selected_path(res: &Value) -> Option<String> {
    if res.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    res.get("selectedPath")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            res.get("selectedPaths")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .or_else(|| {
            res.get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        })
        .map(str::to_string)
}

fn save_image_item_as_async(coord: &Arc<P1RuntimeCoordinator>, item_id: u64) {
    let Some(item) = coord.clipboard_mgr().get_item_json(item_id) else {
        return;
    };
    let rel = item
        .get("imageFile")
        .or_else(|| item.get("imagePath"))
        .or_else(|| item.get("blobFile"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if rel.is_empty() {
        return;
    }
    let src_path = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), &rel);
    if !src_path.is_file() {
        return;
    }
    let note_stem: String = item
        .get("note")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(64)
        .collect();
    let default_name = if !note_stem.is_empty() {
        format!("{note_stem}.png")
    } else {
        format!("clipboard_{item_id}.png")
    };

    if let Ok(mut g) = bridge_ui_state().lock() {
        g.in_modal_dialog = true;
    }
    let reg = Arc::clone(coord.registry());
    let data_dir = coord.data_dir().to_path_buf();
    let _ = thread::Builder::new()
        .name("t3k-clip-save-as".to_string())
        .spawn(move || {
            struct ModalGuard;
            impl Drop for ModalGuard {
                fn drop(&mut self) {
                    if let Ok(mut g) = bridge_ui_state().lock() {
                        g.in_modal_dialog = false;
                    }
                }
            }
            let _modal_guard = ModalGuard;
            let job = build_save_image_shell_dialog_job(&default_name);
            let res = crate::rpc_domains::dispatch_p4_worker_job(
                &reg,
                &data_dir,
                crate::managed_registry::WorkerMode::ShellDialog,
                job,
            );
            if let Some(dst) = parse_shell_dialog_selected_path(&res) {
                let _ = std::fs::copy(&src_path, dst);
            }
        });
}

mod inbound_events;
pub(crate) use inbound_events::handle_gpui_inbound_event;

/// 统一执行托盘菜单 (`tray.action`) 与超级面板 (`superpanel:actionInvoked`) 动作，彻底告别空转。
fn send_gpui_resident_cmd(
    coord: &Arc<P1RuntimeCoordinator>,
    now_ms: u64,
    grant_fg: bool,
    target: &str,
    method: &str,
    payload: Value,
) -> Result<(), String> {
    let _ = coord.check_and_recover_hung_resident(ResidentRole::GpuiHost, now_ms);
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
    if grant_fg {
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
    }
    if !coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::cmd(target, method, payload),
        OutboundPriority::ControlHigh,
    ) {
        return Err(format!("send_resident_envelope({target}.{method}) failed"));
    }
    Ok(())
}

pub(crate) fn execute_tray_or_panel_action(
    coord: &Arc<P1RuntimeCoordinator>,
    action: &str,
    payload: &Value,
) -> Result<Value, String> {
    let now_ms = monotonic_ms();
    let source = payload
        .get("source")
        .and_then(Value::as_str)
        .unwrap_or("");

    match action {
        "openSettings" | "settings" => {
            let page = payload
                .get("page")
                .or_else(|| payload.get("navId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let sub_tab = payload
                .get("subTab")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let (cmd, cmd_payload) = if let Some(p) = page {
                if let Some(st) = sub_tab {
                    ("navigate", json!({ "page": p, "subTab": st }))
                } else {
                    ("navigate", json!({ "page": p }))
                }
            } else {
                ("show", json!({}))
            };
            send_gpui_resident_cmd(coord, now_ms, true, "settings", cmd, cmd_payload)?;
        }
        "openAbout" | "about" => {
            send_gpui_resident_cmd(
                coord,
                now_ms,
                false,
                "settings",
                "navigate",
                json!({ "page": "about" }),
            )?;
        }
        "search" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Toggle Search")?;
        }
        "todo" => {
            send_gpui_resident_cmd(coord, now_ms, false, "todo", "show", json!({}))?;
        }
        "clipboard" => {
            try_show_clipboard_window_with_sync(coord, "tray", false)?;
        }
        "screenshot" | "capture" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Screenshot")?;
        }
        "recording" | "record" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Record")?;
        }
        "ocr" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "OCR")?;
        }
        "pin_paste" | "pinPaste" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Pin Paste")?;
        }
        "translate" if source == "trayLeftClick" => {
            // 1:1 对齐 main:src/main.cpp:1991-1995：托盘左键快捷“翻译”弹出轻量划词/剪贴板快译浮窗，而非独立大工作台
            let c_bg = Arc::clone(coord);
            thread::Builder::new()
                .name("t3k-tray-quick-tr".to_string())
                .spawn(move || {
                    let mut pt = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut pt) };
                    let mut text = crate::runtime_inbound::capture_selection_text_nondestructive(&c_bg);
                    if text.trim().is_empty() {
                        text = crate::builtin_commands_wiring::read_current_clipboard_unicode_text()
                            .unwrap_or_default();
                    }
                    if c_bg
                        .registry()
                        .ensure_resident(
                            ResidentRole::OverlayHost,
                            Some(Arc::clone(c_bg.bridge())),
                            None,
                            false,
                            monotonic_ms(),
                        )
                        .is_ok()
                    {
                        let _ = c_bg
                            .registry()
                            .grant_foreground_if_needed(ResidentRole::OverlayHost, false);
                        let _ = c_bg.registry().send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd(
                                "translate",
                                "showQuickPopup",
                                json!({
                                    "sourceText": text,
                                    "text": text,
                                    "x": pt.x,
                                    "y": pt.y,
                                }),
                            ),
                            OutboundPriority::ControlHigh,
                        );
                    }
                })
                .map_err(|e| format!("spawn tray quick translate failed: {e}"))?;
        }
        "translate" | "translator" => {
            send_gpui_resident_cmd(coord, now_ms, false, "translator", "show", json!({}))?;
        }
        "screenAnnotator" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Screen Annotator")?;
        }
        "pauseGesture" => {
            crate::runtime_inbound::try_dispatch_named_hotkey_action(coord, "Pause Gestures")?;
        }
        "emergencyFlush" => {
            let _ = input_exec::execute_emergency_modifier_flush();
            coord.arbitrator().set_context_bit(
                t3k_hooks::input_context_bits::CAPTURE_OVERLAY
                    | t3k_hooks::input_context_bits::CAPTURE_FREEZE
                    | t3k_hooks::input_context_bits::RECORDING
                    | t3k_hooks::input_context_bits::WINDOW_PICKER_MODAL
                    | t3k_hooks::input_context_bits::UI_RECORDING_HOTKEY
                    | t3k_hooks::input_context_bits::SESSION_LOCKED
                    | t3k_hooks::input_context_bits::POWER_SUSPENDED
                    | t3k_hooks::input_context_bits::REMOTE_SESSION,
                false,
            );
            if let Some(hk) = coord.hotkey_manager() {
                let _ = hk.set_paused(false);
                let _ = hk.set_capture_modal_suspended(false);
                let _ = hk.set_remote_suspended(false);
            }
        }
        "restartElevated" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.restartElevated".to_string(),
                trace_id: "tray-elev".to_string(),
                payload: json!({}),
            });
            let cancelled = resp
                .data
                .as_ref()
                .and_then(|d| d.get("cancelled").and_then(Value::as_bool))
                == Some(true);
            let confirmed = resp.ok
                && resp.data.as_ref().is_some_and(|d| {
                    d.get("success").and_then(Value::as_bool) == Some(true) && !cancelled
                });
            if !confirmed {
                return Err(if cancelled {
                    "restartElevated cancelled by user".to_string()
                } else {
                    resp.error
                        .map(|e| e.message)
                        .unwrap_or_else(|| "restartElevated failed".to_string())
                });
            }
            coord.post_close_to_bound_hwnd();
        }
        "restartDemoted" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.restartDemoted".to_string(),
                trace_id: "tray-dem".to_string(),
                payload: json!({}),
            });
            let cancelled = resp
                .data
                .as_ref()
                .and_then(|d| d.get("cancelled").and_then(Value::as_bool))
                == Some(true);
            let confirmed = resp.ok
                && resp.data.as_ref().is_some_and(|d| {
                    d.get("success").and_then(Value::as_bool) == Some(true) && !cancelled
                });
            if !confirmed {
                return Err(if cancelled {
                    "restartDemoted cancelled by user".to_string()
                } else {
                    resp.error
                        .map(|e| e.message)
                        .unwrap_or_else(|| "restartDemoted failed".to_string())
                });
            }
            coord.post_close_to_bound_hwnd();
        }
        "exit" | "quit" => {
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.requestQuit".to_string(),
                trace_id: "tray-exit".to_string(),
                payload: json!({}),
            });
            if !resp.ok {
                return Err(resp
                    .error
                    .map(|e| e.message)
                    .unwrap_or_else(|| "app.requestQuit failed".to_string()));
            }
            coord.post_close_to_bound_hwnd();
        }
        other if other.starts_with("preset.") || other.starts_with("workflow.") => {
            let last_ctx = crate::runtime_inbound::superpanel_ctx::last_captured_context();
            let mut wf_payload = json!({ "id": other });
            if let Some(obj) = wf_payload.as_object_mut() {
                if let Some(param) = payload
                    .get("param")
                    .or_else(|| payload.get("commandParam"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    obj.insert("param".to_string(), json!(param));
                }
                let input_text = payload
                    .get("input")
                    .or_else(|| payload.get("text"))
                    .or_else(|| payload.get("selectedText"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        if !last_ctx.selected_text.is_empty() {
                            last_ctx.selected_text.clone()
                        } else {
                            last_ctx.clipboard_text.clone()
                        }
                    });
                if !input_text.is_empty() {
                    obj.insert("input".to_string(), json!(input_text));
                }
                let files = payload
                    .get("files")
                    .or_else(|| payload.get("selectedFiles"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_else(|| {
                        last_ctx
                            .selected_files
                            .iter()
                            .map(|f| json!(f))
                            .collect()
                    });
                if !files.is_empty() {
                    obj.insert("files".to_string(), Value::Array(files));
                }
                let ctx_val = payload.get("context").cloned().unwrap_or_else(|| {
                    json!({
                        "activeApp": last_ctx.foreground_process,
                        "windowTitle": last_ctx.foreground_title,
                        "editable": last_ctx.is_editable_focus,
                        "selectedText": last_ctx.selected_text,
                        "selectedFiles": last_ctx.selected_files,
                    })
                });
                obj.insert("context".to_string(), ctx_val);
                if let Some(draft_id) = payload.get("approvedDraftId") {
                    obj.insert("approvedDraftId".to_string(), draft_id.clone());
                }
                if let Some(ext) = payload.get("externalChannel") {
                    obj.insert("externalChannel".to_string(), ext.clone());
                }
            }
            let resp = coord.bridge().dispatch_sync(RpcRequest {
                method: "workflow.execute".to_string(),
                trace_id: "superpanel-wf".to_string(),
                payload: wf_payload,
            });
            if !resp.ok {
                return Err(resp
                    .error
                    .map(|e| format!("{}: {}", e.code, e.message))
                    .unwrap_or_else(|| format!("workflow.execute failed: {other}")));
            }
        }
        other => {
            let param = payload
                .get("param")
                .or_else(|| payload.get("commandParam"))
                .and_then(Value::as_str)
                .unwrap_or("");
            input_exec::execute_builtin_command_code(
                other,
                param,
                coord.actions_bus(),
                coord.bridge(),
            )?;
        }
    }
    Ok(json!({ "success": true, "dispatched": action }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{HostBootConfig, HostCompositionRoot};
    use t3k_isolation::RuntimeNamespace;

    fn make_bridge_test_root(tag: &str) -> (HostCompositionRoot, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("t3k_clip_mod_{tag}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kClipMod_{tag}_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        (root, dir)
    }

    #[test]
    fn persist_clipboard_settings_uses_merge_patch_preserving_dlp_and_fixed_rel_anchors() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let (root, dir) = make_bridge_test_root("MergePatch");
        let coord = root.coordinator();
        let cfg = coord.config_store();
        let _ = cfg.set_value("/clipboard/dlp/ttlSeconds", json!(600));
        let _ = cfg.set_value("/clipboard/dlp/excludePasswordManagers", json!(true));
        let _ = cfg.set_value("/clipboard/fixedRelX", json!(0.25));
        let _ = cfg.set_value("/clipboard/fixedRelY", json!(0.35));
        let _ = cfg.set_value("/clipboard/lastRelX", json!(0.4));
        let _ = cfg.set_value("/clipboard/lastRelY", json!(0.5));

        let mut s = coord.clipboard_mgr().get_settings();
        s.window_width_dip = 920;
        s.lock_window_bounds = true;
        persist_and_broadcast_clipboard_settings(&coord, &s);

        assert_eq!(cfg.get_value("/clipboard/dlp/ttlSeconds"), Some(json!(600)));
        assert_eq!(
            cfg.get_value("/clipboard/dlp/excludePasswordManagers"),
            Some(json!(true))
        );
        assert_eq!(cfg.get_value("/clipboard/fixedRelX"), Some(json!(0.25)));
        assert_eq!(cfg.get_value("/clipboard/fixedRelY"), Some(json!(0.35)));
        assert_eq!(cfg.get_value("/clipboard/lastRelX"), Some(json!(0.4)));
        assert_eq!(cfg.get_value("/clipboard/lastRelY"), Some(json!(0.5)));
        assert_eq!(cfg.get_value("/clipboard/windowWidthDip"), Some(json!(920)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn appearance_and_settings_payloads_keep_dark_theme_and_hotkey_geometry_fields() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let (root, dir) = make_bridge_test_root("AppearanceHotSync");
        let coord = root.coordinator();
        let cfg = coord.config_store();
        let _ = cfg.set_value("/general/theme", json!("dark"));
        let _ = cfg.set_value("/general/accentColor", json!("cyan"));
        let _ = cfg.set_value("/general/surfaceMaterial", json!("acrylic"));
        let _ = cfg.set_value("/general/uiScale", json!(1.25));
        let _ = cfg.set_value("/general/language", json!("ar"));
        let _ = cfg.set_value("/hotkeys/Clipboard", json!("Ctrl+Shift+V"));

        let app = build_clipboard_appearance_payload(&coord);
        assert_eq!(app["dark"], json!(true));
        assert_eq!(app["accentColor"], json!("cyan"));
        assert_eq!(app["surfaceMaterial"], json!("acrylic"));
        assert_eq!(app["uiScale"], json!(1.25));
        assert_eq!(app["languageTag"], json!("ar"));
        assert_eq!(app["isRtl"], json!(true));

        let mut s = coord.clipboard_mgr().get_settings();
        s.window_width_dip = 880;
        s.window_height_dip = 620;
        s.lock_window_bounds = true;
        s.paste_queue_show_overlay = false;
        s.paste_queue_auto_fill_hotkey = "Ctrl+Shift+Tab".to_string();
        coord.clipboard_mgr().update_settings(s);

        let sp = build_clipboard_settings_payload(&coord);
        assert_eq!(sp["windowWidthDip"], json!(880));
        assert_eq!(sp["windowHeightDip"], json!(620));
        assert_eq!(sp["lockWindowBounds"], json!(true));
        assert_eq!(sp["pasteQueueShowOverlay"], json!(false));
        assert_eq!(sp["pasteQueueAutoFillHotkey"], json!("Ctrl+Shift+Tab"));
        assert_eq!(sp["hotkey"], json!("Ctrl+Shift+V"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn superpanel_action_invoked_routes_workflow_and_builtin_without_unknown_method() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let (root, dir) = make_bridge_test_root("SuperPanelRouting");
        let coord = root.coordinator();

        // 1. 真实 HostCompositionRoot 已挂载 workflow.execute：preset.* 必须成功命中真实工作流管线
        let wf_res = execute_tray_or_panel_action(
            &coord,
            "preset.clean_copy",
            &json!({ "input": "  hello   world  ", "param": "trim" }),
        );
        assert!(wf_res.is_ok(), "{wf_res:?}");

        // 2. 未知 workflow.* 必须经 workflow.execute 返回 WORKFLOW_NOT_FOUND，绝非 UNKNOWN_METHOD
        let missing_wf = execute_tray_or_panel_action(
            &coord,
            "workflow.nonexistent_w4d2c_check",
            &json!({ "input": "abc" }),
        );
        if let Err(err) = missing_wf {
            assert!(
                !err.contains("UNKNOWN_METHOD"),
                "workflow.* must route to workflow.execute rather than UNKNOWN_METHOD: {err}"
            );
        }

        // 3. builtin.* 经 execute_builtin_command_code 调度，绝不返回 UNKNOWN_METHOD
        let builtin_res = execute_tray_or_panel_action(&coord, "builtin.open_settings", &json!({}));
        if let Err(err) = builtin_res {
            assert!(!err.contains("UNKNOWN_METHOD"), "unexpected UNKNOWN_METHOD: {err}");
        }

        // 4. 验证 inbound_events 的 superpanel:actionInvoked 端到端入口不丢弃 preset.*/workflow.*
        crate::clipboard_ui_bridge::handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event(
                "superpanel",
                "actionInvoked",
                json!({ "actionId": "preset.clean_copy", "input": "a   b" }),
            ),
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
