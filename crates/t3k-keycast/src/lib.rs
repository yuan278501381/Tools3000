//! `t3k-keycast` — Tools3000 纯 Rust 2024 按键回显核心引擎。
//!
//! 涵盖能力：
//! - 按键胶囊合批防抖状态机（连续同键连击计数 `xN`、组合键格式化、超时渐隐与 3/4 行队列上限）；
//! - 密码输入框（`ES_PASSWORD` / `EM_GETPASSWORDCHAR` / UIA）与 11 个敏感隐私应用自动静音保护；
//! - 3x3 九宫格 DPI 定位纯算法与高对比度 WCAG AAA 样式令牌；
//! - `t3k-extension-sdk::FeatureModule` 接入与全套 `keycast.*` 强类型 RPC 路由。

pub mod constants;
pub mod module;
pub mod privacy;
pub mod state;
pub mod style;

pub use module::{KeycastHostHooks, KeycastModule};
pub use privacy::{
    KeycastForegroundContext, PrivacyMuteDecision, evaluate_privacy_mute,
    is_allowed_overlay_window_class, is_password_input_focused, is_privacy_excluded_app,
};
#[cfg(windows)]
pub use privacy::probe_foreground_context_win32;
pub use state::{
    KeycastItem, KeycastKeyEvent, KeycastRow, KeycastStateMachine, PushKeyOutcome,
    estimate_item_width_px, format_combo_tokens, format_display_combo, format_display_label,
    format_repeat_badge, is_function_key_token, is_modifier_token, split_combo_tokens,
};
pub use style::{
    HighContrastPolicy, KeycastAnchor, KeycastCapsuleMetrics, KeycastHorizontalAlign,
    KeycastPlacementRect, KeycastRect, KeycastSettings, KeycastStyleTokens, KeycastVerticalAlign,
    RgbaColor, clamp_custom_compact_placement, compute_capsule_metrics, compute_overlay_placement,
    compute_single_capsule_screen_rect, is_valid_filter_mode, is_valid_key_anim,
    is_valid_position_string, normalize_exe_name, normalize_position, parse_hex_color,
    resolve_accent_color, resolve_style_tokens, sanitize_settings, window_size_for_dpi,
};

#[cfg(test)]
mod tests {
    use serde_json::json;
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn consecutive_same_key_batches_repeat_count_xn_and_formats_combo() {
        let mut sm = KeycastStateMachine::new(KeycastSettings::default());
        let fg = KeycastForegroundContext::default();
        let ev = KeycastKeyEvent::from_combo_str("Control + Shift + Return");
        assert_eq!(format_display_combo(&ev.tokens), "Ctrl + Shift + Enter");

        assert_eq!(
            sm.push_key(&ev, 1000, &fg),
            PushKeyOutcome::StartedNewRow { total_rows: 1 }
        );
        assert_eq!(
            sm.push_key(&ev, 1150, &fg),
            PushKeyOutcome::Repeated { repeat_count: 2 }
        );
        assert_eq!(
            sm.push_key(&ev, 1300, &fg),
            PushKeyOutcome::Repeated { repeat_count: 3 }
        );

        assert_eq!(sm.rows().len(), 1);
        assert_eq!(sm.rows()[0].items.len(), 1);
        assert_eq!(sm.rows()[0].items[0].repeat_count, 3);
        assert_eq!(sm.rows()[0].items[0].repeat_badge_label(), "x3");
        assert_eq!(
            sm.rows()[0].items[0].display_summary(),
            "Ctrl + Shift + Enter x3"
        );
    }

