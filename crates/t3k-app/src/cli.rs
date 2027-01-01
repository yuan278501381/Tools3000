//! 主宿主命令行标志解析与同机沙箱命名空间融合 (`cli.rs`)。
//!
//! 完整兼容原 `src/main.cpp` 启动参数，并原生融合 `t3k-isolation::RuntimeNamespace`
//! 支持 `--namespace <ns>` / `--data-dir <path>` / `--portable` / `--probe-startup` /
//! `--lifecycle-test-instance` 等物理隔离控制参数。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_isolation::{RuntimeNamespace, sanitize_namespace_prefix};
use t3k_system::shell_integration::ShellIntegrationManager;

use crate::constants::{
    ACTIVATE_ACTION_SHOW_CLIPBOARD, ACTIVATE_ACTION_SHOW_SEARCH, ACTIVATE_ACTION_SHOW_SETTINGS,
    ACTIVATE_ACTION_SHOW_TODO, ACTIVATE_ACTION_SHOW_TRANSLATE, HOST_INSTANCE_ROLE,
    LIFECYCLE_TEST_ROLE_PREFIX,
};

/// 跨实例 Shell 右键 / CLI 动作广播消息名（1:1 对齐 `main:src/ui/ShellActionCliDispatcher.h`）。
pub const SHELL_ACTION_BROADCAST_NAME: &str = "Tools3000_ShellAction_Request";

/// Shell 右键 / CLI 动作临时 JSON 文件名。
pub const CLI_SHELL_ACTION_FILE_NAME: &str = "cli_shell_action.json";

/// `cli_shell_action.json` 载荷。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellActionCliRequest {
    pub action: String,
    pub target_path: String,
    #[serde(default)]
    pub timestamp_ms: u64,
}

/// 将资源管理器右键 / CLI 动作写入 `<config_dir>/cli_shell_action.json`（原子写盘）。
pub fn write_cli_shell_action_request(
    config_dir: &Path,
    action: &str,
    raw_target_path: &str,
) -> Result<(), String> {
    let act = action.trim();
    if act.is_empty() {
        return Err("shell action 不能为空".to_string());
    }
    let normalized = ShellIntegrationManager::normalize_shell_target_path(raw_target_path);
    if normalized.is_empty() {
        return Err("shell action 目标路径为空".to_string());
    }
    std::fs::create_dir_all(config_dir)
        .map_err(|e| format!("创建 cli_shell_action 目录失败: {e}"))?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let payload = json!({
        "action": act,
        "targetPath": normalized,
        "timestampMs": now_ms,
    });
    let text = serde_json::to_string(&payload)
        .map_err(|e| format!("序列化 cli_shell_action.json 失败: {e}"))?;
    t3k_system::fs_atomic::atomic_write_str(&config_dir.join(CLI_SHELL_ACTION_FILE_NAME), &text)
        .map_err(|e| format!("写入 cli_shell_action.json 失败: {e}"))
}

/// 读取并原子消费 `<config_dir>/cli_shell_action.json`（限 <= 64 KiB，消费后立即删除）。
pub fn consume_cli_shell_action_request(config_dir: &Path) -> Option<ShellActionCliRequest> {
    const MAX_BYTES: u64 = 64 * 1024;
    let path = config_dir.join(CLI_SHELL_ACTION_FILE_NAME);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_BYTES {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    let raw = std::fs::read_to_string(&path).ok();
    let _ = std::fs::remove_file(&path);
    let parsed: ShellActionCliRequest = serde_json::from_str(&raw?).ok()?;
    let action = parsed.action.trim().to_string();
    let target_path = ShellIntegrationManager::normalize_shell_target_path(&parsed.target_path);
    if action.is_empty() || target_path.is_empty() {
        return None;
    }
    Some(ShellActionCliRequest {
        action,
        target_path,
        timestamp_ms: parsed.timestamp_ms,
    })
}

/// 启动时需向本实例或已运行实例转发的初始交互视图意图。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StartupLaunchIntent {
    /// 后台常驻托盘启动（不主动弹出任何窗口）。
    Background,
    /// 打开设置中心（Domain 2 GPUI 宿主）。
    Settings,
    /// 打开快捷搜索框（Domain 2 GPUI 宿主，仅显式打开时才触发搜索域）。
    Search,
    /// 打开剪贴板面板（Domain 3 独立剪贴板 GPUI 宿主）。
    Clipboard,
    /// 打开待办清单视图（Domain 2 GPUI 宿主）。
    Todo,
    /// 打开划词/快捷翻译视图（Domain 2 GPUI 宿主）。
    Translate,
}

