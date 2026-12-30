//! 命令行参数、环境变量与运行端点解析（纯函数可测 + 严格安全边界）。

use std::path::PathBuf;

use t3k_isolation::{RuntimeNamespace, is_valid_windows_sid, sanitize_namespace_prefix};

use crate::ipc::protocol::{
    KERNEL_AUTH_PIPE_NAME, is_valid_pipe_token, make_token_pipe_name, make_user_sid_pipe_name,
};

/// 环境变量：覆盖用户/测试数据目录（非 LocalSystem 生效）。
pub const ENV_TOOLS3000_DATA_ROOT: &str = "TOOLS3000_DATA_ROOT";
/// 环境变量：仅限自动化测试隔离扫描单个指定盘符。
pub const ENV_TOOLS3000_TEST_ONLY_DRIVE: &str = "TOOLS3000_TEST_ONLY_DRIVE";
/// 环境变量：E2E/便携隔离管道令牌（32 位小写十六进制）。
pub const ENV_TOOLS3000_PIPE_TOKEN: &str = "TOOLS3000_PIPE_TOKEN";
/// 环境变量：启用 E2E 测试端点兼容绑定。
pub const ENV_TOOLS3000_E2E: &str = "TOOLS3000_E2E";
/// 进程外短命 COM IFilter Worker 标志（最高优先级拦截）。
pub const CLI_FLAG_IFILTER_WORKER: &str = "--ifilter-worker";
/// 交互调试控制台模式标志。
pub const CLI_FLAG_DEBUG: &str = "--debug";
/// 独立便携隔离模式标志（强校验 --pipe-token 与 --client-sid 且不抢占全局生产服务）。
pub const CLI_FLAG_PORTABLE_ISOLATED: &str = "--portable-isolated";

/// 原始解析后的命令行选项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedCliArgs {
    pub ifilter_worker: bool,
    pub debug_console: bool,
    pub portable_isolated: bool,
    pub e2e_mode: bool,
    pub pipe_token: Option<String>,
    pub has_pipe_token_arg: bool,
    pub client_sid: Option<String>,
    pub has_client_sid_arg: bool,
    pub custom_db_dir: Option<PathBuf>,
    pub test_only_drive: Option<char>,
    pub namespace: Option<String>,
}

/// 校验与端点裁决后的运行配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceEndpointConfig {
    pub primary_pipe_name: String,
    pub primary_client_sid: Option<String>,
    pub compat_pipe_name: Option<String>,
    pub compat_client_sid: Option<String>,
    pub use_kernel_service_sddl: bool,
    pub isolated_portable_token: Option<String>,
    pub custom_db_dir: Option<PathBuf>,
    pub test_only_drive: Option<char>,
    pub namespace: RuntimeNamespace,
}

/// 快速检查命令行中是否包含 `--ifilter-worker`（用于在初始化任何日志/锁前第一时间拦截）。
pub fn is_ifilter_worker_invocation<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .skip(1)
        .any(|a| a.as_ref() == CLI_FLAG_IFILTER_WORKER)
}

/// 解析命令行参数与环境变量（纯函数，支持单元测试无副作用注入）。
pub fn parse_cli_args<I, S, F>(args: I, mut env_lookup: F) -> ParsedCliArgs
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
    F: FnMut(&str) -> Option<String>,
{
    let mut parsed = ParsedCliArgs::default();
    let raw_list: Vec<String> = args.into_iter().skip(1).map(|a| a.as_ref().to_string()).collect();
    let mut i = 0usize;
    while i < raw_list.len() {
        let arg = raw_list[i].as_str();
        if arg == CLI_FLAG_IFILTER_WORKER {
            parsed.ifilter_worker = true;
        } else if arg == CLI_FLAG_DEBUG {
            parsed.debug_console = true;
        } else if arg == CLI_FLAG_PORTABLE_ISOLATED {
            parsed.portable_isolated = true;
        } else if let Some(val) = arg.strip_prefix("--pipe-token=") {
            parsed.has_pipe_token_arg = true;
            parsed.pipe_token = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--client-sid=") {
            parsed.has_client_sid_arg = true;
            parsed.client_sid = Some(val.to_string());
        } else if let Some(val) = arg.strip_prefix("--db-dir=") {
            let unquoted = strip_matching_quotes(val);
            if !unquoted.is_empty() {
                parsed.custom_db_dir = Some(PathBuf::from(unquoted));
            }
        } else if let Some(val) = arg.strip_prefix("--namespace=") {
            if let Some(clean) = sanitize_namespace_prefix(strip_matching_quotes(val)) {
                parsed.namespace = Some(clean);
            }
        } else if arg == "--namespace" && i + 1 < raw_list.len() {
            i += 1;
            if let Some(clean) = sanitize_namespace_prefix(strip_matching_quotes(&raw_list[i])) {
                parsed.namespace = Some(clean);
            }
        }
        i += 1;
    }

    if let Some(e2e_env) = env_lookup(ENV_TOOLS3000_E2E) {
        let t = e2e_env.trim();
        if t == "1" || t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("yes") {
            parsed.e2e_mode = true;
        }
    }

    if parsed.pipe_token.is_none()
        && (parsed.portable_isolated || parsed.e2e_mode)
        && let Some(tok_env) = env_lookup(ENV_TOOLS3000_PIPE_TOKEN)
    {
        let trimmed = tok_env.trim();
        if !trimmed.is_empty() {
            parsed.has_pipe_token_arg = true;
            parsed.pipe_token = Some(trimmed.to_string());
        }
    }

    if let Some(drive_env) = env_lookup(ENV_TOOLS3000_TEST_ONLY_DRIVE) {
        let trimmed = drive_env.trim();
        if let Some(ch) = trimmed.chars().next()
            && ch.is_ascii_alphabetic()
        {
            parsed.test_only_drive = Some(ch.to_ascii_uppercase());
        }
    }
    parsed
}

