//! 对话框路径跳转协调器与标准/非标准对话框多态策略路由。
//!
//! 严格对照原 C++ `src/dialog/DialogNavigator.{h,cpp}` 与 `DialogNonStandardUiaHelper.h`：
//! - 导航前所有目录可用性校验强制走 `t3k_system::safe_path`（拒绝云占位/离线共享/不存在目录）；
//! - 区分标准对话框（现代 IFileDialog / 传统 Explorer / Classic OFN / BrowseForFolder / WinRAR）
//!   与非标准对话框（Qt5/Qt6 / WPS 定制 Qt / JetBrains SunAwtDialog），按策略分发杜绝硬编码与误提交；
//! - 内置单调取消纪元 `cancel_epoch` 实现异步单槽覆盖取消语义。

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use t3k_system::safe_path::ProbeStatus;

use crate::policy::{
    DialogArchitecture, DialogMode, NonStandardDialogKind, NonStandardEditRole,
    NonStandardEditSelection, SearchActionDecision, SearchActionKind,
    can_use_modern_filename_box_fallback, decide_inline_search_action,
};
use crate::tracker::{SafePathProber, SystemSafePathProber, parent_folder};

/// 兼容旧接口的对话框架构分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogType {
    #[default]
    Unknown,
    Modern,
    Legacy,
    FolderPicker,
}

/// 将 MECE 5 类架构映射为兼容 `DialogType`。
#[inline]
pub const fn architecture_to_dialog_type(arch: DialogArchitecture) -> DialogType {
    match arch {
        DialogArchitecture::ModernIFileDialog => DialogType::Modern,
        DialogArchitecture::LegacyExplorer
        | DialogArchitecture::ClassicOpenFileName
        | DialogArchitecture::CustomExtractPathDialog => DialogType::Legacy,
        DialogArchitecture::BrowseForFolder => DialogType::FolderPicker,
        DialogArchitecture::Unknown => DialogType::Unknown,
    }
}

/// 单次扫描采集的标准对话框控件快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogControlSnapshot {
    pub dialog_hwnd: usize,
    pub architecture: DialogArchitecture,
    pub mode: DialogMode,
    pub has_address_edit_41477: bool,
    pub has_breadcrumb_parent: bool,
    pub has_address_toolbar: bool,
    pub has_file_name_edit: bool,
    pub has_custom_path_edit: bool,
    pub has_shell_view: bool,
    pub ok_button_text: String,
    pub dialog_title: String,
    pub process_name: String,
    pub is_installer_or_wizard: bool,
    pub is_progress_or_transfer: bool,
    pub is_property_sheet: bool,
}

/// 异步有界 UIA 探测非标准对话框快照（节点硬预算 <= 96）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NonStandardDialogInspection {
    pub kind: NonStandardDialogKind,
    pub verified: bool,
    pub is_wps_office: bool,
    pub has_file_list_or_tree: bool,
    pub has_button: bool,
    pub has_address_bar_edit: bool,
    pub has_file_name_edit: bool,
    pub has_breadcrumb_address_container: bool,
    pub has_local_path_indicator: bool,
    pub looks_cloud_only: bool,
    pub visited_nodes: u32,
    pub best_edit: NonStandardEditSelection,
    pub detected_mode: DialogMode,
    pub current_folder: String,
}

/// 对话框多态导航执行策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationStrategy {
    /// 现代 IFileDialog 地址栏/面包屑直接切换（零触碰底部文件名）。
    ModernAddressBar,
    /// 现代 IFileDialog 底部 Edit 1152 带尾斜杠安全回退并恢复原文件名（仅 OpenFile/SaveFile）。
    ModernFileNameFallback,
    /// 传统 OFN / Legacy Explorer 底部文件名框切换。
    LegacyFileNameEdit,
    /// SHBrowseForFolder 目录树/路径框切换。
    BrowseForFolderTree,
    /// 自定义解压路径对话框（WinRAR 等）路径输入框切换。
    CustomExtractPathEdit,
    /// 非标准对话框（WPS / Qt / JetBrains）UIA 地址栏直写切换（含 WPS 折叠面包屑激活）。
    NonStandardUiaAddressBar,
    /// 非标准对话框 UIA 底部文件名框带尾斜杠切换 + 无损恢复原文件名。
    NonStandardUiaFileNameEdit,
    /// 不可安全导航（安装向导/进度窗/纯云端/纯 GPU 黑盒）。
    Unsupported,
}

