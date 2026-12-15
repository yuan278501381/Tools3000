// ─────────────────────────────────────────────────────────────────────────────
// core/filter.rs — 窗口资格过滤策略（纯规则判定，跳过系统外壳、隐身 UWP、
//                  零尺寸、工具浮窗、Tools3000 自身覆盖层与用户排除应用列表）
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{
    CONTROL_WINDOW_CLASS, FOCUS_BORDER_WINDOW_CLASS, LAYOUT_EDITOR_WINDOW_CLASS,
    PIN_BORDER_WINDOW_CLASS, QUICK_SWITCH_WINDOW_CLASS, SNAP_ZONES_WINDOW_CLASS,
    WORKSPACE_HUB_WINDOW_CLASS,
};
use crate::core::geometry::RectI;

/// 系统壳层与绝不参与窗口管理的保留类名（全量跳过）
const IGNORED_SYSTEM_CLASSES: &[&str] = &[
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "Progman",
    "WorkerW",
    "DV2ControlHost",
    "MsgrIMEWindowClass",
    "SysShadow",
    "Button",
    "Windows.UI.Core.CoreWindow",
    "EdgeUiInputTopWndClass",
    "EdgeUiInputWndClass",
    "MultitaskingViewFrame",
    "TaskListThumbnailWnd",
    "ForegroundStaging",
    "ApplicationManager_DesktopShellWindow",
    "NotifyIconOverflowWindow",
    "TopLevelWindowForOverflowXamlIsland",
    "Xaml_WindowedPopupClass",
    "tooltips_class32",
    // 文件对话框与资源管理器内嵌子视图/控件类名（纵深防御，绝不可当成顶层窗口操作）
    "SHELLDLL_DefView",
    "DirectUIHWND",
    "DUIViewWndClassName",
    "Chrome_RenderWidgetHostHWND",
    "SysListView32",
    "SysTreeView32",
    "ReBarWindow32",
    "ToolbarWindow32",
    "ComboBoxEx32",
    "Breadcrumb Parent",
    "Address Band Root",
    CONTROL_WINDOW_CLASS,
    QUICK_SWITCH_WINDOW_CLASS,
    SNAP_ZONES_WINDOW_CLASS,
    LAYOUT_EDITOR_WINDOW_CLASS,
    WORKSPACE_HUB_WINDOW_CLASS,
    PIN_BORDER_WINDOW_CLASS,
    FOCUS_BORDER_WINDOW_CLASS,
];

/// 纯数据窗口属性快照（使过滤规则完全可进行无 HWND 确定性单元测试）
#[derive(Debug, Clone)]
pub struct WindowCandidateMeta {
    pub is_child: bool,
    pub is_visible: bool,
    pub is_cloaked: bool,
    pub is_minimized: bool,
    pub is_hung: bool,
    pub is_disabled: bool,
    pub has_owner: bool,
    pub has_caption: bool,
    pub is_resizable: bool,
    pub is_popup: bool,
    pub is_tool_window: bool,
    pub is_app_window: bool,
    pub is_no_activate: bool,
    pub rect: RectI,
    pub title: String,
    pub class_name: String,
    pub process_name: String,
}

/// 判断窗口是否属于系统或 Tools3000 内部不可管理类名
pub fn is_ignored_class(class_name: &str) -> bool {
    if class_name.is_empty() {
        return true;
    }
    if class_name.starts_with("Tools3000_Overlay")
        || class_name.starts_with("Tools3000_WindowKit_")
    {
        return true;
    }
    IGNORED_SYSTEM_CLASSES
        .iter()
        .any(|c| c.eq_ignore_ascii_case(class_name))
}

/// 判断进程名是否在用户排除列表中（忽略大小写及可选 .exe 后缀）
pub fn is_excluded_process(process_name: &str, excluded_apps: &[String]) -> bool {
    if process_name.is_empty() || excluded_apps.is_empty() {
        return false;
    }
    let low = process_name.trim().to_ascii_lowercase();
    let stem = low.strip_suffix(".exe").unwrap_or(&low);
    excluded_apps.iter().any(|entry| {
        let e = entry.trim().to_ascii_lowercase();
        let e_stem = e.strip_suffix(".exe").unwrap_or(&e);
        !e_stem.is_empty() && (low == e || stem == e_stem)
    })
}

