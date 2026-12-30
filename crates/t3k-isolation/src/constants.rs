//! 隔离层不可变规则常量（全大写蛇形命名，零魔术字面量）。

/// 生产默认运行时命名空间前缀。
pub const PROD_NAMESPACE_PREFIX: &str = "Tools3000";

/// 开发/沙箱默认运行时命名空间前缀（物理隔离并行 Tools3000 C++ 会话）。
pub const DEV_NAMESPACE_PREFIX: &str = "Tools3000RustDev";

/// 环境变量：显式覆写运行时命名空间前缀。
pub const ENV_RUNTIME_NS: &str = "TOOLS3000_RUNTIME_NS";

/// 环境变量：显式覆写沙箱/隔离数据根目录。
pub const ENV_DATA_DIR: &str = "TOOLS3000_DATA_DIR";

/// 环境变量：是否允许操作 Windows SCM 全局服务（开发沙箱默认关闭）。
pub const ENV_ALLOW_SCM_SERVICE: &str = "TOOLS3000_ALLOW_SCM_SERVICE";

/// 环境变量：限定测试清理仅允许作用于该仓库根目录内的进程。
pub const ENV_REPO_ISOLATION_ROOT: &str = "TOOLS3000_REPO_ISOLATION_ROOT";

/// 命名空间前缀最大长度（防止突破 Win32 Named Pipe 256 字符上限）。
pub const MAX_NAMESPACE_PREFIX_LEN: usize = 48;

/// 当用户 SID 缺失或校验失败时的 Fail-Closed 安全回退 SDDL（仅 Owner/Admins/SYSTEM）。
pub const FALLBACK_PIPE_SDDL: &str = "D:P(A;;GA;;;OW)(A;;GA;;;BA)(A;;GA;;;SY)";

/// 允许 Medium-IL 进程访问的强制完整性标签（保障 GPUI Medium-IL 宿主原生 OLE 拖放通信）。
pub const MEDIUM_IL_SACL_SUFFIX: &str = "S:(ML;;NW;;;ME)";

/// 便携版标记文件名（兼容既有 Tools3000 绿色便携部署契约）。
pub const PORTABLE_FLAG_FILE: &str = "portable.flag";

/// 安装版卸载器文件名（存在该文件时禁用便携自动嗅探，防安装目录误判）。
pub const UNINSTALLER_EXE_FILE: &str = "unins000.exe";

/// UIPI 拦截提示每 `(session_id, target_exe)` 冷却时长（10 分钟 = 600,000 毫秒）。
pub const UIPI_HINT_COOLDOWN_MS: u64 = 10 * 60 * 1000;

/// UIPI 提示节流器最大追踪条目数（防止长会话无限内存增长）。
pub const UIPI_THROTTLE_MAX_ENTRIES: usize = 256;

/// Windows Mandatory Integrity RID 常量。
pub const SECURITY_MANDATORY_UNTRUSTED_RID_VAL: u32 = 0x0000_0000;
pub const SECURITY_MANDATORY_LOW_RID_VAL: u32 = 0x0000_1000;
pub const SECURITY_MANDATORY_MEDIUM_RID_VAL: u32 = 0x0000_2000;
pub const SECURITY_MANDATORY_MEDIUM_PLUS_RID_VAL: u32 = 0x0000_2100;
pub const SECURITY_MANDATORY_HIGH_RID_VAL: u32 = 0x0000_3000;
pub const SECURITY_MANDATORY_SYSTEM_RID_VAL: u32 = 0x0000_4000;
pub const SECURITY_MANDATORY_PROTECTED_PROCESS_RID_VAL: u32 = 0x0000_5000;
