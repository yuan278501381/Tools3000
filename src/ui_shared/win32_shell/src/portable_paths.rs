// ─────────────────────────────────────────────────────────────────────────────
// portable_paths.rs — Tools3000 Rust 全仓数据目录单一事实源 (SSOT)
//
// 优先级与 C++ `WinUtilsPaths.cpp::getAppDataDirectory()` 100% 对齐：
//   1. 环境变量 `TOOLS3000_DATA_ROOT`（仅接受绝对路径，非空即用并确保目录存在）；
//   2. 当前可执行文件所在目录 `exe_dir` 便携探测（便携模式 100% 忽略 HKCU 指针）：
//      - 若存在目录 `.tools3000` -> `exe_dir/.tools3000`
//      - 若存在目录 `data`       -> `exe_dir/data`
//      - 若存在目录 `portable_data` -> `exe_dir/portable_data`
//      - 若存在文件 `portable.flag` 且不存在 `unins000.exe` -> 创建并返回 `exe_dir/data`
//   3. 安装版自定义数据目录指针 `HKCU\Software\Tools3000\DataDir`：
//      - 仅接受合法本地盘符绝对子目录（拒绝空值、相对路径、UNC、设备路径、盘符根目录与 `..`）；
//      - 目录存在（或 `create_dirs == true` 且目标盘符根目录在线并创建成功）时生效，仍属标准安装模式 (`is_portable = false`)；
//      - 目标盘离线/不可达时静默安全回退标准安装目录，绝不阻断启动；
//   4. 标准安装模式回退 `%LOCALAPPDATA%\Tools3000`。
//
// 同时提供便携模式旧配置一次性无损复制迁移（`migrate_legacy_file_if_portable` /
// `migrate_legacy_dir_if_portable`）：仅在目标不存在（或目录为空）且旧系统路径存在时
// 复制，绝不删除原文件、绝不覆写已有新配置。
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};

const MAX_MIGRATE_DIR_DEPTH: usize = 16;
#[cfg(windows)]
const MAX_HKCU_DATA_DIR_BYTES: u32 = 65_536;

/// 读取 Windows 安装版自定义数据目录引导指针 `HKCU\Software\Tools3000\DataDir`（零额外依赖原生 FFI）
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
        // SAFETY: sub_key/val_name 为 NUL 结尾有效 UTF-16 字符串，首次查询仅获取所需字节长度。
        let status_len = unsafe {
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
        if status_len != ERROR_SUCCESS || cb_bytes < 2 || cb_bytes > MAX_HKCU_DATA_DIR_BYTES {
            return None;
        }

        let mut wide_buf = vec![0u16; (cb_bytes as usize).div_ceil(2)];
        let mut cb_read = (wide_buf.len() * 2) as u32;
        // SAFETY: wide_buf 容量为 cb_read 字节，RegGetValueW 写入 NUL 结尾 UTF-16LE 字符串。
        let status_read = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER_RAW,
                sub_key.as_ptr(),
                val_name.as_ptr(),
                RRF_RT_REG_SZ,
                core::ptr::null_mut(),
                wide_buf.as_mut_ptr().cast(),
                &mut cb_read,
            )
        };
        if status_read != ERROR_SUCCESS {
            return None;
        }

        let mut wchar_len = ((cb_read as usize) / 2).min(wide_buf.len());
        while wchar_len > 0 && wide_buf[wchar_len - 1] == 0 {
            wchar_len -= 1;
        }
        if wchar_len == 0 {
            return None;
        }
        let os = OsString::from_wide(&wide_buf[..wchar_len]);
        trim_os_path(os.as_os_str())
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 校验安装版自定义数据目录语法合法性：
/// 仅接受本地盘符绝对子目录（拒绝空路径、相对路径、UNC、设备路径、盘符根目录及 `..` 遍历），
/// 并返回规整后的路径与大写盘符字母。
fn parse_valid_local_custom_data_dir(raw: &OsStr) -> Option<(PathBuf, char)> {
    let trimmed_raw = trim_os_path(raw)?;
    let trimmed = if let Some(s) = trimmed_raw.to_str() {
        let unquoted = s
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .map(str::trim)
            .unwrap_or(s);
        if unquoted.is_empty() {
            return None;
        }
        PathBuf::from(unquoted)
    } else {
        trimmed_raw
    };
    let raw_str = trimmed.to_string_lossy();
    // 显式拒绝 UNC / 设备命名空间（含正斜杠双开头）
    if raw_str.starts_with("//") || raw_str.starts_with("\\\\.\\") {
        return None;
    }

    let mut drive_letter: Option<char> = None;
    let mut has_root_dir = false;
    let mut has_normal = false;

    for comp in trimmed.components() {
        match comp {
            Component::Prefix(prefix_comp) => match prefix_comp.kind() {
                Prefix::Disk(d) | Prefix::VerbatimDisk(d) if d.is_ascii_alphabetic() => {
                    drive_letter = Some((d as char).to_ascii_uppercase());
                }
                _ => return None,
            },
            Component::RootDir => has_root_dir = true,
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir => return None,
        }
    }

    let drive = drive_letter?;
    if !has_root_dir || !has_normal {
        return None;
    }

    // 与 WinUtilsPaths.cpp 一致：短路径下的 `\\?\X:\...` 剥离扩展前缀保持干净展示
    let normalized = if let Some(s) = trimmed.to_str() {
        if let Some(stripped) = s.strip_prefix("\\\\?\\") {
            let b = stripped.as_bytes();
            if b.len() >= 4
                && b[0].is_ascii_alphabetic()
                && b[1] == b':'
                && (b[2] == b'\\' || b[2] == b'/')
                && stripped.len() < 260
            {
                PathBuf::from(stripped)
            } else {
                trimmed
            }
        } else {
            trimmed
        }
    } else {
        trimmed
    };

    Some((normalized, drive))
}