/// 综合判定一个顶层窗口是否符合 Alt+Tab 快速切换 / 分区停靠 / 工作区管理资格
pub fn is_eligible_user_window(
    meta: &WindowCandidateMeta,
    include_minimized: bool,
    excluded_apps: &[String],
) -> bool {
    // 第 1 铁律：任何 WS_CHILD 或非 GA_ROOT 子控件严禁视作可管理顶层窗口！
    // Win32 下子控件的 GetWindow(GW_OWNER) 恒为 NULL，且 SHELLDLL_DefView 自带标题 "ShellView"，
    // 若不拦截会导致 SetWindowPos 将屏幕坐标误施加为父窗口客户区偏移，破坏文件对话框与资源管理器布局。
    if meta.is_child || !meta.is_visible || meta.is_cloaked || meta.is_hung {
        return false;
    }
    if meta.is_minimized && !include_minimized {
        return false;
    }
    if is_ignored_class(&meta.class_name) {
        return false;
    }
    if is_excluded_process(&meta.process_name, excluded_apps) {
        return false;
    }
    // 跳过工具窗口与非 AppWindow 的无激活浮层
    if meta.is_tool_window && !meta.is_app_window {
        return false;
    }
    if meta.is_no_activate && !meta.is_app_window {
        return false;
    }
    // 有父窗口且未显式声明 WS_EX_APPWINDOW 的二级弹窗不列入顶层主窗口
    if meta.has_owner && !meta.is_app_window {
        return false;
    }
    // 无标题的幽灵宿主窗口直接忽略
    if meta.title.trim().is_empty() {
        return false;
    }
    // 非最小化窗口必须具备有效可视尺寸（最小化窗口在 Windows 下常位于 -32000 处）
    if !meta.is_minimized && (meta.rect.width() < 24 || meta.rect.height() < 24) {
        return false;
    }
    true
}

/// 判断进程是否属于 Tools3000 自身套件宿主（禁止自动居中/自动分区劫持自身搜索/设置/悬浮窗位置）
pub fn is_tools3000_own_process(process_name: &str) -> bool {
    let low = process_name.trim().to_ascii_lowercase();
    let stem = low.strip_suffix(".exe").unwrap_or(&low);
    matches!(
        stem,
        "tools3000" | "tools3000_gpuihost" | "tools3000_windowkit" | "tools3000_clipboardui"
    )
}

/// 严格判定 EVENT_OBJECT_SHOW 自动居中（centerNewWindows）的合法顶层主窗口资格：
/// 在常规用户窗口资格基础上，进一步屏蔽 Tools3000 自有宿主窗口、禁用窗口、标准系统对话框 (#32770) 与无边框纯 WS_POPUP 浮层。
pub fn is_eligible_for_auto_center(
    meta: &WindowCandidateMeta,
    excluded_apps: &[String],
) -> bool {
    if !is_eligible_user_window(meta, false, excluded_apps) {
        return false;
    }
    if is_tools3000_own_process(&meta.process_name) {
        return false;
    }
    if meta.is_disabled {
        return false;
    }
    if meta.class_name.eq_ignore_ascii_case("#32770") {
        return false;
    }
    if meta.is_popup && !meta.has_caption && !meta.is_resizable && !meta.is_app_window {
        return false;
    }
    true
}

