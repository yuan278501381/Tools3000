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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_clipboard::{ClipboardSettings, PasteQueueItem};
use t3k_extension_sdk::RpcRequest;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_warn;
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow, GetWindowTextW};

use crate::clipboard_win32::{
    build_app_meta_map_for_sources, open_folder_and_select, open_image_in_viewer,
    resolve_blob_path, schedule_smart_drop_paste, schedule_synthetic_ctrl_v_paste,
    send_ctrl_v_once, send_tab_once, write_history_item_to_os_clipboard,
    write_text_and_rich_to_os_clipboard,
};
use crate::input_exec;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};
use crate::settings_compat_rpc::enumerate_system_monitors;

const CLIPBOARD_DEFAULT_QUERY_LIMIT: usize = 200;
const PASTE_AFTER_HIDE_DELAY_MS: u64 = 90;
const CLIPBOARD_PENDING_REVEAL_TIMEOUT_MS: u64 = 1500;

static CLIPBOARD_SHOW_EPOCH: AtomicU64 = AtomicU64::new(1);

/// 剪贴板面板运行期会话状态（保留用户当前筛选态、窗口态、前序前景窗与拖拽态）。
#[derive(Debug)]
struct ClipboardBridgeUiState {
    visible: bool,
    focused: bool,
    pending_reveal: bool,
    pending_reveal_since_ms: u64,
    pinned: bool,
    maximized: bool,
    trash_mode: bool,
    last_query: String,
    last_kind: String,
    last_group_id: String,
    last_limit: usize,
    active_preview_image_id: u64,
    previous_foreground_hwnd: isize,
    current_show_epoch: u64,
    in_native_drag: bool,
    in_modal_dialog: bool,
    drag_session_hold: bool,
    last_window_rect: Option<(i32, i32, i32, i32)>,
    last_window_dpi: u32,
    sent_app_keys: HashSet<String>,
    auto_fill_cancel: Arc<AtomicBool>,
}

impl Default for ClipboardBridgeUiState {
    fn default() -> Self {
        Self {
            visible: false,
            focused: false,
            pending_reveal: false,
            pending_reveal_since_ms: 0,
            pinned: false,
            maximized: false,
            trash_mode: false,
            last_query: String::new(),
            last_kind: "all".to_string(),
            last_group_id: String::new(),
            last_limit: CLIPBOARD_DEFAULT_QUERY_LIMIT,
            active_preview_image_id: 0,
            previous_foreground_hwnd: 0,
            current_show_epoch: 0,
            in_native_drag: false,
            in_modal_dialog: false,
            drag_session_hold: false,
            last_window_rect: None,
            last_window_dpi: 96,
            sent_app_keys: HashSet::new(),
            auto_fill_cancel: Arc::new(AtomicBool::new(false)),
        }
    }
}

fn bridge_ui_state() -> &'static Mutex<ClipboardBridgeUiState> {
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
pub(crate) struct MonitorGeometry {
    pub(crate) device_name: String,
    pub(crate) rect: (i32, i32, i32, i32),
    pub(crate) work_area: (i32, i32, i32, i32),
    pub(crate) dpi: u32,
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

