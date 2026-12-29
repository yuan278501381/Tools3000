//! 划词翻译浮标钩子槽位 (`SelectionTranslate`)、视觉主题快照广播与 P3 工具配置同步。
//!
//! 从 `runtime_wiring.rs` 高内聚拆出，保持控制核模块单文件 `<= 2200` 行。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use serde_json::json;
use t3k_hooks::constants::{TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT};
use t3k_hooks::{KeyboardSlotKind, MouseSlotKind, input_context_bits};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_overlays::{SelectionTranslatePolicy, SelectionTranslateTrigger};
use t3k_system::{AutoThemeSnapshotState, SurfaceMaterialKind, VisualThemeInput};
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, GUITHREADINFO, GetClassNameW, GetCursorInfo, GetForegroundWindow, GetGUIThreadInfo,
    GetSystemMetrics, IDC_IBEAM, LoadCursorW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_GETTEXT, WM_GETTEXTLENGTH, WM_NCHITTEST,
    WindowFromPoint,
};

use super::super::managed_registry::ResidentRole;
use super::super::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

#[derive(Debug, Clone, Copy, Default)]
struct OrbRectState {
    visible: bool,
    #[allow(dead_code)]
    hwnd: usize,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

static SELECTION_ORB_RECT_STATE: OnceLock<Mutex<OrbRectState>> = OnceLock::new();

/// 接收 P3 `translate.orbRectChanged` 上行事件，更新划词悬浮球实时屏幕矩形以防点击自毁。
pub(crate) fn update_selection_orb_rect_from_overlay(payload: &serde_json::Value) {
    let visible = payload
        .get("visible")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let hwnd = payload
        .get("hwnd")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as usize;
    let rect = payload.get("rect");
    let left = rect
        .and_then(|r| r.get("left"))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let top = rect
        .and_then(|r| r.get("top"))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let right = rect
        .and_then(|r| r.get("right"))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let bottom = rect
        .and_then(|r| r.get("bottom"))
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let cell = SELECTION_ORB_RECT_STATE.get_or_init(|| Mutex::new(OrbRectState::default()));
    if let Ok(mut g) = cell.lock() {
        *g = OrbRectState {
            visible,
            hwnd,
            left,
            top,
            right,
            bottom,
        };
    }
}

fn is_point_inside_cached_orb_rect(x: i32, y: i32) -> bool {
    let Some(cell) = SELECTION_ORB_RECT_STATE.get() else {
        return false;
    };
    let Ok(g) = cell.try_lock() else {
        return false;
    };
    g.visible
        && g.right > g.left
        && g.bottom > g.top
        && x >= g.left
        && x <= g.right
        && y >= g.top
        && y <= g.bottom
}

/// 挂载鼠标槽 1 (`SelectionTranslate`)：零剪贴板污染拖拽/双击选区浮标触发（仅在松手后异步探测）。
pub(crate) fn wire_selection_translate_slot(coord: &Arc<P1RuntimeCoordinator>) {
    #[derive(Default)]
    struct SelectionHookState {
        down_pt: (i32, i32),
        down_ms: u64,
        prev_up_pt: (i32, i32),
        prev_up_ms: u64,
        orb_active: bool,
    }

    let sel_state = Arc::new(Mutex::new(SelectionHookState::default()));
    let sel_seq = Arc::new(AtomicU64::new(0));
    let cfg_sel = Arc::clone(coord.config_store());
    let fg_sel = Arc::clone(coord.cached_fg_context());
    let reg_sel = Arc::clone(coord.registry());
    let br_sel = Arc::clone(coord.bridge());

    coord.arbitrator().set_mouse_slot(
        MouseSlotKind::SelectionTranslate,
        input_context_bits::DEFAULT_MOUSE_BYPASS_MASK
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY,
        Some(Arc::new(move |ev| {
            if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                return false;
            }
            if ev.msg == 0x0201 {
                // QT-01：点击坐标落在划词悬浮球 (`Tools3000_SelectionTranslateOrb`) 自身矩形或窗口内时绝不发送隐藏，
                // 避免用户点击角标准备翻译时悬浮球抢先自毁！
                if is_point_inside_cached_orb_rect(ev.x, ev.y) {
                    return false;
                }
                let clicked_on_orb = unsafe {
                    let pt = windows::Win32::Foundation::POINT { x: ev.x, y: ev.y };
                    let h = windows::Win32::UI::WindowsAndMessaging::WindowFromPoint(pt);
                    if !h.0.is_null() {
                        let root = windows::Win32::UI::WindowsAndMessaging::GetAncestor(
                            h,
                            windows::Win32::UI::WindowsAndMessaging::GA_ROOT,
                        );
                        let probe = if !root.0.is_null() { root } else { h };
                        let mut cls = [0u16; 64];
                        let len = GetClassNameW(probe, &mut cls);
                        len > 0
                            && String::from_utf16_lossy(&cls[..len as usize])
                                == "Tools3000_SelectionTranslateOrb"
                    } else {
                        false
                    }
                };
                if clicked_on_orb {
                    return false;
                }
                sel_seq.fetch_add(1, Ordering::AcqRel);
                let mut should_hide = false;
                if let Ok(mut st) = sel_state.try_lock() {
                    st.down_pt = (ev.x, ev.y);
                    st.down_ms = u64::from(ev.timestamp_ms);
                    if st.orb_active {
                        st.orb_active = false;
                        should_hide = true;
                    }
                }
                if should_hide && reg_sel.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg_sel.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("translate", "hideSelectionOrb", json!({})),
                        OutboundPriority::Normal,
                    );
                }
                return false;
            }
            if ev.msg != 0x0202 {
                return false;
            }
            if !cfg_sel.get_or("/translate/selectionIconEnabled", false) {
                return false;
            }
            let (dx, dy, is_dbl_click) = {
                let Ok(mut st) = sel_state.try_lock() else {
                    return false;
                };
                let now_ms = u64::from(ev.timestamp_ms);
                let dx = ev.x - st.down_pt.0;
                let dy = ev.y - st.down_pt.1;
                let is_dbl = now_ms.saturating_sub(st.prev_up_ms) <= 500
                    && (ev.x - st.prev_up_pt.0).abs() <= 6
                    && (ev.y - st.prev_up_pt.1).abs() <= 6;
                st.prev_up_pt = (ev.x, ev.y);
                st.prev_up_ms = now_ms;
                (dx, dy, is_dbl)
            };
            let drag_dist = f64::from(dx).hypot(f64::from(dy));
            if !is_dbl_click && drag_dist < f64::from(SelectionTranslateTrigger::DRAG_THRESHOLD_PX)
            {
                return false;
            }
            let (virt_w, virt_h) = unsafe {
                (
                    GetSystemMetrics(SM_CXVIRTUALSCREEN).max(800),
                    GetSystemMetrics(SM_CYVIRTUALSCREEN).max(600),
                )
            };
            if !is_dbl_click
                && (SelectionTranslatePolicy::is_vertical_scrollbar_like_drag(dx, dy)
                    || SelectionTranslatePolicy::is_excessive_span_drag(dx, dy, virt_w, virt_h))
            {
                return false;
            }
            let (_, fg_exe, fg_cls) = fg_sel
                .try_lock()
                .map(|g| g.clone())
                .unwrap_or_else(|_| (0, String::new(), String::new()));
            let blacklist: String = cfg_sel.get_or(
                "/translate/selectionIconBlacklist",
                "Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe"
                    .to_string(),
            );
            if SelectionTranslateTrigger::is_process_blacklisted(&fg_exe, &blacklist)
                || SelectionTranslatePolicy::is_file_manager_container_class(&fg_cls)
            {
                return false;
            }

            let seq = sel_seq.fetch_add(1, Ordering::AcqRel) + 1;
            let seq_bg = Arc::clone(&sel_seq);
            let st_bg = Arc::clone(&sel_state);
            let reg_bg = Arc::clone(&reg_sel);
            let br_bg = Arc::clone(&br_sel);
            let (pt_x, pt_y) = (ev.x, ev.y);
            let fg_at_release = unsafe { GetForegroundWindow().0 as isize };
            let _ = thread::Builder::new().name("t3k-sel-orb".into()).spawn(move || {
                // L1 非客户区过滤 (WM_NCHITTEST != HTCLIENT=1)
                let pt = POINT { x: pt_x, y: pt_y };
                let hit_hwnd = unsafe { WindowFromPoint(pt) };
                if !hit_hwnd.0.is_null() {
                    let mut ht_res = 0usize;
                    let lp = (((pt_y as i16 as u16) as u32) << 16) | ((pt_x as i16 as u16) as u32);
                    let ok = unsafe {
                        SendMessageTimeoutW(
                            hit_hwnd,
                            WM_NCHITTEST,
                            WPARAM(0),
                            LPARAM(lp as i32 as isize),
                            SMTO_ABORTIFHUNG,
                            SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
                            Some(&mut ht_res),
                        )
                    };
                    if ok.0 != 0 && ht_res != 1 {
                        return;
                    }
                }
                thread::sleep(std::time::Duration::from_millis(u64::from(
                    SelectionTranslatePolicy::CONFIRM_DELAY_MS,
                )));
                if seq_bg.load(Ordering::Acquire) != seq {
                    return;
                }
                // L4 上下文漂移守卫：松手到确认期间前景窗已切换则中止弹出
                if fg_at_release != 0
                    && unsafe { GetForegroundWindow().0 as isize } != fg_at_release
                {
                    return;
                }
                let Some(sel_text) = probe_selection_for_orb_non_polluting() else {
                    return;
                };
                if let Ok(mut st) = st_bg.lock() {
                    st.orb_active = true;
                }
                if reg_bg
                    .ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(br_bg),
                        None,
                        true,
                        monotonic_ms(),
                    )
                    .is_ok()
                {
                    let _ = reg_bg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd(
                            "translate",
                            "selectionOrb",
                            json!({ "x": pt_x, "y": pt_y, "text": sel_text }),
                        ),
                        OutboundPriority::Normal,
                    );
                }
            });
            false
        })),
    );
}

