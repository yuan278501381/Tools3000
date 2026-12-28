//! P1 <-> P2 (`Tools3000_GpuiHost.exe`) 剪贴板面板数据/事件总线、托盘锚点与 SuperPanel 桥接 (`clipboard_ui_bridge.rs`)。
//!
//! 职责边界：
//! 1. 呼出剪贴板窗口 (`show_clipboard_window_with_sync`) 时，先向 P2 完整推送
//!    `setBlobsDir` / `setAppearance` / `setSettings` / `setGroups` / `setQueueState` / `setItemsSnapshot`，
//!    再基于光标/显示器工作区与 DPI 计算屏幕安全 `rect` 发送 `clipboard:show`；
//! 2. 承接 P2 `ClipboardAppView` 上行全部 25+ 项交互动作（搜索过滤、详情、置顶、删除、回收站恢复/清空、
//!    分组 CRUD、备注、编辑文本、密度/视图偏好持久化、写剪贴板并自动 Ctrl+V 粘贴、转贴图、入粘贴队列等）；
//! 3. 承接 `superpanel:actionInvoked` 与 `lifecycle:idleExit`，补齐 P1 <-> P2 全量事件闭环；
//! 4. 提供托盘右键弹出真实显示器工作区/DPI 锚点计算与 `tray.action` 16 项动作分发执行器。

use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use t3k_clipboard::ScopedClipboardSession;
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::constants::TAG_INTERNAL_KB;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_CONTROL,
};
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

use crate::input_exec;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};
use crate::settings_compat_rpc::enumerate_system_monitors;

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const CLIPBOARD_DEFAULT_QUERY_LIMIT: usize = 200;
const PASTE_AFTER_HIDE_DELAY_MS: u64 = 90;

static CLIPBOARD_SHOW_EPOCH: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn GetClipboardSequenceNumber() -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
}

