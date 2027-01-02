//! P1 高权限第二引擎：五步确定性智能落点粘贴管线、三类终端粘贴分流与屏幕贴图跨 IL 无损剪贴板兜底 (`smart_drop_paste.rs`)。
//!
//! 职责边界（1:1 复刻 `main:ClipboardNativeDrag.cpp::dispatchSmartDropPasteAsync` 与 `main:PinOleDragDrop.h`）：
//! 1. 剪贴板第二引擎五步管线 (`schedule_smart_drop_paste_v2`)：
//!    - Step 1：轮询等待物理鼠标左键抬起（最多 8x8ms = 64ms）并确认待隐藏面板已完成让位；
//!    - Step 2：轻量 UIA 单行内联编辑探测（Arke/Files/OneCommander/VS Code F2 免单击保活）+
//!      未在前台时 3 级破前景锁激活 + 最多 190ms 轮询 + 28ms 消化 `WM_ACTIVATE` / `DragLeave`；
//!    - Step 3：非终端且非内联编辑时发送 `TAG_INTERNAL_MOUSE` 分步物理单击，Web 宿主沉降 110ms（原生 45ms，内联编辑 20ms）；
//!    - Step 4：二次防自粘守卫 + 二阶段真实侧别修饰键软释放（含 `0xFC` 消 Alt 菜单与 `notify_modifiers_soft_released`）+
//!      按 `TerminalPasteKind` 分流发送 `Ctrl+Shift+V` / `Shift+Insert` / `Ctrl+V`；
//!    - Step 5：若开启拖后保留/置顶，45ms 后无激活恢复剪贴板 `HWND_TOPMOST`；
//! 2. 屏幕贴图跨 IL 无损兜底 (`handle_pin_smart_drop_paste_fallback`)：
//!    - 承接 P3 `OverlayHost` 上报的 `pin.smartDropPasteFallback` 事件，在 High-IL P1 内完成：
//!      `InternalClipboardBypassGuard` 防历史污染 + 用户系统剪贴板全格式无损备份 + 写入临时文本或图片三格式
//!      (`PNG` + `CF_BITMAP` + 24bpp 白底 `CF_DIB`) + 隐私排除标记 + 五步聚焦点击粘贴 + 180ms 后校验序列号无损恢复。

use std::ffi::c_void;
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use serde_json::Value;
use t3k_clipboard::{ClipboardManager, ScopedClipboardSession, normalize_process_key};
use t3k_hooks::KeyboardHookEngine;
use t3k_hooks::constants::TAG_INTERNAL_KB;
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT, RECT};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, CUIAutomation8, IUIAutomation, IUIAutomation2, UIA_EditControlTypeId,
    UIA_ValueIsReadOnlyPropertyId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, SendInput, VIRTUAL_KEY, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GA_ROOT, GetAncestor, GetForegroundWindow,
    GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, HWND_TOPMOST, IsChild, IsWindow,
    IsWindowVisible, SM_SWAPBUTTON, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
};
use windows::core::Interface;

use crate::clipboard_win32::{
    CF_BITMAP, CF_DIB, CF_DIBV5, CF_HDROP, CF_TEXT, CF_UNICODETEXT, InternalClipboardBypassGuard,
    create_hbitmap_from_dib_24bpp, is_multiprocess_web_host_exe, png_bytes_to_dib_24bpp_white_bg,
    query_exe_path_for_hwnd, registered_formats, send_segmented_desktop_click,
};
use crate::clipboard_win32_focus::{
    ModifierKeySnapshot, activate_window_foreground, build_modifier_release_inputs,
    build_terminal_paste_only_inputs, is_clipboard_popup_hwnd, is_target_foreground_active,
    query_window_class_name_pub,
};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

const CF_OEMTEXT: u32 = 7;
const CF_LOCALE: u32 = 16;
const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;
const MAX_CLIPBOARD_BACKUP_BYTES_PER_FORMAT: usize = 32 * 1024 * 1024;
const INLINE_EDIT_PAD_DIP: f32 = 18.0;
const SINGLE_LINE_EDIT_MAX_HEIGHT_DIP: f32 = 110.0;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn GetClipboardSequenceNumber() -> u32;
    fn GetDpiForWindow(hwnd: *mut c_void) -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    fn GlobalSize(hMem: *mut c_void) -> usize;
}

#[cfg(windows)]
#[link(name = "gdi32")]
unsafe extern "system" {
    fn DeleteObject(ho: *mut c_void) -> i32;
}

/// 三类命令行终端粘贴热键分流枚举（与 `main:TerminalPasteKind` 及 P2 `nativeDragFinished.terminalKind` 1:1 对齐）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TerminalPasteKind {
    #[default]
    NotTerminal = 0,
    ModernCtrlShiftV = 1,
    LegacyCtrlV = 2,
    ShiftInsert = 3,
}

impl TerminalPasteKind {
    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::ModernCtrlShiftV,
            2 => Self::LegacyCtrlV,
            3 => Self::ShiftInsert,
            _ => Self::NotTerminal,
        }
    }

    #[inline]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    #[inline]
    pub const fn is_terminal(self) -> bool {
        !matches!(self, Self::NotTerminal)
    }
}

/// 纯函数：识别由命令行进程（如 `pwsh.exe` / `powershell.exe`）承载的独立 GUI 窗口类名，
/// 避免将 WinForms / WPF / 通用对话框误判为纯文本控制台终端而丢弃图片与文件多模态粘贴。
#[inline]
fn is_non_console_gui_window_class(root_class: &str) -> bool {
    let trimmed = root_class.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with("WindowsForms10.")
        || trimmed.starts_with("HwndWrapper[")
        || trimmed.eq_ignore_ascii_case("#32770")
}