/// 完整导航执行计划（纯值对象，供多态后端执行与单元测试断言）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NavigationPlan {
    pub strategy: NavigationStrategy,
    pub target_folder: String,
    pub fill_file_name: Option<String>,
    pub confirm_open: bool,
    pub activate_wps_breadcrumb_first: bool,
    pub restore_original_filename: bool,
    pub reason: String,
}

/// 依赖倒置对话框导航执行后端抽象（隔离真实 Win32/UIA 调用与离线测试）。
pub trait DialogNavigationBackend: Send + Sync {
    fn execute_plan(&self, dialog_hwnd: usize, plan: &NavigationPlan) -> Result<(), String>;
    fn inspect_standard_window(&self, dialog_hwnd: usize) -> Option<DialogControlSnapshot>;
}

/// 默认无副作用本地检查/协调后端（非 GUI 宿主或纯逻辑测试环境使用）。
#[derive(Debug, Default)]
pub struct LocalPolicyNavigationBackend;

impl DialogNavigationBackend for LocalPolicyNavigationBackend {
    fn execute_plan(&self, dialog_hwnd: usize, plan: &NavigationPlan) -> Result<(), String> {
        if dialog_hwnd == 0 {
            return Err("invalid dialog hwnd".to_string());
        }
        if plan.strategy == NavigationStrategy::Unsupported {
            return Err(format!("unsupported dialog navigation: {}", plan.reason));
        }
        Ok(())
    }

    fn inspect_standard_window(&self, dialog_hwnd: usize) -> Option<DialogControlSnapshot> {
        if dialog_hwnd == 0 {
            return None;
        }
        Some(DialogControlSnapshot {
            dialog_hwnd,
            ..DialogControlSnapshot::default()
        })
    }
}

/// 判断进程名是否属于常见软件安装程序/卸载程序。
pub fn is_installer_process(process_name: &str) -> bool {
    let base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f)
        .to_ascii_lowercase();
    if base.is_empty() {
        return false;
    }
    const INSTALLER_EXACT: &[&str] = &[
        "msiexec.exe",
        "setup.exe",
        "install.exe",
        "installer.exe",
        "unins000.exe",
        "uninstall.exe",
        "uninst.exe",
        "nsis.exe",
        "inno_setup.exe",
    ];
    if INSTALLER_EXACT.contains(&base.as_str()) {
        return true;
    }
    base.contains("setup") || base.contains("install") || base.contains("unins")
}

/// 从非标准对话框 UIA 文本中清洗提取本地盘符或 UNC 目录路径（对照 `extractLocalDirPathFromNonStandardText`）。
pub fn extract_local_dir_path_from_non_standard_text(raw: &str) -> Option<String> {
    if raw.is_empty() {
        return None;
    }
    let mut cleaned = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(
            ch,
            '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
        ) {
            continue;
        }
        if ch == '\r' || ch == '\n' {
            break;
        }
        cleaned.push(ch);
    }
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return None;
    }
    let bytes = cleaned.as_bytes();
    let mut start_pos = None;
    for i in 0..bytes.len().saturating_sub(2) {
        if bytes[i].is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && (bytes[i + 2] == b'\\' || bytes[i + 2] == b'/')
            && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric())
        {
            start_pos = Some(i);
            break;
        }
    }
    if start_pos.is_none()
        && let Some(unc) = cleaned.find(r"\\")
        && unc + 3 < bytes.len()
        && bytes[unc + 2] != b'\\'
    {
        start_pos = Some(unc);
    }
    let start = start_pos?;
    let mut cand = cleaned[start..].replace('/', "\\");
    while cand.len() > 3 && cand.ends_with('\\') {
        cand.pop();
    }
    Some(cand)
}