/// 查询当前光标位置、所在监视器工作区 (`left, top, right, bottom`) 与有效 DPI（零额外 DLL 导入）。
pub(crate) fn query_cursor_monitor_metrics() -> ((i32, i32), (i32, i32, i32, i32), u32) {
    let mut pt = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pt) };
    let monitors = enumerate_system_monitors();
    let mut chosen: Option<&Value> = None;
    for m in &monitors {
        let l = m.get("left").and_then(Value::as_i64).unwrap_or(0) as i32;
        let t = m.get("top").and_then(Value::as_i64).unwrap_or(0) as i32;
        let w = m.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
        let h = m.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
        if pt.x >= l && pt.x < l + w && pt.y >= t && pt.y < t + h {
            chosen = Some(m);
            break;
        }
    }
    let mon = chosen.or_else(|| monitors.first());
    if let Some(m) = mon {
        let wl = m
            .get("workLeft")
            .or_else(|| m.get("left"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let wt = m
            .get("workTop")
            .or_else(|| m.get("top"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        let wr = m
            .get("workRight")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or_else(|| {
                wl + m.get("workWidth").or_else(|| m.get("width")).and_then(Value::as_i64).unwrap_or(1920) as i32
            });
        let wb = m
            .get("workBottom")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or_else(|| {
                wt + m.get("workHeight").or_else(|| m.get("height")).and_then(Value::as_i64).unwrap_or(1040) as i32
            });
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
        return ((pt.x, pt.y), (wl, wt, wr, wb), dpi);
    }
    ((pt.x, pt.y), (0, 0, 1920, 1040), 96)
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
    })
}

fn build_queue_state_payload(coord: &P1RuntimeCoordinator) -> Value {
    let snap = coord.clipboard_mgr().paste_queue_snapshot();
    let next_preview = snap
        .current_item()
        .map(|it| it.preview.as_str())
        .unwrap_or("");
    json!({
        "active": snap.active,
        "recording": snap.recording,
        "remaining": snap.remaining_count(),
        "total": snap.items.len(),
        "nextPreview": next_preview,
    })
}

fn push_items_snapshot(
    coord: &P1RuntimeCoordinator,
    query: &str,
    kind: &str,
    group_id: &str,
    limit: usize,
    offset: usize,
    request_seq: u64,
) {
    let s = coord.clipboard_mgr().get_settings();
    let exclude_pinned = s.hide_pinned_in_other_categories && !kind.is_empty() && kind != "all";
    let snapshot = coord.clipboard_mgr().query_items_json(
        query,
        kind,
        group_id,
        limit.clamp(1, 500),
        offset,
        exclude_pinned,
    );
    send_clipboard_cmd(
        coord,
        "setItemsSnapshot",
        json!({ "requestSeq": request_seq, "snapshot": snapshot }),
    );
}

fn push_groups_snapshot(coord: &P1RuntimeCoordinator) {
    let groups = coord.clipboard_mgr().list_groups_json();
    send_clipboard_cmd(coord, "setGroups", json!({ "groups": groups }));
}

/// 呼出并全量同步 P2 GPUI 剪贴板窗口（推 blobsDir/外观/配置/分组/队列/实时历史快照 + 屏幕安全定位）。
pub fn show_clipboard_window_with_sync(
    coord: &Arc<P1RuntimeCoordinator>,
    source: &str,
    preserve_focus: bool,
) {
    let now_ms = monotonic_ms();
    if let Err(err) = coord.registry().ensure_resident(
        ResidentRole::GpuiHost,
        Some(Arc::clone(coord.bridge())),
        None,
        false,
        now_ms,
    ) {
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
    send_clipboard_cmd(coord, "setQueueState", build_queue_state_payload(coord));
    push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);

    let s = coord.clipboard_mgr().get_settings();
    let (cursor, work, dpi) = query_cursor_monitor_metrics();
    let desired_w = if s.show_preview_pane {
        s.split_pane_width_dip.max(s.window_width_dip)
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
    send_clipboard_cmd(
        coord,
        "show",
        json!({
            "source": source,
            "rect": { "left": left, "top": top, "right": right, "bottom": bottom },
            "dpi": dpi,
            "preserveFocus": preserve_focus,
            "autoFocusSearch": s.auto_focus_search_on_show,
            "pinned": false,
            "maximized": false,
            "positionMode": s.window_position_mode,
            "fixedLocked": s.has_fixed_anchor,
            "lockBounds": s.lock_window_bounds,
            "sizeLocked": s.lock_window_bounds,
            "showEpoch": epoch,
        }),
    );
}

struct InternalClipboardBypassGuard<'a> {
    mgr: &'a t3k_clipboard::ClipboardManager,
}

impl Drop for InternalClipboardBypassGuard<'_> {
    fn drop(&mut self) {
        let final_seq = unsafe { GetClipboardSequenceNumber() };
        self.mgr.end_internal_clipboard_bypass(final_seq);
    }
}

fn write_unicode_text_to_os_clipboard(coord: &P1RuntimeCoordinator, text: &str) -> bool {
    coord.clipboard_mgr().begin_internal_clipboard_bypass();
    let _bypass = InternalClipboardBypassGuard {
        mgr: coord.clipboard_mgr(),
    };
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 5, 10, Some(Duration::from_millis(200))) {
        return false;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let _ = EmptyClipboard();
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if h.is_null() {
            return false;
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(h);
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), ptr.cast::<u8>(), bytes);
        let _ = GlobalUnlock(h);
        let ok = !SetClipboardData(CF_UNICODETEXT, h).is_null();
        if !ok {
            let _ = GlobalFree(h);
        }
        ok
    }
}

fn schedule_synthetic_ctrl_v_paste() {
    let _ = thread::Builder::new()
        .name("t3k-clip-paste".to_string())
        .spawn(|| {
            thread::sleep(Duration::from_millis(PASTE_AFTER_HIDE_DELAY_MS));
            let vk_v = VIRTUAL_KEY(b'V' as u16);
            let make_key = |vk: VIRTUAL_KEY, flags: KEYBD_EVENT_FLAGS| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: vk,
                        wScan: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: TAG_INTERNAL_KB,
                    },
                },
            };
            let seq = [
                make_key(VK_CONTROL, KEYBD_EVENT_FLAGS(0)),
                make_key(vk_v, KEYBD_EVENT_FLAGS(0)),
                make_key(vk_v, KEYEVENTF_KEYUP),
                make_key(VK_CONTROL, KEYEVENTF_KEYUP),
            ];
            unsafe {
                let _ = SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
            }
        });
}

