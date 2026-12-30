//! 手势动作全链路策略分发 (`action_dispatch.rs`) 与配置持久化双保险接线。
//!
//! 解决 Round 2B P0 手势完全不生效核心断链：
//! 1. 所有 `t3k_gesture::BuiltinCommand` 经单一事实源 `to_actions_bus_code()` 精确映射到
//!    `t3k_actions::BuiltinCommandBus` 全部 64 项命令，彻底消除 `navigate_back` / `reopen_closed_tab` /
//!    `maximize_restore_window` / `toggle_always_on_top` / `ocr_capture` 命名失配静默蒸发；
//! 2. 完整填充 `CommandExecutionContext`（`target_window_hwnd` / `target_class_name` / `target_process_exe` /
//!    `spatial_bounds` / `spatial_dpi_scale` / `cursor_pos` / `param`），解锁 SmartScroll 3 层滚顶滚底、
//!    手势包围盒瞬时截图/OCR 与精确窗口管理；
//! 3. 兼容老配置残留的 4 项扩展变体（`NavigateBack -> Alt+Left`、`NavigateForward -> Alt+Right`、
//!    `OpenTaskManager -> Ctrl+Shift+Esc`、`OpenClipboardHistory -> Toggle Clipboard`）；
//! 4. 为 `GestureSharedState` 挂载防重入 `ConfigStore` 回写钩子，设置页修改实时落盘不丢配置。

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;
use t3k_actions::{
    BuiltinCommand as ActionsBuiltinCommand, BuiltinCommandBus, CommandExecutionContext,
    ScreenRectPx,
};
use t3k_config::ConfigStore;
use t3k_gesture::constants::{MOUSE_MOD_ALT, MOUSE_MOD_CTRL, MOUSE_MOD_SHIFT};
use t3k_gesture::module::GestureSharedState;
use t3k_gesture::{
    ActionType, BuiltinCommand, CloseTabFallbackPolicy, GestureAction, GestureRuntimeEnvFlags,
    GestureSpatialContext, GestureTargetMode, TrackPoint,
};
use t3k_hooks::{InjectedMousePolicy, MouseHookEngine};
use t3k_ipc::MessageBridge;
use t3k_logging::t3k_warn;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use super::engine::resolve_effective_action_target_hwnd;
use super::win32_probe::{
    activate_target_window, close_window_gracefully, get_cursor_pos_win32,
    get_process_name_from_window, get_window_class_name, is_current_process_elevated,
    send_gesture_keystroke_to_window,
};
use super::HotkeyDispatchCallback;
use crate::input_exec;

/// 防止 `GestureSharedState::persist_now()` 写回 `ConfigStore("/gesture")` 时触发 `on_change` 循环回灌。
static SUPPRESS_GESTURE_CONFIG_ECHO: AtomicBool = AtomicBool::new(false);

/// 检查当前是否正处于手势共享状态主动写回 `ConfigStore` 的回声抑制窗口内。
#[inline]
pub(crate) fn is_gesture_config_echo_suppressed() -> bool {
    SUPPRESS_GESTURE_CONFIG_ECHO.load(Ordering::Acquire)
}

/// 同步手势注入鼠标策略到 `MouseHookEngine` 并刷新宿主环境只读标记（远控/VM、当前提权态、提权配置态）。
pub(crate) fn sync_gesture_hook_policy_and_env_flags(
    shared: &GestureSharedState,
    config_store: &ConfigStore,
    mouse_hook: &MouseHookEngine,
) {
    let snap = shared.settings_snapshot();
    let policy = InjectedMousePolicy::parse(&snap.injected_mouse_policy);
    mouse_hook.set_injected_mouse_policy(policy);
    let run_as_admin = config_store
        .get_value("/general/runAsAdmin")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    shared.set_runtime_env_flags(GestureRuntimeEnvFlags {
        detected_virtual_or_remote_env: mouse_hook.is_virtual_or_remote_environment(),
        elevated: is_current_process_elevated(),
        run_as_admin,
    });
}

