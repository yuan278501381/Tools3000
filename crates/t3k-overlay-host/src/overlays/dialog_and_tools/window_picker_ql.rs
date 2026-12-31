//! 屏幕取窗探测器 (`Tools3000_ScreenWindowPicker`) 与 QuickLook 极速预览原生宿主 (`Tools3000_QuickLookNativeHost`)。
//!
//! 严格遵守安全与架构红线：
//! - **Rule-R8 零钩子**：`ScreenWindowPicker` 采用透明顶层窗 + `EnumWindows` 真实 Z-Order 穿透探测、
//!   `DWMWA_EXTENDED_FRAME_BOUNDS` 视觉边界、`ApplicationFrameHost.exe` UWP 真进程下钻与跟随光标微晶玻璃 HUD，
//!   绝不安装任何 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 低级钩子；
//! - **QuickLook**：强制经过真实 `t3k_system::safe_path::probe_path_safe` 与 `SANDBOXED_HTML_CSP_HEADER`，
//!   集成 `MfPlayVideoHost`（动态 `mfplay.dll`）与 `ShellPreviewHandlerHost`（独立 STA COM `IPreviewHandler`），
//!   支持云占位 (`CLOUD`) / 离线 (`OFFLINE`) 语义徽章、同源热区几何、键盘导航与 P4 Worker 外部打开委托；
//! - 全量渲染接入 `shared_ui` 五档材质、WCAG AAA 高对比度、矢量图标与 16 语种词典。

use std::ffi::c_void;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_overlays::{
    QuickLookLayout, QuickLookPreviewPayload, QuickLookSemanticBadge, QuickLookWindowRectSpec,
    SANDBOXED_HTML_CSP_HEADER, resolve_preview_payload_from_probe,
};
use t3k_system::safe_path::{ProbeStatus, SafePathProbeResult, SafeProbeOptions, probe_path_safe};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_DOWN, VK_ESCAPE,
    VK_LEFT, VK_RETURN, VK_RIGHT, VK_SPACE, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, EnumChildWindows, EnumWindows, GWL_EXSTYLE, GetClassNameW, GetCursorPos,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IDC_ARROW,
    IDC_CROSS, IDC_HAND, IsIconic, IsWindowVisible, KillTimer, LoadCursorW, MNC_CLOSE,
    PostMessageW, SC_CONTEXTHELP, SC_KEYMENU, SetCursor, SetTimer, WM_APP, WM_CAPTURECHANGED,
    WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE,
    WM_RBUTTONUP, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};
use windows_core::{BOOL, PWSTR};

use super::quicklook_native_preview::{MfPlayVideoHost, ShellPreviewHandlerHost};
use super::{global_quicklook_host, global_screen_window_picker};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d,
    draw_icon_pill_button_d2d, draw_line, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, overlay_dpi_scaled_font_px, overlay_effective_scale_for_point,
    overlay_text_format, resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_WINDOW_PICKER: &str = "Tools3000_ScreenWindowPicker";
pub const CLASS_QUICKLOOK_NATIVE: &str = "Tools3000_QuickLookNativeHost";

/// QuickLook 面板内边距单一事实源（渲染与命中测试 100% 共享，彻底消除 14 vs 16 DIP 偏移）。
pub const QL_CONTENT_PAD_DIP: f32 = 16.0;

/// 屏幕取窗器默认超时时间（毫秒，对标 main:ScreenWindowPicker.cpp 的 60s 安全看门狗）。
pub const DEFAULT_PICKER_TIMEOUT_MS: u32 = 60_000;

const TIMER_ID_PICKER_TIMEOUT: usize = 0x5301;
const WM_QL_PROBE_READY: u32 = WM_APP + 131;

/// 屏幕取窗器命中的真实顶层窗口信息（含 UWP 真实进程名与 DWM 视觉边界）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PickedWindowInfo {
    pub hwnd: usize,
    pub pid: u32,
    pub process_name: String,
    pub title: String,
    pub window_class: String,
    pub rect: RectI,
}

impl PickedWindowInfo {
    /// 生成与 GPUI `settings_view/ipc_sync.rs` 对齐的 `window.screenPicked` 事件载荷。
    pub fn to_screen_picked_payload(&self) -> serde_json::Value {
        json!({
            "hwnd": self.hwnd,
            "pid": self.pid,
            "processName": self.process_name,
            "title": self.title,
            "windowClass": self.window_class,
            "rect": {
                "x": self.rect.left,
                "y": self.rect.top,
                "width": self.rect.width(),
                "height": self.rect.height(),
            }
        })
    }
}

/// 生成与 GPUI `settings_view/ipc_sync.rs` 对齐的 `window.screenPickCancelled` 事件载荷。
pub fn build_screen_pick_cancelled_payload(reason: &str) -> serde_json::Value {
    json!({ "reason": reason })
}

/// 4. 屏幕吸管/取窗探测器 (`Tools3000_ScreenWindowPicker`) — 0 低级钩子，`EnumWindows` Z-Order 穿透探测 + 跟随 HUD。
#[derive(Debug, Clone, Default)]
pub struct ScreenWindowPicker {
    pub active: bool,
    pub virtual_rect: RectI,
    pub hovered_hwnd: usize,
    pub hovered_rect: RectI,
    pub hwnd_raw: usize,
    pub picked_info: Option<PickedWindowInfo>,
    pub cursor_pt: (i32, i32),
    pub timeout_ms: u32,
    pub outcome_emitted: bool,
}

impl ScreenWindowPicker {
    pub fn start(&mut self, virtual_rect: RectI) {
        self.start_with_timeout(virtual_rect, DEFAULT_PICKER_TIMEOUT_MS);
    }