/// 刷新 `RuntimeCapabilitiesHub` 与视觉主题快照，并向活跃 P2/P3 推送 `theme:snapshotChanged` / `capabilities:changed`。
pub(crate) fn publish_visual_snapshot_and_broadcast(coord: &P1RuntimeCoordinator) {
    let cfg = coord.config_store();
    let theme_mode = cfg
        .get_value("/general/theme")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "system".to_string());
    let accent_id = cfg
        .get_value("/general/accentColor")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "default".to_string());
    let surface_material = cfg
        .get_value("/general/surfaceMaterial")
        .and_then(|v| v.as_str().map(SurfaceMaterialKind::parse))
        .unwrap_or(SurfaceMaterialKind::Mica);
    let floating_overlay_style = cfg
        .get_value("/general/floatingOverlayStyle")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "frosted".to_string());
    let auto_enabled = cfg
        .get_value("/general/autoThemeEnabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let auto_mode = cfg
        .get_value("/general/autoThemeMode")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "schedule".to_string());
    let auto_scope = cfg
        .get_value("/general/autoThemeScope")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "tools3000_only".to_string());
    let airgap_mode = coord.compliance().is_airgap_mode_enabled(cfg);

    let input = VisualThemeInput {
        theme_mode,
        accent_id,
        surface_material,
        floating_overlay_style,
        airgap_mode,
        system_uses_dark: None,
        auto_theme: AutoThemeSnapshotState {
            enabled: auto_enabled,
            mode: auto_mode,
            scope: auto_scope,
            ..AutoThemeSnapshotState::default()
        },
    };

    let _ = coord.capabilities().refresh();
    let (vis_snap, changed) = coord.capabilities().publish_visual_theme(&input);
    let prev_rev = coord
        .last_visual_rev()
        .swap(vis_snap.revision, Ordering::AcqRel);
    if changed || prev_rev == 0 {
        let theme_env = HostEnvelope::event("ui", "theme:snapshotChanged", vis_snap.to_json());
        let caps_env =
            HostEnvelope::event("ui", "capabilities:changed", vis_snap.capabilities.to_json());
        let _ = coord.registry().broadcast_to_active_ui_residents(&theme_env);
        let _ = coord.registry().broadcast_to_active_ui_residents(&caps_env);
        sync_overlay_tool_settings_from_config(coord);
    }
}

