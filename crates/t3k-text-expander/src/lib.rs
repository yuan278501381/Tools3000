//! `t3k-text-expander` — Tools3000 纯 Rust 2024 文本扩展器引擎。
//!
//! 涵盖能力：
//! - 滑动窗口前缀/边界触发词匹配引擎 `TextExpanderMatcher`（大小写敏感、全角/半角折叠、
//!   即时/分隔符模式、精确/通配符/正则、光标定位 `$|` / `{{cursor}}`、日期时间与动态模板接口，
//!   默认以 `t3k-lua` `default-features = false` 保持 ARM64 零 C 依赖交叉编译通过）；
//! - `#523` `AppScopeMode` 多态分发（`Whitelist > Blacklist > All` 优先级、跨应用同触发词共存、
//!   精确冲突拦截，并严守内置 11 个敏感进程与全局黑名单最高一票否决权）；
//! - `#522` 非阻塞异步 `WM_RENDERFORMAT` 剪贴板握手状态机（`450ms` 下限 / 消费后 `+220ms` /
//!   `1200ms` 兜底 / `WM_DESTROYCLIPBOARD` 即刻中止 / 连发原快照 `S0` 继承防抢跑误贴）；
//! - `textExpander.*` 强类型 RPC 路由与 `t3k-extension-sdk::FeatureModule` 接入。

pub mod clipboard_handshake;
pub mod constants;
pub mod manager;
pub mod matcher;
pub mod types;

#[cfg(windows)]
pub use clipboard_handshake::Win32PrivateClipboardFormats;
pub use clipboard_handshake::{
    ClipboardFormatBlob, ClipboardSnapshot, DeferredClipboardHandshake, HandshakeRestoreAction,
    PendingRestoreSchedule, RestoreCancelReason, compute_post_backspace_delay_ms,
    compute_remaining_wait_ms, compute_target_restore_deadline_ms,
    is_safe_restorable_clipboard_format,
};
pub use manager::{TextExpanderManager, TextExpanderModule};
pub use matcher::{
    DefaultLuaTemplateEvaluator, DynamicTemplateEvaluator, ExpandedOutput, LocalDateTime,
    MatchResult, ScriptExpansionResult, TemplateExpansionContext, TextExpanderMatcher,
    apply_delimiter_retention, compute_effective_erase_count, count_editor_steps,
    evaluate_rule_expansion, expand_template_with_context, extract_cursor_placeholders,
    format_date_by_pattern, is_fast_direct_unicode_candidate, normalize_rule_string,
    should_consume_delimiter_char, template_uses_clipboard, validate_regex_pattern,
};
pub use types::{
    AppScopeMode, ContentMode, MatchMode, TextExpanderExternalScript, TextExpanderRule,
    TextExpanderSettings, TriggerMode, default_sample_rules, has_duplicate_trigger,
    is_globally_vetoed_process, normalize_rule_app_name, normalize_rule_apps,
    parse_rule_apps_string, parse_rule_from_json, process_name_equals, rule_applies_to_process,
    rules_have_scope_conflict, validate_rule_candidate,
};