    /// 启动屏幕取窗探测器并装配超时兜底定时器（避免前端 `WINDOW_PICKER_MODAL` 永久阻塞）。
    pub fn start_with_timeout(&mut self, virtual_rect: RectI, timeout_ms: u32) {
        self.active = true;
        self.outcome_emitted = false;
        self.timeout_ms = timeout_ms.max(1_000);
        self.hovered_hwnd = 0;
        self.picked_info = None;
        self.virtual_rect = RectI::new(
            virtual_rect.left,
            virtual_rect.top,
            virtual_rect.left + (virtual_rect.width() - 1).max(320),
            virtual_rect.top + (virtual_rect.height() - 1).max(240),
        );
        self.hovered_rect = RectI::new(0, 0, 0, 0);
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            self.cursor_pt = (pt.x, pt.y);
            let _ = self.probe_window_at_point(pt, true);
        } else {
            self.cursor_pt = (
                self.virtual_rect.left + self.virtual_rect.width() / 2,
                self.virtual_rect.top + self.virtual_rect.height() / 2,
            );
        }
        let _ = self.render_picker();
        if self.hwnd_raw != 0 {
            unsafe {
                let _ = SetTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_PICKER_TIMEOUT,
                    self.timeout_ms,
                    None,
                );
            }
        }
    }

    pub(crate) fn render_picker(&mut self) -> Result<(), String> {
        let rect = self.virtual_rect;
        let hwnd = crate::dcomp_surface::ensure_dcomp_popup_window(
            &mut self.hwnd_raw,
            CLASS_WINDOW_PICKER,
            "Tools3000 Window Picker",
            Some(window_picker_wnd_proc),
            IDC_CROSS,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let hov = self.hovered_rect;
        let info = self.picked_info.clone();
        let cursor_pt = self.cursor_pt;
        let i18n = OverlayI18n::global();
        crate::dcomp_surface::present_dcomp_or_layered_d2d_window(
            crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
            "screen_window_picker",
            hwnd,
            rect,
            0,
            245,
            false,
            None,
            |gfx, rt, palette, style| {
                render_window_picker_scene_with_hud_d2d(
                    gfx,
                    rt,
                    rect,
                    hov,
                    info.as_ref(),
                    cursor_pt,
                    palette,
                    style,
                    i18n,
                );
            },
        )
    }

    /// 通过 `EnumWindows` 按真实 Z-Order 穿透探测物理桌面窗口（完全替代 `WindowFromPoint`，
    /// 自动跳过自身遮罩、不可见/最小化/Cloaked 窗、Shell 系统壳与 Tools3000 套件进程，
    /// 并采用 `DWMWA_EXTENDED_FRAME_BOUNDS` 视觉边界及 UWP `ApplicationFrameHost.exe` 下钻）。
    pub fn probe_window_at_point(&mut self, pt: POINT, _resolve_root: bool) -> Option<RectI> {
        self.cursor_pt = (pt.x, pt.y);
        let found = enumerate_top_window_at_point(pt, self.hwnd_raw);
        match found {
            Some(info) => {
                let rect = info.rect;
                self.hovered_hwnd = info.hwnd;
                self.hovered_rect = rect;
                self.picked_info = Some(info);
                Some(rect)
            }
            None => {
                self.hovered_hwnd = 0;
                self.hovered_rect = RectI::new(0, 0, 0, 0);
                self.picked_info = None;
                None
            }
        }
    }

    /// 坐标元组便捷封装 (`probe_window_at_point`)。
    pub fn probe_window_at_xy(&mut self, x: i32, y: i32, resolve_root: bool) -> Option<RectI> {
        self.probe_window_at_point(POINT { x, y }, resolve_root)
    }

    /// 完成左键选窗并释放遮罩，返回命中窗口信息；无论是否命中均确保只派发一次终态事件。
    pub fn finish_with_selection(&mut self) -> Option<PickedWindowInfo> {
        let was_active = self.active;
        let info = self.picked_info.clone();
        self.stop_internal();
        if was_active && !self.outcome_emitted {
            self.outcome_emitted = true;
            if let Some(ref picked) = info {
                emit_window_picker_event("window.screenPicked", picked.to_screen_picked_payload());
            } else {
                emit_window_picker_event(
                    "window.screenPickCancelled",
                    build_screen_pick_cancelled_payload("no_target"),
                );
            }
        }
        info
    }

    /// 按明确取消原因退出取窗态并向宿主回传 `window.screenPickCancelled`。
    pub fn cancel_with_reason(&mut self, reason: &str) {
        let was_active = self.active;
        self.stop_internal();
        if was_active && !self.outcome_emitted {
            self.outcome_emitted = true;
            emit_window_picker_event(
                "window.screenPickCancelled",
                build_screen_pick_cancelled_payload(reason),
            );
        }
    }

    pub fn cancel_or_finish(&mut self) {
        self.cancel_with_reason("cancelled");
    }

    fn stop_internal(&mut self) {
        if self.hwnd_raw != 0 {
            let _ = unsafe {
                KillTimer(
                    Some(HWND(self.hwnd_raw as *mut c_void)),
                    TIMER_ID_PICKER_TIMEOUT,
                )
            };
        }
        if self.active {
            self.active = false;
            hide_native_window("screen_window_picker", self.hwnd_raw);
        }
    }
}

fn emit_window_picker_event(method: &str, payload: serde_json::Value) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(method, payload);
    }
}

fn is_shell_or_system_class(cls: &str) -> bool {
    matches!(
        cls,
        "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "MultitaskingViewFrame"
            | "DV2ControlHost"
            | "Shell_InputSwitchTopLevelWindow"
            | "Windows.UI.Core.CoreWindow"
            | "EdgeUiInputTopWndClass"
            | "NativeHWNDHost"
    )
}

fn is_tools3000_process_name(proc_name: &str) -> bool {
    proc_name.to_ascii_lowercase().starts_with("tools3000")
}

fn query_process_exe_name(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(handle) };
    if !ok || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string()
}

fn query_window_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn query_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..n as usize])
    }
}

fn query_window_visual_rect(hwnd: HWND) -> Option<RectI> {
    let mut rc = RECT::default();
    let dwm_ok = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut rc as *mut RECT).cast(),
            std::mem::size_of::<RECT>() as u32,
        )
    }
    .is_ok();
    if !dwm_ok && unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
        return None;
    }
    Some(RectI::new(rc.left, rc.top, rc.right, rc.bottom))
}

struct UwpChildSearchCtx {
    host_pid: u32,
    real_pid: u32,
}

unsafe extern "system" fn enum_uwp_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut UwpChildSearchCtx) };
    let cls = query_window_class_name(hwnd);
    if cls == "Windows.UI.Core.CoreWindow" {
        let mut child_pid = 0u32;
        let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut child_pid)) };
        if child_pid != 0 && child_pid != ctx.host_pid {
            ctx.real_pid = child_pid;
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn resolve_uwp_real_pid_and_name(hwnd: HWND, host_pid: u32, host_name: String) -> (u32, String) {
    if !host_name.eq_ignore_ascii_case("ApplicationFrameHost.exe") {
        return (host_pid, host_name);
    }
    let mut ctx = UwpChildSearchCtx {
        host_pid,
        real_pid: 0,
    };
    let _ = unsafe {
        EnumChildWindows(
            Some(hwnd),
            Some(enum_uwp_child_proc),
            LPARAM((&mut ctx as *mut UwpChildSearchCtx) as isize),
        )
    };
    if ctx.real_pid != 0 {
        let real_name = query_process_exe_name(ctx.real_pid);
        if !real_name.is_empty() {
            return (ctx.real_pid, real_name);
        }
    }
    (host_pid, host_name)
}

struct EnumWindowsProbeCtx {
    pt: POINT,
    skip_hwnd: usize,
    self_pid: u32,
    result: Option<PickedWindowInfo>,
}

unsafe extern "system" fn enum_windows_probe_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumWindowsProbeCtx) };
    let raw = hwnd.0 as usize;
    if raw == 0 || raw == ctx.skip_hwnd {
        return BOOL(1);
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut cloaked: u32 = 0;
    if unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    }
    .is_ok()
        && cloaked != 0
    {
        return BOOL(1);
    }

    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return BOOL(1);
    }
    if (ex_style & WS_EX_LAYERED.0) != 0 && (ex_style & WS_EX_TRANSPARENT.0) != 0 {
        return BOOL(1);
    }

    let Some(rect) = query_window_visual_rect(hwnd) else {
        return BOOL(1);
    };
    if rect.width() < 16 || rect.height() < 16 {
        return BOOL(1);
    }
    if ctx.pt.x < rect.left
        || ctx.pt.x >= rect.right
        || ctx.pt.y < rect.top
        || ctx.pt.y >= rect.bottom
    {
        return BOOL(1);
    }

    let cls = query_window_class_name(hwnd);
    if cls.is_empty() || is_shell_or_system_class(&cls) {
        return BOOL(1);
    }

    let mut pid = 0u32;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }

    let raw_proc = query_process_exe_name(pid);
    if is_tools3000_process_name(&raw_proc) {
        return BOOL(1);
    }
    let (real_pid, real_proc) = resolve_uwp_real_pid_and_name(hwnd, pid, raw_proc);
    if is_tools3000_process_name(&real_proc) {
        return BOOL(1);
    }

    let title = query_window_title(hwnd);
    ctx.result = Some(PickedWindowInfo {
        hwnd: raw,
        pid: real_pid,
        process_name: real_proc,
        title,
        window_class: cls,
        rect,
    });
    BOOL(0)
}