/// 为标准 Win32 文件对话框规划导航策略（纯函数，0 副作用）。
pub fn plan_standard_navigation(
    snap: &DialogControlSnapshot,
    target_folder: &str,
) -> NavigationPlan {
    if snap.is_installer_or_wizard || snap.is_progress_or_transfer || snap.is_property_sheet {
        return NavigationPlan {
            strategy: NavigationStrategy::Unsupported,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: "blocked installer, progress or property dialog".to_string(),
        };
    }

    match snap.architecture {
        DialogArchitecture::ModernIFileDialog => {
            if snap.has_address_edit_41477
                || snap.has_breadcrumb_parent
                || snap.has_address_toolbar
            {
                NavigationPlan {
                    strategy: NavigationStrategy::ModernAddressBar,
                    target_folder: target_folder.to_string(),
                    fill_file_name: None,
                    confirm_open: false,
                    activate_wps_breadcrumb_first: false,
                    restore_original_filename: false,
                    reason: "modern address band direct navigation".to_string(),
                }
            } else if snap.has_file_name_edit
                && can_use_modern_filename_box_fallback(
                    snap.architecture,
                    snap.mode,
                    snap.is_installer_or_wizard,
                )
            {
                NavigationPlan {
                    strategy: NavigationStrategy::ModernFileNameFallback,
                    target_folder: target_folder.to_string(),
                    fill_file_name: None,
                    confirm_open: false,
                    activate_wps_breadcrumb_first: false,
                    restore_original_filename: true,
                    reason: "modern filename edit fallback with restore".to_string(),
                }
            } else {
                NavigationPlan {
                    strategy: NavigationStrategy::Unsupported,
                    target_folder: target_folder.to_string(),
                    fill_file_name: None,
                    confirm_open: false,
                    activate_wps_breadcrumb_first: false,
                    restore_original_filename: false,
                    reason: "modern dialog lacks safe navigation target".to_string(),
                }
            }
        }
        DialogArchitecture::LegacyExplorer | DialogArchitecture::ClassicOpenFileName => {
            NavigationPlan {
                strategy: NavigationStrategy::LegacyFileNameEdit,
                target_folder: target_folder.to_string(),
                fill_file_name: None,
                confirm_open: false,
                activate_wps_breadcrumb_first: false,
                restore_original_filename: true,
                reason: "legacy open/save filename edit navigation".to_string(),
            }
        }
        DialogArchitecture::BrowseForFolder => NavigationPlan {
            strategy: NavigationStrategy::BrowseForFolderTree,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: "browse for folder tree navigation".to_string(),
        },
        DialogArchitecture::CustomExtractPathDialog => {
            if snap.has_custom_path_edit {
                NavigationPlan {
                    strategy: NavigationStrategy::CustomExtractPathEdit,
                    target_folder: target_folder.to_string(),
                    fill_file_name: None,
                    confirm_open: false,
                    activate_wps_breadcrumb_first: false,
                    restore_original_filename: false,
                    reason: "custom extract dialog path edit navigation".to_string(),
                }
            } else {
                NavigationPlan {
                    strategy: NavigationStrategy::Unsupported,
                    target_folder: target_folder.to_string(),
                    fill_file_name: None,
                    confirm_open: false,
                    activate_wps_breadcrumb_first: false,
                    restore_original_filename: false,
                    reason: "custom extract dialog lacks editable path control".to_string(),
                }
            }
        }
        DialogArchitecture::Unknown => NavigationPlan {
            strategy: NavigationStrategy::Unsupported,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: "unknown dialog architecture".to_string(),
        },
    }
}