fn strip_matching_quotes(mut s: &str) -> &str {
    while s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = &s[1..s.len() - 1];
    }
    s
}

/// 将 CLI 显式 `--namespace` 覆盖融合进环境变量基线，返回 `(生效命名空间, 是否激活自定义隔离命名空间)`。
///
/// 关键保证：
/// - 启用 `prod-namespace` 编译的二进制在命令行显式传入 `--namespace <CustomNS>` 时，强制覆写前缀、
///   关闭 `allow_scm_service` 并标记自定义隔离，100% 与宿主生产服务物理隔离；
/// - 命令行传入 `--namespace Tools3000`（如 SCM `binPath` 注册参数）时保留生产态 `allow_scm_service`。
pub fn resolve_service_runtime_namespace(
    parsed: &ParsedCliArgs,
    mut base_ns: RuntimeNamespace,
    env_has_runtime_ns: bool,
) -> (RuntimeNamespace, bool) {
    if let Some(ref cli_ns) = parsed.namespace {
        let is_custom = cli_ns != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        base_ns.prefix = cli_ns.clone();
        if is_custom {
            base_ns.allow_scm_service = false;
        }
        return (base_ns, is_custom);
    }
    let is_custom =
        env_has_runtime_ns && base_ns.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
    (base_ns, is_custom)
}

