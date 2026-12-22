// ─────────────────────────────────────────────────────────────────────────────
// ui_slint/mod.rs — Tools3000 WindowKit 原生 Slint UI 协调运行时
//
// 架构准则:
//   1. 惰性按需启动：独立 Slint UI 线程（winit with_any_thread(true) + FemtoVG GPU / Software 自动降级）
//      仅在用户首次呼出 QuickSwitch / LayoutHub / WorkspaceCapture / WorkspaceProgress 时启动，
//      平时 0 线程 / 0 GPU 表面 / 0 MB 额外开销；
//   2. 零阻塞双向通信：Win32 钩子主线程通过 slint::invoke_from_event_loop 亚毫秒级推送状态，
//      Slint UI 事件写入无锁队列并 PostMessageW(WM_WK_INTERNAL_SLINT_EVENT) 通知主线程；
//   3. 原生 Win32 深度融合：通过 raw-window-handle-06 取得真实 HWND，施加 Win11 硬件圆角/深浅色阴影、
//      WS_EX_TOOLWINDOW 隐匿任务栏、以及 QuickSwitch 右栏 60FPS DwmRegisterThumbnail 零拷贝实时预览！
// ─────────────────────────────────────────────────────────────────────────────

#![allow(clippy::too_many_arguments)]

mod generated {
    slint::include_modules!();
}