/// 为非标准对话框（WPS / Qt5/6 / JetBrains）规划安全导航策略。
pub fn plan_non_standard_navigation(
    inspection: &NonStandardDialogInspection,
    target_folder: &str,
) -> NavigationPlan {
    if !inspection.verified
        || inspection.kind == NonStandardDialogKind::None
        || !inspection.has_button
        || !inspection.has_file_list_or_tree
    {
        return NavigationPlan {
            strategy: NavigationStrategy::Unsupported,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: "non-standard dialog failed UIA verification".to_string(),
        };
    }

    if inspection.best_edit.role == NonStandardEditRole::AddressBar
        && inspection.best_edit.index >= 0
    {
        return NavigationPlan {
            strategy: NavigationStrategy::NonStandardUiaAddressBar,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: false,
            reason: "non-standard UIA address bar direct navigation".to_string(),
        };
    }

    if inspection.kind == NonStandardDialogKind::QtFileDialog
        && inspection.is_wps_office
        && inspection.has_breadcrumb_address_container
    {
        return NavigationPlan {
            strategy: NavigationStrategy::NonStandardUiaAddressBar,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: true,
            restore_original_filename: false,
            reason: "WPS breadcrumb expand then UIA address bar navigation".to_string(),
        };
    }

    if inspection.kind == NonStandardDialogKind::QtFileDialog
        && inspection.best_edit.role == NonStandardEditRole::FileNameEdit
        && inspection.best_edit.index >= 0
    {
        return NavigationPlan {
            strategy: NavigationStrategy::NonStandardUiaFileNameEdit,
            target_folder: target_folder.to_string(),
            fill_file_name: None,
            confirm_open: false,
            activate_wps_breadcrumb_first: false,
            restore_original_filename: true,
            reason: "Qt filename edit fallback with original text restore".to_string(),
        };
    }

    NavigationPlan {
        strategy: NavigationStrategy::Unsupported,
        target_folder: target_folder.to_string(),
        fill_file_name: None,
        confirm_open: false,
        activate_wps_breadcrumb_first: false,
        restore_original_filename: false,
        reason: "no qualified address or filename edit in non-standard dialog".to_string(),
    }
}

/// 结合内嵌搜索安全决策，附加父目录降级与安全文件名回填。
pub fn apply_search_decision_to_plan(
    mut plan: NavigationPlan,
    item_path: &str,
    decision: SearchActionDecision,
) -> NavigationPlan {
    if decision.use_parent_directory
        && let Some(parent) = parent_folder(item_path)
    {
        plan.target_folder = parent;
    } else {
        plan.target_folder = item_path.to_string();
    }

    match decision.kind {
        SearchActionKind::NavigateFolderOnly => {
            plan.fill_file_name = None;
            plan.confirm_open = false;
        }
        SearchActionKind::NavigateAndFillFileName => {
            plan.fill_file_name = item_path
                .rsplit_once(['\\', '/'])
                .map(|(_, f)| f.to_string())
                .filter(|f| !f.is_empty());
            plan.confirm_open = false;
        }
        SearchActionKind::NavigateFillAndConfirmOpen => {
            plan.fill_file_name = item_path
                .rsplit_once(['\\', '/'])
                .map(|(_, f)| f.to_string())
                .filter(|f| !f.is_empty());
            plan.confirm_open = true;
        }
    }
    plan
}

/// 对话框路径跳转协调器。
pub struct DialogNavigator {
    prober: Arc<dyn SafePathProber>,
    backend: Arc<dyn DialogNavigationBackend>,
    cancel_epoch: AtomicU64,
}

impl Default for DialogNavigator {
    fn default() -> Self {
        Self::new()
    }
}

impl DialogNavigator {
    pub fn new() -> Self {
        Self::with_deps(
            Arc::new(SystemSafePathProber),
            Arc::new(LocalPolicyNavigationBackend),
        )
    }

    pub fn with_deps(
        prober: Arc<dyn SafePathProber>,
        backend: Arc<dyn DialogNavigationBackend>,
    ) -> Self {
        Self {
            prober,
            backend,
            cancel_epoch: AtomicU64::new(1),
        }
    }