#[cfg(test)]
mod tests {
    use serde_json::json;
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, RpcRequest};

    use super::*;

    fn type_str(
        matcher: &mut TextExpanderMatcher,
        text: &str,
        process: &str,
        settings: &TextExpanderSettings,
    ) -> Option<MatchResult> {
        let mut last = None;
        for ch in text.chars() {
            if let Some(hit) = matcher.push_char_with_policy(ch, process, settings) {
                last = Some(hit);
            }
        }
        last
    }

    #[test]
    fn issue_523_app_scope_polymorphic_priority_coexistence_and_11_sensitive_veto() {
        // 验证 Whitelist > Blacklist > All 优先级、同触发词跨应用共存与精确冲突判定
        let r_all = TextExpanderRule {
            id: "r_all".to_string(),
            trigger: ";sig".to_string(),
            replacement: "Global Signature".to_string(),
            app_scope_mode: AppScopeMode::All,
            ..Default::default()
        };
        let r_black = TextExpanderRule {
            id: "r_black".to_string(),
            trigger: ";sig".to_string(),
            replacement: "Blacklist Signature".to_string(),
            app_scope_mode: AppScopeMode::Blacklist,
            apps: vec!["notepad.exe".to_string()],
            ..Default::default()
        };
        let r_white_code = TextExpanderRule {
            id: "r_code".to_string(),
            trigger: ";sig".to_string(),
            replacement: "// Code Signature".to_string(),
            app_scope_mode: AppScopeMode::Whitelist,
            apps: vec!["code.exe".to_string()],
            ..Default::default()
        };
        let r_white_mail = TextExpanderRule {
            id: "r_mail".to_string(),
            trigger: ";sig".to_string(),
            replacement: "Best regards, Yy1".to_string(),
            app_scope_mode: AppScopeMode::Whitelist,
            apps: vec!["outlook.exe".to_string()],
            ..Default::default()
        };
        let r_white_keepass = TextExpanderRule {
            id: "r_kp".to_string(),
            trigger: ";sig".to_string(),
            replacement: "MUST NEVER FIRE IN KEEPASS".to_string(),
            app_scope_mode: AppScopeMode::Whitelist,
            apps: vec!["keepassxc.exe".to_string()],
            ..Default::default()
        };

        // 冲突判定验证
        assert!(!rules_have_scope_conflict(&r_white_code, &r_white_mail));
        assert!(!rules_have_scope_conflict(&r_white_code, &r_all));
        assert!(!rules_have_scope_conflict(&r_white_code, &r_black));
        assert!(rules_have_scope_conflict(&r_all, &r_black));
        assert!(rules_have_scope_conflict(
            &r_white_code,
            &TextExpanderRule {
                app_scope_mode: AppScopeMode::Whitelist,
                apps: vec!["CODE".to_string()],
                ..Default::default()
            }
        ));

        // 运行期优先级分发：Whitelist > Blacklist > All
        let mut matcher = TextExpanderMatcher::new();
        matcher.set_rules(vec![
            r_all,
            r_black,
            r_white_code,
            r_white_mail,
            r_white_keepass,
        ]);
        let settings = TextExpanderSettings {
            excluded_processes: vec!["secret_corp.exe".to_string()],
            ..Default::default()
        };

        let hit_code = type_str(&mut matcher, ";sig", "code.exe", &settings).unwrap();
        assert_eq!(hit_code.rule.id, "r_code");

        let hit_mail = type_str(&mut matcher, ";sig", "OUTLOOK.EXE", &settings).unwrap();
        assert_eq!(hit_mail.rule.id, "r_mail");

        let hit_chrome = type_str(&mut matcher, ";sig", "chrome.exe", &settings).unwrap();
        assert_eq!(hit_chrome.rule.id, "r_black");

        let hit_notepad = type_str(&mut matcher, ";sig", "notepad.exe", &settings).unwrap();
        assert_eq!(hit_notepad.rule.id, "r_all");

        // 最高一票否决权：11 个内置敏感进程全量一票否决（即使命中 Whitelist 规则也不得触发！）
        assert_eq!(constants::DEFAULT_SENSITIVE_PROCESSES.len(), 11);
        for &sensitive in &constants::DEFAULT_SENSITIVE_PROCESSES {
            assert!(
                type_str(&mut matcher, ";sig", sensitive, &settings).is_none(),
                "sensitive process {sensitive} must be vetoed unconditionally"
            );
        }
        // 全局黑名单同样最高一票否决
        assert!(type_str(&mut matcher, ";sig", "secret_corp.exe", &settings).is_none());
    }

    #[test]
    fn cursor_placeholder_dollar_pipe_and_date_templates_prevent_clipboard_reexpansion() {
        let ctx = TemplateExpansionContext {
            now: LocalDateTime {
                year: 2026,
                month: 10,
                day: 25,
                hour: 14,
                minute: 30,
                second: 5,
                weekday: -1,
                unix_seconds: 1_792_938_605,
            },
            clipboard_text: "{{date}} raw",
            user_name: "Yy1",
            locale_code: "zh-CN",
            max_clipboard_chars: 4096,
            matched_text: ";fn",
            captures: &[],
            uuid_generator: None,
        };

        let res = expand_template_with_context("fn $|() { /* {{date+7d:YYYY/MM/DD}} {{clipboard}} */ }", &ctx);
        assert_eq!(res.text, "fn () { /* 2026/11/01 {{date}} raw */ }");
        // 光标停留在 "fn " 之后，剩余 "() { /* 2026/11/01 {{date}} raw */ }" 共 36 字符
        assert_eq!(res.move_left_steps, "() { /* 2026/11/01 {{date}} raw */ }".chars().count());
    }

    #[test]
    fn issue_522_nonblocking_wm_renderformat_handshake_invariants() {
        // 1. 下限 450ms：即便粘贴后 10ms 立即收到 WM_RENDERFORMAT（或粘贴前被第三方监控预读），仍严格守护至 450ms
        let mut hs = DeferredClipboardHandshake::new();
        let (nonce1, inh1) = hs.begin_deferred_expansion(
            "短语一",
            |_| false,
            || ClipboardSnapshot::from_plain_text("USER_S0"),
        );
        assert!(!inh1);
        // 模拟第三方监控在 Ctrl+V 发出前抢先读取 WM_RENDERFORMAT
        assert_eq!(
            hs.on_wm_render_format(constants::CF_UNICODETEXT_ID, 990),
            Some("短语一".to_string())
        );
        assert!(hs.was_rendered_before_paste());
        assert!(!hs.is_consumed_after_paste());

        hs.on_paste_dispatched("r1", nonce1, 1000, inh1);
        // 粘贴前预读不算有效消费，走 1200ms 兜底窗口
        assert_eq!(hs.schedule().target_restore_deadline_ms, 2200);

        // 2. 粘贴后 300ms 收到目标消费 -> 截止时间 = max(1000+450, 1300+220) = 1520ms
        let mut hs2 = DeferredClipboardHandshake::new();
        let (n2, _) = hs2.begin_deferred_expansion(
            "短语二",
            |_| false,
            || ClipboardSnapshot::from_plain_text("USER_S0_2"),
        );
        hs2.on_paste_dispatched("r2", n2, 1000, false);
        assert_eq!(
            hs2.on_wm_render_format(constants::CF_UNICODETEXT_ID, 1300),
            Some("短语二".to_string())
        );
        assert_eq!(hs2.schedule().target_restore_deadline_ms, 1520);
        assert!(matches!(
            hs2.poll_restore(1500, |_| true),
            HandshakeRestoreAction::Wait { remaining_ms: 20 }
        ));

        // 3. 粘贴后仅 50ms 就被消费 -> 仍严格遵守 450ms 下限 (max(1450, 1050+220=1270) = 1450)
        assert_eq!(compute_target_restore_deadline_ms(1000, true, 1050), 1450);

        // 4. 连发第二条短语：前一条挂起仍有效且 Nonce 仍在系统剪贴板 -> 直接继承最原始快照 S0（防误捕上一条短语！）
        let (n3, inherited) = hs2.begin_deferred_expansion(
            "短语三",
            |prev_nonce| prev_nonce == n2,
            || ClipboardSnapshot::from_plain_text("WRONG_PHRASE_2"),
        );
        assert!(inherited);
        hs2.on_paste_dispatched("r3", n3, 1510, inherited);
        let action = hs2.poll_restore(1510 + 1200, |expected| expected == n3);
        match action {
            HandshakeRestoreAction::RestoreSnapshot {
                snapshot,
                expected_paste_seq,
                inherited_original,
            } => {
                assert!(inherited_original);
                assert_eq!(expected_paste_seq, n3);
                assert_eq!(snapshot.plain_text, "USER_S0_2");
            }
            other => panic!("expected RestoreSnapshot with S0, got {other:?}"),
        }

        // 5. 外部 Ctrl+C 触发 WM_DESTROYCLIPBOARD -> 即刻中止挂起还原
        let mut hs3 = DeferredClipboardHandshake::new();
        let (n4, _) = hs3.begin_deferred_expansion(
            "短语四",
            |_| false,
            || ClipboardSnapshot::from_plain_text("OLD_S0"),
        );
        hs3.on_paste_dispatched("r4", n4, 2000, false);
        assert!(hs3.on_wm_destroy_clipboard());
        assert_eq!(
            hs3.poll_restore(3500, |_| true),
            HandshakeRestoreAction::Cancelled(RestoreCancelReason::ExternalClipboardOverwrite)
        );
    }

    #[test]
    fn feature_module_registers_text_expander_rpc_and_coexisting_whitelist_rules() {
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(TextExpanderModule::default()))
            .expect("text_expander module registration ok");

        let core_ids: Vec<&str> = reg
            .descriptors_in_domain(FaultDomain::CoreHost)
            .into_iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(core_ids, vec!["text_expander"]);

        let add1 = reg.dispatch_rpc(&RpcRequest {
            method: "textExpander.upsertRule".to_string(),
            trace_id: "te-1".to_string(),
            payload: json!({
                "trigger": ";hello",
                "replacement": "Hello $|World",
                "appScopeMode": "whitelist",
                "apps": ["code.exe"]
            }),
        });
        assert!(add1.ok);
        assert_eq!(add1.data.unwrap()["success"], true);

        let add2 = reg.dispatch_rpc(&RpcRequest {
            method: "textExpander.upsertRule".to_string(),
            trace_id: "te-2".to_string(),
            payload: json!({
                "trigger": ";hello",
                "replacement": "Hi from Chrome",
                "appScopeMode": "whitelist",
                "apps": ["chrome.exe"]
            }),
        });
        assert!(add2.ok);
        assert_eq!(add2.data.unwrap()["success"], true);

        // 同应用冲突必须被拦截
        let conflict = reg.dispatch_rpc(&RpcRequest {
            method: "textExpander.upsertRule".to_string(),
            trace_id: "te-3".to_string(),
            payload: json!({
                "trigger": ";hello",
                "replacement": "Duplicate in Code",
                "appScopeMode": "whitelist",
                "apps": ["CODE"]
            }),
        });
        assert!(conflict.ok);
        assert_eq!(conflict.data.unwrap()["error"], "duplicate_trigger");

        let test_resp = reg.dispatch_rpc(&RpcRequest {
            method: "textExpander.testRule".to_string(),
            trace_id: "te-4".to_string(),
            payload: json!({
                "trigger": ";fn",
                "replacement": "fn $|()",
                "sampleInput": ";fn"
            }),
        });
        assert!(test_resp.ok);
        let td = test_resp.data.unwrap();
        assert_eq!(td["matched"], true);
        assert_eq!(td["output"], "fn ()");
        assert_eq!(td["moveLeftSteps"], 2);
    }

    #[test]
    fn case_sensitivity_delimiter_trigger_backspace_and_regex_captures() {
        let mut matcher = TextExpanderMatcher::new();
        matcher.set_rules(vec![
            TextExpanderRule {
                id: "case-exact".to_string(),
                trigger: ";ID".to_string(),
                replacement: "UPPER-ID".to_string(),
                mode: TriggerMode::Immediate,
                case_sensitive: true,
                ..Default::default()
            },
            TextExpanderRule {
                id: "delim-word".to_string(),
                trigger: "brb".to_string(),
                replacement: "be right back".to_string(),
                mode: TriggerMode::Delimiter,
                case_sensitive: false,
                keep_delimiter: true,
                ..Default::default()
            },
            TextExpanderRule {
                id: "regex-days".to_string(),
                trigger: r";in(\d+)d".to_string(),
                replacement: "due={{date+$1d:YYYY-MM-DD}} (days={{arg1}})".to_string(),
                mode: TriggerMode::Delimiter,
                match_mode: MatchMode::Regex,
                keep_delimiter: false,
                ..Default::default()
            },
        ]);
        let settings = TextExpanderSettings::default();

        // 1. 大小写敏感规则：小写 ;id 不命中，大写 ;ID 命中
        assert!(type_str(&mut matcher, ";id", "notepad.exe", &settings).is_none());
        matcher.clear();
        let hit_upper = type_str(&mut matcher, ";ID", "notepad.exe", &settings).unwrap();
        assert_eq!(hit_upper.rule.id, "case-exact");

        // 2. 分隔符触发 + 退格修正输入缓冲：输入 "brx" 退格改 "b" 再输入空格才触发
        matcher.clear();
        assert!(matcher.push_char_with_policy('b', "notepad.exe", &settings).is_none());
        assert!(matcher.push_char_with_policy('r', "notepad.exe", &settings).is_none());
        assert!(matcher.push_char_with_policy('x', "notepad.exe", &settings).is_none());
        matcher.backspace();
        assert!(matcher.push_char_with_policy('B', "notepad.exe", &settings).is_none());
        let hit_delim = matcher
            .push_char_with_policy(' ', "notepad.exe", &settings)
            .expect("space delimiter should fire brb");
        assert_eq!(hit_delim.rule.id, "delim-word");
        assert_eq!(hit_delim.delimiter_char, Some(' '));

        // 3. 正则捕获组 {{arg1}} 与动态偏移 {{date+$1d}}
        matcher.clear();
        let hit_re = type_str(&mut matcher, ";in10d ", "notepad.exe", &settings).unwrap();
        assert_eq!(hit_re.rule.id, "regex-days");
        assert_eq!(hit_re.captures, vec!["10".to_string()]);
        let ctx = TemplateExpansionContext {
            now: LocalDateTime {
                year: 2026,
                month: 10,
                day: 20,
                hour: 9,
                minute: 0,
                second: 0,
                weekday: -1,
                unix_seconds: 1_792_486_800,
            },
            matched_text: &hit_re.matched_text,
            captures: &hit_re.captures,
            ..Default::default()
        };
        let rendered = expand_template_with_context(&hit_re.rule.replacement, &ctx);
        assert_eq!(rendered.text, "due=2026-10-30 (days=10)");
    }

    #[test]
    fn issue_522_boundary_449ms_450ms_720ms_1200ms_and_stale_nonce_abort() {
        // 450ms 最小驻留下限边界：t=1000 派发，1020ms 消费 -> 449ms 时仍等待，450ms 准时放行
        let mut hs = DeferredClipboardHandshake::new();
        let (nonce, _) = hs.begin_deferred_expansion(
            "扩展文本",
            |_| false,
            || ClipboardSnapshot::from_plain_text("ORIG"),
        );
        hs.on_paste_dispatched("rule-bound", nonce, 1000, false);
        assert_eq!(
            hs.on_wm_render_format(constants::CF_UNICODETEXT_ID, 1020),
            Some("扩展文本".to_string())
        );
        assert_eq!(hs.schedule().target_restore_deadline_ms, 1450);
        assert_eq!(
            hs.poll_restore(1449, |_| true),
            HandshakeRestoreAction::Wait { remaining_ms: 1 }
        );
        assert!(matches!(
            hs.poll_restore(1450, |exp| exp == nonce),
            HandshakeRestoreAction::RestoreSnapshot { .. }
        ));

        // 消费较晚（t=1500）：触发消费后 +220ms = 1720ms 宽限
        assert_eq!(compute_target_restore_deadline_ms(1000, true, 1500), 1720);

        // 若外部已改写剪贴板（Nonce 校验返回 false），即便到期也绝不回写旧快照污染用户剪贴板
        let mut hs_stale = DeferredClipboardHandshake::new();
        let (nonce2, _) = hs_stale.begin_deferred_expansion(
            "短语",
            |_| false,
            || ClipboardSnapshot::from_plain_text("STALE_S0"),
        );
        hs_stale.on_paste_dispatched("rule-stale", nonce2, 3000, false);
        assert_eq!(
            hs_stale.poll_restore(4200, |_| false),
            HandshakeRestoreAction::Cancelled(RestoreCancelReason::NonceMismatchAtRestore)
        );
    }

    #[test]
    fn optional_t3k_lua_no_default_features_pure_rust_symbols() {
        // 保障默认关闭 lua-runtime 时（ARM64 交叉编译配置）t3k-lua 纯 Rust 权限与脚本哈希契约完好
        let script = "return 'hello-' .. t3k.version";
        let h1 = t3k_lua::compute_fnv1a_64(script);
        let h2 = t3k_lua::compute_fnv1a_64(script);
        assert_eq!(h1, h2);
        assert_ne!(h1, 0);
    }
}
