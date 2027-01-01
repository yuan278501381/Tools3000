use super::*;
use t3k_isolation::RuntimeNamespace;

pub(crate) fn make_test_root(tag: &str) -> HostCompositionRoot {
    use std::sync::atomic::{AtomicU64, Ordering};
    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut ns = RuntimeNamespace::from_lookup(|_| None);
    ns.prefix = format!("T3kCompatRpc_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
    ns.allow_scm_service = false;
    let data_dir = std::env::temp_dir().join(&ns.prefix);
    let _ = std::fs::remove_dir_all(&data_dir);
    HostCompositionRoot::bootstrap(crate::composition::HostBootConfig::for_probe(ns, data_dir))
        .expect("bootstrap")
}

#[test]
fn real_system_queries_return_live_hardware_and_stats_data() {
    let root = make_test_root("Live");
    // 真实磁盘卷应至少包含系统盘
    let drives_resp = root.dispatch_rpc(RpcRequest {
        method: "search.getDrives".to_string(),
        trace_id: "t-drives".to_string(),
        payload: json!({}),
    });
    assert!(drives_resp.ok);
    let drives = drives_resp.data.unwrap();
    assert!(!drives.as_array().unwrap().is_empty());

    // 真实显示器枚举至少 1 屏且宽高 > 0
    let mon_resp = root.dispatch_rpc(RpcRequest {
        method: "windowManager.getMonitors".to_string(),
        trace_id: "t-mon".to_string(),
        payload: json!({}),
    });
    assert!(mon_resp.ok);
    let mons = mon_resp.data.unwrap()["monitors"].as_array().unwrap().clone();
    assert!(!mons.is_empty());
    assert!(mons[0]["width"].as_i64().unwrap() > 0);

    // 真实虚拟桌面至少 1 个
    let vd_resp = root.dispatch_rpc(RpcRequest {
        method: "windowManager.getVirtualDesktops".to_string(),
        trace_id: "t-vd".to_string(),
        payload: json!({}),
    });
    assert!(vd_resp.ok);
    assert!(vd_resp.data.unwrap()["count"].as_u64().unwrap() >= 1);

    // AtomicInputStats 增量实时汇聚到 stats.getToday & stats.getTotal
    root.stats().record_key_down(b'A' as usize);
    root.stats().record_left_click();
    let today_resp = root.dispatch_rpc(RpcRequest {
        method: "stats.getToday".to_string(),
        trace_id: "t-today".to_string(),
        payload: json!({}),
    });
    assert!(today_resp.ok);
    assert!(today_resp.data.unwrap()["totalKeys"].as_u64().unwrap() >= 1);

    let locks_resp = root.dispatch_rpc(RpcRequest {
        method: "stats.getKeyboardLockStates".to_string(),
        trace_id: "t-locks".to_string(),
        payload: json!({}),
    });
    assert!(locks_resp.ok);
    assert!(locks_resp.data.unwrap().get("capsLock").is_some());

    // Inpaint 状态真实字段齐全且与硬件分档执行计划 1:1 一致
    let inp_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.getInpaintModelStatus".to_string(),
        trace_id: "t-inpaint".to_string(),
        payload: json!({}),
    });
    assert!(inp_resp.ok);
    let inp_data = inp_resp.data.unwrap();
    assert_eq!(
        inp_data["usingGpu"],
        json!(root.resource_profile().budgets.inpaint_use_directml_gpu)
    );
    assert!(inp_data["maxInferSide"].as_u64().unwrap_or(0) >= 256);

    // perf.getResourceProfile 与 perf.getMetrics 返回完整硬件分级治理字段
    let rp_resp = root.dispatch_rpc(RpcRequest {
        method: "perf.getResourceProfile".to_string(),
        trace_id: "t-rp".to_string(),
        payload: json!({}),
    });
    assert!(rp_resp.ok);
    let rp = rp_resp.data.unwrap();
    assert!(rp["hardware"]["memoryTier"].is_string());
    assert!(rp["hardware"]["totalMemoryGB"].as_u64().unwrap_or(0) >= 1);
    assert!(rp["hardware"]["storageType"].is_string());
    assert!(rp["hardware"]["osGeneration"].is_string());
    assert!(rp["hardware"]["gpuClass"].is_string());
    for field in [
        "pinHotPixelBudgetMB",
        "captureHistoryMaxMemoryMB",
        "ocrWorkerIdleExitSec",
        "clipboardIdleDestroyMin",
        "idlePrivateWsWatermarkMB",
        "hddPagefileGuardActive",
        "inpaintUseDirectMlGpu",
        "inpaintMaxInferSide",
        "overlayCompositorIdleReleaseSec",
        "gpuiMemoryPolicy",
        "gpuiIdleExitSsdSec",
        "gpuiIdleExitHddSec",
        "gpuiPopupIdleDestroySsdSec",
        "gpuiPopupIdleDestroyHddSec",
        "gpuiSearchIdleDestroySsdSec",
        "gpuiSearchIdleDestroyHddSec",
        "gpuiQuickLookIdleDestroySsdSec",
        "gpuiQuickLookIdleDestroyHddSec",
    ] {
        assert!(rp["budgets"].get(field).is_some(), "missing budget field: {field}");
    }

    let pm_resp = root.dispatch_rpc(RpcRequest {
        method: "perf.getMetrics".to_string(),
        trace_id: "t-pm".to_string(),
        payload: json!({}),
    });
    assert!(pm_resp.ok);
    let pm = pm_resp.data.unwrap();
    assert!(pm["workingSetBytes"].as_u64().unwrap_or(0) > 0);
    assert!(pm["memoryMB"].as_f64().unwrap_or(0.0) > 0.0);
    assert!(pm["privateMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
    assert!(pm["cpuUsage"].is_number());
    assert!(pm["cpuPercent"].is_number());

    // 清理测试账本状态
    clear_stats_all_in_ledger(root.supervisor().data_dir(), &root.stats());
}

#[test]
fn gpui_settings_and_tray_rpc_contracts_match_e3fb5d09_shapes() {
    let root = make_test_root("Contracts");

    // 1. plugins.getAll 返回 15 模块标准数组，plugins.setEnabled 同步别名且回显生效
    let p_resp = root.dispatch_rpc(RpcRequest {
        method: "plugins.getAll".to_string(),
        trace_id: "c-1".to_string(),
        payload: json!({}),
    });
    assert!(p_resp.ok);
    let plugins = p_resp.data.unwrap();
    let arr = plugins.as_array().expect("plugins.getAll must return JSON array");
    assert_eq!(arr.len(), 15);
    assert!(arr.iter().any(|p| p["id"] == "capture" && p["enabled"] == true));
    let wm_plug = arr.iter().find(|p| p["id"] == "window_manager").unwrap();
    assert_eq!(wm_plug["fileName"], json!("Tools3000_Overlay.exe"));
    assert!(!plugins.to_string().contains("Tools3000_WindowKit.exe"));
    let kr_plug = arr.iter().find(|p| p["id"] == "keyboard_remapper").unwrap();
    assert_eq!(kr_plug["enabled"], json!(false));

    // quicklook.getSettings 在 plugins.setEnabled 写入 /quicklook/enabled 后仍保留 /quickLook/adapters
    let _ = root.dispatch_rpc(RpcRequest {
        method: "quicklook.updateSettings".to_string(),
        trace_id: "c-1q0".to_string(),
        payload: json!({ "adapters": { "totalCommander": false } }),
    });
    let _ = root.dispatch_rpc(RpcRequest {
        method: "plugins.setEnabled".to_string(),
        trace_id: "c-1q".to_string(),
        payload: json!({ "id": "quick_look", "enabled": false }),
    });
    let ql_resp = root.dispatch_rpc(RpcRequest {
        method: "quicklook.getSettings".to_string(),
        trace_id: "c-1q2".to_string(),
        payload: json!({}),
    });
    assert!(ql_resp.ok);
    let ql = ql_resp.data.unwrap();
    assert_eq!(ql["enabled"], json!(false));
    assert_eq!(ql.pointer("/adapters/fileDialog"), Some(&json!(true)));
    assert_eq!(ql.pointer("/adapters/totalCommander"), Some(&json!(false)));

    // 2. hotkey.getAll 返回数组；hotkey.rebind 兼容 "hotkey" 键；hotkey.getExclusions 返回 global/globalApps/perHotkey/fullscreenExempt
    let hk_resp = root.dispatch_rpc(RpcRequest {
        method: "hotkey.getAll".to_string(),
        trace_id: "c-2".to_string(),
        payload: json!({}),
    });
    assert!(hk_resp.ok);
    let hk_arr = hk_resp.data.unwrap();
    assert!(hk_arr.as_array().expect("hotkey.getAll must return JSON array").len() >= 10);

    let rebind_resp = root.dispatch_rpc(RpcRequest {
        method: "hotkey.rebind".to_string(),
        trace_id: "c-3".to_string(),
        payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+Shift+A" }),
    });
    assert!(rebind_resp.ok);
    assert_eq!(rebind_resp.data.unwrap()["shortcut"], "Ctrl+Shift+A");

    let ex_resp = root.dispatch_rpc(RpcRequest {
        method: "hotkey.getExclusions".to_string(),
        trace_id: "c-4".to_string(),
        payload: json!({}),
    });
    assert!(ex_resp.ok);
    let ex = ex_resp.data.unwrap();
    assert!(ex["global"].is_array());
    assert!(ex["globalApps"].is_array());
    assert!(ex["perHotkey"].is_object());
    assert!(ex["fullscreenExempt"].is_array());

    // 3. general.getSettings 含完整默认值 + elevated + dark + resolvedLanguage
    let gen_resp = root.dispatch_rpc(RpcRequest {
        method: "general.getSettings".to_string(),
        trace_id: "c-5".to_string(),
        payload: json!({}),
    });
    assert!(gen_resp.ok);
    let general_data = gen_resp.data.unwrap();
    assert!(general_data.get("elevated").and_then(Value::as_bool).is_some());
    assert!(general_data.get("dark").and_then(Value::as_bool).is_some());
    assert!(general_data.get("surfaceMaterial").and_then(Value::as_str).is_some());
    assert!(general_data.get("resolvedLanguage").and_then(Value::as_str).is_some());

    // 4. windowManager.updateSettings 必须深合并，绝不擦除同级兄弟键
    let _ = root.dispatch_rpc(RpcRequest {
        method: "windowManager.updateSettings".to_string(),
        trace_id: "c-6a".to_string(),
        payload: json!({ "settings": { "snapZones": { "gap": 12 }, "features": { "snapZones": true } } }),
    });
    let _ = root.dispatch_rpc(RpcRequest {
        method: "windowManager.updateSettings".to_string(),
        trace_id: "c-6b".to_string(),
        payload: json!({ "settings": { "features": { "focusBorder": true } } }),
    });
    let wm_resp = root.dispatch_rpc(RpcRequest {
        method: "windowManager.getSettings".to_string(),
        trace_id: "c-6c".to_string(),
        payload: json!({}),
    });
    assert!(wm_resp.ok);
    let wm = wm_resp.data.unwrap();
    assert_eq!(wm.pointer("/settings/snapZones/gap"), Some(&json!(12)));
    assert_eq!(wm.pointer("/settings/features/snapZones"), Some(&json!(true)));
    assert_eq!(wm.pointer("/settings/features/focusBorder"), Some(&json!(true)));
    assert!(wm.get("exeAvailable").and_then(Value::as_bool).is_some());

    // 5. gesture.getProfiles 必须返回数组；tray.getSnapshot 聚合 8 域；config.update 可用
    let gp_resp = root.dispatch_rpc(RpcRequest {
        method: "gesture.getProfiles".to_string(),
        trace_id: "c-7".to_string(),
        payload: json!({}),
    });
    assert!(gp_resp.ok);
    assert!(gp_resp.data.unwrap().is_array());

    let snap_resp = root.dispatch_rpc(RpcRequest {
        method: "tray.getSnapshot".to_string(),
        trace_id: "c-8".to_string(),
        payload: json!({}),
    });
    assert!(snap_resp.ok);
    let snap = snap_resp.data.unwrap();
    assert_eq!(snap["success"], json!(true));
    assert!(snap["plugins"].is_array());
    assert!(snap["hotkeys"].is_array());
    assert!(snap["general"].is_object());

    let cu_resp = root.dispatch_rpc(RpcRequest {
        method: "config.update".to_string(),
        trace_id: "c-9".to_string(),
        payload: json!({ "patch": { "general": { "surfaceMaterial": "acrylic" } } }),
    });
    assert!(cu_resp.ok);
    assert_eq!(root.config().get_value("/general/surfaceMaterial"), Some(json!("acrylic")));

    // 6. tray.action("exit") 必须立即可触发 manual_quit 且包含 success: true
    let exit_resp = root.dispatch_rpc(RpcRequest {
        method: "tray.action".to_string(),
        trace_id: "c-10".to_string(),
        payload: json!({ "action": "exit" }),
    });
    assert!(exit_resp.ok);
    assert_eq!(exit_resp.data.as_ref().unwrap()["success"], json!(true));
    assert!(root.shutdown().is_manual_quit_requested());
}

#[test]
fn stats_ledger_persists_to_stats_json_and_falls_back_to_legacy_input_stats() {
    let dir = std::env::temp_dir().join(format!("t3k_stats_json_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let stats = t3k_system::AtomicInputStats::new();
    assert!(stats.record_key_down(133));
    stats.record_key_up(133);
    stats.record_left_click();
    let mut ledger = StatsLedger::default();
    let today = current_local_date_ymd();
    let synced = ensure_stats_ledger_synced(&mut ledger, &dir, &stats);
    assert_eq!(synced.days.get(&today).map(|d| d.left_clicks), Some(1));
    assert_eq!(synced.days.get(&today).and_then(|d| d.key_map.get("133")).copied(), Some(1));
    let sub_file = dir.join("stats").join("stats.json");
    assert!(sub_file.is_file());
    assert!(!dir.join("stats.json").is_file());
    assert!(!dir.join("input_stats.json").is_file());
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&sub_file).unwrap()).unwrap();
    assert!(written.get(&today).is_some(), "top-level date key missing");
    assert!(written.get("days").is_none(), "must not wrap with top-level days");
    assert_eq!(written.pointer(&format!("/{today}/keyMap/133")), Some(&json!(1)));

    // 顶层日期 Schema、根目录旧 stats.json（含旧 days 包装）、legacy input_stats.json 三级兼容加载
    let top_dir = dir.join("top_date_schema");
    std::fs::create_dir_all(top_dir.join("stats")).unwrap();
    std::fs::write(top_dir.join("stats").join("stats.json"), serde_json::to_string(&json!({
        today.clone(): { "totalKeys": 9, "leftClicks": 4, "keyMap": { "133": 2 } },
        "_meta": { "version": 2 }
    })).unwrap()).unwrap();
    let mut top_ledger = StatsLedger::default();
    let top_synced = ensure_stats_ledger_synced(&mut top_ledger, &top_dir, &t3k_system::AtomicInputStats::new());
    assert_eq!(top_synced.days.get(&today).and_then(|d| d.key_map.get("133")).copied(), Some(2));
    persist_stats_ledger(&top_dir, top_synced);
    let preserved: Value = serde_json::from_str(&std::fs::read_to_string(top_dir.join("stats").join("stats.json")).unwrap()).unwrap();
    assert_eq!(preserved.pointer("/_meta/version"), Some(&json!(2)));

    let root_fb = dir.join("root_stats_only");
    std::fs::create_dir_all(&root_fb).unwrap();
    std::fs::write(root_fb.join("stats.json"), serde_json::to_string(&json!({
        "days": { today.clone(): { "totalKeys": 15, "leftClicks": 3, "keyMap": {} } }
    })).unwrap()).unwrap();
    let mut rf_ledger = StatsLedger::default();
    assert_eq!(ensure_stats_ledger_synced(&mut rf_ledger, &root_fb, &t3k_system::AtomicInputStats::new()).days.get(&today).map(|d| d.total_keys), Some(15));

    let legacy_dir = dir.join("legacy_only");
    std::fs::create_dir_all(&legacy_dir).unwrap();
    std::fs::write(legacy_dir.join("input_stats.json"), serde_json::to_string(&json!({
        "days": { today.clone(): { "totalKeys": 42, "leftClicks": 7, "keyMap": { "65": 42 } } }
    })).unwrap()).unwrap();
    let mut legacy_ledger = StatsLedger::default();
    let lb = ensure_stats_ledger_synced(&mut legacy_ledger, &legacy_dir, &t3k_system::AtomicInputStats::new()).days.get(&today).expect("legacy");
    assert_eq!((lb.total_keys, lb.left_clicks), (42, 7));

    let flush_dir = dir.join("flush_entry");
    let fs_stats = t3k_system::AtomicInputStats::new();
    assert!(fs_stats.record_key_down(133));
    fs_stats.record_key_up(133);
    flush_stats_ledger_to_disk(&flush_dir, &fs_stats);
    let flushed: Value = serde_json::from_str(&std::fs::read_to_string(flush_dir.join("stats").join("stats.json")).unwrap()).unwrap();
    assert_eq!(flushed.pointer(&format!("/{today}/keyMap/133")), Some(&json!(1)));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn pin_group_control_covers_status_all_15_actions_32_groups_12_colors_and_offline_isolation() {
    let root = make_test_root("PinGroupCtrl");

    // 1. {} 与 { "action": "status" } 只读查询放行 + 12 色 + 1..=32 + activeFilter 默认 -1
    for payload in [json!({}), json!({ "action": "status" })] {
        let resp = root.dispatch_rpc(RpcRequest {
            method: "capture.pinGroupControl".to_string(),
            trace_id: "pg-status".to_string(),
            payload,
        });
        assert!(resp.ok);
        let d = resp.data.unwrap();
        assert_eq!(d["success"], json!(true));
        assert_eq!(d["activeFilter"], json!(-1));
        assert_eq!(d["allHidden"], json!(false));
        assert_eq!(d["maxGroupId"], json!(32));
        assert_eq!(d["nextAvailableGroupId"], json!(1));
        assert_eq!(d["groupBarMode"], json!("off"));
        assert_eq!(d["palettePresets"].as_array().unwrap().len(), 12);
        assert_eq!(d["catalog"].as_array().unwrap().len(), 32);
        assert_eq!(d["catalog"][0]["shortLabel"], json!("G1"));
        assert_eq!(d["catalog"][0]["hasCustomization"], json!(false));
    }

    // 2. 未知动作键 / 非法模式返回 Err(-32602 / INVALID_PARAMS)
    let bad_key = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-bad".to_string(),
        payload: json!({ "unknownActionKey": true }),
    });
    assert!(!bad_key.ok);
    assert_eq!(bad_key.error.unwrap().code, "INVALID_PARAMS");

    let bad_mode = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-bad-mode".to_string(),
        payload: json!({ "setGroupBarMode": "invalid_mode" }),
    });
    assert!(!bad_mode.ok);

    // 3. 0 贴图离线建组绝不唤醒 OverlayHost，正确写盘 /capture/pinGroups 与规范化 groupBarMode
    let create_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-create".to_string(),
        payload: json!({ "createNewGroup": true }),
    });
    assert!(create_resp.ok);
    assert!(root.registry().resident_pid(ResidentRole::OverlayHost).is_none());
    let cd = create_resp.data.unwrap();
    assert_eq!(cd["nextAvailableGroupId"], json!(2));
    assert!(root.config().get_value("/capture/pinGroups/1").is_some());

    let mode_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-mode".to_string(),
        payload: json!({ "setGroupBarMode": "auto" }),
    });
    assert!(mode_resp.ok);
    assert_eq!(mode_resp.data.unwrap()["groupBarMode"], json!("auto_peek"));

    // 4. updateGroupMeta 兼容 "groupId" 别名、renameGroup / recolorGroup、resetGroupMeta
    let upd_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-upd".to_string(),
        payload: json!({
            "updateGroupMeta": { "groupId": 12, "name": "Design", "colorHex": "#10B981" }
        }),
    });
    assert!(upd_resp.ok);
    let ud = upd_resp.data.unwrap();
    assert_eq!(ud["catalog"][11]["shortLabel"], json!("Design"));
    assert_eq!(ud["catalog"][11]["hasCustomization"], json!(true));
    assert_eq!(ud["catalog"][11]["customColorHex"], json!("#10B981"));

    let rn_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-rn".to_string(),
        payload: json!({ "renameGroup": { "groupId": 12, "name": "Specs" } }),
    });
    assert!(rn_resp.ok);
    assert_eq!(rn_resp.data.unwrap()["catalog"][11]["shortLabel"], json!("Specs"));

    let rc_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-rc".to_string(),
        payload: json!({ "recolorGroup": { "groupId": 12, "colorHex": "#8B5CF6" } }),
    });
    assert!(rc_resp.ok);
    assert_eq!(rc_resp.data.unwrap()["catalog"][11]["colorHex"], json!("#8B5CF6"));

    let rst_one = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-rst1".to_string(),
        payload: json!({ "resetGroupMeta": 12 }),
    });
    assert!(rst_one.ok);
    assert_eq!(rst_one.data.unwrap()["catalog"][11]["hasCustomization"], json!(false));

    // 5. 注入测试贴图，验证 autoGroupUngrouped / filterGroup / hideAll / arrangeGroup / dissolveGroup / closeGroup / closeAll
    let px = vec![0xCCu8; 2 * 2 * 4];
    for id in [101u64, 102u64] {
        root.ledger()
            .upsert_pin_with_bgra(
                crate::pin_session_ssot::PinSessionRecord {
                    pin_id: id,
                    rect: crate::pin_session_ssot::LedgerRect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                    width: 2,
                    height: 2,
                    stride: 8,
                    ..Default::default()
                },
                &px,
                100,
            )
            .unwrap();
    }
    let ag_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-auto".to_string(),
        payload: json!({ "autoGroupUngrouped": true }),
    });
    assert!(ag_resp.ok);
    let agd = ag_resp.data.unwrap();
    assert_eq!(agd["affectedCount"], json!(2));
    assert_eq!(agd["ungroupedCount"], json!(0));
    assert_eq!(agd["totalCount"], json!(2));

    let flt_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-flt".to_string(),
        payload: json!({ "filterGroup": 2, "hideAll": true }),
    });
    assert!(flt_resp.ok);
    let fd = flt_resp.data.unwrap();
    assert_eq!(fd["activeFilter"], json!(2));
    assert_eq!(fd["allHidden"], json!(true));

    let arr_grp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-ag".to_string(),
        payload: json!({ "arrangeGroup": 2 }),
    });
    assert!(arr_grp.ok);
    assert_eq!(arr_grp.data.unwrap()["affectedCount"], json!(2));

    let dis_resp = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-dis".to_string(),
        payload: json!({ "dissolveGroup": 2, "hideAll": false }),
    });
    assert!(dis_resp.ok);
    let dd = dis_resp.data.unwrap();
    assert_eq!(dd["affectedCount"], json!(2));
    assert_eq!(dd["ungroupedCount"], json!(2));
    assert_eq!(dd["activeFilter"], json!(-1));
    assert_eq!(dd["allHidden"], json!(false));

    let close_all = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-ca".to_string(),
        payload: json!({ "closeAll": true, "resetAllGroupMeta": true }),
    });
    assert!(close_all.ok);
    assert_eq!(close_all.data.unwrap()["totalCount"], json!(0));
}

