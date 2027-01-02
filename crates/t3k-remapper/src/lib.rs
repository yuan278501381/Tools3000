//! `t3k-remapper` — Tools3000 纯 Rust 2024 键鼠统一映射引擎。
//!
//! 涵盖能力：
//! - 直接以 `rlib` 零 FFI 开销依赖 `tools3000_kbd_remap_rs::RemapperEngine`；
//! - 单键 / 快捷键 / 程序启动 / 多步宏 / CapsLock 引导层配置同步与事件分发；
//! - 严守 `#537` 全屏应用单条精准豁免 4 条铁律（零豁免 O(1) 原子短路、单条开关与 `program` 目标提示、
//!   分应用天然放行且排除名单优先级更高、切入/切出全屏复位按住键防粘滞）；
//! - 完整 `MouseRemapper` 状态机与 `"T3RO"` 分层产物标记；
//! - `keyboardRemapper.*` 与 `mouseRemapper.*` 强类型 RPC 及 `FeatureModule` 接入。

pub mod constants;
pub mod key_codec;
pub mod keyboard;
pub mod module;
pub mod mouse;

pub use key_codec::{
    MacroSequenceSpec, MacroStepSpec, PHYS_MOD_SLOT_VKS, ProgramLaunchSpec, ProgramRunMode,
    StrippedModifierTracker, TaggedKeySynthesis, expand_physical_mod_bits_to_vks,
    format_macro_steps_summary, format_vk_to_key_name, is_extended_virtual_key,
    is_os_protected_combo, normalize_exe_base_lower, normalize_profile_process_names,
    parse_combo_string, parse_key_name_to_vk, parse_macro_steps_json,
    should_accept_low_level_key_event,
};
#[cfg(windows)]
pub use key_codec::to_win32_keyboard_input;
pub use keyboard::{
    AppRemapProfile, CapsLayerSettings, KeyboardDispatchCommand, KeyboardHookDecision,
    KeyboardRemapRule, KeyboardRemapperController, KeyboardRemapperSettings, RemapTargetType,
    build_preset_caps_rules,
};
pub use module::RemapperModule;
pub use mouse::{
    MouseAppScopeMode, MouseDeviceInfo, MouseRemapActionKind, MouseRemapButton, MouseRemapContext,
    MouseRemapDecision, MouseRemapRule, MouseRemapStateMachine, MouseRemapperController,
    MouseRemapperSettings, MouseTargetType, MouseTriggerMode, clamp_double_click_ms,
    clamp_long_press_ms, is_own_process_name, matches_app_scope, matches_device_filter,
    parse_device_info_from_path, settings_from_json, settings_to_json, should_exempt_target,
    should_suppress_middle_auto_scroll, synthesize_t3ro_outputs_for_rule,
};