    #[test]
    fn timeout_fades_out_rows_and_enforces_active_row_queue_cap() {
        let settings = KeycastSettings {
            merge_timeout_ms: 200,
            display_duration_ms: 500,
            ..Default::default()
        };
        let mut sm = KeycastStateMachine::new(settings);
        let fg = KeycastForegroundContext::default();

        for i in 0..5u64 {
            let ev = KeycastKeyEvent::from_combo_str(&format!("Ctrl + {}", (b'A' + i as u8) as char));
            let _ = sm.push_key(&ev, 1000 + i * 400, &fg);
        }
        // 硬上限绝不超过 4 行，且超过 3 行时首行已标记为消融退场
        assert!(sm.rows().len() <= constants::HARD_MAX_ROWS);
        assert!(sm.rows()[0].is_exiting);

        // 推入超过 display_duration_ms 后的渐隐步进直至清空
        let mut t = 5000u64;
        let mut alive = true;
        for _ in 0..120 {
            t += 16;
            alive = sm.tick(t, 0.016);
            if !alive {
                break;
            }
        }
        assert!(!alive);
        assert!(sm.rows().is_empty());
    }

    #[test]
    fn password_field_and_privacy_apps_auto_mute_even_when_docked() {
        let settings = KeycastSettings {
            privacy_excluded_apps: vec!["C:\\Apps\\MyVault.EXE".to_string()],
            ..Default::default()
        };
        let mut sm = KeycastStateMachine::new(settings);
        sm.set_docking_region(Some(KeycastRect::new(0, 0, 800, 600)));

        let ev = KeycastKeyEvent::from_combo_str("Ctrl + V");

        let pw_ctx = KeycastForegroundContext {
            focused_control_style: constants::ES_PASSWORD_STYLE,
            ..Default::default()
        };
        assert_eq!(
            sm.push_key(&ev, 1000, &pw_ctx),
            PushKeyOutcome::Muted(PrivacyMuteDecision::PasswordFieldFocused)
        );

        let pw_char_ctx = KeycastForegroundContext {
            password_char: '*' as u16,
            ..Default::default()
        };
        assert_eq!(
            sm.push_key(&ev, 1050, &pw_char_ctx),
            PushKeyOutcome::Muted(PrivacyMuteDecision::PasswordFieldFocused)
        );

        let keepass_ctx = KeycastForegroundContext {
            process_name: "KeePassXC.exe".to_string(),
            ..Default::default()
        };
        assert_eq!(
            sm.push_key(&ev, 1100, &keepass_ctx),
            PushKeyOutcome::Muted(PrivacyMuteDecision::PrivacyExcludedApp)
        );

        let custom_ctx = KeycastForegroundContext {
            process_name: "myvault".to_string(),
            ..Default::default()
        };
        assert_eq!(
            sm.push_key(&ev, 1150, &custom_ctx),
            PushKeyOutcome::Muted(PrivacyMuteDecision::PrivacyExcludedApp)
        );
    }

    #[test]
    fn nine_grid_placement_handles_negative_multimonitor_and_high_dpi() {
        // 左侧负坐标 200% DPI 副屏
        let left_monitor = KeycastRect::new(-1920, -200, 0, 880);
        let p = compute_overlay_placement(
            left_monitor,
            2.0,
            36,
            "bottom-right",
            -20,
            -10,
            false,
            0,
            0,
            false,
        );
        assert_eq!(p.anchor, KeycastAnchor::BottomRight);
        assert!(p.x >= left_monitor.left);
        assert!(p.x + p.width <= left_monitor.right);
        assert!(p.y >= left_monitor.top);
        assert!(p.y + p.height <= left_monitor.bottom);

        let cap_rect = compute_single_capsule_screen_rect(p, 240.0, 36, 2.0, false);
        assert!(cap_rect.left >= p.x);
        assert!(cap_rect.right <= p.x + p.width);
        assert_eq!(KeycastAnchor::from_normalized_point(0.5, 0.5), KeycastAnchor::Center);
    }