    Some(MonitorGeometry {
        device_name,
        rect: (l, t, l + w, t + h),
        work_area: (wl, wt, wr.max(wl + 1), wb.max(wt + 1)),
        dpi,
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

/// 纯函数：依据工作区、光标点、DPI 与配置宽高计算屏幕安全钳制的剪贴板弹出物理矩形。
pub fn compute_clipboard_popup_rect(
    cursor: (i32, i32),
    work: (i32, i32, i32, i32),
    dpi: u32,
    width_dip: i32,
    height_dip: i32,
    position_mode: &str,
    fixed_anchor: Option<(i32, i32)>,
) -> (i32, i32, i32, i32) {
    let scale = (dpi.max(96) as f32) / 96.0;
    let work_w = (work.2 - work.0).max(400);
    let work_h = (work.3 - work.1).max(360);
    let w = (((width_dip.clamp(380, 1800)) as f32) * scale)
        .round()
        .clamp(380.0, (work_w - 24).max(380) as f32) as i32;
    let h = (((height_dip.clamp(360, 1200)) as f32) * scale)
        .round()
        .clamp(360.0, (work_h - 24).max(360) as f32) as i32;

    let (raw_left, raw_top) = match position_mode {
        "center" => (work.0 + (work_w - w) / 2, work.1 + (work_h - h) / 2),
        "fixed" | "remember_last" => {
            if let Some((fx, fy)) = fixed_anchor {
                (fx, fy)
            } else {
                (work.0 + (work_w - w) / 2, work.1 + (work_h - h) / 2)
            }
        }
        _ => (cursor.0 - w / 2, cursor.1 - h / 3),
    };

    let margin = (12.0 * scale).round() as i32;
    let min_l = work.0 + margin;
    let max_l = (work.2 - w - margin).max(min_l);
    let min_t = work.1 + margin;
    let max_t = (work.3 - h - margin).max(min_t);
    let left = raw_left.clamp(min_l, max_l);
    let top = raw_top.clamp(min_t, max_t);
    (left, top, left + w, top + h)
}

fn send_clipboard_cmd(coord: &P1RuntimeCoordinator, method: &str, payload: Value) {
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::cmd("clipboard", method, payload),
        OutboundPriority::ControlHigh,
    );
}

/// 将 `ClipboardSettings` 持久化写回 `ConfigStore` (`/clipboard`) 并同步 `/plugins/clipboard/enabled` 与 P2 GPUI 面板。
pub fn persist_and_broadcast_clipboard_settings(
    coord: &P1RuntimeCoordinator,
    settings: &ClipboardSettings,
) {
    if let Ok(val) = serde_json::to_value(settings) {
        let _ = coord.config_store().set_value("/clipboard", val);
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
    }
}

fn build_clipboard_settings_payload(coord: &P1RuntimeCoordinator) -> Value {
    let s = coord.clipboard_mgr().get_settings();
    let pin_hk = coord
        .config_store()
        .get_value("/hotkeys/pinPaste")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "F3".to_string());
    json!({
        "autoPaste": s.auto_paste,
        "plainTextByDefault": s.plain_text_by_default,
        "hidePinnedInOtherCategories": s.hide_pinned_in_other_categories,
        "hideOnBlur": s.hide_on_blur,
        "hideOnPaste": s.hide_on_paste,
        "keepOpenAfterDrag": s.keep_open_after_drag,
        "singleClickPaste": s.single_click_paste,
        "listDensity": s.list_density,
        "rememberDensityPerCategory": s.remember_density_per_category,
        "densityScopeHintDismissed": s.density_scope_hint_dismissed,
        "listDensityByCategory": s.list_density_by_category,
        "showPreviewPane": s.show_preview_pane,
        "minimalMode": s.minimal_mode,
        "hoverPreviewMode": s.hover_preview_mode,
        "windowPositionMode": s.window_position_mode,
        "lockWindowBounds": s.lock_window_bounds,
        "pasteQueuePasteHotkey": s.paste_queue_paste_hotkey,
        "pasteQueueRecordHotkey": s.paste_queue_record_hotkey,
        "pasteQueueHijackCtrlV": s.paste_queue_hijack_ctrl_v,
        "pinPasteHotkey": pin_hk,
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
    json!({
        "dark": dark,
        "accentColor": accent,
        "fontFamily": "auto",
        "languageTag": resolved_lang,
        "isRtl": is_rtl,
        "uiScale": ui_scale,
    })
}

/// 全量推送粘贴队列状态至 P2 GPUI 面板与 P3 悬浮胶囊（唯一事实源：`PasteQueueEngine::to_json()`）。
pub fn sync_paste_queue_state_everywhere(coord: &Arc<P1RuntimeCoordinator>) -> Value {
    let state = coord.clipboard_mgr().paste_queue().to_json();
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
    let sidecar_dir = coord.data_dir().join("editable_layers");
    if !sidecar_dir.is_dir() {
        return false;
    }
    let has_any_sidecar = std::fs::read_dir(&sidecar_dir)
        .ok()
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .any(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(".t3kmark.json"))
        });
    if !has_any_sidecar {
        return false;
    }
    let rel = item
        .get("imageFile")
        .or_else(|| item.get("imagePath"))
        .or_else(|| item.get("blobFile"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if rel.is_empty() {
        return false;
    }
    let full = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), rel);
    let Ok(meta) = std::fs::metadata(&full) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 || meta.len() > 32 * 1024 * 1024 {
        return false;
    }
    let Ok(bytes) = std::fs::read(&full) else {
        return false;
    };
    let Ok(bgra) = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&bytes) else {
        return false;
    };
    let hash = t3k_capture_markup::sidecar::compute_image_pixel_hash_hex(&bgra);
    sidecar_dir.join(format!("{hash}.t3kmark.json")).is_file()
        && sidecar_dir.join(format!("{hash}.base.png")).is_file()
}