/// 按真实顶层 Z-Order 枚举桌面窗口，跳过自身遮罩与系统/工具窗，命中首个覆盖 `pt` 的窗口。
pub fn enumerate_top_window_at_point(pt: POINT, skip_hwnd: usize) -> Option<PickedWindowInfo> {
    let mut ctx = EnumWindowsProbeCtx {
        pt,
        skip_hwnd,
        self_pid: unsafe { GetCurrentProcessId() },
        result: None,
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_windows_probe_proc),
            LPARAM((&mut ctx as *mut EnumWindowsProbeCtx) as isize),
        )
    };
    ctx.result
}

/// 纯 D2D 渲染屏幕取窗探测器高亮框与微晶玻璃引导胶囊（保持外部历史签名兼容）。
pub fn render_window_picker_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    canvas_rect: RectI,
    hovered_rect: RectI,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    i18n: &OverlayI18n,
) {
    let fallback_cursor = (canvas_rect.left + 16, canvas_rect.top + 14);
    render_window_picker_scene_with_hud_d2d(
        gfx,
        rt,
        canvas_rect,
        hovered_rect,
        None,
        fallback_cursor,
        palette,
        style,
        i18n,
    );
}

/// 纯 D2D 渲染屏幕取窗高亮框 + 跟随光标的实时微晶玻璃 HUD 胶囊（展示窗口标题、进程名、类名与操作提示）。
#[allow(clippy::too_many_arguments)]
pub fn render_window_picker_scene_with_hud_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    canvas_rect: RectI,
    hovered_rect: RectI,
    picked_info: Option<&PickedWindowInfo>,
    cursor_pt: (i32, i32),
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    i18n: &OverlayI18n,
) {
    let s = overlay_effective_scale_for_point(cursor_pt).clamp(0.85, 3.0);

    // 1. 命中窗口视觉边界高亮框
    if hovered_rect.width() > 0 && hovered_rect.height() > 0 {
        let lx = (hovered_rect.left - canvas_rect.left) as f32;
        let ty = (hovered_rect.top - canvas_rect.top) as f32;
        let rx = (hovered_rect.right - canvas_rect.left) as f32;
        let by = (hovered_rect.bottom - canvas_rect.top) as f32;
        let target_f = RectF::new(lx, ty, rx, by);
        if target_f.is_valid() {
            fill_rounded_rect(rt, target_f, 8.0 * s, palette.accent.with_alpha(0.14));
            draw_rounded_rect(rt, target_f, 8.0 * s, 2.5 * s.min(1.5), palette.accent);
        }
    }

    // 2. 跟随光标实时微晶玻璃 HUD 胶囊（自动象限翻转防出屏）
    let hud_w = 344.0 * s;
    let hud_h = 84.0 * s;
    let margin = 16.0 * s;
    let offset_x = 18.0 * s;
    let offset_y = 22.0 * s;
    let canvas_w = canvas_rect.width().max(1) as f32;
    let canvas_h = canvas_rect.height().max(1) as f32;

    let rel_cx = (cursor_pt.0 - canvas_rect.left) as f32;
    let rel_cy = (cursor_pt.1 - canvas_rect.top) as f32;

    let mut hud_x = rel_cx + offset_x;
    if hud_x + hud_w + margin > canvas_w {
        hud_x = (rel_cx - offset_x - hud_w).max(margin);
    }
    let mut hud_y = rel_cy + offset_y;
    if hud_y + hud_h + margin > canvas_h {
        hud_y = (rel_cy - offset_y - hud_h).max(margin);
    }
    let hud_box = RectF::from_xywh(
        hud_x.clamp(margin, (canvas_w - hud_w - margin).max(margin)),
        hud_y.clamp(margin, (canvas_h - hud_h - margin).max(margin)),
        hud_w,
        hud_h,
    );
    draw_glass_capsule_d2d(rt, hud_box, 12.0 * s, palette, style, None, false);

    let (title_line, meta_line) = if let Some(info) = picked_info {
        let title = if info.title.trim().is_empty() {
            if info.process_name.is_empty() {
                i18n.tr("未命名窗口", "Untitled Window").to_string()
            } else {
                info.process_name.clone()
            }
        } else {
            info.title.clone()
        };
        let proc_display = if info.process_name.is_empty() {
            format!("PID {}", info.pid)
        } else {
            info.process_name.clone()
        };
        let meta = format!(
            "{}  ·  {}  ({}x{})",
            proc_display,
            info.window_class,
            info.rect.width(),
            info.rect.height()
        );
        (title, meta)
    } else {
        (
            i18n.tr("移动光标以瞄准目标窗口", "Move cursor over a window")
                .to_string(),
            i18n.tr("自动跳过系统桌面与自身遮罩", "Skipping desktop & own overlay")
                .to_string(),
        )
    };
    let hint_line = i18n.tr(
        "左键选中 · 右键或 Esc 取消",
        "Left-click select · Right-click / Esc cancel",
    );

    let pad_x = 12.0 * s;
    let primary_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    let secondary_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
    let accent_fg = resolve_wcag_accessible_fg(palette.accent_text, palette.panel_bg, palette);

    if let Ok(tfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(13.0, s),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let rc = RectF::from_xywh(hud_box.left + pad_x, hud_box.top + 8.0 * s, hud_w - pad_x * 2.0, 22.0 * s);
        draw_dwrite_text(rt, &title_line, &tfmt, rc, primary_fg);
    }
    if let Ok(mfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(11.8, s),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let meta_rc = RectF::from_xywh(
            hud_box.left + pad_x,
            hud_box.top + 32.0 * s,
            hud_w - pad_x * 2.0,
            20.0 * s,
        );
        draw_dwrite_text(rt, &meta_line, &mfmt, meta_rc, secondary_fg);

        let hint_rc = RectF::from_xywh(
            hud_box.left + pad_x,
            hud_box.top + 54.0 * s,
            hud_w - pad_x * 2.0,
            20.0 * s,
        );
        draw_dwrite_text(rt, &hint_line, &mfmt, hint_rc, accent_fg);
    }
}

// ======================== 5. QuickLook 极速预览原生宿主 ========================

struct PendingQuickLookProbe {
    seq: u64,
    path: String,
    probe: SafePathProbeResult,
    work_area: RectI,
    content_w: i32,
    content_h: i32,
}

static PENDING_QL_PROBE: OnceLock<Mutex<Option<PendingQuickLookProbe>>> = OnceLock::new();

fn pending_ql_probe_slot() -> &'static Mutex<Option<PendingQuickLookProbe>> {
    PENDING_QL_PROBE.get_or_init(|| Mutex::new(None))
}

/// 5. QuickLook 极速预览原生宿主 (`Tools3000_QuickLookNativeHost`)。
#[derive(Debug, Clone, Default)]
pub struct QuickLookNativeHost {
    pub visible: bool,
    pub current_path: String,
    pub payload: Option<QuickLookPreviewPayload>,
    pub window_spec: Option<QuickLookWindowRectSpec>,
    pub sandbox_csp_header: String,
    pub video_playing: bool,
    pub video_position_ms: u64,
    pub video_duration_ms: u64,
    pub video_muted: bool,
    pub video_volume_pct: u32,
    pub hovered_button: Option<&'static str>,
    pub pressed_button: Option<&'static str>,
    pub hwnd_raw: usize,
    pub probe_seq: u64,
    pub video_host: MfPlayVideoHost,
    pub preview_host: ShellPreviewHandlerHost,
}

impl QuickLookNativeHost {
    pub fn open_from_safe_probe(
        &mut self,
        path: &str,
        probe: &SafePathProbeResult,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        let is_synthetic_empty = probe.status == ProbeStatus::Ok
            && probe.attributes == 0
            && probe.file_size == 0
            && !probe.is_directory
            && !probe.is_cloud_placeholder
            && !path.is_empty();

        self.apply_resolved_probe(path, probe, work_area, content_w, content_h);

        // 若外部调用方传入了未探测的空壳 SafePathProbeResult，则在非单测环境下异步补全真实 SafePath 探测
        if is_synthetic_empty && !cfg!(test) {
            self.spawn_async_safe_probe(path, work_area, content_w, content_h);
        }
    }

