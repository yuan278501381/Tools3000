// ─────────────────────────────────────────────────────────────────────────────
// config.rs — 读取 Tools3000 单一事实源配置 (config.json)
//
// 优先级与主程序 WinUtils::getAppDataDirectory() + ConfigManager 严格一致:
//   1. TOOLS3000_CONFIG_PATH（显式配置文件覆写）或 TOOLS3000_DATA_ROOT\config\config.json；
//   2. 便携模式同目录 .tools3000 / data / portable_data / portable.flag（100% 忽略 HKCU 指针）；
//   3. 安装版自定义数据目录指针 HKCU\Software\Tools3000\DataDir（离线/非法时静默回退）；
//   4. 标准安装模式 %LOCALAPPDATA%\Tools3000\config\config.json。
// ─────────────────────────────────────────────────────────────────────────────

use crate::json::{parse_json, JsonValue};
use crate::policy::{split_config_list, SecurityPolicy};
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

#[cfg(windows)]
const MAX_HKCU_DATA_DIR_BYTES: u32 = 65_536;

/// 读取 Windows 安装版自定义数据目录引导指针 `HKCU\Software\Tools3000\DataDir`（零依赖原生 FFI）
pub fn read_hkcu_custom_data_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use std::ffi::OsString;
        use std::os::windows::ffi::OsStringExt;

        const HKEY_CURRENT_USER_RAW: isize = -2147483647_isize; // 0x80000001
        const RRF_RT_REG_SZ: u32 = 0x0000_0002;
        const ERROR_SUCCESS: i32 = 0;

        #[link(name = "advapi32")]
        unsafe extern "system" {
            fn RegGetValueW(
                hkey: isize,
                sub_key: *const u16,
                value: *const u16,
                flags: u32,
                pdw_type: *mut u32,
                pv_data: *mut core::ffi::c_void,
                pcb_data: *mut u32,
            ) -> i32;
        }

        let sub_key: Vec<u16> = "Software\\Tools3000\0".encode_utf16().collect();
        let val_name: Vec<u16> = "DataDir\0".encode_utf16().collect();
        let mut cb_bytes: u32 = 0;
        // SAFETY: sub_key/val_name 为 NUL 结尾有效 UTF-16 字符串，首次查询仅读取所需字节数。
        let st_len = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER_RAW,
                sub_key.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_SZ,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                &mut cb_bytes,
            )
        };
        if st_len != ERROR_SUCCESS || !(2..=MAX_HKCU_DATA_DIR_BYTES).contains(&cb_bytes) {
            return None;
        }

        let mut buf = vec![0u16; (cb_bytes as usize).div_ceil(2)];
        let mut cb_read = (buf.len() * 2) as u32;
        // SAFETY: buf 容量为 cb_read 字节，RegGetValueW 写入 NUL 结尾 UTF-16LE 字符串。
        let st_read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER_RAW,
                sub_key.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_SZ,
                core::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut cb_read,
            )
        };
        if st_read != ERROR_SUCCESS {
            return None;
        }

        let mut wchar_len = ((cb_read as usize) / 2).min(buf.len());
        while wchar_len > 0 && buf[wchar_len - 1] == 0 {
            wchar_len -= 1;
        }
        if wchar_len == 0 {
            return None;
        }
        let os = OsString::from_wide(&buf[..wchar_len]);
        let trimmed = os.to_string_lossy().trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(PathBuf::from(trimmed))
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 校验安装版自定义数据目录指针：仅接受存在的本地盘符绝对子目录（拒绝 UNC/相对路径/盘符根目录/离线盘）
pub fn validate_existing_custom_data_dir(raw: &str) -> Option<PathBuf> {
    let trimmed_outer = raw.trim();
    let trimmed = trimmed_outer
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .map(str::trim)
        .unwrap_or(trimmed_outer);
    if trimmed.is_empty()
        || trimmed.starts_with("//")
        || trimmed.starts_with("\\\\.\\")
        || (!cfg!(windows) && trimmed.starts_with("\\\\"))
        || trimmed.contains("\\..\\")
    {
        return None;
    }
    let path = Path::new(trimmed);
    let mut has_local_disk = false;
    let mut has_root_dir = false;
    let mut has_normal = false;

    for comp in path.components() {
        match comp {
            Component::Prefix(p) => match p.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if d.is_ascii_alphabetic() => {
                    has_local_disk = true;
                }
                _ => return None,
            },
            Component::RootDir => has_root_dir = true,
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir => return None,
        }
    }

    let root_ok = if cfg!(windows) {
        has_local_disk && has_root_dir
    } else {
        has_root_dir && !has_local_disk
    };
    if !root_ok || !has_normal {
        return None;
    }
    let cleaned = if let Some(stripped) = trimmed.strip_prefix("\\\\?\\") {
        let b = stripped.as_bytes();
        if b.len() >= 4
            && b[0].is_ascii_alphabetic()
            && b[1] == b':'
            && (b[2] == b'\\' || b[2] == b'/')
            && stripped.len() < 260
        {
            PathBuf::from(stripped)
        } else {
            PathBuf::from(trimmed)
        }
    } else {
        PathBuf::from(trimmed)
    };
    if cleaned.is_dir() {
        Some(cleaned)
    } else {
        None
    }
}