use crate::core::config::parse_hex_color;
use crate::core::constants::WM_WK_INTERNAL_SLINT_EVENT;
use crate::core::geometry::{clamp_finite_f32, RectI};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::core::topology::{apply_cross_os_popup_chrome, should_use_win11_hardware_corners};
use crate::core::ui_scale::{
    clamp_user_ui_scale, MAX_EFFECTIVE_UI_SCALE, MIN_USER_UI_SCALE,
};
use crate::{wk_info, wk_warn};
use generated::{
    LayoutCardItem, LayoutHubWindow, MonitorCardItem, QuickSwitchRowItem, QuickSwitchWindow,
    ThemeTokens, VirtualDesktopPill, WorkspaceCaptureWindow, WorkspaceHubRowItem,
    WorkspaceHubTabItem, WorkspaceHubWindow, WorkspaceProgressWindow, ZoneThumbRect,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use slint::winit_030::winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use slint::winit_030::winit::window::ResizeDirection;
use slint::winit_030::WinitWindowAccessor;
use slint::{Color, ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DwmQueryThumbnailSourceSize, DwmRegisterThumbnail, DwmUnregisterThumbnail,
    DwmUpdateThumbnailProperties, DWM_THUMBNAIL_PROPERTIES, DWM_TNP_OPACITY,
    DWM_TNP_RECTDESTINATION, DWM_TNP_SOURCECLIENTAREAONLY, DWM_TNP_VISIBLE,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateDIBSection, DeleteObject, GetMonitorInfoW, MonitorFromRect, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetCursor, GetCursorPos, GetWindowLongPtrW, GetWindowRect,
    IsIconic, IsWindow, IsZoomed, LoadCursorW, PostMessageW, SetCursor, SetForegroundWindow,
    SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, GWL_STYLE, HCURSOR, HICON, HTCLIENT,
    HWND_NOTOPMOST, HWND_TOPMOST, ICONINFO, IDC_SIZEALL, MA_NOACTIVATE, MNC_CLOSE,
    NCCALCSIZE_PARAMS, SC_CONTEXTHELP, SC_KEYMENU, SM_CXCURSOR, STYLESTRUCT, SWP_FRAMECHANGED,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, WM_DPICHANGED, WM_DWMCOMPOSITIONCHANGED,
    WM_HELP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEACTIVATE, WM_MOUSEMOVE,
    WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCPAINT, WM_SETCURSOR, WM_SIZE,
    WM_STYLECHANGING, WM_SYSCOMMAND, WS_BORDER, WS_CAPTION, WS_DLGFRAME, WS_EX_CLIENTEDGE,
    WS_EX_DLGMODALFRAME, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE,
    WS_SYSMENU,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 跨线程公开数据契约（Win32 引擎 -> Slint UI & Slint UI -> Win32 引擎）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct SlintThemeSpec {
    pub dark: bool,
    pub accent_hex: String,
    pub lang: WindowKitLanguage,
    pub ui_scale: f32,
}

impl SlintThemeSpec {
    fn to_slint_accent(&self) -> Color {
        let rgb = parse_hex_color(&self.accent_hex, [0.231, 0.510, 0.965]);
        Color::from_rgb_u8(
            (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8,
            (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8,
        )
    }
}

#[derive(Debug, Clone)]
pub struct QuickSwitchRowData {
    pub index: i32,
    pub title: String,
    pub app_name: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub number_label: String,
    pub is_minimized: bool,
    pub is_pinned: bool,
    pub is_tray: bool,
    pub state_badge: String,
}

#[derive(Debug, Clone)]
pub struct QuickSwitchViewState {
    /// 单调递增会话代次令牌，彻底消灭冷启动延迟显窗闭包与松手提交切窗之间的异步乱序抢焦竞态
    pub session_gen: u64,
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub items: Vec<QuickSwitchRowData>,
    /// 仅当列表内容真正发生变化（首次开窗/过滤词变化/关闭或增删项）时为 true；
    /// 普通 Tab/上下键切项或悬停选行必须为 false，严禁重建 VecModel 触发行 TouchArea 重建抢焦点！
    pub items_changed: bool,
    pub selected_index: i32,
    pub selected_title: String,
    pub selected_app_name: String,
    pub selected_icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub selected_is_pinned: bool,
    pub filter_text: String,
    pub search_visible: bool,
    pub search_locked: bool,
    pub show_numbers: bool,
    pub show_app_names: bool,
    pub compact_list: bool,
    pub same_app_mode: bool,
    pub scope_title: String,
    pub list_width_ratio: f32,
    pub show_live_preview: bool,
    pub preview_in_desktop_position: bool,
    pub preview_target_hwnd: isize,
    pub preview_target_minimized: bool,
    pub preview_target_norm_rect: Option<(f32, f32, f32, f32)>,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutThumbData {
    pub rx: f32,
    pub ry: f32,
    pub rw: f32,
    pub rh: f32,
    pub layer: i32,
}

#[derive(Debug, Clone)]
pub struct LayoutMonitorData {
    pub index: i32,
    pub badge_num: String,
    pub resolution: String,
    pub scale_text: String,
    pub friendly_name: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutDesktopData {
    pub id: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutCardData {
    pub id: String,
    pub name: String,
    pub is_builtin: bool,
    pub is_no_layout: bool,
    pub is_layered: bool,
    pub is_active: bool,
    pub hotkey_badge: String,
    pub thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct LayoutHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub reposition_window: bool,
    pub monitors: Vec<LayoutMonitorData>,
    pub desktops: Vec<LayoutDesktopData>,
    pub template_layouts: Vec<LayoutCardData>,
    pub custom_layouts: Vec<LayoutCardData>,
    pub modal_mode: i32, // 0=none, 1=edit-template, 2=edit-custom, 3=create-new
    pub modal_title: String,
    pub draft_layout_id: String,
    pub draft_name: String,
    pub draft_zone_count: i32,
    pub draft_show_spacing: bool,
    pub draft_spacing: i32,
    pub draft_highlight_distance: i32,
    pub draft_hotkey_index: i32,
    pub draft_default_horizontal: bool,
    pub draft_default_vertical: bool,
    pub draft_create_canvas: bool,
    pub draft_is_layered: bool,
    pub draft_thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceCaptureViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub detected_windows: usize,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceProgressViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub workspace_name: String,
    pub status_text: String,
    pub progress: f32,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubTabData {
    pub id: String,
    pub label: String,
    pub count: i32,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubRowData {
    pub index: i32,
    pub workspace_id: String,
    pub workspace_name: String,
    pub app_index: i32,
    pub title: String,
    pub subtitle: String,
    pub kind_badge: String,
    pub number_label: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub is_folder: bool,
    pub has_directory: bool,
    pub is_running: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub has_any_workspaces: bool,
    pub tabs: Vec<WorkspaceHubTabData>,
    pub items: Vec<WorkspaceHubRowData>,
    pub items_changed: bool,
    pub selected_index: i32,
    pub active_workspace_id: String,
    pub active_workspace_name: String,
    pub active_workspace_count: i32,
    pub filter_text: String,
    pub is_dialog_context: bool,
    pub dialog_banner_text: String,
    pub pinned: bool,
    pub maximized: bool,
    pub status_toast: String,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub enum SlintUiEvent {
    // QuickSwitch 事件
    QsSelectRow(i32),
    QsActivateRow(i32),
    QsCloseRow(i32),
    QsFilterChanged(String),
    QsClearFilter,
    QsSearchEngaged,
    QsAction(String),
    QsKeyCommand {
        key: String,
        shift: bool,
    },
    QsDismissed,
    QsBoundsChanged {
        rect: RectI,
        list_width_ratio: f32,
    },

    // LayoutHub 事件
    HubSelectMonitor(i32),
    HubSelectDesktop(String),
    HubSelectLayout(String),
    HubOpenTemplateEditor(String),
    HubCustomMenuAction {
        action: String,
        layout_id: String,
    },
    HubOpenCreateModal,
    HubDraftPreviewChanged {
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
    },
    HubModalSave {
        name: String,
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
        hotkey_index: i32,
        default_horizontal: bool,
        default_vertical: bool,
    },
    HubModalCancel,
    HubModalDuplicate,
    HubModalDelete,
    HubModalOpenFullscreenZones,
    HubCreateConfirm {
        name: String,
        is_canvas: bool,
    },
    HubClosed,

    // WorkspaceCapture 事件
    CaptureConfirm,
    CaptureCancel,

    // WorkspaceHub 事件
    WsHubSelectTab(String),
    WsHubSelectRow(i32),
    WsHubActivateRow {
        index: i32,
        mode: String,
    },
    WsHubLaunchWorkspace(String),
    WsHubFilterChanged(String),
    WsHubClearFilter,
    WsHubKeyCommand {
        key: String,
        alt: bool,
        ctrl: bool,
        shift: bool,
    },
    WsHubRequestCapture,
    WsHubRequestManage,
    WsHubTogglePin,
    WsHubBoundsChanged {
        rect: RectI,
        scale: f32,
        maximized: bool,
    },
    WsHubFocusLost,
    WsHubDismissed,
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 全局事件通道与按需惰性 Slint UI 线程宿主
// ─────────────────────────────────────────────────────────────────────────────

static CONTROL_HWND: AtomicIsize = AtomicIsize::new(0);
static SLINT_STARTED: AtomicBool = AtomicBool::new(false);
static SLINT_SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);
/// QuickSwitch 会话代次序列号与当前允许显示的活跃会话代次（0 表示已无活跃会话）
static QS_SESSION_SEQ: AtomicU64 = AtomicU64::new(0);
static QS_ACTIVE_SESSION_GEN: AtomicU64 = AtomicU64::new(0);
/// QuickSwitch 当前是否处于 Alt+Tab 零抢焦导航态（WS_EX_NOACTIVATE + WM_MOUSEACTIVATE=MA_NOACTIVATE）
static QS_NO_ACTIVATE_MODE: AtomicBool = AtomicBool::new(false);
static QS_NO_ACTIVATE_HWND: AtomicIsize = AtomicIsize::new(0);

/// 冷创建 Slint QuickSwitchWindow 时的原生 winit 窗口属性提示：
/// 在 Win32 CreateWindowExW / 首次 ShowWindow 阶段就原生生效（SW_SHOWNOACTIVATE + 跳过任务栏），
/// 彻底消灭冷创建或 25s purge 重建首次 show() 先抢焦、事后才补挂 WS_EX_NOACTIVATE 诱发
/// Windows 11 explorer.exe ForegroundStaging 壳层保护带劫持钩子的竞态空窗！
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QuickSwitchCreateWindowHints {
    pub active: bool,
    pub skip_taskbar: bool,
}

#[inline]
pub(crate) fn resolve_quick_switch_create_window_hints(
    no_activate: bool,
) -> QuickSwitchCreateWindowHints {
    QuickSwitchCreateWindowHints {
        active: !no_activate,
        skip_taskbar: true,
    }
}

struct WindowCreateHintsGuard {
    prev: Option<QuickSwitchCreateWindowHints>,
}

impl WindowCreateHintsGuard {
    fn enter(hints: QuickSwitchCreateWindowHints) -> Self {
        let prev = PENDING_WINDOW_CREATE_HINTS.with(|c| c.replace(Some(hints)));
        Self { prev }
    }
}

impl Drop for WindowCreateHintsGuard {
    fn drop(&mut self) {
        PENDING_WINDOW_CREATE_HINTS.with(|c| c.set(self.prev));
    }
}

/// 纯函数：判定 QuickSwitch 是否应以零抢焦覆盖层（WS_EX_NOACTIVATE）呈现：
/// - Alt+Tab 导航未锁定搜索态（search_locked == false）：零抢焦呈现，彻底杜绝抢夺前景焦点触发 Windows 11 ForegroundStaging；
/// - 快捷键呼出 / 点击搜索框 / 直接打字入搜（search_locked == true）：升格为正常可聚焦窗口以支持中文 IME 输入。
#[inline]
pub(crate) fn should_use_no_activate_for_quick_switch(search_locked: bool) -> bool {
    !search_locked
}

/// 开启一轮新的 QuickSwitch 会话并分配唯一单调递增代次令牌
pub fn begin_quick_switch_session() -> u64 {
    let gen = QS_SESSION_SEQ.fetch_add(1, Ordering::AcqRel).wrapping_add(1).max(1);
    QS_ACTIVE_SESSION_GEN.store(gen, Ordering::Release);
    gen
}

/// 作废指定代次的 QuickSwitch 会话（若当前活跃代次等于 expected_gen 则归零，不影响更新一轮会话）
pub fn invalidate_quick_switch_session(expected_gen: u64) {
    if expected_gen != 0 {
        let _ = QS_ACTIVE_SESSION_GEN.compare_exchange(
            expected_gen,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

/// 纯函数：判断异步 UI 回调携带的会话代次是否仍与当前活跃会话匹配
#[inline]
pub(crate) fn is_quick_switch_session_active(active_gen: u64, task_gen: u64) -> bool {
    task_gen != 0 && active_gen == task_gen
}

/// 纯函数：判断 hide_quick_switch_and_activate 是否应隐藏当前窗口（若已有更新一轮会话开启则绝不误隐藏新面板）
#[inline]
pub(crate) fn should_hide_quick_switch_for_gen(active_gen: u64, closing_gen: u64) -> bool {
    active_gen == 0 || active_gen == closing_gen
}

fn event_queue() -> &'static Mutex<VecDeque<SlintUiEvent>> {
    static Q: OnceLock<Mutex<VecDeque<SlintUiEvent>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn runtime_thread() -> &'static Mutex<Option<JoinHandle<()>>> {
    static H: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

pub fn set_control_hwnd(hwnd: HWND) {
    CONTROL_HWND.store(hwnd.0 as isize, Ordering::Release);
}

fn push_ui_event(evt: SlintUiEvent) {
    if let Ok(mut q) = event_queue().lock() {
        q.push_back(evt);
    }
    let raw = CONTROL_HWND.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(raw as *mut c_void),
                WM_WK_INTERNAL_SLINT_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub fn drain_slint_events() -> Vec<SlintUiEvent> {
    if let Ok(mut q) = event_queue().lock() {
        q.drain(..).collect()
    } else {
        Vec::new()
    }
}

/// 惰性拉起专用 Slint UI 线程（仅在用户首次实际打开窗口时启动，冷态零开销）
fn ensure_slint_thread() -> bool {
    if SLINT_SHUTTING_DOWN.load(Ordering::Acquire) {
        return false;
    }
    if SLINT_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let mut guard = match runtime_thread().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if SLINT_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let (tx, rx) = mpsc::sync_channel::<bool>(1);
    let handle = match thread::Builder::new()
        .name("Tools3000-SlintUI".to_string())
        .spawn(move || {
            use slint::winit_030::winit::platform::windows::EventLoopBuilderExtWindows;
            let mut el_builder =
                slint::winit_030::winit::event_loop::EventLoop::<slint::winit_030::SlintEvent>::with_user_event();
            el_builder.with_any_thread(true);
            let selector = slint::BackendSelector::new()
                .backend_name("winit".to_string())
                .renderer_name("software".to_string())
                .with_winit_event_loop_builder(el_builder)
                .with_winit_window_attributes_hook(|mut attrs| {
                    use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
                    // 全部 5 个 Slint 窗均为 100% 不透明圆角浮窗：禁用 Slint 默认 with_transparent(true)
                    // 杜绝 Win10/Server 2019 下 DwmEnableBlurBehindWindow 与 SetWindowRgn 冲突；
                    // 非 Win11 系统（Win10 / Server 2019 / Server 2022 / RDP）禁用 undecorated_shadow，
                    // 防止 winit WM_NCCALCSIZE 首帧 top+=1 在无边框浮窗顶部刷出 1px 蓝色标题栏条。
                    attrs = attrs
                        .with_transparent(false)
                        .with_undecorated_shadow(should_use_win11_hardware_corners());
                    if let Some(hints) = PENDING_WINDOW_CREATE_HINTS.with(|c| c.get()) {
                        attrs = attrs
                            .with_active(hints.active)
                            .with_skip_taskbar(hints.skip_taskbar);
                    }
                    attrs
                });
            if let Err(e) = selector.select() {
                wk_warn!("slint", "ui_slint", "BackendSelector::select failed: {}", e);
                let _ = tx.send(false);
                return;
            }
            wk_info!("slint", "ui_slint", "Slint winit backend selected on dedicated UI thread");
            // 先排入一个启动完成信号，确保事件循环真正进入运行态后再唤醒主线程
            let tx_ready = tx.clone();
            let _ = slint::invoke_from_event_loop(move || {
                wk_info!("slint", "ui_slint", "Slint event loop is actively running");
                let _ = tx_ready.send(true);
            });
            if let Err(e) = slint::run_event_loop_until_quit() {
                wk_warn!("slint", "ui_slint", "run_event_loop_until_quit returned err: {}", e);
                let _ = tx.send(false);
            }
            // 线程退出前确保释放所有线程本地 Slint 窗口与 DWM 缩略图句柄
            cleanup_all_thread_local_windows();
        }) {
        Ok(h) => h,
        Err(_) => return false,
    };

    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(true) => {
            *guard = Some(handle);
            SLINT_STARTED.store(true, Ordering::Release);
            true
        }
        _ => {
            let _ = handle.join();
            false
        }
    }
}

/// 进程优雅退出时干净结束 Slint 事件循环并回收 UI 线程
pub fn shutdown_slint_runtime() {
    SLINT_SHUTTING_DOWN.store(true, Ordering::Release);
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        cleanup_all_thread_local_windows();
        let _ = slint::quit_event_loop();
    });
    if let Ok(mut guard) = runtime_thread().lock() {
        if let Some(h) = guard.take() {
            let _ = h.join();
        }
    }
    SLINT_STARTED.store(false, Ordering::Release);
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 线程本地 Slint 窗口池 + 原生 Win32 HWND 与 DWM 缩略图封装
//    关键并发铁律：窗口池 (SLINT_WIN_POOL) 与缩略图状态 (QS_THUMB_STATE) 物理分离，
//    且仅在短临界区克隆 ComponentHandle (底层廉价 Rc)，绝不在持有 RefCell 借用期间
//    调用任何 Slint setter / show / invoke，彻底杜绝同步回调重入 RefCell BorrowError！
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Default)]
struct SlintWinPool {
    quick_switch: Option<QuickSwitchWindow>,
    layout_hub: Option<LayoutHubWindow>,
    workspace_capture: Option<WorkspaceCaptureWindow>,
    workspace_progress: Option<WorkspaceProgressWindow>,
    workspace_hub: Option<WorkspaceHubWindow>,
    qs_visible: bool,
    hub_visible: bool,
    cap_visible: bool,
    prog_visible: bool,
    ws_hub_visible: bool,
}

struct QsThumbState {
    thumb_handle: isize,
    thumb_target: isize,
    preview_slot_logical: (f32, f32, f32, f32),
    show_live_preview: bool,
    preview_in_desktop_pos: bool,
    preview_target_minimized: bool,
    preview_norm_rect: Option<(f32, f32, f32, f32)>,
    list_ratio: f32,
}

impl Default for QsThumbState {
    fn default() -> Self {
        Self {
            thumb_handle: 0,
            thumb_target: 0,
            preview_slot_logical: (320.0, 0.0, 640.0, 560.0),
            show_live_preview: true,
            preview_in_desktop_pos: false,
            preview_target_minimized: false,
            preview_norm_rect: None,
            list_ratio: 0.30,
        }
    }
}

impl QsThumbState {
    fn unregister_thumb(&mut self) {
        if self.thumb_handle != 0 {
            unsafe {
                let _ = DwmUnregisterThumbnail(self.thumb_handle);
            }
            self.thumb_handle = 0;
            self.thumb_target = 0;
        }
    }

    fn update_thumbnail(&mut self, qs_win: &QuickSwitchWindow) -> bool {
        let target_raw = self.thumb_target;
        if !self.show_live_preview
            || self.preview_target_minimized
            || target_raw == 0
            || !unsafe { IsWindow(HWND(target_raw as *mut c_void)).as_bool() }
        {
            self.unregister_thumb();
            return false;
        }

        let Some(host_hwnd) = extract_win32_hwnd(qs_win.window()) else {
            return false;
        };

        if self.thumb_handle == 0 {
            let reg = unsafe { DwmRegisterThumbnail(host_hwnd, HWND(target_raw as *mut c_void)) };
            match reg {
                Ok(h) if h != 0 => {
                    self.thumb_handle = h;
                }
                _ => {
                    return false;
                }
            }
        }

        let scale = qs_win.window().scale_factor().max(1.0);
        let (sx, sy, sw, sh) = self.preview_slot_logical;
        let pad_x = 26.0 * scale;
        let pad_top = 24.0 * scale;
        let pad_bottom = 52.0 * scale;
        let slot_left = sx * scale + pad_x;
        let slot_top = sy * scale + pad_top;
        let slot_w = (sw * scale - pad_x * 2.0).max(40.0);
        let slot_h = (sh * scale - pad_top - pad_bottom).max(40.0);

        let dest_rect = if self.preview_in_desktop_pos {
            if let Some((nx, ny, nw, nh)) = self.preview_norm_rect {
                let safe_nx = clamp_finite_f32(nx, 0.0, 0.92);
                let safe_ny = clamp_finite_f32(ny, 0.0, 0.92);
                let safe_nw = clamp_finite_f32(nw, 0.08, (1.0 - safe_nx).max(0.08));
                let safe_nh = clamp_finite_f32(nh, 0.08, (1.0 - safe_ny).max(0.08));
                let l = (slot_left + safe_nx * slot_w).round() as i32;
                let t = (slot_top + safe_ny * slot_h).round() as i32;
                let r = (l as f32 + (safe_nw * slot_w)).round() as i32;
                let b = (t as f32 + (safe_nh * slot_h)).round() as i32;
                RECT {
                    left: l,
                    top: t,
                    right: r.max(l + 32),
                    bottom: b.max(t + 24),
                }
            } else {
                fit_thumbnail_centered(self.thumb_handle, slot_left, slot_top, slot_w, slot_h)
            }
        } else {
            fit_thumbnail_centered(self.thumb_handle, slot_left, slot_top, slot_w, slot_h)
        };

        let props = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION
                | DWM_TNP_VISIBLE
                | DWM_TNP_OPACITY
                | DWM_TNP_SOURCECLIENTAREAONLY,
            rcDestination: dest_rect,
            opacity: 255,
            fVisible: true.into(),
            fSourceClientAreaOnly: false.into(),
            ..Default::default()
        };

        unsafe { DwmUpdateThumbnailProperties(self.thumb_handle, &props).is_ok() }
    }
}

/// QuickSwitch 冷开窗（首次创建 / 25s purge 后重建）延迟 Win32 HWND 初始化槽：
/// Slint 1.19 + winit 0.30 在首次 show() 时延后至 about_to_wait 才真正创建 Win32 HWND，
/// 必须在 HWND 物化的第一时刻补齐 WS_EX_TOOLWINDOW / HWND_TOPMOST / SC_KEYMENU 子类 / 聚焦 / DWM 缩略图。
#[derive(Default)]
struct QsPendingHwndInit {
    needs_init: bool,
    session_gen: u64,
    rect: RectI,
    dark: bool,
    no_activate: bool,
}

/// 通用 Slint 顶层窗延迟 HWND 初始化槽（覆盖 LayoutHub / WorkspaceCapture / WorkspaceProgress）：
/// 彻底解决 Slint 1.19 + winit 0.30 在冷启动或 25s purge 后首次 show() 延后至 about_to_wait 才创建 HWND，
/// 导致传统同步 apply_slint_win32_chrome 被跳过、窗口携带 WS_CAPTION 裸奔并在 Win10/Server 2019 刷出蓝色标题栏条的问题。
#[derive(Default, Clone, Copy)]
struct SimpleWindowPendingInit {
    needs_init: bool,
    rect: RectI,
    min_w: u32,
    min_h: u32,
    dark: bool,
    tool_window: bool,
    no_activate: bool,
    topmost: bool,
    focus_foreground: bool,
    radius_dip: i32,
}

#[derive(Default)]
struct SlintHostSubclassState {
    /// 每个已子类化 Slint HWND 对应的 (dark, radius_dip) 外观配置，供 WM_SIZE / WM_DPICHANGED / WM_DWMCOMPOSITIONCHANGED 实时同步
    subclassed_hwnds: HashMap<isize, (bool, i32)>,
    /// 按物理像素边长缓存 (grab_open_hand, grabbing_closed_hand) 高清矢量 HCURSOR
    grab_cursors_by_size: HashMap<u32, (isize, isize)>,
    cached_sizeall_cursor: isize,
}

impl SlintHostSubclassState {
    fn destroy_cached_cursors(&mut self) {
        for (_, (grab_raw, grabbing_raw)) in self.grab_cursors_by_size.drain() {
            unsafe {
                if grab_raw != 0 {
                    let _ = DestroyIcon(HICON(grab_raw as *mut c_void));
                }
                if grabbing_raw != 0 {
                    let _ = DestroyIcon(HICON(grabbing_raw as *mut c_void));
                }
            }
        }
    }
}

thread_local! {
    static SLINT_WIN_POOL: RefCell<SlintWinPool> = RefCell::new(SlintWinPool::default());
    static QS_THUMB_STATE: RefCell<QsThumbState> = RefCell::new(QsThumbState::default());
    static QS_PENDING_INIT: RefCell<QsPendingHwndInit> = RefCell::new(QsPendingHwndInit::default());
    static LAYOUT_HUB_PENDING_INIT: RefCell<SimpleWindowPendingInit> = RefCell::new(SimpleWindowPendingInit::default());
    static WS_CAP_PENDING_INIT: RefCell<SimpleWindowPendingInit> = RefCell::new(SimpleWindowPendingInit::default());
    static WS_PROG_PENDING_INIT: RefCell<SimpleWindowPendingInit> = RefCell::new(SimpleWindowPendingInit::default());
    static SLINT_HOST_SUBCLASS: RefCell<SlintHostSubclassState> = RefCell::new(SlintHostSubclassState::default());
    static PENDING_WINDOW_CREATE_HINTS: std::cell::Cell<Option<QuickSwitchCreateWindowHints>> =
        const { std::cell::Cell::new(None) };
}

const SLINT_HOST_SUBCLASS_ID: usize = 0x5433_5153;

#[inline]
fn sd_capsule(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = clamp_finite_f32((pax * bax + pay * bay) / denom, 0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt() - r
}

#[inline]
fn sd_round_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r).max(0.0);
    let qy = (py - cy).abs() - (hy - r).max(0.0);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// 在规范化 24x24 坐标系下评估「张开抓手 (grab)」或「握紧抓手 (grabbing)」的有符号距离场 (SDF)
fn eval_hand_cursor_sdf(x: f32, y: f32, grabbing: bool) -> (f32, f32) {
    if !grabbing {
        // 张开五指抓手（对齐 Chromium/macOS 经典 open-hand grab 光标比例）
        let palm = sd_round_box(x, y, 12.1, 14.8, 4.35, 3.85, 2.35);
        let wrist = sd_round_box(x, y, 12.2, 18.2, 3.15, 1.9, 1.45);
        let thumb = sd_capsule(x, y, 8.3, 15.8, 4.9, 12.1, 1.18);
        let idx_f = sd_capsule(x, y, 8.5, 11.4, 8.15, 5.25, 1.12);
        let mid_f = sd_capsule(x, y, 10.9, 10.9, 10.85, 4.05, 1.14);
        let rng_f = sd_capsule(x, y, 13.3, 11.1, 13.55, 4.75, 1.12);
        let pnk_f = sd_capsule(x, y, 15.5, 12.3, 16.05, 7.15, 1.02);
        let body = palm
            .min(wrist)
            .min(thumb)
            .min(idx_f)
            .min(mid_f)
            .min(rng_f)
            .min(pnk_f);

        // 指缝细刻线（仅落在白色掌体内部，增强五指辨识度）
        let c1 = sd_capsule(x, y, 9.65, 8.5, 9.7, 12.3, 0.36);
        let c2 = sd_capsule(x, y, 12.1, 8.0, 12.1, 12.2, 0.36);
        let c3 = sd_capsule(x, y, 14.45, 9.0, 14.4, 12.6, 0.36);
        let crease = c1.min(c2).min(c3);
        (body, crease)
    } else {
        // 握紧抓手（对齐 Chromium/macOS 经典 closed-hand grabbing 握拳光标比例）
        let fist = sd_round_box(x, y, 12.2, 14.1, 4.45, 3.65, 2.5);
        let wrist = sd_round_box(x, y, 12.3, 17.5, 3.2, 1.75, 1.35);
        let thumb = sd_capsule(x, y, 8.2, 14.8, 6.1, 11.7, 1.28);
        let k1 = sd_capsule(x, y, 8.6, 11.3, 8.6, 8.75, 1.24);
        let k2 = sd_capsule(x, y, 10.95, 11.0, 10.95, 8.35, 1.26);
        let k3 = sd_capsule(x, y, 13.3, 11.2, 13.3, 8.75, 1.24);
        let k4 = sd_capsule(x, y, 15.45, 11.9, 15.55, 9.7, 1.14);
        let body = fist
            .min(wrist)
            .min(thumb)
            .min(k1)
            .min(k2)
            .min(k3)
            .min(k4);

        let c1 = sd_capsule(x, y, 9.75, 8.9, 9.75, 12.4, 0.38);
        let c2 = sd_capsule(x, y, 12.1, 8.6, 12.1, 12.3, 0.38);
        let c3 = sd_capsule(x, y, 14.4, 9.2, 14.4, 12.5, 0.38);
        let crease = c1.min(c2).min(c3);
        (body, crease)
    }
}

/// 2x2 超采样生成 32-bit BGRA 抗锯齿抓手光标像素缓冲（白底深色锐利描边 + 轻柔投影）
fn rasterize_hand_cursor_bgra(size_px: u32, grabbing: bool) -> Vec<u8> {
    let dim = size_px.clamp(24, 96);
    let mut bgra = vec![0u8; (dim as usize) * (dim as usize) * 4];
    let scale = 24.0 / (dim as f32);
    let outline_w = 1.08_f32;
    let aa_w = (scale * 0.85).max(0.35);

    let smoothstep = |e0: f32, e1: f32, v: f32| -> f32 {
        let t = clamp_finite_f32((v - e0) / (e1 - e0), 0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };

    for py in 0..dim {
        for px in 0..dim {
            let mut acc_r = 0.0_f32;
            let mut acc_g = 0.0_f32;
            let mut acc_b = 0.0_f32;
            let mut acc_a = 0.0_f32;

            for sy in 0..2 {
                for sx in 0..2 {
                    let fx = (px as f32 + 0.25 + 0.5 * sx as f32) * scale;
                    let fy = (py as f32 + 0.25 + 0.5 * sy as f32) * scale;

                    let (d_body, d_crease) = eval_hand_cursor_sdf(fx, fy, grabbing);
                    let (d_shadow, _) = eval_hand_cursor_sdf(fx - 0.35, fy - 0.85, grabbing);

                    // 1. 轻柔投影层（让浅色/白色背景同样清晰可见）
                    let shadow_a = (1.0 - smoothstep(0.6, outline_w + 1.35, d_shadow)) * 0.24;
                    let mut out_r = 0.0_f32;
                    let mut out_g = 0.0_f32;
                    let mut out_b = 0.0_f32;
                    let mut out_a = shadow_a;

                    // 2. 深炭黑外描边层（#14161A）
                    let stroke_cov = 1.0 - smoothstep(outline_w - aa_w, outline_w + aa_w, d_body);
                    if stroke_cov > 0.0 {
                        let sr = 20.0_f32 / 255.0;
                        let sg = 22.0_f32 / 255.0;
                        let sb = 26.0_f32 / 255.0;
                        let inv = 1.0 - stroke_cov;
                        out_r = sr * stroke_cov + out_r * inv;
                        out_g = sg * stroke_cov + out_g * inv;
                        out_b = sb * stroke_cov + out_b * inv;
                        out_a = stroke_cov + out_a * inv;
                    }

                    // 3. 纯白手掌主体 + 内部指缝细线
                    let fill_cov = 1.0 - smoothstep(-aa_w, aa_w, d_body);
                    if fill_cov > 0.0 {
                        let crease_cov = (1.0 - smoothstep(-aa_w * 0.7, aa_w * 0.7, d_crease)) * 0.78;
                        let fr = 1.0 * (1.0 - crease_cov) + (28.0 / 255.0) * crease_cov;
                        let fg = 1.0 * (1.0 - crease_cov) + (32.0 / 255.0) * crease_cov;
                        let fb = 1.0 * (1.0 - crease_cov) + (38.0 / 255.0) * crease_cov;
                        let inv = 1.0 - fill_cov;
                        out_r = fr * fill_cov + out_r * inv;
                        out_g = fg * fill_cov + out_g * inv;
                        out_b = fb * fill_cov + out_b * inv;
                        out_a = fill_cov + out_a * inv;
                    }

                    acc_r += out_r;
                    acc_g += out_g;
                    acc_b += out_b;
                    acc_a += out_a;
                }
            }

            let a = (acc_a * 0.25).clamp(0.0, 1.0);
            let idx = ((py * dim + px) as usize) * 4;
            if a > 0.002 {
                // 反解直通非预乘 BGRA，匹配 Win32 CreateIconIndirect alpha 光标契约
                let inv_a = 1.0 / (a * 4.0);
                bgra[idx] = ((acc_b * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 1] = ((acc_g * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 2] = ((acc_r * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                bgra[idx + 3] = (a * 255.0).round() as u8;
            }
        }
    }
    bgra
}

fn create_hand_hcursor_for_size(size_px: u32, grabbing: bool) -> isize {
    let dim = size_px.clamp(24, 96);
    let bgra = rasterize_hand_cursor_bgra(dim, grabbing);
    unsafe {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: dim as i32,
                biHeight: -(dim as i32), // Top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(color_bmp) = CreateDIBSection(HDC::default(), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) else {
            return 0;
        };
        if color_bmp.0.is_null() || bits.is_null() {
            if !color_bmp.0.is_null() {
                let _ = DeleteObject(color_bmp);
            }
            return 0;
        }
        std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, bgra.len());

        // 显式全零 1bpp AND 掩码位图（按 Win32 CreateBitmap WORD 16-bit 行对齐），
        // 避免 None 导致未初始化垃圾比特在硬件光标平面产生噪点，交由 32-bit BGRA alpha 主导抗锯齿混合
        let mask_stride = (((dim as usize) + 15) / 16) * 2;
        let mask_zeros = vec![0u8; mask_stride * (dim as usize)];
        let mask_bmp: HBITMAP = CreateBitmap(
            dim as i32,
            dim as i32,
            1,
            1,
            Some(mask_zeros.as_ptr() as *const c_void),
        );
        if mask_bmp.0.is_null() {
            let _ = DeleteObject(color_bmp);
            return 0;
        }

        let hotspot = dim / 2;
        let icon_info = ICONINFO {
            fIcon: false.into(),
            xHotspot: hotspot,
            yHotspot: hotspot,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let created = CreateIconIndirect(&icon_info);
        let _ = DeleteObject(color_bmp);
        let _ = DeleteObject(mask_bmp);
        match created {
            Ok(hicon) if !hicon.0.is_null() => hicon.0 as isize,
            _ => 0,
        }
    }
}

fn resolve_grab_hcursor_for_hwnd(hwnd: HWND, grabbing: bool) -> Option<HCURSOR> {
    let dpi = unsafe {
        let d = GetDpiForWindow(hwnd);
        if d >= 96 { d } else { 96 }
    };
    let target_size = unsafe {
        let sm = GetSystemMetricsForDpi(SM_CXCURSOR, dpi);
        if sm >= 24 && sm <= 96 {
            sm as u32
        } else {
            ((32.0 * (dpi as f32 / 96.0)).round() as u32).clamp(32, 64)
        }
    };
    let raw = SLINT_HOST_SUBCLASS.with(|c| {
        let mut st = c.borrow_mut();
        let pair = st.grab_cursors_by_size.entry(target_size).or_insert_with(|| {
            (
                create_hand_hcursor_for_size(target_size, false),
                create_hand_hcursor_for_size(target_size, true),
            )
        });
        if grabbing { pair.1 } else { pair.0 }
    });
    if raw != 0 {
        Some(HCURSOR(raw as *mut c_void))
    } else {
        None
    }
}

fn upgrade_winit_sizeall_cursor_to_grab(hwnd: HWND) -> bool {
    let current_raw = unsafe { GetCursor().0 as isize };
    if current_raw == 0 {
        return false;
    }
    let is_grab_target = SLINT_HOST_SUBCLASS.with(|c| {
        let mut st = c.borrow_mut();
        if st.cached_sizeall_cursor == 0 {
            if let Ok(hc) = unsafe { LoadCursorW(None, IDC_SIZEALL) } {
                st.cached_sizeall_cursor = hc.0 as isize;
            }
        }
        if current_raw == st.cached_sizeall_cursor && st.cached_sizeall_cursor != 0 {
            return true;
        }
        st.grab_cursors_by_size
            .values()
            .any(|&(open_h, closed_h)| current_raw == open_h || current_raw == closed_h)
    });
    if !is_grab_target {
        return false;
    }
    let lbutton_down = unsafe { (GetKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
    if let Some(hand) = resolve_grab_hcursor_for_hwnd(hwnd, lbutton_down) {
        if hand.0 as isize != current_raw {
            unsafe {
                let _ = SetCursor(hand);
            }
        }
        return true;
    }
    false
}

/// 统一 Slint 浮窗 Win32 子类钩子（共享覆盖 QuickSwitch / WorkspaceHub / LayoutHub）：
/// 1) 彻底拦截 Alt 触发的系统菜单 (SC_KEYMENU) 与菜单字符蜂鸣 (WM_MENUCHAR)，
/// 纯函数：剥离 winit 默认为 no-frame 顶层窗保留的标题栏/经典边框位（WS_CAPTION | WS_DLGFRAME | WS_BORDER | WS_SYSMENU），
/// 同时完整保留 WS_THICKFRAME (WS_SIZEBOX) 等尺寸缩放与裁剪位，彻底消灭 Win10/Server 2019/RDP 经典蓝色标题栏条且不损 8 向拖缩！
#[inline]
pub(crate) const fn strip_frameless_caption_style(style: u32) -> u32 {
    style & !(WS_CAPTION.0 | WS_DLGFRAME.0 | WS_BORDER.0 | WS_SYSMENU.0)
}

/// 纯函数：剥离 winit 默认保留的经典 3D 边框扩展样式位（WS_EX_WINDOWEDGE | WS_EX_DLGMODALFRAME | WS_EX_CLIENTEDGE）
#[inline]
pub(crate) const fn strip_frameless_ex_style(ex_style: u32) -> u32 {
    ex_style & !(WS_EX_WINDOWEDGE.0 | WS_EX_DLGMODALFRAME.0 | WS_EX_CLIENTEDGE.0)
}

/// Slint 顶层无边框窗口 Win32 深度子类化拦截：
/// 1) 剥离并永久拦截 WM_STYLECHANGING 企图写回的 WS_CAPTION / WS_BORDER / WS_SYSMENU（防 winit apply_diff 复写）；
/// 2) 拦截 WM_NCCALCSIZE（含 wparam == 0）、WM_NCACTIVATE（强制 lparam = -1 静默更新激活态不画非客户区）
///    及非 Win11 DWM 态下的 WM_NCPAINT，从根部彻底根治 Windows Server 2019 / Win10 / RDP 偶现蓝色标题栏条；
/// 3) 拦截 WM_SYSCOMMAND(SC_KEYMENU / SC_CONTEXTHELP) / WM_MENUCHAR / WM_HELP / WM_MOUSEACTIVATE；
/// 4) 非 Win11 回退圆角 RGN 在 WM_SIZE 拖缩时实时同步刷新，避免缩放裁边；
/// 5) 将 winit 0.30 的 IDC_SIZEALL (四向箭头) 无损升格为 DPI 感知高清张开/握紧矢量抓手光标！
unsafe extern "system" fn slint_host_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    match msg {
        WM_STYLECHANGING => {
            if lparam.0 != 0 {
                let ss = &mut *(lparam.0 as *mut STYLESTRUCT);
                if wparam.0 as i32 == GWL_STYLE.0 {
                    ss.styleNew = strip_frameless_caption_style(ss.styleNew);
                } else if wparam.0 as i32 == GWL_EXSTYLE.0 {
                    ss.styleNew = strip_frameless_ex_style(ss.styleNew);
                }
            }
        }
        WM_NCCALCSIZE => {
            if wparam.0 != 0 && lparam.0 != 0 && IsZoomed(hwnd).as_bool() {
                let params = &mut *(lparam.0 as *mut NCCALCSIZE_PARAMS);
                let hmon = MonitorFromRect(&params.rgrc[0], MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                    params.rgrc[0] = mi.rcWork;
                }
            }
            return LRESULT(0);
        }
        WM_NCACTIVATE => {
            if !IsIconic(hwnd).as_bool() {
                // lparam = -1：仍让 winit 正常处理焦点状态变化（保持失焦自关），但严格禁止 DefWindowProc 绘制任何非客户区蓝条！
                return DefSubclassProc(hwnd, msg, wparam, LPARAM(-1));
            }
        }
        WM_NCPAINT => {
            if !should_use_win11_hardware_corners() {
                return LRESULT(0);
            }
        }
        WM_DWMCOMPOSITIONCHANGED => {
            let (dark, radius_dip) = SLINT_HOST_SUBCLASS.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|st| st.subclassed_hwnds.get(&(hwnd.0 as isize)).copied())
                    .unwrap_or((true, 8))
            });
            refresh_hwnd_popup_chrome_from_rect(hwnd, dark, radius_dip);
        }
        WM_DPICHANGED => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let (dark, radius_dip) = SLINT_HOST_SUBCLASS.with(|c| {
                c.try_borrow()
                    .ok()
                    .and_then(|st| st.subclassed_hwnds.get(&(hwnd.0 as isize)).copied())
                    .unwrap_or((true, 8))
            });
            refresh_hwnd_popup_chrome_from_rect(hwnd, dark, radius_dip);
            return res;
        }
        WM_SIZE => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if !IsIconic(hwnd).as_bool() {
                let (dark, radius_dip) = SLINT_HOST_SUBCLASS.with(|c| {
                    c.try_borrow()
                        .ok()
                        .and_then(|st| st.subclassed_hwnds.get(&(hwnd.0 as isize)).copied())
                        .unwrap_or((true, 8))
                });
                let w = (lparam.0 & 0xFFFF) as i32;
                let h = ((lparam.0 >> 16) & 0xFFFF) as i32;
                if w > 0 && h > 0 {
                    let radius_px = if IsZoomed(hwnd).as_bool() || radius_dip <= 0 {
                        0
                    } else {
                        scaled_radius_px_for_hwnd(hwnd, radius_dip)
                    };
                    apply_cross_os_popup_chrome(hwnd, dark, w, h, radius_px);
                }
            }
            return res;
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
        }
        WM_MENUCHAR => {
            return LRESULT(((MNC_CLOSE as usize) << 16) as isize);
        }
        WM_HELP => {
            return LRESULT(1);
        }
        WM_MOUSEACTIVATE => {
            if QS_NO_ACTIVATE_MODE.load(Ordering::Acquire)
                && (hwnd.0 as isize) == QS_NO_ACTIVATE_HWND.load(Ordering::Acquire)
            {
                return LRESULT(MA_NOACTIVATE as isize);
            }
        }
        WM_SETCURSOR => {
            let hit = (lparam.0 & 0xFFFF) as u32;
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            if hit == HTCLIENT && upgrade_winit_sizeall_cursor_to_grab(hwnd) {
                return LRESULT(1);
            }
            return res;
        }
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
            let res = DefSubclassProc(hwnd, msg, wparam, lparam);
            let _ = upgrade_winit_sizeall_cursor_to_grab(hwnd);
            return res;
        }
        WM_NCDESTROY => {
            let _ = RemoveWindowSubclass(hwnd, Some(slint_host_subclass_proc), uid_subclass);
            SLINT_HOST_SUBCLASS.with(|c| {
                if let Ok(mut st) = c.try_borrow_mut() {
                    st.subclassed_hwnds.remove(&(hwnd.0 as isize));
                }
            });
        }
        _ => {}
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[inline]
fn scaled_radius_px_for_hwnd(hwnd: HWND, radius_dip: i32) -> i32 {
    if radius_dip <= 0 {
        return 0;
    }
    let dpi = unsafe { GetDpiForWindow(hwnd).max(96) };
    ((radius_dip as f32 * dpi as f32 / 96.0).round() as i32).max(2)
}

fn refresh_hwnd_popup_chrome_from_rect(hwnd: HWND, dark: bool, radius_dip: i32) {
    if hwnd.0.is_null() || !unsafe { IsWindow(hwnd).as_bool() } {
        return;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_ok() } {
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        let radius_px = if unsafe { IsZoomed(hwnd).as_bool() } || radius_dip <= 0 {
            0
        } else {
            scaled_radius_px_for_hwnd(hwnd, radius_dip)
        };
        apply_cross_os_popup_chrome(hwnd, dark, w, h, radius_px);
    }
}

fn ensure_slint_host_subclass(hwnd: HWND) {
    let raw = hwnd.0 as isize;
    if raw == 0 {
        return;
    }
    let already = SLINT_HOST_SUBCLASS.with(|c| c.borrow().subclassed_hwnds.contains_key(&raw));
    if already {
        return;
    }
    let installed = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(slint_host_subclass_proc),
            SLINT_HOST_SUBCLASS_ID,
            0,
        )
        .as_bool()
    };
    if installed {
        SLINT_HOST_SUBCLASS.with(|c| {
            c.borrow_mut().subclassed_hwnds.insert(raw, (true, 8));
        });
    }
}

fn finalize_simple_window_hwnd_init<C: ComponentHandle>(
    win: &C,
    slot: &'static std::thread::LocalKey<RefCell<SimpleWindowPendingInit>>,
    is_visible_fn: impl Fn(&SlintWinPool) -> bool,
) -> bool {
    let is_visible = SLINT_WIN_POOL.with(|c| is_visible_fn(&c.borrow()));
    if !is_visible {
        slot.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        return false;
    }
    let cfg = slot.with(|c| *c.borrow());
    if !cfg.needs_init {
        return false;
    }
    let Some(hwnd) = extract_win32_hwnd(win.window()) else {
        return false;
    };
    slot.with(|c| {
        if let Ok(mut st) = c.try_borrow_mut() {
            st.needs_init = false;
        }
    });

    let rw = cfg.rect.width().max(cfg.min_w as i32) as u32;
    let rh = cfg.rect.height().max(cfg.min_h as i32) as u32;
    win.window().set_size(slint::PhysicalSize::new(rw, rh));
    win.window()
        .set_position(slint::PhysicalPosition::new(cfg.rect.left, cfg.rect.top));
    win.window().with_winit_window(|ww| {
        let _ = ww.request_inner_size(PhysicalSize::new(rw, rh));
        ww.set_outer_position(PhysicalPosition::new(cfg.rect.left, cfg.rect.top));
    });
    let maximized = unsafe { IsZoomed(hwnd).as_bool() };
    apply_slint_win32_chrome(
        win.window(),
        cfg.dark,
        cfg.tool_window,
        cfg.no_activate,
        cfg.topmost,
        maximized,
        cfg.radius_dip,
    );
    if !maximized {
        unsafe {
            let pos_flags = if cfg.no_activate {
                SWP_NOACTIVATE
            } else {
                windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
            };
            let z_after = if cfg.topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                hwnd,
                z_after,
                cfg.rect.left,
                cfg.rect.top,
                rw as i32,
                rh as i32,
                pos_flags,
            );
        }
    }
    if cfg.focus_foreground && !cfg.no_activate {
        unsafe {
            let _ = SetForegroundWindow(hwnd);
        }
    }
    true
}

/// 当 QuickSwitchWindow 的真实 Win32 HWND 可用时，一次性补齐全部原生壳、置顶、SC_KEYMENU/WM_MOUSEACTIVATE 子类、
/// 双态聚焦策略（Alt+Tab 零抢焦 WS_EX_NOACTIVATE vs 搜索态按需聚焦）与 DWM 缩略图。
fn finalize_qs_hwnd_init_if_pending(w: &QuickSwitchWindow) -> bool {
    let is_visible = SLINT_WIN_POOL.with(|c| c.borrow().qs_visible);
    let (needs_init, pending_gen, r, dark, no_activate) = QS_PENDING_INIT.with(|c| {
        let st = c.borrow();
        (st.needs_init, st.session_gen, st.rect, st.dark, st.no_activate)
    });
    let active_gen = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
    if !is_visible || !is_quick_switch_session_active(active_gen, pending_gen) {
        if needs_init {
            QS_PENDING_INIT.with(|c| {
                if let Ok(mut st) = c.try_borrow_mut() {
                    st.needs_init = false;
                    st.session_gen = 0;
                }
            });
            // 冷启动创建完 HWND 但该轮会话已提交/关闭时，立刻静默隐藏，杜绝滞后闪窗抢回焦点
            if active_gen == 0 {
                let _ = w.hide();
            }
        }
        return false;
    }
    if !needs_init {
        return false;
    }
    let Some(hwnd) = extract_win32_hwnd(w.window()) else {
        return false;
    };
    QS_PENDING_INIT.with(|c| {
        let mut st = c.borrow_mut();
        st.needs_init = false;
        st.session_gen = 0;
    });

    let rw = r.width().max(580) as u32;
    let rh = r.height().max(340) as u32;
    w.window().set_size(slint::PhysicalSize::new(rw, rh));
    w.window()
        .set_position(slint::PhysicalPosition::new(r.left, r.top));
    w.window().with_winit_window(|ww| {
        let _ = ww.request_inner_size(PhysicalSize::new(rw, rh));
        ww.set_outer_position(PhysicalPosition::new(r.left, r.top));
    });
    QS_NO_ACTIVATE_HWND.store(hwnd.0 as isize, Ordering::Release);
    QS_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
    apply_slint_win32_chrome(w.window(), dark, true, no_activate, true, false, 8);
    ensure_slint_host_subclass(hwnd);
    unsafe {
        let pos_flags = if no_activate {
            SWP_NOACTIVATE
        } else {
            windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0)
        };
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            r.left,
            r.top,
            rw as i32,
            rh as i32,
            pos_flags,
        );
    }
    if !no_activate {
        force_foreground_window(hwnd);
        w.invoke_focus_input();
    }
    w.invoke_notify_preview_slot();
    w.invoke_ensure_selected_visible();
    refresh_qs_thumbnail_unlocked(w);
    wk_info!(
        "slint",
        "ui_slint",
        "QuickSwitchWindow shown hwnd=0x{:x} rect={}x{} @ ({},{}) no_activate={}",
        hwnd.0 as isize,
        rw,
        rh,
        r.left,
        r.top,
        no_activate
    );
    true
}

fn cleanup_all_thread_local_windows() {
    QS_THUMB_STATE.with(|c| {
        if let Ok(mut ts) = c.try_borrow_mut() {
            ts.unregister_thumb();
        }
    });
    let pool = SLINT_WIN_POOL.with(|c| std::mem::take(&mut *c.borrow_mut()));
    if let Some(w) = pool.quick_switch {
        let _ = w.hide();
    }
    if let Some(w) = pool.layout_hub {
        let _ = w.hide();
    }
    if let Some(w) = pool.workspace_capture {
        let _ = w.hide();
    }
    if let Some(w) = pool.workspace_progress {
        let _ = w.hide();
    }
    if let Some(w) = pool.workspace_hub {
        let _ = w.hide();
    }
    SLINT_HOST_SUBCLASS.with(|c| {
        if let Ok(mut st) = c.try_borrow_mut() {
            st.destroy_cached_cursors();
            st.subclassed_hwnds.clear();
        }
    });
}

fn refresh_qs_thumbnail_unlocked(qs_win: &QuickSwitchWindow) {
    let ok = QS_THUMB_STATE.with(|c| {
        if let Ok(mut ts) = c.try_borrow_mut() {
            ts.update_thumbnail(qs_win)
        } else {
            false
        }
    });
    qs_win.set_preview_has_live_thumb(ok);
}

fn fit_thumbnail_centered(
    thumb: isize,
    slot_left: f32,
    slot_top: f32,
    slot_w: f32,
    slot_h: f32,
) -> RECT {
    let src_sz = unsafe { DwmQueryThumbnailSourceSize(thumb) }.unwrap_or(SIZE {
        cx: 1280,
        cy: 800,
    });
    let sw = (src_sz.cx.max(1)) as f32;
    let sh = (src_sz.cy.max(1)) as f32;
    let fit = (slot_w / sw).min(slot_h / sh).min(1.25);
    let dw = (sw * fit).max(48.0);
    let dh = (sh * fit).max(36.0);
    let l = (slot_left + (slot_w - dw) * 0.5).round() as i32;
    let t = (slot_top + (slot_h - dh) * 0.5).round() as i32;
    RECT {
        left: l,
        top: t,
        right: l + dw.round() as i32,
        bottom: t + dh.round() as i32,
    }
}

fn extract_win32_hwnd(win: &slint::Window) -> Option<HWND> {
    let handle = win.window_handle();
    let wh = handle.window_handle().ok()?;
    match wh.as_raw() {
        RawWindowHandle::Win32(h) => Some(HWND(h.hwnd.get() as *mut c_void)),
        _ => None,
    }
}

fn apply_slint_win32_chrome(
    win: &slint::Window,
    dark: bool,
    tool_window: bool,
    no_activate: bool,
    topmost: bool,
    maximized: bool,
    radius_dip: i32,
) {
    let Some(hwnd) = extract_win32_hwnd(win) else {
        return;
    };
    // 必须先挂载子类（无论是否 no_activate！），确保后续 SetWindowLongPtrW / SetWindowPos 触发的
    // WM_STYLECHANGING / WM_NCCALCSIZE / WM_NCACTIVATE / WM_NCPAINT 全程受零蓝条护栏保护
    ensure_slint_host_subclass(hwnd);
    SLINT_HOST_SUBCLASS.with(|c| {
        if let Ok(mut st) = c.try_borrow_mut() {
            st.subclassed_hwnds.insert(hwnd.0 as isize, (dark, radius_dip));
        }
    });
    unsafe {
        let cur_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        let clean_style = strip_frameless_caption_style(cur_style);
        let style_changed = clean_style != cur_style;
        if style_changed {
            let _ = SetWindowLongPtrW(hwnd, GWL_STYLE, clean_style as isize);
        }

        let cur_ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let mut ex = strip_frameless_ex_style(cur_ex);
        if tool_window {
            ex |= WS_EX_TOOLWINDOW.0;
        }
        if no_activate {
            ex |= WS_EX_NOACTIVATE.0;
        } else {
            ex &= !WS_EX_NOACTIVATE.0;
        }
        if topmost {
            ex |= WS_EX_TOPMOST.0;
        }
        let ex_changed = ex != cur_ex;
        if ex_changed {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        }

        if style_changed || ex_changed {
            let _ = SetWindowPos(
                hwnd,
                HWND(std::ptr::null_mut()),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }

        let sz = win.size();
        let is_max = maximized || IsZoomed(hwnd).as_bool();
        let radius_px = if is_max || radius_dip <= 0 {
            0
        } else {
            scaled_radius_px_for_hwnd(hwnd, radius_dip)
        };
        apply_cross_os_popup_chrome(
            hwnd,
            dark,
            sz.width as i32,
            sz.height as i32,
            radius_px,
        );
        if topmost {
            let flags = SWP_NOMOVE | SWP_NOSIZE | if no_activate { SWP_NOACTIVATE } else { windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0) };
            let _ = SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, flags);
        }
    }
}

fn apply_theme_to_component<C>(comp: &C, theme: &SlintThemeSpec)
where
    C: ComponentHandle,
    for<'a> ThemeTokens<'a>: slint::Global<'a, C>,
{
    let tokens = comp.global::<ThemeTokens>();
    tokens.invoke_sync_palette(theme.dark);
    tokens.set_accent(theme.to_slint_accent());
    tokens.set_font_family(SharedString::from(theme.lang.preferred_font_family()));
    tokens.set_is_rtl(theme.lang.is_rtl());
    tokens.set_ui_scale(clamp_user_ui_scale(theme.ui_scale));
}

fn rgba_to_slint_image(rgba: &Option<(u32, u32, Vec<u8>)>) -> (Image, bool) {
    if let Some((w, h, bytes)) = rgba {
        if *w > 0 && *h > 0 && bytes.len() == (*w as usize) * (*h as usize) * 4 {
            let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(bytes, *w, *h);
            return (Image::from_rgba8(buf), true);
        }
    }
    (Image::default(), false)
}

fn make_thumbs_model(thumbs: &[LayoutThumbData]) -> ModelRc<ZoneThumbRect> {
    let items: Vec<ZoneThumbRect> = thumbs
        .iter()
        .map(|z| ZoneThumbRect {
            rx: z.rx,
            ry: z.ry,
            rw: z.rw,
            rh: z.rh,
            layer: z.layer,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// 安全前台激活 QuickSwitch / LayoutHub 等自身浮窗：
/// 复用统一 UWP 感知破锁原语（穿透前景为设置/计算器/时钟等 ApplicationFrameWindow/CoreWindow 时的前台锁），
/// 同时严格禁用 Alt 掩码脉冲（allow_alt_unlock=false），绝不干扰用户物理按住 Alt 导航！
fn force_foreground_window(hwnd: HWND) {
    let _ = crate::core::win_utils::force_foreground_window_ex(hwnd, false);
}

/// 将 QuickSwitch 从零抢焦导航态安全升格为可交互聚焦态（用于点击搜索框、直接打字入搜、拖拽缩放）
fn set_qs_no_activate_style(win: &slint::Window, no_activate: bool) {
    QS_NO_ACTIVATE_MODE.store(no_activate, Ordering::Release);
    if let Some(hwnd) = extract_win32_hwnd(win) {
        QS_NO_ACTIVATE_HWND.store(hwnd.0 as isize, Ordering::Release);
        unsafe {
            let mut ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if no_activate {
                ex |= WS_EX_NOACTIVATE.0;
            } else {
                ex &= !WS_EX_NOACTIVATE.0;
            }
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex as isize);
        }
    }
}

/// 在 QuickSwitch 已打开时主动将窗口从零抢焦态升格为可聚焦态，并将前台焦点与 Slint 键盘焦点拉至搜索输入框
/// （严格核验会话代次，过期回调直接丢弃）
pub fn focus_quick_switch_search(expected_gen: u64) {
    if !SLINT_STARTED.load(Ordering::Acquire)
        || !is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            expected_gen,
        )
    {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        if !is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            expected_gen,
        ) {
            return;
        }
        let win = SLINT_WIN_POOL.with(|c| c.borrow().quick_switch.as_ref().map(|w| w.clone_strong()));
        if let Some(w) = win {
            set_qs_no_activate_style(w.window(), false);
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                // 若物理 Alt 已抬起（如点击搜索框/快捷键呼出），允许干净左 Alt 掩码破锁；若正按住 Alt，自动抑制注入
                let _ = crate::core::win_utils::force_foreground_window_ex(hwnd, true);
            }
            w.invoke_focus_input();
        }
    });
}

fn resize_direction_from_code(code: i32) -> ResizeDirection {
    match code {
        1 => ResizeDirection::North,
        2 => ResizeDirection::South,
        3 => ResizeDirection::West,
        4 => ResizeDirection::East,
        5 => ResizeDirection::NorthWest,
        6 => ResizeDirection::NorthEast,
        7 => ResizeDirection::SouthWest,
        _ => ResizeDirection::SouthEast,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 公开控制 API：QuickSwitch / LayoutHub / WorkspaceCapture / Progress
// ─────────────────────────────────────────────────────────────────────────────

pub fn show_or_update_quick_switch(state: QuickSwitchViewState) -> bool {
    if !is_quick_switch_session_active(
        QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
        state.session_gen,
    ) {
        return false;
    }
    if !ensure_slint_thread() {
        wk_warn!(
            "slint",
            "ui_slint",
            "show_or_update_quick_switch aborted: Slint thread failed to start"
        );
        return false;
    }
    if let Err(e) = slint::invoke_from_event_loop(move || {
        // 0. 入口第一时间核验会话代次：若在 Slint 线程排队期间用户已松手提交或关闭，立刻丢弃绝不闪窗抢焦！
        if !is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            state.session_gen,
        ) {
            return;
        }
        let no_activate = should_use_no_activate_for_quick_switch(state.search_locked);
        // 1. 短临界区取出或创建 QuickSwitchWindow，绝不在持有 RefCell 借用期间调任何 Slint 方法！
        let existing = SLINT_WIN_POOL.with(|c| c.borrow().quick_switch.as_ref().map(|w| w.clone_strong()));
        let mut newly_created = false;
        let w = match existing {
            Some(win) => win,
            None => {
                // 冷创建阶段即通过 winit window_attributes_hook 原生注入 with_active(false) + skip_taskbar(true)，
                // 使首次 w.show() 直接走 SW_SHOWNOACTIVATE，杜绝冷启动首秀抢焦诱发 ForegroundStaging！
                let _create_hints_guard = WindowCreateHintsGuard::enter(
                    resolve_quick_switch_create_window_hints(no_activate),
                );
                match QuickSwitchWindow::new() {
                Ok(w) => {
                    newly_created = true;
                    let w_weak_move = w.as_weak();
                    w.on_drag_move_requested(move || {
                        if let Some(win) = w_weak_move.upgrade() {
                            set_qs_no_activate_style(win.window(), false);
                            win.window().with_winit_window(|ww| {
                                let _ = ww.drag_window();
                            });
                            report_qs_bounds(&win);
                        }
                    });

                    let w_weak_resize = w.as_weak();
                    w.on_drag_resize_requested(move |code| {
                        if let Some(win) = w_weak_resize.upgrade() {
                            set_qs_no_activate_style(win.window(), false);
                            let dir = resize_direction_from_code(code);
                            win.window().with_winit_window(|ww| {
                                let _ = ww.drag_resize_window(dir);
                            });
                            report_qs_bounds(&win);
                        }
                    });

                    let w_weak_ratio = w.as_weak();
                    w.on_list_ratio_changed(move |ratio| {
                        QS_THUMB_STATE.with(|c| {
                            if let Ok(mut ts) = c.try_borrow_mut() {
                                ts.list_ratio = ratio;
                            }
                        });
                        if let Some(win) = w_weak_ratio.upgrade() {
                            refresh_qs_thumbnail_unlocked(&win);
                            report_qs_bounds(&win);
                        }
                    });

                    let w_weak_slot = w.as_weak();
                    w.on_preview_slot_changed(move |x, y, pw, ph| {
                        QS_THUMB_STATE.with(|c| {
                            if let Ok(mut ts) = c.try_borrow_mut() {
                                ts.preview_slot_logical = (x, y, pw, ph);
                            }
                        });
                        if let Some(win) = w_weak_slot.upgrade() {
                            refresh_qs_thumbnail_unlocked(&win);
                        }
                    });

                    w.on_select_row(|idx| push_ui_event(SlintUiEvent::QsSelectRow(idx)));
                    w.on_activate_row(|idx| push_ui_event(SlintUiEvent::QsActivateRow(idx)));
                    w.on_close_row(|idx| push_ui_event(SlintUiEvent::QsCloseRow(idx)));
                    w.on_filter_changed(|txt| {
                        push_ui_event(SlintUiEvent::QsFilterChanged(txt.to_string()));
                    });
                    w.on_clear_filter(|| push_ui_event(SlintUiEvent::QsClearFilter));
                    w.on_search_engaged(|| push_ui_event(SlintUiEvent::QsSearchEngaged));
                    w.on_action_requested(|act| {
                        push_ui_event(SlintUiEvent::QsAction(act.to_string()));
                    });
                    w.on_key_command(|key, shift, _ctrl| {
                        push_ui_event(SlintUiEvent::QsKeyCommand {
                            key: key.to_string(),
                            shift,
                        });
                    });
                    w.on_dismiss_requested(|| push_ui_event(SlintUiEvent::QsDismissed));
                    w.window().on_close_requested(|| {
                        SLINT_WIN_POOL.with(|c| {
                            if let Ok(mut pool) = c.try_borrow_mut() {
                                pool.qs_visible = false;
                            }
                        });
                        push_ui_event(SlintUiEvent::QsDismissed);
                        slint::CloseRequestResponse::HideWindow
                    });
                    let w_weak_ev = w.as_weak();
                    w.window().on_winit_window_event(move |_win, ev| {
                        match ev {
                            slint::winit_030::winit::event::WindowEvent::Focused(false) => {
                                let visible = SLINT_WIN_POOL
                                    .with(|c| c.try_borrow().map(|p| p.qs_visible).unwrap_or(false));
                                if visible {
                                    push_ui_event(SlintUiEvent::QsDismissed);
                                }
                            }
                            slint::winit_030::winit::event::WindowEvent::Resized(_)
                            | slint::winit_030::winit::event::WindowEvent::Focused(true)
                            | slint::winit_030::winit::event::WindowEvent::RedrawRequested => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_qs_hwnd_init_if_pending(&win);
                                }
                            }
                            _ => {}
                        }
                        slint::winit_030::EventResult::Propagate
                    });

                    SLINT_WIN_POOL.with(|c| {
                        c.borrow_mut().quick_switch = Some(w.clone_strong());
                    });
                    w
                }
                Err(e) => {
                    wk_warn!("slint", "ui_slint", "QuickSwitchWindow::new failed: {}", e);
                    return;
                }
            }
            },
        };

        // 2. 脱离任何 RefCell 借用安全更新全部 Slint 属性与原生 Win32 壳
        apply_theme_to_component(&w, &state.theme);

        let rebuild_items = newly_created || state.items_changed;
        let (sel_icon, sel_has_icon) = if rebuild_items {
            let mut rows = Vec::with_capacity(state.items.len());
            let mut found_icon = Image::default();
            let mut found_has_icon = false;
            for item in &state.items {
                let (img, has_icon) = rgba_to_slint_image(&item.icon_rgba);
                if item.index == state.selected_index {
                    found_icon = img.clone();
                    found_has_icon = has_icon;
                }
                rows.push(QuickSwitchRowItem {
                    index: item.index,
                    title: SharedString::from(item.title.as_str()),
                    app_name: SharedString::from(item.app_name.as_str()),
                    icon: img,
                    has_icon,
                    number_label: SharedString::from(item.number_label.as_str()),
                    is_minimized: item.is_minimized,
                    is_pinned: item.is_pinned,
                    is_tray: item.is_tray,
                    state_badge: SharedString::from(item.state_badge.as_str()),
                });
            }
            w.set_items(ModelRc::new(VecModel::from(rows)));
            if found_has_icon {
                (found_icon, true)
            } else {
                rgba_to_slint_image(&state.selected_icon_rgba)
            }
        } else {
            rgba_to_slint_image(&state.selected_icon_rgba)
        };

        w.set_selected_index(state.selected_index);
        if w.get_filter_text().as_str() != state.filter_text.as_str() {
            w.set_filter_text(SharedString::from(state.filter_text.as_str()));
        }
        w.set_search_visible(state.search_visible);
        w.set_search_locked(state.search_locked);
        w.set_show_numbers(state.show_numbers);
        w.set_show_app_names(state.show_app_names);
        w.set_compact_list(state.compact_list);
        w.set_same_app_mode(state.same_app_mode);
        w.set_scope_title(SharedString::from(state.scope_title.as_str()));
        w.set_list_width_ratio(state.list_width_ratio);
        w.set_selected_title(SharedString::from(state.selected_title.as_str()));
        w.set_selected_app_name(SharedString::from(state.selected_app_name.as_str()));
        w.set_selected_icon(sel_icon);
        w.set_selected_has_icon(sel_has_icon);
        w.set_selected_is_pinned(state.selected_is_pinned);
        let lang = state.theme.lang;
        w.set_search_placeholder(SharedString::from(lang.text(UiKey::QsSearchPlaceholder)));
        w.set_empty_label(SharedString::from(lang.text(UiKey::QsEmptyLabel)));
        w.set_preview_unavailable_hint(SharedString::from(
            lang.text(UiKey::QsPreviewUnavailableHint),
        ));

        if state.reposition_window {
            // 再次复核会话代次（QuickSwitchWindow::new() 冷创建可能耗时 ~200ms，期间用户可能已松手提交！）
            if !is_quick_switch_session_active(
                QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
                state.session_gen,
            ) {
                return;
            }
            SLINT_WIN_POOL.with(|c| {
                c.borrow_mut().qs_visible = true;
            });
            let r = state.window_rect;
            let rw = r.width().max(580) as u32;
            let rh = r.height().max(340) as u32;
            QS_PENDING_INIT.with(|c| {
                let mut st = c.borrow_mut();
                st.needs_init = true;
                st.session_gen = state.session_gen;
                st.rect = r;
                st.dark = state.theme.dark;
                st.no_activate = no_activate;
            });
            // 热复用重显前先施加/摘除 WS_EX_NOACTIVATE，确保 winit 内部 ShowWindow(SW_SHOW) 在 Alt+Tab 态下 100% 零抢焦！
            set_qs_no_activate_style(w.window(), no_activate);
            w.window().set_size(slint::PhysicalSize::new(rw, rh));
            w.window()
                .set_position(slint::PhysicalPosition::new(r.left, r.top));
            if let Err(e) = w.show() {
                wk_warn!("slint", "ui_slint", "QuickSwitchWindow::show failed: {}", e);
            }
            if !finalize_qs_hwnd_init_if_pending(&w) {
                // 冷启动 / 25s purge 后首次 show()：winit 延后至 about_to_wait 创建 Win32 HWND，
                // 排入下一轮事件循环保底补齐 WS_EX_TOOLWINDOW / WS_EX_NOACTIVATE / HWND_TOPMOST / 子类 / DWM 缩略图！
                let w_weak_defer = w.as_weak();
                let defer_gen = state.session_gen;
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w_weak_defer.upgrade() {
                        if !is_quick_switch_session_active(
                            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
                            defer_gen,
                        ) {
                            QS_PENDING_INIT.with(|c| {
                                if let Ok(mut st) = c.try_borrow_mut() {
                                    st.needs_init = false;
                                    st.session_gen = 0;
                                }
                            });
                            if QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire) == 0 {
                                let _ = win.hide();
                            }
                            return;
                        }
                        let _ = finalize_qs_hwnd_init_if_pending(&win);
                    }
                });
            }
        } else {
            let _ = finalize_qs_hwnd_init_if_pending(&w);
            if rebuild_items {
                apply_slint_win32_chrome(w.window(), state.theme.dark, true, no_activate, true, false, 8);
                if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                    ensure_slint_host_subclass(hwnd);
                }
                w.invoke_ensure_selected_visible();
            }
        }

        // 3. 更新 DWM 缩略图状态并刷新
        QS_THUMB_STATE.with(|c| {
            if let Ok(mut ts) = c.try_borrow_mut() {
                if ts.thumb_target != state.preview_target_hwnd {
                    ts.unregister_thumb();
                    ts.thumb_target = state.preview_target_hwnd;
                }
                ts.show_live_preview = state.show_live_preview;
                ts.preview_in_desktop_pos = state.preview_in_desktop_position;
                ts.preview_target_minimized = state.preview_target_minimized;
                ts.preview_norm_rect = state.preview_target_norm_rect;
                ts.list_ratio = state.list_width_ratio;
            }
        });
        refresh_qs_thumbnail_unlocked(&w);
    }) {
        wk_warn!(
            "slint",
            "ui_slint",
            "invoke_from_event_loop failed for QuickSwitch: {}",
            e
        );
        return false;
    }
    true
}