    /// 同步执行真实 `t3k_system::safe_path::probe_path_safe` 并打开 QuickLook 预览卡片（`QL-02`）。
    pub fn open_with_safe_path_probe_sync(
        &mut self,
        path: &str,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        let probe = probe_path_safe(Path::new(path), &SafeProbeOptions::default());
        self.apply_resolved_probe(path, &probe, work_area, content_w, content_h);
    }

    /// 异步执行真实 `t3k_system::safe_path::probe_path_safe` 并经 `WM_QL_PROBE_READY` 回到 UI 线程渲染（`QL-02`）。
    pub fn open_with_safe_path_probe_async(
        &mut self,
        path: &str,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        self.current_path = path.to_string();
        self.sandbox_csp_header = SANDBOXED_HTML_CSP_HEADER.to_string();
        let scale = overlay_effective_scale_for_point((
            work_area.left + work_area.width() / 2,
            work_area.top + work_area.height() / 2,
        ));
        if self.window_spec.is_none() {
            self.window_spec = Some(QuickLookLayout::compute_window_rect(
                work_area,
                scale,
                "other",
                content_w,
                content_h,
                false,
                None,
            ));
        }
        self.visible = true;
        let _ = self.render_quicklook();
        self.spawn_async_safe_probe(path, work_area, content_w, content_h);
    }

    fn spawn_async_safe_probe(
        &mut self,
        path: &str,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        self.probe_seq = self.probe_seq.wrapping_add(1).max(1);
        let seq = self.probe_seq;
        let path_owned = path.to_string();
        let target_hwnd = self.hwnd_raw;
        let _ = std::thread::Builder::new()
            .name(format!("t3k-ql-probe-{seq}"))
            .spawn(move || {
                let probe = probe_path_safe(Path::new(&path_owned), &SafeProbeOptions::default());
                if let Ok(mut slot) = pending_ql_probe_slot().lock() {
                    *slot = Some(PendingQuickLookProbe {
                        seq,
                        path: path_owned,
                        probe,
                        work_area,
                        content_w,
                        content_h,
                    });
                }
                if target_hwnd != 0 {
                    let _ = unsafe {
                        PostMessageW(
                            Some(HWND(target_hwnd as *mut c_void)),
                            WM_QL_PROBE_READY,
                            WPARAM(seq as usize),
                            LPARAM(0),
                        )
                    };
                }
            });
    }

    pub fn apply_pending_safe_probe(&mut self) -> bool {
        let pending = pending_ql_probe_slot()
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(item) = pending else {
            return false;
        };
        if item.seq != self.probe_seq || !self.visible {
            return false;
        }
        self.apply_resolved_probe(
            &item.path,
            &item.probe,
            item.work_area,
            item.content_w,
            item.content_h,
        );
        true
    }

    fn apply_resolved_probe(
        &mut self,
        path: &str,
        probe: &SafePathProbeResult,
        work_area: RectI,
        content_w: i32,
        content_h: i32,
    ) {
        let i18n = OverlayI18n::global();
        let is_zh = matches!(
            i18n.current_language(),
            t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
        );
        let payload = resolve_preview_payload_from_probe(path, probe, is_zh);
        let scale = overlay_effective_scale_for_point((
            work_area.left + work_area.width() / 2,
            work_area.top + work_area.height() / 2,
        ));
        let spec = QuickLookLayout::compute_window_rect(
            work_area,
            scale,
            &payload.file_type,
            content_w,
            content_h,
            payload.cloud_placeholder || payload.network_unavailable,
            None,
        );
        self.sandbox_csp_header = SANDBOXED_HTML_CSP_HEADER.to_string();
        self.current_path = path.to_string();
        self.window_spec = Some(spec);
        self.payload = Some(payload);
        self.visible = true;
        let _ = self.render_quicklook();
    }

    /// 切换指定 GPUI/QuickLook 宿主窗口的 Office/CAD 原生 COM `IPreviewHandler` 模式（`QL-01`）。
    pub fn set_office_view_mode_for_hwnd(
        &mut self,
        owner_hwnd: usize,
        path: &str,
        native: bool,
        rect: Option<RectI>,
    ) -> serde_json::Value {
        if !native {
            self.preview_host.stop();
            return json!({ "ok": true, "native": false, "active": false });
        }
        self.video_host.stop();
        let target_rect = rect.unwrap_or_else(|| {
            self.window_spec
                .map(|s| RectI::new(s.x, s.y, s.x + s.width.max(240), s.y + s.height.max(180)))
                .unwrap_or_else(|| RectI::new(120, 120, 920, 720))
        });
        let dark = OverlayThemeHub::global().snapshot().effective_dark;
        match self.preview_host.start(owner_hwnd, path, target_rect, dark) {
            Ok(session_id) => json!({
                "ok": true,
                "native": true,
                "active": true,
                "sessionId": session_id,
                "workerHwnd": self.preview_host.worker_hwnd(),
            }),
            Err(err) => json!({
                "ok": false,
                "native": false,
                "active": false,
                "error": err,
            }),
        }
    }

    /// 同步原生视频/Office 宿主窗口至最新屏幕矩形并更新可见性（`QL-01`）。
    pub fn sync_native_host_rect(&mut self, owner_hwnd: usize, rect: RectI, visible: bool) {
        self.video_host.sync_rect(owner_hwnd, rect, visible);
        self.preview_host.sync_rect(owner_hwnd, rect, visible);
    }

    /// 为指定宿主窗口启动 `mfplay.dll` 硬件加速视频播放宿主（`QL-01`）。
    pub fn start_native_video_for_hwnd(
        &mut self,
        owner_hwnd: usize,
        path: &str,
        rect: RectI,
        auto_play: bool,
        volume_pct: u32,
        muted: bool,
    ) -> serde_json::Value {
        self.preview_host.stop();
        self.current_path = path.to_string();
        self.video_playing = auto_play;
        self.video_muted = muted;
        self.video_volume_pct = volume_pct.min(100);
        let session_id =
            self.video_host
                .start(owner_hwnd, path, rect, auto_play, volume_pct.min(100), muted);
        json!({
            "ok": true,
            "sessionId": session_id,
            "active": true,
            "workerHwnd": self.video_host.worker_hwnd(),
        })
    }

    /// 判断目标 HWND 是否属于当前活跃原生视频或 Office/CAD 预览宿主及其子控件树（防失焦误关闭）。
    pub fn is_owned_by_active_native_host(&self, hwnd: usize) -> bool {
        self.video_host.is_owned_by_host(hwnd) || self.preview_host.is_owned_by_host(hwnd)
    }

