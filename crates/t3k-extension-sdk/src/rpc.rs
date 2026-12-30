//! 强类型策略分发 RPC 路由器（取代旧 C++ 巨型 if-else MessageBridge，全链路透传 TraceID）。

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::MAX_RPC_METHOD_LEN;

/// 全链路 RPC 请求上下文（强绑定结构化 `trace_id` 供日志与排障追踪）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcRequest {
    pub method: String,
    pub trace_id: String,
    #[serde(default)]
    pub payload: Value,
}

/// 标准化 RPC 错误体。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcError {
    pub code: String,
    pub message: String,
}

impl RpcError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }

    pub fn method_not_found(method: &str) -> Self {
        Self::new("METHOD_NOT_FOUND", format!("unregistered RPC method: {method}"))
    }
}

/// 标准化 RPC 响应信封（自动回传 `trace_id`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RpcResponse {
    pub trace_id: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
}

impl RpcResponse {
    pub fn ok(trace_id: impl Into<String>, data: Value) -> Self {
        Self {
            trace_id: trace_id.into(),
            ok: true,
            data: Some(data),
            error: None,
        }
    }

    pub fn err(trace_id: impl Into<String>, error: RpcError) -> Self {
        Self {
            trace_id: trace_id.into(),
            ok: false,
            data: None,
            error: Some(error),
        }
    }
}

/// RPC 策略处理器抽象接口（支持多态分发，每个方法可独立解耦测试）。
pub trait RpcHandler: Send + Sync {
    fn handle(&self, req: &RpcRequest) -> Result<Value, RpcError>;
}

/// 便捷闭包适配器，允许业务模块以极简方式注册单条 RPC 路由。
pub struct FnRpcHandler<F>(pub F);

impl<F> RpcHandler for FnRpcHandler<F>
where
    F: Fn(&RpcRequest) -> Result<Value, RpcError> + Send + Sync,
{
    fn handle(&self, req: &RpcRequest) -> Result<Value, RpcError> {
        (self.0)(req)
    }
}

/// 路由注册错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RpcRegistrationError {
    InvalidMethodName(String),
    DuplicateMethod {
        method: String,
        existing_owner: String,
        new_owner: String,
    },
}

impl std::fmt::Display for RpcRegistrationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidMethodName(m) => write!(f, "invalid RPC method name: '{m}'"),
            Self::DuplicateMethod {
                method,
                existing_owner,
                new_owner,
            } => write!(
                f,
                "duplicate RPC method '{method}': already owned by '{existing_owner}', rejected for '{new_owner}'"
            ),
        }
    }
}

impl std::error::Error for RpcRegistrationError {}

struct RouteEntry {
    owner_module: String,
    handler: Arc<dyn RpcHandler>,
}

/// O(1) 多态 RPC 策略分发表（严格防重名静默覆盖）。
#[derive(Default)]
pub struct RpcRouter {
    routes: HashMap<String, RouteEntry>,
}

impl RpcRouter {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册单条 RPC 路由，若方法名非法或与已有模块冲突立即返回错误。
    pub fn register(
        &mut self,
        owner_module: impl Into<String>,
        method: impl Into<String>,
        handler: Arc<dyn RpcHandler>,
    ) -> Result<(), RpcRegistrationError> {
        let method = method.into();
        let owner_module = owner_module.into();

        if method.trim().is_empty()
            || method.len() > MAX_RPC_METHOD_LEN
            || method.chars().any(char::is_whitespace)
        {
            return Err(RpcRegistrationError::InvalidMethodName(method));
        }

        if let Some(existing) = self.routes.get(&method) {
            return Err(RpcRegistrationError::DuplicateMethod {
                method,
                existing_owner: existing.owner_module.clone(),
                new_owner: owner_module,
            });
        }

        self.routes.insert(
            method,
            RouteEntry {
                owner_module,
                handler,
            },
        );
        Ok(())
    }

    /// 便捷方法：用闭包注册单条 RPC 路由。
    pub fn register_fn<F>(
        &mut self,
        owner_module: impl Into<String>,
        method: impl Into<String>,
        func: F,
    ) -> Result<(), RpcRegistrationError>
    where
        F: Fn(&RpcRequest) -> Result<Value, RpcError> + Send + Sync + 'static,
    {
        self.register(owner_module, method, Arc::new(FnRpcHandler(func)))
    }

    /// 按请求方法执行 O(1) 多态分发，始终回传原 `trace_id`。
    pub fn dispatch(&self, req: &RpcRequest) -> RpcResponse {
        match self.routes.get(&req.method) {
            Some(entry) => Self::invoke_handler(entry.handler.as_ref(), req),
            None => RpcResponse::err(
                req.trace_id.clone(),
                RpcError::method_not_found(&req.method),
            ),
        }
    }

    /// 无锁执行前提取处理器 `Arc`：允许调用方先释放路由表互斥锁，再在锁外执行回调，
    /// 从根本上消除 RPC 重入死锁与长耗时 RPC 阻塞同进程其他并发请求的连坐风险。
    pub fn resolve_handler(&self, method: &str) -> Option<Arc<dyn RpcHandler>> {
        self.routes.get(method).map(|e| Arc::clone(&e.handler))
    }

    /// 使用已解析的处理器在锁外执行 RPC 并封装标准响应。
    pub fn invoke_handler(handler: &dyn RpcHandler, req: &RpcRequest) -> RpcResponse {
        match handler.handle(req) {
            Ok(data) => RpcResponse::ok(req.trace_id.clone(), data),
            Err(err) => RpcResponse::err(req.trace_id.clone(), err),
        }
    }

    /// 查询某 RPC 方法的归属模块（供诊断与权限审计使用）。
    pub fn owner_of(&self, method: &str) -> Option<&str> {
        self.routes.get(method).map(|e| e.owner_module.as_str())
    }

    /// 返回已注册的全部排序后方法名。
    pub fn methods(&self) -> Vec<&str> {
        let mut list: Vec<&str> = self.routes.keys().map(String::as_str).collect();
        list.sort_unstable();
        list
    }
}
