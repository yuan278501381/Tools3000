//! 第三方文件管理器统一适配器注册表 (SSOT) 与安全启动策略引擎。
//!
//! 严格对照原 C++ `FileManagerAdapterRegistry.h` 与 `FileManagerLauncher.cpp`：
//! - 集中维护 Windows Explorer 与 15 类第三方文件管理器 / 压缩包宿主描述符（共 16 类）；
//! - 统一路径存在性探测经 `t3k_system::safe_path::probe_path_safe`（0 裸 `GetFileAttributesW`）；
//! - 启动计划严格经 `CreateProcessW` Unicode 静默拉起（0 裸 `ShellExecuteW` / `SHOpenFolderAndSelectItems`）。

#[cfg(windows)]
mod win32_exec;

use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_logging::t3k_warn;
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

use crate::constants::DIALOG_SAFE_PROBE_TIMEOUT_MS;
use crate::policy::FileManagerKind;

const DETECTED_MANAGERS_CACHE_TTL: Duration = Duration::from_secs(60);

struct DetectedManagersCacheState {
    updated_at: Option<Instant>,
    sys_default_exe: String,
    managers: Vec<DetectedFileManager>,
}

fn detected_managers_cache() -> &'static Mutex<DetectedManagersCacheState> {
    static CACHE: OnceLock<Mutex<DetectedManagersCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| {
        Mutex::new(DetectedManagersCacheState {
            updated_at: None,
            sys_default_exe: String::new(),
            managers: Vec::new(),
        })
    })
}

/// 文件管理器集成支持等级分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SupportTier {
    /// 官方/系统原生协议（Explorer IShellWindows / DOpus dopusrt / Arke Pipe）。
    NativeApi = 0,
    /// 标准控件句柄 / UIA 控件树精准探测。
    FrameworkProbe = 1,
    /// 纯自绘无/弱 UIA 管理器，多通道标题 + 状态文件 + 有界 UIA + 句柄兜底。
    TitleAndStateProbe = 2,
}

/// 活动目录探测主策略分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStrategy {
    None = 0,
    ShellCom = 1,
    DopusRtAndWin32 = 2,
    ArkePipe = 3,
    OneCommanderUia = 4,
    Win32ChildControl = 5,
    ModernUiaAndTitle = 6,
    RustyFilesMultiChannel = 7,
}

/// 16 类文件管理器规范枚举（SSOT，对齐 `FileManagerAdapterRegistry.h`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreFileManagerKind {
    #[default]
    None = 0,
    WindowsExplorer = 1,
    DirectoryOpus = 2,
    TotalCommander = 3,
    Xyplorer = 4,
    QDir = 5,
    FilesApp = 6,
    OneCommander = 7,
    FreeCommander = 8,
    DoubleCommander = 9,
    Tablacus = 10,
    MultiCommander = 11,
    ExplorerPlusPlus = 12,
    FilePilot = 13,
    Arke = 14,
    RustyFiles = 15,
    WinRar = 16,
}

/// 单个文件管理器适配器的静态元数据描述符。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileManagerDescriptor {
    pub kind: CoreFileManagerKind,
    pub id: &'static str,
    pub display_name: &'static str,
    pub support_tier: SupportTier,
    pub probe_strategy: ProbeStrategy,
    pub supports_async_fallback: bool,
    pub is_real_file_manager: bool,
    pub exclude_system_dialog_class: bool,
    pub require_window_class_match: bool,
    pub process_names_lower: &'static [&'static str],
    pub window_classes: &'static [&'static str],
    pub excluded_window_classes: &'static [&'static str],
}