fn push_unseen_app_meta_for_snapshot(coord: &P1RuntimeCoordinator, snapshot: &Value) {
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
    let meta_map = build_app_meta_map_for_sources(&unseen_raw);
    if meta_map.is_empty() {
        return;
    }
    if let Ok(mut guard) = bridge_ui_state().lock() {
        for k in meta_map.keys() {
            guard.sent_app_keys.insert(k.clone());
        }
    }
    send_clipboard_cmd(coord, "upsertAppMeta", json!({ "apps": meta_map }));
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
    let snapshot = coord.clipboard_mgr().query_items_json(
        query,
        kind,
        group_id,
        limit.clamp(1, 500),
        offset,
        exclude_pinned,
    );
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
            .query_trash_json(&query, 0, limit.clamp(1, 500));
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

fn is_clipboard_self_window(hwnd: HWND) -> bool {
    if hwnd.0.is_null() {
        return false;
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        return false;
    }
    String::from_utf16_lossy(&buf[..len as usize]) == "Tools3000_ClipboardUi"
}

/// 呼出并全量同步 P2 GPUI 剪贴板窗口（推 blobsDir/外观/配置/分组/完整队列/应用元数据/实时历史快照 + 屏幕安全定位）。
pub fn show_clipboard_window_with_sync(
    coord: &Arc<P1RuntimeCoordinator>,
    source: &str,
    preserve_focus: bool,
) {
    let now_ms = monotonic_ms();
    let fg_hwnd = unsafe { GetForegroundWindow() };
    let fg_before = fg_hwnd.0 as isize;
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.visible = true;
        g.pending_reveal = true;
        g.pending_reveal_since_ms = now_ms;
        if fg_before != 0 && !is_clipboard_self_window(fg_hwnd) {
            g.previous_foreground_hwnd = fg_before;
        }
        g.drag_session_hold = false;
        g.sent_app_keys.clear();
    }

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
        t3k_warn!("拉起 GpuiHost 以显示剪贴板失败: {err}");
        return;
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
    refresh_current_clipboard_view(coord, 0);

    let s = coord.clipboard_mgr().get_settings();
    let ui_scale = read_configured_ui_scale(coord);
    let (cursor, work, dpi) = query_cursor_monitor_metrics();
    let desired_w = if s.show_preview_pane && !s.minimal_mode {
        s.split_pane_width_dip.max(540)
    } else {
        s.single_pane_width_dip.max(380)
    };
    let anchor = if s.window_position_mode == "fixed" && s.has_fixed_anchor {
        Some((s.fixed_x, s.fixed_y))
    } else if s.window_position_mode == "remember_last" && s.has_last_anchor {
        Some((s.last_x, s.last_y))
    } else {
        None
    };
    let (left, top, right, bottom) = compute_clipboard_popup_rect(
        cursor,
        work,
        dpi,
        desired_w,
        s.window_height_dip,
        &s.window_position_mode,
        anchor,
    );
    let epoch = CLIPBOARD_SHOW_EPOCH.fetch_add(1, Ordering::AcqRel);
    let (pinned, maximized) = bridge_ui_state()
        .lock()
        .map(|mut g| {
            g.current_show_epoch = epoch;
            (g.pinned, g.maximized)
        })
        .unwrap_or((false, false));
    let fixed_locked = s.window_position_mode == "fixed" && s.has_fixed_anchor;
    if !preserve_focus {
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
    }
    send_clipboard_cmd(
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
    );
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
    }
    send_clipboard_cmd(coord, "hide", json!({ "source": source }));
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
    let plain_text = payload
        .get("plainText")
        .and_then(Value::as_bool)
        .unwrap_or(s.plain_text_by_default);
    let pinned = bridge_ui_state().lock().map(|g| g.pinned).unwrap_or(false);
    let hide_after = if !auto_paste {
        false
    } else {
        payload
            .get("hideAfter")
            .and_then(Value::as_bool)
            .unwrap_or(s.hide_on_paste && !pinned)
    };
    let was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let written = write_history_item_to_os_clipboard(coord.clipboard_mgr(), &item, plain_text);
    if written && s.promote_on_paste {
        let _ = coord.clipboard_mgr().touch_item(id, now_unix_ms());
    }
    if hide_after {
        hide_clipboard_window_and_mark(coord, "pasteItem");
    }
    if written && auto_paste {
        let restore_hwnd = if was_focused {
            bridge_ui_state()
                .lock()
                .map(|g| g.previous_foreground_hwnd)
                .unwrap_or(0)
        } else {
            0
        };
        schedule_synthetic_ctrl_v_paste(
            if hide_after { PASTE_AFTER_HIDE_DELAY_MS } else { 30 },
            restore_hwnd,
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
    let pinned = bridge_ui_state().lock().map(|g| g.pinned).unwrap_or(false);
    let hide_after = if !auto_paste {
        false
    } else {
        payload
            .get("hideAfter")
            .and_then(Value::as_bool)
            .unwrap_or(s.hide_on_paste && !pinned)
    };
    let was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);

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
    if written && s.promote_on_paste {
        let base_ms = now_unix_ms();
        for (idx, &id) in included_ids.iter().rev().enumerate() {
            let _ = coord
                .clipboard_mgr()
                .touch_item(id, base_ms.saturating_add(idx as u64 + 1));
        }
    }
    if hide_after {
        hide_clipboard_window_and_mark(coord, "pasteItemsBatch");
    }
    if written && auto_paste {
        let restore_hwnd = if was_focused {
            bridge_ui_state()
                .lock()
                .map(|g| g.previous_foreground_hwnd)
                .unwrap_or(0)
        } else {
            0
        };
        schedule_synthetic_ctrl_v_paste(
            if hide_after { PASTE_AFTER_HIDE_DELAY_MS } else { 30 },
            restore_hwnd,
        );
    }
}