#[cfg(test)]
mod tests {
    use serde_json::json;
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, RpcRequest};
    use tools3000_kbd_remap_rs::{REMAP_MOD_CTRL, VK_CAPITAL};

    use super::*;

    #[test]
    fn issue_537_fullscreen_four_iron_laws() {
        // 铁律 1：全局规则默认全屏避让，零豁免规则时 O(1) 原子短路直通
        let mut s = KeyboardRemapperSettings {
            enabled: true,
            excluded_apps: vec!["blocked_game.exe".to_string()],
            key_rules: vec![KeyboardRemapRule {
                id: "g-a".to_string(),
                trigger: "A".to_string(),
                target_type: RemapTargetType::Key,
                target_value: "B".to_string(),
                enabled: true,
                allow_in_fullscreen: false,
                ..Default::default()
            }],
            caps_layer: CapsLayerSettings {
                enabled: false,
                ..Default::default()
            },
            app_profiles: Vec::new(),
            ..Default::default()
        };
        let ctrl = KeyboardRemapperController::new(s.clone());
        assert!(!ctrl.has_fullscreen_allowed_rules());
        ctrl.set_fullscreen_suspended(true);

        let dec = ctrl.handle_hook_key(b'A' as u32, true, 0, false, 0, Some("game.exe"));
        assert!(!dec.consumed);
        assert!(dec.short_circuited_fullscreen);
        assert_eq!(ctrl.fullscreen_short_circuit_hits(), 1);

        // 铁律 2：单条 allow_in_fullscreen 开关放行 + program 目标提示
        let prog_rule = KeyboardRemapRule {
            id: "g-prog".to_string(),
            trigger: "F9".to_string(),
            target_type: RemapTargetType::Program,
            target_value: r"C:\Windows\notepad.exe".to_string(),
            enabled: true,
            allow_in_fullscreen: true,
            program: Some(ProgramLaunchSpec {
                path: r"C:\Windows\notepad.exe".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(prog_rule.needs_fullscreen_program_hint());
        s.key_rules.push(prog_rule);

        // 铁律 3：分应用规则天然全屏放行，且排除名单优先级严格更高
        s.app_profiles.push(AppRemapProfile {
            id: "game-prof".to_string(),
            name: "Game".to_string(),
            process_name: "game.exe".to_string(),
            process_names: vec!["game.exe".to_string(), "blocked_game.exe".to_string()],
            enabled: true,
            key_rules: vec![KeyboardRemapRule {
                id: "app-c".to_string(),
                trigger: "C".to_string(),
                target_type: RemapTargetType::Key,
                target_value: "D".to_string(),
                enabled: true,
                allow_in_fullscreen: false, // 分应用规则天然豁免全屏避让
                ..Default::default()
            }],
            ..Default::default()
        });
        ctrl.update_settings_struct(s);
        assert!(ctrl.has_fullscreen_allowed_rules());

        // 全局未豁免规则 A 在全屏被拦截放行原键
        let dec_a = ctrl.handle_hook_key(b'A' as u32, true, 0, false, 0, Some("game.exe"));
        assert!(!dec_a.consumed);

        // 全局显式豁免规则 F9 在全屏生效并输出 LaunchProgram
        let dec_f9 = ctrl.handle_hook_key(0x78, true, 0, false, 0, Some("game.exe"));
        assert!(dec_f9.consumed);
        assert!(matches!(
            dec_f9.commands.first(),
            Some(KeyboardDispatchCommand::LaunchProgram { .. })
        ));
        let settings_json = ctrl.get_settings_json();
        assert_eq!(settings_json["fullscreenProgramHintRuleIds"], json!(["g-prog"]));

        // 排除名单优先级更高：blocked_game.exe 即便在分应用方案中也必须被彻底放行
        let dec_c_blocked =
            ctrl.handle_hook_key(b'C' as u32, true, 0, false, 0, Some("blocked_game.exe"));
        assert!(!dec_c_blocked.consumed);

        // 分应用规则 C 在 game.exe 全屏天然生效，输出带 T3RO 标记的 D 键并进入按住保持态
        let dec_c_game = ctrl.handle_hook_key(b'C' as u32, true, 0, false, 0, Some("game.exe"));
        assert!(dec_c_game.consumed);
        assert!(matches!(
            dec_c_game.commands.first(),
            Some(KeyboardDispatchCommand::KeySynthesis(syn))
                if syn.vk == b'D' as u32 && syn.is_t3ro_output()
        ));
        assert!(ctrl.has_active_state());

        // 铁律 4：切出全屏瞬间原子复位按住键状态机，彻底防粘滞卡键
        ctrl.set_fullscreen_suspended(false);
        assert!(!ctrl.has_active_state());
        // 之前按住的 C 键抬起不再残留消费态
        let dec_c_up = ctrl.handle_hook_key(b'C' as u32, false, 0, false, 0, Some("game.exe"));
        assert!(!dec_c_up.consumed);
    }

    #[test]
    fn t3ro_layered_tag_prevents_remapper_reentry_and_tags_mouse_outputs() {
        // 携带 T3RO 的按键必须被 Remapper 入口直接放行，彻底杜绝 A->B->A 递归死循环
        assert!(!should_accept_low_level_key_event(
            b'B' as u32,
            true,
            constants::TAG_REMAPPER_OUTPUT,
            false
        ));
        // F13..=F24 驱动软件注入事件（非 T3RO/T3KR）显式放行
        assert!(should_accept_low_level_key_event(0x7C, true, 0, false));

        // CapsLock 引导层 + rlib 零 FFI 验证
        let s = KeyboardRemapperSettings {
            enabled: true,
            ..Default::default()
        };
        let ctrl = KeyboardRemapperController::new(s);
        let d_caps = ctrl.handle_hook_key(VK_CAPITAL, true, 0, false, 0, Some("notepad.exe"));
        assert!(d_caps.consumed);
        let d_i = ctrl.handle_hook_key(b'I' as u32, true, 0, false, 0, Some("notepad.exe"));
        assert!(d_i.consumed);
        assert!(matches!(
            d_i.commands.first(),
            Some(KeyboardDispatchCommand::KeySynthesis(syn))
                if syn.vk == 0x26 && syn.extra_info == constants::TAG_REMAPPER_OUTPUT
        ));

        // MouseRemapper 状态机：长按 + 单击 + 双击 + T3RO 分层产物标记 + 自身进程豁免
        let mut ms_settings = MouseRemapperSettings {
            enabled: true,
            suppress_middle_auto_scroll: true,
            suppress_middle_auto_scroll_apps: vec!["chrome.exe".to_string()],
            rules: vec![
                MouseRemapRule {
                    id: "x1-click".to_string(),
                    button: MouseRemapButton::X1,
                    trigger_mode: MouseTriggerMode::Click,
                    target_type: MouseTargetType::Combo,
                    target_value: "Ctrl+C".to_string(),
                    ..Default::default()
                },
                MouseRemapRule {
                    id: "x1-long".to_string(),
                    button: MouseRemapButton::X1,
                    trigger_mode: MouseTriggerMode::LongPress,
                    long_press_ms: 300,
                    target_type: MouseTargetType::Key,
                    target_value: "Enter".to_string(),
                    ..Default::default()
                },
            ],
        };
        let mut sm = MouseRemapStateMachine::new(ms_settings.clone());
        let ctx_down = MouseRemapContext {
            foreground_process: "chrome.exe".to_string(),
            now_ms: 1000,
            ..Default::default()
        };
        let x1_data = u32::from(constants::XBUTTON1_ID) << 16;
        let d1 = sm.on_mouse_message(constants::WM_XBUTTONDOWN_MSG, x1_data, &ctx_down);
        assert!(d1.consume_event);
        assert!(d1.schedule_timer);
        assert_eq!(d1.next_timer_deadline_ms, 1300);

        // 达到 300ms 长按阈值 -> 派发 Enter 并打 T3RO 标记
        let ticked = sm.on_tick(1300);
        assert_eq!(ticked.len(), 1);
        assert_eq!(ticked[0].output_artifact_tag, constants::TAG_REMAPPER_OUTPUT);
        assert!(ticked[0].output_key_sequence.iter().all(|s| s.is_t3ro_output()));

        // Tools3000 自身进程豁免中键屏蔽
        let own_ctx = MouseRemapContext {
            foreground_process: "Tools3000_GpuiHost.exe".to_string(),
            target_is_own_process: true,
            now_ms: 2000,
            ..Default::default()
        };
        let d_own = sm.on_mouse_message(constants::WM_MBUTTONDOWN_MSG, 0, &own_ctx);
        assert!(!d_own.consume_event);

        // Raw Input VID/PID 识别
        let dev = parse_device_info_from_path(r"\\?\HID#VID_046D&PID_B023&MI_01#8&1234#{378de44c}");
        assert_eq!(dev.device_id, "VID_046D&PID_B023");
        assert_eq!(dev.vendor_name, "Logitech");

        // 抑制未使用警告
        ms_settings.enabled = false;
        let _ = REMAP_MOD_CTRL;
    }

    #[test]
    fn feature_module_registers_keyboard_and_mouse_remapper_rpcs() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(RemapperModule::default()))
            .expect("remapper module registration ok");

        let core_ids: Vec<&str> = reg
            .descriptors_in_domain(FaultDomain::CoreHost)
            .into_iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(core_ids, vec!["remapper"]);

        let kb_preset = reg.dispatch_rpc(&RpcRequest {
            method: "keyboardRemapper.applyPreset".to_string(),
            trace_id: "rm-1".to_string(),
            payload: json!({ "preset": "arrows_vim" }),
        });
        assert!(kb_preset.ok);
        assert_eq!(kb_preset.data.unwrap()["preset"], "arrows_vim");

        let ms_upd = reg.dispatch_rpc(&RpcRequest {
            method: "mouseRemapper.updateSettings".to_string(),
            trace_id: "rm-2".to_string(),
            payload: json!({
                "enabled": true,
                "suppressMiddleAutoScroll": true,
                "rules": [{
                    "button": "x2",
                    "triggerMode": "click",
                    "targetType": "combo",
                    "targetValue": "Ctrl+V"
                }]
            }),
        });
        assert!(ms_upd.ok);
        assert_eq!(ms_upd.data.unwrap()["enabled"], true);

        let ms_reset = reg.dispatch_rpc(&RpcRequest {
            method: "mouseRemapper.resetState".to_string(),
            trace_id: "rm-3".to_string(),
            payload: json!({}),
        });
        assert!(ms_reset.ok);
    }

    #[test]
    fn shortcut_soft_release_macro_oneshot_passthrough_and_os_safety() {
        let s = KeyboardRemapperSettings {
            enabled: true,
            passthrough_shortcuts: vec!["Ctrl+Shift+A".to_string()],
            shortcut_rules: vec![
                KeyboardRemapRule {
                    id: "sc-key".to_string(),
                    trigger: "Ctrl+J".to_string(),
                    target_type: RemapTargetType::Key,
                    target_value: "Down".to_string(),
                    enabled: true,
                    ..Default::default()
                },
                KeyboardRemapRule {
                    id: "sc-macro".to_string(),
                    trigger: "Ctrl+Alt+M".to_string(),
                    target_type: RemapTargetType::Macro,
                    macro_steps: vec![
                        MacroStepSpec {
                            kind: "text".to_string(),
                            value: "signed-off".to_string(),
                            delay_ms: 0,
                        },
                        MacroStepSpec {
                            kind: "key".to_string(),
                            value: "Enter".to_string(),
                            delay_ms: 0,
                        },
                    ],
                    enabled: true,
                    ..Default::default()
                },
            ],
            caps_layer: CapsLayerSettings {
                enabled: false,
                ..Default::default()
            },
            ..Default::default()
        };
        let ctrl = KeyboardRemapperController::new(s);

        // 1. OS 保护热键 Ctrl+Alt+Delete 与 Win+L 永不消费
        let cad = ctrl.handle_hook_key(
            0x2E,
            true,
            REMAP_MOD_CTRL | tools3000_kbd_remap_rs::REMAP_MOD_ALT,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(!cad.consumed);
        let win_l = ctrl.handle_hook_key(
            b'L' as u32,
            true,
            tools3000_kbd_remap_rs::REMAP_MOD_WIN,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(!win_l.consumed);

        // 2. 全局透传白名单 Ctrl+Shift+A 直通放行
        let pass = ctrl.handle_hook_key(
            b'A' as u32,
            true,
            REMAP_MOD_CTRL | tools3000_kbd_remap_rs::REMAP_MOD_SHIFT,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(!pass.consumed);

        // 3. 快捷键映射单键 Ctrl+J -> Down 触发修饰键软释放跟踪并生成 T3RO 标记指令
        let d_down = ctrl.handle_hook_key(
            b'J' as u32,
            true,
            REMAP_MOD_CTRL,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(d_down.consumed);
        assert!(d_down.commands.iter().any(|c| matches!(
            c,
            KeyboardDispatchCommand::KeySynthesis(syn) if syn.vk == 0x28 && syn.is_t3ro_output()
        )));
        let d_up = ctrl.handle_hook_key(
            b'J' as u32,
            false,
            REMAP_MOD_CTRL,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(d_up.consumed);

        // 4. 宏序列严格一次性触发：按住连发不重复派发 ExecMacro
        let m1 = ctrl.handle_hook_key(
            b'M' as u32,
            true,
            REMAP_MOD_CTRL | tools3000_kbd_remap_rs::REMAP_MOD_ALT,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(m1.consumed);
        assert!(matches!(
            m1.commands.first(),
            Some(KeyboardDispatchCommand::ExecMacro { sequence, .. }) if sequence.steps.len() == 2
        ));
        let m_repeat = ctrl.handle_hook_key(
            b'M' as u32,
            true,
            REMAP_MOD_CTRL | tools3000_kbd_remap_rs::REMAP_MOD_ALT,
            false,
            0,
            Some("notepad.exe"),
        );
        assert!(m_repeat.consumed);
        assert!(m_repeat.commands.is_empty());
    }

    #[test]
    fn mouse_remapper_click_double_click_and_middle_scroll_suppression() {
        let settings = MouseRemapperSettings {
            enabled: true,
            suppress_middle_auto_scroll: true,
            suppress_middle_auto_scroll_apps: vec!["chrome.exe".to_string()],
            rules: vec![
                MouseRemapRule {
                    id: "x2-click".to_string(),
                    button: MouseRemapButton::X2,
                    trigger_mode: MouseTriggerMode::Click,
                    target_type: MouseTargetType::Key,
                    target_value: "F5".to_string(),
                    ..Default::default()
                },
                MouseRemapRule {
                    id: "x2-dbl".to_string(),
                    button: MouseRemapButton::X2,
                    trigger_mode: MouseTriggerMode::DoubleClick,
                    target_type: MouseTargetType::Combo,
                    target_value: "Ctrl+W".to_string(),
                    ..Default::default()
                },
            ],
        };
        let mut sm = MouseRemapStateMachine::new(settings);
        let x2_data = u32::from(constants::XBUTTON2_ID) << 16;

        // 1. Chrome 中键自动滚屏抑制，Notepad 不抑制
        let chrome_ctx = MouseRemapContext {
            foreground_process: "chrome.exe".to_string(),
            now_ms: 1000,
            ..Default::default()
        };
        assert!(
            sm.on_mouse_message(constants::WM_MBUTTONDOWN_MSG, 0, &chrome_ctx)
                .consume_event
        );
        let notepad_ctx = MouseRemapContext {
            foreground_process: "notepad.exe".to_string(),
            now_ms: 1050,
            ..Default::default()
        };
        assert!(
            !sm.on_mouse_message(constants::WM_MBUTTONDOWN_MSG, 0, &notepad_ctx)
                .consume_event
        );

        // 2. X2 连续双击：在双击窗口内完成两次按下-抬起直接触发 DoubleClick 并带 T3RO 标记
        let c1 = MouseRemapContext {
            foreground_process: "chrome.exe".to_string(),
            now_ms: 2000,
            ..Default::default()
        };
        assert!(sm.on_mouse_message(constants::WM_XBUTTONDOWN_MSG, x2_data, &c1).consume_event);
        let c2 = MouseRemapContext { now_ms: 2050, ..c1.clone() };
        assert!(sm.on_mouse_message(constants::WM_XBUTTONUP_MSG, x2_data, &c2).consume_event);
        let c3 = MouseRemapContext { now_ms: 2150, ..c1.clone() };
        let dbl_down = sm.on_mouse_message(constants::WM_XBUTTONDOWN_MSG, x2_data, &c3);
        assert!(dbl_down.consume_event);
        let c4 = MouseRemapContext { now_ms: 2190, ..c1 };
        let dbl_up = sm.on_mouse_message(constants::WM_XBUTTONUP_MSG, x2_data, &c4);
        assert!(dbl_up.consume_event);
        let emitted = if dbl_down.action == MouseRemapActionKind::DispatchRule {
            &dbl_down
        } else {
            &dbl_up
        };
        assert_eq!(emitted.action, MouseRemapActionKind::DispatchRule);
        assert_eq!(
            emitted.matched_rule.as_ref().map(|r| r.id.as_str()),
            Some("x2-dbl")
        );
        assert_eq!(emitted.output_artifact_tag, constants::TAG_REMAPPER_OUTPUT);
        assert!(emitted.output_key_sequence.iter().all(|s| s.is_t3ro_output()));
    }

    #[test]
    fn remapped_volume_and_media_keys_carry_extended_flag() {
        // #599：音量/媒体键扫描码与字母键冲突（如音量加 0xAF 扫描码 0x30 等同字母 B），
        // 映射产物必须带 extended 标志，否则注入后会被网页误判为字母快捷键。
        for vk in [0xAD, 0xAE, 0xAF, 0xB0, 0xB1, 0xB2, 0xB3] {
            let syn = TaggedKeySynthesis::remapped_output(vk, false);
            assert!(syn.extended, "VK 0x{vk:02X} remapped output must set extended");
            assert_eq!(syn.extra_info, constants::TAG_REMAPPER_OUTPUT);
        }
        // 普通字母键不得被标记为扩展键，避免映射输出标志错置。
        for vk in [b'A' as u32, b'B' as u32, b'C' as u32] {
            assert!(!TaggedKeySynthesis::remapped_output(vk, true).extended);
        }
    }

    #[test]
    fn stripped_modifier_tracker_reference_counts_overlapping_keys() {
        let mut tracker = StrippedModifierTracker::new();
        // 两个键先后剥离同一个 Ctrl 位，首个键抬起时计数仍为 1 不得提前释放，第二个键抬起才归零
        let first_act = tracker.acquire_for_key_down(b'J' as u32, 0b0000_0001);
        assert_eq!(first_act, 0b0000_0001);
        let second_act = tracker.acquire_for_key_down(b'K' as u32, 0b0000_0001);
        assert_eq!(second_act, 0);
        assert_eq!(tracker.release_for_key_up(b'J' as u32), 0);
        assert_eq!(tracker.active_phys_bits(), 0b0000_0001);
        assert_eq!(tracker.release_for_key_up(b'K' as u32), 0b0000_0001);
        assert_eq!(tracker.active_phys_bits(), 0);
    }
}