fn report_qs_bounds(win: &QuickSwitchWindow) {
    let mut rect = None;
    win.window().with_winit_window(|ww| {
        if let Ok(pos) = ww.outer_position() {
            let sz = ww.inner_size();
            if sz.width >= 320 && sz.height >= 240 {
                rect = Some(RectI::from_xywh(pos.x, pos.y, sz.width as i32, sz.height as i32));
            }
        }
    });
    if let Some(r) = rect {
        push_ui_event(SlintUiEvent::QsBoundsChanged {
            rect: r,
            list_width_ratio: win.get_list_width_ratio(),
        });
    }
}

pub fn hide_quick_switch(closing_gen: u64) {
    hide_quick_switch_and_activate(0, closing_gen);
}

/// 在持有 QuickSwitchWindow 前台权的 Slint UI 同线程内原子化执行「退 TOPMOST -> 激活目标 -> 隐藏 -> UWP 防回弹校验」，
/// 彻底消灭跨线程异步 hide() 在 UWP ApplicationFrameHost 异步交接焦点期间把焦点弹回前任窗口的竞态！
pub fn hide_quick_switch_and_activate(target_hwnd_raw: isize, closing_gen: u64) {
    invalidate_quick_switch_session(closing_gen);
    if !SLINT_STARTED.load(Ordering::Acquire) {
        if target_hwnd_raw != 0 {
            let _ = crate::core::win_utils::activate_window_or_popup(HWND(
                target_hwnd_raw as *mut c_void,
            ));
        }
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let active_now = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
        let should_hide = should_hide_quick_switch_for_gen(active_now, closing_gen);
        if should_hide {
            QS_PENDING_INIT.with(|c| {
                if let Ok(mut st) = c.try_borrow_mut() {
                    st.needs_init = false;
                    st.session_gen = 0;
                }
            });
            QS_THUMB_STATE.with(|c| {
                if let Ok(mut ts) = c.try_borrow_mut() {
                    ts.unregister_thumb();
                }
            });
        }
        let win = if should_hide {
            SLINT_WIN_POOL.with(|c| {
                let mut pool = c.borrow_mut();
                pool.qs_visible = false;
                pool.quick_switch.as_ref().map(|w| w.clone_strong())
            })
        } else {
            None
        };

        let target = if target_hwnd_raw != 0 {
            Some(HWND(target_hwnd_raw as *mut c_void))
        } else {
            None
        };

        let was_no_activate = QS_NO_ACTIVATE_MODE.swap(false, Ordering::AcqRel);

        if was_no_activate {
            // Alt+Tab 零抢焦态：面板从未占有前台焦点，先瞬隐面板（零焦点回弹）再干净激活目标窗口！
            if let Some(w) = win {
                let _ = w.hide();
                w.set_items(ModelRc::default());
                w.set_selected_icon(Image::default());
                w.set_selected_has_icon(false);
                w.set_selected_title(SharedString::default());
                w.set_selected_app_name(SharedString::default());
            }
            if let Some(tgt) = target {
                let ok = crate::core::win_utils::activate_window_or_popup(tgt);
                if !ok {
                    let actual_fg = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow()
                    };
                    let fg_cls = if !actual_fg.0.is_null() {
                        crate::core::win_utils::get_window_class_name(actual_fg)
                    } else {
                        String::from("NULL")
                    };
                    let (fg_pid, fg_proc, _) = if !actual_fg.0.is_null() {
                        crate::core::win_utils::get_window_process_info(actual_fg)
                    } else {
                        (0, String::from("none"), String::new())
                    };
                    let tgt_iconic = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::IsIconic(tgt).as_bool()
                    };
                    wk_info!(
                        "slint",
                        "ui_slint",
                        "QuickSwitch no-activate commit activation retry hwnd=0x{:x} ok={} actual_fg=0x{:x} cls={} proc={}({}) tgt_iconic={}",
                        target_hwnd_raw,
                        ok,
                        actual_fg.0 as isize,
                        fg_cls,
                        fg_proc,
                        fg_pid,
                        tgt_iconic
                    );
                }
            }
            return;
        }

        if let Some(ref w) = win {
            if let Some(qs_hwnd) = extract_win32_hwnd(w.window()) {
                if target.is_some() {
                    // 交互聚焦态：先解除 QuickSwitch 的 TOPMOST 压制但不失焦，保持当前线程握有前台权以平稳移交给目标（含 UWP）
                    unsafe {
                        let _ = SetWindowPos(
                            qs_hwnd,
                            HWND_NOTOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }

        if let Some(tgt) = target {
            let _ = crate::core::win_utils::activate_window_or_popup(tgt);
        }

        if let Some(w) = win {
            let _ = w.hide();
            // 隐藏瞬间立即清空所有 RGBA8 图标 SharedPixelBuffer，零残留堆内存
            w.set_items(ModelRc::default());
            w.set_selected_icon(Image::default());
            w.set_selected_has_icon(false);
            w.set_selected_title(SharedString::default());
            w.set_selected_app_name(SharedString::default());
        }

        // UWP ApplicationFrameHost 异步焦点交接防回弹复核：若 w.hide() 后系统把焦点弹回前任窗，立即补稳！
        if let Some(tgt) = target {
            let core_hwnd = crate::core::win_utils::find_uwp_core_window(tgt).map(|(h, _, _)| h);
            if !crate::core::win_utils::is_window_effectively_foreground(tgt, core_hwnd) {
                let ok = crate::core::win_utils::activate_window_or_popup(tgt);
                let actual_fg = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
                let fg_cls = if !actual_fg.0.is_null() {
                    crate::core::win_utils::get_window_class_name(actual_fg)
                } else {
                    String::from("NULL")
                };
                let (fg_pid, fg_proc, _) = if !actual_fg.0.is_null() {
                    crate::core::win_utils::get_window_process_info(actual_fg)
                } else {
                    (0, String::from("none"), String::new())
                };
                let tgt_iconic = unsafe {
                    windows::Win32::UI::WindowsAndMessaging::IsIconic(tgt).as_bool()
                };
                wk_info!(
                    "slint",
                    "ui_slint",
                    "QuickSwitch post-hide UWP/focus bounce-back re-activation hwnd=0x{:x} ok={} actual_fg=0x{:x} cls={} proc={}({}) tgt_iconic={}",
                    target_hwnd_raw,
                    ok,
                    actual_fg.0 as isize,
                    fg_cls,
                    fg_proc,
                    fg_pid,
                    tgt_iconic
                );
            }
        }
    });
}

pub fn show_or_update_layout_hub(state: LayoutHubViewState) -> bool {
    if !ensure_slint_thread() {
        return false;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let existing = SLINT_WIN_POOL.with(|c| c.borrow().layout_hub.as_ref().map(|w| w.clone_strong()));
        let w = match existing {
            Some(win) => win,
            None => match LayoutHubWindow::new() {
                Ok(w) => {
                    let w_drag = w.as_weak();
                    w.on_drag_window_requested(move || {
                        if let Some(win) = w_drag.upgrade() {
                            win.window().with_winit_window(|ww| {
                                let _ = ww.drag_window();
                            });
                        }
                    });
                    let w_min = w.as_weak();
                    w.on_minimize_window(move || {
                        if let Some(win) = w_min.upgrade() {
                            win.window().with_winit_window(|ww| {
                                ww.set_minimized(true);
                            });
                        }
                    });
                    let w_max = w.as_weak();
                    w.on_toggle_maximize_window(move || {
                        if let Some(win) = w_max.upgrade() {
                            win.window().with_winit_window(|ww| {
                                ww.set_maximized(!ww.is_maximized());
                            });
                        }
                    });

                    w.on_select_monitor(|idx| push_ui_event(SlintUiEvent::HubSelectMonitor(idx)));
                    w.on_select_desktop(|id| {
                        push_ui_event(SlintUiEvent::HubSelectDesktop(id.to_string()));
                    });
                    w.on_select_layout(|id| {
                        push_ui_event(SlintUiEvent::HubSelectLayout(id.to_string()));
                    });
                    w.on_open_template_editor(|id| {
                        push_ui_event(SlintUiEvent::HubOpenTemplateEditor(id.to_string()));
                    });
                    let w_ctx = w.as_weak();
                    w.on_open_custom_menu(move |id, card_idx| {
                        if let Some(win) = w_ctx.upgrade() {
                            win.set_context_menu_layout_id(id);
                            win.set_context_menu_card_index(card_idx);
                            win.set_context_menu_open(true);
                        }
                    });
                    w.on_custom_menu_action(|action, id| {
                        push_ui_event(SlintUiEvent::HubCustomMenuAction {
                            action: action.to_string(),
                            layout_id: id.to_string(),
                        });
                    });
                    w.on_open_create_modal(|| push_ui_event(SlintUiEvent::HubOpenCreateModal));
                    w.on_draft_preview_changed(|zc, ss, sp, hd| {
                        push_ui_event(SlintUiEvent::HubDraftPreviewChanged {
                            zone_count: zc,
                            show_spacing: ss,
                            spacing: sp,
                            highlight_distance: hd,
                        });
                    });

                    let w_save = w.as_weak();
                    w.on_modal_save(move || {
                        if let Some(win) = w_save.upgrade() {
                            push_ui_event(SlintUiEvent::HubModalSave {
                                name: win.get_draft_name().to_string(),
                                zone_count: win.get_draft_zone_count(),
                                show_spacing: win.get_draft_show_spacing(),
                                spacing: win.get_draft_spacing(),
                                highlight_distance: win.get_draft_highlight_distance(),
                                hotkey_index: win.get_draft_hotkey_index(),
                                default_horizontal: win.get_draft_default_horizontal(),
                                default_vertical: win.get_draft_default_vertical(),
                            });
                        }
                    });
                    w.on_modal_cancel(|| push_ui_event(SlintUiEvent::HubModalCancel));
                    w.on_modal_duplicate(|| push_ui_event(SlintUiEvent::HubModalDuplicate));
                    w.on_modal_delete(|| push_ui_event(SlintUiEvent::HubModalDelete));
                    w.on_modal_open_fullscreen_zones(|| {
                        push_ui_event(SlintUiEvent::HubModalOpenFullscreenZones);
                    });
                    w.on_create_confirm(|name, is_canvas| {
                        push_ui_event(SlintUiEvent::HubCreateConfirm {
                            name: name.to_string(),
                            is_canvas,
                        });
                    });
                    let w_cls = w.as_weak();
                    w.on_close_window(move || {
                        SLINT_WIN_POOL.with(|c| {
                            if let Ok(mut pool) = c.try_borrow_mut() {
                                pool.hub_visible = false;
                            }
                        });
                        if let Some(win) = w_cls.upgrade() {
                            let _ = win.hide();
                        }
                        push_ui_event(SlintUiEvent::HubClosed);
                    });
                    w.window().on_close_requested(|| {
                        SLINT_WIN_POOL.with(|c| {
                            if let Ok(mut pool) = c.try_borrow_mut() {
                                pool.hub_visible = false;
                            }
                        });
                        LAYOUT_HUB_PENDING_INIT.with(|c| {
                            if let Ok(mut st) = c.try_borrow_mut() {
                                st.needs_init = false;
                            }
                        });
                        push_ui_event(SlintUiEvent::HubClosed);
                        slint::CloseRequestResponse::HideWindow
                    });
                    let w_weak_ev = w.as_weak();
                    w.window().on_winit_window_event(move |_win, ev| {
                        match ev {
                            slint::winit_030::winit::event::WindowEvent::Resized(_)
                            | slint::winit_030::winit::event::WindowEvent::Moved(_)
                            | slint::winit_030::winit::event::WindowEvent::Focused(_)
                            | slint::winit_030::winit::event::WindowEvent::RedrawRequested => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_simple_window_hwnd_init(
                                        &win,
                                        &LAYOUT_HUB_PENDING_INIT,
                                        |p| p.hub_visible,
                                    );
                                }
                            }
                            _ => {}
                        }
                        slint::winit_030::EventResult::Propagate
                    });

                    SLINT_WIN_POOL.with(|c| {
                        c.borrow_mut().layout_hub = Some(w.clone_strong());
                    });
                    w
                }
                Err(e) => {
                    wk_warn!("slint", "ui_slint", "LayoutHubWindow::new failed: {}", e);
                    return;
                }
            },
        };

        apply_theme_to_component(&w, &state.theme);

            // 16 语种文案绑定
            let lang = state.theme.lang;
            w.set_txt_title(SharedString::from(lang.text(UiKey::HubTitle)));
            w.set_txt_templates(SharedString::from(lang.text(UiKey::HubTemplates)));
            w.set_txt_custom(SharedString::from(lang.text(UiKey::HubCustom)));
            w.set_txt_new_layout(SharedString::from(lang.text(UiKey::HubNewLayout)));
            w.set_txt_save(SharedString::from(lang.text(UiKey::HubSave)));
            w.set_txt_cancel(SharedString::from(lang.text(UiKey::HubCancel)));
            w.set_txt_create(SharedString::from(lang.text(UiKey::HubCreate)));
            w.set_txt_edit(SharedString::from(lang.text(UiKey::HubEdit)));
            w.set_txt_edit_zones(SharedString::from(lang.text(UiKey::HubEditZones)));
            w.set_txt_duplicate(SharedString::from(lang.text(UiKey::HubDuplicate)));
            w.set_txt_delete(SharedString::from(lang.text(UiKey::HubDelete)));
            w.set_txt_zone_count(SharedString::from(lang.text(UiKey::HubZoneCount)));
            w.set_txt_zone_count_unit(SharedString::from(lang.text(UiKey::HubZoneCountUnit)));
            w.set_txt_spacing(SharedString::from(lang.text(UiKey::HubSpacing)));
            w.set_txt_pixels(SharedString::from(lang.text(UiKey::HubPixels)));
            w.set_txt_highlight_dist(SharedString::from(lang.text(UiKey::HubHighlightDist)));
            w.set_txt_default_horiz(SharedString::from(lang.text(UiKey::HubDefaultHoriz)));
            w.set_txt_default_vert(SharedString::from(lang.text(UiKey::HubDefaultVert)));
            w.set_txt_layout_name(SharedString::from(lang.text(UiKey::HubLayoutName)));
            w.set_txt_layout_hotkey(SharedString::from(lang.text(UiKey::HubLayoutHotkey)));
            w.set_txt_grid_label(SharedString::from(lang.text(UiKey::HubGridLabel)));
            w.set_txt_grid_desc(SharedString::from(lang.text(UiKey::HubGridDesc)));
            w.set_txt_canvas_label(SharedString::from(lang.text(UiKey::HubCanvasLabel)));
            w.set_txt_canvas_desc(SharedString::from(lang.text(UiKey::HubCanvasDesc)));
            w.set_txt_no_custom(SharedString::from(lang.text(UiKey::HubNoCustom)));
            w.set_hotkey_options(ModelRc::new(VecModel::from(
                [
                    lang.text(UiKey::HubHotkeyNone),
                    "0",
                    "1",
                    "2",
                    "3",
                    "4",
                    "5",
                    "6",
                    "7",
                    "8",
                    "9",
                ]
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
            )));

            let mon_models: Vec<MonitorCardItem> = state
                .monitors
                .iter()
                .map(|m| MonitorCardItem {
                    index: m.index,
                    badge_num: SharedString::from(m.badge_num.as_str()),
                    resolution: SharedString::from(m.resolution.as_str()),
                    scale_text: SharedString::from(m.scale_text.as_str()),
                    friendly_name: SharedString::from(m.friendly_name.as_str()),
                    selected: m.selected,
                })
                .collect();
            w.set_monitors(ModelRc::new(VecModel::from(mon_models)));

            let vd_models: Vec<VirtualDesktopPill> = state
                .desktops
                .iter()
                .map(|d| VirtualDesktopPill {
                    id: SharedString::from(d.id.as_str()),
                    label: SharedString::from(d.label.as_str()),
                    active: d.active,
                })
                .collect();
            w.set_desktops(ModelRc::new(VecModel::from(vd_models)));

            let map_card = |c: &LayoutCardData| LayoutCardItem {
                id: SharedString::from(c.id.as_str()),
                name: SharedString::from(c.name.as_str()),
                is_builtin: c.is_builtin,
                is_no_layout: c.is_no_layout,
                is_layered: c.is_layered,
                is_active: c.is_active,
                hotkey_badge: SharedString::from(c.hotkey_badge.as_str()),
                thumbs: make_thumbs_model(&c.thumbs),
            };
            w.set_template_layouts(ModelRc::new(VecModel::from(
                state.template_layouts.iter().map(map_card).collect::<Vec<_>>(),
            )));
            w.set_custom_layouts(ModelRc::new(VecModel::from(
                state.custom_layouts.iter().map(map_card).collect::<Vec<_>>(),
            )));

            w.set_modal_mode(state.modal_mode);
            w.set_modal_title(SharedString::from(state.modal_title.as_str()));
            w.set_draft_layout_id(SharedString::from(state.draft_layout_id.as_str()));
            w.set_draft_name(SharedString::from(state.draft_name.as_str()));
            w.set_draft_zone_count(state.draft_zone_count);
            w.set_draft_show_spacing(state.draft_show_spacing);
            w.set_draft_spacing(state.draft_spacing);
            w.set_draft_highlight_distance(state.draft_highlight_distance);
            w.set_draft_hotkey_index(state.draft_hotkey_index);
            w.set_draft_default_horizontal(state.draft_default_horizontal);
            w.set_draft_default_vertical(state.draft_default_vertical);
            w.set_draft_create_canvas(state.draft_create_canvas);
            w.set_draft_is_layered(state.draft_is_layered);
            w.set_draft_thumbs(make_thumbs_model(&state.draft_thumbs));

            if state.reposition_window {
                SLINT_WIN_POOL.with(|c| {
                    c.borrow_mut().hub_visible = true;
                });
                let r = state.window_rect;
                let rw = r.width().max(760) as u32;
                let rh = r.height().max(480) as u32;
                LAYOUT_HUB_PENDING_INIT.with(|c| {
                    *c.borrow_mut() = SimpleWindowPendingInit {
                        needs_init: true,
                        rect: r,
                        min_w: 760,
                        min_h: 480,
                        dark: state.theme.dark,
                        tool_window: false,
                        no_activate: false,
                        topmost: true,
                        focus_foreground: true,
                        radius_dip: 8,
                    };
                });
                w.window().set_size(slint::PhysicalSize::new(rw, rh));
                w.window()
                    .set_position(slint::PhysicalPosition::new(r.left, r.top));
                let _ = w.show();
                if !finalize_simple_window_hwnd_init(&w, &LAYOUT_HUB_PENDING_INIT, |p| p.hub_visible) {
                    let w_weak_defer = w.as_weak();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(win) = w_weak_defer.upgrade() {
                            let _ = finalize_simple_window_hwnd_init(
                                &win,
                                &LAYOUT_HUB_PENDING_INIT,
                                |p| p.hub_visible,
                            );
                        }
                    });
                }
            } else {
                let _ = finalize_simple_window_hwnd_init(&w, &LAYOUT_HUB_PENDING_INIT, |p| p.hub_visible);
                let is_max = extract_win32_hwnd(w.window())
                    .map(|h| unsafe { IsZoomed(h).as_bool() })
                    .unwrap_or(false);
                apply_slint_win32_chrome(w.window(), state.theme.dark, false, false, true, is_max, 8);
            }
    });
    true
}

