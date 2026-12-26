//! `ActionsFeatureModule` 实现 `t3k-extension-sdk::FeatureModule` 并注册 `workflow.*` 与 `superpanel.*` RPC。

use std::sync::Arc;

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
    ActionPipelineEngine, DetectedContextSnapshot, WorkflowDefinition,
    resolve_super_panel_builtin_action_id,
};
use crate::smart_scroll::{SmartScrollController, SmartScrollProbe};

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`）。
pub struct ActionsFeatureModule {
    bus: Arc<BuiltinCommandBus>,
    pipeline: Arc<ActionPipelineEngine>,
    scroller: Arc<SmartScrollController>,
}

impl ActionsFeatureModule {
    pub fn new(bus: Arc<BuiltinCommandBus>, pipeline: Arc<ActionPipelineEngine>) -> Self {
        Self {
            bus,
            pipeline,
            scroller: Arc::new(SmartScrollController::new()),
        }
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
            let wf: WorkflowDefinition = serde_json::from_value(req.payload.clone())
                .map_err(|e| RpcError::new("INVALID_WORKFLOW", e.to_string()))?;
            let saved = pipe
                .save_user_workflow(wf)
                .map_err(|e| RpcError::new("SAVE_WORKFLOW_FAILED", e))?;
            Ok(json!({ "success": true, "workflow": saved }))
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
        router.register_fn(owner, "workflow.execute", move |req| {
            let id = req
                .payload
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing workflow id"))?;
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
            let wf: WorkflowDefinition = if let Some(wf_val) = req.payload.get("workflow") {
                serde_json::from_value(wf_val.clone())
                    .map_err(|e| RpcError::new("INVALID_WORKFLOW", e.to_string()))?
            } else if let Some(id) = req.payload.get("id").and_then(Value::as_str) {
                pipe.find_workflow_by_id(id)
                    .ok_or_else(|| RpcError::new("WORKFLOW_NOT_FOUND", id))?
            } else {
                serde_json::from_value(req.payload.clone())
                    .map_err(|e| RpcError::new("INVALID_WORKFLOW", e.to_string()))?
            };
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
            let res = pipe.execute_four_stage_pipeline(&wf, &ctx, Some(sample));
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
            Ok(json!({
                "success": true,
                "hiddenBuiltinIds": pipe.get_super_panel_hidden_builtin_ids(),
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