/// 将单条队列项写入系统剪贴板（支持历史引用条目与内联文本项）。
fn write_queue_item_to_clipboard(coord: &P1RuntimeCoordinator, item: &PasteQueueItem) -> bool {
    if item.is_inline_text() {
        let txt = if !item.inline_text.is_empty() {
            item.inline_text.as_str()
        } else {
            item.preview.as_str()
        };
        if txt.is_empty() {
            return false;
        }
        return write_text_and_rich_to_os_clipboard(coord.clipboard_mgr(), txt, None, None);
    }
    let Some(hist) = coord.clipboard_mgr().get_item_json(item.history_id) else {
        return false;
    };
    let plain = coord.clipboard_mgr().get_settings().plain_text_by_default;
    write_history_item_to_os_clipboard(coord.clipboard_mgr(), &hist, plain)
}

/// 统一执行「粘贴下一条队列项」（供热键、P3 胶囊与 GPUI 面板三端共用）。
pub fn execute_paste_queue_next(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) -> Value {
    let (popped, _completed) = coord.clipboard_mgr().paste_queue().consume_next();
    let hide_after = payload
        .get("hideAfter")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let was_focused = payload
        .get("wasFocused")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if let Some(item) = popped {
        let written = write_queue_item_to_clipboard(coord, &item);
        if hide_after {
            hide_clipboard_window_and_mark(coord, "queuePasteNext");
        }
        if written {
            let restore_hwnd = if was_focused {
                bridge_ui_state()
                    .lock()
                    .map(|g| g.previous_foreground_hwnd)
                    .unwrap_or(0)
            } else {
                0
            };
            schedule_synthetic_ctrl_v_paste(
                if hide_after { PASTE_AFTER_HIDE_DELAY_MS } else { 25 },
                restore_hwnd,
            );
        }
    }
    sync_paste_queue_state_everywhere(coord)
}