#[derive(Debug, Clone, Default)]
pub struct LoadedCliConfig {
    pub config_path: Option<PathBuf>,
    pub data_root_dir: Option<PathBuf>,
    pub runtime_namespace: String,
    pub policy: SecurityPolicy,
    pub global_excludes: Vec<String>,
    pub exclude_hidden: bool,
    pub exclude_system: bool,
    pub pinyin_enabled: Option<bool>,
    pub pipe_token: String,
    pub enabled_drives: Vec<String>,
    pub l1_clipboard_enabled: bool,
    pub l1_ocr_enabled: bool,
    pub airgap_mode: bool,
}

pub fn resolve_config_path_with_roots_ex(
    override_cfg: Option<&str>,
    override_data_root: Option<&str>,
    exe_dir: Option<&Path>,
    custom_data_dir: Option<&str>,
    local_app_data: Option<&str>,
) -> Option<PathBuf> {
    if let Some(raw) = override_cfg.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(raw);
        if p.exists() {
            return Some(p);
        }
    }

    if let Some(root) = override_data_root.map(str::trim).filter(|s| !s.is_empty()) {
        let root_path = PathBuf::from(root);
        if root_path.is_absolute() {
            let p = root_path.join("config").join("config.json");
            if p.exists() {
                return Some(p);
            }
            if root_path.is_dir() {
                return Some(p);
            }
        }
    }

    // 便携模式探测：命中即 100% 忽略 HKCU 自定义目录指针与 %LOCALAPPDATA%
    if let Some(dir) = exe_dir {
        for portable_root in [".tools3000", "data", "portable_data"] {
            let root_dir = dir.join(portable_root);
            if root_dir.is_dir() {
                let cfg_path = root_dir.join("config").join("config.json");
                if cfg_path.exists() {
                    return Some(cfg_path);
                }
                let legacy_portable_cfg = dir.join("config.json");
                if legacy_portable_cfg.exists() {
                    return Some(legacy_portable_cfg);
                }
                return Some(cfg_path);
            }
        }
        let legacy_portable_cfg = dir.join("config.json");
        if legacy_portable_cfg.exists() {
            return Some(legacy_portable_cfg);
        }
        if dir.join("portable.flag").is_file() && !dir.join("unins000.exe").exists() {
            return Some(dir.join("data").join("config").join("config.json"));
        }
    }

    // 安装版自定义数据目录指针（HKCU\Software\Tools3000\DataDir）
    if let Some(custom_dir) = custom_data_dir.and_then(validate_existing_custom_data_dir) {
        let custom_cfg = custom_dir.join("config").join("config.json");
        if custom_cfg.exists() {
            return Some(custom_cfg);
        }
        let legacy_custom_cfg = custom_dir.join("config.json");
        if legacy_custom_cfg.exists() {
            return Some(legacy_custom_cfg);
        }
        return Some(custom_cfg);
    }

    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        let standard_cfg = PathBuf::from(lad)
            .join("Tools3000")
            .join("config")
            .join("config.json");
        if standard_cfg.exists() {
            return Some(standard_cfg);
        }
        let legacy_cfg = PathBuf::from(lad).join("Tools3000").join("config.json");
        if legacy_cfg.exists() {
            return Some(legacy_cfg);
        }
        return Some(standard_cfg);
    }

    None
}

