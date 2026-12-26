//! `t3k-actions` — 60+ 项内置命令总线、`#435` CloseTab 策略、4 段式动作流状态机、超级面板与智能滚动。

pub mod builtin_bus;
pub mod constants;
pub mod module;
pub mod pipeline;
pub mod smart_scroll;
pub mod text_transforms;

pub use builtin_bus::{
    BUILTIN_COMMAND_CATALOG, BuiltinCommand, BuiltinCommandBus, BuiltinCommandHandler,
    BuiltinCommandMeta, CloseTabFallbackPolicy, CommandDispatchOutcome, CommandExecutionContext,
    FnCommandHandler, ScreenRectPx, build_web_search_url, is_known_multi_tab_window,
    is_non_tabbed_single_window_host_class_name, is_system_desktop_or_shell_class_name,
    is_tools3000_ui_class_name, normalize_spatial_capture_rect,
    should_close_window_for_close_tab_action, should_play_volume_feedback_sound,
};
pub use constants::{ACTIONS_MODULE_ID, RECOMMENDED_MOUSE_DRAG_TRIGGERS};
pub use module::ActionsFeatureModule;
pub use pipeline::{
    ActionContextKind, ActionPipelineEngine, DetectedContextSnapshot, PipelineExecutionResult,
    PipelineStage, RecommendedActionChip, SUPER_PANEL_BUILTIN_CATALOG, StepExecutionTrace,
    SuperPanelBuiltinSpec, WorkflowCondition, WorkflowDefinition, classify_context,
    is_app_allowed_for_workflow, normalize_mouse_drag_trigger,
    resolve_super_panel_builtin_action_id,
};
pub use smart_scroll::{
    ScrollTargetStrategy, SmartScrollAction, SmartScrollController, SmartScrollProbe,
    classify_scroll_target_strategy, should_use_browser_wheel_pulse_fallback,
};
pub use text_transforms::{
    apply_wrap_template, base64_decode, base64_encode, clean_pdf_newlines,
    compute_word_count_summary, dedupe_lines, extract_urls, interpolate_variables,
    looks_like_code_or_json, looks_like_url, normalize_spaces, sort_lines, strip_markdown,
    to_camel_case, to_constant_case, to_kebab_case, to_pascal_case, to_snake_case,
    url_decode_utf8, url_encode_utf8,
};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use serde_json::json;
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn builtin_command_bus_covers_60_plus_commands_and_issue_435_close_tab_policy() {
        // 至少 60 项活跃内置命令（总槽位 63，其中 62 项活跃 + 1 项已退役占位）
        let active_count = BUILTIN_COMMAND_CATALOG.iter().filter(|m| m.active).count();
        assert!(active_count >= 60);
        for (idx, meta) in BUILTIN_COMMAND_CATALOG.iter().enumerate() {
            assert_eq!(meta.index as usize, idx);
            let cmd = BuiltinCommand::from_index(meta.index).expect("valid index");
            assert_eq!(BuiltinCommand::from_code(meta.code), Some(cmd));
        }

        // #435 CloseTab 策略：系统外壳严禁关窗
        assert!(!should_close_window_for_close_tab_action(
            "Progman",
            CloseTabFallbackPolicy::SmartClose,
            "explorer.exe"
        ));
        assert!(!should_close_window_for_close_tab_action(
            "Shell_TrayWnd",
            CloseTabFallbackPolicy::SmartClose,
            "explorer.exe"
        ));
        // Tools3000 自身原生无标签窗与已知单窗宿主始终升格关窗
        assert!(should_close_window_for_close_tab_action(
            "Tools3000_SettingsWindow",
            CloseTabFallbackPolicy::Passthrough,
            "Tools3000.exe"
        ));
        assert!(should_close_window_for_close_tab_action(
            "WeChatMainWndForPC",
            CloseTabFallbackPolicy::Passthrough,
            "WeChat.exe"
        ));
        // Passthrough 默认对普通窗透传 Ctrl+W
        assert!(!should_close_window_for_close_tab_action(
            "CalcFrame",
            CloseTabFallbackPolicy::Passthrough,
            "calc.exe"
        ));
        // SmartClose：浏览器/IDE 多标签透传 Ctrl+W，非多标签普通窗直接升格关窗
        assert!(!should_close_window_for_close_tab_action(
            "Chrome_WidgetWin_1",
            CloseTabFallbackPolicy::SmartClose,
            "chrome.exe"
        ));
        assert!(should_close_window_for_close_tab_action(
            "Chrome_WidgetWin_1",
            CloseTabFallbackPolicy::SmartClose,
            "cloudmusic.exe"
        ));
        assert!(!should_close_window_for_close_tab_action(
            "CabinetWClass",
            CloseTabFallbackPolicy::SmartClose,
            "explorer.exe"
        ));

        // 总线策略分发与 panic 零连坐隔离
        let bus = BuiltinCommandBus::new();
        bus.register_fn(BuiltinCommand::ToggleTopmost, |_| Ok("pinned".to_string()));
        bus.register_fn(BuiltinCommand::VolumeUp, |_| panic!("boom"));

        let blocked = bus.execute(
            BuiltinCommand::ToggleTopmost,
            &CommandExecutionContext {
                target_class_name: "Shell_TrayWnd".to_string(),
                ..Default::default()
            },
        );
        assert!(!blocked.dispatched);
        assert_eq!(blocked.note, "blocked_protected_system_shell");

        let panic_isolated = bus.execute(
            BuiltinCommand::VolumeUp,
            &CommandExecutionContext::default(),
        );
        assert!(!panic_isolated.dispatched);
        assert_eq!(panic_isolated.note, "handler_panicked");
    }

    #[test]
    fn four_stage_action_pipeline_condition_interpolation_steps_and_error_abort() {
        let store = Arc::new(ConfigStore::new());
        let engine = ActionPipelineEngine::new(store);

        let mut vars = HashMap::new();
        vars.insert("prefix".to_string(), "T3K".to_string());
        let wf = WorkflowDefinition {
            id: "workflow.dev_tag".to_string(),
            name: "开发标识生成".to_string(),
            enabled: true,
            input_source: "selected_text".to_string(),
            condition: WorkflowCondition::NonEmpty,
            steps: vec![
                "trim_text".to_string(),
                "to_snake_case".to_string(),
                "wrap_template".to_string(),
            ],
            output_action: "copy_clipboard".to_string(),
            step_replacement: "[{{prefix}}:{{process}}] {{text}}".to_string(),
            variables: vars,
            ..Default::default()
        };

        let ctx = DetectedContextSnapshot {
            selected_text: "  HelloWorldAPI  ".to_string(),
            foreground_process: "Code.exe".to_string(),
            ..Default::default()
        };

        let ok_res = engine.execute_four_stage_pipeline(&wf, &ctx, None);
        assert!(ok_res.success);
        assert_eq!(ok_res.stage_reached, Some(PipelineStage::Completed));
        assert_eq!(ok_res.output, "[T3K:Code.exe] hello_world_api");
        assert_eq!(ok_res.step_traces.len(), 3);

        // 条件不满足跳过（空输入）
        let skipped = engine.execute_four_stage_pipeline(&wf, &ctx, Some("   "));
        assert!(!skipped.success);
        assert!(skipped.skipped_by_condition);
        assert_eq!(skipped.error, "condition_not_met");

        // 步骤出错立即中止后续步骤（fail-fast）
        let failing_wf = WorkflowDefinition {
            id: "workflow.fail_fast".to_string(),
            name: "错误中止".to_string(),
            steps: vec![
                "trim_text".to_string(),
                "json_format".to_string(),
                "to_uppercase".to_string(),
            ],
            ..Default::default()
        };
        let failed = engine.execute_four_stage_pipeline(&failing_wf, &ctx, Some("not-json"));
        assert!(!failed.success);
        assert!(failed.aborted_on_error);
        assert_eq!(failed.failed_step, "json_format");
        assert_eq!(failed.step_traces.len(), 2);

        // 裸左键/裸右键拖拽触发器硬拦截
        assert_eq!(normalize_mouse_drag_trigger("left"), "");
        assert_eq!(normalize_mouse_drag_trigger("right"), "");
        assert_eq!(normalize_mouse_drag_trigger("ALT+Left"), "alt+left");
        assert_eq!(normalize_mouse_drag_trigger("middle"), "middle");
    }

    #[test]
    fn super_panel_context_recommendations_and_smart_scroll_strategy() {
        let store = Arc::new(ConfigStore::new());
        let engine = ActionPipelineEngine::new(store);

        let url_ctx = DetectedContextSnapshot {
            selected_text: "https://github.com/yuan278501381/Tools3000".to_string(),
            ..Default::default()
        };
        assert_eq!(classify_context(&url_ctx), ActionContextKind::UrlText);
        let chips = engine.build_recommended_actions(&url_ctx, true, "");
        assert_eq!(chips[0].action_id, "builtin.open_url");

        // SmartScrollController 三层策略与 #189 浏览器地址栏避让
        let scroller = SmartScrollController::new();
        let browser_wheel = scroller.decide(&SmartScrollProbe {
            exe_name: "msedge.exe".to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            window_title: "GitHub - Tools3000".to_string(),
            to_top: true,
            prefer_foreground_window: false,
            focus_in_browser_chrome: true,
            cursor_over_web_content: true,
            ..Default::default()
        });
        assert!(matches!(
            browser_wheel,
            SmartScrollAction::BrowserWheelPulse { steps: 24, .. }
        ));

        let doc_ctrl_end = scroller.decide(&SmartScrollProbe {
            exe_name: "Code.exe".to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            to_top: false,
            ..Default::default()
        });
        assert_eq!(
            doc_ctrl_end,
            SmartScrollAction::KeyCombo {
                use_ctrl: true,
                virtual_key: "VK_END",
                strategy: ScrollTargetStrategy::DocumentCtrlHome,
            }
        );

        let shell_blocked = scroller.decide(&SmartScrollProbe {
            class_name: "Shell_TrayWnd".to_string(),
            ..Default::default()
        });
        assert_eq!(shell_blocked, SmartScrollAction::BlockedSystemShell);
    }

    #[test]
    fn feature_module_registers_workflow_and_superpanel_rpcs_lazily() {
        let store = Arc::new(ConfigStore::new());
        let bus = Arc::new(BuiltinCommandBus::new());
        let pipe = Arc::new(ActionPipelineEngine::new(store));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(ActionsFeatureModule::new(bus, pipe)))
            .unwrap();

        assert_eq!(
            reg.state_of(ACTIONS_MODULE_ID),
            Some(ModuleState::Registered)
        );
        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.dryRun".to_string(),
            trace_id: "trace-act-1".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "sampleInput": "Hello\nworld   Rust"
            }),
        });
        assert!(resp.ok);
        assert_eq!(reg.state_of(ACTIONS_MODULE_ID), Some(ModuleState::Active));
        assert_eq!(resp.data.unwrap()["output"], json!("Hello world Rust"));

        let sp = reg.dispatch_rpc(&RpcRequest {
            method: "superpanel.listBuiltins".to_string(),
            trace_id: "trace-act-2".to_string(),
            payload: json!({}),
        });
        assert!(sp.ok);
        assert!(sp.data.unwrap()["total"].as_u64().unwrap() >= 60);
    }
}
