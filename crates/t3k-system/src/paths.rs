//! 4 级数据目录寻址优先级引擎与数据条目白名单。
//!
//! 严格对照原 C++ `WinUtilsPaths.cpp` 并深度融合 `t3k-isolation::RuntimeNamespace`：
//! 1. **Env 覆写**：`TOOLS3000_DATA_ROOT` / `TOOLS3000_DATA_DIR`（仅接受绝对路径）；
//! 2. **Portable 绿色便携模式**：同级存在 `.tools3000` / `data` / `portable_data`，或存在
//!    `portable.flag` 且不存在 `unins000.exe`（100% 忽略 HKCU 自定义指针）；
//! 3. **HKCU `DataDir` 注册表指针**：基于 `windows-registry 0.101.0` 只读查询，严格校验本地盘绝对子目录、
//!    非 UNC/设备路径、非 `%SystemRoot%`、无重解析点且可写；**驱动器离线或不可写时仅只读回退并置位
//!    `fallback_active = true`，绝不清空或篡改 HKCU 注册表**；
//! 4. **默认标准目录**：回退至 `%LOCALAPPDATA%\<RuntimeNamespace.prefix>`。

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use t3k_isolation::constants::ENV_DATA_DIR;
use t3k_isolation::{RuntimeNamespace, detect_portable_data_dir};

use crate::constants::{
    CUSTOM_DATA_DIR_REG_VALUE_NAME, DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY, ENV_DATA_ROOT,
};
use crate::fs_atomic::{normalize_win_separators, path_contains_reparse_point};

/// 数据目录最终生效来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DataDirSource {
    EnvOverride,
    Portable,
    CustomRegistry,
    DefaultStandard,
}

/// 4 级数据目录寻址解析结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedDataDir {
    pub path: PathBuf,
    pub source: DataDirSource,
    /// 为 `true` 表示 HKCU 中存在自定义 `DataDir` 配置，但目标卷离线/不可写/不安全，
    /// 已安全只读回退默认目录且保持原注册表指针未被篡改。
    pub registry_fallback_active: bool,
    /// 读取到的原始注册表配置路径（仅诊断与回退提示用）。
    pub configured_registry_dir: Option<PathBuf>,
}

/// 依赖注入寻址输入上下文（支持 100% 确定性零注册表/零环境变量污染并发单测）。
#[derive(Debug, Clone)]
pub struct DataDirResolveInput {
    pub env_data_root: Option<String>,
    pub env_data_dir: Option<String>,
    pub exe_dir: PathBuf,
    pub default_local_appdata_root: PathBuf,
    pub namespace_prefix: String,
    pub registry_data_dir: Option<String>,
    pub windows_dir: Option<PathBuf>,
}

/// 去除首尾空白与成对双引号（兼容用户手工写入带引号的注册表路径）。
pub fn trim_path_text(raw: &str) -> String {
    let mut s = raw.trim_end_matches('\0').trim().to_string();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim().to_string();
    }
    s
}