    /// 统一分派 `quicklook.*` 全部控制与原生宿主 RPC 命令（供 `ipc_dispatch.rs` 单入口接入）。
    pub fn handle_ipc_dispatch(
        &mut self,
        method: &str,
        payload: &serde_json::Value,
        work: RectI,
    ) -> Option<serde_json::Value> {
        let parse_opt_rect = |v: Option<&serde_json::Value>| -> Option<RectI> {
            let r = v?;
            let left = r.get("left").or_else(|| r.get("x")).and_then(serde_json::Value::as_i64)? as i32;
            let top = r.get("top").or_else(|| r.get("y")).and_then(serde_json::Value::as_i64)? as i32;
            let right = if let Some(rt) = r.get("right").and_then(serde_json::Value::as_i64) {
                rt as i32
            } else {
                left + (r.get("width").or_else(|| r.get("w")).and_then(serde_json::Value::as_i64)? as i32).max(1)
            };
            let bottom = if let Some(bt) = r.get("bottom").and_then(serde_json::Value::as_i64) {
                bt as i32
            } else {
                top + (r.get("height").or_else(|| r.get("h")).and_then(serde_json::Value::as_i64)? as i32).max(1)
            };
            let rc = RectI::new(left, top, right, bottom);
            rc.is_valid().then_some(rc)
        };
        let norm = method.strip_prefix("quicklook.").unwrap_or(method);
        match norm {
            "open" => {
                let path = payload.get("path").and_then(serde_json::Value::as_str).unwrap_or("");
                let w = payload.get("width").and_then(serde_json::Value::as_i64).unwrap_or(800) as i32;
                let h = payload.get("height").and_then(serde_json::Value::as_i64).unwrap_or(600) as i32;
                let duration_ms = payload.get("durationMs").and_then(serde_json::Value::as_u64).unwrap_or(0);
                self.video_duration_ms = duration_ms;
                self.video_position_ms = 0;
                self.video_playing = false;
                self.open_with_safe_path_probe_async(path, work, w, h);
                None
            }
            "close" => {
                self.close();
                None
            }
            "videoPlay" => {
                self.set_video_playing(true);
                None
            }
            "videoPause" => {
                self.set_video_playing(false);
                None
            }
            "setOfficeViewModeForHwnd" => {
                let owner_hwnd = payload
                    .get("ownerHwnd")
                    .or_else(|| payload.get("hwnd"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize;
                let path = payload.get("path").and_then(serde_json::Value::as_str).unwrap_or("");
                let native = payload
                    .get("native")
                    .or_else(|| payload.get("enabled"))
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true);
                let rect = parse_opt_rect(payload.get("rect"));
                Some(self.set_office_view_mode_for_hwnd(owner_hwnd, path, native, rect))
            }
            "syncNativeHostRect" => {
                let owner_hwnd = payload
                    .get("ownerHwnd")
                    .or_else(|| payload.get("hwnd"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize;
                let rect = parse_opt_rect(payload.get("rect"))
                    .unwrap_or_else(|| RectI::from_xywh(0, 0, 800, 600));
                let visible = payload.get("visible").and_then(serde_json::Value::as_bool).unwrap_or(true);
                self.sync_native_host_rect(owner_hwnd, rect, visible);
                None
            }
            "videoStart" => {
                let path = payload.get("path").and_then(serde_json::Value::as_str).unwrap_or("");
                let owner_hwnd = payload
                    .get("ownerHwnd")
                    .or_else(|| payload.get("hwnd"))
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0) as usize;
                if owner_hwnd != 0 {
                    let w = payload.get("width").and_then(serde_json::Value::as_i64).unwrap_or(800) as i32;
                    let h = payload.get("height").and_then(serde_json::Value::as_i64).unwrap_or(600) as i32;
                    let rect = parse_opt_rect(payload.get("rect"))
                        .unwrap_or_else(|| RectI::from_xywh(0, 0, w, h));
                    let auto_play = payload.get("autoPlay").and_then(serde_json::Value::as_bool).unwrap_or(true);
                    let volume_pct = payload.get("volumePct").and_then(serde_json::Value::as_u64).unwrap_or(100) as u32;
                    let muted = payload.get("muted").and_then(serde_json::Value::as_bool).unwrap_or(false);
                    Some(self.start_native_video_for_hwnd(owner_hwnd, path, rect, auto_play, volume_pct, muted))
                } else {
                    let w = payload.get("width").and_then(serde_json::Value::as_i64).unwrap_or(800) as i32;
                    let h = payload.get("height").and_then(serde_json::Value::as_i64).unwrap_or(600) as i32;
                    let duration_ms = payload.get("durationMs").and_then(serde_json::Value::as_u64).unwrap_or(0);
                    self.video_duration_ms = duration_ms;
                    self.video_position_ms = 0;
                    self.video_playing = false;
                    self.open_with_safe_path_probe_async(path, work, w, h);
                    None
                }
            }
            "videoControl" => {
                let action = payload.get("action").and_then(serde_json::Value::as_str).unwrap_or("");
                self.apply_video_control(action, payload);
                None
            }
            "openExternal" => {
                let path = payload.get("path").and_then(serde_json::Value::as_str).unwrap_or("");
                let target = if path.is_empty() {
                    self.current_path.clone()
                } else {
                    path.to_string()
                };
                if !target.is_empty() {
                    let _ = self.request_worker_shell_open(&target);
                }
                None
            }
            _ => None,
        }
    }

    /// 周期性轮询看门狗与视频播放进度（供主消息循环空闲 tick 调用）。
    pub fn poll_native_hosts(&mut self) {
        let _ = self.video_host.poll_watchdog();
        let _ = self.preview_host.poll_watchdog();
        let vs = self.video_host.snapshot();
        if vs.active {
            self.video_playing = vs.playing;
            self.video_position_ms = vs.position_ms;
            if vs.duration_ms > 0 {
                self.video_duration_ms = vs.duration_ms;
            }
            self.video_muted = vs.muted;
            self.video_volume_pct = vs.volume_pct;
        }
    }

    fn render_quicklook(&mut self) -> Result<(), String> {
        let Some(spec) = self.window_spec else {
            return Ok(());
        };
        let rect = RectI::new(
            spec.x,
            spec.y,
            spec.x + spec.width.max(240),
            spec.y + spec.height.max(180),
        );
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_QUICKLOOK_NATIVE,
            "Tools3000 QuickLook",
            Some(quicklook_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            false,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let scale = overlay_effective_scale_for_point((rect.left, rect.top));
        let i18n = OverlayI18n::global();
        let payload_ref = self.payload.as_ref();
        let v_playing = self.video_playing;
        let v_pos = self.video_position_ms;
        let v_dur = self.video_duration_ms;
        let v_muted = self.video_muted;
        let hovered = self.hovered_button;
        let pressed = self.pressed_button;

        present_layered_glass_d2d_window(
            "quicklook_native_host",
            hwnd,
            rect,
            12,
            252,
            false,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let bounds = RectF::from_xywh(
                    0.0,
                    0.0,
                    rect.width().max(1) as f32,
                    rect.height().max(1) as f32,
                );
                render_quicklook_scene_with_interaction_d2d(
                    gfx,
                    rt,
                    bounds,
                    payload_ref,
                    v_playing,
                    v_pos,
                    v_dur,
                    v_muted,
                    hovered,
                    pressed,
                    scale,
                    palette,
                    style,
                    bg_ctx,
                    i18n,
                );
            },
        )
    }

    pub fn set_video_playing(&mut self, playing: bool) {
        self.video_playing = playing;
        let act = if playing { "play" } else { "pause" };
        self.video_host.apply_control(act, &json!({}));
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn apply_video_control(&mut self, action: &str, payload: &serde_json::Value) {
        self.video_host.apply_control(action, payload);
        match action {
            "play" => self.video_playing = true,
            "pause" => self.video_playing = false,
            "toggle" => self.video_playing = !self.video_playing,
            "mute" => {
                self.video_muted = payload.get("muted").and_then(|v| v.as_bool()).unwrap_or(true);
            }
            "unmute" => self.video_muted = false,
            "toggleMute" => self.video_muted = !self.video_muted,
            "volume" => {
                if let Some(vol) = payload.get("volumePct").and_then(|v| v.as_u64()) {
                    self.video_volume_pct = vol.min(100) as u32;
                    if self.video_volume_pct > 0 {
                        self.video_muted = false;
                    }
                }
            }
            "seek" => {
                if let Some(pos) = payload
                    .get("seekMs")
                    .or_else(|| payload.get("positionMs"))
                    .and_then(|v| v.as_u64())
                {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
            "stop" => {
                self.video_playing = false;
            }
            _ => {
                if let Some(p) = payload.get("playing").and_then(|v| v.as_bool()) {
                    self.video_playing = p;
                }
                if let Some(m) = payload.get("muted").and_then(|v| v.as_bool()) {
                    self.video_muted = m;
                }
                if let Some(pos) = payload
                    .get("seekMs")
                    .or_else(|| payload.get("positionMs"))
                    .and_then(|v| v.as_u64())
                {
                    self.video_position_ms = pos.min(self.video_duration_ms.max(pos));
                }
            }
        }
        if self.visible {
            let _ = self.render_quicklook();
        }
    }

    pub fn video_state_json(&self) -> serde_json::Value {
        let snap = self.video_host.snapshot();
        if snap.active || snap.session_id > 0 {
            return snap.to_json();
        }
        json!({
            "ok": true,
            "sessionId": 0,
            "active": self.visible && self.video_duration_ms > 0,
            "ready": self.visible && self.video_duration_ms > 0,
            "failed": false,
            "ended": self.video_duration_ms > 0 && self.video_position_ms >= self.video_duration_ms,
            "playing": self.video_playing,
            "muted": self.video_muted,
            "volumePct": if self.video_volume_pct == 0 && !self.video_muted { 80 } else { self.video_volume_pct },
            "positionMs": self.video_position_ms,
            "durationMs": self.video_duration_ms,
            "videoWidth": 0,
            "videoHeight": 0,
            "workerHwnd": 0
        })
    }

    /// Rule-H1：同目录系统右键菜单或外部打开委托 P4 `Tools3000_Worker.exe`。
    pub fn request_worker_shell_open(&self, path: &str) -> u64 {
        OverlayIpcClient::global().delegate_to_worker(
            "shell-menu",
            "openDefault",
            json!({ "path": path }),
            |_| {},
        )
    }

    /// 触发键盘导航动作（供 `quicklook_wnd_proc` 与回归测试共用）。
    pub fn handle_key_code(&mut self, vk: u16) -> Option<&'static str> {
        if vk == VK_ESCAPE.0 {
            self.close();
            return Some("close");
        }
        if vk == VK_SPACE.0 {
            if self.video_duration_ms > 0 || self.video_host.snapshot().active {
                self.apply_video_control("toggle", &json!({}));
                return Some("toggle_play");
            }
            self.close();
            return Some("close");
        }
        if vk == VK_RETURN.0 && !self.current_path.is_empty() {
            let _ = self.request_worker_shell_open(&self.current_path);
            return Some("open_external");
        }
        if vk == VK_LEFT.0 || vk == VK_UP.0 {
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "quicklook.stepSibling",
                    json!({ "delta": -1, "currentPath": self.current_path }),
                );
            }
            return Some("step_prev");
        }
        if vk == VK_RIGHT.0 || vk == VK_DOWN.0 {
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "quicklook.stepSibling",
                    json!({ "delta": 1, "currentPath": self.current_path }),
                );
            }
            return Some("step_next");
        }
        None
    }

