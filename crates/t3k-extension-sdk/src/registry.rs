//! 统一功能模块生命周期接口 (`FeatureModule`) 与 OCP 注册表 (`ModuleRegistry`)。

use std::collections::HashMap;
use std::sync::Arc;

use crate::domain::{DescriptorError, FaultDomain, ModuleDescriptor};
use crate::rpc::{RpcError, RpcHandler, RpcRegistrationError, RpcRequest, RpcResponse, RpcRouter};

/// 模块运行期生命周期状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleState {
    Registered,
    Active,
    Deactivated,
}

/// 面向所有现有与未来新功能的统一扩展契约 Trait。
pub trait FeatureModule: Send + Sync {
    /// 返回模块的不可变声明式元数据。
    fn descriptor(&self) -> ModuleDescriptor;

    /// 将本模块负责的 RPC 路由注册至统一策略表。
    fn register_rpc(&self, _router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        Ok(())
    }

    /// 模块按需首次激活或重新激活时回调（默认空操作）。
    fn on_activate(&self) -> Result<(), String> {
        Ok(())
    }

    /// 模块停用或进程优雅退场时回调（默认空操作）。
    fn on_deactivate(&self) -> Result<(), String> {
        Ok(())
    }
}

/// 注册表级错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    InvalidDescriptor(DescriptorError),
    DuplicateModuleId(String),
    RpcConflict(RpcRegistrationError),
    ModuleNotFound(String),
    LifecycleFailed { module_id: String, reason: String },
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidDescriptor(e) => write!(f, "invalid module descriptor: {e}"),
            Self::DuplicateModuleId(id) => write!(f, "duplicate module id: '{id}'"),
            Self::RpcConflict(e) => write!(f, "RPC registration conflict: {e}"),
            Self::ModuleNotFound(id) => write!(f, "module not found: '{id}'"),
            Self::LifecycleFailed { module_id, reason } => {
                write!(f, "module '{module_id}' lifecycle hook failed: {reason}")
            }
        }
    }
}

impl std::error::Error for RegistryError {}

struct RegisteredSlot {
    descriptor: ModuleDescriptor,
    module: Box<dyn FeatureModule>,
    state: ModuleState,
}

/// 全域 OCP 模块注册与路由中枢（无具体业务耦合，无限横向扩展）。
#[derive(Default)]
pub struct ModuleRegistry {
    order: Vec<String>,
    slots: HashMap<String, RegisteredSlot>,
    router: RpcRouter,
}

impl ModuleRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册一个新功能模块：先验架构红线，再绑 RPC 路由，最后登记状态。
    pub fn register(&mut self, module: Box<dyn FeatureModule>) -> Result<(), RegistryError> {
        let descriptor = module.descriptor();
        descriptor
            .validate()
            .map_err(RegistryError::InvalidDescriptor)?;

        if self.slots.contains_key(&descriptor.id) {
            return Err(RegistryError::DuplicateModuleId(descriptor.id));
        }

        // 先尝试注册 RPC，冲突时拒绝整个模块（避免半注册脏态）。
        module
            .register_rpc(&mut self.router)
            .map_err(RegistryError::RpcConflict)?;

        let id = descriptor.id.clone();
        self.order.push(id.clone());
        self.slots.insert(
            id,
            RegisteredSlot {
                descriptor,
                module,
                state: ModuleState::Registered,
            },
        );
        Ok(())
    }

    /// 按需激活指定模块（幂等：已激活则直接返回 Ok）。
    pub fn activate(&mut self, module_id: &str) -> Result<(), RegistryError> {
        let slot = self
            .slots
            .get_mut(module_id)
            .ok_or_else(|| RegistryError::ModuleNotFound(module_id.to_string()))?;
        if slot.state == ModuleState::Active {
            return Ok(());
        }
        slot.module
            .on_activate()
            .map_err(|reason| RegistryError::LifecycleFailed {
                module_id: module_id.to_string(),
                reason,
            })?;
        slot.state = ModuleState::Active;
        Ok(())
    }

    /// 停用指定模块（幂等）。
    pub fn deactivate(&mut self, module_id: &str) -> Result<(), RegistryError> {
        let slot = self
            .slots
            .get_mut(module_id)
            .ok_or_else(|| RegistryError::ModuleNotFound(module_id.to_string()))?;
        if slot.state != ModuleState::Active {
            return Ok(());
        }
        slot.module
            .on_deactivate()
            .map_err(|reason| RegistryError::LifecycleFailed {
                module_id: module_id.to_string(),
                reason,
            })?;
        slot.state = ModuleState::Deactivated;
        Ok(())
    }

    /// 查询模块当前状态。
    pub fn state_of(&self, module_id: &str) -> Option<ModuleState> {
        self.slots.get(module_id).map(|s| s.state)
    }

    /// 按隔离域返回所有已注册模块描述符（保注册顺序）。
    pub fn descriptors_in_domain(&self, domain: FaultDomain) -> Vec<&ModuleDescriptor> {
        self.order
            .iter()
            .filter_map(|id| self.slots.get(id))
            .filter(|slot| slot.descriptor.fault_domain == domain)
            .map(|slot| &slot.descriptor)
            .collect()
    }

    /// 返回全部已注册模块描述符（供设置中心、插件诊断与健康探针消费）。
    pub fn all_descriptors(&self) -> Vec<&ModuleDescriptor> {
        self.order
            .iter()
            .filter_map(|id| self.slots.get(id))
            .map(|slot| &slot.descriptor)
            .collect()
    }

    /// 将 RPC 请求分发至对应模块（自动按需触发归属模块首次激活）。
    pub fn dispatch_rpc(&mut self, req: &RpcRequest) -> RpcResponse {
        match self.resolve_rpc_handler(&req.method) {
            Ok(Some(handler)) => RpcRouter::invoke_handler(handler.as_ref(), req),
            Ok(None) => RpcResponse::err(
                req.trace_id.clone(),
                RpcError::method_not_found(&req.method),
            ),
            Err(err) => RpcResponse::err(req.trace_id.clone(), err),
        }
    }

    /// 锁内按需激活归属模块并返回其 `Arc<dyn RpcHandler>`，供调用方在释放 `ModuleRegistry` 锁后无锁执行，
    /// 彻底杜绝模块内嵌套调 `dispatch_sync` 引发的同线程重入死锁与跨请求阻塞连坐。
    pub fn resolve_rpc_handler(
        &mut self,
        method: &str,
    ) -> Result<Option<Arc<dyn RpcHandler>>, RpcError> {
        let Some(owner_id) = self.router.owner_of(method).map(str::to_string) else {
            return Ok(None);
        };
        if self.state_of(&owner_id) == Some(ModuleState::Registered)
            && let Err(err) = self.activate(&owner_id)
        {
            return Err(RpcError::new("MODULE_ACTIVATION_FAILED", err.to_string()));
        }
        Ok(self.router.resolve_handler(method))
    }

    /// 只读引用内部 RPC 路由器（供自检与测试使用）。
    pub fn router(&self) -> &RpcRouter {
        &self.router
    }
}