fn parse_u64_ids(payload: &Value) -> Vec<u64> {
    payload
        .get("ids")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

fn handle_clipboard_paste_item(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let id = payload.get("id").and_then(Value::as_u64).unwrap_or(0);
    let copy_only = payload
        .get("copyOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some(item) = coord.clipboard_mgr().get_item_json(id) else {
        return;
    };
    let text = item
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| item.get("preview").and_then(Value::as_str))
        .unwrap_or("");
    let written = if !text.is_empty() {
        write_unicode_text_to_os_clipboard(coord, text)
    } else {
        false
    };
    let s = coord.clipboard_mgr().get_settings();
    if s.hide_on_paste && !copy_only {
        send_clipboard_cmd(coord, "hide", json!({ "source": "pasteItem" }));
    }
    if written && !copy_only && s.auto_paste {
        schedule_synthetic_ctrl_v_paste();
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
    let copy_only = payload
        .get("copyOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut parts = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(item) = coord.clipboard_mgr().get_item_json(id)
            && let Some(t) = item
                .get("text")
                .and_then(Value::as_str)
                .or_else(|| item.get("preview").and_then(Value::as_str))
            && !t.is_empty()
        {
            parts.push(t.to_string());
        }
    }
    if parts.is_empty() {
        return;
    }
    let joined = parts.join(sep);
    let written = write_unicode_text_to_os_clipboard(coord, &joined);
    let s = coord.clipboard_mgr().get_settings();
    if s.hide_on_paste && !copy_only {
        send_clipboard_cmd(coord, "hide", json!({ "source": "pasteItems" }));
    }
    if written && !copy_only && s.auto_paste {
        schedule_synthetic_ctrl_v_paste();
    }
}

/// 承接 P2 `Tools3000_GpuiHost.exe` 上行全部 `clipboard` / `superpanel` / `lifecycle` 事件。
pub(crate) fn handle_gpui_inbound_event(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    let p = &env.payload;

    if target == "lifecycle" && method == "idleExit" {
        t3k_info!("收到 P2 GpuiHost 零窗口闲置自退通知 (idleExit)");
        return;
    }

    if target == "superpanel" {
        if method == "actionInvoked"
            && let Some(action_id) = p.get("actionId").and_then(Value::as_str)
        {
            let _ = execute_tray_or_panel_action(coord, action_id, p);
        }
        return;
    }

    if target != "clipboard" {
        return;
    }

    match method {
        "query" | "queryItems" => {
            let query = p.get("query").and_then(Value::as_str).unwrap_or("");
            let kind = p
                .get("category")
                .or_else(|| p.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("all");
            let group_id = p.get("groupId").and_then(Value::as_str).unwrap_or("");
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(CLIPBOARD_DEFAULT_QUERY_LIMIT);
            let offset = p
                .get("offset")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(0);
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            push_items_snapshot(coord, query, kind, group_id, limit, offset, seq);
        }
        "queryTrash" => {
            let query = p.get("query").and_then(Value::as_str).unwrap_or("");
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(CLIPBOARD_DEFAULT_QUERY_LIMIT);
            let offset = p
                .get("offset")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(0);
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            let snap = coord.clipboard_mgr().query_trash_json(query, offset, limit);
            send_clipboard_cmd(
                coord,
                "setTrashSnapshot",
                json!({ "requestSeq": seq, "snapshot": snap }),
            );
        }
        "exitTrashMode" => {
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, seq);
        }
        "getItemDetail" => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            if let Some(item) = coord.clipboard_mgr().get_item_json(id) {
                send_clipboard_cmd(coord, "setItemDetail", json!({ "id": id, "item": item }));
            }
        }
        "pasteItem" => handle_clipboard_paste_item(coord, p),
        "pasteItems" | "mergePaste" => handle_clipboard_paste_items(coord, p),
        "togglePin" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let _ = coord.clipboard_mgr().toggle_pin(id);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "pinItem" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let want = p.get("pinned").and_then(Value::as_bool).unwrap_or(true);
                let _ = coord.clipboard_mgr().set_pinned(id, want);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "deleteItem" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let _ = coord.clipboard_mgr().delete_item(id);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "deleteItems" => {
            let ids = parse_u64_ids(p);
            let skip_pinned = p.get("skipPinned").and_then(Value::as_bool).unwrap_or(false);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().delete_items(&ids, skip_pinned);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "clearHistory" => {
            let keep_pinned = p.get("keepPinned").and_then(Value::as_bool).unwrap_or(true);
            let _ = coord.clipboard_mgr().clear_history(keep_pinned);
            push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
        }
        "restoreTrashItems" => {
            let ids = parse_u64_ids(p);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().restore_trash_items(&ids);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "purgeTrashItems" => {
            let ids = parse_u64_ids(p);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().purge_trash_items(&ids);
                let snap = coord
                    .clipboard_mgr()
                    .query_trash_json("", 0, CLIPBOARD_DEFAULT_QUERY_LIMIT);
                send_clipboard_cmd(
                    coord,
                    "setTrashSnapshot",
                    json!({ "requestSeq": 0, "snapshot": snap }),
                );
            }
        }
        "emptyTrash" => {
            let _ = coord.clipboard_mgr().empty_trash();
            let snap = coord
                .clipboard_mgr()
                .query_trash_json("", 0, CLIPBOARD_DEFAULT_QUERY_LIMIT);
            send_clipboard_cmd(
                coord,
                "setTrashSnapshot",
                json!({ "requestSeq": 0, "snapshot": snap }),
            );
        }
        "createGroup" => {
            if let Some(name) = p.get("name").and_then(Value::as_str) {
                let _ = coord.clipboard_mgr().create_group(name);
                push_groups_snapshot(coord);
            }
        }
        "renameGroup" => {
            if let (Some(id), Some(name)) = (
                p.get("id").and_then(Value::as_str),
                p.get("name").and_then(Value::as_str),
            ) {
                let _ = coord.clipboard_mgr().rename_group(id, name);
                push_groups_snapshot(coord);
            }
        }
        "deleteGroup" => {
            if let Some(id) = p.get("id").and_then(Value::as_str) {
                let _ = coord.clipboard_mgr().delete_group(id);
                push_groups_snapshot(coord);
            }
        }
        "setItemsGroup" => {
            let ids = parse_u64_ids(p);
            let gid = p.get("groupId").and_then(Value::as_str).unwrap_or("");
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().set_items_group(&ids, gid);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "setItemNote" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let note = p.get("note").and_then(Value::as_str).unwrap_or("");
                let _ = coord.clipboard_mgr().set_item_note(id, note);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "updateItemText" => {
            if let (Some(id), Some(text)) = (
                p.get("id").and_then(Value::as_u64),
                p.get("text").and_then(Value::as_str),
            ) {
                let _ = coord.clipboard_mgr().update_item_text(id, text);
                push_items_snapshot(coord, "", "all", "", CLIPBOARD_DEFAULT_QUERY_LIMIT, 0, 0);
            }
        }
        "setListDensity" => {
            if let Some(d) = p.get("density").and_then(Value::as_str) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.list_density = d.to_string();
                coord.clipboard_mgr().update_settings(s);
                let _ = coord.config_store().set_value("/clipboard/listDensity", json!(d));
            }
        }
        "setShowPreviewPane" => {
            if let Some(show) = p.get("show").and_then(Value::as_bool) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.show_preview_pane = show;
                coord.clipboard_mgr().update_settings(s);
                let _ = coord
                    .config_store()
                    .set_value("/clipboard/showPreviewPane", json!(show));
            }
        }
        "setMinimalMode" => {
            if let Some(minimal) = p.get("minimal").and_then(Value::as_bool) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.minimal_mode = minimal;
                coord.clipboard_mgr().update_settings(s);
                let _ = coord
                    .config_store()
                    .set_value("/clipboard/minimalMode", json!(minimal));
            }
        }
        "enqueueQueue" | "queue" => {
            let mut ids = parse_u64_ids(p);
            if ids.is_empty()
                && let Some(id) = p.get("id").and_then(Value::as_u64)
            {
                ids.push(id);
            }
            let append = p.get("append").and_then(Value::as_bool).unwrap_or(true);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().enqueue_history_ids(&ids, append);
                send_clipboard_cmd(coord, "setQueueState", build_queue_state_payload(coord));
            }
        }
        "pinScreen" | "editImage" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64)
                && let Some(item) = coord.clipboard_mgr().get_item_json(id)
                && let Some(rel) = item
                    .get("imagePath")
                    .or_else(|| item.get("blobFile"))
                    .and_then(Value::as_str)
            {
                let full_path = resolve_blob_full_path(&coord.clipboard_mgr().blobs_dir(), rel);
                let _ = coord.registry().ensure_resident(
                    ResidentRole::OverlayHost,
                    Some(Arc::clone(coord.bridge())),
                    None,
                    true,
                    monotonic_ms(),
                );
                let cmd_name = if method == "editImage" {
                    "editImageFile"
                } else {
                    "pinImageFile"
                };
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd(
                        "capture",
                        cmd_name,
                        json!({ "path": full_path.display().to_string(), "itemId": id }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "hideWindow" => {
            send_clipboard_cmd(coord, "hide", json!({ "source": "ui" }));
        }
        "windowReady" | "requestFocus" | "undoToastDismissed" | "resolveDensityScopeHint" => {}
        _ => {}
    }
}

fn resolve_blob_full_path(blobs_dir: &Path, raw: &str) -> std::path::PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        blobs_dir.join(p)
    }
}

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
            let _ = coord
                .bridge()
                .dispatch_sync(RpcRequest {
                    method: "app.restartElevated".to_string(),
                    trace_id: "tray-elev".to_string(),
                    payload: json!({}),
                });
            coord.post_close_to_bound_hwnd();
        }
        "restartDemoted" => {
            let _ = coord
                .bridge()
                .dispatch_sync(RpcRequest {
                    method: "app.restartDemoted".to_string(),
                    trace_id: "tray-dem".to_string(),
                    payload: json!({}),
                });
            coord.post_close_to_bound_hwnd();
        }
        "exit" | "quit" => {
            let _ = coord
                .bridge()
                .dispatch_sync(RpcRequest {
                    method: "app.requestQuit".to_string(),
                    trace_id: "tray-exit".to_string(),
                    payload: json!({}),
                });
            coord.post_close_to_bound_hwnd();
        }
        other => {
            // 回退转发至 BuiltinCommandBus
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_clipboard_popup_rect_clamps_inside_work_area_across_dpi() {
        // 150% DPI 光标贴近右下角时必须完整收进工作区，绝不跑出屏幕外
        let work = (0, 0, 2560, 1400);
        let (l, t, r, b) =
            compute_clipboard_popup_rect((2550, 1390), work, 144, 760, 560, "follow_mouse", None);
        assert!(l >= work.0);
        assert!(t >= work.1);
        assert!(r <= work.2);
        assert!(b <= work.3);
        assert!(r - l >= 760);
        assert!(b - t >= 560);

        // 居中模式严格居中
        let (cl, ct, cr, cb) =
            compute_clipboard_popup_rect((100, 100), (0, 0, 1920, 1040), 96, 760, 560, "center", None);
        assert_eq!(cr - cl, 760);
        assert_eq!(cb - ct, 560);
        assert_eq!(cl, (1920 - 760) / 2);
        assert_eq!(ct, (1040 - 560) / 2);
    }
}
