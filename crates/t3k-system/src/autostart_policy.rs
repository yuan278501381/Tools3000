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

use crate::constants::{
    AUTOSTART_CLI_FLAG, AUTOSTART_TASK_FOLDER_NAME, AUTOSTART_TEST_MODE_ENV,
};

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

        if exe_path.exists() {
            return false;
        }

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

    /// 构造统一的开机自启命令行参数（严格区分管理员任务计划与普通权限 HKCU Run）。
    pub fn build_autostart_arguments(run_as_admin: bool) -> &'static str {
        if run_as_admin {
            AUTOSTART_CLI_FLAG
        } else {
            "--autostart --no-elevate"
        }
    }

    /// 构造写入 `HKCU\...\CurrentVersion\Run` 的完整带引号命令行字符串。
    pub fn build_hkcu_run_command(exe_path: &Path, run_as_admin: bool) -> String {
        let args = Self::build_autostart_arguments(run_as_admin);
        format!("\"{}\" {args}", exe_path.display())
    }

    /// 从 `HKCU\...\Run` 命令行值精准提取目标可执行文件路径并规范化。
    pub fn extract_executable_from_command_line(raw_cmd: &str) -> String {
        let trimmed = raw_cmd.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let exe_part = if let Some(rest) = trimmed.strip_prefix('"') {
            match rest.find('"') {
                Some(end) => &rest[..end],
                None => rest,
            }
        } else {
            let lower = trimmed.to_ascii_lowercase();
            if let Some(pos) = lower.find(".exe") {
                &trimmed[..pos + 4]
            } else {
                trimmed.split_whitespace().next().unwrap_or(trimmed)
            }
        };
        Self::normalize_executable_path(exe_part)
    }

    /// 判断 `HKCU\...\Run` 命令行字符串是否指向指定可执行文件。
    pub fn command_line_targets_executable(raw_cmd: &str, executable: &Path) -> bool {
        let actual = Self::extract_executable_from_command_line(raw_cmd);
        let expected = Self::normalize_executable_path(&executable.to_string_lossy());
        !actual.is_empty() && actual == expected
    }

    /// 解析 Windows `Explorer\StartupApproved\Run` 12 字节二进制值，判断是否被手动禁用。
    pub fn parse_startup_approved_disabled(raw: &[u8]) -> Option<bool> {
        if raw.len() < 4 {
            return None;
        }
        Some((raw[0] & 0x01) != 0)
    }

    /// 构造表示“已启用”的标准 12 字节 `StartupApproved\Run` 二进制值。
    pub const fn startup_approved_enabled_bytes() -> [u8; 12] {
        [0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]
    }

    /// 探测本机已安装的官方正式版 `Tools3000.exe` 路径（用于开发环境防覆写回退）。
    pub fn detect_installed_production_executable() -> Option<PathBuf> {
        if let Ok(pf) = std::env::var("ProgramFiles") {
            let candidate = PathBuf::from(pf).join("Tools3000").join("Tools3000.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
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

        let prod = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        assert!(!AutoStartPolicy::is_non_production_binary(prod));
        assert_eq!(
            AutoStartPolicy::resolve_registration_target(prod, None, false),
            AutoStartTargetDecision::RegisterExecutable(prod.to_path_buf())
        );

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
            "t3k_autostart_sys_ut_{}",
            std::process::id()
        ));
        let bin_dir = tmp.join("bin").join("Release");
        fs::create_dir_all(&bin_dir).unwrap();
        let fake_exe = bin_dir.join("Tools3000.exe");
        fs::write(&fake_exe, b"stub").unwrap();
        assert!(!AutoStartPolicy::is_development_binary(&fake_exe));

        fs::write(tmp.join("CMakeCache.txt"), b"CMAKE_BUILD_TYPE=Release").unwrap();
        assert!(AutoStartPolicy::is_development_binary(&fake_exe));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn parses_startup_approved_disabled_and_hkcu_run_command_lines() {
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(&[
                0x02, 0x00, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0
            ]),
            Some(false)
        );
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(&[
                0x03, 0x00, 0x00, 0x00, 0x10, 0x20, 0x30, 0x40, 0, 0, 0, 0
            ]),
            Some(true)
        );
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(&[0x01, 0x00, 0x00, 0x00]),
            Some(true)
        );
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(&[0x06, 0x00, 0x00, 0x00]),
            Some(false)
        );
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(&[0x03, 0x00]),
            None
        );
        assert_eq!(
            AutoStartPolicy::parse_startup_approved_disabled(
                &AutoStartPolicy::startup_approved_enabled_bytes()
            ),
            Some(false)
        );

        let exe = Path::new(r"C:\Program Files\Tools3000\Tools3000.exe");
        let cmd_std = AutoStartPolicy::build_hkcu_run_command(exe, false);
        assert_eq!(
            cmd_std,
            r#""C:\Program Files\Tools3000\Tools3000.exe" --autostart --no-elevate"#
        );
        assert!(AutoStartPolicy::command_line_targets_executable(&cmd_std, exe));
        assert!(AutoStartPolicy::command_line_targets_executable(
            r"C:\Program Files\Tools3000\Tools3000.exe --minimized",
            exe
        ));
        assert!(!AutoStartPolicy::command_line_targets_executable(
            r#""D:\Other\Tools3000.exe" --autostart"#,
            exe
        ));

        assert_eq!(AutoStartPolicy::build_autostart_arguments(true), "--autostart");
        assert_eq!(
            AutoStartPolicy::build_autostart_arguments(false),
            "--autostart --no-elevate"
        );
    }
}
