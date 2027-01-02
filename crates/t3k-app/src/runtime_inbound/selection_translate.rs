//! 划词翻译浮标钩子槽位 (`SelectionTranslate`)、视觉主题快照广播与 P3 工具配置同步。
//!
//! 从 `runtime_wiring.rs` 高内聚拆出，保持控制核模块单文件 `<= 2200` 行。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;

use serde_json::json;
use t3k_hooks::constants::{TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT};
use t3k_hooks::{KeyboardSlotKind, MouseSlotKind, input_context_bits};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_overlays::{
    SelectionContextSnapshot, SelectionGateDecision, SelectionGateInput, SelectionTranslatePolicy,
    SelectionTranslateTrigger, SelectionTriggerKind, TextSelectionProbeState,
};
use t3k_system::{AutoThemeSnapshotState, SurfaceMaterialKind, VisualThemeInput};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, IUIAutomationElement,
    IUIAutomationTextPattern, UIA_TextPatternId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, GA_ROOT, GUITHREADINFO, GetAncestor, GetClassNameW, GetCursorInfo,
    GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics, GetWindowTextW, IDC_ARROW, IDC_HAND,
    IDC_IBEAM, LoadCursorW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_GETTEXT, WM_GETTEXTLENGTH, WM_NCHITTEST, WindowFromPoint,
};
use windows::core::Interface;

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

    // 1ns 原子快退位：在 WH_MOUSE_LL 独立高优输入线程上杜绝 ConfigStore::RwLock 读锁与禁用态 WindowFromPoint/GetClassNameW
    let sel_enabled_fast = Arc::new(AtomicBool::new(
        cfg_sel.get_or("/translate/selectionIconEnabled", false),
    ));
    let orb_active_fast = Arc::new(AtomicBool::new(false));
    {
        let cfg_watch = Arc::clone(&cfg_sel);
        let en_watch = Arc::clone(&sel_enabled_fast);
        let _ = cfg_sel.on_change(move |key| {
            if key == "*" || key == "/translate" || key.starts_with("/translate/") {
                en_watch.store(
                    cfg_watch.get_or("/translate/selectionIconEnabled", false),
                    Ordering::Release,
                );
            }
        });
    }

    coord.arbitrator().set_mouse_slot(
        MouseSlotKind::SelectionTranslate,
        input_context_bits::DEFAULT_MOUSE_BYPASS_MASK
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY,
        Some(Arc::new(move |ev| {
            if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                return false;
            }
            let enabled_now = sel_enabled_fast.load(Ordering::Acquire);
            if ev.msg == 0x0201 {
                // 未开启划词浮标且无活跃悬浮球时：1ns 零锁、零 WindowFromPoint 直接放行
                if !enabled_now && !orb_active_fast.load(Ordering::Acquire) {
                    return false;
                }
                // QT-01：点击坐标落在划词悬浮球 (`Tools3000_SelectionTranslateOrb`) 自身矩形或窗口内时绝不发送隐藏，
                // 避免用户点击角标准备翻译时悬浮球抢先自毁！
                if orb_active_fast.load(Ordering::Acquire) {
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
                }
                sel_seq.fetch_add(1, Ordering::AcqRel);
                let mut should_hide = false;
                if let Ok(mut st) = sel_state.try_lock() {
                    st.down_pt = (ev.x, ev.y);
                    st.down_ms = u64::from(ev.timestamp_ms);
                    if st.orb_active {
                        st.orb_active = false;
                        orb_active_fast.store(false, Ordering::Release);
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
            if ev.msg != 0x0202 || !enabled_now {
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
            if SelectionTranslatePolicy::is_file_manager_container_class(&fg_cls) {
                return false;
            }
            let seq = sel_seq.fetch_add(1, Ordering::AcqRel) + 1;
            let seq_bg = Arc::clone(&sel_seq);
            let st_bg = Arc::clone(&sel_state);
            let orb_bg = Arc::clone(&orb_active_fast);
            let reg_bg = Arc::clone(&reg_sel);
            let br_bg = Arc::clone(&br_sel);
            let cfg_bg = Arc::clone(&cfg_sel);
            let fg_exe_bg = fg_exe;
            let (pt_x, pt_y) = (ev.x, ev.y);
            let fg_at_release = unsafe { GetForegroundWindow().0 as isize };
            let trigger_kind = if is_dbl_click {
                SelectionTriggerKind::DoubleClick
            } else {
                SelectionTriggerKind::Drag
            };
            let _ = thread::Builder::new().name("t3k-sel-orb".into()).spawn(move || {
                // 将黑名单 ConfigStore::RwLock 读取下沉到后台线程，保证 WH_MOUSE_LL 热路径 0 RwLock！
                let blacklist: String = cfg_bg.get_or(
                    "/translate/selectionIconBlacklist",
                    "Code.exe,devenv.exe,WindowsTerminal.exe,cmd.exe,powershell.exe,pwsh.exe"
                        .to_string(),
                );
                if SelectionTranslateTrigger::is_process_blacklisted(&fg_exe_bg, &blacklist) {
                    return;
                }
                // L1 非客户区过滤 (WM_NCHITTEST != HTCLIENT=1)
                let pt = POINT { x: pt_x, y: pt_y };
                let hit_hwnd = unsafe { WindowFromPoint(pt) };
                let mut has_nc_hit_test = false;
                let mut nc_hit_test_code = SelectionTranslatePolicy::HT_CLIENT;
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
                    if ok.0 != 0 {
                        has_nc_hit_test = true;
                        nc_hit_test_code = ht_res as i32;
                        if SelectionTranslatePolicy::is_non_client_hit_test(nc_hit_test_code) {
                            return;
                        }
                    }
                }
                let ctx_before = capture_selection_context_snapshot(fg_at_release);
                thread::sleep(std::time::Duration::from_millis(u64::from(
                    SelectionTranslatePolicy::CONFIRM_DELAY_MS,
                )));
                if seq_bg.load(Ordering::Acquire) != seq {
                    return;
                }
                // L4 上下文漂移守卫：松手到确认期间前景窗或窗口标题切换则中止弹出
                let fg_now = unsafe { GetForegroundWindow().0 as isize };
                let ctx_after = capture_selection_context_snapshot(fg_now);
                if SelectionTranslatePolicy::has_context_drifted(&ctx_before, &ctx_after) {
                    return;
                }
                let probe_ctx = OrbSelectionProbeContext {
                    trigger_kind,
                    drag_dx: dx,
                    drag_dy: dy,
                    monitor_width_px: virt_w,
                    monitor_height_px: virt_h,
                    has_nc_hit_test,
                    nc_hit_test_code,
                    pt,
                    hit_hwnd,
                };
                let Some(sel_text) = probe_selection_for_orb_non_polluting(&probe_ctx) else {
                    return;
                };
                if let Ok(mut st) = st_bg.lock() {
                    st.orb_active = true;
                }
                orb_bg.store(true, Ordering::Release);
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
    // 同步 WindowKit 单一事实源配置（Schema v3 精确翻译 + 主题/语种/缩放透传）至活跃 P3 OverlayHost
    crate::window_manager_ctrl::push_window_manager_config_to_overlay(coord);
    // 同步 /capture 工具栏、标注偏好、美壳、十字参考线与快捷键配置至活跃 P3 OverlayHost
    let _ = super::capture_sync::broadcast_capture_toolbar_config_to_overlay(
        cfg,
        coord.registry(),
        None,
    );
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

struct OrbSelectionProbeContext {
    trigger_kind: SelectionTriggerKind,
    drag_dx: i32,
    drag_dy: i32,
    monitor_width_px: i32,
    monitor_height_px: i32,
    has_nc_hit_test: bool,
    nc_hit_test_code: i32,
    pt: POINT,
    hit_hwnd: HWND,
}

#[derive(Debug, Default)]
struct UiaSelectionProbeResult {
    text_probe_state: TextSelectionProbeState,
    selected_text: Option<String>,
    uia_control_type_id: i32,
    uia_hit_non_text_interactive_control: bool,
}

fn read_window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

fn capture_selection_context_snapshot(fg_hwnd_raw: isize) -> SelectionContextSnapshot {
    if fg_hwnd_raw == 0 {
        return SelectionContextSnapshot::default();
    }
    let fg_hwnd = HWND(fg_hwnd_raw as *mut std::ffi::c_void);
    let mut title_buf = [0u16; 256];
    let title_len = unsafe { GetWindowTextW(fg_hwnd, &mut title_buf) };
    let title = if title_len > 0 {
        String::from_utf16_lossy(&title_buf[..title_len as usize])
    } else {
        String::new()
    };
    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let focus_token = if unsafe { GetGUIThreadInfo(0, &mut gui) }.is_ok() {
        gui.hwndFocus.0 as usize as u64
    } else {
        0
    };
    SelectionContextSnapshot {
        foreground_hwnd_token: fg_hwnd_raw as usize as u64,
        title_hash: SelectionTranslatePolicy::hash_title(&title),
        focus_hwnd_token: focus_token,
    }
}

fn read_uia_text_pattern_selection(el: &IUIAutomationElement) -> (TextSelectionProbeState, Option<String>) {
    let Ok(text_pat) = (unsafe { el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId) }) else {
        return (TextSelectionProbeState::Unavailable, None);
    };
    let Ok(sel_arr) = (unsafe { text_pat.GetSelection() }) else {
        return (TextSelectionProbeState::Unavailable, None);
    };
    let count = unsafe { sel_arr.Length() }.unwrap_or(0);
    if count <= 0 {
        return (TextSelectionProbeState::SupportedButEmpty, None);
    }
    let mut saw_range = false;
    for idx in 0..count.min(4) {
        if let Ok(range) = unsafe { sel_arr.GetElement(idx) } {
            saw_range = true;
            if let Ok(bstr) = unsafe { range.GetText(4096) } {
                let txt = String::from_utf16_lossy(&bstr);
                if SelectionTranslatePolicy::has_meaningful_selection_text(&txt) {
                    return (
                        TextSelectionProbeState::SupportedWithNonEmptySelection,
                        Some(txt),
                    );
                }
            }
        }
    }
    if saw_range {
        (TextSelectionProbeState::SupportedButEmpty, None)
    } else {
        (TextSelectionProbeState::Unavailable, None)
    }
}

/// 轻量只读 UIA `TextPattern` 选区探测（有界 120ms 连接/事务超时，兼容 Chrome/Electron/现代浏览器与文档控件）。
fn probe_uia_text_selection_readonly(pt: POINT) -> UiaSelectionProbeResult {
    let mut res = UiaSelectionProbeResult::default();
    unsafe {
        let co_hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        let need_uninit = co_hr.is_ok();

        let uia_res =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                .or_else(|_| {
                    CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                });
        if let Ok(uia) = uia_res {
            if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
                let _ = uia2.SetConnectionTimeout(SelectionTranslatePolicy::UIA_PROBE_TIMEOUT_MS);
                let _ = uia2.SetTransactionTimeout(SelectionTranslatePolicy::UIA_PROBE_TIMEOUT_MS);
            }
            if let Ok(hit_el) = uia.ElementFromPoint(pt) {
                let ctrl_type = hit_el.CurrentControlType().map(|c| c.0).unwrap_or(0);
                res.uia_control_type_id = ctrl_type;
                res.uia_hit_non_text_interactive_control =
                    SelectionTranslatePolicy::is_non_text_interactive_control_type(ctrl_type);

                let (state, txt) = read_uia_text_pattern_selection(&hit_el);
                res.text_probe_state = state;
                res.selected_text = txt;
            }
            if res.text_probe_state == TextSelectionProbeState::Unavailable
                && !res.uia_hit_non_text_interactive_control
                && let Ok(focused) = uia.GetFocusedElement()
            {
                if res.uia_control_type_id == 0 {
                    let ctrl_type = focused.CurrentControlType().map(|c| c.0).unwrap_or(0);
                    res.uia_control_type_id = ctrl_type;
                    res.uia_hit_non_text_interactive_control =
                        SelectionTranslatePolicy::is_non_text_interactive_control_type(ctrl_type);
                }
                let (state, txt) = read_uia_text_pattern_selection(&focused);
                res.text_probe_state = state;
                res.selected_text = txt;
            }
        }

        if need_uninit {
            CoUninitialize();
        }
    }
    res
}

/// 对外暴露只读 UIA 选区采集探针（供 SuperPanel 上下文捕获等无剪贴板污染路径复用）。
pub(crate) fn probe_uia_selected_text_at(x: i32, y: i32) -> Option<String> {
    probe_uia_text_selection_readonly(POINT { x, y }).selected_text
}

fn evaluate_selection_gate(input: &SelectionGateInput) -> SelectionGateDecision {
    SelectionTranslatePolicy::evaluate(input)
}

/// 零剪贴板污染异步探测当前选区文本、Win32 Edit / UIA `TextPattern` 与光标状态，
/// 统一交由 `SelectionTranslatePolicy::evaluate` 四层门控仲裁放行。
fn probe_selection_for_orb_non_polluting(ctx: &OrbSelectionProbeContext) -> Option<String> {
    let mut ci = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    let (is_ibeam, is_arrow_or_hand) = unsafe {
        if GetCursorInfo(&mut ci).is_ok() {
            let ib = LoadCursorW(None, IDC_IBEAM).is_ok_and(|c| ci.hCursor == c);
            let ah = LoadCursorW(None, IDC_ARROW).is_ok_and(|c| ci.hCursor == c)
                || LoadCursorW(None, IDC_HAND).is_ok_and(|c| ci.hCursor == c);
            (ib, ah)
        } else {
            (false, false)
        }
    };

    let root_hwnd = if !ctx.hit_hwnd.0.is_null() {
        let r = unsafe { GetAncestor(ctx.hit_hwnd, GA_ROOT) };
        if !r.0.is_null() { r } else { ctx.hit_hwnd }
    } else {
        unsafe { GetForegroundWindow() }
    };
    let root_window_class = read_window_class_name(root_hwnd);
    let point_window_class = read_window_class_name(ctx.hit_hwnd);

    let mut gui = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let focus_hwnd = if unsafe { GetGUIThreadInfo(0, &mut gui) }.is_ok() {
        gui.hwndFocus
    } else {
        HWND::default()
    };
    let focus_control_class = read_window_class_name(focus_hwnd);
    let is_native_edit_control =
        SelectionTranslatePolicy::is_native_edit_class_name(&focus_control_class);

    let mut native_edit_probe_succeeded = false;
    let mut native_edit_has_selection = false;
    let mut native_selected_text: Option<String> = None;

    if !focus_hwnd.0.is_null() && is_native_edit_control {
        const EM_GETSEL_MSG: u32 = 0x00B0;
        let mut sel_start = 0u32;
        let mut sel_end = 0u32;
        let mut ret = 0usize;
        let ok = unsafe {
            SendMessageTimeoutW(
                focus_hwnd,
                EM_GETSEL_MSG,
                WPARAM((&mut sel_start as *mut u32) as usize),
                LPARAM((&mut sel_end as *mut u32) as isize),
                SMTO_ABORTIFHUNG,
                SelectionTranslatePolicy::WIN32_PROBE_TIMEOUT_MS,
                Some(&mut ret),
            )
        };
        if ok.0 != 0 {
            native_edit_probe_succeeded = true;
            if sel_end > sel_start {
                let mut total_len = 0usize;
                let _ = unsafe {
                    SendMessageTimeoutW(
                        focus_hwnd,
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
                            focus_hwnd,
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
                                native_edit_has_selection = true;
                                native_selected_text = Some(sel);
                            }
                        }
                    }
                } else {
                    native_edit_has_selection = true;
                }
            }
        }
    }

    let uia_probe = if native_edit_probe_succeeded {
        UiaSelectionProbeResult::default()
    } else {
        probe_uia_text_selection_readonly(ctx.pt)
    };

    let gate_input = SelectionGateInput {
        trigger_kind: ctx.trigger_kind,
        drag_dx: ctx.drag_dx,
        drag_dy: ctx.drag_dy,
        monitor_width_px: ctx.monitor_width_px,
        monitor_height_px: ctx.monitor_height_px,
        has_nc_hit_test: ctx.has_nc_hit_test,
        nc_hit_test_code: ctx.nc_hit_test_code,
        root_window_class,
        point_window_class,
        focus_control_class,
        is_native_edit_control,
        native_edit_probe_succeeded,
        native_edit_has_selection,
        text_probe_state: uia_probe.text_probe_state,
        is_i_beam_cursor: is_ibeam,
        is_arrow_or_hand_cursor: is_arrow_or_hand,
        uia_control_type_id: uia_probe.uia_control_type_id,
        uia_hit_non_text_interactive_control: uia_probe.uia_hit_non_text_interactive_control,
    };

    let decision = evaluate_selection_gate(&gate_input);
    if !decision.allow {
        return None;
    }
    Some(
        native_selected_text
            .or(uia_probe.selected_text)
            .unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_overlays::SelectionGateRejectReason;

    #[test]
    fn selection_copy_slow_poll_budget_supports_600ms_im_early_exit_and_zero_leak_on_empty() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::{Duration, Instant};

        // 1. 生产常量预算校验：15ms * 40 = 600ms
        assert_eq!(super::super::SELECTION_COPY_POLL_STEP_MS, 15);
        assert_eq!(super::super::SELECTION_COPY_MAX_WAIT_MS, 600);
        assert_eq!(super::super::SELECTION_COPY_MAX_POLL_ITERS, 40);

        // 2. 模拟慢响应 IM（超出旧 210ms 上限、在第 18 步到达），验证早到早退不等待满窗口
        let ticks = AtomicUsize::new(0);
        let (changed, text, polls) = super::super::poll_selection_clipboard_with_budget(
            100,
            Duration::from_millis(1),
            Duration::from_millis(40),
            || {
                let t = ticks.fetch_add(1, Ordering::Relaxed) + 1;
                if t >= 18 { 101 } else { 100 }
            },
            || Some("微信慢拷贝选区文本".to_string()),
        );
        assert!(changed);
        assert_eq!(text, "微信慢拷贝选区文本");
        assert_eq!(polls, 18);

        // 3. 无选区场景（剪贴板序列号始终未变）：必须跑满预算后返回空字符串，绝不泄漏旧剪贴板内容
        let mut stale_reads = 0usize;
        let t0 = Instant::now();
        let (empty_changed, empty_text, empty_polls) =
            super::super::poll_selection_clipboard_with_budget(
                200,
                Duration::from_millis(1),
                Duration::from_millis(10),
                || 200,
                || {
                    stale_reads += 1;
                    Some("SECRET_OLD_CLIPBOARD".to_string())
                },
            );
        assert!(!empty_changed);
        assert!(empty_text.is_empty());
        assert_eq!(empty_polls, 10);
        assert_eq!(stale_reads, 0, "seq unchanged must never read stale clipboard");
        assert!(t0.elapsed() >= Duration::from_millis(8));
    }

    #[test]
    fn selection_gate_arbitrates_uia_text_pattern_and_non_text_controls() {
        // 1. 浏览器/Electron 下即使光标不是 I-Beam，只要 UIA TextPattern 确认非空选区即放行
        let browser_with_sel = SelectionGateInput {
            trigger_kind: SelectionTriggerKind::Drag,
            drag_dx: 80,
            drag_dy: 2,
            monitor_width_px: 1920,
            monitor_height_px: 1080,
            has_nc_hit_test: true,
            nc_hit_test_code: SelectionTranslatePolicy::HT_CLIENT,
            root_window_class: "Chrome_WidgetWin_1".to_string(),
            text_probe_state: TextSelectionProbeState::SupportedWithNonEmptySelection,
            is_i_beam_cursor: false,
            is_arrow_or_hand_cursor: true,
            uia_control_type_id: SelectionTranslatePolicy::UIA_DOCUMENT,
            ..Default::default()
        };
        assert_eq!(
            evaluate_selection_gate(&browser_with_sel),
            SelectionGateDecision {
                allow: true,
                reason: SelectionGateRejectReason::Allowed,
            }
        );

        // 2. UIA TextPattern 确认选区为空时，即使处于 I-Beam 也绝不弹出悬浮球
        let empty_text_pat = SelectionGateInput {
            trigger_kind: SelectionTriggerKind::DoubleClick,
            has_nc_hit_test: true,
            nc_hit_test_code: SelectionTranslatePolicy::HT_CLIENT,
            text_probe_state: TextSelectionProbeState::SupportedButEmpty,
            is_i_beam_cursor: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate_selection_gate(&empty_text_pat),
            SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::TextPatternEmptySelection,
            }
        );

        // 3. UIA 命中按钮等非文本交互控件时拦截
        let button_hit = SelectionGateInput {
            trigger_kind: SelectionTriggerKind::Drag,
            drag_dx: 30,
            drag_dy: 4,
            monitor_width_px: 1920,
            monitor_height_px: 1080,
            text_probe_state: TextSelectionProbeState::Unavailable,
            uia_control_type_id: SelectionTranslatePolicy::UIA_BUTTON,
            uia_hit_non_text_interactive_control: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate_selection_gate(&button_hit),
            SelectionGateDecision {
                allow: false,
                reason: SelectionGateRejectReason::DragWithoutTextCue,
            }
        );
    }
}