pub fn hide_layout_hub() {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        LAYOUT_HUB_PENDING_INIT.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        let win = SLINT_WIN_POOL.with(|c| {
            let mut pool = c.borrow_mut();
            pool.hub_visible = false;
            pool.layout_hub.as_ref().map(|w| w.clone_strong())
        });
        if let Some(w) = win {
            w.set_context_menu_open(false);
            w.set_modal_mode(0);
            let _ = w.hide();
            // 隐藏瞬间立即清空布局/显示器/虚拟桌面模型，避免内存残留
            w.set_template_layouts(ModelRc::default());
            w.set_custom_layouts(ModelRc::default());
            w.set_monitors(ModelRc::default());
            w.set_desktops(ModelRc::default());
            w.set_draft_thumbs(ModelRc::default());
        }
    });
}

pub fn raise_layout_hub_above_preview() {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        let win = SLINT_WIN_POOL.with(|c| c.borrow().layout_hub.as_ref().map(|w| w.clone_strong()));
        if let Some(w) = win {
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    });
}

pub fn show_or_update_workspace_capture(state: WorkspaceCaptureViewState) -> bool {
    if !ensure_slint_thread() {
        return false;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let existing = SLINT_WIN_POOL.with(|c| c.borrow().workspace_capture.as_ref().map(|w| w.clone_strong()));
        let w = match existing {
            Some(win) => win,
            None => {
                let _create_hints_guard = WindowCreateHintsGuard::enter(QuickSwitchCreateWindowHints {
                    active: true,
                    skip_taskbar: true,
                });
                match WorkspaceCaptureWindow::new() {
                Ok(w) => {
                    let w_drag = w.as_weak();
                    w.on_drag_window_requested(move || {
                        if let Some(win) = w_drag.upgrade() {
                            win.window().with_winit_window(|ww| {
                                let _ = ww.drag_window();
                            });
                        }
                    });
                    w.on_capture_clicked(|| push_ui_event(SlintUiEvent::CaptureConfirm));
                    w.on_cancel_clicked(|| push_ui_event(SlintUiEvent::CaptureCancel));
                    w.window().on_close_requested(|| {
                        SLINT_WIN_POOL.with(|c| {
                            if let Ok(mut pool) = c.try_borrow_mut() {
                                pool.cap_visible = false;
                            }
                        });
                        WS_CAP_PENDING_INIT.with(|c| {
                            if let Ok(mut st) = c.try_borrow_mut() {
                                st.needs_init = false;
                            }
                        });
                        push_ui_event(SlintUiEvent::CaptureCancel);
                        slint::CloseRequestResponse::HideWindow
                    });
                    let w_weak_ev = w.as_weak();
                    w.window().on_winit_window_event(move |_win, ev| {
                        match ev {
                            slint::winit_030::winit::event::WindowEvent::Resized(_)
                            | slint::winit_030::winit::event::WindowEvent::Moved(_)
                            | slint::winit_030::winit::event::WindowEvent::Focused(_)
                            | slint::winit_030::winit::event::WindowEvent::RedrawRequested => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_simple_window_hwnd_init(
                                        &win,
                                        &WS_CAP_PENDING_INIT,
                                        |p| p.cap_visible,
                                    );
                                }
                            }
                            _ => {}
                        }
                        slint::winit_030::EventResult::Propagate
                    });
                    SLINT_WIN_POOL.with(|c| {
                        c.borrow_mut().workspace_capture = Some(w.clone_strong());
                    });
                    w
                }
                Err(_) => return,
                }
            }
        };
        apply_theme_to_component(&w, &state.theme);
        w.set_busy(state.busy);
        let lang = state.theme.lang;
        w.set_txt_title(SharedString::from(lang.text(UiKey::CapTitle)));
        w.set_txt_hint(SharedString::from(lang.cap_hint(state.detected_windows)));
        w.set_txt_capture(SharedString::from(lang.text(UiKey::CapBtnCapture)));
        w.set_txt_cancel(SharedString::from(lang.text(UiKey::HubCancel)));

        SLINT_WIN_POOL.with(|c| {
            c.borrow_mut().cap_visible = true;
        });
        let r = state.window_rect;
        WS_CAP_PENDING_INIT.with(|c| {
            *c.borrow_mut() = SimpleWindowPendingInit {
                needs_init: true,
                rect: r,
                min_w: 340,
                min_h: 140,
                dark: state.theme.dark,
                tool_window: true,
                no_activate: false,
                topmost: true,
                focus_foreground: true,
                radius_dip: 8,
            };
        });
        w.window().set_size(slint::PhysicalSize::new(
            r.width().max(340) as u32,
            r.height().max(140) as u32,
        ));
        w.window()
            .set_position(slint::PhysicalPosition::new(r.left, r.top));
        let _ = w.show();
        if !finalize_simple_window_hwnd_init(&w, &WS_CAP_PENDING_INIT, |p| p.cap_visible) {
            let w_weak_defer = w.as_weak();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = w_weak_defer.upgrade() {
                    let _ = finalize_simple_window_hwnd_init(
                        &win,
                        &WS_CAP_PENDING_INIT,
                        |p| p.cap_visible,
                    );
                }
            });
        }
    });
    true
}