#[test]
fn tray_action_and_window_exec_action_propagate_real_success_and_failures() {
    let root = make_test_root("TrayAndWindowExec");

    // 1. tray.action("emergencyFlush") 成功
    let ok_flush = root.dispatch_rpc(RpcRequest {
        method: "tray.action".to_string(),
        trace_id: "ta-1".to_string(),
        payload: json!({ "action": "emergencyFlush" }),
    });
    assert!(ok_flush.ok);
    assert_eq!(ok_flush.data.as_ref().unwrap()["success"], json!(true));

    // 2. tray.action 未知命令 -> 严禁返回 success: true（返回 UNKNOWN_TRAY_ACTION / 直接执行返回 Err）
    let bad_cmd = root.dispatch_rpc(RpcRequest {
        method: "tray.action".to_string(),
        trace_id: "ta-2".to_string(),
        payload: json!({ "action": "unknown.nonexistentCommand" }),
    });
    assert!(!bad_cmd.ok);
    assert_eq!(bad_cmd.error.unwrap().code, "UNKNOWN_TRAY_ACTION");
    let coord_ref = root.coordinator();
    assert!(
        crate::clipboard_ui_bridge::execute_tray_or_panel_action(
            &coord_ref,
            "unknown.nonexistentCommand",
            &json!({}),
        )
        .is_err()
    );

    // 3. restartElevated / restartDemoted 当返回 cancelled: true 时不得退出且返回 Err（防误判成功与 UAC 弹窗）
    let mut ns_mock = RuntimeNamespace::from_lookup(|_| None);
    ns_mock.prefix = format!("T3kTrayMock_{}", std::process::id());
    ns_mock.allow_scm_service = false;
    let mock_dir = std::env::temp_dir().join(&ns_mock.prefix);
    let _ = std::fs::remove_dir_all(&mock_dir);
    std::fs::create_dir_all(&mock_dir).unwrap();
    let mock_bridge = std::sync::Arc::new(t3k_ipc::MessageBridge::new());
    let elev_method = format!("{}.{}", "app", "restartElevated");
    let dem_method = format!("{}.{}", "app", "restartDemoted");
    mock_bridge
        .register_fn("mock_sys", &elev_method, |_req| {
            Ok(json!({ "success": false, "cancelled": true }))
        })
        .unwrap();
    mock_bridge
        .register_fn("mock_sys", &dem_method, |_req| {
            Ok(json!({ "success": false, "cancelled": true }))
        })
        .unwrap();
    let hk_sw = std::sync::Arc::new(crate::runtime_wiring::SwitchableOsHotkeyBackend::with_deferred());
    let mock_coord = crate::runtime_wiring::P1RuntimeCoordinator::bootstrap(
        ns_mock.clone(),
        mock_dir.clone(),
        mock_dir.clone(),
        std::sync::Arc::new(t3k_config::ConfigStore::new()),
        std::sync::Arc::new(t3k_system::EventBus::new()),
        std::sync::Arc::new(t3k_system::RuntimeCapabilitiesHub::new_from_host()),
        std::sync::Arc::new(t3k_system::ResourceProfileSnapshot::probe_base_for_data_dir(&mock_dir)),
        std::sync::Arc::clone(&mock_bridge),
        std::sync::Arc::new(t3k_system::AtomicInputStats::new()),
        std::sync::Arc::new(t3k_hooks::HotkeyManager::new(
            std::sync::Arc::clone(&hk_sw) as std::sync::Arc<dyn t3k_hooks::OsHotkeyBackend>,
        )),
        hk_sw,
        std::sync::Arc::new(t3k_actions::BuiltinCommandBus::new()),
        std::sync::Arc::new(crate::managed_registry::ManagedChildRegistry::new(
            ns_mock,
            mock_dir.clone(),
            mock_dir.clone(),
        )),
        false,
    )
    .unwrap();
    assert!(
        crate::clipboard_ui_bridge::execute_tray_or_panel_action(
            &mock_coord,
            "restartElevated",
            &json!({}),
        )
        .is_err()
    );
    assert!(
        crate::clipboard_ui_bridge::execute_tray_or_panel_action(
            &mock_coord,
            "restartDemoted",
            &json!({}),
        )
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&mock_dir);

    // 4. tray.action("clipboard") 在无常驻 GpuiHost EXE 时真实返回失败（不伪报 success: true）
    let no_gpui = root.dispatch_rpc(RpcRequest {
        method: "tray.action".to_string(),
        trace_id: "ta-4".to_string(),
        payload: json!({ "action": "clipboard" }),
    });
    assert!(!no_gpui.ok);
    assert_eq!(no_gpui.error.unwrap().code, "TRAY_ACTION_FAILED");

    // 5. window.execAction 未知动作返回 UNKNOWN_WINDOW_ACTION，合法动作返回含 "success" 契约
    let bad_win = root.dispatch_rpc(RpcRequest {
        method: "window.execAction".to_string(),
        trace_id: "we-1".to_string(),
        payload: json!({ "action": "noSuchWindowAction" }),
    });
    assert!(!bad_win.ok);
    assert_eq!(bad_win.error.unwrap().code, "UNKNOWN_WINDOW_ACTION");

    let valid_win = root.dispatch_rpc(RpcRequest {
        method: "window.execAction".to_string(),
        trace_id: "we-2".to_string(),
        payload: json!({ "action": "toggle_always_on_top" }),
    });
    assert!(valid_win.ok);
    let wd = valid_win.data.unwrap();
    assert!(wd.get("success").and_then(Value::as_bool).is_some());
    assert_eq!(wd["action"], json!("toggle_always_on_top"));
}