/// 统一执行「Tab 自动连续填表」（逐条消费实时推进进度，可被 `queueStopAutoFill` 即时急停并保留未粘贴项）。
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
    let planned_steps = snap.remaining_count();
    let tab_delay_ms = coord
        .clipboard_mgr()
        .get_settings()
        .paste_queue_tab_delay_ms
        .clamp(15, 2000);

    if hide_after {
        hide_clipboard_window_and_mark(coord, "queueAutoFillTab");
    }

    let cancel_flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut g) = bridge_ui_state().lock() {
        g.auto_fill_cancel.store(true, Ordering::Release);
        g.auto_fill_cancel = Arc::clone(&cancel_flag);
    }
    coord.clipboard_mgr().paste_queue().set_auto_filling(true);
    let initial_state = sync_paste_queue_state_everywhere(coord);

    let coord_bg = Arc::clone(coord);
    let restore_hwnd = if was_focused {
        bridge_ui_state()
            .lock()
            .map(|g| g.previous_foreground_hwnd)
            .unwrap_or(0)
    } else {
        0
    };
    let _ = thread::Builder::new()
        .name("t3k-queue-autofill".to_string())
        .spawn(move || {
            if restore_hwnd != 0 {
                let target = windows::Win32::Foundation::HWND(restore_hwnd as *mut c_void);
                unsafe {
                    if windows::Win32::UI::WindowsAndMessaging::IsWindow(Some(target)).as_bool() {
                        let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                            windows::Win32::UI::WindowsAndMessaging::ASFW_ANY,
                        );
                        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(target);
                    }
                }
            }
            thread::sleep(Duration::from_millis(if hide_after {
                PASTE_AFTER_HIDE_DELAY_MS
            } else {
                40
            }));
            for step_idx in 0..planned_steps {
                if cancel_flag.load(Ordering::Acquire) {
                    break;
                }
                let (popped, completed) = coord_bg.clipboard_mgr().paste_queue().consume_next();
                let Some(item) = popped else {
                    break;
                };
                let _ = sync_paste_queue_state_everywhere(&coord_bg);
                if write_queue_item_to_clipboard(&coord_bg, &item) {
                    thread::sleep(Duration::from_millis(25));
                    if cancel_flag.load(Ordering::Acquire) {
                        break;
                    }
                    send_ctrl_v_once();
                    let has_more = !completed && (step_idx + 1 < planned_steps);
                    if has_more {
                        thread::sleep(Duration::from_millis(u64::from(tab_delay_ms)));
                        if cancel_flag.load(Ordering::Acquire) {
                            break;
                        }
                        send_tab_once();
                        thread::sleep(Duration::from_millis(45));
                    }
                }
            }
            coord_bg
                .clipboard_mgr()
                .paste_queue()
                .set_auto_filling(false);
            let _ = sync_paste_queue_state_everywhere(&coord_bg);
        });
    initial_state
}

/// 停止正在运行的队列自动连填。
pub fn stop_paste_queue_auto_fill(coord: &Arc<P1RuntimeCoordinator>) -> Value {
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
        s.hide_on_pin && !s.keep_open_after_drag && !pinned
    } else {
        s.hide_on_pin && !pinned
    };
    if should_hide {
        hide_clipboard_window_and_mark(coord, "pinItem");
    }
}