pub fn hide_workspace_capture() {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        WS_CAP_PENDING_INIT.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        let win = SLINT_WIN_POOL.with(|c| {
            let mut pool = c.borrow_mut();
            pool.cap_visible = false;
            pool.workspace_capture.as_ref().map(|w| w.clone_strong())
        });
        if let Some(w) = win {
            let _ = w.hide();
        }
    });
}

pub fn show_or_update_workspace_progress(state: WorkspaceProgressViewState) {
    if !ensure_slint_thread() {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let existing = SLINT_WIN_POOL.with(|c| c.borrow().workspace_progress.as_ref().map(|w| w.clone_strong()));
        let w = match existing {
            Some(win) => win,
            None => {
                let _create_hints_guard = WindowCreateHintsGuard::enter(QuickSwitchCreateWindowHints {
                    active: false,
                    skip_taskbar: true,
                });
                match WorkspaceProgressWindow::new() {
                Ok(w) => {
                    let w_weak_ev = w.as_weak();
                    w.window().on_winit_window_event(move |_win, ev| {
                        match ev {
                            slint::winit_030::winit::event::WindowEvent::Resized(_)
                            | slint::winit_030::winit::event::WindowEvent::Moved(_)
                            | slint::winit_030::winit::event::WindowEvent::Focused(_)
                            | slint::winit_030::winit::event::WindowEvent::RedrawRequested => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_simple_window_hwnd_init(
                                        &win,
                                        &WS_PROG_PENDING_INIT,
                                        |p| p.prog_visible,
                                    );
                                }
                            }
                            _ => {}
                        }
                        slint::winit_030::EventResult::Propagate
                    });
                    SLINT_WIN_POOL.with(|c| {
                        c.borrow_mut().workspace_progress = Some(w.clone_strong());
                    });
                    w
                }
                Err(_) => return,
                }
            }
        };
        apply_theme_to_component(&w, &state.theme);
        w.set_workspace_name(SharedString::from(state.workspace_name.as_str()));
        w.set_status_text(SharedString::from(state.status_text.as_str()));
        w.set_progress(state.progress.clamp(0.0, 1.0));
        SLINT_WIN_POOL.with(|c| {
            c.borrow_mut().prog_visible = true;
        });
        let r = state.window_rect;
        WS_PROG_PENDING_INIT.with(|c| {
            *c.borrow_mut() = SimpleWindowPendingInit {
                needs_init: true,
                rect: r,
                min_w: 300,
                min_h: 76,
                dark: state.theme.dark,
                tool_window: true,
                no_activate: true,
                topmost: true,
                focus_foreground: false,
                radius_dip: 8,
            };
        });
        w.window().set_size(slint::PhysicalSize::new(
            r.width().max(300) as u32,
            r.height().max(76) as u32,
        ));
        w.window()
            .set_position(slint::PhysicalPosition::new(r.left, r.top));
        let _ = w.show();
        if !finalize_simple_window_hwnd_init(&w, &WS_PROG_PENDING_INIT, |p| p.prog_visible) {
            let w_weak_defer = w.as_weak();
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(win) = w_weak_defer.upgrade() {
                    let _ = finalize_simple_window_hwnd_init(
                        &win,
                        &WS_PROG_PENDING_INIT,
                        |p| p.prog_visible,
                    );
                }
            });
        }
    });
}

