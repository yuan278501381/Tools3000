//! `ActionsFeatureModule` 实现 `t3k-extension-sdk::FeatureModule` 并注册 `workflow.*` 与 `superpanel.*` RPC。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::builtin_bus::{
    BUILTIN_COMMAND_CATALOG, BuiltinCommand, BuiltinCommandBus, CommandExecutionContext,
};
use crate::constants::ACTIONS_MODULE_ID;
use crate::pipeline::{
    ActionPipelineEngine, DetectedContextSnapshot, resolve_super_panel_builtin_action_id,
    workflow_from_json, workflow_to_json,
};
use crate::smart_scroll::{SmartScrollController, SmartScrollProbe};

/// L3 高危动作流外部/CLI/MCP 审批校验回调类型。
///
/// 参数依次为 `(workflow_id, rpc_payload)`；校验不通过时返回错误信息（如 `E_APPROVAL_REQUIRED: ...`）。
pub type L3ApprovalVerifier = Arc<dyn Fn(&str, &Value) -> Result<(), String> + Send + Sync>;

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`）。
pub struct ActionsFeatureModule {
    bus: Arc<BuiltinCommandBus>,
    pipeline: Arc<ActionPipelineEngine>,
    scroller: Arc<SmartScrollController>,
    l3_approval_verifier: Arc<Mutex<Option<L3ApprovalVerifier>>>,
}

impl ActionsFeatureModule {
    pub fn new(bus: Arc<BuiltinCommandBus>, pipeline: Arc<ActionPipelineEngine>) -> Self {
        Self {
            bus,
            pipeline,
            scroller: Arc::new(SmartScrollController::new()),
            l3_approval_verifier: Arc::new(Mutex::new(None)),
        }
    }

    /// 链式配置 L3 动作流审批校验回调（供 P1 主宿主绑定 `l3_approval_queue()`）。
    pub fn with_l3_approval_verifier(self, verifier: L3ApprovalVerifier) -> Self {
        *self
            .l3_approval_verifier
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(verifier);
        self
    }

    /// 动态设置或替换 L3 动作流审批校验回调。
    pub fn set_l3_approval_verifier(&self, verifier: Option<L3ApprovalVerifier>) {
        *self
            .l3_approval_verifier
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = verifier;
    }

    pub fn bus(&self) -> &Arc<BuiltinCommandBus> {
        &self.bus
    }

    pub fn pipeline(&self) -> &Arc<ActionPipelineEngine> {
        &self.pipeline
    }
}

impl FeatureModule for ActionsFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: ACTIONS_MODULE_ID.to_string(),
            i18n_namespace: "workflows".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: "/workflows".to_string(),
                    schema_version: 2,
                    defaults: json!({ "items": [] }),
                },
                ConfigSectionSpec {
                    section_pointer: "/superPanel".to_string(),
                    schema_version: 1,
                    defaults: json!({ "hiddenBuiltinIds": [] }),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = ACTIONS_MODULE_ID;

        // ── workflow.* RPC ───────────────────────────────────────────────────
        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "workflow.getAll", move |_req| {
            Ok(pipe.build_catalog_json())
        })?;

        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "workflow.save", move |req| {
            let wf = workflow_from_json(&req.payload);
            let saved = pipe
                .save_user_workflow(wf)
                .map_err(|e| RpcError::new("SAVE_WORKFLOW_FAILED", e))?;
            Ok(json!({ "success": true, "workflow": workflow_to_json(&saved) }))
        })?;

        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "workflow.delete", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing workflow id"))?;
            let removed = pipe
                .delete_user_workflow(id)
                .map_err(|e| RpcError::new("DELETE_FAILED", e))?;
            Ok(json!({ "success": removed }))
        })?;

        let pipe = Arc::clone(&self.pipeline);
        let verifier = Arc::clone(&self.l3_approval_verifier);
        router.register_fn(owner, "workflow.execute", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing workflow id"))?;

            let external_channel = req
                .payload
                .get("externalChannel")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let require_approval = req
                .payload
                .get("requireApproval")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if external_channel || require_approval {
                let approved_draft_id = req
                    .payload
                    .get("approvedDraftId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                if approved_draft_id.is_none() {
                    return Err(RpcError::new(
                        "E_APPROVAL_REQUIRED",
                        "E_APPROVAL_REQUIRED: missing 'approvedDraftId' for external or approval-gated workflow execution",
                    ));
                }
                let verify_opt = verifier
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let Some(verify_fn) = verify_opt else {
                    return Err(RpcError::new(
                        "E_APPROVAL_REQUIRED",
                        "E_APPROVAL_REQUIRED: no L3 approval verifier configured",
                    ));
                };
                if let Err(err) = verify_fn(id, &req.payload) {
                    let msg = if err.starts_with("E_APPROVAL_REQUIRED") {
                        err
                    } else {
                        format!("E_APPROVAL_REQUIRED: {err}")
                    };
                    return Err(RpcError::new("E_APPROVAL_REQUIRED", msg));
                }
            }

            let wf = pipe
                .find_workflow_by_id(id)
                .ok_or_else(|| RpcError::new("WORKFLOW_NOT_FOUND", id))?;
            let ctx: DetectedContextSnapshot = req
                .payload
                .get("context")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let input_override = req.payload.get("input").and_then(Value::as_str);
            let res = pipe.execute_four_stage_pipeline(&wf, &ctx, input_override);
            serde_json::to_value(res).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "workflow.dryRun", move |req| {
            let has_draft = req.payload.as_object().is_some_and(|o| {
                [
                    "steps",
                    "workflow",
                    "luaScript",
                    "externalScript",
                    "externalInterpreter",
                    "externalInterpreterPath",
                    "externalScriptPath",
                    "externalScriptBody",
                    "externalScriptCode",
                    "externalTimeoutMs",
                    "stepPattern",
                    "stepReplacement",
                ]
                .iter()
                .any(|k| o.contains_key(*k))
            });
            let mut wf = if has_draft {
                let mut base = req
                    .payload
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(|id| pipe.find_workflow_by_id(id))
                    .unwrap_or_default();
                if let Some(wf_val) = req.payload.get("workflow") {
                    base = workflow_from_json(wf_val);
                } else {
                    let parsed = workflow_from_json(&req.payload);
                    if !parsed.id.is_empty() {
                        base.id = parsed.id;
                    }
                    if !parsed.name.is_empty() {
                        base.name = parsed.name;
                    }
                    if req.payload.get("input").is_some() || req.payload.get("inputSource").is_some()
                    {
                        base.input_source = parsed.input_source;
                    }
                    if req.payload.get("output").is_some()
                        || req.payload.get("outputAction").is_some()
                    {
                        base.output_action = parsed.output_action;
                    }
                    if req.payload.get("steps").is_some() {
                        base.steps = parsed.steps;
                    }
                    if req.payload.get("targetLang").is_some() {
                        base.target_lang = parsed.target_lang;
                    }
                    if req.payload.get("category").is_some() {
                        base.category = parsed.category;
                    }
                    if req.payload.get("luaScript").is_some() {
                        base.lua_script = parsed.lua_script;
                    }
                    if req.payload.get("stepPattern").is_some() {
                        base.step_pattern = parsed.step_pattern;
                    }
                    if req.payload.get("stepReplacement").is_some() {
                        base.step_replacement = parsed.step_replacement;
                    }
                    if req.payload.get("externalScript").is_some()
                        || req.payload.get("externalInterpreter").is_some()
                        || req.payload.get("externalInterpreterPath").is_some()
                        || req.payload.get("externalScriptPath").is_some()
                        || req.payload.get("externalScriptBody").is_some()
                        || req.payload.get("externalScriptCode").is_some()
                        || req.payload.get("externalTimeoutMs").is_some()
                    {
                        base.external_script = parsed.external_script;
                        base.external_interpreter_path = parsed.external_interpreter_path;
                    }
                }
                if base.id.is_empty() {
                    base.id = "draft".to_string();
                }
                base
            } else if let Some(id) = req.payload.get("id").and_then(Value::as_str) {
                pipe.find_workflow_by_id(id)
                    .ok_or_else(|| RpcError::new("WORKFLOW_NOT_FOUND", id))?
            } else {
                workflow_from_json(&req.payload)
            };
            wf.enabled = true;
            let sample = req
                .payload
                .get("sampleInput")
                .or_else(|| req.payload.get("sampleText"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let ctx: DetectedContextSnapshot = req
                .payload
                .get("context")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let res = pipe.execute_four_stage_pipeline_with_options(&wf, &ctx, Some(sample), true);
            serde_json::to_value(res).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "workflow.setSuperPanelBuiltins", move |req| {
            let hidden: Vec<String> = req
                .payload
                .get("hiddenBuiltinIds")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            pipe.set_super_panel_hidden_builtin_ids(&hidden)
                .map_err(|e| RpcError::new("CONFIG_ERROR", e))?;
            let is_zh = req
                .payload
                .get("isChineseUi")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            Ok(json!({
                "success": true,
                "hiddenBuiltinIds": pipe.get_super_panel_hidden_builtin_ids(),
                "superPanelBuiltins": pipe.build_super_panel_builtins_json(is_zh),
            }))
        })?;

        // ── superpanel.* RPC ─────────────────────────────────────────────────
        let pipe = Arc::clone(&self.pipeline);
        router.register_fn(owner, "superpanel.recommend", move |req| {
            let ctx: DetectedContextSnapshot = req
                .payload
                .get("context")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let is_zh = req
                .payload
                .get("isChineseUi")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let query = req
                .payload
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Ok(pipe.build_super_panel_payload(&ctx, is_zh, query))
        })?;

        router.register_fn(owner, "superpanel.resolveAction", |req| {
            let raw_id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            Ok(json!({
                "actionId": resolve_super_panel_builtin_action_id(raw_id),
            }))
        })?;

        let bus = Arc::clone(&self.bus);
        router.register_fn(owner, "superpanel.executeBuiltin", move |req| {
            let cmd = if let Some(idx) = req.payload.get("commandIndex").and_then(Value::as_u64) {
                BuiltinCommand::from_index(idx as u16)
            } else if let Some(code) = req.payload.get("commandCode").and_then(Value::as_str) {
                BuiltinCommand::from_code(code)
            } else {
                None
            }
            .ok_or_else(|| RpcError::new("UNKNOWN_COMMAND", "invalid builtin command"))?;

            let ctx: CommandExecutionContext = req
                .payload
                .get("context")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let outcome = bus.execute(cmd, &ctx);
            serde_json::to_value(outcome)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        router.register_fn(owner, "superpanel.listBuiltins", |_req| {
            Ok(json!({
                "total": BUILTIN_COMMAND_CATALOG.len(),
                "commands": BUILTIN_COMMAND_CATALOG,
            }))
        })?;

        let scroller = Arc::clone(&self.scroller);
        router.register_fn(owner, "superpanel.smartScrollPlan", move |req| {
            let probe: SmartScrollProbe = serde_json::from_value(req.payload.clone())
                .map_err(|e| RpcError::new("INVALID_PROBE", e.to_string()))?;
            let action = scroller.decide(&probe);
            serde_json::to_value(action)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-actions 模块已按需惰性激活");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    use super::*;

    fn make_registry_with_verifier(
        verifier: Option<L3ApprovalVerifier>,
    ) -> (ModuleRegistry, Arc<ActionPipelineEngine>) {
        let store = Arc::new(ConfigStore::new());
        let bus = Arc::new(BuiltinCommandBus::new());
        let pipe = Arc::new(ActionPipelineEngine::new(store));
        let mut module = ActionsFeatureModule::new(bus, Arc::clone(&pipe));
        if let Some(v) = verifier {
            module = module.with_l3_approval_verifier(v);
        }
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();
        (reg, pipe)
    }

    #[test]
    fn workflow_execute_rejects_unapproved_external_and_allows_verified_draft() {
        let approved_flag = Arc::new(AtomicBool::new(false));
        let flag_for_verifier = Arc::clone(&approved_flag);
        let verifier: L3ApprovalVerifier = Arc::new(move |wf_id, payload| {
            let draft_id = payload
                .get("approvedDraftId")
                .and_then(Value::as_str)
                .unwrap_or("");
            if wf_id == "preset.clean_copy"
                && draft_id == "draft-ok-1"
                && flag_for_verifier.load(Ordering::Acquire)
            {
                Ok(())
            } else {
                Err("draft not approved by human operator".to_string())
            }
        });

        let (mut reg, _pipe) = make_registry_with_verifier(Some(verifier));

        // 1. 外部通道未携带 approvedDraftId -> 拒绝并返回 E_APPROVAL_REQUIRED
        let missing_draft = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-1".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "externalChannel": true,
                "input": "Hello\nworld"
            }),
        });
        assert!(!missing_draft.ok);
        let err = missing_draft.error.expect("expected error");
        assert_eq!(err.code, "E_APPROVAL_REQUIRED");
        assert!(err.message.contains("E_APPROVAL_REQUIRED"));

        // 2. 携带未批准 draftId -> 回调校验拒绝
        let unapproved = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-2".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "externalChannel": true,
                "approvedDraftId": "draft-ok-1",
                "input": "Hello\nworld"
            }),
        });
        assert!(!unapproved.ok);
        assert_eq!(unapproved.error.unwrap().code, "E_APPROVAL_REQUIRED");

        // 3. 人类批准后，externalChannel 与 requireApproval 均放行执行
        approved_flag.store(true, Ordering::Release);
        let approved_ext = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-3".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "externalChannel": true,
                "approvedDraftId": "draft-ok-1",
                "input": "Hello\nworld   Rust"
            }),
        });
        assert!(approved_ext.ok);
        assert_eq!(
            approved_ext.data.unwrap()["output"],
            json!("Hello world Rust")
        );

        let approved_req = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-4".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "requireApproval": true,
                "approvedDraftId": "draft-ok-1",
                "input": "Line1\nLine2"
            }),
        });
        assert!(approved_req.ok);

        // 4. 内部 GUI 直调（无 externalChannel 与 requireApproval）保持向后兼容
        let internal_gui = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-5".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "input": "GUI\nCall"
            }),
        });
        assert!(internal_gui.ok);
    }

    #[test]
    fn workflow_execute_fails_closed_when_external_has_no_verifier_configured() {
        let (mut reg, _pipe) = make_registry_with_verifier(None);
        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-no-verifier".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "externalChannel": true,
                "approvedDraftId": "draft-fake",
                "input": "hello"
            }),
        });
        assert!(!resp.ok);
        assert_eq!(resp.error.unwrap().code, "E_APPROVAL_REQUIRED");
    }
}