/// 为 `GestureSharedState` 绑定防重入 `ConfigStore` `/gesture` 持久化回调，并立即同步钩子注入策略与环境标记。
pub(crate) fn attach_gesture_config_persistence(
    shared: &Arc<GestureSharedState>,
    config_store: &Arc<ConfigStore>,
    mouse_hook: &Arc<MouseHookEngine>,
) {
    sync_gesture_hook_policy_and_env_flags(shared, config_store, mouse_hook);

    let cfg_w = Arc::downgrade(config_store);
    let mh_w = Arc::downgrade(mouse_hook);
    let shared_w = Arc::downgrade(shared);
    shared.set_persist_hook(Arc::new(move |full_gesture_json| {
        if let (Some(sh), Some(cfg), Some(mh)) = (shared_w.upgrade(), cfg_w.upgrade(), mh_w.upgrade())
        {
            sync_gesture_hook_policy_and_env_flags(&sh, &cfg, &mh);
        }
        let Some(cfg) = cfg_w.upgrade() else {
            return;
        };
        if SUPPRESS_GESTURE_CONFIG_ECHO
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let _ = cfg.set_value("/gesture", full_gesture_json.clone());
        SUPPRESS_GESTURE_CONFIG_ECHO.store(false, Ordering::Release);
    }));
}

fn fallback_hotkey_name_for_builtin(cmd: BuiltinCommand) -> Option<&'static str> {
    match cmd {
        BuiltinCommand::TakeScreenshot | BuiltinCommand::TakeScreenshotFromGestureBounds => {
            Some("Screenshot")
        }
        BuiltinCommand::StartRecording => Some("Record"),
        BuiltinCommand::OcrCapture
        | BuiltinCommand::CaptureRegionOcrSilentCopy
        | BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds => Some("OCR"),
        BuiltinCommand::CaptureRegionTranslate => Some("Translate Screen"),
        BuiltinCommand::ToggleSearch => Some("Toggle Search"),
        BuiltinCommand::QuickTranslate | BuiltinCommand::TranslateInPlaceReplace => {
            Some("Translate Selection")
        }
        BuiltinCommand::OpenClipboardHistory => Some("Toggle Clipboard"),
        BuiltinCommand::PasteAsPin => Some("Pin From Clipboard"),
        BuiltinCommand::PauseGestures => Some("Pause Gestures"),
        BuiltinCommand::OpenSuperPanel => Some("Super Panel"),
        BuiltinCommand::OpenTodo => Some("Open To Do"),
        BuiltinCommand::ToggleScreenAnnotator => Some("Toggle Screen Annotator"),
        _ => None,
    }
}

fn parse_program_run_mode(raw: &str) -> t3k_remapper::ProgramRunMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "activate_or_run" => t3k_remapper::ProgramRunMode::ActivateOrRun,
        "toggle_or_run" | "toggle_min_restore" => t3k_remapper::ProgramRunMode::ToggleOrRun,
        _ => t3k_remapper::ProgramRunMode::AlwaysNew,
    }
}

fn build_bus_execution_context(
    target: Option<HWND>,
    target_mode: GestureTargetMode,
    spatial: Option<GestureSpatialContext>,
    param: &str,
) -> CommandExecutionContext {
    let (hwnd_raw, class_name, process_exe) = if let Some(h) = target {
        (
            h.0 as usize,
            get_window_class_name(h),
            get_process_name_from_window(h),
        )
    } else {
        (0, String::new(), String::new())
    };
    let (spatial_bounds, spatial_dpi_scale) = if let Some(sp) = spatial
        && sp.screen_bounds.is_valid()
    {
        (
            Some(ScreenRectPx {
                left: sp.screen_bounds.left,
                top: sp.screen_bounds.top,
                right: sp.screen_bounds.right,
                bottom: sp.screen_bounds.bottom,
            }),
            sp.dpi_scale.clamp(1.0, 4.0),
        )
    } else {
        (None, 1.0)
    };
    CommandExecutionContext {
        target_window_hwnd: hwnd_raw,
        target_class_name: class_name,
        target_process_exe: process_exe,
        prefer_foreground_window: target_mode == GestureTargetMode::Foreground,
        cursor_pos: Some(get_cursor_pos_win32()),
        spatial_bounds,
        spatial_dpi_scale,
        param: param.to_string(),
    }
}