impl StartupLaunchIntent {
    /// 映射为跨实例 `WM_TOOLS3000_ACTIVATE` 消息的 `wParam` 动作码。
    pub const fn to_activate_wparam(self) -> Option<usize> {
        match self {
            Self::Background => None,
            Self::Settings => Some(ACTIVATE_ACTION_SHOW_SETTINGS),
            Self::Search => Some(ACTIVATE_ACTION_SHOW_SEARCH),
            Self::Clipboard => Some(ACTIVATE_ACTION_SHOW_CLIPBOARD),
            Self::Todo => Some(ACTIVATE_ACTION_SHOW_TODO),
            Self::Translate => Some(ACTIVATE_ACTION_SHOW_TRANSLATE),
        }
    }

    /// 从跨实例消息 `wParam` 还原启动意图。
    pub const fn from_activate_wparam(wparam: usize) -> Option<Self> {
        match wparam {
            ACTIVATE_ACTION_SHOW_SETTINGS => Some(Self::Settings),
            ACTIVATE_ACTION_SHOW_SEARCH => Some(Self::Search),
            ACTIVATE_ACTION_SHOW_CLIPBOARD => Some(Self::Clipboard),
            ACTIVATE_ACTION_SHOW_TODO => Some(Self::Todo),
            ACTIVATE_ACTION_SHOW_TRANSLATE => Some(Self::Translate),
            _ => None,
        }
    }
}

/// 主宿主解析后的强类型命令行配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostCliOptions {
    pub minimized: bool,
    /// 是否由系统开机自启通道 (`--autostart`) 拉起（用于启用两段式错峰调度）。
    pub autostart_launch: bool,
    pub open_settings: bool,
    pub open_search: bool,
    pub open_clipboard: bool,
    pub open_todo: bool,
    pub open_translate: bool,
    pub portable: bool,
    pub data_dir: Option<PathBuf>,
    pub namespace: Option<String>,
    pub probe_startup: bool,
    pub no_elevate: bool,
    pub quit: bool,
    pub version: bool,
    pub lifecycle_test_instance: bool,
    pub force_portable_search_service: bool,
    pub restart_pid: Option<u32>,
    pub migrate_data_dir: Option<PathBuf>,
    pub register_autostart: bool,
    pub unregister_autostart: bool,
    /// 跨账户 UAC 安装/提权辅助时指定的目标桌面交互用户名（`--for-user <User>`）。
    pub autostart_for_user: Option<String>,
    /// 显式覆盖 `--register-autostart` 的权限模式（`--autostart-admin` / `--autostart-standard`）。
    pub autostart_admin_override: Option<bool>,
    pub update_shortcuts: bool,
    pub unlock_path: Option<PathBuf>,
    pub quicklook_path: Option<PathBuf>,
    pub search_folder_path: Option<PathBuf>,
    pub dialog_add_favorite_path: Option<PathBuf>,
    pub picasa_open_path: Option<PathBuf>,
    pub pin_image_path: Option<PathBuf>,
    pub ocr_image_path: Option<PathBuf>,
    pub launch_workspace_id: Option<String>,
    pub shell_action_pair: Option<(String, PathBuf)>,
    pub open_todo_list: Option<String>,
    pub no_keep_warm: bool,
    pub open_settings_page: Option<String>,
    pub unknown_args: Vec<String>,
}