fn validate_and_prepare_custom_data_dir(raw: &OsStr, create_dirs: bool) -> Option<PathBuf> {
    let (candidate, drive_letter) = parse_valid_local_custom_data_dir(raw)?;
    if candidate.is_dir() {
        return Some(candidate);
    }
    if candidate.exists() {
        // 目标路径被普通文件占用，安全拒绝并回退标准目录
        return None;
    }
    if !create_dirs {
        return None;
    }
    let drive_root = PathBuf::from(format!("{drive_letter}:\\"));
    if !drive_root.is_dir() {
        // 目标盘符离线/未挂载，安全回退 %LOCALAPPDATA%\Tools3000
        return None;
    }
    if fs::create_dir_all(&candidate).is_ok() && candidate.is_dir() {
        Some(candidate)
    } else {
        None
    }
}

/// 便携数据目录解析结果
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataDirResolution {
    pub data_dir: PathBuf,
    pub is_portable: bool,
}

fn trim_os_path(raw: &OsStr) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    if let Some(s) = raw.to_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        return Some(PathBuf::from(trimmed));
    }
    Some(PathBuf::from(raw))
}

fn normalize_path_for_compare(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('/', "\\");
    if let Some(stripped) = s.strip_prefix("\\\\?\\") {
        let bytes = stripped.as_bytes();
        if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
            s = stripped.to_string();
        }
    }
    let mut lower = s.to_ascii_lowercase();
    while lower.len() > 3 && lower.ends_with('\\') {
        lower.pop();
    }
    lower
}

fn is_same_path_ci(a: &Path, b: &Path) -> bool {
    normalize_path_for_compare(a) == normalize_path_for_compare(b)
}

fn detect_portable_dir_from_exe_dir(exe_dir: &Path, create_flag_dir: bool) -> Option<PathBuf> {
    for rel in [".tools3000", "data", "portable_data"] {
        let candidate = exe_dir.join(rel);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    if exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").exists() {
        let data_dir = exe_dir.join("data");
        if create_flag_dir {
            let _ = fs::create_dir_all(&data_dir);
        }
        return Some(data_dir);
    }
    None
}