/// 同步 `/spotlight`（含 `doubleCtrlMode`/`triggerShakeMouse`/`mouseTrailEnabled`/`clickRippleEnabled`）、
/// `/screenAnnotator` 与 `/keycast` 配置至活跃 P3 `OverlayHost`，并在冷态按需唤醒 P3 承接鼠标特效。
pub(crate) fn sync_overlay_tool_settings_from_config(coord: &P1RuntimeCoordinator) {
    coord.sync_spotlight_mouse_flags_from_config();
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
        if !coord.is_probe_mode()
            && !coord.is_shutting_down_atomic()
            && coord.needs_overlay_for_spotlight_mouse_features()
        {
            let reg_bg = Arc::clone(coord.registry());
            let br_bg = Arc::clone(coord.bridge());
            let ts = monotonic_ms();
            let _ = thread::Builder::new()
                .name("t3k-spotlight-cold-wake".to_string())
                .spawn(move || {
                    let _ = reg_bg.ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(br_bg),
                        None,
                        true,
                        ts,
                    );
                });
        }
        return;
    }
    let cfg = coord.config_store();
    if let Some(spotlight_val) = cfg.get_value("/spotlight") {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("spotlight", "updateSettings", spotlight_val),
            OutboundPriority::ControlHigh,
        );
    }
    if let Some(annotator_val) = cfg.get_value("/screenAnnotator") {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("screenAnnotator", "updateSettings", annotator_val),
            OutboundPriority::ControlHigh,
        );
    }
    let keycast_val = if let Ok(guard) = coord.keycast_state().lock() {
        t3k_keycast::KeycastModule::settings_to_rpc_json(guard.settings())
    } else if let Some(val) = cfg.get_value("/keycast") {
        val
    } else {
        t3k_keycast::KeycastModule::settings_to_rpc_json(&t3k_keycast::KeycastSettings::default())
    };
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("keycast", "updateSettings", keycast_val),
        OutboundPriority::ControlHigh,
    );
    // 同步 WindowKit 单一事实源配置（兼容 /windowManager 与 /windowManager/settings）至活跃 P3 OverlayHost
    let wm_merged = build_merged_window_manager_config(cfg);
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd(
            "windowManager",
            "syncConfig",
            json!({ "configJson": wm_merged.to_string(), "config": wm_merged }),
        ),
        OutboundPriority::ControlHigh,
    );
    // 同步 /capture 工具栏、标注偏好、美壳、十字参考线与快捷键配置至活跃 P3 OverlayHost
    let _ = super::capture_sync::broadcast_capture_toolbar_config_to_overlay(
        cfg,
        coord.registry(),
        None,
    );
}