/// 命令行解析错误（例如带值参数缺少取值或命名空间含非法路径字符）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliParseError {
    MissingValue(&'static str),
    InvalidNamespace(String),
    InvalidRestartPid(String),
}

impl std::fmt::Display for CliParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingValue(flag) => write!(f, "命令行参数缺少值: {flag}"),
            Self::InvalidNamespace(raw) => {
                write!(
                    f,
                    "非法隔离命名空间 '{raw}'（仅允许 1..=64 位 ASCII 字母、数字、下划线与连字符）"
                )
            }
            Self::InvalidRestartPid(raw) => write!(f, "非法 --restart-pid 进程号: '{raw}'"),
        }
    }
}

impl std::error::Error for CliParseError {}

impl HostCliOptions {
    /// 从当前进程 `std::env::args()` 解析参数（自动跳过 argv[0]）。
    pub fn parse_from_env() -> Result<Self, CliParseError> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        Self::parse_args(&args)
    }

    /// 纯函数命令行解析（支持 `--flag value` 与 `--flag=value` 两种形态，大小写不敏感）。
    pub fn parse_args<S: AsRef<str>>(args: &[S]) -> Result<Self, CliParseError> {
        let mut opts = Self::default();
        let mut i = 0usize;

        while i < args.len() {
            let raw = args[i].as_ref();
            let (flag_part, inline_val) = match raw.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (raw, None),
            };
            let lower = flag_part.to_ascii_lowercase();

            match lower.as_str() {
                "--minimized" | "--silent" | "-m" => {
                    opts.minimized = true;
                }
                "--autostart" => {
                    opts.minimized = true;
                    opts.autostart_launch = true;
                }
                "--settings" => {
                    opts.open_settings = true;
                }
                "--open-settings" => {
                    opts.open_settings = true;
                    if let Some(v) = inline_val {
                        if !v.trim().is_empty() {
                            opts.open_settings_page = Some(v.trim().to_string());
                        }
                    } else if i + 1 < args.len() && !args[i + 1].as_ref().starts_with('-') {
                        i += 1;
                        let v = args[i].as_ref().trim();
                        if !v.is_empty() {
                            opts.open_settings_page = Some(v.to_string());
                        }
                    }
                }
                "--search" | "--show-search" => {
                    opts.open_search = true;
                }
                "--clipboard" => {
                    opts.open_clipboard = true;
                }
                "--todo" => {
                    opts.open_todo = true;
                }
                "--todo-list" => {
                    opts.open_todo = true;
                    if let Some(v) = inline_val {
                        if !v.trim().is_empty() {
                            opts.open_todo_list = Some(v.trim().to_string());
                        }
                    } else if i + 1 < args.len() && !args[i + 1].as_ref().starts_with('-') {
                        i += 1;
                        let v = args[i].as_ref().trim();
                        if !v.is_empty() {
                            opts.open_todo_list = Some(v.to_string());
                        }
                    }
                }
                "--pin-image" => {
                    let val = take_option_value("--pin-image", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--pin-image"));
                    }
                    opts.pin_image_path = Some(PathBuf::from(val.trim()));
                }
                "--ocr-image" => {
                    let val = take_option_value("--ocr-image", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--ocr-image"));
                    }
                    opts.ocr_image_path = Some(PathBuf::from(val.trim()));
                }
                "--launch-workspace" => {
                    let val = take_option_value("--launch-workspace", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--launch-workspace"));
                    }
                    opts.launch_workspace_id = Some(val.trim().to_string());
                }
                "--shell-action" => {
                    let act = take_option_value("--shell-action", inline_val, args, &mut i)?;
                    let path_val = take_option_value("--shell-action", None, args, &mut i)?;
                    if act.trim().is_empty() || path_val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--shell-action"));
                    }
                    opts.shell_action_pair =
                        Some((act.trim().to_string(), PathBuf::from(path_val.trim())));
                }
                "--translate" => {
                    opts.open_translate = true;
                }
                "--register-autostart" => {
                    opts.register_autostart = true;
                }
                "--unregister-autostart" => {
                    opts.unregister_autostart = true;
                }
                "--autostart-admin" => {
                    opts.autostart_admin_override = Some(true);
                }
                "--autostart-standard" => {
                    opts.autostart_admin_override = Some(false);
                }
                "--for-user" => {
                    let val = take_option_value("--for-user", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--for-user"));
                    }
                    opts.autostart_for_user = Some(val.trim().to_string());
                }
                "--update-shortcuts" => {
                    opts.update_shortcuts = true;
                }
                "--unlock" => {
                    let val = take_option_value("--unlock", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--unlock"));
                    }
                    opts.unlock_path = Some(PathBuf::from(val.trim()));
                }
                "--quicklook" => {
                    let val = take_option_value("--quicklook", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--quicklook"));
                    }
                    opts.quicklook_path = Some(PathBuf::from(val.trim()));
                }
                "--search-folder" => {
                    let val = take_option_value("--search-folder", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--search-folder"));
                    }
                    opts.search_folder_path = Some(PathBuf::from(val.trim()));
                }
                "--dialog-add-favorite" => {
                    let val = take_option_value("--dialog-add-favorite", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--dialog-add-favorite"));
                    }
                    opts.dialog_add_favorite_path = Some(PathBuf::from(val.trim()));
                }
                "--picasa-open" => {
                    let val = take_option_value("--picasa-open", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--picasa-open"));
                    }
                    opts.picasa_open_path = Some(PathBuf::from(val.trim()));
                }
                "--no-keep-warm" => {
                    opts.no_keep_warm = true;
                }
                "--portable" => {
                    opts.portable = true;
                }
                "--probe-startup" => {
                    opts.probe_startup = true;
                }
                "--no-elevate" => {
                    opts.no_elevate = true;
                }
                "--quit" | "--exit" => {
                    opts.quit = true;
                }
                "--version" | "-v" => {
                    opts.version = true;
                }
                "--lifecycle-test-instance" => {
                    opts.lifecycle_test_instance = true;
                }
                "--force-portable-search-service" => {
                    opts.force_portable_search_service = true;
                }
                "--data-dir" => {
                    let val = take_option_value("--data-dir", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--data-dir"));
                    }
                    opts.data_dir = Some(PathBuf::from(val.trim()));
                }
                "--namespace" => {
                    let val = take_option_value("--namespace", inline_val, args, &mut i)?;
                    let sanitized = sanitize_namespace_prefix(val)
                        .ok_or_else(|| CliParseError::InvalidNamespace(val.to_string()))?;
                    opts.namespace = Some(sanitized);
                }
                "--restart-pid" => {
                    let val = take_option_value("--restart-pid", inline_val, args, &mut i)?;
                    let pid = val
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| CliParseError::InvalidRestartPid(val.to_string()))?;
                    opts.restart_pid = Some(pid);
                }
                "--migrate-data-dir" => {
                    let val = take_option_value("--migrate-data-dir", inline_val, args, &mut i)?;
                    if val.trim().is_empty() {
                        return Err(CliParseError::MissingValue("--migrate-data-dir"));
                    }
                    opts.migrate_data_dir = Some(PathBuf::from(val.trim()));
                }
                _ => {
                    opts.unknown_args.push(raw.to_string());
                }
            }

            i += 1;
        }

        Ok(opts)
    }

    /// 解析最终交互启动意图（按优先级：`search` > `clipboard` > `todo` > `translate` > `settings` > `background`）。
    pub const fn launch_intent(&self) -> StartupLaunchIntent {
        if self.open_search {
            StartupLaunchIntent::Search
        } else if self.open_clipboard {
            StartupLaunchIntent::Clipboard
        } else if self.open_todo {
            StartupLaunchIntent::Todo
        } else if self.open_translate {
            StartupLaunchIntent::Translate
        } else if self.open_settings {
            StartupLaunchIntent::Settings
        } else {
            StartupLaunchIntent::Background
        }
    }

    /// 提取资源管理器右键 / CLI 触发的路径级受控动作 `(action, target_path)`。
    pub fn shell_action_request(&self) -> Option<(&str, &Path)> {
        if let Some((ref act, ref p)) = self.shell_action_pair {
            Some((act.as_str(), p.as_path()))
        } else if let Some(ref p) = self.pin_image_path {
            Some(("pin_image", p.as_path()))
        } else if let Some(ref p) = self.ocr_image_path {
            Some(("ocr_image", p.as_path()))
        } else if let Some(ref p) = self.search_folder_path {
            Some(("search_folder", p.as_path()))
        } else if let Some(ref p) = self.quicklook_path {
            Some(("quicklook", p.as_path()))
        } else if let Some(ref p) = self.dialog_add_favorite_path {
            Some(("dialog_add_favorite", p.as_path()))
        } else if let Some(ref p) = self.picasa_open_path {
            Some(("picasa_open", p.as_path()))
        } else {
            None
        }
    }

    /// 计算当前实例对应的单实例角色标识（测试实例按 PID 隔离，绝不与同机正式/开发宿主互锁）。
    pub fn instance_role(&self, current_pid: u32) -> String {
        if self.lifecycle_test_instance {
            format!("{LIFECYCLE_TEST_ROLE_PREFIX}_{current_pid}")
        } else {
            HOST_INSTANCE_ROLE.to_string()
        }
    }

    /// 将 CLI 参数与环境变量基线融合为最终生效的 `RuntimeNamespace`（CLI 显式参数优先于环境变量）。
    pub fn build_runtime_namespace(
        &self,
        base_env: RuntimeNamespace,
        exe_dir: &Path,
    ) -> RuntimeNamespace {
        let mut ns = base_env;
        if let Some(ref custom_ns) = self.namespace {
            ns.prefix = custom_ns.clone();
            // 显式指定隔离命名空间时，禁止隐式拉起共享 SCM 服务以防串台
            ns.allow_scm_service = false;
        }
        if let Some(ref custom_dir) = self.data_dir {
            ns.data_dir_override = Some(custom_dir.clone());
        } else if self.portable {
            ns.data_dir_override = Some(exe_dir.join("data"));
        }
        ns
    }
}