/// 1:1 对齐 `main:classifyTerminalPasteTarget`：根据顶层窗口类名与可执行文件名分流三类终端粘贴快捷键
pub fn classify_terminal_paste_target(root_class: &str, exe_name_or_path: &str) -> TerminalPasteKind {
    if root_class.eq_ignore_ascii_case("CASCADIA_HOSTING_WINDOW_CLASS")
        || root_class.eq_ignore_ascii_case("org.wezfurlong.wezterm")
        || root_class.eq_ignore_ascii_case("WarpTerminal")
    {
        return TerminalPasteKind::ModernCtrlShiftV;
    }
    if root_class.eq_ignore_ascii_case("ConsoleWindowClass")
        || root_class.eq_ignore_ascii_case("VirtualConsoleClass")
    {
        return TerminalPasteKind::LegacyCtrlV;
    }
    if root_class.eq_ignore_ascii_case("mintty") || root_class.eq_ignore_ascii_case("PuTTY") {
        return TerminalPasteKind::ShiftInsert;
    }

    match normalize_process_key(exe_name_or_path).as_str() {
        "windowsterminal.exe"
        | "wt.exe"
        | "openconsole.exe"
        | "wezterm-gui.exe"
        | "alacritty.exe"
        | "kitty.exe"
        | "warp.exe"
        | "tabby.exe"
        | "hyper.exe"
        | "rio.exe"
        | "ghostty.exe"
        | "windterm.exe" => TerminalPasteKind::ModernCtrlShiftV,
        "conhost.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe" | "conemu64.exe"
        | "conemu.exe" => {
            if is_non_console_gui_window_class(root_class) {
                TerminalPasteKind::NotTerminal
            } else {
                TerminalPasteKind::LegacyCtrlV
            }
        }
        "mintty.exe" | "putty.exe" | "xshell.exe" | "mobaxterm.exe" => {
            TerminalPasteKind::ShiftInsert
        }
        _ => TerminalPasteKind::NotTerminal,
    }
}

/// 第二引擎五步智能落点粘贴完整上下文
#[derive(Clone)]
pub struct SmartDropPasteRequest {
    pub target_root_hwnd: isize,
    pub drop_x: i32,
    pub drop_y: i32,
    pub source_clipboard_hwnd: isize,
    pub terminal_kind: TerminalPasteKind,
    pub is_multiprocess_web_host: bool,
    pub preserve_inline_edit: bool,
    pub keep_open_restore_topmost: bool,
    pub wait_source_hidden: bool,
    pub target_is_higher_il: bool,
    pub keyboard_hook: Option<Arc<KeyboardHookEngine>>,
}

#[inline]
fn is_vk_down_async(vk: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
}

fn is_current_process_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let mut elev = TOKEN_ELEVATION::default();
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elev as *mut TOKEN_ELEVATION).cast::<c_void>()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(token);
    }
    ok && elev.TokenIsElevated != 0
}

fn wait_primary_mouse_button_released(use_right_button: bool, max_polls: usize) {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let release_vk = if use_right_button {
        if swapped { VK_LBUTTON } else { VK_RBUTTON }
    } else if swapped {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    for _ in 0..max_polls {
        if !is_vk_down_async(release_vk) {
            break;
        }
        thread::sleep(Duration::from_millis(8));
    }
}

fn is_point_near_single_line_edit(
    drop_x: i32,
    drop_y: i32,
    rc: RECT,
    dpi_scale: f32,
) -> bool {
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w < 8 || h < 8 {
        return false;
    }
    let safe_dpi = dpi_scale.clamp(1.0, 4.0);
    let max_h = (SINGLE_LINE_EDIT_MAX_HEIGHT_DIP * safe_dpi).round() as i32;
    if h > max_h {
        return false;
    }
    let pad = (INLINE_EDIT_PAD_DIP * safe_dpi).round() as i32;
    drop_x >= rc.left - pad
        && drop_x <= rc.right + pad
        && drop_y >= rc.top - pad
        && drop_y <= rc.bottom + pad
}

/// 轻量后台 UIA 单行内联编辑探测（80ms 超时，对齐 `main:isFocusedUiaSingleLineEditNearPoint`）
fn is_focused_uia_single_line_edit_near_point(target_root: HWND, drop_pt: POINT) -> bool {
    if target_root.0.is_null() || !unsafe { IsWindow(Some(target_root)).as_bool() } {
        return false;
    }
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe {
                    CoUninitialize();
                }
            }
        }
    }
    let _com = ComGuard(com_hr.is_ok());

    let Ok(uia) = (unsafe {
        CoCreateInstance::<_, IUIAutomation>(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
    }) else {
        return false;
    };
    if let Ok(uia2) = uia.cast::<IUIAutomation2>() {
        unsafe {
            let _ = uia2.SetConnectionTimeout(80);
            let _ = uia2.SetTransactionTimeout(80);
        }
    }
    let Ok(focused) = (unsafe { uia.GetFocusedElement() }) else {
        return false;
    };
    let Ok(ctrl_type) = (unsafe { focused.CurrentControlType() }) else {
        return false;
    };
    if ctrl_type != UIA_EditControlTypeId {
        return false;
    }
    if let Ok(ro_var) = unsafe { focused.GetCurrentPropertyValue(UIA_ValueIsReadOnlyPropertyId) }
        && bool::try_from(&ro_var).unwrap_or(false)
    {
        return false;
    }
    let Ok(bound_rc) = (unsafe { focused.CurrentBoundingRectangle() }) else {
        return false;
    };
    let dpi_raw = unsafe { GetDpiForWindow(target_root.0) };
    let dpi = if dpi_raw == 0 {
        1.0
    } else {
        (dpi_raw as f32 / 96.0).clamp(1.0, 4.0)
    };
    is_point_near_single_line_edit(drop_pt.x, drop_pt.y, bound_rc, dpi)
}