fn standard_local_appdata_dir_from_raw(local_app_data: Option<&OsStr>) -> Option<PathBuf> {
    let base = local_app_data.and_then(trim_os_path)?;
    Some(base.join("Tools3000"))
}

/// 纯上下文解析内核（支持注入 HKCU 自定义安装数据目录指针，便于并发隔离单测验证全部优先级组合）
pub fn resolve_data_dir_with_context_ex(
    override_root: Option<&OsStr>,
    exe_dir: Option<&Path>,
    custom_data_dir: Option<&OsStr>,
    local_app_data: Option<&OsStr>,
    create_dirs: bool,
) -> Option<DataDirResolution> {
    let standard_dir = standard_local_appdata_dir_from_raw(local_app_data);

    // 1. 最高优先级：TOOLS3000_DATA_ROOT（仅接受绝对路径，非空即用并确保目录存在）
    if let Some(root) = override_root.and_then(trim_os_path) {
        if root.is_absolute() {
            if create_dirs {
                let _ = fs::create_dir_all(&root);
            }
            let exe_has_portable = exe_dir
                .and_then(|d| detect_portable_dir_from_exe_dir(d, false))
                .is_some();
            let differs_from_standard = match standard_dir.as_deref() {
                Some(std_dir) => !is_same_path_ci(&root, std_dir),
                None => true,
            };
            return Some(DataDirResolution {
                data_dir: root,
                is_portable: exe_has_portable || differs_from_standard,
            });
        }
    }

    // 2. 可执行文件同级目录便携标记检测（与 WinUtilsPaths.cpp 严格一致，100% 忽略 HKCU 指针）
    if let Some(dir) = exe_dir {
        if let Some(portable_dir) = detect_portable_dir_from_exe_dir(dir, create_dirs) {
            return Some(DataDirResolution {
                data_dir: portable_dir,
                is_portable: true,
            });
        }
    }

    // 3. 标准安装模式自定义数据目录（HKCU\Software\Tools3000\DataDir）
    if let Some(custom_dir) =
        custom_data_dir.and_then(|raw| validate_and_prepare_custom_data_dir(raw, create_dirs))
    {
        return Some(DataDirResolution {
            data_dir: custom_dir,
            is_portable: false,
        });
    }

    // 4. 标准安装模式回退 %LOCALAPPDATA%\Tools3000
    let std_dir = standard_dir?;
    Some(DataDirResolution {
        data_dir: std_dir,
        is_portable: false,
    })
}

/// 纯上下文解析内核（向后兼容 4 参版本，未传入自定义 HKCU 指针）
pub fn resolve_data_dir_with_context(
    override_root: Option<&OsStr>,
    exe_dir: Option<&Path>,
    local_app_data: Option<&OsStr>,
    create_dirs: bool,
) -> Option<DataDirResolution> {
    resolve_data_dir_with_context_ex(override_root, exe_dir, None, local_app_data, create_dirs)
}

fn resolve_current_resolution(create_dirs: bool) -> Option<DataDirResolution> {
    let override_root = std::env::var_os("TOOLS3000_DATA_ROOT");
    let exe_path = std::env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(|p| p.parent());
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let has_abs_override = override_root
        .as_deref()
        .and_then(trim_os_path)
        .is_some_and(|p| p.is_absolute());
    let is_exe_portable = exe_dir
        .and_then(|d| detect_portable_dir_from_exe_dir(d, false))
        .is_some();
    let custom_data_dir = if has_abs_override || is_exe_portable {
        None
    } else {
        read_hkcu_custom_data_dir()
    };
    resolve_data_dir_with_context_ex(
        override_root.as_deref(),
        exe_dir,
        custom_data_dir.as_deref().map(Path::as_os_str),
        local_app_data.as_deref(),
        create_dirs,
    )
}

/// 解析 Tools3000 权威数据根目录（与 C++ `WinUtils::getAppDataDirectory()` 100% 对齐）
pub fn resolve_tools3000_data_dir() -> Option<PathBuf> {
    resolve_current_resolution(true).map(|r| r.data_dir)
}

