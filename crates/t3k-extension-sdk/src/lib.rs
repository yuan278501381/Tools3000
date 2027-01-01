//! `t3k-extension-sdk` — Tools3000 纯净通用 OCP 功能扩展底座。
//!
//! 设计原则：
//! 1. 通用层绝对纯净：严禁反向依赖任何具体业务模块或 Win32 句柄；
//! 2. 开放封闭原则（OCP）：未来新增任意功能只需新增 Crate 实现 `FeatureModule` 即可自动接入；
//! 3. 架构红线编译/注册期硬守护：高危 Worker 域与搜索服务域严禁误配为冷启急切激活。

pub mod constants;
pub mod domain;
pub mod registry;
pub mod rpc;

pub use constants::EXTENSION_SDK_API_VERSION;
pub use domain::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, DescriptorError, FaultDomain,
    HotkeySpec, ModuleDescriptor, validate_module_id,
};
pub use registry::{FeatureModule, ModuleRegistry, ModuleState, RegistryError};
pub use rpc::{
    FnRpcHandler, RpcError, RpcHandler, RpcRegistrationError, RpcRequest, RpcResponse, RpcRouter,
};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use serde_json::json;

    use super::*;

    struct DummyFeature {
        desc: ModuleDescriptor,
        method: &'static str,
        activations: Arc<AtomicUsize>,
    }

    impl FeatureModule for DummyFeature {
        fn descriptor(&self) -> ModuleDescriptor {
            self.desc.clone()
        }

        fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
            let id = self.desc.id.clone();
            router.register_fn(id, self.method, |req| {
                Ok(json!({ "echo": req.payload, "trace": req.trace_id }))
            })
        }

        fn on_activate(&self) -> Result<(), String> {
            self.activations.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    fn make_descriptor(
        id: &str,
        domain: FaultDomain,
        policy: ActivationPolicy,
    ) -> ModuleDescriptor {
        ModuleDescriptor {
            id: id.to_string(),
            i18n_namespace: id.to_string(),
            fault_domain: domain,
            activation_policy: policy,
            hotkeys: vec![HotkeySpec {
                action_id: format!("{id}.toggle"),
                default_shortcut: "Alt+Shift+T".to_string(),
                allow_in_fullscreen_default: false,
            }],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: format!("/{id}"),
                schema_version: 1,
                defaults: json!({ "enabled": true }),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::I18n16LocalesAndRtl,
            ],
        }
    }

    #[test]
    fn rejects_eager_activation_in_worker_and_search_domains() {
        let bad_media = make_descriptor(
            "media_ocr",
            FaultDomain::OnDemandMediaWorker,
            ActivationPolicy::EagerTiny,
        );
        assert!(matches!(
            bad_media.validate(),
            Err(DescriptorError::ForbiddenEagerInWorkerDomain(_))
        ));

        let bad_search = make_descriptor(
            "ntfs_service",
            FaultDomain::SearchService,
            ActivationPolicy::EagerTiny,
        );
        assert!(matches!(
            bad_search.validate(),
            Err(DescriptorError::ForbiddenEagerInWorkerDomain(_))
        ));
    }

    #[test]
    fn validates_module_id_and_config_pointer_rules() {
        assert!(validate_module_id("clipboard-v2").is_ok());
        assert!(validate_module_id("keycast_core").is_ok());
        assert!(matches!(validate_module_id(""), Err(DescriptorError::EmptyId)));
        assert!(matches!(
            validate_module_id("UpperCase"),
            Err(DescriptorError::InvalidIdChars(_))
        ));
        assert!(matches!(
            validate_module_id("1starts_with_digit"),
            Err(DescriptorError::InvalidIdChars(_))
        ));

        let mut bad_cfg = make_descriptor(
            "demo",
            FaultDomain::CoreHost,
            ActivationPolicy::LazyOnCommand,
        );
        bad_cfg.config_sections[0].section_pointer = "missing_slash".to_string();
        assert!(matches!(
            bad_cfg.validate(),
            Err(DescriptorError::InvalidConfigPointer(_))
        ));
    }

    #[test]
    fn lazy_activates_on_first_rpc_and_preserves_trace_id() {
        let mut registry = ModuleRegistry::new();
        let count = Arc::new(AtomicUsize::new(0));
        registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor(
                    "quick_note",
                    FaultDomain::MainGpuiHost,
                    ActivationPolicy::LazyOnCommand,
                ),
                method: "quickNote.ping",
                activations: Arc::clone(&count),
            }))
            .expect("register should succeed");

        assert_eq!(registry.state_of("quick_note"), Some(ModuleState::Registered));
        assert_eq!(count.load(Ordering::SeqCst), 0);

        let req = RpcRequest {
            method: "quickNote.ping".to_string(),
            trace_id: "trace-001".to_string(),
            payload: json!({ "v": 42 }),
        };
        let resp = registry.dispatch_rpc(&req);
        assert!(resp.ok);
        assert_eq!(resp.trace_id, "trace-001");
        assert_eq!(resp.data, Some(json!({ "echo": { "v": 42 }, "trace": "trace-001" })));
        assert_eq!(registry.state_of("quick_note"), Some(ModuleState::Active));
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // 二次调用不再重复激活
        let _ = registry.dispatch_rpc(&req);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn prevents_duplicate_module_and_rpc_collisions() {
        let mut registry = ModuleRegistry::new();
        let c = Arc::new(AtomicUsize::new(0));
        registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor(
                    "mod_a",
                    FaultDomain::CoreHost,
                    ActivationPolicy::LazyOnHotkey,
                ),
                method: "shared.action",
                activations: Arc::clone(&c),
            }))
            .unwrap();

        let err = registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor(
                    "mod_b",
                    FaultDomain::CoreHost,
                    ActivationPolicy::LazyOnHotkey,
                ),
                method: "shared.action",
                activations: Arc::clone(&c),
            }))
            .unwrap_err();
        assert!(matches!(
            err,
            RegistryError::RpcConflict(RpcRegistrationError::DuplicateMethod { .. })
        ));
        assert!(registry.state_of("mod_b").is_none());
    }

    #[test]
    fn filters_modules_by_fault_domain_preserving_order() {
        let mut registry = ModuleRegistry::new();
        let c = Arc::new(AtomicUsize::new(0));
        registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor("core_a", FaultDomain::CoreHost, ActivationPolicy::EagerTiny),
                method: "core.a",
                activations: Arc::clone(&c),
            }))
            .unwrap();
        registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor(
                    "media_b",
                    FaultDomain::OnDemandMediaWorker,
                    ActivationPolicy::OnDemandWorker,
                ),
                method: "media.b",
                activations: Arc::clone(&c),
            }))
            .unwrap();
        registry
            .register(Box::new(DummyFeature {
                desc: make_descriptor("core_c", FaultDomain::CoreHost, ActivationPolicy::LazyOnHotkey),
                method: "core.c",
                activations: Arc::clone(&c),
            }))
            .unwrap();

        let core_ids: Vec<&str> = registry
            .descriptors_in_domain(FaultDomain::CoreHost)
            .into_iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(core_ids, vec!["core_a", "core_c"]);
    }
}