pub fn hide_workspace_progress() {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        WS_PROG_PENDING_INIT.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        let win = SLINT_WIN_POOL.with(|c| {
            let mut pool = c.borrow_mut();
            pool.prog_visible = false;
            pool.workspace_progress.as_ref().map(|w| w.clone_strong())
        });
        if let Some(w) = win {
            let _ = w.hide();
        }
    });
}

#[derive(Default)]
struct WsHubPendingInit {
    needs_init: bool,
    rect: RectI,
    dark: bool,
    pinned: bool,
    maximized: bool,
}

thread_local! {
    static WS_HUB_PENDING_INIT: RefCell<WsHubPendingInit> = RefCell::new(WsHubPendingInit::default());
}

fn report_ws_hub_bounds(win: &WorkspaceHubWindow, dark: bool) {
    let mut info: Option<(RectI, f32, bool)> = None;
    let user_scale = clamp_user_ui_scale(win.global::<ThemeTokens>().get_ui_scale());
    let scale = (win.window().scale_factor().max(1.0) * user_scale)
        .clamp(MIN_USER_UI_SCALE, MAX_EFFECTIVE_UI_SCALE);
    win.window().with_winit_window(|ww| {
        let maximized = ww.is_maximized();
        let sz = ww.inner_size();
        if sz.width >= 360 && sz.height >= 260 {
            let pos = ww.outer_position().unwrap_or(PhysicalPosition::new(0, 0));
            info = Some((
                RectI::from_xywh(pos.x, pos.y, sz.width as i32, sz.height as i32),
                scale,
                maximized,
            ));
        }
    });
    if let Some((rect, scale_f, maximized)) = info {
        win.set_is_maximized(maximized);
        if let Some(hwnd) = extract_win32_hwnd(win.window()) {
            let radius_px = if maximized {
                0
            } else {
                scaled_radius_px_for_hwnd(hwnd, 8)
            };
            apply_cross_os_popup_chrome(hwnd, dark, rect.width(), rect.height(), radius_px);
        }
        push_ui_event(SlintUiEvent::WsHubBoundsChanged {
            rect,
            scale: scale_f,
            maximized,
        });
    }
}