/// 判定是否为 UNC 共享或 `\\.\` 设备命名空间路径（放行 `\\?\C:\...` 本地扩展长路径）。
pub fn is_unc_or_device_path(raw: &str) -> bool {
    let b = raw.as_bytes();
    if b.len() >= 7
        && raw.starts_with(r"\\?\")
        && b[4].is_ascii_alphabetic()
        && b[5] == b':'
        && (b[6] == b'\\' || b[6] == b'/')
    {
        return false;
    }
    b.len() >= 2 && ((b[0] == b'\\' && b[1] == b'\\') || (b[0] == b'/' && b[1] == b'/'))
}

fn normalize_compare_path(raw: &str) -> String {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let mut out = normalize_win_separators(stripped).to_ascii_lowercase();
    while out.len() > 3 && out.ends_with('\\') {
        out.pop();
    }
    out
}

fn is_under_directory_prefix(norm_target: &str, norm_base: &str) -> bool {
    if norm_base.is_empty() || norm_target.len() < norm_base.len() {
        return false;
    }
    if !norm_target.starts_with(norm_base) {
        return false;
    }
    norm_target.len() == norm_base.len() || norm_target.as_bytes()[norm_base.len()] == b'\\'
}

/// 判定是否为本地驱动器下的具体子目录（严格排除盘符根目录 `C:\`、相对路径、UNC 与设备路径）。
pub fn is_local_drive_subdirectory(raw: &str) -> bool {
    if is_unc_or_device_path(raw) {
        return false;
    }
    let norm = normalize_compare_path(raw);
    let b = norm.as_bytes();
    norm.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

/// 校验自定义数据目录目标是否安全且本地可写（绝不允许落入 `%SystemRoot%`、重解析点或只读/离线卷）。
pub fn validate_and_probe_custom_data_dir(
    candidate: &Path,
    windows_dir: Option<&Path>,
) -> bool {
    let raw = candidate.to_string_lossy();
    if !candidate.is_absolute() || !is_local_drive_subdirectory(&raw) {
        return false;
    }

    if let Some(win_dir) = windows_dir {
        let norm_cand = normalize_compare_path(&raw);
        let norm_win = normalize_compare_path(&win_dir.to_string_lossy());
        if is_under_directory_prefix(&norm_cand, &norm_win) {
            return false;
        }
    }

    if path_contains_reparse_point(candidate) {
        return false;
    }

    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::core::PCWSTR;
        const DRIVE_UNKNOWN: u32 = 0;
        const DRIVE_NO_ROOT_DIR: u32 = 1;
        const DRIVE_CDROM: u32 = 5;

        let norm = normalize_compare_path(&raw);
        let drive_upper = norm.as_bytes()[0].to_ascii_uppercase() as u16;
        let root_w: [u16; 4] = [drive_upper, b':' as u16, b'\\' as u16, 0];
        // SAFETY: root_w 为以 NUL 结尾的有效 UTF-16 卷根路径。
        let dt = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
        if dt == DRIVE_UNKNOWN || dt == DRIVE_NO_ROOT_DIR || dt == DRIVE_CDROM {
            return false;
        }
    }

    // 探测目录存在或可创建，并做一次极轻量的只写探针（完成后立即清理）
    if candidate.exists() {
        if !candidate.is_dir() {
            return false;
        }
    } else if fs::create_dir_all(candidate).is_err() {
        return false;
    }

    let probe_name = format!(
        ".t3k_write_probe_{}_{}.tmp",
        std::process::id(),
        crate::safe_path::default_monotonic_clock_ms()
    );
    let probe_path = candidate.join(probe_name);
    let write_ok = fs::write(&probe_path, b"1").is_ok();
    let _ = fs::remove_file(&probe_path);
    write_ok
}

/// 纯只读读取 `HKCU\<subkey>\DataDir`（绝不写或篡改注册表）。
pub fn read_configured_custom_data_dir_from_registry(subkey: &str) -> Option<PathBuf> {
    #[cfg(windows)]
    {
        let key = windows_registry::CURRENT_USER.open(subkey).ok()?;
        let raw = key.get_string(CUSTOM_DATA_DIR_REG_VALUE_NAME).ok()?;
        let cleaned = trim_path_text(&raw);
        (!cleaned.is_empty()).then(|| PathBuf::from(cleaned))
    }
    #[cfg(not(windows))]
    {
        let _ = subkey;
        None
    }
}

/// 便携/历史只读兼容指针读取：仅当 `<exe_dir>\custom_data_dir.txt` 存在时只读解析首行本地路径，
/// 标准安装模式下绝不向 `Program Files` 等安装目录写此文件。
pub fn read_portable_compat_custom_data_dir_txt(exe_dir: &Path) -> Option<PathBuf> {
    let txt_path = exe_dir.join("custom_data_dir.txt");
    let content = fs::read_to_string(txt_path).ok()?;
    let first_line = content.lines().next().unwrap_or("");
    let cleaned = trim_path_text(first_line);
    if cleaned.is_empty() {
        return None;
    }
    let p = PathBuf::from(&cleaned);
    let safe_local = p.is_absolute()
        && is_local_drive_subdirectory(&cleaned)
        && !p
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && !path_contains_reparse_point(&p);
    safe_local.then_some(p)
}

fn is_safe_env_data_dir_candidate(
    cleaned: &str,
    path: &Path,
    windows_dir: Option<&Path>,
) -> bool {
    if !path.is_absolute()
        || is_unc_or_device_path(cleaned)
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    #[cfg(windows)]
    if !is_local_drive_subdirectory(cleaned) {
        return false;
    }
    if let Some(w) = windows_dir
        && is_under_directory_prefix(
            &normalize_compare_path(cleaned),
            &normalize_compare_path(&w.to_string_lossy()),
        )
    {
        return false;
    }
    !path_contains_reparse_point(path)
}

/// 4 级优先级数据目录核心解析函数（支持可注入可写校验器，100% 离线确定性单测）。
pub fn resolve_data_dir_with_probe<F>(
    input: &DataDirResolveInput,
    mut probe_custom_dir: F,
) -> ResolvedDataDir
where
    F: FnMut(&Path) -> bool,
{
    // 1. 环境变量最高优先级（`TOOLS3000_DATA_ROOT` -> `TOOLS3000_DATA_DIR`）：
    //    仅接受绝对本地安全子目录，拒绝 `%SystemRoot%`、重解析点、UNC/设备路径及 `..` 穿越，
    //    同时保持 `.sandbox` 与单测临时目录正常放行。
    for raw in [&input.env_data_root, &input.env_data_dir]
        .into_iter()
        .flatten()
    {
        let cleaned = trim_path_text(raw);
        if !cleaned.is_empty() {
            let path = PathBuf::from(&cleaned);
            if is_safe_env_data_dir_candidate(&cleaned, &path, input.windows_dir.as_deref()) {
                return ResolvedDataDir {
                    path,
                    source: DataDirSource::EnvOverride,
                    registry_fallback_active: false,
                    configured_registry_dir: None,
                };
            }
        }
    }

    // 2. 便携模式（存在 `.tools3000` / `data` / `portable_data`，或存在 `portable.flag` 且无 `unins000.exe`）
    if let Some(portable_dir) = detect_portable_data_dir(&input.exe_dir) {
        return ResolvedDataDir {
            path: portable_dir,
            source: DataDirSource::Portable,
            registry_fallback_active: false,
            configured_registry_dir: None,
        };
    }

    // 3. 标准安装模式 HKCU `DataDir` 注册表自定义指针（离线/不可写时优雅回退且绝不篡改注册表）
    let mut registry_fallback_active = false;
    let configured_registry_dir = input
        .registry_data_dir
        .as_deref()
        .map(trim_path_text)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);

    if let Some(ref reg_dir) = configured_registry_dir {
        let raw = reg_dir.to_string_lossy();
        let syntax_ok = reg_dir.is_absolute()
            && is_local_drive_subdirectory(&raw)
            && !input.windows_dir.as_ref().is_some_and(|w| {
                is_under_directory_prefix(
                    &normalize_compare_path(&raw),
                    &normalize_compare_path(&w.to_string_lossy()),
                )
            });

        if syntax_ok && probe_custom_dir(reg_dir) {
            return ResolvedDataDir {
                path: reg_dir.clone(),
                source: DataDirSource::CustomRegistry,
                registry_fallback_active: false,
                configured_registry_dir,
            };
        }
        registry_fallback_active = true;
    }

    // 4. 默认标准目录：`%LOCALAPPDATA%\<RuntimeNamespace.prefix>`
    let default_dir = input.default_local_appdata_root.join(&input.namespace_prefix);
    ResolvedDataDir {
        path: default_dir,
        source: DataDirSource::DefaultStandard,
        registry_fallback_active,
        configured_registry_dir,
    }
}