/// 根据命令行、进程身份与隔离命名空间裁决最终命名管道端点与单实例配置。
///
/// 关键保护铁律：
/// 1. `--pipe-token` 或 `--client-sid` 传参畸形时立即 Fail-Closed 拒绝启动；
/// 2. `--portable-isolated` 强制同时要求合法 `--pipe-token` 与 `--client-sid`，绝不绑定全局端点；
/// 3. `LocalSystem` 忽略 `--db-dir`，默认发布内核鉴权管道 `Tools3000SearchPipe_KernelAuth`；
/// 4. 非 `prod-namespace` 沙箱且显式配置 `TOOLS3000_RUNTIME_NS` 时，自动给非隔离端点加命名空间前缀隔离。
pub fn resolve_endpoint_config(
    parsed: &ParsedCliArgs,
    is_local_system: bool,
    process_user_sid: Option<&str>,
    namespace: RuntimeNamespace,
    custom_runtime_ns_active: bool,
) -> Result<ServiceEndpointConfig, String> {
    let token_pipe = parsed
        .pipe_token
        .as_deref()
        .filter(|t| is_valid_pipe_token(t))
        .and_then(make_token_pipe_name);

    let sid_valid = parsed
        .client_sid
        .as_deref()
        .is_some_and(is_valid_windows_sid);

    if (parsed.has_client_sid_arg && !sid_valid) || (parsed.has_pipe_token_arg && token_pipe.is_none()) {
        return Err("malformed per-user IPC endpoint arguments (--pipe-token / --client-sid)".to_string());
    }

    // LocalSystem 强制忽略 --db-dir，防止提权路径劫持
    let effective_db_dir = if is_local_system {
        None
    } else {
        parsed.custom_db_dir.clone()
    };

    if parsed.portable_isolated {
        let (Some(pipe_name), Some(sid), Some(tok)) = (
            token_pipe,
            parsed.client_sid.as_ref().filter(|s| is_valid_windows_sid(s)),
            parsed.pipe_token.as_ref().filter(|t| is_valid_pipe_token(t)),
        ) else {
            return Err("isolated portable service requires valid --pipe-token and --client-sid".to_string());
        };
        return Ok(ServiceEndpointConfig {
            primary_pipe_name: pipe_name,
            primary_client_sid: Some(sid.clone()),
            compat_pipe_name: None,
            compat_client_sid: None,
            use_kernel_service_sddl: false,
            isolated_portable_token: Some(tok.clone()),
            custom_db_dir: effective_db_dir,
            test_only_drive: parsed.test_only_drive,
            namespace,
        });
    }

    let apply_ns_prefix = |pipe: String| -> String {
        if custom_runtime_ns_active
            && namespace.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX
            && let Some(rest) = pipe.strip_prefix(r"\\.\pipe\")
        {
            return format!(r"\\.\pipe\{}_{rest}", namespace.prefix);
        }
        pipe
    };

    if is_local_system {
        let compat_pipe = if sid_valid { token_pipe.map(apply_ns_prefix) } else { None };
        let compat_sid = if compat_pipe.is_some() {
            parsed.client_sid.clone()
        } else {
            None
        };
        return Ok(ServiceEndpointConfig {
            primary_pipe_name: apply_ns_prefix(KERNEL_AUTH_PIPE_NAME.to_string()),
            primary_client_sid: None,
            compat_pipe_name: compat_pipe,
            compat_client_sid: compat_sid,
            use_kernel_service_sddl: true,
            isolated_portable_token: None,
            custom_db_dir: None,
            test_only_drive: parsed.test_only_drive,
            namespace,
        });
    }

    let effective_sid = if sid_valid {
        parsed.client_sid.clone()
    } else {
        process_user_sid
            .filter(|s| is_valid_windows_sid(s))
            .map(ToOwned::to_owned)
    };
    let Some(sid) = effective_sid else {
        return Err("unable to resolve valid user SID for standalone endpoint".to_string());
    };
    let Some(sid_pipe) = make_user_sid_pipe_name(&sid) else {
        return Err("failed to derive per-user SID pipe name".to_string());
    };
    let primary_pipe = apply_ns_prefix(sid_pipe);
    let compat_pipe = token_pipe
        .map(|p| if parsed.e2e_mode { p } else { apply_ns_prefix(p) })
        .filter(|p| p != &primary_pipe);
    let compat_sid = if compat_pipe.is_some() {
        Some(sid.clone())
    } else {
        None
    };

    Ok(ServiceEndpointConfig {
        primary_pipe_name: primary_pipe,
        primary_client_sid: Some(sid),
        compat_pipe_name: compat_pipe,
        compat_client_sid: compat_sid,
        use_kernel_service_sddl: false,
        isolated_portable_token: None,
        custom_db_dir: effective_db_dir,
        test_only_drive: parsed.test_only_drive,
        namespace,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn honors_env_pipe_token_when_e2e_or_portable_isolated() {
        let tok = "0123456789abcdef0123456789abcdef";
        let sid = "S-1-5-21-1000-2000-3000-1001";
        let ns = RuntimeNamespace::from_lookup(|k| {
            if k == "TOOLS3000_RUNTIME_NS" {
                Some("Tools3000RustE2E".to_string())
            } else {
                None
            }
        });

        // 1. --portable-isolated 从 TOOLS3000_PIPE_TOKEN 读取令牌
        let iso = parse_cli_args(
            [
                "Tools3000_Service.exe",
                "--portable-isolated",
                &format!("--client-sid={sid}"),
            ],
            |k| match k {
                "TOOLS3000_PIPE_TOKEN" => Some(tok.to_string()),
                _ => None,
            },
        );
        let ep_iso = resolve_endpoint_config(&iso, false, Some(sid), ns.clone(), true).unwrap();
        assert_eq!(
            ep_iso.primary_pipe_name,
            format!(r"\\.\pipe\Tools3000SearchPipe-{tok}")
        );

        // 2. TOOLS3000_E2E=1 时即使未传 --portable-isolated，也直接监听 Tools3000SearchPipe-<token>
        let e2e = parse_cli_args(["Tools3000_Service.exe"], |k| match k {
            "TOOLS3000_E2E" => Some("1".to_string()),
            "TOOLS3000_PIPE_TOKEN" => Some(tok.to_string()),
            _ => None,
        });
        let ep_e2e = resolve_endpoint_config(&e2e, false, Some(sid), ns, true).unwrap();
        assert_eq!(
            ep_e2e.compat_pipe_name.as_deref(),
            Some(r"\\.\pipe\Tools3000SearchPipe-0123456789abcdef0123456789abcdef")
        );
    }

    #[test]
    fn cli_namespace_overrides_prod_base_while_preserving_prod_scm_flag() {
        let prod_base = RuntimeNamespace {
            prefix: t3k_isolation::constants::PROD_NAMESPACE_PREFIX.to_string(),
            data_dir_override: None,
            allow_scm_service: true,
            repo_isolation_root: None,
        };

        let custom_cli = parse_cli_args(
            ["Tools3000_Service.exe", "--namespace", "Tools3000RustSmoke"],
            |_| None,
        );
        let (custom_ns, custom_active) =
            resolve_service_runtime_namespace(&custom_cli, prod_base.clone(), false);
        assert_eq!(custom_ns.prefix, "Tools3000RustSmoke");
        assert!(!custom_ns.allow_scm_service);
        assert!(custom_active);

        let eq_cli = parse_cli_args(
            ["Tools3000_Service.exe", "--namespace=Tools3000"],
            |_| None,
        );
        let (prod_ns, prod_custom_active) =
            resolve_service_runtime_namespace(&eq_cli, prod_base, false);
        assert_eq!(prod_ns.prefix, "Tools3000");
        assert!(prod_ns.allow_scm_service);
        assert!(!prod_custom_active);
    }
}