#[test]
fn p0_b3_hotkey_get_all_classifies_internal_vs_external_and_probes_alternatives_and_fallback() {
    use std::sync::{Arc, Mutex};
    use t3k_hooks::{HotkeyDef, OsHotkeyBackend};

    #[derive(Default)]
    struct ConflictMockBackend {
        probed: Mutex<Vec<String>>,
    }

    impl OsHotkeyBackend for ConflictMockBackend {
        fn register_os_hotkey(&self, _id: i32, def: &HotkeyDef) -> bool {
            // Simulate external OS occupancy (1409) for Ctrl+Alt+E; allow Ctrl+Alt+I
            !def.to_display_string().eq_ignore_ascii_case("Ctrl+Alt+E")
        }
        fn unregister_os_hotkey(&self, _id: i32) {}
        fn register_hook_hotkey(
            &self,
            _id: i32,
            _def: HotkeyDef,
            _name: &str,
            _callback: t3k_hooks::HookHotkeyCallback,
            _high_priority: bool,
            _allow_during_fullscreen: bool,
        ) {}
        fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}
        fn unregister_hook_hotkey(&self, _id: i32) {}
        fn set_hook_paused(&self, _paused: bool) {}
        fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
        fn set_hook_remote_suspended(&self, _suspended: bool) {}
        fn last_os_error(&self) -> u32 {
            1409
        }
        fn probe_external_occupied(&self, def: &HotkeyDef) -> bool {
            let s = def.to_display_string();
            self.probed.lock().unwrap().push(s.clone());
            s.eq_ignore_ascii_case("Ctrl+Alt+E")
        }
    }

    // 1. Snapshotless fallback branch: respects /hotkeys/forceHookHotkeys & includes 4 extended hotkeys
    let root = make_test_root("B3Fallback");
    root.config()
        .set_value(t3k_hooks::constants::FORCE_HOOK_HOTKEYS_CONFIG_KEY, json!(["OCR", "Toggle Screen Annotator"]))
        .unwrap();
    let backend_empty = Arc::new(ConflictMockBackend::default());
    let empty_hk_mgr = t3k_hooks::HotkeyManager::new(
        Arc::clone(&backend_empty) as Arc<dyn OsHotkeyBackend>,
    );
    let fb_arr = build_hotkey_get_all_rows(&root.config(), &empty_hk_mgr);
    for ext in [
        "Toggle Screen Annotator",
        t3k_hooks::HOTKEY_QUICK_TRANSLATE_ZH_CONVERT,
        t3k_hooks::HOTKEY_DIALOG_QUICK_JUMP,
        t3k_hooks::HOTKEY_DIALOG_INLINE_SEARCH,
    ] {
        assert!(
            fb_arr.iter().any(|r| r["name"] == json!(ext)),
            "missing extended hotkey {ext} in snapshotless fallback"
        );
    }
    let ocr_fb = fb_arr.iter().find(|r| r["name"] == json!("OCR")).unwrap();
    assert_eq!(ocr_fb["forceHook"], json!(true));
    let cap_fb = fb_arr.iter().find(|r| r["name"] == json!("Screenshot")).unwrap();
    assert_eq!(cap_fb["forceHook"], json!(false));

    let rpc_resp = root.dispatch_rpc(RpcRequest {
        method: "hotkey.getAll".to_string(),
        trace_id: "b3-rpc".to_string(),
        payload: json!({}),
    });
    assert!(rpc_resp.ok);
    assert!(rpc_resp.data.unwrap().is_array());

    // 2. Live HotkeyManager branch: internal conflict fills conflictWith, external (1409) probes alternatives
    let backend = Arc::new(ConflictMockBackend::default());
    let hk_mgr = t3k_hooks::HotkeyManager::new(
        Arc::clone(&backend) as Arc<dyn OsHotkeyBackend>,
    );
    let def_internal = HotkeyDef::from_str_def("Ctrl+Alt+I").unwrap();
    let def_external = HotkeyDef::from_str_def("Ctrl+Alt+E").unwrap();
    hk_mgr.register_hotkey("Screenshot", def_internal, Arc::new(|| {}), false, false);
    hk_mgr.register_hotkey("OCR", def_internal, Arc::new(|| {}), false, false);
    hk_mgr.register_hotkey("Translate Selection", def_external, Arc::new(|| {}), false, false);

    let live_arr = build_hotkey_get_all_rows(&root.config(), &hk_mgr);

    let ocr_row = live_arr.iter().find(|r| r["name"] == json!("OCR")).unwrap();
    assert_eq!(ocr_row["conflict"], json!(true));
    assert_eq!(ocr_row["conflictType"], json!("internal"));
    assert!(ocr_row["conflictWith"].as_str().unwrap_or("").contains("Screenshot"));

    let ext_row = live_arr.iter().find(|r| r["name"] == json!("Translate Selection")).unwrap();
    assert_eq!(ext_row["conflict"], json!(true));
    assert_eq!(ext_row["conflictType"], json!("external"));
    assert_eq!(ext_row["lastOsError"], json!(1409));
    assert!(ext_row.get("suggestedAlternatives").is_some());
    assert!(!backend.probed.lock().unwrap().is_empty(), "must probe real backend for candidate alternatives");
}