/// 切换预览栏 / 简洁模式时按 `singlePaneWidthDip` / `splitPaneWidthDip` 自动调整窗口宽度。
fn apply_adaptive_mode_width_resize(coord: &P1RuntimeCoordinator, settings: &ClipboardSettings) {
    if settings.lock_window_bounds {
        return;
    }
    let (rect_opt, dpi, maximized) = bridge_ui_state()
        .lock()
        .map(|g| (g.last_window_rect, g.last_window_dpi, g.maximized))
        .unwrap_or((None, 96, false));
    if maximized {
        return;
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
pub(crate) fn execute_tray_or_panel_action(
    coord: &Arc<P1RuntimeCoordinator>,
    action: &str,
    _payload: &Value,
) -> Result<Value, String> {
    let now_ms = monotonic_ms();
    match action {
        "openSettings" | "settings" => {
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("settings", "show", json!({})),
                OutboundPriority::ControlHigh,
            );
        }
        "openAbout" | "about" => {
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("settings", "navigate", json!({ "page": "about" })),
                OutboundPriority::ControlHigh,
            );
        }
        "search" => coord.dispatch_named_hotkey_action("Toggle Search"),
        "todo" => {
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("todo", "show", json!({})),
                OutboundPriority::ControlHigh,
            );
        }
        "clipboard" => show_clipboard_window_with_sync(coord, "tray", false),
        "screenshot" | "capture" => coord.dispatch_named_hotkey_action("Screenshot"),
        "recording" | "record" => coord.dispatch_named_hotkey_action("Record"),
        "ocr" => coord.dispatch_named_hotkey_action("OCR"),
        "pin_paste" | "pinPaste" => coord.dispatch_named_hotkey_action("Pin Paste"),
        "translate" | "translator" => {
            let _ = coord.registry().ensure_resident(
                ResidentRole::GpuiHost,
                Some(Arc::clone(coord.bridge())),
                None,
                false,
                now_ms,
            );
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::cmd("translator", "show", json!({})),
                OutboundPriority::ControlHigh,
            );
        }
        "screenAnnotator" => coord.dispatch_named_hotkey_action("Screen Annotator"),
        "pauseGesture" => coord.dispatch_named_hotkey_action("Pause Gestures"),
        "emergencyFlush" => {
            coord.arbitrator().set_context_bit(
                t3k_hooks::input_context_bits::CAPTURE_OVERLAY
                    | t3k_hooks::input_context_bits::CAPTURE_FREEZE
                    | t3k_hooks::input_context_bits::RECORDING
                    | t3k_hooks::input_context_bits::WINDOW_PICKER_MODAL
                    | t3k_hooks::input_context_bits::UI_RECORDING_HOTKEY
                    | t3k_hooks::input_context_bits::SESSION_LOCKED
                    | t3k_hooks::input_context_bits::POWER_SUSPENDED,
                false,
            );
            if let Some(hk) = coord.hotkey_manager() {
                let _ = hk.set_paused(false);
                let _ = hk.set_capture_modal_suspended(false);
            }
        }
        "restartElevated" => {
            let _ = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.restartElevated".to_string(),
                trace_id: "tray-elev".to_string(),
                payload: json!({}),
            });
            coord.post_close_to_bound_hwnd();
        }
        "restartDemoted" => {
            let _ = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.restartDemoted".to_string(),
                trace_id: "tray-dem".to_string(),
                payload: json!({}),
            });
            coord.post_close_to_bound_hwnd();
        }
        "exit" | "quit" => {
            let _ = coord.bridge().dispatch_sync(RpcRequest {
                method: "app.requestQuit".to_string(),
                trace_id: "tray-exit".to_string(),
                payload: json!({}),
            });
            coord.post_close_to_bound_hwnd();
        }
        other => {
            input_exec::execute_builtin_command_code(
                other,
                "",
                coord.actions_bus(),
                coord.bridge(),
            );
        }
    }
    Ok(json!({ "dispatched": action }))
}
