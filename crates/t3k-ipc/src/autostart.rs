//! 开机自启防开发构建目录覆写策略 (`AutoStartPolicy`)。
//!
//! 核心防回退不变量：
//! - 向上探测最多 5 层父目录是否存在 `CMakeCache.txt` / `CTestTestfile.cmake` / `cmake_install.cmake`
//!   / `CMakeFiles` 或 Rust Cargo `target/` 构建拓扑 (`Cargo.toml` 邻近 `target`)；
//! - 合成/未落盘路径按确定性开发目录拓扑 (`\build\bin\` / `\out\build\` / `\cmake-build-` /
//!   `\build-x64\` / `\build-arm64\` / `\target\debug\` / `\target\release\` 等) 识别开发产物；
//! - 严禁测试二进制 (`*test*`) 或开发构建目录覆写用户已安装的正式版开机自启；
//! - 测试模式环境变量 `TOOLS3000_TEST_MODE=1` 时全局熔断，绝不触碰宿主机 TaskScheduler。

use std::path::{Path, PathBuf};

use crate::constants::{AUTOSTART_TASK_FOLDER_NAME, AUTOSTART_TEST_MODE_ENV};

/// 自启动注册目标裁决结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoStartTargetDecision {
    /// 测试模式熔断（不写入物理计划任务）。
    SkipTestMode,
    /// 允许直接注册目标正式版/便携版可执行文件。
    RegisterExecutable(PathBuf),
    /// 调用方位于开发/测试构建目录，自动回退注册已安装的官方正式版。
    FallbackToProduction(PathBuf),
    /// 调用方位于开发/测试构建目录且机器未安装正式版，拒绝污染计划任务。
    BlockedNonProduction,
}

/// 开机自启安全策略引擎。
pub struct AutoStartPolicy;

impl AutoStartPolicy {
    pub fn task_folder_name() -> String {
        format!(r"\{AUTOSTART_TASK_FOLDER_NAME}")
    }

    pub fn task_name_for_user(username: &str) -> String {
        let user = if username.trim().is_empty() {
            "CurrentUser"
        } else {
            username.trim()
        };
        format!("Autorun for {user}")
    }

    pub fn full_task_path_for_user(username: &str) -> String {
        format!(
            r"{}\{}",
            Self::task_folder_name(),
            Self::task_name_for_user(username)
        )
    }

    pub fn is_test_mode_env() -> bool {
        Self::is_test_mode_with(|k| std::env::var(k).ok())
    }

    pub fn is_test_mode_with<F>(mut lookup: F) -> bool
    where
        F: FnMut(&str) -> Option<String>,
    {
        lookup(AUTOSTART_TEST_MODE_ENV).as_deref() == Some("1")
    }

    /// 规范化可执行文件路径（去引号、统一反斜杠、去除冗余 `.` / `..`、转小写）。
    pub fn normalize_executable_path(raw: &str) -> String {
        let trimmed = raw.trim();
        let unquoted = trimmed
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(trimmed);
        let replaced = unquoted.replace('/', "\\");
        let stripped = replaced.strip_prefix(r"\\?\").unwrap_or(&replaced);
        let mut segments: Vec<&str> = Vec::new();
        for seg in stripped.split('\\') {
            match seg {
                "" | "." => continue,
                ".." => {
                    if segments.len() > 1 {
                        segments.pop();
                    }
                }
                other => segments.push(other),
            }
        }
        segments.join("\\").to_ascii_lowercase()
    }

    /// 判断可执行文件是否处于开发编译目录（涵盖 CMake `CMakeCache.txt`/`build-*` 与 Rust `target/`）。
    pub fn is_development_binary(exe_path: &Path) -> bool {
        if exe_path.as_os_str().is_empty() {
            return false;
        }

        // 1. 向上探测最多 5 层父目录是否存在 CMake 构建标记或 Cargo workspace target 构建拓扑
        let mut probe_dir = exe_path.parent();
        let mut saw_target_dir = false;
        for _ in 0..5 {
            let Some(dir) = probe_dir else {
                break;
            };
            if dir.join("CMakeCache.txt").exists()
                || dir.join("CTestTestfile.cmake").exists()
                || dir.join("cmake_install.cmake").exists()
                || dir.join("CMakeFiles").is_dir()
            {
                return true;
            }
            if dir
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("target"))
            {
                saw_target_dir = true;
            } else if saw_target_dir && dir.join("Cargo.toml").is_file() {
                return true;
            }
            probe_dir = dir.parent();
        }

        // 2. 磁盘上真实存在但周边无任何 CMake/Cargo 构建标志文件，判定为正式版/便携版
        // （防止用户名含 `build`/`target` 误伤）
        if exe_path.exists() {
            return false;
        }

        // 3. 对尚未落盘的合成/远端路径，匹配确定性构建目录拓扑特征
        let norm = Self::normalize_executable_path(&exe_path.to_string_lossy());
        Self::matches_synthetic_dev_topology(&norm)
    }

