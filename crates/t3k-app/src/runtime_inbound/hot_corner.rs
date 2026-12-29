//! 工作流热键动态绑定与 8 触发角悬停/点击拦截子模块 (`runtime_inbound/hot_corner.rs`)。

use super::*;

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

/// 将 `ConfigStore` 的 `/gesture`、`/plugins/gesture/enabled` 与 `/gesture/hotCorners` 全量同步至共享手势与触发角状态。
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
        coord.gesture_shared().load_from_config_json(&gesture_patch);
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
    if let Some(keys) = raw.strip_prefix("keys:").or_else(|| raw.strip_prefix("hotkey:")) {
        let keys_str = keys.trim().to_string();
        if !keys_str.is_empty() {
            // 若命中具名热键直接分发，否则作为组合键发送
            if coord.hotkeys().snapshot_entry(&keys_str).is_some() {
                dispatch_named_hotkey_action(coord, &keys_str);
                return;
            }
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
        }
        return;
    }
    if let Some(prog) = raw.strip_prefix("run:").or_else(|| raw.strip_prefix("shell:")) {
        let prog_str = prog.trim().to_string();
        if !prog_str.is_empty() {
            thread::spawn(move || {
                input_exec::launch_program_spec(&t3k_remapper::ProgramLaunchSpec {
                    path: prog_str,
                    ..Default::default()
                });
            });
        }
        return;
    }
    if let Some(lua_code) = raw.strip_prefix("lua:") {
        let code = lua_code.trim().to_string();
        let br = Arc::clone(coord.bridge());
        if !code.is_empty() {
            thread::spawn(move || {
                let _ = br.dispatch_sync(RpcRequest {
                    method: "lua.execute".to_string(),
                    trace_id: "hotcorner-lua".to_string(),
                    payload: json!({ "script": code }),
                });
            });
        }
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
        "annotator" | "screenannotator" | "screen_annotator" => Some("Toggle Screen Annotator"),
        "ocr" => Some("OCR"),
        "pin" | "pin_paste" | "pinpaste" => Some("Pin Paste"),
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

/// 向 P3 `OverlayHost` 发送 150ms 热区触发确认柔光脉冲 (`gesture.hotZonePulse`)。
fn emit_hot_zone_pulse(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_some()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("gesture", "hotZonePulse", json!({})),
            OutboundPriority::ControlHigh,
        );
    }
}

/// 挂接屏幕触发角点击/滚轮拦截器（零锁热路径快退，支持左/右/中键与滚轮 + 配对 UP 吞噬 + 30ms 滚轮防抖；
/// 绝不在未绑定动作时误吞鼠标按键！）。
pub(crate) fn wire_hot_corner_interceptor(coord: &Arc<P1RuntimeCoordinator>) {
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    let consumed_down_msg = Arc::new(AtomicU32::new(0));
    let last_wheel_ms = Arc::new(AtomicU64::new(0));
    let c_hz = Arc::clone(coord);
    coord
        .mouse_hook()
        .set_hot_zone_interceptor(Some(Arc::new(move |ev: &MouseHookEvent| {
            const WM_LBUTTONUP_CODE: u32 = 0x0202;
            const WM_RBUTTONUP_CODE: u32 = 0x0205;
            const WM_MBUTTONDOWN_CODE: u32 = 0x0207;
            const WM_MBUTTONUP_CODE: u32 = 0x0208;

            // 配对 UP 吞噬：若对应 DOWN 已被触发角消费，吞噬其 UP 防残留孤立弹起
            let pending_down = consumed_down_msg.load(Ordering::Acquire);
            if pending_down != 0 {
                let matched_up = (pending_down == WM_LBUTTONDOWN && ev.msg == WM_LBUTTONUP_CODE)
                    || (pending_down == WM_RBUTTONDOWN && ev.msg == WM_RBUTTONUP_CODE)
                    || (pending_down == WM_MBUTTONDOWN_CODE && ev.msg == WM_MBUTTONUP_CODE);
                if matched_up {
                    consumed_down_msg.store(0, Ordering::Release);
                    return true;
                }
            }

            let trigger_opt = match ev.msg {
                WM_LBUTTONDOWN => Some(HotZoneTrigger::LeftClick),
                WM_RBUTTONDOWN => Some(HotZoneTrigger::RightClick),
                WM_MBUTTONDOWN_CODE => Some(HotZoneTrigger::MiddleClick),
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
                _ => None,
            };
            let Some(trig) = trigger_opt else {
                return false;
            };

            let Some(active_zone_and_mon) = c_hz.try_read_active_hot_zone_fast() else {
                return false;
            };
            let (active_zone, active_monitor_id) = active_zone_and_mon;
            if active_zone == HotZone::None {
                return false;
            }
            let state = c_hz.gesture_shared().hot_corner_snapshot();
            if !state.enabled {
                return false;
            }
            let prof = t3k_gesture::resolve_effective_hot_zone_profile(
                &state.shared,
                &state.monitors,
                &active_monitor_id,
            );
            if let Some(cfg) = prof.and_then(|p| p.get(active_zone, trig))
                && !cfg.is_empty()
            {
                if ev.msg == WM_MOUSEWHEEL {
                    let now = monotonic_ms();
                    let prev = last_wheel_ms.load(Ordering::Acquire);
                    if now.saturating_sub(prev) < 30 {
                        return true;
                    }
                    last_wheel_ms.store(now, Ordering::Release);
                } else {
                    consumed_down_msg.store(ev.msg, Ordering::Release);
                }
                let cfg_owned = cfg.clone();
                let c_exec = Arc::clone(&c_hz);
                thread::spawn(move || {
                    emit_hot_zone_pulse(&c_exec);
                    dispatch_hot_corner_action(&c_exec, cfg_owned);
                });
                return true;
            }
            // 铁律：未绑定触发角动作时必须返回 false 原生放行，严禁吞掉右键/左键/中键！
            false
        })));
}