/// 便捷无参入口：按当前进程隔离环境解析数据目录（SSOT）。
pub fn resolve_current_app_data_directory() -> ResolvedDataDir {
    resolve_app_data_directory(&RuntimeNamespace::from_env())
}

/// 真实运行态 4 级数据目录解析入口（自动衔接 `t3k-isolation::RuntimeNamespace`）。
pub fn resolve_app_data_directory(ns: &RuntimeNamespace) -> ResolvedDataDir {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."));

    let default_local_appdata = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| exe_dir.join("data"));

    let windows_dir = std::env::var_os("SystemRoot").map(PathBuf::from);

    let reg_subkey = if ns.prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX {
        DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY.to_string()
    } else {
        format!(r"Software\{}", ns.prefix)
    };
    let registry_data_dir = read_configured_custom_data_dir_from_registry(&reg_subkey)
        .or_else(|| read_portable_compat_custom_data_dir_txt(&exe_dir))
        .map(|p| p.to_string_lossy().to_string());

    let input = DataDirResolveInput {
        env_data_root: std::env::var(ENV_DATA_ROOT).ok(),
        env_data_dir: ns
            .data_dir_override
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .or_else(|| std::env::var(ENV_DATA_DIR).ok()),
        exe_dir,
        default_local_appdata_root: default_local_appdata,
        namespace_prefix: ns.prefix.clone(),
        registry_data_dir,
        windows_dir: windows_dir.clone(),
    };

    resolve_data_dir_with_probe(&input, |cand| {
        validate_and_probe_custom_data_dir(cand, windows_dir.as_deref())
    })
}