    /// 递增取消纪元，作废在途的旧异步导航。
    pub fn cancel_pending_navigation(&self) -> u64 {
        self.cancel_epoch.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn current_cancel_epoch(&self) -> u64 {
        self.cancel_epoch.load(Ordering::Acquire)
    }

    /// 经 `SafePathProber` 校验目标目录是否安全可导航（阻断云占位、超时与熔断路径）。
    pub fn verify_navigable_directory(&self, folder_path: &str) -> Result<String, String> {
        let trimmed = folder_path.trim();
        if trimmed.is_empty() {
            return Err("target folder path is empty".to_string());
        }
        let res = self.prober.probe(trimmed, true);
        match res.status {
            ProbeStatus::Ok if res.is_directory && !res.is_cloud_placeholder => {
                Ok(res.resolved_path)
            }
            ProbeStatus::Ok => Err("target path is not a navigable directory".to_string()),
            ProbeStatus::CloudPlaceholderBlocked => {
                Err("target path blocked: cloud placeholder".to_string())
            }
            ProbeStatus::NetworkTimeout => Err("target path probe timed out".to_string()),
            ProbeStatus::CircuitOpen => Err("target network host is circuit-open".to_string()),
            ProbeStatus::NotFound => Err("target folder does not exist".to_string()),
            ProbeStatus::AccessDenied => Err("access denied to target folder".to_string()),
            ProbeStatus::Error => Err("failed to probe target folder".to_string()),
        }
    }

    /// 协调标准对话框跳转。
    pub fn navigate_standard(
        &self,
        snap: &DialogControlSnapshot,
        folder_path: &str,
    ) -> Result<NavigationPlan, String> {
        let verified_dir = self.verify_navigable_directory(folder_path)?;
        let plan = plan_standard_navigation(snap, &verified_dir);
        if plan.strategy == NavigationStrategy::Unsupported {
            return Err(plan.reason);
        }
        self.backend.execute_plan(snap.dialog_hwnd, &plan)?;
        Ok(plan)
    }

    /// 协调非标准对话框跳转。
    pub fn navigate_non_standard(
        &self,
        dialog_hwnd: usize,
        inspection: &NonStandardDialogInspection,
        folder_path: &str,
    ) -> Result<NavigationPlan, String> {
        let verified_dir = self.verify_navigable_directory(folder_path)?;
        let plan = plan_non_standard_navigation(inspection, &verified_dir);
        if plan.strategy == NavigationStrategy::Unsupported {
            return Err(plan.reason);
        }
        self.backend.execute_plan(dialog_hwnd, &plan)?;
        Ok(plan)
    }

    /// 按模式协调内嵌搜索结果安全跳转。
    pub fn navigate_search_result(
        &self,
        snap: &DialogControlSnapshot,
        item_path: &str,
        item_is_directory: bool,
        ctrl_pressed: bool,
        shift_pressed: bool,
    ) -> Result<NavigationPlan, String> {
        let decision =
            decide_inline_search_action(snap.mode, item_is_directory, ctrl_pressed, shift_pressed);
        let nav_dir = if decision.use_parent_directory {
            parent_folder(item_path)
                .ok_or_else(|| "cannot resolve parent directory for search result".to_string())?
        } else {
            item_path.to_string()
        };
        let verified_dir = self.verify_navigable_directory(&nav_dir)?;
        let base_plan = plan_standard_navigation(snap, &verified_dir);
        if base_plan.strategy == NavigationStrategy::Unsupported {
            return Err(base_plan.reason);
        }
        let full_plan = apply_search_decision_to_plan(base_plan, item_path, decision);
        self.backend.execute_plan(snap.dialog_hwnd, &full_plan)?;
        Ok(full_plan)
    }

    /// 探测指定窗口句柄的标准对话框快照。
    pub fn inspect_window(&self, dialog_hwnd: usize) -> Option<DialogControlSnapshot> {
        self.backend.inspect_standard_window(dialog_hwnd)
    }
}