/// 单独推送合并后的 `/windowManager` 配置至活跃 P3 OverlayHost。
pub(crate) fn push_window_manager_config_to_overlay(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
        return;
    }
    let wm_merged = build_merged_window_manager_config(coord.config_store());
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd(
            "windowManager",
            "syncConfig",
            json!({ "configJson": wm_merged.to_string(), "config": wm_merged }),
        ),
        OutboundPriority::ControlHigh,
    );
}

fn build_merged_window_manager_config(cfg: &t3k_config::ConfigStore) -> serde_json::Value {
    let mut base = cfg
        .get_value("/windowManager")
        .filter(|v| v.is_object())
        .unwrap_or_else(|| json!({}));
    if let Some(sub) = cfg
        .get_value("/windowManager/settings")
        .and_then(|v| v.as_object().cloned())
        && let Some(obj) = base.as_object_mut()
    {
        for (k, v) in sub {
            obj.entry(k).or_insert(v);
        }
    }
    base
}

/// 挂载键盘槽 8 (`TripleSpace`)：三连空格静默就地翻译触发器（对齐 `main:SelectionTranslateTrigger`）。
pub(crate) fn wire_triple_space_translate_slot(coord: &Arc<P1RuntimeCoordinator>) {
    let trigger = Arc::new(Mutex::new(SelectionTranslateTrigger::new()));
    let c_ts = Arc::clone(coord);
    coord.arbitrator().set_keyboard_slot(
        KeyboardSlotKind::TripleSpace,
        input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY,
        Some(Arc::new(move |ev| {
            if ev.is_key_up || ev.is_injected {
                return false;
            }
            if !c_ts
                .config_store()
                .get_or("/translate/tripleSpaceTranslateEnabled", false)
            {
                return false;
            }
            let any_mod = ev.live_logical_mod_mask != 0;
            let fired = trigger
                .try_lock()
                .map(|mut tr| tr.on_key_event(ev.vk_code, true, any_mod, ev.now_tick_ms))
                .unwrap_or(false);
            if !fired {
                return false;
            }
            let c_bg = Arc::clone(&c_ts);
            let _ = thread::Builder::new()
                .name("t3k-triple-space-tr".to_string())
                .spawn(move || {
                    // 清理前 2 次已落入输入框的空格（第 3 次空格已被钩子消费），再执行原位翻译替换当前行
                    crate::input_exec::execute_text_expansion_injection(2, "", 0);
                    thread::sleep(std::time::Duration::from_millis(25));
                    crate::input_exec::send_combo(
                        t3k_hooks::constants::APP_MOD_MASK_CTRL,
                        0,
                        b'A' as u32,
                        t3k_hooks::constants::TAG_INTERNAL_KB,
                    );
                    thread::sleep(std::time::Duration::from_millis(25));
                    super::trigger_selection_translate_action(&c_bg, "in_place");
                });
            true
        })),
    );
}