pub fn resolve_config_path() -> Option<PathBuf> {
    let override_cfg = env::var("TOOLS3000_CONFIG_PATH").ok();
    let override_root = env::var("TOOLS3000_DATA_ROOT").ok();
    let exe_path = env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(|p| p.parent());
    let custom_data_dir = read_hkcu_custom_data_dir()
        .map(|p| p.to_string_lossy().into_owned());
    let local_app_data = env::var("LOCALAPPDATA").ok();
    resolve_config_path_with_roots_ex(
        override_cfg.as_deref(),
        override_root.as_deref(),
        exe_dir,
        custom_data_dir.as_deref(),
        local_app_data.as_deref(),
    )
}

pub fn load_cli_config() -> LoadedCliConfig {
    let runtime_namespace = env::var("TOOLS3000_RUNTIME_NS")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Tools3000".to_string());
    let mut cfg = LoadedCliConfig {
        runtime_namespace,
        exclude_hidden: true,
        exclude_system: true,
        ..LoadedCliConfig::default()
    };

    let path = match resolve_config_path() {
        Some(p) => p,
        None => return cfg,
    };
    cfg.data_root_dir = derive_data_root_from_config_path(&path);
    cfg.config_path = Some(path.clone());

    let raw = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(_) => return cfg,
    };
    let root = match parse_json(&raw) {
        Ok(val) => val,
        Err(_) => return cfg,
    };

    apply_config_json(&root, &mut cfg);
    cfg
}

pub fn derive_data_root_from_config_path(cfg_path: &Path) -> Option<PathBuf> {
    let parent = cfg_path.parent()?;
    if parent
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("config"))
    {
        parent.parent().map(Path::to_path_buf)
    } else {
        Some(parent.to_path_buf())
    }
}

