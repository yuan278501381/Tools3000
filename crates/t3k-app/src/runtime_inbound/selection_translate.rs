//! 划词翻译浮标钩子槽位 (`SelectionTranslate`)、视觉主题快照广播与 P3 工具配置同步。
//!
//! 从 `runtime_wiring.rs` 高内聚拆出，保持控制核模块单文件 `<= 2200` 行。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde_json::json;
use t3k_hooks::constants::{TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT};
use t3k_hooks::{MouseSlotKind, input_context_bits};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_overlays::{SelectionTranslatePolicy, SelectionTranslateTrigger};
use t3k_system::{AutoThemeSnapshotState, SurfaceMaterialKind, VisualThemeInput};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, GUITHREADINFO, GetClassNameW, GetCursorInfo, GetGUIThreadInfo, GetSystemMetrics,
    IDC_IBEAM, LoadCursorW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SMTO_ABORTIFHUNG,
    SendMessageTimeoutW, WM_GETTEXT, WM_GETTEXTLENGTH,
};

use super::super::managed_registry::ResidentRole;
use super::super::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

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
            let _ = thread::Builder::new().name("t3k-sel-orb".into()).spawn(move || {
                thread::sleep(std::time::Duration::from_millis(u64::from(
                    SelectionTranslatePolicy::CONFIRM_DELAY_MS,
                )));
                if seq_bg.load(Ordering::Acquire) != seq {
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

/// 同步 `/spotlight`（含 `doubleCtrlMode`）、`/screenAnnotator` 与 `/keycast` 配置至活跃 P3 `OverlayHost`。
pub(crate) fn sync_overlay_tool_settings_from_config(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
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