/// 零剪贴板污染尝试直接从 Win32 原生编辑框读取选中文本（`EM_GETSEL` + `WM_GETTEXT`）。
pub(crate) fn try_read_native_edit_selection_direct() -> Option<String> {
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(0, &mut gui) }.is_err() || gui.hwndFocus.0.is_null() {
        return None;
    }
    let mut cls_buf = [0u16; 64];
    let cls_len = unsafe { GetClassNameW(gui.hwndFocus, &mut cls_buf) };
    let cls_name = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };
    if !SelectionTranslatePolicy::is_native_edit_class_name(&cls_name) {
        return None;
    }
    const EM_GETSEL_MSG: u32 = 0x00B0;
    let mut sel_start = 0u32;
    let mut sel_end = 0u32;
    let mut ret = 0usize;
    let ok = unsafe {
        SendMessageTimeoutW(
            gui.hwndFocus,
            EM_GETSEL_MSG,
            WPARAM((&mut sel_start as *mut u32) as usize),
            LPARAM((&mut sel_end as *mut u32) as isize),
            SMTO_ABORTIFHUNG,
            SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
            Some(&mut ret),
        )
    };
    if ok.0 == 0 || sel_end <= sel_start {
        return None;
    }
    let mut total_len = 0usize;
    let _ = unsafe {
        SendMessageTimeoutW(
            gui.hwndFocus,
            WM_GETTEXTLENGTH,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
            Some(&mut total_len),
        )
    };
    let cap = total_len.min(8192) + 1;
    if cap <= 1 {
        return None;
    }
    let mut text_buf = vec![0u16; cap];
    let mut copied = 0usize;
    let ok_txt = unsafe {
        SendMessageTimeoutW(
            gui.hwndFocus,
            WM_GETTEXT,
            WPARAM(cap),
            LPARAM(text_buf.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
            Some(&mut copied),
        )
    };
    if ok_txt.0 == 0 || copied == 0 {
        return None;
    }
    let s_idx = (sel_start as usize).min(copied);
    let e_idx = (sel_end as usize).min(copied);
    if e_idx <= s_idx {
        return None;
    }
    let sel = String::from_utf16_lossy(&text_buf[s_idx..e_idx]);
    SelectionTranslatePolicy::has_meaningful_selection_text(&sel).then_some(sel)
}

/// 供快捷短语 `#522` 无损粘贴管线使用的全格式剪贴板快照（保留供兼容回退与单测）。
#[allow(dead_code)]
pub(crate) enum ExpanderClipboardSnapshot {
    Empty,
    ImagePng(Vec<u8>),
    Files(Vec<String>),
    Text(String),
}

#[allow(dead_code)]
pub(crate) fn backup_clipboard_snapshot_for_expander(
    coord_mgr: &t3k_clipboard::ClipboardManager,
) -> Option<ExpanderClipboardSnapshot> {
    let fmts = crate::clipboard_win32::registered_formats();
    coord_mgr.begin_internal_clipboard_bypass();
    let mut s = t3k_clipboard::ScopedClipboardSession::new_win32();
    let snap = if s.open(0, 3, 10, None) {
        if let Some(paths) = super::read_clipboard_drop_paths_locked() {
            ExpanderClipboardSnapshot::Files(paths)
        } else if let Some(img) = crate::clipboard_win32::read_clipboard_image_png_locked(fmts.png) {
            ExpanderClipboardSnapshot::ImagePng(img.png_bytes)
        } else if let Some(txt) = super::read_clipboard_unicode_text_locked() {
            ExpanderClipboardSnapshot::Text(txt)
        } else {
            ExpanderClipboardSnapshot::Empty
        }
    } else {
        return None;
    };
    Some(snap)
}