/// 在专用 `t3k-gesture-action` 工作线程中执行单条已识别手势动作。
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_gesture_action_job(
    action: GestureAction,
    start_hwnd: usize,
    prev_foreground_hwnd: usize,
    start_pt: TrackPoint,
    end_pt: TrackPoint,
    is_edge_triggered: bool,
    target_mode: GestureTargetMode,
    close_tab_policy: CloseTabFallbackPolicy,
    spatial: Option<GestureSpatialContext>,
    actions_bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
    hotkey_dispatch: &HotkeyDispatchCallback,
) {
    let target = resolve_effective_action_target_hwnd(
        target_mode,
        is_edge_triggered,
        start_hwnd,
        prev_foreground_hwnd,
        start_pt,
        end_pt,
    );

    match action.action_type {
        ActionType::None => {}
        ActionType::SendKeys => {
            send_gesture_keystroke_to_window(
                action.key_stroke.modifiers,
                action.key_stroke.virtual_key,
                target,
                close_tab_policy,
            );
        }
        ActionType::SendText => {
            if let Some(h) = target {
                let _ = activate_target_window(h, true);
            }
            input_exec::send_unicode_text(
                &action.text,
                t3k_hooks::constants::TAG_INTERNAL_KB,
                action.send_text_shift_enter,
            );
        }
        ActionType::BuiltinCommand => {
            dispatch_builtin_command(
                action.builtin_cmd,
                &action.builtin_param,
                target,
                target_mode,
                close_tab_policy,
                spatial,
                actions_bus,
                bridge,
                hotkey_dispatch,
            );
        }
        ActionType::RunProgram => {
            input_exec::launch_program_spec(&t3k_remapper::ProgramLaunchSpec {
                path: action.program_path,
                args: action.program_args,
                run_mode: parse_program_run_mode(&action.run_mode),
                ..Default::default()
            });
        }
        ActionType::ShellCommand => {
            let cmd_text = action.shell_command.trim();
            if cmd_text.is_empty() {
                return;
            }
            let (exe, flag) = if action.shell_type.eq_ignore_ascii_case("cmd") {
                ("cmd.exe", "/C")
            } else {
                ("powershell.exe", "-NoProfile")
            };
            let mut cmd = Command::new(exe);
            cmd.creation_flags(CREATE_NO_WINDOW.0);
            if exe == "powershell.exe" {
                cmd.args(["-NoProfile", "-Command", cmd_text]);
            } else {
                cmd.args([flag, cmd_text]);
            }
            if !action.shell_working_dir.trim().is_empty() {
                cmd.current_dir(action.shell_working_dir.trim());
            }
            if let Err(err) = cmd.spawn() {
                t3k_warn!("手势 ShellCommand 启动失败: exe={}, err={err}", exe);
            }
        }
        ActionType::LuaScript => {
            let _ = bridge.dispatch_sync(t3k_extension_sdk::RpcRequest {
                method: "workflow.execute".to_string(),
                trace_id: String::new(),
                payload: json!({
                    "id": action.builtin_param,
                    "script": action.lua_script,
                }),
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn dispatch_builtin_command(
    cmd: BuiltinCommand,
    param: &str,
    target: Option<HWND>,
    target_mode: GestureTargetMode,
    close_tab_policy: CloseTabFallbackPolicy,
    spatial: Option<GestureSpatialContext>,
    actions_bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
    hotkey_dispatch: &HotkeyDispatchCallback,
) {
    match cmd {
        // 1. 强依赖目标窗精确激活与 #435 / 40ms 关窗策略的窗口与导航命令
        BuiltinCommand::CloseWindow => {
            if let Some(h) = target {
                close_window_gracefully(h);
            }
            return;
        }
        BuiltinCommand::CloseTab => {
            send_gesture_keystroke_to_window(MOUSE_MOD_CTRL, b'W' as u16, target, close_tab_policy);
            return;
        }
        BuiltinCommand::NavigateBack => {
            send_gesture_keystroke_to_window(MOUSE_MOD_ALT, 0x25, target, close_tab_policy);
            return;
        }
        BuiltinCommand::NavigateForward => {
            send_gesture_keystroke_to_window(MOUSE_MOD_ALT, 0x27, target, close_tab_policy);
            return;
        }
        BuiltinCommand::OpenTaskManager => {
            send_gesture_keystroke_to_window(
                MOUSE_MOD_CTRL | MOUSE_MOD_SHIFT,
                0x1B,
                None,
                close_tab_policy,
            );
            return;
        }
        BuiltinCommand::OpenClipboardHistory => {
            hotkey_dispatch("Toggle Clipboard");
            return;
        }
        BuiltinCommand::ReopenClosedTab => {
            send_gesture_keystroke_to_window(
                MOUSE_MOD_CTRL | MOUSE_MOD_SHIFT,
                b'T' as u16,
                target,
                close_tab_policy,
            );
            return;
        }
        BuiltinCommand::DeleteKey => {
            send_gesture_keystroke_to_window(0, 0x2E, target, close_tab_policy);
            return;
        }
        BuiltinCommand::BackspaceKey => {
            send_gesture_keystroke_to_window(0, 0x08, target, close_tab_policy);
            return;
        }
        _ => {}
    }

    // 2. 全部 64 项标准内置命令直通 BuiltinCommandBus（携带完整目标窗/包围盒/光标上下文）
    if let Some(bus_code) = cmd.to_actions_bus_code()
        && let Some(bus_cmd) = ActionsBuiltinCommand::from_code(bus_code)
    {
        if !cmd.is_global_command()
            && matches!(
                cmd,
                BuiltinCommand::ScrollToTop
                    | BuiltinCommand::ScrollToBottom
                    | BuiltinCommand::QuickTranslate
                    | BuiltinCommand::TranslateInPlaceReplace
                    | BuiltinCommand::ConvertChineseScript
                    | BuiltinCommand::WebSearch
            )
            && let Some(h) = target
        {
            let _ = activate_target_window(h, true);
        }
        let ctx = build_bus_execution_context(target, target_mode, spatial, param);
        if actions_bus.has_handler(bus_cmd) {
            let outcome = actions_bus.execute(bus_cmd, &ctx);
            if outcome.dispatched {
                return;
            }
            t3k_warn!(
                "手势内置命令执行返回未派发: cmd={:?}, bus_code={}, note={}",
                cmd,
                bus_code,
                outcome.note
            );
        }
    }

    // 3. 总线未挂载该 handler 时的兜底（热键名 / workflow.execute）
    if cmd == BuiltinCommand::ExecuteWorkflow {
        let _ = bridge.dispatch_sync(t3k_extension_sdk::RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: String::new(),
            payload: json!({ "id": param }),
        });
        return;
    }
    if let Some(hk) = fallback_hotkey_name_for_builtin(cmd) {
        hotkey_dispatch(hk);
        return;
    }
    t3k_warn!(
        "手势内置命令未能路由到任何执行器: cmd={:?}, bus_code={:?}",
        cmd,
        cmd.to_actions_bus_code()
    );
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicUsize;

    use t3k_actions::FnCommandHandler;
    use t3k_gesture::hook_state::{
        WM_LBUTTONDOWN_CODE, WM_LBUTTONUP_CODE, WM_MOUSEMOVE_CODE, WM_MOUSEWHEEL_CODE,
        WM_RBUTTONDOWN_CODE, WM_RBUTTONUP_CODE,
    };
    use t3k_gesture::{
        GestureHookFilter, GestureHookPointClass, HookPlatformProbe, KeyStroke, MouseEventType,
        ScreenEdgeZone, WindowScopeContext,
    };

    use super::*;
    use crate::gesture_runtime::engine::{DispatchedMouseEvent, EngineEffect, GestureEngineState};

    struct SilentProbe;
    impl HookPlatformProbe for SilentProbe {
        fn classify_point(&self, _x: i32, _y: i32) -> GestureHookPointClass {
            GestureHookPointClass::default()
        }
        fn detect_screen_edge(&self, _x: i32, _y: i32) -> ScreenEdgeZone {
            ScreenEdgeZone::None
        }
        fn is_bypass_modifier_pressed(&self, _m: t3k_gesture::GestureBypassModifier) -> bool {
            false
        }
        fn is_logical_left_button_physically_down(&self) -> bool {
            false
        }
        fn is_vk_physically_down(&self, _vk: u16) -> bool {
            false
        }
        fn notify_worker(&self) {}
    }

    #[test]
    fn every_gesture_builtin_command_maps_to_valid_actions_bus_or_dedicated_route() {
        for idx in 0..=BuiltinCommand::MAX_INDEX {
            let cmd = BuiltinCommand::from_index(idx).expect("contiguous BuiltinCommand index");
            match cmd {
                BuiltinCommand::NavigateBack
                | BuiltinCommand::NavigateForward
                | BuiltinCommand::OpenClipboardHistory
                | BuiltinCommand::OpenTaskManager => {
                    assert!(
                        cmd.to_actions_bus_code().is_none(),
                        "compat-only command {cmd:?} handled directly"
                    );
                }
                other => {
                    let bus_code = other
                        .to_actions_bus_code()
                        .unwrap_or_else(|| panic!("BuiltinCommand::{other:?} missing bus code"));
                    assert!(
                        ActionsBuiltinCommand::from_code(bus_code).is_some(),
                        "BuiltinCommand::{other:?} mapped to unknown actions bus code `{bus_code}`"
                    );
                }
            }
        }
    }

    #[test]
    fn e2e_browser_config_to_hook_to_engine_to_action_dispatch_all_core_gestures() {
        let shared = Arc::new(GestureSharedState::new());
        // 模拟空 config.json / 初次安装加载 v1.7.25 完整 48 条全局 + 浏览器预置
        shared.load_from_config_json(&json!({
            "enabled": true,
            "triggerButton": "right",
            "enableRockerGestures": true
        }));
        assert_eq!(shared.profile_snapshot("default").unwrap().mappings.len(), 48);

        // 确认 Chrome/Edge/Firefox/Brave/Arc/Vivaldi 全部解析为 browser profile 且不阻断全局规则
        for browser in [
            "chrome.exe",
            "msedge.exe",
            "firefox.exe",
            "brave.exe",
            "arc.exe",
            "vivaldi.exe",
            "thorium.exe",
            "quark.exe",
        ] {
            let prof = shared.scope_engine().evaluate(&WindowScopeContext {
                process_name: browser.to_string(),
                ..Default::default()
            });
            assert_eq!(prof.as_deref(), Some("browser"), "{browser} must map to browser");
        }

        let filter = Arc::new(GestureHookFilter::new());
        let (rocker_on, rl, lr, rm, lm) = shared.compute_rocker_bindings_for_profile(Some("browser"));
        assert!(rocker_on && rl && lr && rm && lm, "v1.7.25 4 枚摇杆必须全部激活绑定");
        filter.set_rocker_bindings(rocker_on, rl, lr, rm, lm);
        filter.set_bound_stroke_suffix_mask(shared.compute_bound_stroke_suffix_mask());
        let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
        let probe = SilentProbe;

        let drain_engine = |engine: &mut GestureEngineState, out: &mut Vec<EngineEffect>| {
            while let Some(pkt) = filter.ring().pop() {
                let ev_ty = pkt.to_mouse_event_type().unwrap();
                engine.on_mouse_event(
                    DispatchedMouseEvent {
                        event_type: ev_ty,
                        position: TrackPoint::new(pkt.x, pkt.y),
                        timestamp_ms: pkt.timestamp_ms,
                        down_was_suppressed: pkt.down_was_suppressed(),
                        has_left_hold_truth: pkt.has_left_hold_truth(),
                        left_hold_truth: pkt.left_hold_truth(),
                        foreground_hwnd: 0,
                        modifiers: 0,
                        edge_zone: ScreenEdgeZone::None,
                    },
                    out,
                );
            }
        };

        let run_stroke = |engine: &mut GestureEngineState, pts: &[(i32, i32)]| -> GestureAction {
            let mut ts = 10_000u64;
            let (sx, sy) = pts[0];
            let mut effects = Vec::new();
            assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, sx, sy, 0, ts, &probe));
            drain_engine(engine, &mut effects);
            for &(x, y) in &pts[1..] {
                ts += 4;
                assert!(!filter.handle_raw_mouse_event(WM_MOUSEMOVE_CODE, x, y, 0, ts, &probe));
            }
            let (ex, ey) = *pts.last().unwrap();
            ts += 4;
            assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, ex, ey, 0, ts, &probe));
            drain_engine(engine, &mut effects);
            effects
                .into_iter()
                .find_map(|e| match e {
                    EngineEffect::ExecuteAction { action, .. } => Some(*action),
                    _ => None,
                })
                .expect("stroke must produce ExecuteAction")
        };

        // 1. 网页后退 L -> SendKeys("Alt+Left")
        let back = run_stroke(&mut engine, &[(500, 400), (440, 400), (380, 400), (320, 400)]);
        assert_eq!(back.action_type, ActionType::SendKeys);
        assert_eq!(back.key_stroke, KeyStroke::parse_str("Alt+Left"));

        // 2. 网页前进 R -> SendKeys("Alt+Right")
        let fwd = run_stroke(&mut engine, &[(320, 400), (380, 400), (440, 400), (500, 400)]);
        assert_eq!(fwd.action_type, ActionType::SendKeys);
        assert_eq!(fwd.key_stroke, KeyStroke::parse_str("Alt+Right"));

        // 3. 关闭标签页 D-R -> SendKeys("Ctrl+W")
        let close_tab = run_stroke(
            &mut engine,
            &[(400, 300), (400, 360), (400, 420), (460, 420), (520, 420)],
        );
        assert_eq!(close_tab.action_type, ActionType::SendKeys);
        assert_eq!(close_tab.key_stroke, KeyStroke::parse_str("Ctrl+W"));

        // 4. 恢复关闭标签页 R-D -> SendKeys("Ctrl+Shift+T")
        let reopen = run_stroke(
            &mut engine,
            &[(400, 300), (460, 300), (520, 300), (520, 360), (520, 420)],
        );
        assert_eq!(reopen.action_type, ActionType::SendKeys);
        assert_eq!(reopen.key_stroke, KeyStroke::parse_str("Ctrl+Shift+T"));

        // 5. 刷新页面 L-U-R -> SendKeys("F5")
        let refresh = run_stroke(
            &mut engine,
            &[
                (500, 420),
                (440, 420),
                (380, 420),
                (380, 360),
                (380, 300),
                (440, 300),
                (500, 300),
            ],
        );
        assert_eq!(refresh.action_type, ActionType::SendKeys);
        assert_eq!(refresh.key_stroke, KeyStroke::parse_str("F5"));

        // 6. 摇杆 RButton+LClick -> SendKeys("Alt+Left")
        let mut rocker_effects = Vec::new();
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 500, 500, 0, 20_000, &probe));
        drain_engine(&mut engine, &mut rocker_effects);
        assert!(filter.handle_raw_mouse_event(WM_LBUTTONDOWN_CODE, 500, 500, 0, 20_010, &probe));
        drain_engine(&mut engine, &mut rocker_effects);
        assert!(filter.handle_raw_mouse_event(WM_LBUTTONUP_CODE, 500, 500, 0, 20_020, &probe));
        drain_engine(&mut engine, &mut rocker_effects);
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 500, 500, 0, 20_030, &probe));
        drain_engine(&mut engine, &mut rocker_effects);
        assert!(rocker_effects.iter().any(|e| matches!(
            e,
            EngineEffect::ExecuteAction { action, .. }
            if action.action_type == ActionType::SendKeys
                && action.key_stroke == KeyStroke::parse_str("Alt+Left")
        )));

        // 7. 右键+滚轮 WheelUp -> BuiltinCommand::PrevVirtualDesktop 且直通 BuiltinCommandBus
        let wheel_up_data = (120i16 as u16 as u32) << 16;
        let mut wheel_effects = Vec::new();
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 500, 500, 0, 30_000, &probe));
        drain_engine(&mut engine, &mut wheel_effects);
        assert!(filter.handle_raw_mouse_event(
            WM_MOUSEWHEEL_CODE,
            500,
            500,
            wheel_up_data,
            30_010,
            &probe
        ));
        drain_engine(&mut engine, &mut wheel_effects);
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 500, 500, 0, 30_020, &probe));
        drain_engine(&mut engine, &mut wheel_effects);
        let wheel_act = wheel_effects
            .into_iter()
            .find_map(|e| match e {
                EngineEffect::ExecuteAction { action, .. } => Some(*action),
                _ => None,
            })
            .expect("WheelUp must produce ExecuteAction");
        assert_eq!(wheel_act.action_type, ActionType::BuiltinCommand);
        assert_eq!(wheel_act.builtin_cmd, BuiltinCommand::PrevVirtualDesktop);

        // 8. 验证 action_dispatch 通过 BuiltinCommandBus 真正触达对应 handler（含 spatial 上下文）
        let bus = Arc::new(BuiltinCommandBus::new());
        let hit_counter = Arc::new(AtomicUsize::new(0));
        let hc1 = Arc::clone(&hit_counter);
        bus.register_handler(
            ActionsBuiltinCommand::PrevVirtualDesktop,
            Arc::new(FnCommandHandler(move |_ctx: &CommandExecutionContext| {
                hc1.fetch_add(1, Ordering::AcqRel);
                Ok("ok".to_string())
            })),
        );
        let spatial_hits = Arc::new(AtomicUsize::new(0));
        let sh1 = Arc::clone(&spatial_hits);
        bus.register_handler(
            ActionsBuiltinCommand::TakeScreenshotFromGestureBounds,
            Arc::new(FnCommandHandler(move |ctx: &CommandExecutionContext| {
                assert!(ctx.spatial_bounds.is_some());
                sh1.fetch_add(1, Ordering::AcqRel);
                Ok("ok".to_string())
            })),
        );
        let bridge = Arc::new(MessageBridge::new());
        let hk_cb: HotkeyDispatchCallback = Arc::new(|_| {});

        execute_gesture_action_job(
            wheel_act,
            0,
            0,
            TrackPoint::new(500, 500),
            TrackPoint::new(500, 500),
            false,
            GestureTargetMode::UnderPointer,
            CloseTabFallbackPolicy::Passthrough,
            None,
            &bus,
            &bridge,
            &hk_cb,
        );
        assert_eq!(hit_counter.load(Ordering::Acquire), 1);

        execute_gesture_action_job(
            GestureAction::builtin("框选截图", BuiltinCommand::TakeScreenshotFromGestureBounds),
            0,
            0,
            TrackPoint::new(100, 100),
            TrackPoint::new(400, 300),
            false,
            GestureTargetMode::UnderPointer,
            CloseTabFallbackPolicy::Passthrough,
            Some(GestureSpatialContext {
                screen_bounds: t3k_gesture::ScreenRect::new(100, 100, 400, 300),
                dpi_scale: 1.5,
            }),
            &bus,
            &bridge,
            &hk_cb,
        );
        assert_eq!(spatial_hits.load(Ordering::Acquire), 1);

        // 9. 验证持久化回写钩子写入 ConfigStore 无重入且完整保存 48 条预置
        let cfg = Arc::new(ConfigStore::new());
        let mh = Arc::new(MouseHookEngine::new(None));
        attach_gesture_config_persistence(&shared, &cfg, &mh);
        assert_eq!(shared.reset_default_presets(Some("default")), 48);
        let persisted = cfg.get_value("/gesture").expect("/gesture persisted");
        assert_eq!(persisted["profiles"].as_array().unwrap().len(), 4);
        assert!(!is_gesture_config_echo_suppressed());
        // 核对同步后的 MouseEventType 引用无 unused
        let _ = MouseEventType::RightDown;
    }
}
