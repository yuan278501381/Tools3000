//! 工作流热键动态绑定与 8 触发角悬停/点击拦截子模块 (`runtime_inbound/hot_corner.rs`)。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Mutex, OnceLock, RwLock};

use t3k_hooks::constants::{
    HOTKEY_CONVERT_CHINESE_SCRIPT, HOTKEY_QUICK_TRANSLATE_ZH_CONVERT,
    named_hotkey_zh_convert_peer,
};

use super::*;

#[derive(Debug, Clone, Default)]
struct HotCornerHoverExtra {
    last_hover_trigger_ms: Option<u64>,
    active_is_shared_boundary: bool,
    anchor_pt: Option<TrackPoint>,
    last_pt: Option<TrackPoint>,
    dwell_progress: f32,
    pending_shared_zone: HotZone,
    pending_shared_monitor_id: String,
    pending_shared_since_ms: u64,
    pending_shared_anchor: Option<TrackPoint>,
}

/// 供 `WH_MOUSE_LL` 热路径零互斥锁、零整树克隆读取的触发角只读快照（P1-3）。
#[derive(Debug, Clone, Default)]
struct HotCornerHookSnapshot {
    state: t3k_gesture::HotCornerState,
    monitors: Vec<MonitorRectInfo>,
}

static HOT_CORNER_HOVER_EXTRAS: OnceLock<Mutex<HashMap<usize, HotCornerHoverExtra>>> =
    OnceLock::new();
static HOT_CORNER_HOOK_SNAPSHOTS: OnceLock<RwLock<HashMap<usize, Arc<HotCornerHookSnapshot>>>> =
    OnceLock::new();
static VOLUME_FEEDBACK_SYNC_GUARD: AtomicBool = AtomicBool::new(false);

fn hover_extras_map() -> &'static Mutex<HashMap<usize, HotCornerHoverExtra>> {
    HOT_CORNER_HOVER_EXTRAS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hook_snapshots_map() -> &'static RwLock<HashMap<usize, Arc<HotCornerHookSnapshot>>> {
    HOT_CORNER_HOOK_SNAPSHOTS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn publish_hot_corner_hook_snapshot(
    coord: &P1RuntimeCoordinator,
    state: t3k_gesture::HotCornerState,
    monitors: Vec<MonitorRectInfo>,
) {
    let key = hover_extra_key(coord);
    if let Ok(mut map) = hook_snapshots_map().write() {
        map.insert(key, Arc::new(HotCornerHookSnapshot { state, monitors }));
    }
}

fn try_read_hot_corner_hook_snapshot(
    coord: &P1RuntimeCoordinator,
) -> Option<Arc<HotCornerHookSnapshot>> {
    let key = hover_extra_key(coord);
    hook_snapshots_map()
        .try_read()
        .ok()
        .and_then(|map| map.get(&key).cloned())
}

#[inline]
fn hover_extra_key(coord: &P1RuntimeCoordinator) -> usize {
    coord as *const P1RuntimeCoordinator as usize
}

pub(crate) fn cleanup_hot_corner_hover_extra(coord: &P1RuntimeCoordinator) {
    let key = hover_extra_key(coord);
    if let Ok(mut map) = hover_extras_map().lock() {
        map.remove(&key);
    }
    if let Ok(mut map) = hook_snapshots_map().write() {
        map.remove(&key);
    }
}

fn any_mouse_button_currently_down() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetAsyncKeyState(vKey: i32) -> i16;
        }
        unsafe {
            (GetAsyncKeyState(0x01) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(0x02) as u16 & 0x8000) != 0
                || (GetAsyncKeyState(0x04) as u16 & 0x8000) != 0
        }
    }
    #[cfg(not(windows))]
    {
        false
    }
}

const MAX_HOT_CORNER_QUEUE_LEN: usize = 8;

struct HotCornerJob {
    coord: Arc<P1RuntimeCoordinator>,
    cfg: HotCornerConfig,
}

struct HotCornerDispatchQueue {
    queue: Mutex<VecDeque<HotCornerJob>>,
    worker_active: AtomicBool,
}

