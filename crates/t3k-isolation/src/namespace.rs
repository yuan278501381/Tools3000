//! 运行时命名空间与多用户/沙箱路径隔离策略（纯逻辑层，可 100% 离线确定性单测）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEV_NAMESPACE_PREFIX, ENV_ALLOW_SCM_SERVICE, ENV_DATA_DIR, ENV_REPO_ISOLATION_ROOT,
    ENV_RUNTIME_NS, MAX_NAMESPACE_PREFIX_LEN, PORTABLE_FLAG_FILE, PROD_NAMESPACE_PREFIX,
    UNINSTALLER_EXE_FILE,
};
use crate::sddl::compact_sid_tag;

/// 清洗并校验命名空间前缀（仅允许 `[A-Za-z0-9_-]`，防路径穿越或反斜杠注入）。
pub fn sanitize_namespace_prefix(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_NAMESPACE_PREFIX_LEN {
        return None;
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_env_bool(raw: Option<&str>, default_val: bool) -> bool {
    match raw.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("1" | "true" | "yes" | "on") => true,
        Some("0" | "false" | "no" | "off") => false,
        _ => default_val,
    }
}

/// 运行时物理隔离配置（单一事实源，同时覆盖开发双仓隔离与 5000 用户多会话隔离）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeNamespace {
    pub prefix: String,
    pub data_dir_override: Option<PathBuf>,
    pub allow_scm_service: bool,
    pub repo_isolation_root: Option<PathBuf>,
}

impl RuntimeNamespace {
    /// 从真实进程环境变量构造隔离上下文。
    pub fn from_env() -> Self {
        Self::from_lookup(|k| std::env::var(k).ok())
    }

    /// 依赖注入构造器（支持零环境污染并发单元测试）。
    pub fn from_lookup<F>(mut lookup: F) -> Self
    where
        F: FnMut(&str) -> Option<String>,
    {
        let default_prefix = if cfg!(feature = "prod-namespace") {
            PROD_NAMESPACE_PREFIX
        } else {
            DEV_NAMESPACE_PREFIX
        };

        let prefix = lookup(ENV_RUNTIME_NS)
            .and_then(|v| sanitize_namespace_prefix(&v))
            .unwrap_or_else(|| default_prefix.to_string());

        // 仅在启用 prod-namespace 且最终生效前缀确为生产前缀时默认放行 SCM 服务；
        // 任何自定义非生产命名空间即使未显式传 TOOLS3000_ALLOW_SCM_SERVICE=0 也默认禁用 SCM 防串台。
        let default_allow_scm =
            cfg!(feature = "prod-namespace") && prefix == PROD_NAMESPACE_PREFIX;

        let data_dir_override = lookup(ENV_DATA_DIR)
            .or_else(|| lookup("TOOLS3000_DATA_ROOT"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let allow_scm_service =
            parse_env_bool(lookup(ENV_ALLOW_SCM_SERVICE).as_deref(), default_allow_scm);

        let repo_isolation_root = lookup(ENV_REPO_ISOLATION_ROOT)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        Self {
            prefix,
            data_dir_override,
            allow_scm_service,
            repo_isolation_root,
        }
    }

    /// 单实例互斥锁名：强制使用 `Local\` 会话命名空间，绝不污染 `Global\` 互锁同机其他用户。
    pub fn single_instance_mutex(&self, role: &str) -> String {
        let safe_role = sanitize_namespace_prefix(role).unwrap_or_else(|| "Main".to_string());
        format!(r"Local\{}_{safe_role}_SingleInstance_Mutex", self.prefix)
    }

    /// 隐藏消息窗口类名（带隔离前缀，避免并行实例 `FindWindowW` 误发消息）。
    pub fn message_window_class(&self, role: &str) -> String {
        let safe_role = sanitize_namespace_prefix(role).unwrap_or_else(|| "Main".to_string());
        format!("{}_{safe_role}_MessageWindow", self.prefix)
    }

    /// 按 `SessionID + UserSID` 隔离的命名管道全路径（彻底根治 WinServer 多用户并发 RDP 串台）。
    pub fn scoped_pipe_name(&self, channel: &str, session_id: u32, user_sid: &str) -> String {
        let safe_channel = sanitize_namespace_prefix(channel).unwrap_or_else(|| "ipc".to_string());
        let sid_tag = compact_sid_tag(user_sid);
        format!(
            r"\\.\pipe\{}_{safe_channel}_s{session_id}_u{sid_tag}",
            self.prefix
        )
    }

    /// 解析最终生效的数据目录：优先显式沙箱覆写 -> 绿色便携目录 -> 标准用户 `%APPDATA%` 子目录。
    pub fn resolve_data_dir(&self, exe_dir: &Path, default_roaming_root: &Path) -> PathBuf {
        if let Some(ref custom) = self.data_dir_override {
            return custom.clone();
        }
        if let Some(portable) = detect_portable_data_dir(exe_dir) {
            return portable;
        }
        default_roaming_root.join(&self.prefix)
    }
}

/// 兼容既有 Tools3000 绿色便携模式的数据目录探测规则（存在卸载器 `unins000.exe` 时不误判）。
pub fn detect_portable_data_dir(exe_dir: &Path) -> Option<PathBuf> {
    for dir_name in [".tools3000", "data", "portable_data"] {
        let candidate = exe_dir.join(dir_name);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if exe_dir.join(PORTABLE_FLAG_FILE).is_file() && !exe_dir.join(UNINSTALLER_EXE_FILE).exists() {
        return Some(exe_dir.join("data"));
    }
    None
}

/// 进程路径边界严格判定（防目录前缀穿透，如 `C:\repo\Tools3000Rust2` 绝不匹配 `C:\repo\Tools3000Rust`）。
pub fn is_path_within_root(candidate: &Path, allowed_root: &Path) -> bool {
    let norm_root = normalize_windows_path(allowed_root);
    let norm_cand = normalize_windows_path(candidate);
    if norm_root.is_empty() || norm_cand.is_empty() {
        return false;
    }
    if norm_cand == norm_root {
        return true;
    }
    let mut prefix = norm_root;
    if !prefix.ends_with('\\') {
        prefix.push('\\');
    }
    norm_cand.starts_with(&prefix)
}

fn normalize_windows_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('/', "\\");
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let trimmed = stripped.trim().trim_end_matches('\\');
    trimmed.to_ascii_lowercase()
}