/// 检测当前进程是否处于便携数据目录模式
pub fn is_portable_mode() -> bool {
    resolve_current_resolution(false)
        .map(|r| r.is_portable)
        .unwrap_or(false)
}

fn is_safe_relative_subpath(rel: &str) -> bool {
    if rel.trim().is_empty() {
        return false;
    }
    let path = Path::new(rel);
    if path.is_absolute() {
        return false;
    }
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(_) => has_normal = true,
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    has_normal
}

fn atomic_copy_file_without_overwrite(src: &Path, dst: &Path) -> bool {
    if dst.exists() || !src.is_file() {
        return false;
    }
    if let Ok(meta) = fs::symlink_metadata(src) {
        if meta.file_type().is_symlink() {
            return false;
        }
    }
    if let Some(parent) = dst.parent() {
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
    }
    let tmp_name = format!(
        ".{}.migrate.{}.tmp",
        dst.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file"),
        std::process::id()
    );
    let tmp_path = dst.with_file_name(tmp_name);
    if fs::copy(src, &tmp_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    if dst.exists() {
        let _ = fs::remove_file(&tmp_path);
        return false;
    }
    if fs::rename(&tmp_path, dst).is_ok() {
        return true;
    }
    // 跨卷或目标竞争时安全回退
    let _ = fs::remove_file(&tmp_path);
    if !dst.exists() && fs::copy(src, dst).is_ok() {
        return true;
    }
    false
}

/// 纯函数内核：将旧系统根目录下的相对文件无损一次性复制到目标数据根目录（绝不覆写已有目标，绝不删源）
pub fn migrate_legacy_file_between(legacy_root: &Path, target_root: &Path, rel_path: &str) -> bool {
    if !is_safe_relative_subpath(rel_path) || is_same_path_ci(legacy_root, target_root) {
        return false;
    }
    let src = legacy_root.join(rel_path);
    let dst = target_root.join(rel_path);
    if dst.exists() || !src.is_file() {
        return false;
    }
    atomic_copy_file_without_overwrite(&src, &dst)
}

fn dir_has_any_entry(dir: &Path) -> bool {
    fs::read_dir(dir)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

fn should_skip_transient_file(name: &OsStr) -> bool {
    let lower = name.to_string_lossy().to_ascii_lowercase();
    lower.ends_with(".lock") || lower.ends_with(".tmp")
}

fn copy_dir_tree_without_overwrite(src: &Path, dst: &Path, depth: usize) -> usize {
    if depth > MAX_MIGRATE_DIR_DEPTH || !src.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(src) else {
        return 0;
    };
    let mut copied_files = 0usize;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let src_child = entry.path();
        let dst_child = dst.join(&name);
        if ft.is_dir() {
            copied_files += copy_dir_tree_without_overwrite(&src_child, &dst_child, depth + 1);
        } else if ft.is_file() {
            if should_skip_transient_file(&name) || dst_child.exists() {
                continue;
            }
            if atomic_copy_file_without_overwrite(&src_child, &dst_child) {
                copied_files += 1;
            }
        }
    }
    copied_files
}

/// 纯函数内核：将旧系统根目录下的相对子目录无损一次性复制到目标数据根目录
/// - 若目标目录已存在且非空，直接返回 false（绝不覆盖/污染已有新数据）；
/// - 仅在目标目录不存在或为空壳目录，且源目录非空时无损复制，绝不删除源文件。
pub fn migrate_legacy_dir_between(legacy_root: &Path, target_root: &Path, rel_dir: &str) -> bool {
    if !is_safe_relative_subpath(rel_dir) || is_same_path_ci(legacy_root, target_root) {
        return false;
    }
    let src = legacy_root.join(rel_dir);
    let dst = target_root.join(rel_dir);
    if !src.is_dir() || !dir_has_any_entry(&src) {
        return false;
    }
    if dst.exists() && (!dst.is_dir() || dir_has_any_entry(&dst)) {
        return false;
    }
    if fs::create_dir_all(&dst).is_err() {
        return false;
    }
    copy_dir_tree_without_overwrite(&src, &dst, 0) > 0
}

/// 便携模式一次性无损文件迁移：
/// 若当前为便携模式、`<data_dir>/<rel_path>` 不存在且 `%LOCALAPPDATA%\Tools3000\<rel_path>` 存在，
/// 则将旧文件无损复制到便携数据目录（不删除原文件，绝不覆写已有目标）。
pub fn migrate_legacy_file_if_portable(rel_path: &str) -> bool {
    let Some(res) = resolve_current_resolution(true) else {
        return false;
    };
    if !res.is_portable {
        return false;
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let Some(legacy_root) = standard_local_appdata_dir_from_raw(local_app_data.as_deref()) else {
        return false;
    };
    migrate_legacy_file_between(&legacy_root, &res.data_dir, rel_path)
}

/// 便携模式一次性无损目录迁移：
/// 若当前为便携模式、`<data_dir>/<rel_dir>` 不存在或为空目录且 `%LOCALAPPDATA%\Tools3000\<rel_dir>` 存在非空内容，
/// 则将旧目录无损复制到便携数据目录（不删除原目录，绝不覆写已有新数据）。
pub fn migrate_legacy_dir_if_portable(rel_dir: &str) -> bool {
    let Some(res) = resolve_current_resolution(true) else {
        return false;
    };
    if !res.is_portable {
        return false;
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let Some(legacy_root) = standard_local_appdata_dir_from_raw(local_app_data.as_deref()) else {
        return false;
    };
    migrate_legacy_dir_between(&legacy_root, &res.data_dir, rel_dir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempSandbox {
        root: PathBuf,
    }

    impl TempSandbox {
        fn new(tag: &str) -> Self {
            let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir().join(format!(
                "tools3000_portable_paths_{tag}_{}_{}",
                std::process::id(),
                seq
            ));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(&root).expect("create temp sandbox");
            Self { root }
        }
    }

    impl Drop for TempSandbox {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn data_root_env_override_takes_highest_priority_and_rejects_relative() {
        let sb = TempSandbox::new("env_override");
        let exe_dir = sb.root.join("app");
        let local_app = sb.root.join("local_appdata");
        let env_root = sb.root.join("custom_override_root");
        fs::create_dir_all(exe_dir.join(".tools3000")).unwrap();
        fs::create_dir_all(&local_app).unwrap();

        // 1. 绝对路径 TOOLS3000_DATA_ROOT 优先级高于 exe_dir/.tools3000，并自动创建目录
        let res = resolve_data_dir_with_context(
            Some(env_root.as_os_str()),
            Some(&exe_dir),
            Some(local_app.as_os_str()),
            true,
        )
        .expect("resolved");
        assert_eq!(res.data_dir, env_root);
        assert!(res.is_portable);
        assert!(env_root.is_dir());

        // 2. 相对路径 TOOLS3000_DATA_ROOT 必须被忽略，回落至 exe_dir/.tools3000
        let rel_override = OsString::from("relative\\data_root");
        let res_rel = resolve_data_dir_with_context(
            Some(rel_override.as_os_str()),
            Some(&exe_dir),
            Some(local_app.as_os_str()),
            true,
        )
        .expect("resolved fallback");
        assert_eq!(res_rel.data_dir, exe_dir.join(".tools3000"));
        assert!(res_rel.is_portable);

        // 3. 若 TOOLS3000_DATA_ROOT 恰好等于标准 %LOCALAPPDATA%\Tools3000 且无便携标记，则非便携模式
        let clean_exe = sb.root.join("installed_app");
        fs::create_dir_all(&clean_exe).unwrap();
        let std_dir = local_app.join("Tools3000");
        let res_std = resolve_data_dir_with_context(
            Some(std_dir.as_os_str()),
            Some(&clean_exe),
            Some(local_app.as_os_str()),
            false,
        )
        .expect("resolved standard");
        assert_eq!(res_std.data_dir, std_dir);
        assert!(!res_std.is_portable);
    }

    #[test]
    fn exe_dir_portable_markers_follow_exact_priority_and_uninstaller_exemption() {
        let sb = TempSandbox::new("markers");
        let local_app = sb.root.join("local_appdata");
        fs::create_dir_all(&local_app).unwrap();

        // 优先级验证：.tools3000 > data > portable_data > portable.flag
        let exe_all = sb.root.join("exe_all");
        fs::create_dir_all(exe_all.join(".tools3000")).unwrap();
        fs::create_dir_all(exe_all.join("data")).unwrap();
        fs::create_dir_all(exe_all.join("portable_data")).unwrap();
        fs::write(exe_all.join("portable.flag"), b"").unwrap();

        let r1 = resolve_data_dir_with_context(None, Some(&exe_all), Some(local_app.as_os_str()), true).unwrap();
        assert_eq!(r1.data_dir, exe_all.join(".tools3000"));
        assert!(r1.is_portable);

        fs::remove_dir_all(exe_all.join(".tools3000")).unwrap();
        let r2 = resolve_data_dir_with_context(None, Some(&exe_all), Some(local_app.as_os_str()), true).unwrap();
        assert_eq!(r2.data_dir, exe_all.join("data"));
        assert!(r2.is_portable);

        fs::remove_dir_all(exe_all.join("data")).unwrap();
        let r3 = resolve_data_dir_with_context(None, Some(&exe_all), Some(local_app.as_os_str()), true).unwrap();
        assert_eq!(r3.data_dir, exe_all.join("portable_data"));
        assert!(r3.is_portable);

        // 仅存在 portable.flag 且无 unins000.exe -> 自动创建并返回 exe_dir/data
        fs::remove_dir_all(exe_all.join("portable_data")).unwrap();
        let r4 = resolve_data_dir_with_context(None, Some(&exe_all), Some(local_app.as_os_str()), true).unwrap();
        assert_eq!(r4.data_dir, exe_all.join("data"));
        assert!(r4.is_portable);
        assert!(exe_all.join("data").is_dir());

        // 若同时存在 unins000.exe（Inno Setup 正式安装目录）且无显式目录 -> 豁免便携模式，回退 %LOCALAPPDATA%\Tools3000
        let installed_with_stray_flag = sb.root.join("installed_with_flag");
        fs::create_dir_all(&installed_with_stray_flag).unwrap();
        fs::write(installed_with_stray_flag.join("portable.flag"), b"").unwrap();
        fs::write(installed_with_stray_flag.join("unins000.exe"), b"MZ").unwrap();

        let r5 = resolve_data_dir_with_context(
            None,
            Some(&installed_with_stray_flag),
            Some(local_app.as_os_str()),
            true,
        )
        .unwrap();
        assert_eq!(r5.data_dir, local_app.join("Tools3000"));
        assert!(!r5.is_portable);
        assert!(!installed_with_stray_flag.join("data").exists());
    }

    #[test]
    fn legacy_file_migration_copies_once_without_deleting_source_or_overwriting_new_file() {
        let sb = TempSandbox::new("file_migrate");
        let legacy_root = sb.root.join("legacy_local").join("Tools3000");
        let portable_root = sb.root.join("portable").join("data");
        fs::create_dir_all(&legacy_root).unwrap();
        fs::create_dir_all(&portable_root).unwrap();

        let rel = "search_columns.json";
        let legacy_file = legacy_root.join(rel);
        let portable_file = portable_root.join(rel);
        fs::write(&legacy_file, br#"{"version":3,"visible":["name","path"]}"#).unwrap();

        // 首次迁移：复制成功，源文件完整保留
        assert!(migrate_legacy_file_between(&legacy_root, &portable_root, rel));
        assert!(legacy_file.is_file());
        assert_eq!(
            fs::read_to_string(&portable_file).unwrap(),
            r#"{"version":3,"visible":["name","path"]}"#
        );

        // 用户修改便携配置后再次尝试迁移：严禁覆写已有新文件
        fs::write(&portable_file, br#"{"version":3,"visible":["name","size"]}"#).unwrap();
        assert!(!migrate_legacy_file_between(&legacy_root, &portable_root, rel));
        assert_eq!(
            fs::read_to_string(&portable_file).unwrap(),
            r#"{"version":3,"visible":["name","size"]}"#
        );

        // 拒绝路径穿越与同路径自迁移
        assert!(!migrate_legacy_file_between(&legacy_root, &portable_root, "..\\escape.json"));
        assert!(!migrate_legacy_file_between(&legacy_root, &legacy_root, rel));
    }

    #[test]
    fn legacy_dir_migration_copies_nested_tree_skips_locks_and_never_overwrites_nonempty_target() {
        let sb = TempSandbox::new("dir_migrate");
        let legacy_root = sb.root.join("legacy_local").join("Tools3000");
        let portable_root = sb.root.join("portable").join("data");
        fs::create_dir_all(legacy_root.join("todo").join("attachments")).unwrap();
        fs::create_dir_all(&portable_root).unwrap();

        fs::write(legacy_root.join("todo").join("todo.db.json"), br#"{"tasks":[1]}"#).unwrap();
        fs::write(legacy_root.join("todo").join("todo.lock"), b"transient").unwrap();
        fs::write(
            legacy_root.join("todo").join("attachments").join("note.txt"),
            b"hello",
        )
        .unwrap();

        // 目标目录即使已被提前建为空壳，仍应正常完成一次性无损迁移，并跳过 .lock 瞬态文件
        fs::create_dir_all(portable_root.join("todo")).unwrap();
        assert!(migrate_legacy_dir_between(&legacy_root, &portable_root, "todo"));
        assert_eq!(
            fs::read_to_string(portable_root.join("todo").join("todo.db.json")).unwrap(),
            r#"{"tasks":[1]}"#
        );
        assert_eq!(
            fs::read_to_string(portable_root.join("todo").join("attachments").join("note.txt"))
                .unwrap(),
            "hello"
        );
        assert!(!portable_root.join("todo").join("todo.lock").exists());
        assert!(legacy_root.join("todo").join("todo.db.json").is_file());

        // 目标已非空后修改内容并新增源文件 -> 绝不覆盖已有新数据
        fs::write(portable_root.join("todo").join("todo.db.json"), br#"{"tasks":[2]}"#).unwrap();
        fs::write(legacy_root.join("todo").join("extra.json"), b"old_extra").unwrap();
        assert!(!migrate_legacy_dir_between(&legacy_root, &portable_root, "todo"));
        assert_eq!(
            fs::read_to_string(portable_root.join("todo").join("todo.db.json")).unwrap(),
            r#"{"tasks":[2]}"#
        );
        assert!(!portable_root.join("todo").join("extra.json").exists());
    }

    fn find_nonexistent_drive_letter() -> char {
        for letter in ('Q'..='Z').rev() {
            let root = PathBuf::from(format!("{letter}:\\"));
            if !root.exists() {
                return letter;
            }
        }
        'Z'
    }

    #[test]
    fn hkcu_custom_data_dir_respects_priority_and_stays_standard_mode() {
        let sb = TempSandbox::new("hkcu_priority");
        let installed_exe = sb.root.join("installed_app");
        let portable_exe = sb.root.join("portable_app");
        let local_app = sb.root.join("local_appdata");
        let env_root = sb.root.join("env_override_root");
        let hkcu_existing = sb.root.join("hkcu_custom_data");
        let hkcu_to_create = sb.root.join("hkcu_created_on_demand");

        fs::create_dir_all(&installed_exe).unwrap();
        fs::create_dir_all(portable_exe.join("data")).unwrap();
        fs::create_dir_all(&local_app).unwrap();
        fs::create_dir_all(&hkcu_existing).unwrap();

        // 1. TOOLS3000_DATA_ROOT 优先级高于便携模式与 HKCU 自定义目录
        let r_env = resolve_data_dir_with_context_ex(
            Some(env_root.as_os_str()),
            Some(&portable_exe),
            Some(hkcu_existing.as_os_str()),
            Some(local_app.as_os_str()),
            true,
        )
        .unwrap();
        assert_eq!(r_env.data_dir, env_root);
        assert!(r_env.is_portable);

        // 2. 便携模式 100% 忽略 HKCU 自定义指针
        let r_port = resolve_data_dir_with_context_ex(
            None,
            Some(&portable_exe),
            Some(hkcu_existing.as_os_str()),
            Some(local_app.as_os_str()),
            true,
        )
        .unwrap();
        assert_eq!(r_port.data_dir, portable_exe.join("data"));
        assert!(r_port.is_portable);

        // 3. 标准安装模式下，存在的 HKCU 自定义目录生效，且仍为标准安装模式 (is_portable == false)
        let r_custom = resolve_data_dir_with_context_ex(
            None,
            Some(&installed_exe),
            Some(hkcu_existing.as_os_str()),
            Some(local_app.as_os_str()),
            false,
        )
        .unwrap();
        assert_eq!(r_custom.data_dir, hkcu_existing);
        assert!(!r_custom.is_portable);

        // 4. 在线本地盘符下尚不存在的目标目录：create_dirs == true 时自动创建并生效；create_dirs == false 时安全回退
        let r_no_create = resolve_data_dir_with_context_ex(
            None,
            Some(&installed_exe),
            Some(hkcu_to_create.as_os_str()),
            Some(local_app.as_os_str()),
            false,
        )
        .unwrap();
        assert_eq!(r_no_create.data_dir, local_app.join("Tools3000"));
        assert!(!r_no_create.is_portable);
        assert!(!hkcu_to_create.exists());

        let r_created = resolve_data_dir_with_context_ex(
            None,
            Some(&installed_exe),
            Some(hkcu_to_create.as_os_str()),
            Some(local_app.as_os_str()),
            true,
        )
        .unwrap();
        assert_eq!(r_created.data_dir, hkcu_to_create);
        assert!(!r_created.is_portable);
        assert!(hkcu_to_create.is_dir());
    }

    #[test]
    fn hkcu_custom_data_dir_rejects_invalid_and_offline_paths_with_clean_fallback() {
        let sb = TempSandbox::new("hkcu_reject");
        let installed_exe = sb.root.join("installed_app");
        let local_app = sb.root.join("local_appdata");
        let file_blocker = sb.root.join("occupied_file");
        fs::create_dir_all(&installed_exe).unwrap();
        fs::create_dir_all(&local_app).unwrap();
        fs::write(&file_blocker, b"not a directory").unwrap();

        let std_expected = local_app.join("Tools3000");
        let offline_drive = find_nonexistent_drive_letter();
        let offline_path = format!("{offline_drive}:\\Tools3000Data");

        let invalid_candidates: Vec<OsString> = vec![
            OsString::from(""),
            OsString::from("   "),
            OsString::from("relative\\Tools3000Data"),
            OsString::from("D:relative_without_root"),
            OsString::from("C:\\"),
            OsString::from("D:/"),
            OsString::from("D:\\.\\"),
            OsString::from("\\\\server\\share\\Tools3000Data"),
            OsString::from("//server/share/Tools3000Data"),
            OsString::from("\\\\?\\UNC\\server\\share\\Tools3000Data"),
            OsString::from("\\\\.\\C:\\Tools3000Data"),
            OsString::from("C:\\Tools3000\\..\\Escape"),
            file_blocker.into_os_string(),
            OsString::from(offline_path),
        ];

        for bad in &invalid_candidates {
            let res = resolve_data_dir_with_context_ex(
                None,
                Some(&installed_exe),
                Some(bad.as_os_str()),
                Some(local_app.as_os_str()),
                true,
            )
            .expect("must fall back cleanly to LOCALAPPDATA");
            assert_eq!(
                res.data_dir, std_expected,
                "invalid/offline custom dir {:?} must fall back to standard dir",
                bad
            );
            assert!(!res.is_portable);
        }
    }
}