/// 已知 Tools3000 合法数据根目录一级条目白名单（41 项，与 `WinUtilsPaths.cpp` 1:1 对齐）。
pub const KNOWN_DATA_ENTRIES: &[&str] = &[
    "config",
    "clipboard",
    "todo",
    "pins",
    "gestures",
    "translate",
    "ocr",
    "models",
    "cache",
    "backups",
    "logs",
    "exports",
    "crashdumps",
    "crashes",
    "temp",
    "search",
    "plugins",
    "history",
    "screenshots",
    "recordings",
    "thumbnails",
    "studio",
    "data",
    "stats",
    "locales",
    "updates",
    "feedback",
    "folder_indexes",
    "studio_recovery",
    "webview2_data",
    "tools3000.db",
    "tools3000.db.delta",
    "feedback_history.json",
    "search_history.json",
    "run_history.json",
    "todo_layout.json",
    "config.json",
    "config.json.bak",
    "launcher_frecency.json",
    "run history.csv",
    "search history.csv",
];

/// 判断一级子目录/文件名是否属于已知 Tools3000 数据条目白名单（大小写不敏感）。
pub fn is_known_tools3000_data_entry(name: &str) -> bool {
    !name.is_empty()
        && KNOWN_DATA_ENTRIES
            .iter()
            .any(|&entry| entry.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("t3k_paths_{tag}_{}_{}", std::process::id(), id));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn four_tier_priority_env_portable_registry_default_and_offline_fallback() {
        let exe_dir = unique_dir("priority");
        let default_root = exe_dir.join("LocalAppData");
        let custom_reg = exe_dir.join("CustomData");

        // Tier 1: Env 覆写压倒一切（即便存在 portable.flag 和注册表）
        fs::write(exe_dir.join("portable.flag"), b"").unwrap();
        let env_target = exe_dir.join("EnvOverrideDir");
        let r1 = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: Some(env_target.to_string_lossy().to_string()),
                env_data_dir: None,
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: Some(custom_reg.to_string_lossy().to_string()),
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| true,
        );
        assert_eq!(r1.source, DataDirSource::EnvOverride);
        assert_eq!(r1.path, env_target);
        assert!(!r1.registry_fallback_active);

        // Tier 2: Portable（有 portable.flag 且无 unins000.exe -> 忽略注册表）
        let r2 = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: None,
                env_data_dir: None,
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: Some(custom_reg.to_string_lossy().to_string()),
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| true,
        );
        assert_eq!(r2.source, DataDirSource::Portable);
        assert_eq!(r2.path, exe_dir.join("data"));

        // 存在 unins000.exe 时禁用 portable.flag 判定 -> 进入 Tier 3 HKCU DataDir
        fs::write(exe_dir.join("unins000.exe"), b"").unwrap();
        let r3 = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: None,
                env_data_dir: None,
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: Some(custom_reg.to_string_lossy().to_string()),
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| true,
        );
        assert_eq!(r3.source, DataDirSource::CustomRegistry);
        assert_eq!(r3.path, custom_reg);
        assert!(!r3.registry_fallback_active);

        // Tier 3 离线/不可写时安全只读回退至 Tier 4 默认目录，保留 configured_registry_dir 且置位 fallback_active
        let r3_offline = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: None,
                env_data_dir: None,
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: Some(r"X:\OfflineDrive\Tools3000Data".to_string()),
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| false,
        );
        assert_eq!(r3_offline.source, DataDirSource::DefaultStandard);
        assert_eq!(r3_offline.path, default_root.join("Tools3000RustDev"));
        assert!(r3_offline.registry_fallback_active);
        assert_eq!(
            r3_offline.configured_registry_dir,
            Some(PathBuf::from(r"X:\OfflineDrive\Tools3000Data"))
        );

        // 严禁指向 %SystemRoot% 子目录
        let r_sys = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: None,
                env_data_dir: None,
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: Some(r"C:\Windows\Temp\evil".to_string()),
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| true,
        );
        assert_eq!(r_sys.source, DataDirSource::DefaultStandard);
        assert!(r_sys.registry_fallback_active);

        let _ = fs::remove_dir_all(&exe_dir);
    }

    #[test]
    fn tier1_env_override_rejects_system_root_unc_traversal_and_allows_sandbox_temp() {
        let exe_dir = unique_dir("env_guard");
        let default_root = exe_dir.join("LocalAppData");
        let sandbox_dir = exe_dir.join(".sandbox").join("appdata");
        fs::create_dir_all(&sandbox_dir).unwrap();

        // 1. 拒绝 %SystemRoot% 子路径
        let evil_sys = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: Some(r"C:\Windows\Temp\evil_root".to_string()),
                env_data_dir: Some(sandbox_dir.to_string_lossy().to_string()),
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: None,
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| false,
        );
        // DATA_ROOT 被安全拦截后，合法的 DATA_DIR (.sandbox) 仍可安全生效
        assert_eq!(evil_sys.source, DataDirSource::EnvOverride);
        assert_eq!(evil_sys.path, sandbox_dir);

        // 2. 拒绝 UNC 共享与 `..` 路径穿越
        let evil_unc = resolve_data_dir_with_probe(
            &DataDirResolveInput {
                env_data_root: Some(r"\\evil-server\share\data".to_string()),
                env_data_dir: Some(r"C:\Temp\..\Windows\System32".to_string()),
                exe_dir: exe_dir.clone(),
                default_local_appdata_root: default_root.clone(),
                namespace_prefix: "Tools3000RustDev".to_string(),
                registry_data_dir: None,
                windows_dir: Some(PathBuf::from(r"C:\Windows")),
            },
            |_| false,
        );
        assert_eq!(evil_unc.source, DataDirSource::DefaultStandard);

        let _ = fs::remove_dir_all(&exe_dir);
    }

    #[test]
    fn known_data_entry_whitelist_matches_case_insensitively() {
        assert_eq!(KNOWN_DATA_ENTRIES.len(), 41);
        assert!(is_known_tools3000_data_entry("CONFIG.JSON"));
        assert!(is_known_tools3000_data_entry("clipboard"));
        assert!(!is_known_tools3000_data_entry("random_user_folder"));
    }
}