#[test]
fn picasa_viewer_status_and_update_settings_flatten_and_sync_context_menu() {
    let root = make_test_root("PicasaStatusUpdate");
    let upd = root.dispatch_rpc(RpcRequest {
        method: "picasaViewer.updateSettings".to_string(),
        trace_id: "pv-1".to_string(),
        payload: json!({
            "dryRunForTest": true,
            "defaultZoomMode": "fit",
            "settings": {
                "defaultWindowMode": "windowed",
                "contextMenuOpenImage": true
            }
        }),
    });
    assert!(upd.ok, "{upd:?}");
    let ud = upd.data.unwrap();
    assert_eq!(ud["defaultZoomMode"], json!("fit"));
    assert_eq!(ud["defaultWindowMode"], json!("windowed"));
    assert_eq!(ud["contextMenuOpenImage"], json!(true));
    assert_eq!(root.config().get_value("/picasa/contextMenuOpenImage"), Some(json!(true)));
    assert_eq!(root.config().get_value("/picasa_viewer/contextMenuEnabled"), Some(json!(true)));

    // Partial RFC 7396 patch must preserve unspecified fields
    let patch2 = root.dispatch_rpc(RpcRequest {
        method: "picasaViewer.updateSettings".to_string(),
        trace_id: "pv-2".to_string(),
        payload: json!({ "dryRunForTest": true, "smoothZoom": false }),
    });
    assert!(patch2.ok);
    let st = root.dispatch_rpc(RpcRequest {
        method: "picasaViewer.getStatus".to_string(),
        trace_id: "pv-3".to_string(),
        payload: json!({ "dryRunForTest": true }),
    });
    assert!(st.ok);
    let sd = st.data.unwrap();
    assert_eq!(sd["defaultZoomMode"], json!("fit"));
    assert_eq!(sd["defaultWindowMode"], json!("windowed"));
    assert_eq!(sd["contextMenuOpenImage"], json!(true));
    assert_eq!(sd["smoothZoom"], json!(false));
    assert_eq!(sd["settings"]["defaultZoomMode"], json!("fit"));
    for key in [
        "supportedCount",
        "registeredCount",
        "effectiveDefaultCount",
        "userChoiceLockedCount",
        "unregisteredCount",
        "registeredExtensions",
    ] {
        assert!(sd.get(key).is_some(), "missing picasaViewer.getStatus stat field {key}");
    }
    assert_eq!(sd["supportedCount"], json!(t3k_system::PICASA_MANAGED_EXTENSIONS.len()));
}