    #[test]
    fn high_contrast_wcag_aaa_tokens_guarantee_7_to_1_contrast() {
        let mut s = KeycastSettings {
            high_contrast_policy: HighContrastPolicy::ForceAaaDark,
            ..Default::default()
        };
        let dark_tokens = resolve_style_tokens(&s, "blue", false, false);
        assert!(dark_tokens.high_contrast_aaa);
        assert!(dark_tokens.text_color.meets_wcag_aaa(&dark_tokens.capsule_bg));
        assert!(
            dark_tokens
                .modifier_text_color
                .meets_wcag_aaa(&dark_tokens.modifier_keycap_bg)
        );
        assert!(
            dark_tokens
                .repeat_badge_text
                .meets_wcag_aaa(&dark_tokens.repeat_badge_bg)
        );

        s.high_contrast_policy = HighContrastPolicy::ForceAaaLight;
        let light_tokens = resolve_style_tokens(&s, "blue", false, false);
        assert!(light_tokens.high_contrast_aaa);
        assert!(light_tokens.text_color.meets_wcag_aaa(&light_tokens.capsule_bg));
        assert!(
            light_tokens
                .modifier_text_color
                .meets_wcag_aaa(&light_tokens.modifier_keycap_bg)
        );
    }

    #[test]
    fn feature_module_registers_rpc_and_dispatches_in_registry() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(KeycastModule::default()))
            .expect("keycast module registration should succeed");
        assert_eq!(reg.state_of("keycast"), Some(ModuleState::Registered));

        let core_ids: Vec<&str> = reg
            .descriptors_in_domain(FaultDomain::CoreHost)
            .into_iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(core_ids, vec!["keycast"]);

        let update_resp = reg.dispatch_rpc(&RpcRequest {
            method: "keycast.updateSettings".to_string(),
            trace_id: "kc-001".to_string(),
            payload: json!({ "position": "bottom-center", "fontSize": 44, "preview": true }),
        });
        assert!(update_resp.ok);
        assert_eq!(reg.state_of("keycast"), Some(ModuleState::Active));

        let get_resp = reg.dispatch_rpc(&RpcRequest {
            method: "keycast.getSettings".to_string(),
            trace_id: "kc-002".to_string(),
            payload: json!({}),
        });
        assert!(get_resp.ok);
        let data = get_resp.data.unwrap();
        assert_eq!(data["position"], "bottom_center");
        assert_eq!(data["fontSize"], 44);
    }

    #[test]
    fn filter_mode_docking_fullscreen_and_preview_atomic_replace() {
        let settings = KeycastSettings {
            filter_mode: "shortcuts_only".to_string(),
            auto_bypass_fullscreen: true,
            merge_recent_keys: true,
            merge_timeout_ms: 800,
            ..Default::default()
        };
        let mut sm = KeycastStateMachine::new(settings);
        let fg = KeycastForegroundContext::default();

        // shortcuts_only 过滤非快捷键普通单字符
        let plain_a = KeycastKeyEvent {
            raw_key: "A".to_string(),
            tokens: vec!["A".to_string()],
            is_shortcut: false,
            is_single_modifier: false,
            is_function_key: false,
        };
        assert_eq!(sm.push_key(&plain_a, 1000, &fg), PushKeyOutcome::FilteredOut);

        // 非停靠全屏应用静默拦截，切入录屏停靠后放行快捷键
        let fs_ctx = KeycastForegroundContext {
            is_fullscreen_exclusive: true,
            ..Default::default()
        };
        let sc = KeycastKeyEvent::from_combo_str("Ctrl + S");
        assert_eq!(
            sm.push_key(&sc, 1050, &fs_ctx),
            PushKeyOutcome::Muted(PrivacyMuteDecision::FullscreenBypass)
        );
        sm.set_docking_region(Some(KeycastRect::new(0, 0, 800, 600)));
        assert!(matches!(
            sm.push_key(&sc, 1100, &fs_ctx),
            PushKeyOutcome::StartedNewRow { total_rows: 1 }
        ));

        // 连续不同键在 merge_timeout_ms 内合批追加至同行
        let sc2 = KeycastKeyEvent::from_combo_str("Ctrl + C");
        assert_eq!(
            sm.push_key(&sc2, 1250, &fs_ctx),
            PushKeyOutcome::AppendedToRow { row_items: 2 }
        );

        // 九宫格预览脉冲原子替换旧队列，绝不堆积多行残影
        assert!(sm.show_position_preview("Ctrl + Shift + K", 1500, true, 1500));
        assert_eq!(sm.rows().len(), 1);
        assert!(sm.rows()[0].is_preview);
        assert!(sm.show_position_preview("Alt + Space", 1500, true, 1600));
        assert_eq!(sm.rows().len(), 1);
        assert_eq!(sm.rows()[0].items[0].raw_key, "Alt + Space");
    }

    #[test]
    fn all_11_builtin_privacy_processes_muted_case_insensitive() {
        assert_eq!(constants::DEFAULT_PRIVACY_EXCLUDED_PROCESSES.len(), 11);
        let settings = KeycastSettings::default();
        let ev = KeycastKeyEvent::from_combo_str("Ctrl + V");
        let mut sm = KeycastStateMachine::new(settings);
        for (idx, &proc_name) in constants::DEFAULT_PRIVACY_EXCLUDED_PROCESSES
            .iter()
            .enumerate()
        {
            let ctx = KeycastForegroundContext {
                process_name: format!("C:\\Program Files\\Vendor\\{}", proc_name.to_uppercase()),
                ..Default::default()
            };
            assert_eq!(
                sm.push_key(&ev, 2000 + (idx as u64) * 50, &ctx),
                PushKeyOutcome::Muted(PrivacyMuteDecision::PrivacyExcludedApp),
                "built-in privacy app {proc_name} must be muted"
            );
        }
    }

    #[test]
    fn dual_switches_default_true_legacy_compat_independent_control_and_prefilter() {
        // 1. 老配置无 showKeyboard/showMouse 时反序列化默认双开
        let legacy: KeycastSettings =
            serde_json::from_value(json!({ "enabled": true, "fontSize": 42 })).unwrap();
        assert!(legacy.show_keyboard);
        assert!(legacy.show_mouse);

        // 2. 独立关闭 show_keyboard：键盘过滤，但总开关与 show_mouse 保持开启
        let mut sm = KeycastStateMachine::new(KeycastSettings {
            show_keyboard: false,
            show_mouse: true,
            ..Default::default()
        });
        let fg = KeycastForegroundContext::default();
        let sc = KeycastKeyEvent::from_combo_str("Ctrl + S");
        assert_eq!(sm.push_key(&sc, 1000, &fg), PushKeyOutcome::FilteredOut);
        assert!(sm.settings().enabled);
        assert!(sm.settings().show_mouse);

        // 3. push_key_pre_filtered 跳过二次 passes_filter（解决 P1/P3 双状态机冲突误吞），但仍守密码框底线
        let mut sm_p3 = KeycastStateMachine::new(KeycastSettings {
            filter_mode: "shortcuts_only".to_string(),
            ..Default::default()
        });
        let plain_a = KeycastKeyEvent {
            raw_key: "A".to_string(),
            tokens: vec!["A".to_string()],
            is_shortcut: false,
            is_single_modifier: false,
            is_function_key: false,
        };
        assert_eq!(sm_p3.push_key(&plain_a, 1000, &fg), PushKeyOutcome::FilteredOut);
        assert!(matches!(
            sm_p3.push_key_pre_filtered(&plain_a, 1050, &fg),
            PushKeyOutcome::StartedNewRow { total_rows: 1 }
        ));
        let pw_fg = KeycastForegroundContext {
            uia_is_password: true,
            ..Default::default()
        };
        assert_eq!(
            sm_p3.push_key_pre_filtered(&plain_a, 1100, &pw_fg),
            PushKeyOutcome::Muted(PrivacyMuteDecision::PasswordFieldFocused)
        );
    }
}