    pub fn hit_test_at(&self, x_dip: f32, y_dip: f32, is_rtl: bool) -> Option<&'static str> {
        let spec = self.window_spec?;
        let bounds =
            RectF::from_xywh(0.0, 0.0, spec.width.max(1) as f32, spec.height.max(1) as f32);
        let s = overlay_effective_scale_for_point((spec.x, spec.y)).clamp(0.85, 3.0);
        let pad = QL_CONTENT_PAD_DIP * s;
        let in_rc = |rc: RectF| -> bool {
            x_dip >= rc.left - 2.0
                && x_dip <= rc.right + 2.0
                && y_dip >= rc.top - 2.0
                && y_dip <= rc.bottom + 2.0
        };

        let close_rc = rtl_rect(
            bounds,
            RectF::from_xywh(
                bounds.right - pad - 28.0 * s,
                bounds.top + 12.0 * s,
                28.0 * s,
                28.0 * s,
            ),
            is_rtl,
        );
        if in_rc(close_rc) {
            return Some("close");
        }
        let open_rc = rtl_rect(
            bounds,
            RectF::from_xywh(
                bounds.right - pad - 62.0 * s,
                bounds.top + 12.0 * s,
                28.0 * s,
                28.0 * s,
            ),
            is_rtl,
        );
        if in_rc(open_rc) && !self.current_path.is_empty() {
            return Some("open_external");
        }
        if self.video_duration_ms > 0 {
            let mute_rc = rtl_rect(
                bounds,
                RectF::from_xywh(bounds.left + pad, bounds.bottom - 36.0 * s, 26.0 * s, 26.0 * s),
                is_rtl,
            );
            if in_rc(mute_rc) {
                return Some("toggle_mute");
            }
        }
        None
    }

    pub fn handle_click_at(&mut self, x_dip: f32, y_dip: f32, is_rtl: bool) -> Option<&'static str> {
        let hit = self.hit_test_at(x_dip, y_dip, is_rtl)?;
        match hit {
            "close" => {
                self.close();
                Some("close")
            }
            "open_external" => {
                let _ = self.request_worker_shell_open(&self.current_path);
                Some("open_external")
            }
            "toggle_mute" => {
                self.video_muted = !self.video_muted;
                self.video_host
                    .apply_control("mute", &json!({ "muted": self.video_muted }));
                if self.visible {
                    let _ = self.render_quicklook();
                }
                Some("toggle_mute")
            }
            _ => None,
        }
    }

    pub fn close(&mut self) {
        self.video_host.stop();
        self.preview_host.stop();
        self.probe_seq = self.probe_seq.wrapping_add(1);
        if self.visible {
            self.visible = false;
            self.video_playing = false;
            self.hovered_button = None;
            self.pressed_button = None;
            hide_native_window("quicklook_native_host", self.hwnd_raw);
        }
    }
}

/// 纯 D2D 渲染 QuickLook 原生预览卡片（保持外部历史签名兼容）。
#[allow(clippy::too_many_arguments)]
pub fn render_quicklook_scene_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    payload: Option<&QuickLookPreviewPayload>,
    video_playing: bool,
    video_position_ms: u64,
    video_duration_ms: u64,
    video_muted: bool,
    scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    render_quicklook_scene_with_interaction_d2d(
        gfx,
        rt,
        bounds,
        payload,
        video_playing,
        video_position_ms,
        video_duration_ms,
        video_muted,
        None,
        None,
        scale,
        palette,
        floating_style,
        backdrop,
        i18n,
    );
}