/// 严格判定 EVENT_OBJECT_SHOW 自动停靠上次分区（rememberLastZone）的合法顶层窗口资格：
/// 除满足自动居中全部守卫外，强制要求窗口可自由缩放（WS_THICKFRAME），防止强行拉伸固定尺寸弹窗。
pub fn is_eligible_for_auto_snap(
    meta: &WindowCandidateMeta,
    excluded_apps: &[String],
) -> bool {
    is_eligible_for_auto_center(meta, excluded_apps) && meta.is_resizable
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_meta() -> WindowCandidateMeta {
        WindowCandidateMeta {
            is_child: false,
            is_visible: true,
            is_cloaked: false,
            is_minimized: false,
            is_hung: false,
            is_disabled: false,
            has_owner: false,
            has_caption: true,
            is_resizable: true,
            is_popup: false,
            is_tool_window: false,
            is_app_window: true,
            is_no_activate: false,
            rect: RectI::new(100, 100, 1100, 800),
            title: "Visual Studio Code".to_string(),
            class_name: "Chrome_WidgetWin_1".to_string(),
            process_name: "Code.exe".to_string(),
        }
    }

    #[test]
    fn filters_system_cloaked_tool_hung_and_excluded_windows() {
        let base = sample_meta();
        assert!(is_eligible_user_window(&base, true, &[]));

        let mut cloaked = base.clone();
        cloaked.is_cloaked = true;
        assert!(!is_eligible_user_window(&cloaked, true, &[]));

        let mut tool = base.clone();
        tool.is_tool_window = true;
        tool.is_app_window = false;
        assert!(!is_eligible_user_window(&tool, true, &[]));

        let mut shell = base.clone();
        shell.class_name = "Shell_TrayWnd".to_string();
        assert!(!is_eligible_user_window(&shell, true, &[]));

        let mut self_overlay = base.clone();
        self_overlay.class_name = QUICK_SWITCH_WINDOW_CLASS.to_string();
        assert!(!is_eligible_user_window(&self_overlay, true, &[]));

        let mut hung = base.clone();
        hung.is_hung = true;
        assert!(!is_eligible_user_window(&hung, true, &[]));

        let excluded = vec!["code.exe".to_string()];
        assert!(!is_eligible_user_window(&base, true, &excluded));

        let mut minimized = base.clone();
        minimized.is_minimized = true;
        minimized.rect = RectI::new(-32000, -32000, -31840, -31972);
        assert!(is_eligible_user_window(&minimized, true, &[]));
        assert!(!is_eligible_user_window(&minimized, false, &[]));
    }

    #[test]
    fn rejects_child_windows_and_shell_defview_even_with_title_and_null_owner() {
        let mut def_view = sample_meta();
        def_view.is_child = true;
        def_view.has_owner = false;
        def_view.is_app_window = false;
        def_view.title = "ShellView".to_string();
        def_view.class_name = "SHELLDLL_DefView".to_string();
        def_view.process_name = "Code.exe".to_string();
        def_view.rect = RectI::new(200, 120, 1543, 950);

        assert!(!is_eligible_user_window(&def_view, false, &[]));
        assert!(!is_eligible_for_auto_center(&def_view, &[]));
        assert!(!is_eligible_for_auto_snap(&def_view, &[]));

        // 纵深防御：即使 is_child 被异常伪造为 false，SHELLDLL_DefView / DirectUIHWND 类名黑名单仍必须拒绝
        let mut spoofed = def_view.clone();
        spoofed.is_child = false;
        assert!(!is_eligible_user_window(&spoofed, false, &[]));
        assert!(!is_eligible_for_auto_center(&spoofed, &[]));

        // 任意普通类名的 WS_CHILD 同样被第一位硬拦截
        let mut generic_child = sample_meta();
        generic_child.is_child = true;
        assert!(!is_eligible_user_window(&generic_child, true, &[]));
        assert!(!is_eligible_for_auto_center(&generic_child, &[]));
    }

    #[test]
    fn auto_center_and_auto_snap_reject_dialogs_disabled_and_borderless_popups() {
        let app = sample_meta();
        assert!(is_eligible_for_auto_center(&app, &[]));
        assert!(is_eligible_for_auto_snap(&app, &[]));

        // 无主 Win32 #32770 文件对话框/属性页严禁被自动居中或强行拉伸进分屏区
        let mut dialog = app.clone();
        dialog.class_name = "#32770".to_string();
        dialog.title = "打开文件夹".to_string();
        assert!(!is_eligible_for_auto_center(&dialog, &[]));
        assert!(!is_eligible_for_auto_snap(&dialog, &[]));

        // 禁用态窗口绝不自动操作
        let mut disabled = app.clone();
        disabled.is_disabled = true;
        assert!(!is_eligible_for_auto_center(&disabled, &[]));

        // 无标题栏不可缩放纯 WS_POPUP 临时浮窗（非 AppWindow）不自动居中
        let mut popup = app.clone();
        popup.is_popup = true;
        popup.has_caption = false;
        popup.is_resizable = false;
        popup.is_app_window = false;
        assert!(!is_eligible_for_auto_center(&popup, &[]));

        // 固定尺寸标准窗口允许居中但禁止 rememberLastZone 强行拉伸变形
        let mut fixed_size = app.clone();
        fixed_size.is_resizable = false;
        assert!(is_eligible_for_auto_center(&fixed_size, &[]));
        assert!(!is_eligible_for_auto_snap(&fixed_size, &[]));
    }
}