fn finalize_ws_hub_hwnd_init_if_pending(w: &WorkspaceHubWindow) -> bool {
    let is_visible = SLINT_WIN_POOL.with(|c| c.borrow().ws_hub_visible);
    if !is_visible {
        WS_HUB_PENDING_INIT.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        return false;
    }
    let (needs_init, r, dark, _pinned, maximized) = WS_HUB_PENDING_INIT.with(|c| {
        let st = c.borrow();
        (st.needs_init, st.rect, st.dark, st.pinned, st.maximized)
    });
    if !needs_init {
        return false;
    }
    let Some(hwnd) = extract_win32_hwnd(w.window()) else {
        return false;
    };
    WS_HUB_PENDING_INIT.with(|c| {
        c.borrow_mut().needs_init = false;
    });

    let rw = r.width().max(560) as u32;
    let rh = r.height().max(400) as u32;
    w.window().set_size(slint::PhysicalSize::new(rw, rh));
    w.window()
        .set_position(slint::PhysicalPosition::new(r.left, r.top));
    w.window().with_winit_window(|ww| {
        ww.set_min_inner_size(Some(LogicalSize::new(560.0_f64, 400.0_f64)));
        ww.set_resizable(true);
        if maximized {
            ww.set_maximized(true);
        } else {
            ww.set_maximized(false);
            let _ = ww.request_inner_size(PhysicalSize::new(rw, rh));
            ww.set_outer_position(PhysicalPosition::new(r.left, r.top));
        }
    });
    apply_slint_win32_chrome(w.window(), dark, true, false, true, maximized, 8);
    ensure_slint_host_subclass(hwnd);
    if !maximized {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                r.left,
                r.top,
                rw as i32,
                rh as i32,
                windows::Win32::UI::WindowsAndMessaging::SET_WINDOW_POS_FLAGS(0),
            );
        }
    }
    // WorkspaceHub 打开时允许在物理 Alt 已释放条件下启用安全掩码破锁，彻底打通 Win11 热重开 ForegroundLock
    let _ = crate::core::win_utils::force_foreground_window_ex(hwnd, true);
    w.invoke_focus_input();
    w.invoke_ensure_selected_visible();
    true
}

/// 在单行连续启动期间保持工作区面板位于最前端，并按需在光标仍位于面板内时将键盘焦点温和拉回
pub fn keep_workspace_hub_on_top(reclaim_focus_if_cursor_inside: bool) {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        let win = SLINT_WIN_POOL.with(|c| {
            let pool = c.borrow();
            if pool.ws_hub_visible {
                pool.workspace_hub.as_ref().map(|w| w.clone_strong())
            } else {
                None
            }
        });
        let Some(w) = win else {
            return;
        };
        let Some(hwnd) = extract_win32_hwnd(w.window()) else {
            return;
        };
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        if reclaim_focus_if_cursor_inside {
            let mut pt = POINT::default();
            let mut rc = RECT::default();
            let cursor_inside = unsafe {
                GetCursorPos(&mut pt).is_ok()
                    && GetWindowRect(hwnd, &mut rc).is_ok()
                    && pt.x >= rc.left
                    && pt.x <= rc.right
                    && pt.y >= rc.top
                    && pt.y <= rc.bottom
            };
            if cursor_inside {
                force_foreground_window(hwnd);
                w.invoke_focus_input();
            }
        }
    });
}

pub fn show_or_update_workspace_hub(state: WorkspaceHubViewState) -> bool {
    if !ensure_slint_thread() {
        return false;
    }
    if let Err(e) = slint::invoke_from_event_loop(move || {
        let existing =
            SLINT_WIN_POOL.with(|c| c.borrow().workspace_hub.as_ref().map(|w| w.clone_strong()));
        let mut newly_created = false;
        let w = match existing {
            Some(win) => win,
            None => {
                let _create_hints_guard = WindowCreateHintsGuard::enter(QuickSwitchCreateWindowHints {
                    active: true,
                    skip_taskbar: true,
                });
                match WorkspaceHubWindow::new() {
                Ok(w) => {
                    newly_created = true;
                    let w_drag = w.as_weak();
                    w.on_drag_move_requested(move || {
                        if let Some(win) = w_drag.upgrade() {
                            win.window().with_winit_window(|ww| {
                                let _ = ww.drag_window();
                            });
                            let dark = WS_HUB_PENDING_INIT.with(|c| c.borrow().dark);
                            report_ws_hub_bounds(&win, dark);
                        }
                    });
                    let w_resize = w.as_weak();
                    w.on_drag_resize_requested(move |code| {
                        if let Some(win) = w_resize.upgrade() {
                            let dir = resize_direction_from_code(code);
                            win.window().with_winit_window(|ww| {
                                if !ww.is_maximized() {
                                    let _ = ww.drag_resize_window(dir);
                                }
                            });
                            let dark = WS_HUB_PENDING_INIT.with(|c| c.borrow().dark);
                            report_ws_hub_bounds(&win, dark);
                        }
                    });
                    w.on_toggle_pin_requested(|| {
                        push_ui_event(SlintUiEvent::WsHubTogglePin);
                    });
                    let w_max = w.as_weak();
                    w.on_toggle_maximize_requested(move || {
                        if let Some(win) = w_max.upgrade() {
                            win.window().with_winit_window(|ww| {
                                ww.set_maximized(!ww.is_maximized());
                            });
                            let dark = WS_HUB_PENDING_INIT.with(|c| c.borrow().dark);
                            report_ws_hub_bounds(&win, dark);
                        }
                    });
                    w.on_select_tab(|id| {
                        push_ui_event(SlintUiEvent::WsHubSelectTab(id.to_string()));
                    });
                    w.on_select_row(|idx| push_ui_event(SlintUiEvent::WsHubSelectRow(idx)));
                    w.on_activate_row(|idx, mode| {
                        push_ui_event(SlintUiEvent::WsHubActivateRow {
                            index: idx,
                            mode: mode.to_string(),
                        });
                    });
                    w.on_launch_workspace(|id| {
                        push_ui_event(SlintUiEvent::WsHubLaunchWorkspace(id.to_string()));
                    });
                    w.on_filter_changed(|txt| {
                        push_ui_event(SlintUiEvent::WsHubFilterChanged(txt.to_string()));
                    });
                    w.on_clear_filter(|| push_ui_event(SlintUiEvent::WsHubClearFilter));
                    w.on_key_command(|key, alt, ctrl, shift| {
                        push_ui_event(SlintUiEvent::WsHubKeyCommand {
                            key: key.to_string(),
                            alt,
                            ctrl,
                            shift,
                        });
                    });
                    w.on_request_capture(|| push_ui_event(SlintUiEvent::WsHubRequestCapture));
                    w.on_request_manage(|| push_ui_event(SlintUiEvent::WsHubRequestManage));
                    w.on_dismiss_requested(|| push_ui_event(SlintUiEvent::WsHubDismissed));
                    w.window().on_close_requested(|| {
                        SLINT_WIN_POOL.with(|c| {
                            if let Ok(mut pool) = c.try_borrow_mut() {
                                pool.ws_hub_visible = false;
                            }
                        });
                        push_ui_event(SlintUiEvent::WsHubDismissed);
                        slint::CloseRequestResponse::HideWindow
                    });

                    let w_weak_ev = w.as_weak();
                    w.window().on_winit_window_event(move |_win, ev| {
                        match ev {
                            slint::winit_030::winit::event::WindowEvent::Focused(false) => {
                                let visible = SLINT_WIN_POOL.with(|c| {
                                    c.try_borrow().map(|p| p.ws_hub_visible).unwrap_or(false)
                                });
                                if visible {
                                    // 交由 WorkspaceHubManager 结合置顶态与连续启动护盾期统一裁决，绝不误关！
                                    push_ui_event(SlintUiEvent::WsHubFocusLost);
                                }
                            }
                            slint::winit_030::winit::event::WindowEvent::Resized(_) => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_ws_hub_hwnd_init_if_pending(&win);
                                    let visible = SLINT_WIN_POOL.with(|c| {
                                        c.try_borrow().map(|p| p.ws_hub_visible).unwrap_or(false)
                                    });
                                    if visible {
                                        let dark = WS_HUB_PENDING_INIT
                                            .with(|c| c.try_borrow().map(|s| s.dark).unwrap_or(false));
                                        report_ws_hub_bounds(&win, dark);
                                    }
                                }
                            }
                            slint::winit_030::winit::event::WindowEvent::Focused(true)
                            | slint::winit_030::winit::event::WindowEvent::RedrawRequested => {
                                if let Some(win) = w_weak_ev.upgrade() {
                                    let _ = finalize_ws_hub_hwnd_init_if_pending(&win);
                                }
                            }
                            _ => {}
                        }
                        slint::winit_030::EventResult::Propagate
                    });

                    SLINT_WIN_POOL.with(|c| {
                        c.borrow_mut().workspace_hub = Some(w.clone_strong());
                    });
                    w
                }
                Err(e) => {
                    wk_warn!("slint", "ui_slint", "WorkspaceHubWindow::new failed: {}", e);
                    return;
                }
            }
            }
        };

        apply_theme_to_component(&w, &state.theme);
        WS_HUB_PENDING_INIT.with(|c| {
            let mut st = c.borrow_mut();
            st.dark = state.theme.dark;
            st.pinned = state.pinned;
            st.maximized = state.maximized;
        });

        let lang = state.theme.lang;
        w.set_txt_title(SharedString::from(lang.text(UiKey::WsHubTitle)));
        w.set_txt_pinned_badge(SharedString::from(lang.text(UiKey::WsHubPinnedBadge)));
        w.set_txt_search_placeholder(SharedString::from(
            lang.text(UiKey::WsHubSearchPlaceholder),
        ));
        w.set_txt_launch_all(SharedString::from(lang.text(UiKey::WsHubLaunchAll)));
        w.set_txt_capture(SharedString::from(lang.text(UiKey::WsHubCapture)));
        w.set_txt_manage(SharedString::from(lang.text(UiKey::WsHubManage)));
        w.set_txt_open_item(SharedString::from(lang.text(UiKey::WsHubOpenItem)));
        w.set_txt_jump_item(SharedString::from(lang.text(UiKey::WsHubJumpItem)));
        w.set_txt_terminal_tip(SharedString::from(lang.text(UiKey::WsHubTerminalTip)));
        w.set_txt_copy_tip(SharedString::from(lang.text(UiKey::WsHubCopyTip)));
        w.set_txt_empty_title(SharedString::from(lang.text(UiKey::WsHubEmptyTitle)));
        w.set_txt_empty_desc(SharedString::from(lang.text(UiKey::WsHubEmptyDesc)));
        w.set_txt_no_match(SharedString::from(lang.text(UiKey::WsHubNoMatch)));
        w.set_txt_footer_hint(SharedString::from(lang.text(UiKey::WsHubFooterHint)));

        let rebuild_items = newly_created || state.items_changed;
        if rebuild_items {

            let tab_models: Vec<WorkspaceHubTabItem> = state
                .tabs
                .iter()
                .map(|t| WorkspaceHubTabItem {
                    id: SharedString::from(t.id.as_str()),
                    label: SharedString::from(t.label.as_str()),
                    count: t.count,
                    selected: t.selected,
                })
                .collect();
            w.set_tabs(ModelRc::new(VecModel::from(tab_models)));

            let rows: Vec<WorkspaceHubRowItem> = state
                .items
                .iter()
                .map(|item| {
                    let (icon, has_icon) = rgba_to_slint_image(&item.icon_rgba);
                    WorkspaceHubRowItem {
                        index: item.index,
                        workspace_id: SharedString::from(item.workspace_id.as_str()),
                        workspace_name: SharedString::from(item.workspace_name.as_str()),
                        app_index: item.app_index,
                        title: SharedString::from(item.title.as_str()),
                        subtitle: SharedString::from(item.subtitle.as_str()),
                        kind_badge: SharedString::from(item.kind_badge.as_str()),
                        number_label: SharedString::from(item.number_label.as_str()),
                        icon,
                        has_icon,
                        is_folder: item.is_folder,
                        has_directory: item.has_directory,
                        is_running: item.is_running,
                    }
                })
                .collect();
            w.set_items(ModelRc::new(VecModel::from(rows)));
        }

        w.set_has_any_workspaces(state.has_any_workspaces);
        w.set_selected_index(state.selected_index);
        w.set_active_workspace_id(SharedString::from(state.active_workspace_id.as_str()));
        w.set_active_workspace_name(SharedString::from(state.active_workspace_name.as_str()));
        w.set_active_workspace_count(state.active_workspace_count);
        if w.get_filter_text().as_str() != state.filter_text.as_str() {
            w.set_filter_text(SharedString::from(state.filter_text.as_str()));
        }
        w.set_is_dialog_context(state.is_dialog_context);
        w.set_dialog_banner_text(SharedString::from(state.dialog_banner_text.as_str()));
        w.set_is_pinned(state.pinned);
        w.set_is_maximized(state.maximized);
        w.set_status_toast(SharedString::from(state.status_toast.as_str()));

        if state.reposition_window {
            SLINT_WIN_POOL.with(|c| {
                c.borrow_mut().ws_hub_visible = true;
            });
            let r = state.window_rect;
            let rw = r.width().max(560) as u32;
            let rh = r.height().max(400) as u32;
            WS_HUB_PENDING_INIT.with(|c| {
                let mut st = c.borrow_mut();
                st.needs_init = true;
                st.rect = r;
                st.dark = state.theme.dark;
                st.pinned = state.pinned;
                st.maximized = state.maximized;
            });
            w.window().set_size(slint::PhysicalSize::new(rw, rh));
            w.window()
                .set_position(slint::PhysicalPosition::new(r.left, r.top));
            if let Err(e) = w.show() {
                wk_warn!("slint", "ui_slint", "WorkspaceHubWindow::show failed: {}", e);
            }
            if !finalize_ws_hub_hwnd_init_if_pending(&w) {
                let w_weak_defer = w.as_weak();
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(win) = w_weak_defer.upgrade() {
                        let _ = finalize_ws_hub_hwnd_init_if_pending(&win);
                    }
                });
            }
        } else {
            let _ = finalize_ws_hub_hwnd_init_if_pending(&w);
            if let Some(hwnd) = extract_win32_hwnd(w.window()) {
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
            if rebuild_items {
                w.invoke_ensure_selected_visible();
            }
        }
    }) {
        wk_warn!(
            "slint",
            "ui_slint",
            "invoke_from_event_loop failed for WorkspaceHub: {}",
            e
        );
        return false;
    }
    true
}