/// 带真实悬停/按压态渲染的 QuickLook 场景函数（与 `hit_test_at` 共享 `QL_CONTENT_PAD_DIP`）。
#[allow(clippy::too_many_arguments)]
pub fn render_quicklook_scene_with_interaction_d2d(
    gfx: &SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    bounds: RectF,
    payload: Option<&QuickLookPreviewPayload>,
    video_playing: bool,
    video_position_ms: u64,
    video_duration_ms: u64,
    video_muted: bool,
    hovered_button: Option<&'static str>,
    pressed_button: Option<&'static str>,
    scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if !bounds.is_valid() {
        return;
    }
    let s = scale.clamp(0.85, 3.0);
    let pad = QL_CONTENT_PAD_DIP * s;
    let is_rtl = i18n.is_rtl();

    draw_themed_window_card_d2d(rt, bounds, 12.0 * s, palette, floating_style, backdrop, false);

    let title = payload
        .map(|p| p.name.clone())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "QuickLook".to_string());

    // 顶栏：文件名 + 语义徽标 (CLOUD / OFFLINE / 类型) + 外部打开 + 关闭按钮
    let close_rc = rtl_rect(
        bounds,
        RectF::from_xywh(
            bounds.right - pad - 28.0 * s,
            bounds.top + 12.0 * s,
            28.0 * s,
            28.0 * s,
        ),
        is_rtl,
    );
    let open_rc = rtl_rect(
        bounds,
        RectF::from_xywh(
            bounds.right - pad - 62.0 * s,
            bounds.top + 12.0 * s,
            28.0 * s,
            28.0 * s,
        ),
        is_rtl,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: open_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionExternalLink),
            icon_size_dip: 14.0 * s,
            hovered: hovered_button == Some("open_external") || pressed_button == Some("open_external"),
            active: pressed_button == Some("open_external"),
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: close_rc,
            radius: 7.0 * s,
            icon: Some(VectorIconId::ActionClose),
            icon_size_dip: 14.0 * s,
            hovered: hovered_button == Some("close") || pressed_button == Some("close"),
            active: pressed_button == Some("close"),
            danger: hovered_button == Some("close") || pressed_button == Some("close"),
            ..Default::default()
        },
        palette,
        i18n,
    );

    if let Some(p) = payload {
        let badge_txt = match p.semantic_badge {
            QuickLookSemanticBadge::Cloud => "CLOUD".to_string(),
            QuickLookSemanticBadge::Offline => "OFFLINE".to_string(),
            QuickLookSemanticBadge::None => p.file_type.to_ascii_uppercase(),
        };
        let badge_col = match p.semantic_badge {
            QuickLookSemanticBadge::Cloud => palette.accent_text,
            QuickLookSemanticBadge::Offline => resolve_wcag_accessible_fg(
                ColorF::rgb_u8(217, 119, 6, 1.0),
                palette.panel_bg,
                palette,
            ),
            QuickLookSemanticBadge::None => palette.secondary_text,
        };
        let badge_rc = rtl_rect(
            bounds,
            RectF::from_xywh(
                bounds.right - pad - 156.0 * s,
                bounds.top + 14.0 * s,
                86.0 * s,
                24.0 * s,
            ),
            is_rtl,
        );
        draw_badge_pill_d2d(
            gfx,
            rt,
            badge_rc,
            6.0 * s,
            &badge_txt,
            palette.chip_bg,
            Some(badge_col.with_alpha(0.45)),
            badge_col,
            overlay_dpi_scaled_font_px(11.8, s),
            i18n,
        );
    }

    if let Ok(tfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(14.0, s),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        let trc = rtl_rect(
            bounds,
            RectF::new(
                bounds.left + pad,
                bounds.top + 10.0 * s,
                bounds.right - pad - 166.0 * s,
                bounds.top + 42.0 * s,
            ),
            is_rtl,
        );
        draw_dwrite_text(rt, &title, &tfmt, trc, fg);
    }

    draw_line(
        rt,
        PointF::new(bounds.left + pad, bounds.top + 48.0 * s),
        PointF::new(bounds.right - pad, bounds.top + 48.0 * s),
        (1.0 * s).max(1.0),
        palette.divider,
    );

    let body_rc = RectF::new(
        bounds.left + pad,
        bounds.top + 58.0 * s,
        bounds.right - pad,
        bounds.bottom - 44.0 * s,
    );
    fill_rounded_rect(rt, body_rc, 8.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, body_rc, 8.0 * s, (1.0 * s).max(1.0), palette.chip_border);

    let body_text = if video_duration_ms > 0 {
        format!(
            "{}  |  {}/{} ms",
            if video_playing {
                i18n.tr("播放", "Play Media")
            } else {
                i18n.tr("暂停", "Pause Media")
            },
            video_position_ms,
            video_duration_ms
        )
    } else if let Some(p) = payload {
        if !p.content.is_empty() {
            p.content.clone()
        } else {
            format!("{} · {}", p.path, p.formatted_size)
        }
    } else {
        i18n.tr("正在安全探测文件...", "Safely probing file...").to_string()
    };

    if let Ok(bfmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(12.5, s),
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Near,
        true,
        i18n,
    ) {
        let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &body_text, &bfmt, body_rc.inset(12.0 * s, 10.0 * s), fg);
    }

    // 底栏元数据与音视频静音指示
    if video_duration_ms > 0 {
        let mute_rc = rtl_rect(
            bounds,
            RectF::from_xywh(bounds.left + pad, bounds.bottom - 36.0 * s, 26.0 * s, 26.0 * s),
            is_rtl,
        );
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: mute_rc,
                radius: 6.0 * s,
                icon: Some(if video_muted {
                    VectorIconId::ActionSpeakerMuted
                } else {
                    VectorIconId::ActionSpeaker
                }),
                icon_size_dip: 14.0 * s,
                hovered: hovered_button == Some("toggle_mute") || pressed_button == Some("toggle_mute"),
                active: pressed_button == Some("toggle_mute"),
                ..Default::default()
            },
            palette,
            i18n,
        );
    }
    if let Some(p) = payload
        && let Ok(ffmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_dpi_scaled_font_px(11.8, s),
            TextWeight::Medium,
            TextAlign::Trailing,
            TextParaAlign::Center,
            false,
            i18n,
        )
    {
        let meta = format!("{} · {}", p.formatted_size, p.safe_probe_status);
        let fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        draw_dwrite_text(
            rt,
            &meta,
            &ffmt,
            RectF::new(
                bounds.left + pad + 40.0 * s,
                bounds.bottom - 36.0 * s,
                bounds.right - pad,
                bounds.bottom - 10.0 * s,
            ),
            fg,
        );
    }
    let _ = ColorF::TRANSPARENT;
}

