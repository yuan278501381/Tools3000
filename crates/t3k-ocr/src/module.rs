//! `t3k-ocr` 的 OCP `FeatureModule` 扩展接入层。
//!
//! 严格遵循方案 A+ 故障域物理隔离红线：
//! - 声明 `FaultDomain::OnDemandMediaWorker` + `ActivationPolicy::OnDemandWorker`；
//! - 注册 `ocr.*` 与 `translate.*` 策略表 RPC 路由；
//! - `on_activate` 绝不预载任何 `onnxruntime.dll` 或 WinRT OCR 运行时，保障冷启 0 预载。

use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};

use crate::engines::winrt_ocr::plan_windows_ocr_scaling;
use crate::ipc::protocol::{
    compute_ocr_worker_idle_schedule, resolve_adaptive_ocr_worker_idle_seconds,
    resolve_adaptive_ocr_worker_soft_trim_seconds, resolve_effective_ocr_worker_idle_seconds,
};
use crate::policy::compute::{
    DBNET_DET_BUCKETS, SVTR_DML_REC_BUCKETS, normalize_compute_backend, select_det_canvas_bucket,
};
use crate::policy::geometry::OcrPresentationPolicy;
use crate::policy::table::reconstruct_table;
use crate::policy::translate_policy::{
    SUPPORTED_PROFILE_KINDS, TranslationProfile, TranslationSettings,
    build_isolated_settings_for_profile, resolve_multi_engine_effective_target_language,
    sanitize_compare_engines, serialize_profiles_for_ui_json,
};
use crate::types::OcrResult;

pub const OCR_MODULE_ID: &str = "ocr_translate";

/// OCR 与多引擎翻译功能模块（接入 `t3k_extension_sdk::ModuleRegistry`）。
#[derive(Debug, Default)]
pub struct OcrTranslateModule;

impl OcrTranslateModule {
    pub const fn new() -> Self {
        Self
    }
}