/// 在后台/前景巡检周期中评估当前光标的触发角/贴边悬停状态，并驱动 P3 `Tools3000_HotZoneIndicator`。
pub(crate) fn poll_hot_corner_hover_tick(coord: &Arc<P1RuntimeCoordinator>) {
    let state = coord.gesture_shared().hot_corner_snapshot();
    if !state.enabled {
        return;
    }
    let live_cursor = {
        #[cfg(windows)]
        {
            let mut pt = windows::Win32::Foundation::POINT::default();
            if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok() {
                Some((pt.x, pt.y))
            } else {
                coord.latest_cursor_pos()
            }
        }
        #[cfg(not(windows))]
        {
            coord.latest_cursor_pos()
        }
    };
    let Some((x, y)) = live_cursor else {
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

    let (
        triggered_opt,
        next_zone,
        prev_zone,
        active_mon_id,
        prev_mon_id,
        progress_to_emit,
    ) = {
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
        let prev_mon = tracker.last_notified_monitor_id.clone();
        let next = if state.show_zone_indicator {
            eval_state.active_zone
        } else {
            HotZone::None
        };
        let next_mon = if next == HotZone::None {
            String::new()
        } else {
            tracker.active_monitor_id.clone()
        };
        tracker.last_notified_zone = next;
        tracker.last_notified_monitor_id = next_mon.clone();

        let progress_opt = if next != HotZone::None {
            let pct = (eval_state.dwell_progress.clamp(0.0, 1.0) * 100.0).round() as u8;
            if pct != tracker.last_notified_progress_pct || next != prev || next_mon != prev_mon {
                tracker.last_notified_progress_pct = pct;
                Some(f32::from(pct) / 100.0)
            } else {
                None
            }
        } else {
            tracker.last_notified_progress_pct = 0;
            None
        };

        (triggered, next, prev, next_mon, prev_mon, progress_opt)
    };

    if let Some(triggered_cfg) = triggered_opt
        && !triggered_cfg.action.trim().is_empty()
        && !triggered_cfg.action.trim().eq_ignore_ascii_case("none")
    {
        let c_exec = Arc::clone(coord);
        thread::spawn(move || {
            emit_hot_zone_pulse(&c_exec);
            dispatch_hot_corner_action(&c_exec, triggered_cfg);
        });
    }

    if next_zone != prev_zone || active_mon_id != prev_mon_id {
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
            let active_mon = monitors
                .iter()
                .find(|m| !active_mon_id.is_empty() && m.id == active_mon_id)
                .or_else(|| {
                    monitors.iter().find(|m| {
                        x >= m.rc_monitor.left
                            && x < m.rc_monitor.right
                            && y >= m.rc_monitor.top
                            && y < m.rc_monitor.bottom
                    })
                })
                .or_else(|| monitors.first())
                .cloned();
            let payload = if let Some(mon) = active_mon {
                json!({
                    "zone": zone_key,
                    "monitorId": mon.id,
                    "monitorRect": {
                        "left": mon.rc_monitor.left,
                        "top": mon.rc_monitor.top,
                        "right": mon.rc_monitor.right,
                        "bottom": mon.rc_monitor.bottom,
                    },
                    "dpiScale": mon.dpi_scale,
                })
            } else {
                json!({ "zone": zone_key, "monitorId": active_mon_id })
            };
            let initial_progress = progress_to_emit;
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
                    &HostEnvelope::cmd("gesture", "hotZoneShow", payload),
                    OutboundPriority::Normal,
                );
                if let Some(p) = initial_progress {
                    let _ = reg_bg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("gesture", "hotZoneProgress", json!({ "progress": p })),
                        OutboundPriority::Normal,
                    );
                }
            });
        }
    } else if let Some(p) = progress_to_emit
        && coord
            .registry()
            .resident_pid(ResidentRole::OverlayHost)
            .is_some()
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd("gesture", "hotZoneProgress", json!({ "progress": p })),
            OutboundPriority::Normal,
        );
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
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("capture", "capture.closed", json!({})));
        assert_eq!(coord.arbitrator().context_bits() & (input_context_bits::CAPTURE_OVERLAY | input_context_bits::CAPTURE_FREEZE), 0);
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("pin", "pin.neutralizeAltMenu", json!({})));
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("pin", "neutralizeAltMenu", json!({})));
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("pin", "pin.zoomTelemetry", json!({ "line": "[PinZoom] wheel delta=120 scale=1.05" })));
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("pin", "zoomTelemetry", json!({ "line": "ignored" })));
        coord.handle_resident_inbound(ResidentRole::OverlayHost, &HostEnvelope::event("pin", "pin.upsertBgraFrame", json!({ "pinId": 42, "width": 2, "height": 2, "stride": 8, "bgraBase64": "AAAAAAAAAAAAAAAAAAAAAA==", "noteText": "from-p3" })));
        assert!(coord.ledger().is_pin_shm_alive(42));
        assert_eq!(coord.ledger().active_sticky_count(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_record_encode_duplex_init_populates_valid_init_wire_and_defaults() {
        let dir = std::env::temp_dir().join(format!("t3k_rec_init_u_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // 1. 全缺省输入（无 panic，奇数字节边界自动偶数对齐）
        let p_def = build_record_encode_init_params(
            "T3kUnit",
            &dir,
            &json!({}),
            &json!({ "rect": { "width": 1001, "height": 503 } }),
        );
        assert_eq!(p_def.init_wire.width, 1000);
        assert_eq!(p_def.init_wire.height, 502);
        assert_eq!(p_def.init_wire.fps, 60);
        assert_eq!(p_def.init_wire.bitrate_mbps, 12);
        assert_eq!(p_def.init_wire.enable_audio, 1);
        assert_eq!(p_def.init_wire.audio_sample_rate, 48_000);
        assert_eq!(p_def.init_wire.audio_channels, 2);
        assert!(p_def.init_wire.frame_slot_bytes >= (1000 * 502 * 4) as u64);
        assert!(p_def.shm_name.contains("T3kUnit"));
        assert!(p_def.output_path_utf8.ends_with(".mp4"));
        let duplex_def = p_def.as_duplex_init();
        assert_eq!(duplex_def.init_wire.enable_audio, 1);
        assert_eq!(duplex_def.shm_name, p_def.shm_name);

        // 2. 从 /recording 与 payload 覆写参数
        let custom_out = dir.join("custom.gif").display().to_string();
        let p_custom = build_record_encode_init_params(
            "T3kUnit",
            &dir,
            &json!({ "format": "gif", "fps": 24, "bitrate": 8, "encoderMode": "software" }),
            &json!({
                "sessionId": "s_custom",
                "outputPath": custom_out,
                "shmName": "Local\\custom_shm_1",
                "rect": { "width": 640, "height": 360 },
                "traceId": "tr-rec-1",
                "blockedCodecsCsv": "h264_nvenc",
            }),
        );
        assert_eq!(p_custom.init_wire.width, 640);
        assert_eq!(p_custom.init_wire.height, 360);
        assert_eq!(p_custom.init_wire.fps, 24);
        assert_eq!(p_custom.init_wire.bitrate_mbps, 8);
        assert_eq!(p_custom.init_wire.enable_audio, 1);
        assert_eq!(p_custom.init_wire.audio_sample_rate, 48_000);
        assert_eq!(p_custom.init_wire.audio_channels, 2);
        assert_eq!(p_custom.output_path_utf8, custom_out);
        assert_eq!(p_custom.shm_name, "Local\\custom_shm_1");
        let duplex_c = p_custom.as_duplex_init();
        assert_eq!(duplex_c.trace_id, "tr-rec-1");
        assert_eq!(duplex_c.blocked_codecs_csv, "h264_nvenc");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn phase4_inbound_passthrough_and_hover_payload_builder_preserve_contracts() {
        // 1. dialog.* 与 translate.* 允许透传至 MessageBridge，不被 is_resident_inbound_handled_rpc 截流
        let dlg_rpc = HostEnvelope {
            kind: "rpc".to_string(),
            id: 1,
            target: "dialog".to_string(),
            method: "dialog.navigate".to_string(),
            payload: json!({ "path": r"C:\Work" }),
            trace_id: None,
        };
        assert!(!is_resident_inbound_handled_rpc(&dlg_rpc));
        let tr_rpc = HostEnvelope {
            kind: "rpc".to_string(),
            id: 2,
            target: "translate".to_string(),
            method: "translate.text".to_string(),
            payload: json!({ "text": "hello" }),
            trace_id: None,
        };
        assert!(!is_resident_inbound_handled_rpc(&tr_rpc));

        // 2. 剪贴板悬停预览转发载荷构造支持负坐标副屏与 DPI 换算
        let fwd = build_clipboard_hover_forward_payload(
            json!({ "id": 7, "kind": "text", "content": "Rust 2026" }),
            (-1200, 100, -780, 620),
            80.0,
            None,
            (-1920, 0, 0, 1040),
            1.5,
        );
        assert_eq!(fwd["anchorYPx"], json!(220));
        assert_eq!(fwd["popupRect"]["left"], json!(-1200));
        assert_eq!(fwd["workArea"]["left"], json!(-1920));
    }
}