/// 全部 16 类文件管理器适配器静态注册表（单一事实源）。
pub const FILE_MANAGER_DESCRIPTORS: [FileManagerDescriptor; 16] = [
    FileManagerDescriptor {
        kind: CoreFileManagerKind::WindowsExplorer,
        id: "explorer",
        display_name: "Windows File Explorer",
        support_tier: SupportTier::NativeApi,
        probe_strategy: ProbeStrategy::ShellCom,
        supports_async_fallback: false,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: true,
        process_names_lower: &["explorer.exe"],
        window_classes: &["CabinetWClass", "ExploreWClass"],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::DirectoryOpus,
        id: "dopus",
        display_name: "Directory Opus",
        support_tier: SupportTier::NativeApi,
        probe_strategy: ProbeStrategy::DopusRtAndWin32,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["dopus.exe"],
        window_classes: &["dopus.lister"],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::Arke,
        id: "arke",
        display_name: "Arke",
        support_tier: SupportTier::NativeApi,
        probe_strategy: ProbeStrategy::ArkePipe,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["arke.exe"],
        window_classes: &["ArkeWindow"],
        excluded_window_classes: &["ArkeWindow.Popup"],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::TotalCommander,
        id: "totalcmd",
        display_name: "Total Commander",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::Win32ChildControl,
        supports_async_fallback: false,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["totalcmd.exe", "totalcmd64.exe"],
        window_classes: &["TTOTAL_CMD"],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::Xyplorer,
        id: "xyplorer",
        display_name: "XYplorer",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::Win32ChildControl,
        supports_async_fallback: false,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["xyplorer.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::QDir,
        id: "qdir",
        display_name: "Q-Dir",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::Win32ChildControl,
        supports_async_fallback: false,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["q-dir.exe", "q-dir_x64.exe", "q-dir_x86.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::OneCommander,
        id: "onecommander",
        display_name: "OneCommander",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::OneCommanderUia,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["onecommander.exe", "onecommanderv3.exe", "onecommander.v3.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::FilesApp,
        id: "files",
        display_name: "Files App",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["files.exe", "files-dev.exe", "files-preview.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::FreeCommander,
        id: "freecommander",
        display_name: "FreeCommander",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["freecommander.exe", "freecommanderxe.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::DoubleCommander,
        id: "doublecmd",
        display_name: "Double Commander",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["doublecmd.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::Tablacus,
        id: "tablacus",
        display_name: "Tablacus Explorer",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["te64.exe", "te32.exe", "tablacus.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::MultiCommander,
        id: "multicommander",
        display_name: "Multi Commander",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["multicommander.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::ExplorerPlusPlus,
        id: "explorerpp",
        display_name: "Explorer++",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["explorer++.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::FilePilot,
        id: "filepilot",
        display_name: "File Pilot",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::ModernUiaAndTitle,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["fpilot.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::RustyFiles,
        id: "rustyfiles",
        display_name: "RustyFiles",
        support_tier: SupportTier::TitleAndStateProbe,
        probe_strategy: ProbeStrategy::RustyFilesMultiChannel,
        supports_async_fallback: true,
        is_real_file_manager: true,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["rustyfiles.exe"],
        window_classes: &[],
        excluded_window_classes: &[],
    },
    FileManagerDescriptor {
        kind: CoreFileManagerKind::WinRar,
        id: "winrar",
        display_name: "WinRAR",
        support_tier: SupportTier::FrameworkProbe,
        probe_strategy: ProbeStrategy::Win32ChildControl,
        supports_async_fallback: false,
        is_real_file_manager: false,
        exclude_system_dialog_class: true,
        require_window_class_match: false,
        process_names_lower: &["winrar.exe"],
        window_classes: &["WinRarWindow"],
        excluded_window_classes: &[],
    },
];

/// 将 16 类规范文件管理器枚举映射至对话框策略路由分类。
#[inline]
pub const fn to_dialog_file_manager_kind(kind: CoreFileManagerKind) -> FileManagerKind {
    match kind {
        CoreFileManagerKind::WindowsExplorer => FileManagerKind::WindowsExplorer,
        CoreFileManagerKind::TotalCommander => FileManagerKind::TotalCommander,
        CoreFileManagerKind::DirectoryOpus => FileManagerKind::DirectoryOpus,
        CoreFileManagerKind::Xyplorer => FileManagerKind::Xyplorer,
        CoreFileManagerKind::QDir => FileManagerKind::QDir,
        CoreFileManagerKind::Arke => FileManagerKind::Arke,
        CoreFileManagerKind::OneCommander => FileManagerKind::OneCommander,
        CoreFileManagerKind::WinRar => FileManagerKind::WinRar,
        CoreFileManagerKind::FilesApp
        | CoreFileManagerKind::FreeCommander
        | CoreFileManagerKind::DoubleCommander
        | CoreFileManagerKind::Tablacus
        | CoreFileManagerKind::MultiCommander
        | CoreFileManagerKind::ExplorerPlusPlus
        | CoreFileManagerKind::FilePilot
        | CoreFileManagerKind::RustyFiles => FileManagerKind::ModernThirdParty,
        CoreFileManagerKind::None => FileManagerKind::None,
    }
}

#[inline]
fn base_file_name(raw: &str) -> &str {
    raw.rsplit_once(['\\', '/']).map_or(raw, |(_, f)| f)
}

#[inline]
fn is_system_transient_dialog_or_tooltip(class_name: &str) -> bool {
    class_name == "#32770"
        || class_name == "#32768"
        || class_name.eq_ignore_ascii_case("tooltips_class32")
}

/// 第三方文件管理器适配器统一注册表 (SSOT)。
pub struct FileManagerAdapterRegistry;

impl FileManagerAdapterRegistry {
    pub fn descriptors() -> &'static [FileManagerDescriptor] {
        &FILE_MANAGER_DESCRIPTORS
    }

    pub fn find_descriptor(kind: CoreFileManagerKind) -> Option<&'static FileManagerDescriptor> {
        if kind == CoreFileManagerKind::None {
            return None;
        }
        FILE_MANAGER_DESCRIPTORS.iter().find(|d| d.kind == kind)
    }

    pub fn support_tier_of(kind: CoreFileManagerKind) -> SupportTier {
        Self::find_descriptor(kind)
            .map(|d| d.support_tier)
            .unwrap_or(SupportTier::TitleAndStateProbe)
    }

    pub fn probe_strategy_of(kind: CoreFileManagerKind) -> ProbeStrategy {
        Self::find_descriptor(kind)
            .map(|d| d.probe_strategy)
            .unwrap_or(ProbeStrategy::None)
    }

    /// 统一识别入口（进程名/完整路径 + 窗口类名）。
    pub fn identify_file_manager(
        process_name_or_path: &str,
        class_name: &str,
    ) -> CoreFileManagerKind {
        if !class_name.is_empty() {
            for desc in &FILE_MANAGER_DESCRIPTORS {
                if desc
                    .excluded_window_classes
                    .iter()
                    .any(|ex| class_name.eq_ignore_ascii_case(ex))
                {
                    return CoreFileManagerKind::None;
                }
            }
            for desc in &FILE_MANAGER_DESCRIPTORS {
                if desc
                    .window_classes
                    .iter()
                    .any(|wc| class_name.eq_ignore_ascii_case(wc))
                {
                    return desc.kind;
                }
            }
        }

        let base_proc = base_file_name(process_name_or_path.trim());
        if base_proc.is_empty() {
            return CoreFileManagerKind::None;
        }
        let is_transient = is_system_transient_dialog_or_tooltip(class_name);
        for desc in &FILE_MANAGER_DESCRIPTORS {
            if desc.require_window_class_match {
                continue;
            }
            if desc
                .process_names_lower
                .iter()
                .any(|p| base_proc.eq_ignore_ascii_case(p))
            {
                if desc.exclude_system_dialog_class && is_transient {
                    return CoreFileManagerKind::None;
                }
                return desc.kind;
            }
        }
        CoreFileManagerKind::None
    }
}

// ── FileManagerLauncher 预设与策略求解 ───────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileManagerAction {
    OpenDirectory = 0,
    RevealItem = 1,
    OpenOrSelectAuto = 2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileManagerConfig {
    pub mode: String,
    pub preset_id: String,
    pub custom_exe_path: String,
    pub custom_open_folder_args: String,
    pub custom_select_file_args: String,
}

impl Default for FileManagerConfig {
    fn default() -> Self {
        Self {
            mode: "auto".to_string(),
            preset_id: "explorer".to_string(),
            custom_exe_path: String::new(),
            custom_open_folder_args: "\"{dir}\"".to_string(),
            custom_select_file_args: "\"{path}\"".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedFileManager {
    pub id: String,
    pub name: String,
    pub exe_path: String,
    pub open_folder_args: String,
    pub select_file_args: String,
    pub installed: bool,
    pub is_system_default: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveFileManagerInfo {
    pub configured_mode: String,
    pub resolved_id: String,
    pub display_name: String,
    pub exe_path: String,
    pub valid: bool,
    pub fallback_to_explorer: bool,
    pub fallback_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileManagerLaunchPlan {
    pub use_native_shell_select: bool,
    pub reveal_in_parent: bool,
    pub exe_path: String,
    pub args: String,
    pub watch_process_name: String,
    pub expect_cabinet_folder: bool,
    pub resolved_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileManagerTestResult {
    pub success: bool,
    pub path: String,
    pub resolved_id: String,
    pub display_name: String,
    pub exe_path: String,
    pub args: String,
    pub error_code: String,
}

struct FileManagerPresetSpec {
    id: &'static str,
    display_name: &'static str,
    exe_names: &'static [&'static str],
    open_folder_args: &'static str,
    select_file_args: &'static str,
}

const PRESETS: [FileManagerPresetSpec; 14] = [
    FileManagerPresetSpec {
        id: "explorer",
        display_name: "Windows Explorer",
        exe_names: &["explorer.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "/select,\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "rustyfiles",
        display_name: "RustyFiles",
        exe_names: &["rustyfiles.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "/select,\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "arke",
        display_name: "Arke",
        exe_names: &["arke.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "\"{dir}\"",
    },
    FileManagerPresetSpec {
        id: "files",
        display_name: "Files",
        exe_names: &["files.exe", "files-dev.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "dopus",
        display_name: "Directory Opus",
        exe_names: &["dopusrt.exe", "dopus.exe"],
        open_folder_args: "/acmd Go \"{dir}\" NEWTAB=findexisting",
        select_file_args: "/acmd Go \"{path}\" NEWTAB=findexisting",
    },
    FileManagerPresetSpec {
        id: "totalcmd",
        display_name: "Total Commander",
        exe_names: &["totalcmd64.exe", "totalcmd.exe"],
        open_folder_args: "/O /T /L=\"{dir}\"",
        select_file_args: "/O /T /L=\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "onecommander",
        display_name: "OneCommander",
        exe_names: &["onecommander.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "xyplorer",
        display_name: "XYplorer",
        exe_names: &["xyplorer.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "/select=\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "qdir",
        display_name: "Q-Dir",
        exe_names: &["q-dir_x64.exe", "q-dir.exe"],
        open_folder_args: "/e,\"{dir}\"",
        select_file_args: "/e,/select,\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "doublecmd",
        display_name: "Double Commander",
        exe_names: &["doublecmd.exe"],
        open_folder_args: "-C -T \"{dir}\"",
        select_file_args: "-C -T \"{path}\"",
    },
    FileManagerPresetSpec {
        id: "freecommander",
        display_name: "FreeCommander XE",
        exe_names: &["freecommander.exe"],
        open_folder_args: "/C /T /L=\"{dir}\"",
        select_file_args: "/C /T /L=\"{path}\"",
    },
    FileManagerPresetSpec {
        id: "multicommander",
        display_name: "Multi Commander",
        exe_names: &["multicommander.exe"],
        open_folder_args: "/T /OPEN \"{dir}\"",
        select_file_args: "/T /OPEN \"{path}\"",
    },
    FileManagerPresetSpec {
        id: "explorerpp",
        display_name: "Explorer++",
        exe_names: &["explorer++.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "\"{dir}\"",
    },
    FileManagerPresetSpec {
        id: "filepilot",
        display_name: "File Pilot",
        exe_names: &["fpilot.exe"],
        open_folder_args: "\"{dir}\"",
        select_file_args: "\"{dir}\"",
    },
];

fn find_preset_spec(id: &str) -> Option<&'static FileManagerPresetSpec> {
    PRESETS.iter().find(|s| s.id == id)
}

fn is_drive_root_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

fn is_unc_share_root_path(p: &str) -> bool {
    if !p.starts_with(r"\\") {
        return false;
    }
    let tail = &p[2..];
    let Some(first_sep) = tail.find('\\') else {
        return false;
    };
    if first_sep == 0 || first_sep + 1 >= tail.len() {
        return false;
    }
    !tail[first_sep + 1..].contains('\\')
}

fn resolve_watch_process_name_for_exe(exe_path: &str, preset_id: &str) -> String {
    if preset_id == "dopus" {
        return "dopus.exe".to_string();
    }
    let base = base_file_name(exe_path).to_ascii_lowercase();
    if base.is_empty() {
        "explorer.exe".to_string()
    } else {
        base
    }
}

fn file_exists_safe(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let opts = SafeProbeOptions {
        timeout_ms: DIALOG_SAFE_PROBE_TIMEOUT_MS,
        block_cloud_placeholder: false,
        allow_elevated_mapped_drive_fallback: true,
        ..SafeProbeOptions::default()
    };
    let res = probe_path_safe(Path::new(path), &opts);
    res.is_ok() && !res.is_directory
}

fn dir_exists_safe(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let opts = SafeProbeOptions {
        timeout_ms: DIALOG_SAFE_PROBE_TIMEOUT_MS,
        block_cloud_placeholder: false,
        allow_elevated_mapped_drive_fallback: true,
        ..SafeProbeOptions::default()
    };
    probe_path_safe(Path::new(path), &opts).is_accessible_directory()
}

/// 全局统一第三方文件管理器启动器（纯 Rust 策略引擎 + Win32 CreateProcessW 静默执行）。
pub struct FileManagerLauncher;

impl FileManagerLauncher {
    /// 从 `/general/fileManager/*` 读取当前配置（接受配置对象快照）。
    pub fn config_from_json(val: Option<&Value>) -> FileManagerConfig {
        let mut cfg = FileManagerConfig::default();
        let Some(obj) = val.and_then(Value::as_object) else {
            return cfg;
        };
        if let Some(m) = obj.get("mode").and_then(Value::as_str) {
            cfg.mode = m.to_string();
        }
        if let Some(p) = obj.get("presetId").and_then(Value::as_str) {
            cfg.preset_id = p.to_string();
        }
        if let Some(e) = obj.get("customExePath").and_then(Value::as_str) {
            cfg.custom_exe_path = e.to_string();
        }
        if let Some(o) = obj.get("customOpenFolderArgs").and_then(Value::as_str) {
            cfg.custom_open_folder_args = o.to_string();
        }
        if let Some(s) = obj.get("customSelectFileArgs").and_then(Value::as_str) {
            cfg.custom_select_file_args = s.to_string();
        }
        cfg
    }

    /// 清洗用户输入的可执行文件路径（去空白、去引号，展开 %VAR% 环境变量）。
    pub fn sanitize_executable_path(raw: &str) -> String {
        let mut s = raw.trim();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            s = s[1..s.len() - 1].trim();
        }
        if s.is_empty() {
            return String::new();
        }
        expand_env_vars(s)
    }

    /// 规范化目标路径（去引号与非根目录尾随反斜杠，保留盘符根如 `E:\` 与 UNC 根）。
    pub fn normalize_target_path(raw: &str) -> String {
        let mut s = raw.trim().to_string();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            s = s[1..s.len() - 1].trim().to_string();
        }
        if s.is_empty() {
            return String::new();
        }
        s = s.replace('/', "\\");
        while s.len() > 3 && s.ends_with('\\') && !is_unc_share_root_path(&s) {
            s.pop();
        }
        let b = s.as_bytes();
        if b.len() == 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
            s.push('\\');
        }
        s
    }

    /// 从注册表命令模板（如 `"\"C:\\Path\\Arke.exe\" \"%1\""`）提取可执行文件路径。
    pub fn extract_executable_from_command_string(raw_command: &str) -> String {
        let trimmed = raw_command.trim();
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
            if let Some(exe_idx) = lower.find(".exe") {
                let end = exe_idx + 4;
                if end == trimmed.len()
                    || trimmed.as_bytes()[end].is_ascii_whitespace()
                {
                    &trimmed[..end]
                } else {
                    trimmed.split_whitespace().next().unwrap_or("")
                }
            } else {
                trimmed.split_whitespace().next().unwrap_or("")
            }
        };
        Self::sanitize_executable_path(exe_part)
    }

    /// 按可执行文件 basename 匹配预设 ID（如 `rustyfiles.exe` -> `"rustyfiles"`）。
    pub fn match_preset_id_by_exe_path(exe_path: &str) -> String {
        let clean = Self::sanitize_executable_path(exe_path);
        if clean.is_empty() {
            return String::new();
        }
        let fn_lower = base_file_name(&clean).to_ascii_lowercase();
        for spec in &PRESETS {
            if spec
                .exe_names
                .iter()
                .any(|name| fn_lower == *name)
            {
                return spec.id.to_string();
            }
        }
        String::new()
    }

    /// 格式化命令模板占位符 (`{path}` / `{dir}` / `{name}` / `%1`)。
    pub fn expand_command_template(
        tmpl: &str,
        target_path: &str,
        dir_path: &str,
        file_name: &str,
    ) -> String {
        let base = if tmpl.trim().is_empty() {
            "\"{dir}\""
        } else {
            tmpl
        };
        base.replace("{path}", target_path)
            .replace("{dir}", dir_path)
            .replace("{name}", file_name)
            .replace("%1", target_path)
    }

    /// 评估当前真实生效的文件管理器与降级原因（100% 离线可测）。
    pub fn evaluate_effective_manager(
        cfg: &FileManagerConfig,
        system_default_exe_path: &str,
        detected_managers: &[DetectedFileManager],
        verify_custom_exe_on_disk: bool,
    ) -> EffectiveFileManagerInfo {
        let mut info = EffectiveFileManagerInfo {
            configured_mode: if cfg.mode.is_empty() {
                "auto".to_string()
            } else {
                cfg.mode.clone()
            },
            resolved_id: "explorer".to_string(),
            display_name: "Windows Explorer".to_string(),
            exe_path: String::new(),
            valid: true,
            fallback_to_explorer: false,
            fallback_reason: String::new(),
        };

        if cfg.mode == "custom" {
            let clean_exe = Self::sanitize_executable_path(&cfg.custom_exe_path);
            if clean_exe.is_empty() {
                info.valid = false;
                info.fallback_to_explorer = true;
                info.fallback_reason = "custom_exe_empty".to_string();
                return info;
            }
            if verify_custom_exe_on_disk && !file_exists_safe(&clean_exe) {
                info.exe_path = clean_exe;
                info.valid = false;
                info.fallback_to_explorer = true;
                info.fallback_reason = "custom_exe_not_found".to_string();
                return info;
            }
            info.resolved_id = "custom".to_string();
            let base = base_file_name(&clean_exe);
            info.display_name = if base.is_empty() {
                "Custom".to_string()
            } else {
                base.to_string()
            };
            info.exe_path = clean_exe;
            return info;
        }

        if cfg.mode == "preset" {
            if cfg.preset_id.is_empty() || cfg.preset_id == "explorer" {
                return info;
            }
            if let Some(spec) = find_preset_spec(&cfg.preset_id) {
                info.display_name = spec.display_name.to_string();
            }
            if let Some(det) = detected_managers
                .iter()
                .find(|m| m.id == cfg.preset_id && m.installed && !m.exe_path.is_empty())
            {
                info.resolved_id = det.id.clone();
                info.display_name = det.name.clone();
                info.exe_path = det.exe_path.clone();
                return info;
            }
            info.valid = false;
            info.fallback_to_explorer = true;
            info.fallback_reason = "preset_not_installed".to_string();
            return info;
        }

        // auto 模式：遵循系统默认第三方管理器 -> 回退 Windows Explorer
        let clean_sys = Self::sanitize_executable_path(system_default_exe_path);
        if !clean_sys.is_empty() {
            let fn_lower = base_file_name(&clean_sys).to_ascii_lowercase();
            if fn_lower != "explorer.exe" {
                let matched_preset = Self::match_preset_id_by_exe_path(&clean_sys);
                if !matched_preset.is_empty() {
                    info.resolved_id = matched_preset.clone();
                    if let Some(spec) = find_preset_spec(&matched_preset) {
                        info.display_name = spec.display_name.to_string();
                    }
                } else {
                    info.resolved_id = "system_third_party".to_string();
                    info.display_name = base_file_name(&clean_sys).to_string();
                }
                info.exe_path = clean_sys;
                return info;
            }
        }
        info
    }

    /// 求解最终启动计划（纯算法无 I/O，100% 离线可单测）。
    pub fn resolve_launch_plan(
        target_path: &str,
        is_directory: bool,
        cfg: &FileManagerConfig,
        system_default_exe_path: &str,
        detected_managers: &[DetectedFileManager],
        action: FileManagerAction,
    ) -> FileManagerLaunchPlan {
        let mut plan = FileManagerLaunchPlan {
            use_native_shell_select: true,
            reveal_in_parent: false,
            exe_path: String::new(),
            args: String::new(),
            watch_process_name: "explorer.exe".to_string(),
            expect_cabinet_folder: true,
            resolved_id: "explorer".to_string(),
        };

        let clean_target = Self::normalize_target_path(target_path);
        let at_root = is_drive_root_path(&clean_target) || is_unc_share_root_path(&clean_target);
        let want_reveal = match action {
            FileManagerAction::OpenDirectory => false,
            FileManagerAction::RevealItem => !at_root,
            FileManagerAction::OpenOrSelectAuto => !is_directory && !at_root,
        };
        plan.reveal_in_parent = want_reveal;

        let dir_path = if want_reveal {
            Path::new(&clean_target)
                .parent()
                .map(|p| Self::normalize_target_path(&p.to_string_lossy()))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| clean_target.clone())
        } else {
            clean_target.clone()
        };
        let file_name = base_file_name(&clean_target).to_string();

        if cfg.mode == "custom" {
            let clean_exe = Self::sanitize_executable_path(&cfg.custom_exe_path);
            if !clean_exe.is_empty() {
                let tmpl = if want_reveal {
                    if cfg.custom_select_file_args.is_empty() {
                        "\"{path}\""
                    } else {
                        &cfg.custom_select_file_args
                    }
                } else if cfg.custom_open_folder_args.is_empty() {
                    "\"{dir}\""
                } else {
                    &cfg.custom_open_folder_args
                };
                plan.use_native_shell_select = false;
                plan.exe_path = clean_exe.clone();
                plan.args = Self::expand_command_template(tmpl, &clean_target, &dir_path, &file_name);
                plan.watch_process_name = resolve_watch_process_name_for_exe(&clean_exe, "");
                plan.expect_cabinet_folder = plan.watch_process_name == "explorer.exe";
                plan.resolved_id = "custom".to_string();
                return plan;
            }
        }

        if cfg.mode == "preset" {
            if cfg.preset_id.is_empty() || cfg.preset_id == "explorer" {
                return plan;
            }
            if let Some(det) = detected_managers
                .iter()
                .find(|m| m.id == cfg.preset_id && m.installed && !m.exe_path.is_empty())
            {
                let tmpl = if want_reveal {
                    &det.select_file_args
                } else {
                    &det.open_folder_args
                };
                plan.use_native_shell_select = false;
                plan.exe_path = det.exe_path.clone();
                plan.args = Self::expand_command_template(tmpl, &clean_target, &dir_path, &file_name);
                plan.watch_process_name = resolve_watch_process_name_for_exe(&det.exe_path, &det.id);
                plan.expect_cabinet_folder = plan.watch_process_name == "explorer.exe";
                plan.resolved_id = det.id.clone();
                return plan;
            }
            return plan;
        }

        // auto 模式
        let clean_sys = Self::sanitize_executable_path(system_default_exe_path);
        if !clean_sys.is_empty() {
            let fn_lower = base_file_name(&clean_sys).to_ascii_lowercase();
            if fn_lower != "explorer.exe" {
                let preset_id = Self::match_preset_id_by_exe_path(&clean_sys);
                let tmpl = if let Some(spec) = find_preset_spec(&preset_id) {
                    if want_reveal {
                        spec.select_file_args
                    } else {
                        spec.open_folder_args
                    }
                } else {
                    // 未知第三方管理器统一回退目录参数 `"{dir}"`（对齐 main:FileManagerLauncher.cpp:1075-1079）
                    "\"{dir}\""
                };
                plan.use_native_shell_select = false;
                plan.exe_path = clean_sys.clone();
                plan.args = Self::expand_command_template(tmpl, &clean_target, &dir_path, &file_name);
                plan.watch_process_name = resolve_watch_process_name_for_exe(&clean_sys, &preset_id);
                plan.expect_cabinet_folder = false;
                plan.resolved_id = if preset_id.is_empty() {
                    "system_third_party".to_string()
                } else {
                    preset_id
                };
                return plan;
            }
        }
        plan
    }

    /// 读取系统默认文件管理器可执行文件路径（仅 Windows 注册表查询）。
    pub fn detect_system_default_exe_path() -> String {
        #[cfg(windows)]
        {
            win32_fm::detect_system_default_exe_path_win32()
        }
        #[cfg(not(windows))]
        {
            String::new()
        }
    }

    /// 主动失效 60s 文件管理器探测缓存（配置更新或用户手动刷新时调用）。
    pub fn invalidate_detected_managers_cache() {
        if let Ok(mut g) = detected_managers_cache().lock() {
            g.updated_at = None;
        }
    }

    /// 探测本机已安装的主流文件管理器清单（60s 进程级缓存，默认不强刷）。
    pub fn detect_installed_managers() -> Vec<DetectedFileManager> {
        Self::detect_installed_managers_cached(false)
    }

    /// 探测本机已安装的主流文件管理器清单（带 60s 缓存与 `force_refresh` 控制）。
    pub fn detect_installed_managers_cached(force_refresh: bool) -> Vec<DetectedFileManager> {
        Self::detect_installed_managers_with_sys_default(force_refresh).1
    }

    fn detect_installed_managers_with_sys_default(
        force_refresh: bool,
    ) -> (String, Vec<DetectedFileManager>) {
        let now = Instant::now();
        if !force_refresh
            && let Ok(g) = detected_managers_cache().lock()
            && let Some(updated) = g.updated_at
            && now.duration_since(updated) < DETECTED_MANAGERS_CACHE_TTL
        {
            return (g.sys_default_exe.clone(), g.managers.clone());
        }

        let (sys_def, managers) = {
            #[cfg(windows)]
            {
                win32_fm::detect_installed_managers_with_sys_default_win32()
            }
            #[cfg(not(windows))]
            {
                (String::new(), Vec::new())
            }
        };

        if let Ok(mut g) = detected_managers_cache().lock() {
            g.updated_at = Some(Instant::now());
            g.sys_default_exe = sys_def.clone();
            g.managers = managers.clone();
        }
        (sys_def, managers)
    }

    /// 静默执行启动计划（提权环境下优先 Medium-IL 降权启动保 OLE 拖放，失败再降级静默拉起）。
    pub fn execute_plan_silently(plan: &FileManagerLaunchPlan, target_path: &str) -> bool {
        #[cfg(windows)]
        {
            win32_fm::execute_plan_silently_win32(plan, target_path)
        }
        #[cfg(not(windows))]
        {
            let _ = (plan, target_path);
            false
        }
    }

    /// 按配置打开目录。
    pub fn open_directory(cfg: &FileManagerConfig, dir_path: &str) -> bool {
        let (sys_def, detected) = Self::detect_installed_managers_with_sys_default(false);
        let plan = Self::resolve_launch_plan(
            dir_path,
            true,
            cfg,
            &sys_def,
            &detected,
            FileManagerAction::OpenDirectory,
        );
        Self::execute_plan_silently(&plan, dir_path)
    }

    /// 按配置在父目录高亮定位文件。
    pub fn reveal_item_in_folder(cfg: &FileManagerConfig, item_path: &str) -> bool {
        let (sys_def, detected) = Self::detect_installed_managers_with_sys_default(false);
        let plan = Self::resolve_launch_plan(
            item_path,
            false,
            cfg,
            &sys_def,
            &detected,
            FileManagerAction::RevealItem,
        );
        Self::execute_plan_silently(&plan, item_path)
    }

    /// 构建标准前端状态 JSON（使用 60s 缓存，向后兼容旧签名）。
    pub fn get_config_and_detected_json(cfg: &FileManagerConfig) -> Value {
        Self::get_config_and_detected_json_with_refresh(cfg, false)
    }

    /// 构建标准前端状态 JSON（支持 `force_refresh` 强制穿透 60s 缓存，对齐 `main:FileManagerLauncher::getConfigAndDetectedJson(bool)`）。
    pub fn get_config_and_detected_json_with_refresh(
        cfg: &FileManagerConfig,
        force_refresh: bool,
    ) -> Value {
        let (sys_def, detected) = Self::detect_installed_managers_with_sys_default(force_refresh);
        let sys_preset = Self::match_preset_id_by_exe_path(&sys_def);
        let effective = Self::evaluate_effective_manager(cfg, &sys_def, &detected, true);
        let detected_arr: Vec<Value> = detected
            .into_iter()
            .map(|item| {
                json!({
                    "id": item.id,
                    "name": item.name,
                    "exePath": item.exe_path,
                    "openFolderArgs": item.open_folder_args,
                    "selectFileArgs": item.select_file_args,
                    "installed": item.installed,
                    "isSystemDefault": item.is_system_default,
                })
            })
            .collect();

        json!({
            "success": true,
            "mode": cfg.mode,
            "presetId": cfg.preset_id,
            "customExePath": cfg.custom_exe_path,
            "customOpenFolderArgs": cfg.custom_open_folder_args,
            "customSelectFileArgs": cfg.custom_select_file_args,
            "systemDefaultExePath": sys_def,
            "systemDefaultPresetId": if !sys_preset.is_empty() {
                sys_preset
            } else if sys_def.is_empty() {
                "explorer".to_string()
            } else {
                "system_third_party".to_string()
            },
            "effective": {
                "configuredMode": effective.configured_mode,
                "resolvedId": effective.resolved_id,
                "displayName": effective.display_name,
                "exePath": effective.exe_path,
                "valid": effective.valid,
                "fallbackToExplorer": effective.fallback_to_explorer,
                "fallbackReason": effective.fallback_reason,
            },
            "detected": detected_arr,
        })
    }

    /// 测试当前配置的文件管理器（配置失效绝不静默假装成功）。
    pub fn test_configured_manager(cfg: &FileManagerConfig, test_dir: &str) -> FileManagerTestResult {
        let clean_dir = Self::normalize_target_path(test_dir);
        let sys_def = Self::detect_system_default_exe_path();
        let detected = Self::detect_installed_managers();
        let effective = Self::evaluate_effective_manager(cfg, &sys_def, &detected, true);

        if !effective.valid {
            let error_code = match effective.fallback_reason.as_str() {
                "custom_exe_empty" => "CUSTOM_EXE_EMPTY",
                "custom_exe_not_found" => "CUSTOM_EXE_NOT_FOUND",
                "preset_not_installed" => "PRESET_NOT_INSTALLED",
                _ => "LAUNCH_FAILED",
            };
            t3k_warn!(
                "FileManagerLauncher 测试打开拦截：配置无效 mode={}, reason={}",
                cfg.mode,
                effective.fallback_reason
            );
            return FileManagerTestResult {
                success: false,
                path: clean_dir,
                resolved_id: effective.resolved_id,
                display_name: effective.display_name,
                exe_path: effective.exe_path,
                args: String::new(),
                error_code: error_code.to_string(),
            };
        }

        let plan = Self::resolve_launch_plan(
            &clean_dir,
            true,
            cfg,
            &sys_def,
            &detected,
            FileManagerAction::OpenDirectory,
        );
        let ok = Self::execute_plan_silently(&plan, &clean_dir);
        FileManagerTestResult {
            success: ok,
            path: clean_dir,
            resolved_id: plan.resolved_id,
            display_name: effective.display_name,
            exe_path: if plan.use_native_shell_select {
                effective.exe_path
            } else {
                plan.exe_path
            },
            args: plan.args,
            error_code: if ok {
                String::new()
            } else {
                "LAUNCH_FAILED".to_string()
            },
        }
    }
}

fn expand_env_vars(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var_name = &after[..end];
            if !var_name.is_empty()
                && let Ok(val) = std::env::var(var_name)
            {
                out.push_str(&val);
            } else {
                out.push('%');
                out.push_str(var_name);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push('%');
            out.push_str(after);
            return out;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(windows)]
mod win32_fm {
    use std::collections::{HashMap, HashSet};
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_NO_MORE_ITEMS, ERROR_SUCCESS};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_EXPAND_SZ,
        REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::{PCWSTR, PWSTR};

    use super::win32_exec::{launch_third_party_silent, spawn_process_w};
    use super::{
        DetectedFileManager, FileManagerLaunchPlan, FileManagerLauncher, PRESETS, base_file_name,
        dir_exists_safe, expand_env_vars, file_exists_safe,
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SearchPathW(
            lppath: *const u16,
            lpfilename: *const u16,
            lpextension: *const u16,
            nbufferlength: u32,
            lpbuffer: *mut u16,
            lpfilepart: *mut *mut u16,
        ) -> u32;
    }

    fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn read_opened_reg_string(hkey: HKEY, value_name: Option<&str>) -> String {
        let name_w = value_name.map(to_wide_nul);
        let name_ptr = name_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut cb = 0u32;
        let status = unsafe {
            RegQueryValueExW(
                hkey,
                name_ptr,
                None,
                Some(&mut reg_type),
                None,
                Some(&mut cb),
            )
        };
        if status != ERROR_SUCCESS
            || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ)
            || !(2..=65_536).contains(&cb)
        {
            return String::new();
        }
        let mut buf = vec![0u16; (cb as usize).div_ceil(2)];
        let status2 = unsafe {
            RegQueryValueExW(
                hkey,
                name_ptr,
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr().cast::<u8>()),
                Some(&mut cb),
            )
        };
        if status2 != ERROR_SUCCESS {
            return String::new();
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let raw = String::from_utf16_lossy(&buf[..len]);
        if reg_type == REG_EXPAND_SZ {
            expand_env_vars(&raw)
        } else {
            raw
        }
    }

    fn read_reg_string(root: HKEY, sub_key: &str, value_name: Option<&str>) -> String {
        let sub_w = to_wide_nul(sub_key);
        let mut hkey = HKEY::default();
        let status = unsafe { RegOpenKeyExW(root, PCWSTR(sub_w.as_ptr()), Some(0), KEY_READ, &mut hkey) };
        if status != ERROR_SUCCESS || hkey.is_invalid() {
            return String::new();
        }
        let out = read_opened_reg_string(hkey, value_name);
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        out
    }

    fn strip_icon_index_suffix(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let candidate = if let Some((left, right)) = trimmed.rsplit_once(',') {
            let r = right.trim();
            let numeric = !r.is_empty()
                && r.strip_prefix('-')
                    .unwrap_or(r)
                    .chars()
                    .all(|c| c.is_ascii_digit());
            if numeric { left } else { trimmed }
        } else {
            trimmed
        };
        FileManagerLauncher::sanitize_executable_path(candidate)
    }

    pub(super) fn detect_system_default_exe_path_win32() -> String {
        let reg_candidates = [
            (
                HKEY_CURRENT_USER,
                r"Software\Classes\Folder\shell\open\command",
            ),
            (
                HKEY_CURRENT_USER,
                r"Software\Classes\Directory\shell\open\command",
            ),
            (HKEY_CLASSES_ROOT, r"Folder\shell\open\command"),
            (HKEY_CLASSES_ROOT, r"Directory\shell\open\command"),
        ];
        for (root, sub) in reg_candidates {
            let cmd = read_reg_string(root, sub, None);
            if cmd.is_empty() {
                continue;
            }
            let exe = FileManagerLauncher::extract_executable_from_command_string(&cmd);
            if !exe.is_empty() {
                return exe;
            }
        }
        String::new()
    }

    fn record_exe_if_valid(
        found: &mut HashMap<String, String>,
        wanted: &HashSet<String>,
        exe_path: &str,
    ) {
        let clean = FileManagerLauncher::sanitize_executable_path(exe_path);
        if clean.is_empty() {
            return;
        }
        let fn_lower = base_file_name(&clean).to_ascii_lowercase();
        if !wanted.contains(&fn_lower) || found.contains_key(&fn_lower) {
            return;
        }
        if file_exists_safe(&clean) {
            found.insert(fn_lower, clean);
        }
    }

    fn build_registry_exe_index() -> HashMap<String, String> {
        let mut wanted = HashSet::new();
        for spec in &PRESETS {
            if spec.id == "explorer" {
                continue;
            }
            for &name in spec.exe_names {
                wanted.insert(name.to_string());
            }
        }
        let mut found: HashMap<String, String> = HashMap::new();

        // 1. App Paths (HKCU / HKLM)
        for exe_name in &wanted {
            if found.contains_key(exe_name) {
                continue;
            }
            let sub = format!(
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{exe_name}"
            );
            for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
                let val = read_reg_string(root, &sub, None);
                if !val.is_empty() {
                    record_exe_if_valid(&mut found, &wanted, &val);
                    if found.contains_key(exe_name) {
                        break;
                    }
                }
            }
        }

        // 2. Uninstall 注册表（覆盖自定义盘符安装）
        let uninstall_roots = [
            (
                HKEY_CURRENT_USER,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
        ];

        for (root, path) in uninstall_roots {
            if found.len() >= wanted.len() {
                break;
            }
            let path_w = to_wide_nul(path);
            let mut h_uninst = HKEY::default();
            if unsafe { RegOpenKeyExW(root, PCWSTR(path_w.as_ptr()), Some(0), KEY_READ, &mut h_uninst) }
                != ERROR_SUCCESS
                || h_uninst.is_invalid()
            {
                continue;
            }
            let mut idx = 0u32;
            let mut name_buf = [0u16; 256];
            loop {
                let mut len = name_buf.len() as u32;
                let res = unsafe {
                    RegEnumKeyExW(
                        h_uninst,
                        idx,
                        Some(PWSTR(name_buf.as_mut_ptr())),
                        &mut len,
                        None,
                        None,
                        None,
                        None,
                    )
                };
                idx += 1;
                if res == ERROR_NO_MORE_ITEMS {
                    break;
                }
                if res != ERROR_SUCCESS {
                    continue;
                }
                let sub_name = String::from_utf16_lossy(&name_buf[..len as usize]);
                let sub_w = to_wide_nul(&sub_name);
                let mut h_sub = HKEY::default();
                if unsafe {
                    RegOpenKeyExW(h_uninst, PCWSTR(sub_w.as_ptr()), Some(0), KEY_READ, &mut h_sub)
                } != ERROR_SUCCESS
                    || h_sub.is_invalid()
                {
                    continue;
                }

                let icon = read_opened_reg_string(h_sub, Some("DisplayIcon"));
                if !icon.is_empty() {
                    let icon_exe = strip_icon_index_suffix(&icon);
                    record_exe_if_valid(&mut found, &wanted, &icon_exe);
                }

                let install_loc = read_opened_reg_string(h_sub, Some("InstallLocation"));
                let probe_dir = if !install_loc.is_empty() {
                    FileManagerLauncher::normalize_target_path(
                        &FileManagerLauncher::sanitize_executable_path(&install_loc),
                    )
                } else if !icon.is_empty() {
                    let icon_exe = strip_icon_index_suffix(&icon);
                    Path::new(&icon_exe)
                        .parent()
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default()
                } else {
                    String::new()
                };

                if !probe_dir.is_empty() && dir_exists_safe(&probe_dir) {
                    for exe_name in &wanted {
                        if found.contains_key(exe_name) {
                            continue;
                        }
                        let direct = format!(r"{probe_dir}\{exe_name}");
                        if file_exists_safe(&direct) {
                            found.insert(exe_name.clone(), direct);
                            continue;
                        }
                        let cur = format!(r"{probe_dir}\current\{exe_name}");
                        if file_exists_safe(&cur) {
                            found.insert(exe_name.clone(), cur);
                        }
                    }
                }

                unsafe {
                    let _ = RegCloseKey(h_sub);
                }
                if found.len() >= wanted.len() {
                    break;
                }
            }
            unsafe {
                let _ = RegCloseKey(h_uninst);
            }
        }

        // 3. 系统 PATH 环境变量 (SearchPathW)
        for exe_name in &wanted {
            if found.contains_key(exe_name) {
                continue;
            }
            let exe_w = to_wide_nul(exe_name);
            let mut out = vec![0u16; 520];
            let written = unsafe {
                SearchPathW(
                    std::ptr::null(),
                    exe_w.as_ptr(),
                    std::ptr::null(),
                    out.len() as u32,
                    out.as_mut_ptr(),
                    std::ptr::null_mut(),
                )
            };
            if written > 0 && (written as usize) < out.len() {
                let resolved = String::from_utf16_lossy(&out[..written as usize]);
                record_exe_if_valid(&mut found, &wanted, &resolved);
            }
        }

        found
    }

    fn push_candidate_if_base(candidates: &mut Vec<String>, base: &str, rel: &str) {
        if !base.is_empty() {
            candidates.push(format!(r"{base}\{rel}"));
        }
    }

    fn probe_preset_exe_on_disk(
        preset_id: &str,
        reg_index: &HashMap<String, String>,
    ) -> String {
        if let Some(spec) = super::find_preset_spec(preset_id) {
            for &exe_name in spec.exe_names {
                if let Some(p) = reg_index.get(exe_name)
                    && file_exists_safe(p)
                {
                    return p.clone();
                }
            }
        }

        let local_app = std::env::var("LOCALAPPDATA").unwrap_or_default();
        let prog_files = std::env::var("ProgramFiles").unwrap_or_default();
        let prog_files_86 = std::env::var("ProgramFiles(x86)").unwrap_or_default();
        let user_profile = std::env::var("USERPROFILE").unwrap_or_default();

        let mut candidates: Vec<String> = Vec::new();

        match preset_id {
            "explorer" => {
                if let Ok(win_dir) = std::env::var("WINDIR") {
                    candidates.push(format!(r"{win_dir}\explorer.exe"));
                }
                candidates.push(r"C:\Windows\explorer.exe".to_string());
            }
            "rustyfiles" => {
                push_candidate_if_base(&mut candidates, &local_app, r"rustyfiles\current\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"rustyfiles\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Programs\rustyfiles\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Programs\RustyFiles\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"rustyfiles\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"RustyFiles\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Microsoft\WinGet\Links\rustyfiles.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\rustyfiles\current\rustyfiles.exe");
            }
            "arke" => {
                push_candidate_if_base(&mut candidates, &local_app, r"Programs\Arke\Arke.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Arke\Arke.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"Arke\Arke.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\arke\current\Arke.exe");
            }
            "files" => {
                push_candidate_if_base(&mut candidates, &local_app, r"Microsoft\WindowsApps\files-dev.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Microsoft\WindowsApps\Files.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"Files\Files.exe");
            }
            "dopus" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"GPSoftware\Directory Opus\dopusrt.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"GPSoftware\Directory Opus\dopus.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"GPSoftware\Directory Opus\dopusrt.exe");
            }
            "totalcmd" => {
                candidates.push(r"C:\totalcmd\TOTALCMD64.EXE".to_string());
                candidates.push(r"C:\totalcmd\TOTALCMD.EXE".to_string());
                push_candidate_if_base(&mut candidates, &prog_files, r"totalcmd\TOTALCMD64.EXE");
                push_candidate_if_base(&mut candidates, &prog_files, r"Total Commander\TOTALCMD64.EXE");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"totalcmd\TOTALCMD.EXE");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\totalcommander\current\TOTALCMD64.EXE");
            }
            "onecommander" => {
                push_candidate_if_base(&mut candidates, &local_app, r"OneCommander\OneCommander.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"OneCommander\OneCommander.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Microsoft\WindowsApps\OneCommander.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\onecommander\current\OneCommander.exe");
            }
            "xyplorer" => {
                push_candidate_if_base(&mut candidates, &prog_files_86, r"XYplorer\XYplorer.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"XYplorer\XYplorer.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"XYplorer\XYplorer.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\xyplorer\current\XYplorer.exe");
            }
            "qdir" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"Q-Dir\Q-Dir_x64.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"Q-Dir\Q-Dir.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"Q-Dir\Q-Dir.exe");
            }
            "doublecmd" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"Double Commander\doublecmd.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"Double Commander\doublecmd.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\doublecmd\current\doublecmd.exe");
            }
            "freecommander" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"FreeCommander XE\FreeCommander.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"FreeCommander XE\FreeCommander.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"FreeCommander XE\FreeCommander.exe");
                push_candidate_if_base(&mut candidates, &user_profile, r"scoop\apps\freecommander\current\FreeCommander.exe");
            }
            "multicommander" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"MultiCommander (x64)\MultiCommander.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"MultiCommander\MultiCommander.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"MultiCommander\MultiCommander.exe");
            }
            "explorerpp" => {
                push_candidate_if_base(&mut candidates, &prog_files, r"Explorer++\Explorer++.exe");
                push_candidate_if_base(&mut candidates, &prog_files_86, r"Explorer++\Explorer++.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Explorer++\Explorer++.exe");
            }
            "filepilot" => {
                push_candidate_if_base(&mut candidates, &local_app, r"Voidstar\FilePilot\FPilot.exe");
                push_candidate_if_base(&mut candidates, &local_app, r"Programs\FilePilot\FPilot.exe");
                push_candidate_if_base(&mut candidates, &prog_files, r"File Pilot\FPilot.exe");
            }
            _ => {}
        }

        candidates
            .into_iter()
            .find(|c| file_exists_safe(c))
            .unwrap_or_default()
    }

    pub(super) fn detect_installed_managers_with_sys_default_win32()
    -> (String, Vec<DetectedFileManager>) {
        let sys_def = detect_system_default_exe_path_win32();
        let sys_preset = FileManagerLauncher::match_preset_id_by_exe_path(&sys_def);
        let reg_index = build_registry_exe_index();

        let mut out = Vec::with_capacity(PRESETS.len() + 1);
        for spec in &PRESETS {
            let mut is_sys_def = false;
            let found_exe = if !sys_def.is_empty()
                && sys_preset == spec.id
                && file_exists_safe(&sys_def)
            {
                is_sys_def = true;
                sys_def.clone()
            } else {
                let p = probe_preset_exe_on_disk(spec.id, &reg_index);
                if spec.id == "explorer" && sys_def.is_empty() {
                    is_sys_def = true;
                }
                p
            };

            out.push(DetectedFileManager {
                id: spec.id.to_string(),
                name: spec.display_name.to_string(),
                installed: !found_exe.is_empty(),
                exe_path: found_exe,
                open_folder_args: spec.open_folder_args.to_string(),
                select_file_args: spec.select_file_args.to_string(),
                is_system_default: is_sys_def,
            });
        }

        // 若系统默认是一个不在 14 项预设清单中的小众第三方管理器，如实追加 `system_third_party`
        if !sys_def.is_empty() && sys_preset.is_empty() && file_exists_safe(&sys_def) {
            let disp_name = Path::new(&sys_def)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("System File Manager")
                .to_string();
            out.push(DetectedFileManager {
                id: "system_third_party".to_string(),
                name: disp_name,
                exe_path: sys_def.clone(),
                open_folder_args: "\"{dir}\"".to_string(),
                select_file_args: "\"{dir}\"".to_string(),
                installed: true,
                is_system_default: true,
            });
        }

        (sys_def, out)
    }

    pub(super) fn execute_plan_silently_win32(
        plan: &FileManagerLaunchPlan,
        target_path: &str,
    ) -> bool {
        if plan.use_native_shell_select {
            let clean_target = FileManagerLauncher::normalize_target_path(target_path);
            if clean_target.is_empty() {
                return false;
            }
            let win_dir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
            let explorer_exe = format!(r"{win_dir}\explorer.exe");
            let cmd = if plan.reveal_in_parent {
                format!("\"{explorer_exe}\" /select,\"{clean_target}\"")
            } else {
                format!("\"{explorer_exe}\" \"{clean_target}\"")
            };
            return spawn_process_w(Some(&explorer_exe), &cmd);
        }

        let clean_exe = FileManagerLauncher::sanitize_executable_path(&plan.exe_path);
        if clean_exe.is_empty() {
            return false;
        }
        let is_bare_explorer = base_file_name(&clean_exe).eq_ignore_ascii_case("explorer.exe")
            && !clean_exe.contains('\\')
            && !clean_exe.contains('/');
        if !is_bare_explorer && !file_exists_safe(&clean_exe) {
            return false;
        }
        launch_third_party_silent(&clean_exe, &plan.args, is_bare_explorer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_registry_identifies_all_16_managers_and_excludes_transient_popups() {
        assert_eq!(FILE_MANAGER_DESCRIPTORS.len(), 16);
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("explorer.exe", "CabinetWClass"),
            CoreFileManagerKind::WindowsExplorer
        );
        // Explorer 桌面 Progman/WorkerW 不应误识别为文件管理器窗口
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("explorer.exe", "Progman"),
            CoreFileManagerKind::None
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("dopus.exe", "dopus.lister"),
            CoreFileManagerKind::DirectoryOpus
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("arke.exe", "ArkeWindow"),
            CoreFileManagerKind::Arke
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("arke.exe", "ArkeWindow.Popup"),
            CoreFileManagerKind::None
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("totalcmd64.exe", "TTOTAL_CMD"),
            CoreFileManagerKind::TotalCommander
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("xyplorer.exe", "ThunderRT6FormDC"),
            CoreFileManagerKind::Xyplorer
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("rustyfiles.exe", "#32770"),
            CoreFileManagerKind::None
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("rustyfiles.exe", "GPUIWindow"),
            CoreFileManagerKind::RustyFiles
        );
        assert_eq!(
            FileManagerAdapterRegistry::identify_file_manager("winrar.exe", "WinRarWindow"),
            CoreFileManagerKind::WinRar
        );
    }

    #[test]
    fn launcher_extracts_commands_expands_templates_and_resolves_plans() {
        assert_eq!(
            FileManagerLauncher::extract_executable_from_command_string(
                r#""C:\Program Files\Arke\Arke.exe" "%1""#
            ),
            r"C:\Program Files\Arke\Arke.exe"
        );
        assert_eq!(
            FileManagerLauncher::match_preset_id_by_exe_path(r"D:\Apps\TOTALCMD64.EXE"),
            "totalcmd"
        );
        assert_eq!(
            FileManagerLauncher::normalize_target_path(r#""E:\Work\Docs\""#),
            r"E:\Work\Docs"
        );
        assert_eq!(
            FileManagerLauncher::normalize_target_path(r"E:"),
            r"E:\"
        );

        let cfg_custom = FileManagerConfig {
            mode: "custom".to_string(),
            preset_id: "explorer".to_string(),
            custom_exe_path: String::new(),
            custom_open_folder_args: "\"{dir}\"".to_string(),
            custom_select_file_args: "\"{path}\"".to_string(),
        };
        let eff = FileManagerLauncher::evaluate_effective_manager(&cfg_custom, "", &[], false);
        assert!(!eff.valid);
        assert!(eff.fallback_to_explorer);
        assert_eq!(eff.fallback_reason, "custom_exe_empty");

        let detected = vec![DetectedFileManager {
            id: "totalcmd".to_string(),
            name: "Total Commander".to_string(),
            exe_path: r"C:\totalcmd\TOTALCMD64.EXE".to_string(),
            open_folder_args: "/O /T /L=\"{dir}\"".to_string(),
            select_file_args: "/O /T /L=\"{path}\"".to_string(),
            installed: true,
            is_system_default: false,
        }];
        let cfg_preset = FileManagerConfig {
            mode: "preset".to_string(),
            preset_id: "totalcmd".to_string(),
            ..FileManagerConfig::default()
        };
        let plan = FileManagerLauncher::resolve_launch_plan(
            r"D:\Repo\file.txt",
            false,
            &cfg_preset,
            "",
            &detected,
            FileManagerAction::RevealItem,
        );
        assert!(!plan.use_native_shell_select);
        assert!(plan.reveal_in_parent);
        assert_eq!(plan.resolved_id, "totalcmd");
        assert_eq!(plan.args, r#"/O /T /L="D:\Repo\file.txt""#);

        // auto 模式未知第三方管理器 RevealItem 时参数必须是 "{dir}"，绝非 Explorer 专属 /select
        let cfg_auto = FileManagerConfig::default();
        let unknown_plan = FileManagerLauncher::resolve_launch_plan(
            r"D:\Repo\file.txt",
            false,
            &cfg_auto,
            r"D:\CustomApps\MyNicheFM.exe",
            &[],
            FileManagerAction::RevealItem,
        );
        assert_eq!(unknown_plan.resolved_id, "system_third_party");
        assert_eq!(unknown_plan.args, r#""D:\Repo""#);
    }
}
