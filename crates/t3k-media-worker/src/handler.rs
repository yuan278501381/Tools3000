//! 强类型 `WorkerHandler` Trait 扩展槽与统一工作模式分发器 (`WorkerDispatcher`)。
//!
//! 遵循开放封闭原则（OCP）：
//! - 当前内置 `record-encode`、`studio-export`、`media-probe` 完整实现；
//! - 为后续 `t3k-ocr` (`--worker=ocr`) 与 `t3k-capture-markup` (`--worker=inpaint`)
//!   预留干净强类型 `WorkerHandler` 扩展槽，支持零侵入热注册替换。

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use t3k_isolation::{RuntimeNamespace, SessionIdentity};

use crate::cli::{WorkerCliArgs, WorkerMode};

/// Worker 运行时错误分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerError {
    MissingRequiredArg(&'static str),
    Io(String),
    Protocol(String),
    InvalidJob(String),
    Canceled,
    HandlerNotInstalled(WorkerMode),
    ExecutionFailed(String),
}

impl WorkerError {
    /// 映射为标准化进程退出码（0 仅表示成功）。
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::MissingRequiredArg(_) => 2,
            Self::Io(_) => 3,
            Self::Protocol(_) => 4,
            Self::InvalidJob(_) => 5,
            Self::Canceled => 6,
            Self::HandlerNotInstalled(_) => 7,
            Self::ExecutionFailed(_) => 1,
        }
    }
}

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingRequiredArg(arg) => write!(f, "missing required worker argument: {arg}"),
            Self::Io(e) => write!(f, "worker io error: {e}"),
            Self::Protocol(e) => write!(f, "worker protocol error: {e}"),
            Self::InvalidJob(e) => write!(f, "invalid worker job payload: {e}"),
            Self::Canceled => write!(f, "worker execution canceled"),
            Self::HandlerNotInstalled(m) => {
                write!(
                    f,
                    "extension handler for --worker={} is not installed in this build",
                    m.as_cli_value()
                )
            }
            Self::ExecutionFailed(e) => write!(f, "worker execution failed: {e}"),
        }
    }
}

impl std::error::Error for WorkerError {}

/// 传递给 `WorkerHandler::run` 的统一隔离执行上下文。
#[derive(Debug, Clone)]
pub struct WorkerContext {
    pub args: WorkerCliArgs,
    pub cancel_flag: Arc<AtomicBool>,
    pub namespace: RuntimeNamespace,
    pub session_identity: Option<SessionIdentity>,
}

impl WorkerContext {
    pub fn is_canceled(&self) -> bool {
        self.cancel_flag.load(Ordering::Acquire)
    }

    pub fn request_cancel(&self) {
        self.cancel_flag.store(true, Ordering::SeqCst);
    }
}

/// 隔离 Worker 模式统一处理器接口（OCP 扩展核心）。
pub trait WorkerHandler: Send + Sync {
    /// 声明该处理器负责的工作模式。
    fn mode(&self) -> WorkerMode;

    /// 返回可读处理器名称（用于结构化日志与能力观测）。
    fn name(&self) -> &'static str;

    /// 执行对应隔离模式的主工作循环，成功返回退出码 `0`。
    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError>;
}

/// 5 大工作模式多态分发注册表（消灭冗长 if-else/switch，支持外部模块按模式热替换扩展槽）。
pub struct WorkerDispatcher {
    handlers: HashMap<WorkerMode, Arc<dyn WorkerHandler>>,
}

impl Default for WorkerDispatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkerDispatcher {
    pub fn new() -> Self {
        Self {
            handlers: HashMap::new(),
        }
    }

    /// 注册或覆盖指定工作模式的 `WorkerHandler` 实现。
    pub fn register<H: WorkerHandler + 'static>(&mut self, handler: H) -> &mut Self {
        let mode = handler.mode();
        self.handlers.insert(mode, Arc::new(handler));
        self
    }

    /// 注册已装箱共享的处理器实例。
    pub fn register_arc(&mut self, handler: Arc<dyn WorkerHandler>) -> &mut Self {
        let mode = handler.mode();
        self.handlers.insert(mode, handler);
        self
    }

    pub fn has_handler(&self, mode: WorkerMode) -> bool {
        self.handlers.contains_key(&mode)
    }

    pub fn handler_name(&self, mode: WorkerMode) -> Option<&'static str> {
        self.handlers.get(&mode).map(|h| h.name())
    }

    /// 路由并执行目标模式处理器。
    pub fn dispatch(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        let Some(handler) = self.handlers.get(&ctx.args.mode) else {
            return Err(WorkerError::HandlerNotInstalled(ctx.args.mode));
        };
        handler.run(ctx)
    }
}