impl HotCornerDispatchQueue {
    fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::with_capacity(MAX_HOT_CORNER_QUEUE_LEN)),
            worker_active: AtomicBool::new(false),
        }
    }

    fn try_enqueue(&self, coord: Arc<P1RuntimeCoordinator>, cfg: HotCornerConfig) -> bool {
        {
            let Ok(mut q) = self.queue.try_lock() else {
                return false;
            };
            if q.len() >= MAX_HOT_CORNER_QUEUE_LEN {
                return false;
            }
            q.push_back(HotCornerJob { coord, cfg });
        }
        self.ensure_worker_spawned();
        true
    }

    fn ensure_worker_spawned(&self) {
        if self
            .worker_active
            .compare_exchange(false, true, AtomicOrdering::AcqRel, AtomicOrdering::Acquire)
            .is_err()
        {
            return;
        }
        let spawned = thread::Builder::new()
            .name("t3k-hot-corner".to_string())
            .spawn(move || {
                let dispatcher = hot_corner_dispatch_queue();
                loop {
                    let next_job = {
                        let mut q = dispatcher.queue.lock().unwrap_or_else(|p| p.into_inner());
                        let job = q.pop_front();
                        if job.is_none() {
                            dispatcher.worker_active.store(false, AtomicOrdering::Release);
                        }
                        job
                    };
                    let Some(job) = next_job else {
                        let has_more = dispatcher
                            .queue
                            .try_lock()
                            .is_ok_and(|q| !q.is_empty());
                        if has_more
                            && dispatcher
                                .worker_active
                                .compare_exchange(
                                    false,
                                    true,
                                    AtomicOrdering::AcqRel,
                                    AtomicOrdering::Acquire,
                                )
                                .is_ok()
                        {
                            continue;
                        }
                        break;
                    };
                    if !job.coord.is_shutting_down() {
                        emit_hot_zone_pulse(&job.coord);
                        dispatch_hot_corner_action(&job.coord, job.cfg);
                    }
                }
            });
        if spawned.is_err() {
            self.worker_active.store(false, AtomicOrdering::Release);
        }
    }
}

fn hot_corner_dispatch_queue() -> &'static HotCornerDispatchQueue {
    static DISPATCHER: OnceLock<HotCornerDispatchQueue> = OnceLock::new();
    DISPATCHER.get_or_init(HotCornerDispatchQueue::new)
}