fn source_window_matches(fg: HWND, source_hwnd_raw: isize) -> bool {
    if fg.0.is_null() {
        return false;
    }
    if source_hwnd_raw != 0 {
        let src = HWND(source_hwnd_raw as *mut c_void);
        if fg == src || unsafe { IsChild(src, fg).as_bool() } {
            return true;
        }
        let fg_root = unsafe { GetAncestor(fg, GA_ROOT) };
        if !fg_root.0.is_null() && (fg_root == src || unsafe { IsChild(src, fg_root).as_bool() }) {
            return true;
        }
    }
    is_clipboard_popup_hwnd(fg)
}

/// 释放物理残留修饰键并按终端类型发送硬件扫描码粘贴热键，返回实际送出的 `SendInput` 事件数
fn release_modifiers_and_send_terminal_paste(
    terminal_kind: TerminalPasteKind,
    keyboard_hook: Option<&KeyboardHookEngine>,
    extra_info: usize,
) -> (u32, usize) {
    let live_mods = ModifierKeySnapshot::sample_live();
    let include_ctrl = matches!(terminal_kind, TerminalPasteKind::ShiftInsert);
    let soft_mask = live_mods.soft_release_mask(include_ctrl);
    if soft_mask != 0 {
        if let Some(kb) = keyboard_hook {
            kb.notify_modifiers_soft_released(soft_mask, monotonic_ms());
        }
        let stage1 = build_modifier_release_inputs(
            live_mods,
            false,
            include_ctrl,
            true,
            extra_info,
        );
        if !stage1.is_empty() {
            let _ = unsafe { SendInput(&stage1, std::mem::size_of::<INPUT>() as i32) };
            thread::sleep(Duration::from_millis(10));
            let residual = ModifierKeySnapshot::sample_live();
            if residual.has_non_ctrl_modifiers() || (include_ctrl && residual.any_ctrl()) {
                if let Some(kb) = keyboard_hook {
                    kb.notify_modifiers_soft_released(
                        residual.soft_release_mask(include_ctrl),
                        monotonic_ms(),
                    );
                }
                let fallback = build_modifier_release_inputs(
                    residual,
                    true,
                    include_ctrl,
                    true,
                    extra_info,
                );
                if !fallback.is_empty() {
                    let _ = unsafe { SendInput(&fallback, std::mem::size_of::<INPUT>() as i32) };
                    thread::sleep(Duration::from_millis(8));
                }
            }
        }
    }

    let paste_inputs = build_terminal_paste_only_inputs(terminal_kind.as_u8(), extra_info);
    let sent = unsafe { SendInput(&paste_inputs, std::mem::size_of::<INPUT>() as i32) };
    (sent, paste_inputs.len())
}