#[allow(dead_code)]
pub(crate) fn restore_clipboard_snapshot_for_expander(
    coord_mgr: &t3k_clipboard::ClipboardManager,
    snap: ExpanderClipboardSnapshot,
) {
    match snap {
        ExpanderClipboardSnapshot::ImagePng(png_bytes) => {
            let _ = crate::clipboard_win32::write_image_png_to_os_clipboard(coord_mgr, &png_bytes);
        }
        ExpanderClipboardSnapshot::Files(paths) => {
            let _ = crate::clipboard_win32::write_files_to_os_clipboard(coord_mgr, &paths);
        }
        ExpanderClipboardSnapshot::Text(orig) => {
            let _ = crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
                coord_mgr, &orig, None, None,
            );
        }
        ExpanderClipboardSnapshot::Empty => {
            #[cfg(windows)]
            {
                #[link(name = "user32")]
                unsafe extern "system" {
                    fn EmptyClipboard() -> i32;
                }
                let mut s = t3k_clipboard::ScopedClipboardSession::new_win32();
                if s.open(0, 3, 10, None) {
                    unsafe {
                        let _ = EmptyClipboard();
                    }
                }
            }
        }
    }
    #[cfg(windows)]
    let final_seq = unsafe {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetClipboardSequenceNumber() -> u32;
        }
        GetClipboardSequenceNumber()
    };
    #[cfg(not(windows))]
    let final_seq = 0u32;
    coord_mgr.end_internal_clipboard_bypass(final_seq);
}

/// 零剪贴板污染异步探测当前选区文本与 I-Beam 光标状态（供 `MouseSlotKind::SelectionTranslate` 放行前核验）。
fn probe_selection_for_orb_non_polluting() -> Option<String> {
    let mut ci = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    let is_ibeam = unsafe {
        GetCursorInfo(&mut ci).is_ok()
            && LoadCursorW(None, IDC_IBEAM).is_ok_and(|ib| ci.hCursor == ib)
    };

    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(0, &mut gui) }.is_ok() && !gui.hwndFocus.0.is_null() {
        let mut cls_buf = [0u16; 64];
        let cls_len = unsafe { GetClassNameW(gui.hwndFocus, &mut cls_buf) };
        let cls_name = if cls_len > 0 {
            String::from_utf16_lossy(&cls_buf[..cls_len as usize])
        } else {
            String::new()
        };
        if SelectionTranslatePolicy::is_native_edit_class_name(&cls_name) {
            const EM_GETSEL_MSG: u32 = 0x00B0;
            let mut sel_start = 0u32;
            let mut sel_end = 0u32;
            let mut ret = 0usize;
            let ok = unsafe {
                SendMessageTimeoutW(
                    gui.hwndFocus,
                    EM_GETSEL_MSG,
                    WPARAM((&mut sel_start as *mut u32) as usize),
                    LPARAM((&mut sel_end as *mut u32) as isize),
                    SMTO_ABORTIFHUNG,
                    SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
                    Some(&mut ret),
                )
            };
            if ok.0 != 0 {
                if sel_end <= sel_start {
                    return None;
                }
                let mut total_len = 0usize;
                let _ = unsafe {
                    SendMessageTimeoutW(
                        gui.hwndFocus,
                        WM_GETTEXTLENGTH,
                        WPARAM(0),
                        LPARAM(0),
                        SMTO_ABORTIFHUNG,
                        SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
                        Some(&mut total_len),
                    )
                };
                let cap = total_len.min(4096) + 1;
                if cap > 1 {
                    let mut text_buf = vec![0u16; cap];
                    let mut copied = 0usize;
                    let ok_txt = unsafe {
                        SendMessageTimeoutW(
                            gui.hwndFocus,
                            WM_GETTEXT,
                            WPARAM(cap),
                            LPARAM(text_buf.as_mut_ptr() as isize),
                            SMTO_ABORTIFHUNG,
                            SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
                            Some(&mut copied),
                        )
                    };
                    if ok_txt.0 != 0 && copied > 0 {
                        let s_idx = (sel_start as usize).min(copied);
                        let e_idx = (sel_end as usize).min(copied);
                        if e_idx > s_idx {
                            let sel = String::from_utf16_lossy(&text_buf[s_idx..e_idx]);
                            if SelectionTranslatePolicy::has_meaningful_selection_text(&sel) {
                                return Some(sel);
                            }
                            return None;
                        }
                    }
                }
                return Some(String::new());
            }
        }
    }

    if is_ibeam {
        Some(String::new())
    } else {
        None
    }
}
