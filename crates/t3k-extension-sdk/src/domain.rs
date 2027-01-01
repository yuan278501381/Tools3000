//! 功能模块描述符、5 大物理故障隔离域、惰性激活策略与 12 维兼容性订阅声明。

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::constants::{CONFIG_SECTION_PREFIX, MAX_MODULE_ID_LEN};

/// Tools3000 方案 A+ 5 大物理故障隔离域（Bulkhead Fault Isolation Domains）。
///
/// 每个新旧功能模块必须在元数据中显式声明归属域，确保重型 C-ABI / 渲染负载
/// 天然与常驻轻内核（1000Hz 钩子 / 全局热键 / 托盘）隔离，杜绝崩溃连坐与 UI 阻塞。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FaultDomain {
    /// 域 1：`Tools3000.exe` 极稳常驻轻内核（严禁加载 FFmpeg/ONNX/Office COM/重型 UI）
    CoreHost,
    /// 域 2：`Tools3000_GpuiHost.exe --role main` 主交互窗（闲置归 0 MB）
    MainGpuiHost,
    /// 域 3：`--role clipboard` / `Tools3000_WindowKit.exe` 高频零阻塞交互域
    HighFreqUiHost,
    /// 域 4：`Tools3000_MediaWorker.exe` 按需高危媒体与 AI 隔离沙箱（用完归 0 MB）
    OnDemandMediaWorker,
    /// 域 5：`Tools3000_Service.exe` + `--ifilter-worker` (`DEMAND_START` 多用户隔离域)
    SearchService,
}

/// 模块激活策略（默认惰性，严守冷启动 `<= 16 MB` 与 0 重型 DLL 预载红线）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationPolicy {
    /// 仅限极轻量核心设施（托盘/热键/钩子调度）允许在启动期立刻激活。
    EagerTiny,
    /// 仅当用户触发绑定热键时首次激活。
    LazyOnHotkey,
    /// 仅当收到显式 RPC / 命令面板 / 设置页操作时激活（新功能推荐默认值）。
    #[default]
    LazyOnCommand,
    /// 仅在执行重型任务时拉起独立 Worker 进程，任务结束立即释放归零。
    OnDemandWorker,
}

/// 面向 5000 真实用户的 12 维全域兼容性订阅标签。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompatDimension {
    OsAndDesktopShell,
    DisplayTopologyAndVirtualDesktop,
    GraphicsColorAndHdr,
    MultiUserAndSessionSecurity,
    SafeStorageCloudAndNetworkPath,
    HighRateInputAndFullscreenGuard,
    AudioAndHardwareCodecs,
    I18n16LocalesAndRtl,
    AccessibilityHighContrastAndTextScale,
    CrossArchAndPowerLifecycle,
    EnterpriseProxyAndWinHttpCerts,
    PortableAndAtomicPersistence,
}

/// 模块声明的默认全局热键规格（自动接入 `HotkeyReconciler` 期望状态对账与冲突溯源）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeySpec {
    pub action_id: String,
    pub default_shortcut: String,
    pub allow_in_fullscreen_default: bool,
}

/// 模块声明的配置段规格（自动接入 `ConfigStore` 与 `AtomicFileWriter` 持久化）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigSectionSpec {
    /// JSON Pointer 风格根路径，例如 `/capture`、`/clipboard`
    pub section_pointer: String,
    pub schema_version: u32,
    pub defaults: Value,
}

/// 模块静态元数据描述（单一事实源，驱动注册表校验、设置页发现与诊断报告）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModuleDescriptor {
    pub id: String,
    pub i18n_namespace: String,
    pub fault_domain: FaultDomain,
    pub activation_policy: ActivationPolicy,
    pub hotkeys: Vec<HotkeySpec>,
    pub config_sections: Vec<ConfigSectionSpec>,
    pub compat_dimensions: Vec<CompatDimension>,
}

/// 模块描述符校验错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DescriptorError {
    EmptyId,
    IdTooLong { len: usize, max: usize },
    InvalidIdChars(String),
    EmptyI18nNamespace,
    InvalidConfigPointer(String),
    ForbiddenEagerInWorkerDomain(String),
}

impl std::fmt::Display for DescriptorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::EmptyId => write!(f, "module id must not be empty"),
            Self::IdTooLong { len, max } => {
                write!(f, "module id length {len} exceeds maximum {max}")
            }
            Self::InvalidIdChars(id) => write!(
                f,
                "module id '{id}' must start with lowercase ASCII letter and contain only [a-z0-9_-]"
            ),
            Self::EmptyI18nNamespace => write!(f, "i18n_namespace must not be empty"),
            Self::InvalidConfigPointer(ptr) => write!(
                f,
                "config section pointer '{ptr}' must start with '{CONFIG_SECTION_PREFIX}'"
            ),
            Self::ForbiddenEagerInWorkerDomain(id) => write!(
                f,
                "module '{id}' in OnDemandMediaWorker/SearchService domain must not use EagerTiny activation"
            ),
        }
    }
}

impl std::error::Error for DescriptorError {}

/// 纯函数校验模块标识符格式（小写字母开头，仅含 `a-z` / `0-9` / `-` / `_`）。
pub fn validate_module_id(id: &str) -> Result<(), DescriptorError> {
    if id.is_empty() {
        return Err(DescriptorError::EmptyId);
    }
    if id.len() > MAX_MODULE_ID_LEN {
        return Err(DescriptorError::IdTooLong {
            len: id.len(),
            max: MAX_MODULE_ID_LEN,
        });
    }
    let bytes = id.as_bytes();
    if !bytes[0].is_ascii_lowercase()
        || !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-' || *b == b'_')
    {
        return Err(DescriptorError::InvalidIdChars(id.to_string()));
    }
    Ok(())
}

impl ModuleDescriptor {
    /// 校验模块架构红线不变量（在注册期阻断违规冷启或非法配置指针）。
    pub fn validate(&self) -> Result<(), DescriptorError> {
        validate_module_id(&self.id)?;
        if self.i18n_namespace.trim().is_empty() {
            return Err(DescriptorError::EmptyI18nNamespace);
        }
        for section in &self.config_sections {
            if !section.section_pointer.starts_with(CONFIG_SECTION_PREFIX)
                || section.section_pointer.len() < 2
            {
                return Err(DescriptorError::InvalidConfigPointer(
                    section.section_pointer.clone(),
                ));
            }
        }
        // 架构红线守卫：高危媒体/AI 沙箱与按需搜索服务严禁设置为冷启急切激活，
        // 从编译后启动契约层永久守护 0 重型 DLL 预载与 DEMAND_START 生命周期契约。
        if matches!(
            self.fault_domain,
            FaultDomain::OnDemandMediaWorker | FaultDomain::SearchService
        ) && self.activation_policy == ActivationPolicy::EagerTiny
        {
            return Err(DescriptorError::ForbiddenEagerInWorkerDomain(
                self.id.clone(),
            ));
        }
        Ok(())
    }
}