    fn matches_synthetic_dev_topology(norm_lower: &str) -> bool {
        const DEV_PATTERNS: &[&str] = &[
            r"\build\bin\",
            r"\out\build\",
            r"\cmake-build-",
            r"\build-x64\",
            r"\build-arm64\",
            r"\build-",
            r"\target\debug\",
            r"\target\release\",
            r"\target\x86_64-pc-windows-msvc\",
            r"\target\aarch64-pc-windows-msvc\",
        ];
        DEV_PATTERNS.iter().any(|pat| norm_lower.contains(pat))
    }

    /// 判断是否为非生产环境二进制（单元测试套件或开发编译目录产物）。
    pub fn is_non_production_binary(exe_path: &Path) -> bool {
        if let Some(name) = exe_path.file_name().and_then(|n| n.to_str())
            && name.to_ascii_lowercase().contains("test")
        {
            return true;
        }
        Self::is_development_binary(exe_path)
    }

    /// 综合裁决最终允许写入开机自启计划任务的可执行文件目标。
    pub fn resolve_registration_target(
        exe_path: &Path,
        installed_production_exe: Option<&Path>,
        test_mode: bool,
    ) -> AutoStartTargetDecision {
        if test_mode {
            return AutoStartTargetDecision::SkipTestMode;
        }
        if !Self::is_non_production_binary(exe_path) {
            return AutoStartTargetDecision::RegisterExecutable(exe_path.to_path_buf());
        }
        match installed_production_exe {
            Some(prod) if !prod.as_os_str().is_empty() => {
                AutoStartTargetDecision::FallbackToProduction(prod.to_path_buf())
            }
            _ => AutoStartTargetDecision::BlockedNonProduction,
        }
    }

    /// 解析任务计划 XML 中的 `<Command>` 是否指向目标可执行文件。
    pub fn task_xml_targets_executable(task_xml: &str, executable: &Path) -> bool {
        let Some(cmd) = extract_xml_element(task_xml, "Command") else {
            return false;
        };
        Self::normalize_executable_path(&cmd)
            == Self::normalize_executable_path(&executable.to_string_lossy())
    }
}

fn extract_xml_element(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)?;
    let raw = &xml[start..start + end];
    Some(
        raw.replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn detects_cmake_and_cargo_dev_directories_without_false_positive_on_production() {
        // 1. 合成路径特征检测
        assert!(AutoStartPolicy::is_development_binary(Path::new(
            r"C:\repo\Tools3000\build-x64\Release\Tools3000.exe"
        )));
        assert!(AutoStartPolicy::is_development_binary(Path::new(
            r"C:\repo\Tools3000\build-arm64\Tools3000.exe"
        )));
        assert!(AutoStartPolicy::is_development_binary(Path::new(
            r"C:\repo\Tools3000Rust\target\release\Tools3000.exe"
        )));
        assert!(AutoStartPolicy::is_development_binary(Path::new(
            r"C:\repo\Tools3000Rust\target\aarch64-pc-windows-msvc\debug\Tools3000.exe"
        )));
        assert!(AutoStartPolicy::is_non_production_binary(Path::new(
            r"C:\Program Files\Tools3000\Tools3000Tests_Core.exe"
        )));

        // 2. 正式安装路径允许注册
        let prod = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        assert!(!AutoStartPolicy::is_non_production_binary(prod));
        assert_eq!(
            AutoStartPolicy::resolve_registration_target(prod, None, false),
            AutoStartTargetDecision::RegisterExecutable(prod.to_path_buf())
        );

        // 3. 开发产物尝试注册时自动回退正式版；无正式版则阻断
        let dev = Path::new(r"C:\repo\Tools3000Rust\target\debug\Tools3000.exe");
        assert_eq!(
            AutoStartPolicy::resolve_registration_target(dev, Some(prod), false),
            AutoStartTargetDecision::FallbackToProduction(prod.to_path_buf())
        );
        assert_eq!(
            AutoStartPolicy::resolve_registration_target(dev, None, false),
            AutoStartTargetDecision::BlockedNonProduction
        );
        assert_eq!(
            AutoStartPolicy::resolve_registration_target(prod, None, true),
            AutoStartTargetDecision::SkipTestMode
        );
    }

    #[test]
    fn real_filesystem_probe_detects_cmake_cache_marker() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_autostart_ut_{}",
            std::process::id()
        ));
        let bin_dir = tmp.join("bin").join("Release");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_exe = bin_dir.join("Tools3000.exe");
        fs::write(&fake_exe, b"stub").unwrap();
        // 无 CMakeCache.txt 时视为便携/正式版
        assert!(!AutoStartPolicy::is_development_binary(&fake_exe));

        // 写入 CMakeCache.txt 后立即识别为开发构建目录
        fs::write(tmp.join("CMakeCache.txt"), b"CMAKE_BUILD_TYPE=Release").unwrap();
        assert!(AutoStartPolicy::is_development_binary(&fake_exe));

        let _ = fs::remove_dir_all(&tmp);
    }
}