/// 从 `ConfigStore` 动态同步用户工作流热键 (`"Workflow: <id>"`) 到 `HotkeyManager`，
/// 并自动注销已删除或已禁用的工作流旧热键（`P0-03`），同时互认 `"Convert Chinese Script"` <-> `"QuickTranslateZhConvert"`（`P0-04`）。
pub(crate) fn sync_workflow_hotkeys_from_config(coord: &Arc<P1RuntimeCoordinator>) {
    let mut defined_wfs: HashMap<String, (bool, Option<String>)> = HashMap::new();
    let mut has_authoritative_wf_list = false;

    for list_ptr in ["/workflows/items", "/actions/workflows"] {
        if let Some(Value::Array(wfs)) = coord.config_store().get_value(list_ptr) {
            has_authoritative_wf_list = true;
            for wf in wfs {
                let Some(id) = wf.get("id").and_then(Value::as_str).map(str::trim) else {
                    continue;
                };
                if id.is_empty() {
                    continue;
                }
                let enabled = wf.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                let hk = wf
                    .get("hotkey")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                defined_wfs.entry(id.to_string()).or_insert((enabled, hk));
            }
        }
    }

    let mut hotkey_map_overrides: HashMap<String, String> = HashMap::new();
    if let Some(Value::Object(hk_map)) = coord.config_store().get_value("/hotkeys") {
        for (k, v) in hk_map {
            let shortcut = v.as_str().unwrap_or("").trim().to_string();
            let id_opt = k
                .strip_prefix("workflow_")
                .or_else(|| k.strip_prefix("Workflow: "))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            if let Some(id) = id_opt {
                hotkey_map_overrides.insert(id, shortcut);
            }
        }
    }

    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut wanted_names: BTreeSet<String> = BTreeSet::new();

    for (wf_id, (enabled, wf_hk)) in &defined_wfs {
        if !*enabled {
            continue;
        }
        let shortcut = wf_hk
            .clone()
            .or_else(|| hotkey_map_overrides.get(wf_id).cloned())
            .unwrap_or_default();
        let hk_name = format!("Workflow: {wf_id}");
        wanted_names.insert(hk_name);
        wanted.push((wf_id.clone(), shortcut));
    }

    if !has_authoritative_wf_list {
        for (wf_id, shortcut) in hotkey_map_overrides {
            if !defined_wfs.contains_key(&wf_id) {
                let hk_name = format!("Workflow: {wf_id}");
                wanted_names.insert(hk_name);
                wanted.push((wf_id, shortcut));
            }
        }
    }

    let hk_mgr = coord.hotkeys();

    // P0-03: 注销已删除或已禁用的工作流旧热键
    for existing in hk_mgr.snapshot_all() {
        let is_wf = existing.name.starts_with("Workflow: ")
            || existing.name.starts_with(HOTKEY_PREFIX_WORKFLOW);
        if is_wf && !wanted_names.contains(&existing.name) {
            hk_mgr.unregister_hotkey(&existing.name);
        }
    }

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

    // P0-04: 互认 "/hotkeys/Convert Chinese Script" <-> "/hotkeys/QuickTranslateZhConvert"
    let canonical_sc = coord
        .config_store()
        .get_value(&format!("/hotkeys/{HOTKEY_CONVERT_CHINESE_SCRIPT}"))
        .and_then(|v| v.as_str().map(str::trim).map(ToOwned::to_owned));
    let alias_sc = coord
        .config_store()
        .get_value(&format!("/hotkeys/{HOTKEY_QUICK_TRANSLATE_ZH_CONVERT}"))
        .and_then(|v| v.as_str().map(str::trim).map(ToOwned::to_owned));
    let effective_zh_sc = canonical_sc
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| alias_sc.as_deref().filter(|s| !s.is_empty()))
        .unwrap_or("");
    let zh_def = if effective_zh_sc.is_empty() {
        HotkeyDef::default()
    } else {
        HotkeyDef::from_str_def(effective_zh_sc).unwrap_or_default()
    };
    if let Some(prev) = hk_mgr.snapshot_entry(HOTKEY_QUICK_TRANSLATE_ZH_CONVERT) {
        if prev.def != zh_def {
            let _ = hk_mgr.rebind_hotkey(HOTKEY_QUICK_TRANSLATE_ZH_CONVERT, zh_def, false);
        }
    } else if let Some(peer) = named_hotkey_zh_convert_peer(HOTKEY_CONVERT_CHINESE_SCRIPT) {
        let c_cb = Arc::clone(coord);
        let cb: HookHotkeyCallback = Arc::new(move || {
            dispatch_named_hotkey_action(&c_cb, HOTKEY_CONVERT_CHINESE_SCRIPT);
        });
        let _ = hk_mgr.register_hotkey(peer, zh_def, cb, false, false);
    }

    flush_global_logger();
}