fn take_option_value<'a, S: AsRef<str>>(
    flag: &'static str,
    inline_val: Option<&'a str>,
    args: &'a [S],
    idx: &mut usize,
) -> Result<&'a str, CliParseError> {
    if let Some(v) = inline_val {
        return Ok(v);
    }
    let next = *idx + 1;
    if next >= args.len() {
        return Err(CliParseError::MissingValue(flag));
    }
    let val = args[next].as_ref();
    if val.starts_with("--") {
        return Err(CliParseError::MissingValue(flag));
    }
    *idx = next;
    Ok(val)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn parses_all_supported_flags_and_value_forms() {
        let opts = HostCliOptions::parse_args(&[
            "--minimized",
            "--settings",
            "--portable",
            "--data-dir",
            r"C:\sandbox\data",
            "--namespace=Tools3000RustQA",
            "--probe-startup",
            "--lifecycle-test-instance",
            "--no-elevate",
            "--restart-pid=4242",
        ])
        .expect("parse valid args");

        assert!(opts.minimized);
        assert!(opts.open_settings);
        assert!(opts.portable);
        assert_eq!(opts.data_dir, Some(PathBuf::from(r"C:\sandbox\data")));
        assert_eq!(opts.namespace.as_deref(), Some("Tools3000RustQA"));
        assert!(opts.probe_startup);
        assert!(opts.lifecycle_test_instance);
        assert!(opts.no_elevate);
        assert_eq!(opts.restart_pid, Some(4242));
        assert_eq!(opts.launch_intent(), StartupLaunchIntent::Settings);
        assert_eq!(opts.instance_role(9981), "LifecycleTest_9981");
    }

    #[test]
    fn parses_intent_precedence_and_control_flags() {
        let search = HostCliOptions::parse_args(&["--search", "--settings"]).unwrap();
        assert_eq!(search.launch_intent(), StartupLaunchIntent::Search);

        let clip = HostCliOptions::parse_args(&["--clipboard"]).unwrap();
        assert_eq!(clip.launch_intent(), StartupLaunchIntent::Clipboard);

        let todo = HostCliOptions::parse_args(&["--todo"]).unwrap();
        assert_eq!(todo.launch_intent(), StartupLaunchIntent::Todo);

        let trans = HostCliOptions::parse_args(&["--translate"]).unwrap();
        assert_eq!(trans.launch_intent(), StartupLaunchIntent::Translate);

        let quit = HostCliOptions::parse_args(&["--quit", "--version"]).unwrap();
        assert!(quit.quit);
        assert!(quit.version);
        assert_eq!(quit.launch_intent(), StartupLaunchIntent::Background);
    }

    #[test]
    fn rejects_invalid_namespace_and_missing_values() {
        assert!(matches!(
            HostCliOptions::parse_args(&["--namespace", r"..\BadNs"]),
            Err(CliParseError::InvalidNamespace(_))
        ));
        assert!(matches!(
            HostCliOptions::parse_args(&["--data-dir"]),
            Err(CliParseError::MissingValue("--data-dir"))
        ));
        assert!(matches!(
            HostCliOptions::parse_args(&["--data-dir", "--minimized"]),
            Err(CliParseError::MissingValue("--data-dir"))
        ));
        assert!(matches!(
            HostCliOptions::parse_args(&["--restart-pid", "abc"]),
            Err(CliParseError::InvalidRestartPid(_))
        ));
    }

    #[test]
    fn merges_cli_overrides_into_runtime_namespace() {
        let base = RuntimeNamespace::from_lookup(|_| None);
        let cli = HostCliOptions::parse_args(&[
            "--namespace",
            "Tools3000RustAppProbe",
            "--portable",
        ])
        .unwrap();
        let merged = cli.build_runtime_namespace(base, Path::new(r"D:\Tools3000Rust\bin"));
        assert_eq!(merged.prefix, "Tools3000RustAppProbe");
        assert!(!merged.allow_scm_service);
        assert_eq!(
            merged.data_dir_override,
            Some(PathBuf::from(r"D:\Tools3000Rust\bin\data"))
        );

        // 即使以 prod-namespace 编译（base 为生产态且 allow_scm_service=true），
        // 显式传入 --namespace <CustomNS> 仍必须 100% 物理隔离并强制关闭 SCM。
        let prod_base = RuntimeNamespace {
            prefix: t3k_isolation::constants::PROD_NAMESPACE_PREFIX.to_string(),
            data_dir_override: None,
            allow_scm_service: true,
            repo_isolation_root: None,
        };
        let iso_cli = HostCliOptions::parse_args(&[
            "--namespace",
            "Tools3000PackagedSmoke",
        ])
        .unwrap();
        let iso_merged =
            iso_cli.build_runtime_namespace(prod_base, Path::new(r"D:\Tools3000Rust\bin"));
        assert_eq!(iso_merged.prefix, "Tools3000PackagedSmoke");
        assert!(!iso_merged.allow_scm_service);
    }

    #[test]
    fn parses_migrate_data_dir_flag_forms_and_rejects_missing_value() {
        let opts1 = HostCliOptions::parse_args(&[
            "--migrate-data-dir",
            r"C:\Temp\Tools3000_migrate_1.json",
            "--namespace=Tools3000Test",
        ])
        .unwrap();
        assert_eq!(
            opts1.migrate_data_dir,
            Some(PathBuf::from(r"C:\Temp\Tools3000_migrate_1.json"))
        );
        assert_eq!(opts1.namespace.as_deref(), Some("Tools3000Test"));

        let opts2 = HostCliOptions::parse_args(&[
            "--migrate-data-dir=C:\\Temp\\Tools3000_migrate_2.json",
        ])
        .unwrap();
        assert_eq!(
            opts2.migrate_data_dir,
            Some(PathBuf::from(r"C:\Temp\Tools3000_migrate_2.json"))
        );

        assert!(matches!(
            HostCliOptions::parse_args(&["--migrate-data-dir"]),
            Err(CliParseError::MissingValue("--migrate-data-dir"))
        ));
    }

    #[test]
    fn parses_installer_short_lived_flags_and_settings_page() {
        let up = HostCliOptions::parse_args(&["--update-shortcuts"]).unwrap();
        assert!(up.update_shortcuts);
        assert!(!up.register_autostart);

        let reg = HostCliOptions::parse_args(&[
            "--register-autostart",
            "--autostart-admin",
            "--for-user",
            "Alice",
        ])
        .unwrap();
        assert!(reg.register_autostart);
        assert_eq!(reg.autostart_admin_override, Some(true));
        assert_eq!(reg.autostart_for_user.as_deref(), Some("Alice"));

        let unreg = HostCliOptions::parse_args(&["--unregister-autostart"]).unwrap();
        assert!(unreg.unregister_autostart);

        let boot = HostCliOptions::parse_args(&["--autostart", "--no-elevate"]).unwrap();
        assert!(boot.minimized);
        assert!(boot.autostart_launch);
        assert!(boot.no_elevate);

        let unlock = HostCliOptions::parse_args(&["--unlock", r"C:\Temp\locked.txt"]).unwrap();
        assert_eq!(unlock.unlock_path, Some(PathBuf::from(r"C:\Temp\locked.txt")));

        let page = HostCliOptions::parse_args(&["--open-settings", "capture"]).unwrap();
        assert!(page.open_settings);
        assert_eq!(page.open_settings_page.as_deref(), Some("capture"));
        assert_eq!(page.launch_intent(), StartupLaunchIntent::Settings);

        let show_search = HostCliOptions::parse_args(&["--show-search"]).unwrap();
        assert_eq!(show_search.launch_intent(), StartupLaunchIntent::Search);

        let todo_list = HostCliOptions::parse_args(&["--todo-list", "work"]).unwrap();
        assert_eq!(todo_list.launch_intent(), StartupLaunchIntent::Todo);

        let ql = HostCliOptions::parse_args(&[
            "--quicklook",
            r"D:\Docs\readme.md",
            "--no-keep-warm",
        ])
        .unwrap();
        assert_eq!(ql.quicklook_path, Some(PathBuf::from(r"D:\Docs\readme.md")));
        assert!(ql.no_keep_warm);
        assert_eq!(
            ql.shell_action_request(),
            Some(("quicklook", Path::new(r"D:\Docs\readme.md")))
        );

        let sf = HostCliOptions::parse_args(&[r#"--search-folder=D:""#]).unwrap();
        assert_eq!(
            sf.shell_action_request(),
            Some(("search_folder", Path::new(r#"D:""#)))
        );
    }

    #[test]
    fn shell_action_cli_request_roundtrips_and_normalizes_drive_root() {
        let dir = std::env::temp_dir().join(format!("t3k_cli_shell_act_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_cli_shell_action_request(&dir, "quicklook", r#"D:""#).unwrap();
        let req = consume_cli_shell_action_request(&dir).expect("consume quicklook req");
        assert_eq!(req.action, "quicklook");
        assert_eq!(req.target_path, r"D:\");
        assert!(consume_cli_shell_action_request(&dir).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