#[test]
fn quicklook_get_settings_prefers_lowercase_domain_over_legacy_camel() {
    let root = make_test_root("QlCaseMerge");
    root.config()
        .set_value("/quickLook/adapters/fileDialog", json!(false))
        .unwrap();
    root.config()
        .set_value("/quicklook/adapters/fileDialog", json!(true))
        .unwrap();
    let resp = root.dispatch_rpc(RpcRequest {
        method: "quicklook.getSettings".to_string(),
        trace_id: "ql-merge-1".to_string(),
        payload: json!({}),
    });
    assert!(resp.ok);
    let d = resp.data.unwrap();
    assert_eq!(d["adapters"]["fileDialog"], json!(true));
}

#[test]
fn enumerate_system_monitors_includes_non_empty_name_device_name_and_id() {
    let mons = enumerate_system_monitors();
    for mon in &mons {
        assert!(
            !mon["name"].as_str().unwrap_or("").trim().is_empty(),
            "monitor missing non-empty 'name': {mon:?}"
        );
        assert!(
            !mon["deviceName"].as_str().unwrap_or("").trim().is_empty(),
            "monitor missing non-empty 'deviceName': {mon:?}"
        );
        assert!(
            !mon["id"].as_str().unwrap_or("").trim().is_empty(),
            "monitor missing non-empty 'id': {mon:?}"
        );
    }
}