/// 将 `ConfigStore` 的 `/gesture`、`/plugins/gesture/enabled`、`/general/volumeFeedbackSound` 与 `/gesture/hotCorners` 全量同步至共享手势与触发角状态。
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
    let vol_sound = coord
        .config_store()
        .get_value("/general/volumeFeedbackSound")
        .or_else(|| coord.config_store().get_value("/gesture/volumeFeedbackSound"))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    coord
        .actions_bus()
        .set_volume_feedback_sound_enabled(vol_sound);
    if let Some(obj) = gesture_patch.as_object_mut() {
        obj.entry("volumeFeedbackSound".to_string())
            .or_insert_with(|| json!(vol_sound));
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
    let hc_state = coord.gesture_shared().hot_corner_snapshot();
    let mons = if hc_state.enabled {
        coord.cached_monitors_snapshot(collect_monitor_rects)
    } else {
        Vec::new()
    };
    publish_hot_corner_hook_snapshot(coord, hc_state, mons);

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
        let keys_str = keys.trim();
        if !keys_str.is_empty() {
            // 若命中具名热键直接分发，否则作为组合键发送（当前已在 t3k-hot-corner 后台线程中）
            if coord.hotkeys().snapshot_entry(keys_str).is_some() {
                dispatch_named_hotkey_action(coord, keys_str);
                return;
            }
            if let Some((mods, vk)) = t3k_remapper::parse_combo_string(keys_str) {
                // P1-3: 统一经手势按键管线发送，保证前台焦点同步与 Alt 菜单栏中立化
                #[cfg(windows)]
                {
                    let fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
                    let target = (!fg.0.is_null()).then_some(fg);
                    crate::gesture_runtime::win32_probe::send_gesture_keystroke_to_window(
                        mods,
                        vk as u16,
                        target,
                        t3k_gesture::CloseTabFallbackPolicy::Passthrough,
                    );
                }
                #[cfg(not(windows))]
                {
                    input_exec::send_combo(
                        mods,
                        0,
                        vk,
                        t3k_hooks::constants::TAG_REMAPPER_OUTPUT,
                    );
                }
            }
        }
        return;
    }
    if let Some(prog) = raw.strip_prefix("run:") {
        let prog_str = prog.trim().to_string();
        if !prog_str.is_empty() {
            let mut spec = input_exec::parse_program_launch_spec_value(&prog_str);
            if !cfg.command_param.trim().is_empty() && spec.args.trim().is_empty() {
                spec.args = cfg.command_param.clone();
            }
            input_exec::launch_program_spec(&spec);
        }
        return;
    }
    if let Some(shell_cmd) = raw.strip_prefix("shell:") {
        let cmd_str = shell_cmd.trim();
        if !cmd_str.is_empty() {
            let _ = super::lua_bridge::run_shell_command_impl(cmd_str, false);
        }
        return;
    }
    if let Some(lua_code) = raw.strip_prefix("lua:") {
        let code = lua_code.trim();
        if !code.is_empty() {
            let _ = coord.bridge().dispatch_sync(RpcRequest {
                method: "lua.execute".to_string(),
                trace_id: "hotcorner-lua".to_string(),
                payload: json!({ "script": code }),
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
    if let Ok(idx) = norm.parse::<i32>()
        && let Some(g_cmd) = t3k_gesture::BuiltinCommand::from_cpp_index(idx)
    {
        if g_cmd.to_actions_bus_code().is_none() {
            let c_hk = Arc::clone(coord);
            input_exec::execute_gesture_action(
                t3k_gesture::GestureAction {
                    action_type: t3k_gesture::ActionType::BuiltinCommand,
                    builtin_cmd: g_cmd,
                    builtin_param: cfg.command_param.clone(),
                    ..Default::default()
                },
                coord.actions_bus(),
                coord.bridge(),
                move |hk| dispatch_named_hotkey_action(&c_hk, hk),
            );
            return;
        }
        if let Some(code) = g_cmd.to_actions_bus_code()
            && let Err(err) = input_exec::execute_builtin_command_code(
                code,
                &cfg.command_param,
                coord.actions_bus(),
                coord.bridge(),
            )
        {
            t3k_logging::t3k_warn!("热角内建命令执行失败 [{code}]: {err}");
        }
        return;
    }
    if let Err(err) = input_exec::execute_builtin_command_code(
        norm,
        &cfg.command_param,
        coord.actions_bus(),
        coord.bridge(),
    ) {
        t3k_logging::t3k_warn!("热角内建命令执行失败 [{norm}]: {err}");
    }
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

    // P0-28/P0-29: 挂载触发角显示器拓扑探针与 Lua 5.4 执行处理器
    coord
        .gesture_shared()
        .set_hotcorner_monitors_provider(Arc::new(collect_monitor_rects));
    coord.set_lua_execute_handler(super::lua_bridge::create_lua_execute_handler(coord));

    // P0-28: /gesture/volumeFeedbackSound <-> /general/volumeFeedbackSound 双向联动
    let cfg_vol = Arc::clone(coord.config_store());
    let bus_vol = Arc::clone(coord.actions_bus());
    let g_vol = Arc::clone(coord.gesture_shared());
    let _ = coord.config_store().on_change(move |key| {
        if VOLUME_FEEDBACK_SYNC_GUARD.load(Ordering::Acquire) {
            return;
        }
        let target_sync_ptr = if key == "/general/volumeFeedbackSound" {
            Some("/gesture/volumeFeedbackSound")
        } else if key == "/gesture/volumeFeedbackSound" {
            Some("/general/volumeFeedbackSound")
        } else {
            None
        };
        if let Some(other_ptr) = target_sync_ptr
            && let Some(en) = cfg_vol.get_value(key).and_then(|v| v.as_bool())
        {
            VOLUME_FEEDBACK_SYNC_GUARD.store(true, Ordering::Release);
            let _ = cfg_vol.set_value(other_ptr, json!(en));
            bus_vol.set_volume_feedback_sound_enabled(en);
            let mut patch = serde_json::Map::new();
            patch.insert("volumeFeedbackSound".to_string(), json!(en));
            g_vol.load_from_config_json(&Value::Object(patch));
            VOLUME_FEEDBACK_SYNC_GUARD.store(false, Ordering::Release);
        }
    });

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

            // P1-3: 先 1ns 检查触发角总开关与纯整数几何热区命中，未启用或点击屏幕中心 0 FindWindowExW 立即放行！
            if ev.msg == WM_MOUSEWHEEL && any_mouse_button_currently_down() {
                return false;
            }
            if c_hz.arbitrator().is_silenced(input_context_bits::FULLSCREEN) {
                return false;
            }
            let Some(snap) = try_read_hot_corner_hook_snapshot(&c_hz) else {
                return false;
            };
            if !snap.state.enabled || snap.monitors.is_empty() {
                return false;
            }

            let live_pt = TrackPoint::new(ev.x, ev.y);
            let Some(mon) = t3k_gesture::find_monitor_for_point(&snap.monitors, live_pt) else {
                return false;
            };
            let params = HotZoneGeometryParams::default();
            let cached_active = c_hz
                .try_read_active_hot_zone_fast()
                .filter(|(_, mid)| mid == &mon.id)
                .map(|(z, _)| z)
                .unwrap_or(HotZone::None);
            let live_zone =
                t3k_gesture::detect_hot_zone_in_monitor(live_pt, mon, cached_active, &params);
            if live_zone == HotZone::None {
                return false;
            }
            // 多屏拼接共享边界防误触：若处于两屏贴合内边/内角且不在已确认共享边上，直接放行
            if t3k_gesture::is_shared_monitor_boundary(live_pt, live_zone, mon, &snap.monitors)
                && cached_active != live_zone
            {
                return false;
            }
            if c_hz.has_active_gesture_input()
                || crate::gesture_runtime::win32_probe::is_global_modal_overlay_visible()
            {
                return false;
            }

            let prof = t3k_gesture::resolve_effective_hot_zone_profile(
                &snap.state.shared,
                &snap.state.monitors,
                &mon.id,
            );
            if let Some(cfg) = prof.and_then(|p| p.get(live_zone, trig))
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
                let _ = hot_corner_dispatch_queue().try_enqueue(Arc::clone(&c_hz), cfg.clone());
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
        publish_hot_corner_hook_snapshot(coord, state, Vec::new());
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
    publish_hot_corner_hook_snapshot(coord, state.clone(), monitors.clone());
    let fullscreen = coord
        .arbitrator()
        .is_silenced(input_context_bits::FULLSCREEN);
    let params = HotZoneGeometryParams::default();
    let now = monotonic_epoch_ms();

    let extra_key = hover_extra_key(coord);
    let pointer_buttons_down = any_mouse_button_currently_down();
    // P0-1 根治：严禁误用 is_paused_atomic()（暂停手势时触发角必须照常工作，仅在手势追踪中或模态浮层可见时屏蔽！）
    let gesture_blocking = coord.has_active_gesture_input()
        || crate::gesture_runtime::win32_probe::is_global_modal_overlay_visible();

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

        // P1: 恢复全部 4 个防抖与 350ms 跨屏共享边确认状态字段
        if let Ok(extras) = hover_extras_map().lock()
            && let Some(ex) = extras.get(&extra_key)
        {
            eval_state.last_hover_trigger_ms = ex.last_hover_trigger_ms;
            eval_state.active_is_shared_boundary = ex.active_is_shared_boundary;
            eval_state.anchor_pt = ex.anchor_pt;
            eval_state.last_pt = ex.last_pt;
            eval_state.dwell_progress = ex.dwell_progress;
            eval_state.pending_shared_zone = ex.pending_shared_zone;
            eval_state.pending_shared_monitor_id = ex.pending_shared_monitor_id.clone();
            eval_state.pending_shared_since_ms = ex.pending_shared_since_ms;
            eval_state.pending_shared_anchor = ex.pending_shared_anchor;
        }

        let outcome = eval_state.on_pointer_tick_with_input(
            t3k_gesture::HotCornerTickInput {
                pt: TrackPoint::new(x, y),
                now_ms: now,
                fullscreen_active: fullscreen,
                pointer_buttons_down,
                overlay_or_gesture_blocking: gesture_blocking,
            },
            &monitors,
            &params,
        );
        let triggered = outcome.triggered;
        tracker.active_zone = eval_state.active_zone;
        tracker.active_monitor_id = eval_state.active_monitor_id.clone();
        tracker.entered_at_ms = eval_state.entered_at_ms;
        tracker.hover_fired_for_entry = eval_state.hover_fired_for_entry;

        if let Ok(mut extras) = hover_extras_map().lock() {
            extras.insert(
                extra_key,
                HotCornerHoverExtra {
                    last_hover_trigger_ms: eval_state.last_hover_trigger_ms,
                    active_is_shared_boundary: eval_state.active_is_shared_boundary,
                    anchor_pt: eval_state.anchor_pt,
                    last_pt: eval_state.last_pt,
                    dwell_progress: eval_state.dwell_progress,
                    pending_shared_zone: eval_state.pending_shared_zone,
                    pending_shared_monitor_id: eval_state.pending_shared_monitor_id.clone(),
                    pending_shared_since_ms: eval_state.pending_shared_since_ms,
                    pending_shared_anchor: eval_state.pending_shared_anchor,
                },
            );
        }

        let prev = tracker.last_notified_zone;
        let prev_mon = tracker.last_notified_monitor_id.clone();
        let next = if state.show_zone_indicator && outcome.should_show_indicator {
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
        let _ = hot_corner_dispatch_queue().try_enqueue(Arc::clone(coord), triggered_cfg);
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
        assert_eq!(p_custom.init_wire.enable_audio, 0);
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

    #[test]
    fn hot_corner_dispatch_queue_enforces_bounded_capacity_and_cas_guard() {
        let dir = std::env::temp_dir().join(format!("t3k_hc_q_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kHcQ_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let q = HotCornerDispatchQueue::new();
        // 预先置位 worker_active 模拟当前有工作线程在运行：仅能入队 MAX_HOT_CORNER_QUEUE_LEN 条，超出必须被有界丢弃
        q.worker_active.store(true, AtomicOrdering::Release);
        for idx in 0..(MAX_HOT_CORNER_QUEUE_LEN + 5) {
            let ok = q.try_enqueue(
                Arc::clone(&coord),
                HotCornerConfig {
                    action: "none".to_string(),
                    ..Default::default()
                },
            );
            assert_eq!(ok, idx < MAX_HOT_CORNER_QUEUE_LEN);
        }
        assert_eq!(q.queue.lock().unwrap().len(), MAX_HOT_CORNER_QUEUE_LEN);

        // P0-1 & P1-3 防回退：手势暂停绝不阻断触发角快照读取，且按实时坐标可立即命中最左边缘
        coord.gesture_shared().set_paused(true);
        assert!(coord.gesture_shared().is_paused_atomic());
        assert!(
            !coord.has_active_gesture_input(),
            "暂停态下不应判定为活跃手势追踪阻断"
        );
        let hc_state = t3k_gesture::HotCornerState {
            enabled: true,
            ..Default::default()
        };
        let mon = MonitorRectInfo {
            id: "mon0".to_string(),
            device_name: "DISPLAY1".to_string(),
            display_name: "Primary".to_string(),
            index: 0,
            is_primary: true,
            rc_monitor: ScreenRect::new(0, 0, 1920, 1080),
            dpi_scale: 1.0,
        };
        publish_hot_corner_hook_snapshot(&coord, hc_state, vec![mon]);
        let snap = try_read_hot_corner_hook_snapshot(&coord).expect("snapshot available");
        let hit_mon = t3k_gesture::find_monitor_for_point(&snap.monitors, TrackPoint::new(0, 540))
            .expect("live point hits monitor");
        let zone = t3k_gesture::detect_hot_zone_in_monitor(
            TrackPoint::new(0, 540),
            hit_mon,
            HotZone::None,
            &HotZoneGeometryParams::default(),
        );
        assert_eq!(zone, HotZone::LeftEdge);
        cleanup_hot_corner_hover_extra(&coord);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