pub fn hide_workspace_hub_and_restore(restore_hwnd_raw: isize) {
    if !SLINT_STARTED.load(Ordering::Acquire) {
        if restore_hwnd_raw != 0 {
            let _ = crate::core::win_utils::activate_window_or_popup(HWND(
                restore_hwnd_raw as *mut c_void,
            ));
        }
        return;
    }
    let _ = slint::invoke_from_event_loop(move || {
        WS_HUB_PENDING_INIT.with(|c| {
            if let Ok(mut st) = c.try_borrow_mut() {
                st.needs_init = false;
            }
        });
        let win = SLINT_WIN_POOL.with(|c| {
            let mut pool = c.borrow_mut();
            pool.ws_hub_visible = false;
            pool.workspace_hub.as_ref().map(|w| w.clone_strong())
        });
        let target = if restore_hwnd_raw != 0 {
            Some(HWND(restore_hwnd_raw as *mut c_void))
        } else {
            None
        };
        if let Some(ref w) = win {
            if let Some(hub_hwnd) = extract_win32_hwnd(w.window()) {
                if target.is_some() {
                    unsafe {
                        let _ = SetWindowPos(
                            hub_hwnd,
                            HWND_NOTOPMOST,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }
        if let Some(tgt) = target {
            let _ = crate::core::win_utils::activate_window_or_popup(tgt);
        }
        if let Some(w) = win {
            let _ = w.hide();
            // 隐藏瞬间立即清空所有 RGBA8 图标 SharedPixelBuffer 与模型，零堆内存残留
            w.set_items(ModelRc::default());
            w.set_tabs(ModelRc::default());
            w.set_filter_text(SharedString::default());
        }
    });
}

/// 冷态深度内存回收：在 Slint UI 线程中彻底 Drop 所有当前不可见的窗口实例，
/// 释放 16~32MB 软件渲染大帧缓冲并立即收缩进程物理工作集至 ~1~2MB。
pub fn purge_idle_windows() {
    if !SLINT_STARTED.load(Ordering::Acquire) || SLINT_SHUTTING_DOWN.load(Ordering::Acquire) {
        return;
    }
    let _ = slint::invoke_from_event_loop(|| {
        let can_purge_qs = SLINT_WIN_POOL.with(|c| {
            let pool = c.borrow();
            pool.quick_switch
                .as_ref()
                .map(|w| !pool.qs_visible && !w.window().is_visible())
                .unwrap_or(false)
        });
        if can_purge_qs {
            QS_THUMB_STATE.with(|c| {
                if let Ok(mut ts) = c.try_borrow_mut() {
                    ts.unregister_thumb();
                }
            });
        }

        let mut purged_count = 0usize;
        let mut dropped_qs: Option<QuickSwitchWindow> = None;
        let mut dropped_hub: Option<LayoutHubWindow> = None;
        let mut dropped_cap: Option<WorkspaceCaptureWindow> = None;
        let mut dropped_prog: Option<WorkspaceProgressWindow> = None;
        let mut dropped_ws_hub: Option<WorkspaceHubWindow> = None;

        SLINT_WIN_POOL.with(|c| {
            let mut pool = c.borrow_mut();
            if pool
                .quick_switch
                .as_ref()
                .map(|w| !pool.qs_visible && !w.window().is_visible())
                .unwrap_or(false)
            {
                dropped_qs = pool.quick_switch.take();
                purged_count += 1;
            }
            if pool
                .layout_hub
                .as_ref()
                .map(|w| !pool.hub_visible && !w.window().is_visible())
                .unwrap_or(false)
            {
                dropped_hub = pool.layout_hub.take();
                purged_count += 1;
            }
            if pool
                .workspace_capture
                .as_ref()
                .map(|w| !pool.cap_visible && !w.window().is_visible())
                .unwrap_or(false)
            {
                dropped_cap = pool.workspace_capture.take();
                purged_count += 1;
            }
            if pool
                .workspace_progress
                .as_ref()
                .map(|w| !pool.prog_visible && !w.window().is_visible())
                .unwrap_or(false)
            {
                dropped_prog = pool.workspace_progress.take();
                purged_count += 1;
            }
            if pool
                .workspace_hub
                .as_ref()
                .map(|w| !pool.ws_hub_visible && !w.window().is_visible())
                .unwrap_or(false)
            {
                dropped_ws_hub = pool.workspace_hub.take();
                purged_count += 1;
            }
        });

        // 脱离 RefCell 借用后再彻底 Drop 窗口实例，释放 winit/softbuffer 大帧缓冲
        drop(dropped_qs);
        drop(dropped_hub);
        drop(dropped_cap);
        drop(dropped_prog);
        drop(dropped_ws_hub);

        if purged_count > 0 {
            wk_info!(
                "slint",
                "ui_slint",
                "purged {} idle Slint window(s) and released software framebuffers",
                purged_count
            );
            crate::core::win_utils::trim_working_set_cold_path();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

    #[test]
    fn rasterizes_antialiased_open_and_closed_grab_hand_cursors() {
        for (dim, grabbing) in [(32u32, false), (32u32, true), (48u32, false), (48u32, true)] {
            let bgra = rasterize_hand_cursor_bgra(dim, grabbing);
            assert_eq!(bgra.len(), (dim as usize) * (dim as usize) * 4);

            // 四角必须完全透明（防止背景黑框）
            for (cx, cy) in [(0, 0), (dim - 1, 0), (0, dim - 1), (dim - 1, dim - 1)] {
                let idx = ((cy * dim + cx) as usize) * 4;
                assert_eq!(bgra[idx + 3], 0, "corner ({cx},{cy}) must be transparent");
            }

            let mut white_fill_px = 0usize;
            let mut dark_stroke_px = 0usize;
            for px in bgra.chunks_exact(4) {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                if a >= 220 && r >= 230 && g >= 230 && b >= 230 {
                    white_fill_px += 1;
                } else if a >= 180 && r <= 70 && g <= 70 && b <= 70 {
                    dark_stroke_px += 1;
                }
            }
            assert!(
                white_fill_px >= 25,
                "expected visible white palm pixels for dim={dim} grabbing={grabbing}, got {white_fill_px}"
            );
            assert!(
                dark_stroke_px >= 20,
                "expected crisp dark outline pixels for dim={dim} grabbing={grabbing}, got {dark_stroke_px}"
            );

            // 真机 GDI CreateIconIndirect 创建与销毁零句柄泄漏验证
            let raw = create_hand_hcursor_for_size(dim, grabbing);
            assert_ne!(raw, 0, "CreateIconIndirect failed for dim={dim} grabbing={grabbing}");
            unsafe {
                let destroyed = DestroyIcon(HICON(raw as *mut c_void)).is_ok();
                assert!(destroyed, "DestroyIcon should succeed cleanly");
            }
        }
    }

    #[test]
    fn quick_switch_session_gen_blocks_stale_show_and_protects_new_session() {
        let g1 = begin_quick_switch_session();
        assert!(g1 > 0);
        assert!(is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            g1
        ));

        // 模拟冷启动显窗未完即松手提交：g1 被立即作废，滞后的 show/finalize 必须被拦截
        invalidate_quick_switch_session(g1);
        let active_after_close = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
        assert_eq!(active_after_close, 0);
        assert!(!is_quick_switch_session_active(active_after_close, g1));
        assert!(should_hide_quick_switch_for_gen(active_after_close, g1));

        // 模拟旧 hide 还在排队时用户立刻开启了新一轮会话 g2：旧 g1 的 hide 绝不能隐藏新会话 g2
        let g2 = begin_quick_switch_session();
        assert!(g2 > g1);
        let active_g2 = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
        assert!(!is_quick_switch_session_active(active_g2, g1));
        assert!(is_quick_switch_session_active(active_g2, g2));
        assert!(!should_hide_quick_switch_for_gen(active_g2, g1));
        assert!(should_hide_quick_switch_for_gen(active_g2, g2));

        // 滞后的 invalidate(g1) 不得误作废更新会话 g2
        invalidate_quick_switch_session(g1);
        assert_eq!(QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire), g2);
        invalidate_quick_switch_session(g2);
        assert_eq!(QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire), 0);

        // 双态零抢焦策略：纯 Alt+Tab 导航态必须启用 WS_EX_NOACTIVATE，入搜/快捷键锁定态必须关闭以支持 IME 输入
        assert!(should_use_no_activate_for_quick_switch(false));
        assert!(!should_use_no_activate_for_quick_switch(true));

        // 冷创建原生窗口属性提示：导航态首秀必须 active=false (SW_SHOWNOACTIVATE) + skip_taskbar=true，
        // 且 RAII 守卫析构后自动归零绝不污染 LayoutHub/WorkspaceHub 等其他窗口创建。
        assert_eq!(
            resolve_quick_switch_create_window_hints(true),
            QuickSwitchCreateWindowHints {
                active: false,
                skip_taskbar: true,
            }
        );
        assert_eq!(
            resolve_quick_switch_create_window_hints(false),
            QuickSwitchCreateWindowHints {
                active: true,
                skip_taskbar: true,
            }
        );
        assert_eq!(PENDING_WINDOW_CREATE_HINTS.with(|c| c.get()), None);
        {
            let _guard = WindowCreateHintsGuard::enter(resolve_quick_switch_create_window_hints(true));
            assert_eq!(
                PENDING_WINDOW_CREATE_HINTS.with(|c| c.get()),
                Some(QuickSwitchCreateWindowHints {
                    active: false,
                    skip_taskbar: true,
                })
            );
        }
        assert_eq!(PENDING_WINDOW_CREATE_HINTS.with(|c| c.get()), None);
    }

    #[test]
    fn frameless_style_sanitizer_strips_caption_while_preserving_8way_resize() {
        use windows::Win32::UI::WindowsAndMessaging::{
            WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_THICKFRAME,
            WS_VISIBLE,
        };
        let winit_default = WS_CAPTION.0
            | WS_BORDER.0
            | WS_DLGFRAME.0
            | WS_SYSMENU.0
            | WS_THICKFRAME.0
            | WS_CLIPSIBLINGS.0
            | WS_CLIPCHILDREN.0
            | WS_MAXIMIZEBOX.0
            | WS_MINIMIZEBOX.0
            | WS_VISIBLE.0;
        let clean = strip_frameless_caption_style(winit_default);
        // 彻底剔除触发 Server 2019 / Win10 蓝条的标题栏与经典边框位
        assert_eq!(clean & WS_CAPTION.0, 0);
        assert_eq!(clean & WS_DLGFRAME.0, 0);
        assert_eq!(clean & WS_BORDER.0, 0);
        assert_eq!(clean & WS_SYSMENU.0, 0);
        // 100% 保留 8 向自由拖缩与裁剪位
        assert_ne!(clean & WS_THICKFRAME.0, 0);
        assert_ne!(clean & WS_CLIPSIBLINGS.0, 0);
        assert_ne!(clean & WS_CLIPCHILDREN.0, 0);
        assert_ne!(clean & WS_VISIBLE.0, 0);

        let winit_ex = WS_EX_WINDOWEDGE.0
            | WS_EX_DLGMODALFRAME.0
            | WS_EX_CLIENTEDGE.0
            | WS_EX_TOOLWINDOW.0
            | WS_EX_TOPMOST.0
            | WS_EX_NOACTIVATE.0;
        let clean_ex = strip_frameless_ex_style(winit_ex);
        assert_eq!(clean_ex & WS_EX_WINDOWEDGE.0, 0);
        assert_eq!(clean_ex & WS_EX_DLGMODALFRAME.0, 0);
        assert_eq!(clean_ex & WS_EX_CLIENTEDGE.0, 0);
        assert_ne!(clean_ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(clean_ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(clean_ex & WS_EX_NOACTIVATE.0, 0);

        // 全 5 个 Slint 窗口（QuickSwitch / LayoutHub / WorkspaceCapture / WorkspaceProgress / WorkspaceHub）
        // 必须全部挂载 on_winit_window_event 延迟 HWND 壳层初始化，杜绝冷启或 25s purge 后跳过子类化裸奔出蓝条！
        let src = include_str!("mod.rs");
        assert!(
            src.contains(".with_transparent(false)"),
            "window_kit must disable transparent attribute for all 5 opaque Slint windows"
        );
        assert!(
            src.contains(".with_undecorated_shadow(should_use_win11_hardware_corners())"),
            "window_kit must disable undecorated_shadow on Win10/Server/RDP"
        );
        let hook_count = src.matches(".on_winit_window_event(").count();
        assert!(
            hook_count >= 5,
            "all 5 Slint windows must wire on_winit_window_event deferred Win32 chrome init, found {hook_count}"
        );
    }
}