/// 1:1 复刻 `main:dispatchSmartDropPasteAsync` 五步确定性智能落点粘贴管线（支持单条与保序多选混合批量）。
/// - 激活目标窗与分步物理单击仅执行 1 次；
/// - 随后依据目标宿主能力画像 (`BatchTargetProfile`：Chrome 地址栏单行压平 / 记事本与终端纯文本 /
///   Antigravity 与网页多模态富文本) 严格按用户勾选序号依次写回并触发粘贴，全程防自重采集。
pub fn schedule_smart_drop_paste_batch_v2(
    mgr: Arc<ClipboardManager>,
    ids: Vec<u64>,
    separator: String,
    plain_text_by_default: bool,
    req: SmartDropPasteRequest,
) {
    if req.target_root_hwnd == 0 || ids.is_empty() {
        return;
    }
    let _ = thread::Builder::new()
        .name("t3k-clip-smart-drop".to_string())
        .spawn(move || {
            let target = HWND(req.target_root_hwnd as *mut c_void);
            if !unsafe { IsWindow(Some(target)).as_bool() } {
                return;
            }

            // Step 1: 等待物理左键完全抬起（最多 8x8ms = 64ms），并确认待隐藏剪贴板窗已完成让位
            wait_primary_mouse_button_released(false, 8);
            if req.wait_source_hidden && req.source_clipboard_hwnd != 0 {
                let src = HWND(req.source_clipboard_hwnd as *mut c_void);
                for _ in 0..4 {
                    if !unsafe { IsWindowVisible(src).as_bool() } {
                        break;
                    }
                    thread::sleep(Duration::from_millis(6));
                }
            }

            let target_exe = query_exe_path_for_hwnd(target).unwrap_or_default();
            let root_cls = query_window_class_name_pub(target);
            let terminal_kind = if req.terminal_kind.is_terminal() {
                req.terminal_kind
            } else {
                classify_terminal_paste_target(&root_cls, &target_exe)
            };
            let is_web = req.is_multiprocess_web_host
                || is_multiprocess_web_host_exe(&target_exe)
                || root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1")
                || root_cls.eq_ignore_ascii_case("MozillaWindowClass");

            let mut win_rc = RECT::default();
            let dpi_raw = unsafe { GetDpiForWindow(target.0) };
            let dpi_scale = if dpi_raw == 0 {
                1.0
            } else {
                (dpi_raw as f32 / 96.0).clamp(1.0, 4.0)
            };
            let in_browser_omnibox = unsafe { GetWindowRect(target, &mut win_rc).is_ok() }
                && super::batch_delivery::is_browser_omnibox_drop_point(
                    &target_exe,
                    req.drop_y,
                    win_rc.top,
                    dpi_scale,
                );

            // Step 2: 激活目标窗口并处理前台内联编辑保活
            let was_already_fg = is_target_foreground_active(target);
            let mut effective_preserve_inline = req.preserve_inline_edit && was_already_fg;
            if !effective_preserve_inline
                && was_already_fg
                && !terminal_kind.is_terminal()
                && !in_browser_omnibox
                && is_focused_uia_single_line_edit_near_point(
                    target,
                    POINT {
                        x: req.drop_x,
                        y: req.drop_y,
                    },
                )
            {
                effective_preserve_inline = true;
                t3k_info!(
                    "SmartDropPaste: 保活 UIA 单行内联编辑框免单击 ({}, {})",
                    req.drop_x,
                    req.drop_y
                );
            }

            let profile = super::batch_delivery::classify_batch_target_profile(
                &target_exe,
                &root_cls,
                terminal_kind,
                effective_preserve_inline,
                in_browser_omnibox,
            );
            let force_plain_text = plain_text_by_default
                || effective_preserve_inline
                || in_browser_omnibox
                || terminal_kind.is_terminal()
                || !matches!(profile, super::batch_delivery::BatchTargetProfile::MultimodalRich);
            let plan = super::batch_delivery::build_batch_delivery_plan_for_ids(
                &mgr,
                &ids,
                &separator,
                force_plain_text,
                profile,
            );
            if plan.is_empty() {
                t3k_warn!(
                    "SmartDropPaste: 目标宿主 ({target_exe}, profile={profile:?}) 无可投递内容（已跳过 {} 项非兼容图像）",
                    plan.skipped_image_count
                );
                return;
            }

            // 先写入首步载荷（避免先点击目标窗后再读磁盘导致延迟）
            let first_written = super::batch_delivery::write_batch_delivery_step_to_os_clipboard(
                &mgr,
                &plan.steps[0],
                force_plain_text,
            );
            if !first_written {
                t3k_warn!(
                    "SmartDropPaste: 写入首步载荷失败，中止投递 (target={target_exe}, steps={})",
                    plan.steps.len()
                );
                return;
            }

            if !was_already_fg {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                let _ = activate_window_foreground(target);
                let mut waited = 0u64;
                while waited < 190 {
                    if is_target_foreground_active(target) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                    waited += 10;
                }
                // 消化目标窗口 WM_ACTIVATE 默认焦点恢复，防激活覆盖物理单击焦点
                thread::sleep(Duration::from_millis(28));
            } else if is_web && !effective_preserve_inline {
                // 多进程 Web/Electron 宿主已在前台时留出 28ms 消化 OLE DragLeave
                thread::sleep(Duration::from_millis(28));
            }

            // Step 3: 非终端且非内联重命名框执行分步物理单击，随后按宿主类型沉降
            if !terminal_kind.is_terminal() && !effective_preserve_inline {
                send_segmented_desktop_click(req.drop_x, req.drop_y);
                thread::sleep(Duration::from_millis(if is_web { 110 } else { 45 }));
            } else if effective_preserve_inline {
                thread::sleep(Duration::from_millis(20));
            } else {
                thread::sleep(Duration::from_millis(if is_web { 110 } else { 45 }));
            }

            // Step 4: 按勾选顺序逐一执行全部投递步骤（每步均执行防自粘守卫 + 修饰键软释放）
            let total_steps = plan.steps.len();
            let mut delivered_steps = 0usize;
            for (idx, step) in plan.steps.iter().enumerate() {
                if idx > 0
                    && !super::batch_delivery::write_batch_delivery_step_to_os_clipboard(
                        &mgr,
                        step,
                        force_plain_text,
                    )
                {
                    t3k_warn!(
                        "SmartDropPaste: 第 {}/{total_steps} 步写入系统剪贴板失败，跳过继续",
                        idx + 1
                    );
                    continue;
                }

                let fg_now = unsafe { GetForegroundWindow() };
                if !fg_now.0.is_null() && source_window_matches(fg_now, req.source_clipboard_hwnd) {
                    t3k_warn!(
                        "SmartDropPaste: 前台仍停留在剪贴板窗自身，中止粘贴防自粘 (target={target_exe}, step={}/{total_steps})",
                        idx + 1
                    );
                    return;
                }

                let (sent, total) = release_modifiers_and_send_terminal_paste(
                    terminal_kind,
                    req.keyboard_hook.as_deref(),
                    TAG_INTERNAL_KB,
                );
                if sent == 0 || (req.target_is_higher_il && !is_current_process_elevated()) {
                    t3k_warn!(
                        "SmartDropPaste: 向高完整性目标投递可能受 UIPI 限制，内容已写入系统剪贴板，建议以管理员身份运行 Tools3000 (target={target_exe}, step={}/{total_steps}, sent={sent}/{total}, higherIl={})",
                        idx + 1,
                        req.target_is_higher_il
                    );
                } else {
                    delivered_steps += 1;
                    t3k_info!(
                        "SmartDropPaste: 完成智能落点粘贴 (target={target_exe}, step={}/{total_steps}, profile={profile:?}, termKind={}, web={is_web}, inlineEdit={effective_preserve_inline}, omnibox={in_browser_omnibox}, sent={sent}/{total})",
                        idx + 1,
                        terminal_kind.as_u8()
                    );
                }

                if idx + 1 < total_steps {
                    thread::sleep(Duration::from_millis(step.post_paste_settle_ms(is_web)));
                }
            }

            if total_steps > 1 {
                t3k_info!(
                    "SmartDropPaste: 保序批量投递闭环完成 (target={target_exe}, items={}, steps={delivered_steps}/{total_steps}, skippedImages={})",
                    ids.len(),
                    plan.skipped_image_count
                );
            }

            // Step 5: 若开启拖后保留/置顶，45ms 后无激活恢复剪贴板 HWND_TOPMOST
            if req.keep_open_restore_topmost && req.source_clipboard_hwnd != 0 {
                let src = HWND(req.source_clipboard_hwnd as *mut c_void);
                if unsafe { IsWindow(Some(src)).as_bool() && IsWindowVisible(src).as_bool() } {
                    thread::sleep(Duration::from_millis(45));
                    unsafe {
                        let _ = SetWindowPos(
                            src,
                            Some(HWND_TOPMOST),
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

/// 供「合并粘贴」按钮共用的保序多步后台串行粘贴（复用同一 SSOT `BatchDeliveryStep` 计划，绝不向文本宿吐出图片占位词）。
pub fn schedule_ordered_batch_paste_v2(
    mgr: Arc<ClipboardManager>,
    target_hwnd_raw: isize,
    was_focused: bool,
    steps: Vec<super::batch_delivery::BatchDeliveryStep>,
    force_plain_text: bool,
    keyboard_hook: Option<Arc<KeyboardHookEngine>>,
) {
    if steps.is_empty() {
        return;
    }
    let _ = thread::Builder::new()
        .name("t3k-clip-batch-paste".to_string())
        .spawn(move || {
            let target = HWND(target_hwnd_raw as *mut c_void);
            let target_valid =
                target_hwnd_raw != 0 && unsafe { IsWindow(Some(target)).as_bool() };
            let target_exe = if target_valid {
                query_exe_path_for_hwnd(target).unwrap_or_default()
            } else {
                String::new()
            };
            let root_cls = if target_valid {
                query_window_class_name_pub(target)
            } else {
                String::new()
            };
            let terminal_kind = classify_terminal_paste_target(&root_cls, &target_exe);
            let is_web = is_multiprocess_web_host_exe(&target_exe)
                || root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1")
                || root_cls.eq_ignore_ascii_case("MozillaWindowClass");

            if target_valid && (was_focused || !is_target_foreground_active(target)) {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                let _ = activate_window_foreground(target);
                let mut waited = 0u64;
                while waited < 190 {
                    if is_target_foreground_active(target) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                    waited += 10;
                }
                thread::sleep(Duration::from_millis(28));
            } else {
                thread::sleep(Duration::from_millis(32));
            }

            let total_steps = steps.len();
            for (idx, step) in steps.iter().enumerate() {
                if !super::batch_delivery::write_batch_delivery_step_to_os_clipboard(
                    &mgr,
                    step,
                    force_plain_text,
                ) {
                    continue;
                }
                let fg_now = unsafe { GetForegroundWindow() };
                if !fg_now.0.is_null() && is_clipboard_popup_hwnd(fg_now) {
                    t3k_warn!(
                        "BatchPaste: 前台仍停留在剪贴板窗自身，中止粘贴防自粘 (step={}/{total_steps})",
                        idx + 1
                    );
                    return;
                }
                let _ = release_modifiers_and_send_terminal_paste(
                    terminal_kind,
                    keyboard_hook.as_deref(),
                    TAG_INTERNAL_KB,
                );
                if idx + 1 < total_steps {
                    thread::sleep(Duration::from_millis(step.post_paste_settle_ms(is_web)));
                }
            }
        });
}

/// 1:1 复刻 `main:dispatchSmartDropPasteAsync` 五步确定性智能落点粘贴管线（单条兼容入口）
#[allow(dead_code)]
pub fn schedule_smart_drop_paste_v2(req: SmartDropPasteRequest) {
    if req.target_root_hwnd == 0 {
        return;
    }
    let _ = thread::Builder::new()
        .name("t3k-clip-smart-drop".to_string())
        .spawn(move || {
            let target = HWND(req.target_root_hwnd as *mut c_void);
            if !unsafe { IsWindow(Some(target)).as_bool() } {
                return;
            }

            // Step 1: 等待物理左键完全抬起（最多 8x8ms = 64ms），并确认待隐藏剪贴板窗已完成让位
            wait_primary_mouse_button_released(false, 8);
            if req.wait_source_hidden && req.source_clipboard_hwnd != 0 {
                let src = HWND(req.source_clipboard_hwnd as *mut c_void);
                for _ in 0..4 {
                    if !unsafe { IsWindowVisible(src).as_bool() } {
                        break;
                    }
                    thread::sleep(Duration::from_millis(6));
                }
            }

            let target_exe = query_exe_path_for_hwnd(target).unwrap_or_default();
            let root_cls = query_window_class_name_pub(target);
            let terminal_kind = if req.terminal_kind.is_terminal() {
                req.terminal_kind
            } else {
                classify_terminal_paste_target(&root_cls, &target_exe)
            };
            let is_web = req.is_multiprocess_web_host
                || is_multiprocess_web_host_exe(&target_exe)
                || root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1")
                || root_cls.eq_ignore_ascii_case("MozillaWindowClass");

            // Step 2: 激活目标窗口并处理前台内联编辑保活
            let was_already_fg = is_target_foreground_active(target);
            let mut effective_preserve_inline = req.preserve_inline_edit && was_already_fg;
            if !effective_preserve_inline
                && was_already_fg
                && !terminal_kind.is_terminal()
                && is_focused_uia_single_line_edit_near_point(
                    target,
                    POINT {
                        x: req.drop_x,
                        y: req.drop_y,
                    },
                )
            {
                effective_preserve_inline = true;
                t3k_info!(
                    "SmartDropPaste: 保活 UIA 单行内联编辑框免单击 ({}, {})",
                    req.drop_x,
                    req.drop_y
                );
            }

            if !was_already_fg {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                let _ = activate_window_foreground(target);
                let mut waited = 0u64;
                while waited < 190 {
                    if is_target_foreground_active(target) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                    waited += 10;
                }
                // 消化目标窗口 WM_ACTIVATE 默认焦点恢复，防激活覆盖物理单击焦点
                thread::sleep(Duration::from_millis(28));
            } else if is_web && !effective_preserve_inline {
                // 多进程 Web/Electron 宿主已在前台时留出 28ms 消化 OLE DragLeave
                thread::sleep(Duration::from_millis(28));
            }

            // Step 3: 非终端且非内联重命名框执行分步物理单击，随后按宿主类型沉降
            if !terminal_kind.is_terminal() && !effective_preserve_inline {
                send_segmented_desktop_click(req.drop_x, req.drop_y);
                thread::sleep(Duration::from_millis(if is_web { 110 } else { 45 }));
            } else if effective_preserve_inline {
                thread::sleep(Duration::from_millis(20));
            } else {
                thread::sleep(Duration::from_millis(if is_web { 110 } else { 45 }));
            }

            // Step 4: 二次防自粘守卫 + 真实释放残留修饰键 + 三类终端热键分流投递
            let fg_now = unsafe { GetForegroundWindow() };
            if !fg_now.0.is_null() && source_window_matches(fg_now, req.source_clipboard_hwnd) {
                t3k_warn!(
                    "SmartDropPaste: 前台仍停留在剪贴板窗自身，中止粘贴防自粘 (target={target_exe})"
                );
                return;
            }

            let (sent, total) = release_modifiers_and_send_terminal_paste(
                terminal_kind,
                req.keyboard_hook.as_deref(),
                TAG_INTERNAL_KB,
            );
            if sent == 0 || (req.target_is_higher_il && !is_current_process_elevated()) {
                t3k_warn!(
                    "SmartDropPaste: 向高完整性目标投递可能受 UIPI 限制，内容已写入系统剪贴板，建议以管理员身份运行 Tools3000 (target={target_exe}, sent={sent}/{total}, higherIl={})",
                    req.target_is_higher_il
                );
            } else {
                t3k_info!(
                    "SmartDropPaste: 完成智能落点粘贴 (target={target_exe}, termKind={}, web={is_web}, inlineEdit={effective_preserve_inline}, sent={sent}/{total})",
                    terminal_kind.as_u8()
                );
            }

            // Step 5: 若开启拖后保留/置顶，45ms 后无激活恢复剪贴板 HWND_TOPMOST
            if req.keep_open_restore_topmost && req.source_clipboard_hwnd != 0 {
                let src = HWND(req.source_clipboard_hwnd as *mut c_void);
                if unsafe { IsWindow(Some(src)).as_bool() && IsWindowVisible(src).as_bool() } {
                    thread::sleep(Duration::from_millis(45));
                    unsafe {
                        let _ = SetWindowPos(
                            src,
                            Some(HWND_TOPMOST),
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

// ── 屏幕贴图跨 IL 高权限 P1 无损剪贴板备份/恢复智能落点粘贴兜底 ─────────────────────

struct ClipboardBackupEntry {
    format: u32,
    bytes: Vec<u8>,
}

fn is_safe_backup_clipboard_format(fmt: u32) -> bool {
    if matches!(
        fmt,
        CF_UNICODETEXT | CF_TEXT | CF_OEMTEXT | CF_HDROP | CF_DIB | CF_DIBV5 | CF_LOCALE
    ) {
        return true;
    }
    let fmts = registered_formats();
    (fmts.html != 0 && fmt == fmts.html)
        || (fmts.rtf != 0 && fmt == fmts.rtf)
        || (fmts.png != 0 && fmt == fmts.png)
}

unsafe fn alloc_global_bytes_copy(bytes: &[u8]) -> *mut c_void {
    if bytes.is_empty() {
        return std::ptr::null_mut();
    }
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if h.is_null() {
            return std::ptr::null_mut();
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(h);
            return std::ptr::null_mut();
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(h);
        h
    }
}

unsafe fn set_privacy_exclude_flags_locked() {
    let fmts = registered_formats();
    let put_zero_dword = |fmt: u32| {
        if fmt == 0 {
            return;
        }
        unsafe {
            let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
            if !h.is_null() && SetClipboardData(fmt, h).is_null() {
                let _ = GlobalFree(h);
            }
        }
    };
    put_zero_dword(fmts.exclude_monitor);
    put_zero_dword(fmts.can_include_history);
}

enum PinFallbackTempPayload {
    Text(String),
    ImagePng { png_bytes: Vec<u8>, dib_bytes: Option<Vec<u8>> },
}

fn backup_and_write_temp_pin_clipboard(
    mgr: &ClipboardManager,
    payload: &PinFallbackTempPayload,
) -> Option<(Vec<ClipboardBackupEntry>, bool, u32)> {
    // 若为图片，先在锁外构建 HBITMAP（< 0.2ms 持锁）
    let pre_hbmp = match payload {
        PinFallbackTempPayload::ImagePng {
            dib_bytes: Some(dib),
            ..
        } => create_hbitmap_from_dib_24bpp(dib),
        _ => std::ptr::null_mut(),
    };

    let _bypass = InternalClipboardBypassGuard::enter(mgr);
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 8, 12, Some(Duration::from_millis(240))) {
        if !pre_hbmp.is_null() {
            unsafe {
                let _ = DeleteObject(pre_hbmp);
            }
        }
        return None;
    }

    let mut backup = Vec::new();
    let mut had_prior_formats = false;
    unsafe {
        let mut fmt = 0u32;
        loop {
            fmt = EnumClipboardFormats(fmt);
            if fmt == 0 {
                break;
            }
            had_prior_formats = true;
            if !is_safe_backup_clipboard_format(fmt) {
                continue;
            }
            let hdata = GetClipboardData(fmt);
            if hdata.is_null() {
                continue;
            }
            let sz = GlobalSize(hdata);
            if sz == 0 || sz > MAX_CLIPBOARD_BACKUP_BYTES_PER_FORMAT {
                continue;
            }
            let src = GlobalLock(hdata);
            if src.is_null() {
                continue;
            }
            let slice = std::slice::from_raw_parts(src.cast::<u8>(), sz);
            backup.push(ClipboardBackupEntry {
                format: fmt,
                bytes: slice.to_vec(),
            });
            let _ = GlobalUnlock(hdata);
        }

        if EmptyClipboard() == 0 {
            if !pre_hbmp.is_null() {
                let _ = DeleteObject(pre_hbmp);
            }
            return None;
        }

        let mut any_ok = false;
        match payload {
            PinFallbackTempPayload::Text(text) => {
                let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
                let mut raw = Vec::with_capacity(wide.len() * 2);
                for u in wide {
                    raw.extend_from_slice(&u.to_le_bytes());
                }
                let h = alloc_global_bytes_copy(&raw);
                if !h.is_null() {
                    if !SetClipboardData(CF_UNICODETEXT, h).is_null() {
                        any_ok = true;
                    } else {
                        let _ = GlobalFree(h);
                    }
                }
            }
            PinFallbackTempPayload::ImagePng {
                png_bytes,
                dib_bytes,
            } => {
                let fmts = registered_formats();
                if fmts.png != 0 && !png_bytes.is_empty() {
                    let h_png = alloc_global_bytes_copy(png_bytes);
                    if !h_png.is_null() {
                        if !SetClipboardData(fmts.png, h_png).is_null() {
                            any_ok = true;
                        } else {
                            let _ = GlobalFree(h_png);
                        }
                    }
                }
                if !pre_hbmp.is_null() {
                    if !SetClipboardData(CF_BITMAP, pre_hbmp).is_null() {
                        any_ok = true;
                    } else {
                        let _ = DeleteObject(pre_hbmp);
                    }
                }
                if let Some(dib) = dib_bytes {
                    let h_dib = alloc_global_bytes_copy(dib);
                    if !h_dib.is_null() {
                        if !SetClipboardData(CF_DIB, h_dib).is_null() {
                            any_ok = true;
                        } else {
                            let _ = GlobalFree(h_dib);
                        }
                    }
                }
            }
        }
        if !any_ok {
            return None;
        }
        set_privacy_exclude_flags_locked();
    }
    drop(session);
    let seq_after_write = unsafe { GetClipboardSequenceNumber() };
    Some((backup, had_prior_formats, seq_after_write))
}

fn restore_clipboard_if_unchanged(
    mgr: &ClipboardManager,
    backup: &[ClipboardBackupEntry],
    had_prior_formats: bool,
    expected_seq: u32,
) {
    if expected_seq != 0 && unsafe { GetClipboardSequenceNumber() } != expected_seq {
        return;
    }
    let _bypass = InternalClipboardBypassGuard::enter(mgr);
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 8, 12, Some(Duration::from_millis(240))) {
        return;
    }
    if expected_seq != 0 && unsafe { GetClipboardSequenceNumber() } != expected_seq {
        return;
    }
    unsafe {
        if EmptyClipboard() != 0 {
            if had_prior_formats {
                for entry in backup {
                    if entry.bytes.is_empty() {
                        continue;
                    }
                    let h = alloc_global_bytes_copy(&entry.bytes);
                    if !h.is_null() && SetClipboardData(entry.format, h).is_null() {
                        let _ = GlobalFree(h);
                    }
                }
            }
            set_privacy_exclude_flags_locked();
        }
    }
}

/// 承接 P3 `OverlayHost` 上报的 `pin.smartDropPasteFallback` 事件，
/// 在高权限 P1 执行无损剪贴板备份/恢复 + 五步确定性智能落点粘贴兜底。
pub fn handle_pin_smart_drop_paste_fallback(coord: &Arc<P1RuntimeCoordinator>, payload: &Value) {
    let target_raw = payload
        .get("targetRootHwnd")
        .and_then(Value::as_i64)
        .unwrap_or(0) as isize;
    if target_raw == 0 {
        return;
    }
    let drop_x = payload.get("dropX").and_then(Value::as_i64).unwrap_or(0) as i32;
    let drop_y = payload.get("dropY").and_then(Value::as_i64).unwrap_or(0) as i32;
    let source_pin_hwnd = payload
        .get("sourcePinHwnd")
        .and_then(Value::as_i64)
        .unwrap_or(0) as isize;
    let right_button = payload
        .get("rightButton")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let term_raw = payload
        .get("terminalKind")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u8;
    let is_web_hint = payload
        .get("isWebHost")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let preserve_inline = payload
        .get("preserveInlineEdit")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("text");
    let text = payload
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let image_path = payload
        .get("imagePath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let temp_payload = if kind == "image" {
        if image_path.is_empty() {
            return;
        }
        let Ok(png_bytes) = std::fs::read(Path::new(&image_path)) else {
            t3k_warn!("PinSmartDropFallback: 读取临时图片失败: {image_path}");
            return;
        };
        let dib_bytes = png_bytes_to_dib_24bpp_white_bg(&png_bytes);
        PinFallbackTempPayload::ImagePng {
            png_bytes,
            dib_bytes,
        }
    } else {
        if text.is_empty() {
            return;
        }
        PinFallbackTempPayload::Text(text)
    };

    let coord_bg = Arc::clone(coord);
    let _ = thread::Builder::new()
        .name("t3k-pin-smart-drop".to_string())
        .spawn(move || {
            wait_primary_mouse_button_released(right_button, 10);

            let target = HWND(target_raw as *mut c_void);
            if !unsafe { IsWindow(Some(target)).as_bool() } {
                return;
            }

            let Some((backup, had_prior, seq_after_write)) =
                backup_and_write_temp_pin_clipboard(coord_bg.clipboard_mgr(), &temp_payload)
            else {
                t3k_warn!("PinSmartDropFallback: 系统剪贴板繁忙，跳过贴图智能粘贴兜底");
                return;
            };

            let target_exe = query_exe_path_for_hwnd(target).unwrap_or_default();
            let root_cls = query_window_class_name_pub(target);
            let terminal_kind = if term_raw != 0 {
                TerminalPasteKind::from_u8(term_raw)
            } else {
                classify_terminal_paste_target(&root_cls, &target_exe)
            };
            let is_web = is_web_hint
                || is_multiprocess_web_host_exe(&target_exe)
                || root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1")
                || root_cls.eq_ignore_ascii_case("MozillaWindowClass");

            let was_fg = is_target_foreground_active(target);
            if !was_fg {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                }
                let _ = activate_window_foreground(target);
                for _ in 0..19 {
                    if is_target_foreground_active(target) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                thread::sleep(Duration::from_millis(28));
            } else if is_web && !preserve_inline {
                thread::sleep(Duration::from_millis(28));
            }

            if !terminal_kind.is_terminal() && !preserve_inline {
                send_segmented_desktop_click(drop_x, drop_y);
                thread::sleep(Duration::from_millis(if is_web { 105 } else { 45 }));
            } else {
                thread::sleep(Duration::from_millis(24));
            }

            let fg_now = unsafe { GetForegroundWindow() };
            let mut fg_pid = 0u32;
            if !fg_now.0.is_null() {
                unsafe {
                    let _ = GetWindowThreadProcessId(fg_now, Some(&mut fg_pid));
                }
            }
            let hits_own_pin = source_pin_hwnd != 0 && fg_now.0 as isize == source_pin_hwnd;
            if fg_pid == 0 || fg_pid == std::process::id() || hits_own_pin || is_clipboard_popup_hwnd(fg_now) {
                restore_clipboard_if_unchanged(
                    coord_bg.clipboard_mgr(),
                    &backup,
                    had_prior,
                    seq_after_write,
                );
                return;
            }

            let (sent, total) = release_modifiers_and_send_terminal_paste(
                terminal_kind,
                Some(coord_bg.keyboard_hook()),
                TAG_INTERNAL_KB,
            );
            t3k_info!(
                "PinSmartDropFallback: 已执行高权限无损落点粘贴 (target={target_exe}, termKind={}, web={is_web}, sent={sent}/{total})",
                terminal_kind.as_u8()
            );

            thread::sleep(Duration::from_millis(180));
            restore_clipboard_if_unchanged(
                coord_bg.clipboard_mgr(),
                &backup,
                had_prior,
                seq_after_write,
            );
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_paste_kind_classification_covers_all_three_groups() {
        assert_eq!(
            classify_terminal_paste_target("CASCADIA_HOSTING_WINDOW_CLASS", ""),
            TerminalPasteKind::ModernCtrlShiftV
        );
        assert_eq!(
            classify_terminal_paste_target("", r"C:\Tools\wezterm-gui.exe"),
            TerminalPasteKind::ModernCtrlShiftV
        );
        assert_eq!(
            classify_terminal_paste_target("ConsoleWindowClass", "cmd.exe"),
            TerminalPasteKind::LegacyCtrlV
        );
        assert_eq!(
            classify_terminal_paste_target("", "pwsh.exe"),
            TerminalPasteKind::LegacyCtrlV
        );
        assert_eq!(
            classify_terminal_paste_target("WindowsForms10.Window.8.app.0.141b42a", "pwsh.exe"),
            TerminalPasteKind::NotTerminal
        );
        assert_eq!(
            classify_terminal_paste_target("HwndWrapper[PowerShell;;uuid]", "powershell.exe"),
            TerminalPasteKind::NotTerminal
        );
        assert_eq!(
            classify_terminal_paste_target("mintty", "mintty.exe"),
            TerminalPasteKind::ShiftInsert
        );
        assert_eq!(
            classify_terminal_paste_target("", "putty.exe"),
            TerminalPasteKind::ShiftInsert
        );
        assert_eq!(
            classify_terminal_paste_target("Chrome_WidgetWin_1", "antigravity.exe"),
            TerminalPasteKind::NotTerminal
        );
    }

    #[test]
    fn single_line_inline_edit_geometry_filters_multiline_boxes_and_far_drops() {
        let rename_rc = RECT {
            left: 100,
            top: 200,
            right: 320,
            bottom: 228,
        };
        assert!(is_point_near_single_line_edit(110, 215, rename_rc, 1.0));
        assert!(is_point_near_single_line_edit(85, 215, rename_rc, 1.0));
        assert!(!is_point_near_single_line_edit(50, 215, rename_rc, 1.0));

        // 多行编辑器高度 360px 绝不误判为单行 F2 重命名框
        let multiline_rc = RECT {
            left: 100,
            top: 200,
            right: 600,
            bottom: 560,
        };
        assert!(!is_point_near_single_line_edit(200, 300, multiline_rc, 1.0));
    }
}