pub fn apply_config_json(root: &JsonValue, cfg: &mut LoadedCliConfig) {
    let external_api_obj = root.get("externalApi");
    if let Some(mcp) = root.get("mcp") {
        if let Some(v) = mcp.get("l1ClipboardEnabled").and_then(|v| v.as_bool()) {
            cfg.l1_clipboard_enabled = v;
        }
        if let Some(v) = mcp.get("l1OcrEnabled").and_then(|v| v.as_bool()) {
            cfg.l1_ocr_enabled = v;
        }
    }
    if let Some(cb) = root.get("clipboard")
        && let Some(v) = cb.get("externalReadEnabled").and_then(|v| v.as_bool())
    {
        cfg.l1_clipboard_enabled = cfg.l1_clipboard_enabled || v;
    }
    if let Some(ocr) = root.get("ocr")
        && let Some(v) = ocr.get("externalReadEnabled").and_then(|v| v.as_bool())
    {
        cfg.l1_ocr_enabled = cfg.l1_ocr_enabled || v;
    }
    if let Some(net) = root.get("network")
        && let Some(v) = net.get("airgapMode").and_then(|v| v.as_bool())
    {
        cfg.airgap_mode = v;
    }

    let search = match root.get("search") {
        Some(v) => v,
        None => {
            if let Some(ext) = external_api_obj
                && let Some(v) = ext.get("enabled").and_then(|v| v.as_bool())
            {
                cfg.policy.external_api_enabled = v;
            }
            return;
        }
    };

    // 默认安全关闭 (false)，必须由用户在设置页显式开启
    cfg.policy.external_api_enabled = search
        .get("externalApiEnabled")
        .and_then(|v| v.as_bool())
        .or_else(|| external_api_obj.and_then(|e| e.get("enabled")).and_then(|v| v.as_bool()))
        .unwrap_or(false);

    if let Some(ex_str) = search.get("externalApiExcludePaths").and_then(|v| v.as_str()) {
        cfg.policy.extra_exclude_patterns = split_config_list(ex_str);
    } else if let Some(ex_arr) = search.get("externalApiExcludePaths").and_then(|v| v.as_array()) {
        cfg.policy.extra_exclude_patterns = ex_arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
    }

    if let Some(roots_str) = search.get("externalApiAllowedRoots").and_then(|v| v.as_str()) {
        cfg.policy.allowed_roots = split_config_list(roots_str);
    } else if let Some(roots_arr) = search.get("externalApiAllowedRoots").and_then(|v| v.as_array()) {
        cfg.policy.allowed_roots = roots_arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .collect();
    }

    if let Some(global_ex) = search.get("excludePatterns").and_then(|v| v.as_str()) {
        cfg.global_excludes = split_config_list(global_ex);
    }
    let custom_excluded_arr = search
        .get("customExcludedPaths")
        .and_then(|v| v.as_array())
        .or_else(|| {
            search
                .get("uiPreferences")
                .and_then(|u| u.get("customExcludedPaths"))
                .and_then(|v| v.as_array())
        });
    if let Some(arr) = custom_excluded_arr {
        for item in arr {
            if let Some(raw) = item.as_str() {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if !cfg
                    .policy
                    .extra_exclude_patterns
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(trimmed))
                {
                    cfg.policy.extra_exclude_patterns.push(trimmed.to_string());
                }
                if !cfg
                    .global_excludes
                    .iter()
                    .any(|x| x.eq_ignore_ascii_case(trimmed))
                {
                    cfg.global_excludes.push(trimmed.to_string());
                }
            }
        }
    }
    if let Some(hidden) = search.get("excludeHidden").and_then(|v| v.as_bool()) {
        cfg.exclude_hidden = hidden;
    }
    if let Some(sys) = search.get("excludeSystem").and_then(|v| v.as_bool()) {
        cfg.exclude_system = sys;
    }
    cfg.pinyin_enabled = search.get("pinyinEnabled").and_then(|v| v.as_bool());
    if let Some(tok) = search.get("pipeToken").and_then(|v| v.as_str()) {
        cfg.pipe_token = tok.trim().to_string();
    }
    if let Some(drives_str) = search.get("enabledDrives").and_then(|v| v.as_str()) {
        cfg.enabled_drives = drives_str
            .split([',', ';', ' '])
            .filter_map(|s| {
                let first = s.trim().chars().next()?;
                if first.is_ascii_alphabetic() {
                    Some(first.to_ascii_uppercase().to_string())
                } else {
                    None
                }
            })
            .collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_external_api_to_disabled_and_parses_overrides() {
        let empty = parse_json("{}").unwrap();
        let mut cfg = LoadedCliConfig::default();
        apply_config_json(&empty, &mut cfg);
        assert!(!cfg.policy.external_api_enabled);

        let enabled = parse_json(
            r#"{
                "search": {
                    "externalApiEnabled": true,
                    "externalApiExcludePaths": "D:\\Secrets\nnode_modules",
                    "customExcludedPaths": ["D:\\PrivateMedia", "E:\\Archive\\Temp"],
                    "externalApiAllowedRoots": "C:\\repo,D:\\Docs",
                    "enabledDrives": "C, D",
                    "pipeToken": "0123456789abcdef0123456789abcdef"
                }
            }"#,
        )
        .unwrap();
        apply_config_json(&enabled, &mut cfg);
        assert!(cfg.policy.external_api_enabled);
        assert_eq!(
            cfg.policy.extra_exclude_patterns,
            vec!["D:\\Secrets", "node_modules", "D:\\PrivateMedia", "E:\\Archive\\Temp"]
        );
        assert!(!cfg.policy.is_path_allowed(r"D:\PrivateMedia\movie.mp4"));
        assert!(cfg.policy.is_path_allowed(r"D:\Docs\ok.txt"));
        assert_eq!(cfg.policy.allowed_roots, vec!["C:\\repo", "D:\\Docs"]);
        assert_eq!(cfg.enabled_drives, vec!["C", "D"]);
        assert_eq!(cfg.pipe_token.len(), 32);
    }

    #[test]
    fn resolves_standard_and_portable_config_under_config_subdir() {
        let base = env::temp_dir().join(format!("t3k_cli_cfg_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lad = base.join("LocalAppData");
        let std_cfg = lad.join("Tools3000").join("config").join("config.json");
        fs::create_dir_all(std_cfg.parent().unwrap()).unwrap();
        fs::write(&std_cfg, r#"{"search":{"externalApiEnabled":true}}"#).unwrap();

        let resolved = resolve_config_path_with_roots_ex(
            None,
            None,
            Some(&base.join("ProgramFiles")),
            None,
            Some(lad.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(resolved, std_cfg);

        // 便携模式 data\config\config.json 优先于标准安装模式
        let exe_dir = base.join("PortableApp");
        let port_cfg = exe_dir.join("data").join("config").join("config.json");
        fs::create_dir_all(port_cfg.parent().unwrap()).unwrap();
        fs::write(&port_cfg, r#"{"search":{"externalApiEnabled":true}}"#).unwrap();
        let resolved_port = resolve_config_path_with_roots_ex(
            None,
            None,
            Some(&exe_dir),
            None,
            Some(lad.to_str().unwrap()),
        )
        .unwrap();
        assert_eq!(resolved_port, port_cfg);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn resolves_hkcu_custom_data_dir_priority_and_rejects_invalid_or_offline() {
        let base = env::temp_dir().join(format!("t3k_cli_cfg_hkcu_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let lad = base.join("LocalAppData");
        let std_cfg = lad.join("Tools3000").join("config").join("config.json");
        let custom_root = base.join("CustomDataDir");
        let custom_cfg = custom_root.join("config").join("config.json");
        let env_root = base.join("EnvDataRoot");
        let env_cfg = env_root.join("config").join("config.json");
        let portable_exe = base.join("PortableBin");
        let portable_cfg = portable_exe.join("data").join("config").join("config.json");
        let installed_exe = base.join("InstalledBin");

        fs::create_dir_all(std_cfg.parent().unwrap()).unwrap();
        fs::write(&std_cfg, "{}").unwrap();
        fs::create_dir_all(custom_cfg.parent().unwrap()).unwrap();
        fs::write(&custom_cfg, "{}").unwrap();
        fs::create_dir_all(env_cfg.parent().unwrap()).unwrap();
        fs::write(&env_cfg, "{}").unwrap();
        fs::create_dir_all(portable_cfg.parent().unwrap()).unwrap();
        fs::write(&portable_cfg, "{}").unwrap();
        fs::create_dir_all(&installed_exe).unwrap();

        // 1. TOOLS3000_DATA_ROOT > 便携模式 > HKCU > 标准目录
        assert_eq!(
            resolve_config_path_with_roots_ex(
                None,
                Some(env_root.to_str().unwrap()),
                Some(&portable_exe),
                Some(custom_root.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            )
            .unwrap(),
            env_cfg
        );

        // 2. 便携模式 100% 忽略 HKCU 自定义目录（即使便携 config.json 尚未创建）
        let portable_empty = base.join("PortableEmpty");
        fs::create_dir_all(portable_empty.join(".tools3000")).unwrap();
        assert_eq!(
            resolve_config_path_with_roots_ex(
                None,
                None,
                Some(&portable_empty),
                Some(custom_root.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            )
            .unwrap(),
            portable_empty
                .join(".tools3000")
                .join("config")
                .join("config.json")
        );

        // 3. 标准安装模式优先命中合法存在的 HKCU 自定义目录
        assert_eq!(
            resolve_config_path_with_roots_ex(
                None,
                None,
                Some(&installed_exe),
                Some(custom_root.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            )
            .unwrap(),
            custom_cfg
        );

        // 4. UNC / 相对路径 / 盘符根目录 / 离线盘符或不存在目录均安全回退标准目录
        let offline_drive = ('Q'..='Z')
            .rev()
            .find(|l| !PathBuf::from(format!("{l}:\\")).exists())
            .unwrap_or('Z');
        let offline_dir = format!("{offline_drive}:\\Tools3000Data");
        for bad in [
            "",
            "relative\\dir",
            "D:\\",
            "\\\\server\\share\\Tools3000Data",
            "//server/share/Tools3000Data",
            "C:\\Tools3000\\..\\bad",
            offline_dir.as_str(),
        ] {
            assert_eq!(
                resolve_config_path_with_roots_ex(
                    None,
                    None,
                    Some(&installed_exe),
                    Some(bad),
                    Some(lad.to_str().unwrap()),
                )
                .unwrap(),
                std_cfg,
                "invalid/offline HKCU path {bad:?} must fall back to standard config"
            );
        }

        let _ = fs::remove_dir_all(&base);
    }
}