impl FeatureModule for OcrTranslateModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: OCR_MODULE_ID.to_string(),
            i18n_namespace: "ocr".to_string(),
            fault_domain: FaultDomain::OnDemandMediaWorker,
            activation_policy: ActivationPolicy::OnDemandWorker,
            hotkeys: vec![
                HotkeySpec {
                    action_id: "ocr.capture".to_string(),
                    default_shortcut: "Alt+Shift+O".to_string(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "translate.capture".to_string(),
                    default_shortcut: "Alt+Shift+T".to_string(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "translate.quickWindow".to_string(),
                    default_shortcut: "Alt+Shift+Q".to_string(),
                    allow_in_fullscreen_default: false,
                },
            ],
            config_sections: vec![
                ConfigSectionSpec {
                    section_pointer: "/ocr".to_string(),
                    schema_version: 1,
                    defaults: json!({
                        "engine": "auto",
                        "modelTier": "mobile",
                        "scriptMode": "auto",
                        "language": "auto",
                        "safeCpuMode": false,
                        "capturePresentation": "workbench",
                        "lineBreakMode": "preserve",
                        "computeBackend": "auto",
                        "workerIdleMinutes": -1,
                        "rememberResultWindowSize": true,
                        "resultWindowPlacementMode": "remember",
                    }),
                },
                ConfigSectionSpec {
                    section_pointer: "/translate".to_string(),
                    schema_version: 1,
                    defaults: json!({
                        "provider": "openai_compatible",
                        "freePrimary": "edge",
                        "targetLang": "auto",
                        "secondaryTargetLang": "en",
                        "capturePresentation": "ephemeral",
                        "promptPreset": "accurate",
                        "compareEngines": ["index_translate", "edge_free", "google_free"],
                        "timeoutMs": 15000,
                    }),
                },
            ],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::MultiUserAndSessionSecurity,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::AccessibilityHighContrastAndTextScale,
                CompatDimension::CrossArchAndPowerLifecycle,
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = OCR_MODULE_ID;

        // ── ocr.* 路由族 ─────────────────────────────────────────────────────
        router.register_fn(owner, "ocr.status", |_req| {
            Ok(json!({
                "module": OCR_MODULE_ID,
                "faultDomain": "on_demand_media_worker",
                "workerOrtCompiled": cfg!(feature = "worker-ort"),
                "uiCompiled": cfg!(feature = "ui"),
                "detBuckets": DBNET_DET_BUCKETS.iter().map(|b| b.label).collect::<Vec<_>>(),
                "recBuckets": SVTR_DML_REC_BUCKETS.iter().map(|b| b.label).collect::<Vec<_>>(),
            }))
        })?;

        router.register_fn(owner, "ocr.planScaling", |req| {
            let w = req.payload.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
            let h = req.payload.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
            let max_dim = req
                .payload
                .get("maxDim")
                .and_then(Value::as_u64)
                .unwrap_or(2600) as u32;
            if w == 0 || h == 0 {
                return Err(RpcError::new("INVALID_PARAMS", "width and height must be > 0"));
            }
            let plan = plan_windows_ocr_scaling(w, h, max_dim);
            let det = select_det_canvas_bucket(w, h);
            Ok(json!({
                "borderPad": plan.border_pad,
                "targetWidth": plan.target_width,
                "targetHeight": plan.target_height,
                "scaleFactor": plan.scale_factor,
                "applyUnsharpMask": plan.apply_unsharp_mask,
                "detBucket": det.label,
            }))
        })?;

        router.register_fn(owner, "ocr.reconstructTable", |req| {
            let blocks_val = req
                .payload
                .get("blocks")
                .cloned()
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing blocks array"))?;
            let blocks: Vec<OcrResult> = serde_json::from_value(blocks_val)
                .map_err(|e| RpcError::new("INVALID_PARAMS", format!("invalid blocks: {e}")))?;
            let grid = reconstruct_table(&blocks);
            Ok(json!({
                "isTable": grid.is_table,
                "rowCount": grid.row_count,
                "colCount": grid.col_count,
                "tsv": grid.to_tsv("\r\n"),
                "markdown": grid.to_markdown(),
                "html": grid.to_html_table(),
            }))
        })?;

        router.register_fn(owner, "ocr.presentationPolicy", |req| {
            let explicit = req.payload.get("capturePresentation").and_then(Value::as_str);
            let legacy_show = req.payload.get("legacyShowResultWindow").and_then(Value::as_bool);
            let legacy_pin = req.payload.get("legacyPinLiveText").and_then(Value::as_bool);
            let copy_cfg = req
                .payload
                .get("configuredCopyResult")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let ocr_mode =
                OcrPresentationPolicy::resolve_ocr_presentation(explicit, legacy_show, legacy_pin);
            let trans_mode = OcrPresentationPolicy::resolve_translate_presentation(
                req.payload
                    .get("translatePresentation")
                    .and_then(Value::as_str),
            );
            Ok(json!({
                "ocrPresentation": ocr_mode.as_str(),
                "translatePresentation": trans_mode.as_str(),
                "shouldCopyToClipboard": OcrPresentationPolicy::should_copy_ocr_result_to_clipboard(ocr_mode, copy_cfg),
            }))
        })?;

        router.register_fn(owner, "ocr.workerSchedule", |req| {
            let ram_bytes = req
                .payload
                .get("totalPhysMemoryBytes")
                .and_then(Value::as_u64)
                .unwrap_or(16 * 1024 * 1024 * 1024);
            let is_rdp = req
                .payload
                .get("isRemoteSession")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let policy = req
                .payload
                .get("memoryPolicy")
                .and_then(Value::as_str)
                .unwrap_or("warm_standby");
            let user_min = req
                .payload
                .get("userIdleMinutes")
                .and_then(Value::as_i64)
                .unwrap_or(-1) as i32;
            let backend = normalize_compute_backend(
                req.payload
                    .get("computeBackend")
                    .and_then(Value::as_str)
                    .unwrap_or("auto"),
            );
            let soft = resolve_adaptive_ocr_worker_soft_trim_seconds(ram_bytes, is_rdp);
            let hw_idle = resolve_adaptive_ocr_worker_idle_seconds(ram_bytes, is_rdp, 0);
            let eff_idle = resolve_effective_ocr_worker_idle_seconds(hw_idle, policy, user_min);
            let sched = compute_ocr_worker_idle_schedule(eff_idle, soft);
            Ok(json!({
                "computeBackend": backend,
                "enableSoftTrim": sched.enable_soft_trim,
                "stage1Seconds": sched.stage1_seconds,
                "stage2Seconds": sched.stage2_seconds,
                "disableIdleExit": sched.disable_idle_exit,
            }))
        })?;

        // ── translate.* 路由族 ───────────────────────────────────────────────
        router.register_fn(owner, "translate.resolveTargetLang", |req| {
            let texts: Vec<String> = req
                .payload
                .get("texts")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let src = req
                .payload
                .get("sourceLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let dst = req
                .payload
                .get("targetLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let cfg_dst = req
                .payload
                .get("configuredTargetLang")
                .and_then(Value::as_str)
                .unwrap_or("auto");
            let sec_dst = req
                .payload
                .get("secondaryTargetLang")
                .and_then(Value::as_str)
                .unwrap_or("en");
            let ui_lang = req
                .payload
                .get("uiLanguageCode")
                .and_then(Value::as_str)
                .unwrap_or("zh-CN");
            let effective = resolve_multi_engine_effective_target_language(
                &texts, src, dst, cfg_dst, sec_dst, ui_lang,
            );
            Ok(json!({
                "effectiveTargetLang": effective,
                "supportedProfileKinds": SUPPORTED_PROFILE_KINDS,
            }))
        })?;

        router.register_fn(owner, "translate.maskProfiles", |req| {
            let profiles_val = req
                .payload
                .get("profiles")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let profiles: Vec<TranslationProfile> = serde_json::from_value(profiles_val)
                .map_err(|e| RpcError::new("INVALID_PARAMS", format!("invalid profiles: {e}")))?;
            let compare_req: Vec<String> = req
                .payload
                .get("compareEngines")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let sanitized_compare = sanitize_compare_engines(&compare_req, &profiles);
            Ok(json!({
                "profiles": serialize_profiles_for_ui_json(&profiles),
                "compareEngines": sanitized_compare,
            }))
        })?;

        router.register_fn(owner, "translate.validateProfileIsolation", |req| {
            let prof_val = req
                .payload
                .get("profile")
                .cloned()
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing profile"))?;
            let profile: TranslationProfile = serde_json::from_value(prof_val)
                .map_err(|e| RpcError::new("INVALID_PARAMS", format!("invalid profile: {e}")))?;
            let base = TranslationSettings::default();
            let isolated = build_isolated_settings_for_profile(&base, &profile);
            Ok(json!({
                "provider": isolated.provider,
                "activeProfileId": isolated.active_profile_id,
                "hasOpenAiKey": !isolated.openai_api_key.is_empty(),
                "hasDeepLKey": !isolated.deepl_api_key.is_empty(),
                "hasClaudeKey": !isolated.claude_api_key.is_empty(),
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_logging::t3k_info!(
            "OcrTranslateModule activated (domain=OnDemandMediaWorker, cold_preload=0)"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    #[test]
    fn registers_into_extension_sdk_and_dispatches_ocr_and_translate_routes() {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Box::new(OcrTranslateModule::new()))
            .expect("register ocr_translate module");

        let desc = registry
            .all_descriptors()
            .into_iter()
            .find(|d| d.id == OCR_MODULE_ID)
            .expect("descriptor exists");
        assert_eq!(desc.fault_domain, FaultDomain::OnDemandMediaWorker);
        assert_eq!(desc.activation_policy, ActivationPolicy::OnDemandWorker);
        assert_eq!(registry.state_of(OCR_MODULE_ID), Some(ModuleState::Registered));

        let status_resp = registry.dispatch_rpc(&RpcRequest {
            method: "ocr.status".into(),
            trace_id: "trace-ocr-1".into(),
            payload: json!({}),
        });
        assert!(status_resp.ok);
        assert_eq!(registry.state_of(OCR_MODULE_ID), Some(ModuleState::Active));

        let lang_resp = registry.dispatch_rpc(&RpcRequest {
            method: "translate.resolveTargetLang".into(),
            trace_id: "trace-tr-1".into(),
            payload: json!({
                "texts": ["你好工具集"],
                "sourceLang": "auto",
                "targetLang": "zh-CN",
                "configuredTargetLang": "auto",
                "secondaryTargetLang": "en",
                "uiLanguageCode": "zh-CN"
            }),
        });
        assert!(lang_resp.ok);
        assert_eq!(
            lang_resp.data.unwrap()["effectiveTargetLang"].as_str(),
            Some("en")
        );
    }
}