#[test]
fn pin_group_control_boundary_ids_empty_auto_group_and_tray_uac_cancel_contracts() {
    let root = make_test_root("PinGroupBoundary");

    // 1. 非法 action（非 "status" 或非字符串）返回 INVALID_PARAMS
    for bad_act in [json!({ "action": "unknown" }), json!({ "action": 123 })] {
        let resp = root.dispatch_rpc(RpcRequest {
            method: "capture.pinGroupControl".to_string(),
            trace_id: "pg-bad-act".to_string(),
            payload: bad_act,
        });
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, "INVALID_PARAMS");
    }

    // 2. 空贴图离线执行 autoGroupUngrouped：0 移动、不创建组 0、不唤醒 OverlayHost
    let empty_auto = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-empty-auto".to_string(),
        payload: json!({ "autoGroupUngrouped": true }),
    });
    assert!(empty_auto.ok);
    let ead = empty_auto.data.unwrap();
    assert_eq!(ead["affectedCount"], json!(0));
    assert_eq!(ead["metaChanged"], json!(false));
    assert!(root.config().get_value("/capture/pinGroups/0").is_none());
    assert!(root.registry().resident_pid(ResidentRole::OverlayHost).is_none());

    // 3. 边界 ID 校验：0 / 33 / -1 对 1..=32 分组操作一律返回 INVALID_PARAMS，32 合法放行
    for bad_id in [0i64, 33, -1] {
        for key in ["arrangeGroup", "dissolveGroup", "closeGroup", "resetGroupMeta"] {
            let resp = root.dispatch_rpc(RpcRequest {
                method: "capture.pinGroupControl".to_string(),
                trace_id: format!("pg-{key}-{bad_id}"),
                payload: json!({ key: bad_id }),
            });
            assert!(!resp.ok, "{key}={bad_id} must fail INVALID_PARAMS");
            assert_eq!(resp.error.unwrap().code, "INVALID_PARAMS");
        }
        let upd_bad = root.dispatch_rpc(RpcRequest {
            method: "capture.pinGroupControl".to_string(),
            trace_id: format!("pg-upd-{bad_id}"),
            payload: json!({ "updateGroupMeta": { "id": bad_id, "name": "Bad" } }),
        });
        assert!(!upd_bad.ok);
        assert_eq!(upd_bad.error.unwrap().code, "INVALID_PARAMS");
    }

    let ok_32 = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-32".to_string(),
        payload: json!({
            "updateGroupMeta": { "id": 32, "name": "MaxGroup", "colorHex": "#0EA5E9" },
            "arrangeGroup": 32,
            "filterGroup": 32
        }),
    });
    assert!(ok_32.ok, "{ok_32:?}");
    let d32 = ok_32.data.unwrap();
    assert_eq!(d32["activeFilter"], json!(32));
    assert_eq!(d32["catalog"][31]["shortLabel"], json!("MaxGroup"));

    // filterGroup 放行 -1 / 0 / 1..=32，拒绝 -2 与 33
    for valid_flt in [-1i64, 0, 1, 32] {
        let r = root.dispatch_rpc(RpcRequest {
            method: "capture.pinGroupControl".to_string(),
            trace_id: format!("pg-flt-{valid_flt}"),
            payload: json!({ "filterGroup": valid_flt }),
        });
        assert!(r.ok, "filterGroup={valid_flt} must succeed: {r:?}");
    }
    for bad_flt in [-2i64, 33] {
        let r = root.dispatch_rpc(RpcRequest {
            method: "capture.pinGroupControl".to_string(),
            trace_id: format!("pg-flt-bad-{bad_flt}"),
            payload: json!({ "filterGroup": bad_flt }),
        });
        assert!(!r.ok);
        assert_eq!(r.error.unwrap().code, "INVALID_PARAMS");
    }

    // 4. 占满 1..=32 全部组后 createNewGroup 饱和钳位至 32（不溢出到 33）
    for gid in 1..=32 {
        let _ = root
            .config()
            .set_value(&format!("/capture/pinGroups/{gid}"), json!({ "id": gid }));
    }
    let sat = root.dispatch_rpc(RpcRequest {
        method: "capture.pinGroupControl".to_string(),
        trace_id: "pg-sat".to_string(),
        payload: json!({ "createNewGroup": true }),
    });
    assert!(sat.ok);
    assert_eq!(sat.data.unwrap()["nextAvailableGroupId"], json!(32));

    // 5. tray.action("restartElevated") 当 app.restartElevated 返回 cancelled: true 时，
    //    RPC 必须返回 ok=false (TRAY_ACTION_FAILED) 且绝不触发退出状态
    let mut ns_mock = RuntimeNamespace::from_lookup(|_| None);
    ns_mock.prefix = format!("T3kTrayRpcCancel_{}", std::process::id());
    ns_mock.allow_scm_service = false;
    let mock_dir = std::env::temp_dir().join(&ns_mock.prefix);
    let _ = std::fs::remove_dir_all(&mock_dir);
    std::fs::create_dir_all(&mock_dir).unwrap();
    let mock_root = HostCompositionRoot::bootstrap(crate::composition::HostBootConfig::for_probe(
        ns_mock,
        mock_dir.clone(),
    ))
    .expect("bootstrap mock root");
    let br = mock_root.bridge();
    // 使用 TrayModule 直接绑定的 dispatch_rpc 路径验证 UAC 取消不会伪报成功
    let cancel_bridge = std::sync::Arc::new(t3k_ipc::MessageBridge::new());
    cancel_bridge
        .register_fn("mock", "app.restartElevated", |_| {
            Ok(json!({ "ok": false, "success": false, "cancelled": true, "error": "user_cancelled_uac" }))
        })
        .unwrap();
    let coord_cancel = crate::runtime_wiring::P1RuntimeCoordinator::bootstrap(
        RuntimeNamespace::from_lookup(|_| None),
        mock_dir.clone(),
        mock_dir.clone(),
        std::sync::Arc::new(t3k_config::ConfigStore::new()),
        std::sync::Arc::new(t3k_system::EventBus::new()),
        std::sync::Arc::new(t3k_system::RuntimeCapabilitiesHub::new_from_host()),
        std::sync::Arc::new(t3k_system::ResourceProfileSnapshot::probe_base_for_data_dir(&mock_dir)),
        std::sync::Arc::clone(&cancel_bridge),
        std::sync::Arc::new(t3k_system::AtomicInputStats::new()),
        std::sync::Arc::new(t3k_hooks::HotkeyManager::new(
            std::sync::Arc::new(crate::runtime_wiring::SwitchableOsHotkeyBackend::with_deferred())
                as std::sync::Arc<dyn t3k_hooks::OsHotkeyBackend>,
        )),
        std::sync::Arc::new(crate::runtime_wiring::SwitchableOsHotkeyBackend::with_deferred()),
        std::sync::Arc::new(t3k_actions::BuiltinCommandBus::new()),
        std::sync::Arc::new(crate::managed_registry::ManagedChildRegistry::new(
            RuntimeNamespace::from_lookup(|_| None),
            mock_dir.clone(),
            mock_dir.clone(),
        )),
        false,
    )
    .unwrap();
    let tray_mod = t3k_tray::TrayModule::with_controller(std::sync::Arc::clone(coord_cancel.tray()));
    let c_act = std::sync::Arc::clone(&coord_cancel);
    tray_mod.set_action_handler(std::sync::Arc::new(move |act, p| {
        crate::clipboard_ui_bridge::execute_tray_or_panel_action(&c_act, act, p)
    }));
    let mut tray_router = t3k_extension_sdk::RpcRouter::new();
    use t3k_extension_sdk::FeatureModule;
    tray_mod.register_rpc(&mut tray_router).unwrap();
    let cancel_rpc = tray_router.dispatch(&RpcRequest {
        method: "tray.action".to_string(),
        trace_id: "ta-uac-cancel".to_string(),
        payload: json!({ "action": "restartElevated" }),
    });
    assert!(!cancel_rpc.ok, "UAC cancel must return non-success RPC response");
    assert_eq!(cancel_rpc.error.unwrap().code, "TRAY_ACTION_FAILED");
    assert!(!mock_root.shutdown().is_manual_quit_requested());
    drop(br);
    let _ = std::fs::remove_dir_all(&mock_dir);
}