pub(super) unsafe extern "system" fn window_picker_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_MOUSEMOVE => {
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            if let Ok(mut g) = global_screen_window_picker().lock()
                && g.active
            {
                let _ = g.probe_window_at_point(pt, true);
                let _ = g.render_picker();
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                let _ = g.finish_with_selection();
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_with_reason("right_click");
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_PICKER_TIMEOUT => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_with_reason("timeout");
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_CROSS) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(0),
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_with_reason("escape");
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_screen_window_picker().lock() {
                g.cancel_with_reason("cancelled");
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

pub(super) unsafe extern "system" fn quicklook_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(0),
        WM_MENUCHAR => LRESULT((MNC_CLOSE << 16) as isize),
        WM_QL_PROBE_READY => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                let _ = g.apply_pending_safe_probe();
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let mut over_btn = false;
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let mut rc = RECT::default();
                if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok() {
                    let x = (pt.x - rc.left) as f32;
                    let y = (pt.y - rc.top) as f32;
                    let is_rtl = OverlayI18n::global().is_rtl();
                    if let Ok(g) = global_quicklook_host().try_lock() {
                        over_btn = g.hit_test_at(x, y, is_rtl).is_some();
                    }
                }
            }
            let cid = if over_btn { IDC_HAND } else { IDC_ARROW };
            if let Ok(cur) = unsafe { LoadCursorW(None, cid) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let is_rtl = OverlayI18n::global().is_rtl();
            if let Ok(mut g) = global_quicklook_host().lock() {
                let hit = g.hit_test_at(x, y, is_rtl);
                if g.hovered_button != hit {
                    g.hovered_button = hit;
                    if g.visible {
                        let _ = g.render_quicklook();
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Ok(mut g) = global_quicklook_host().lock()
                && g.hovered_button.take().is_some()
                && g.visible
            {
                let _ = g.render_quicklook();
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let is_rtl = OverlayI18n::global().is_rtl();
            let mut want_capture = false;
            if let Ok(mut g) = global_quicklook_host().lock() {
                let hit = g.hit_test_at(x, y, is_rtl);
                g.pressed_button = hit;
                if hit.is_some() {
                    want_capture = true;
                    if g.visible {
                        let _ = g.render_quicklook();
                    }
                }
            }
            if want_capture {
                let _ = unsafe { SetCapture(hwnd) };
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let is_rtl = OverlayI18n::global().is_rtl();
            let _ = unsafe { ReleaseCapture() };
            if let Ok(mut g) = global_quicklook_host().lock() {
                let pressed = g.pressed_button.take();
                let hit = g.hit_test_at(x, y, is_rtl);
                if pressed.is_none() || pressed == hit {
                    let _ = g.handle_click_at(x, y, is_rtl);
                } else if g.visible {
                    let _ = g.render_quicklook();
                }
            }
            LRESULT(0)
        }
        WM_CAPTURECHANGED => {
            if let Ok(mut g) = global_quicklook_host().try_lock()
                && g.pressed_button.take().is_some()
                && g.visible
            {
                let _ = g.render_quicklook();
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if let Ok(mut g) = global_quicklook_host().lock() {
                let _ = g.handle_key_code(vk);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_quicklook_host().lock() {
                g.close();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_overlays::SANDBOXED_HTML_CSP_HEADER;
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus};

    #[test]
    fn quicklook_cloud_placeholder_never_blocks_and_video_state_works() {
        let _ui = crate::native_win::lock_test_ui();
        let mut ql = QuickLookNativeHost::default();
        let probe = SafePathProbeResult {
            status: ProbeStatus::CloudPlaceholderBlocked,
            attributes: 0,
            media_class: PathMediaClass::LocalFixed,
            resolved_path: r"C:\OneDrive\design.png".to_string(),
            is_directory: false,
            is_cloud_placeholder: true,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 0,
            file_size: 4096,
        };
        ql.open_from_safe_probe(
            r"C:\OneDrive\design.png",
            &probe,
            RectI::new(0, 0, 1920, 1040),
            1200,
            800,
        );
        assert!(ql.visible);
        assert!(ql.payload.as_ref().is_some_and(|p| p.cloud_placeholder));
        assert_eq!(ql.sandbox_csp_header, SANDBOXED_HTML_CSP_HEADER);
        ql.apply_video_control("toggle", &json!({}));
        assert!(ql.video_playing);
        let state = ql.video_state_json();
        assert_eq!(state["playing"], json!(true));
        assert!(state.get("volumePct").is_some());
        assert!(state.get("videoWidth").is_some());
        ql.close();
        crate::native_win::destroy_native_window("quicklook_native_host", &mut ql.hwnd_raw);
    }

    #[test]
    fn quicklook_rtl_click_hits_mute_open_and_close_buttons_with_shared_pad() {
        let mut ql = QuickLookNativeHost {
            visible: false,
            current_path: r"D:\Media\demo.mp4".to_string(),
            video_duration_ms: 12000,
            window_spec: Some(QuickLookWindowRectSpec {
                x: 100,
                y: 100,
                width: 800,
                height: 600,
            }),
            ..Default::default()
        };
        let s = overlay_effective_scale_for_point((100, 100)).clamp(0.85, 3.0);
        let pad = QL_CONTENT_PAD_DIP * s;

        // RTL 下静音按钮从左下镜像到右下
        let mute_x_rtl = 800.0 - pad - 13.0 * s;
        let mute_y = 600.0 - 23.0 * s;
        assert_eq!(ql.handle_click_at(mute_x_rtl, mute_y, true), Some("toggle_mute"));
        assert!(ql.video_muted);

        // RTL 下打开按钮从右上镜像到左上
        let open_x_rtl = pad + 48.0 * s;
        let head_y = 26.0 * s;
        assert_eq!(ql.handle_click_at(open_x_rtl, head_y, true), Some("open_external"));

        // RTL 下关闭按钮在左上角
        let close_x_rtl = pad + 14.0 * s;
        assert_eq!(ql.handle_click_at(close_x_rtl, head_y, true), Some("close"));
    }

    #[test]
    fn quicklook_sync_safe_path_probe_reads_real_file_size() {
        let _ui = crate::native_win::lock_test_ui();
        let tmp = std::env::temp_dir().join("t3k_ql_safe_probe_regression.txt");
        let content = "Tools3000 QuickLook real safe probe test";
        std::fs::write(&tmp, content).expect("write temp file");
        let mut ql = QuickLookNativeHost::default();
        ql.open_with_safe_path_probe_sync(
            tmp.to_str().unwrap(),
            RectI::new(0, 0, 1920, 1040),
            640,
            480,
        );
        assert!(ql.visible);
        let payload = ql.payload.as_ref().expect("payload should exist");
        assert_eq!(payload.size, content.len() as u64);
        assert_eq!(ql.handle_key_code(VK_LEFT.0), Some("step_prev"));
        assert_eq!(ql.handle_key_code(VK_RIGHT.0), Some("step_next"));
        assert_eq!(ql.handle_key_code(VK_SPACE.0), Some("close"));
        assert!(!ql.visible);
        crate::native_win::destroy_native_window("quicklook_native_host", &mut ql.hwnd_raw);
        let _ = std::fs::remove_file(&tmp);
    }

    #[test]
    fn screen_window_picker_uses_wda_none_and_right_click_cancels() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_NONE};

        let _ui = crate::native_win::lock_test_ui();
        {
            let mut g = global_screen_window_picker().lock().unwrap();
            g.start(RectI::new(0, 0, 800, 600));
            assert!(g.active);
            assert_ne!(g.hwnd_raw, 0);
            let mut affinity = 0u32;
            let ok = unsafe {
                GetWindowDisplayAffinity(HWND(g.hwnd_raw as *mut c_void), &mut affinity)
            }
            .is_ok();
            assert!(ok);
            assert_eq!(affinity, WDA_NONE.0);
        }
        let hwnd = global_screen_window_picker().lock().unwrap().hwnd_raw;
        unsafe {
            let _ = window_picker_wnd_proc(
                HWND(hwnd as *mut c_void),
                WM_RBUTTONUP,
                WPARAM(0),
                LPARAM(0),
            );
        }
        {
            let mut g = global_screen_window_picker().lock().unwrap();
            assert!(!g.active);
            assert!(g.outcome_emitted);
            crate::native_win::destroy_native_window("screen_window_picker", &mut g.hwnd_raw);
        }
    }

    #[test]
    fn screen_window_picker_payload_matches_gpui_settings_contract() {
        let info = PickedWindowInfo {
            hwnd: 0x1A2B,
            pid: 4321,
            process_name: "Code.exe".to_string(),
            title: "Tools3000 - Visual Studio Code".to_string(),
            window_class: "Chrome_WidgetWin_1".to_string(),
            rect: RectI::new(100, 50, 1300, 950),
        };
        let picked = info.to_screen_picked_payload();
        assert_eq!(picked["processName"], json!("Code.exe"));
        assert_eq!(picked["windowClass"], json!("Chrome_WidgetWin_1"));
        assert_eq!(picked["pid"], json!(4321));
        assert_eq!(picked["hwnd"], json!(0x1A2B));
        assert_eq!(picked["rect"]["width"], json!(1200));
        assert_eq!(picked["rect"]["height"], json!(900));

        let cancelled = build_screen_pick_cancelled_payload("timeout");
        assert_eq!(cancelled["reason"], json!("timeout"));
    }

    #[test]
    fn screen_window_picker_enum_never_returns_own_hwnd_or_tools3000_process() {
        let _ui = crate::native_win::lock_test_ui();
        let mut picker = ScreenWindowPicker::default();
        picker.start(RectI::new(0, 0, 800, 600));
        let own = picker.hwnd_raw;
        assert_ne!(own, 0);
        if let Some(info) = enumerate_top_window_at_point(POINT { x: 400, y: 300 }, own) {
            assert_ne!(info.hwnd, own);
            assert!(!is_tools3000_process_name(&info.process_name));
            assert!(!is_shell_or_system_class(&info.window_class));
        }
        picker.cancel_with_reason("cancelled");
        crate::native_win::destroy_native_window("screen_window_picker", &mut picker.hwnd_raw);
    }
}
