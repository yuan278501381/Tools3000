// ─────────────────────────────────────────────────────────────────────────────
// features/focus_border.rs — 自适应圆角高亮边框与零滞后拖动抑制
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::geometry::RectI;

#[cfg(feature = "windows-pal")]
use crate::core::config::{resolve_color_or_accent, WindowKitConfig};
#[cfg(feature = "windows-pal")]
use crate::core::constants::FOCUS_BORDER_WINDOW_CLASS;
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    get_window_dpi, get_window_visual_rect, is_foreground_fullscreen, is_hung_window,
    is_manageable_window, is_window_cloaked, to_wide,
};
#[cfg(feature = "windows-pal")]
use crate::pal::{overlay_graphics_renderer, BorderRenderParams, SharedGraphics};
#[cfg(feature = "windows-pal")]
use std::sync::Once;
#[cfg(feature = "windows-pal")]
use std::time::Instant;
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromRect, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL,
};
#[cfg(feature = "windows-pal")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, GetLayeredWindowAttributes,
    GetWindow, GetWindowLongPtrW, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadCursorW,
    RegisterClassExW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, GWL_EXSTYLE, GW_HWNDPREV,
    HWND_NOTOPMOST, HWND_TOP, HWND_TOPMOST, IDC_ARROW, LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
/// 焦点边框几何布局求解结果（四边独立防屏边/任务栏裁切 + 骑跨描边抗底边阴影吞噬）
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FocusBorderLayout {
    pub overlay_x: i32,
    pub overlay_y: i32,
    pub overlay_w: i32,
    pub overlay_h: i32,
    pub stroke_left: f32,
    pub stroke_top: f32,
    pub stroke_right: f32,
    pub stroke_bottom: f32,
}

/// 纯几何焦点边框布局求解器：
/// - 正常窗口：外扩 pad 用于承载柔和外发光，但主描边中心线精确骑跨目标窗口可视边界（半内半外），
///   避免纯外挂细线被微信/Win11 深色底部阴影吞暗发灰；
/// - 贴靠显示器/工作区边缘（或最大化）：自动收紧贴边一侧的外扩 pad 并将该侧描边向内贴齐，
///   确保四条边 100% 完整可见，绝不被屏幕边缘或任务栏截断，也绝不溢出相邻副屏。
pub fn compute_focus_border_layout(
    target_rect: RectI,
    monitor_bounds: Option<RectI>,
    bw: f32,
    scale: f32,
    is_zoomed: bool,
) -> FocusBorderLayout {
    let half_bw = (bw * 0.5).max(0.5);
    let desired_pad = if is_zoomed {
        0
    } else {
        bw.ceil() as i32 + (3.0 * scale).round() as i32
    };

    let (pad_l, pad_t, pad_r, pad_b) = if let Some(mb) = monitor_bounds {
        if is_zoomed {
            (0, 0, 0, 0)
        } else {
            (
                desired_pad.min((target_rect.left - mb.left).max(0)),
                desired_pad.min((target_rect.top - mb.top).max(0)),
                desired_pad.min((mb.right - target_rect.right).max(0)),
                desired_pad.min((mb.bottom - target_rect.bottom).max(0)),
            )
        }
    } else {
        (desired_pad, desired_pad, desired_pad, desired_pad)
    };

    let overlay_x = target_rect.left - pad_l;
    let overlay_y = target_rect.top - pad_t;
    let overlay_w = (target_rect.width() + pad_l + pad_r).max(2);
    let overlay_h = (target_rect.height() + pad_t + pad_b).max(2);

    // 骑跨窗口可视边界：正常有外扩余量时描边中心紧贴可视边界（微外偏 0.25*bw，既抗阴影又不压内容）；
    // 若该侧因贴屏边/任务栏导致余量不足 half_bw，则该侧自动内缩至 half_bw 完整保留线条！
    let edge_inset = |edge_pad: i32| -> f32 {
        if is_zoomed {
            half_bw
        } else {
            let straddle = edge_pad as f32 - bw * 0.25;
            straddle.max(half_bw)
        }
    };

    let sl = edge_inset(pad_l);
    let st = edge_inset(pad_t);
    let sr = (overlay_w as f32 - edge_inset(pad_r)).max(sl + 1.0);
    let sb = (overlay_h as f32 - edge_inset(pad_b)).max(st + 1.0);

    FocusBorderLayout {
        overlay_x,
        overlay_y,
        overlay_w,
        overlay_h,
        stroke_left: sl,
        stroke_top: st,
        stroke_right: sr,
        stroke_bottom: sb,
    }
}

#[cfg(feature = "windows-pal")]
pub(crate) fn query_monitor_work_bounds(rect: RectI) -> Option<RectI> {
    let r = RECT {
        left: rect.left,
        top: rect.top,
        right: rect.right,
        bottom: rect.bottom,
    };
    unsafe {
        let hmon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let w = mi.rcWork;
            Some(RectI::new(w.left, w.top, w.right, w.bottom))
        } else {
            None
        }
    }
}

/// 判定矩形是否处于 Windows 最小化离屏哨兵坐标（典型如 (-32000, -32000)）或过小退化矩形
#[inline]
pub fn is_invalid_or_minimized_rect(rect: RectI) -> bool {
    rect.width() < 48
        || rect.height() < 32
        || rect.left <= -16000
        || rect.top <= -16000
        || rect.right <= -16000
        || rect.bottom <= -16000
}

/// 纯逻辑判定：自绘或系统拖拽隐身态何时应结束并 0ms 贴合复现
#[inline]
pub fn should_resume_after_drag(
    is_system_movesize: bool,
    mouse_down: bool,
    quiet_ms: u128,
) -> bool {
    if mouse_down {
        return false;
    }
    if is_system_movesize {
        // 标准拖拽通常由 EVENT_SYSTEM_MOVESIZEEND 立即结束；140ms 为异常丢消息兜底保险
        quiet_ms >= 140
    } else {
        // 自绘标题栏拖拽（微信/Chrome/VS Code）：松开鼠标并坐标稳定 24ms 即 0ms 精准复现
        quiet_ms >= 24
    }
}

#[cfg(feature = "windows-pal")]
mod win_impl {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq)]
    struct RenderedVisualKey {
        w: i32,
        h: i32,
        inset_left_bits: u32,
        inset_top_bits: u32,
        inset_right_bits: u32,
        inset_bottom_bits: u32,
        bw_bits: u32,
        radius_bits: u32,
        alpha_bits: u32,
        accent_bits: [u32; 3],
        is_zoomed: bool,
        scale_bits: u32,
    }

    pub(crate) fn query_monitor_work_bounds(rect: RectI) -> Option<RectI> {
        let r = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        unsafe {
            let hmon = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
            if hmon.is_invalid() {
                return None;
            }
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if GetMonitorInfoW(hmon, &mut mi).as_bool() {
                let wr = RectI::new(
                    mi.rcWork.left,
                    mi.rcWork.top,
                    mi.rcWork.right,
                    mi.rcWork.bottom,
                );
                if wr.is_valid() {
                    return Some(wr);
                }
            }
        }
        None
    }

    #[derive(Debug, Clone, Copy)]
    struct DragHideState {
        target_raw: isize,
        is_system_movesize: bool,
        last_seen_rect: RectI,
        last_motion_at: Instant,
    }

    #[allow(dead_code)]
    #[derive(Debug, Clone)]
    struct HoverRevealTracker {
        hwnd_raw: isize,
        is_system_movesize: bool,
        last_seen_rect: RectI,
        last_motion_at: Instant,
    }

    /// 判断鼠标左键或右键是否处于按下状态（识别标准拖拽、自绘标题栏拖拽以及 AltDrag）
    #[inline]
    pub fn is_mouse_drag_button_down() -> bool {
        unsafe {
            ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16) & 0x8000) != 0
                || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16) & 0x8000) != 0
        }
    }

    /// 判断带 WS_EX_LAYERED 的窗口是否被应用用 Alpha=0 伪隐藏（常见于托盘驻留软件）
    #[inline]
    pub fn is_layered_zero_alpha(hwnd: HWND, ex_style: u32) -> bool {
        if (ex_style & WS_EX_LAYERED.0) == 0 {
            return false;
        }
        let mut alpha: u8 = 255;
        let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
        unsafe {
            GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                && (flags.0 & LWA_ALPHA.0) != 0
                && alpha == 0
        }
    }

    /// 校验窗口矩形是否与至少一台活动物理显示器相交（拦截移至屏幕外的托盘假隐藏窗口）
    #[inline]
    pub fn is_rect_visible_on_any_monitor(rect: RectI) -> bool {
        let r = RECT {
            left: rect.left,
            top: rect.top,
            right: rect.right,
            bottom: rect.bottom,
        };
        let hmon = unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONULL) };
        !hmon.is_invalid()
    }
    
    pub struct FocusBorderManager {
        overlay_hwnd: Option<HWND>,
        last_target: isize,
        last_rect: RectI,
        last_overlay_pos: (i32, i32),
        last_zoomed: bool,
        last_target_topmost: bool,
        last_visual_key: Option<RenderedVisualKey>,
        visible: bool,
        /// 最近瞬间最小化/隐藏的窗口短暂抑制槽（规避 280ms 最小化缩入任务栏动画期间闪回残影）
        suppressed_target: (isize, Instant),
        /// 拖拽/缩放期零滞后隐身态（拖动瞬间 0ms 隐去外框，松手落位 0ms 精准复现）
        drag_hide: Option<DragHideState>,
    }
    
    impl FocusBorderManager {
        pub fn new() -> Self {
            Self {
                overlay_hwnd: None,
                last_target: 0,
                last_rect: RectI::default(),
                last_overlay_pos: (0, 0),
                last_zoomed: false,
                last_target_topmost: false,
                last_visual_key: None,
                visible: false,
                suppressed_target: (0, Instant::now()),
                drag_hide: None,
            }
        }
    
        pub fn current_target_raw(&self) -> isize {
            if self.visible {
                self.last_target
            } else if let Some(d) = self.drag_hide {
                d.target_raw
            } else {
                0
            }
        }
    
        /// 收到标准 EVENT_SYSTEM_MOVESIZESTART：立即 0ms 隐去外框，彻底杜绝拖动/缩放滞后撕裂
        pub fn on_move_size_start(&mut self, hwnd: HWND) {
            let raw = hwnd.0 as isize;
            if raw != 0 && (raw == self.last_target || unsafe { GetForegroundWindow() } == hwnd) {
                let rect = get_window_visual_rect(hwnd).unwrap_or(self.last_rect);
                self.drag_hide = Some(DragHideState {
                    target_raw: raw,
                    is_system_movesize: true,
                    last_seen_rect: rect,
                    last_motion_at: Instant::now(),
                });
                self.hide_overlay_window_only();
            }
        }
    
        /// 收到 EVENT_SYSTEM_MOVESIZEEND：立即解除隐身态，调用方紧接着调用 refresh() 0ms 严丝合缝贴合
        pub fn on_move_size_end(&mut self) {
            self.drag_hide = None;
        }
    
        /// 当目标窗口最小化、隐藏至托盘（如微信关闭/最小化）、被 Cloak 或销毁时 0ms 瞬隐，杜绝鬼影框
        pub fn on_target_vanished(&mut self, hwnd: HWND) {
            let raw = hwnd.0 as isize;
            if raw == 0 {
                return;
            }
            let matches_drag = self.drag_hide.map(|d| d.target_raw == raw).unwrap_or(false);
            if matches_drag {
                self.drag_hide = None;
            }
            if raw == self.last_target || matches_drag || unsafe { GetForegroundWindow() } == hwnd {
                self.suppressed_target = (raw, Instant::now());
                self.hide();
            }
        }
    
        pub fn has_active_animation(&self) -> bool {
            // 仅在拖拽隐身期间维持 16ms 零成本松手探测器（0 绘制/0 SetWindowPos），松手即停表保持 0% 静止 CPU
            self.drag_hide.is_some()
        }
    
        pub fn tick_animation(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            muted: bool,
            quick_switch_open: bool,
        ) -> bool {
            let Some(mut drag) = self.drag_hide else {
                return false;
            };
    
            let fg = unsafe { GetForegroundWindow() };
            let fg_raw = fg.0 as isize;
            if fg_raw != drag.target_raw || !cfg.features.focus_border || muted || quick_switch_open {
                self.drag_hide = None;
                self.refresh(cfg, gfx, muted, quick_switch_open);
                return false;
            }
    
            if let Some(cur_rect) = get_window_visual_rect(fg)
                && cur_rect != drag.last_seen_rect {
                    drag.last_seen_rect = cur_rect;
                    drag.last_motion_at = Instant::now();
                    self.drag_hide = Some(drag);
                    return true;
                }
    
            let mouse_down = is_mouse_drag_button_down();
            let quiet_ms = drag.last_motion_at.elapsed().as_millis();
            if should_resume_after_drag(drag.is_system_movesize, mouse_down, quiet_ms) {
                self.drag_hide = None;
                self.refresh(cfg, gfx, muted, quick_switch_open);
                return false;
            }
            true
        }
    
        /// 刷新焦点窗口高亮边框（供 WinEvent、松手落位与极轻量保活巡检调用）。
        /// 仅在确实需要重绘像素（尺寸/样式变化）时才按需构建 SharedGraphics，返回值表示本次是否触发了 D2D 绘制。
        pub fn refresh(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            muted: bool,
            quick_switch_open: bool,
        ) -> bool {
            if !cfg.features.focus_border || muted || quick_switch_open || is_foreground_fullscreen() {
                self.hide();
                return false;
            }
    
            let fg = unsafe { GetForegroundWindow() };
            let target_id = fg.0 as isize;
            if target_id == 0 {
                self.hide();
                return false;
            }
    
            // 若目标窗口刚刚触发最小化/隐藏（280ms 动画窗口期内），直接静默隐藏不追着缩小残影画框
            if self.suppressed_target.0 == target_id
                && self.suppressed_target.1.elapsed().as_millis() < 280
            {
                self.hide();
                return false;
            }
    
            let fg_ex = unsafe { GetWindowLongPtrW(fg, GWL_EXSTYLE) as u32 };
            if unsafe {
                !IsWindow(Some(fg)).as_bool()
                    || !IsWindowVisible(fg).as_bool()
                    || IsIconic(fg).as_bool()
                    || is_hung_window(fg)
                    || is_window_cloaked(fg)
            } || is_layered_zero_alpha(fg, fg_ex)
                || !is_manageable_window(fg, false, &cfg.excluded_apps)
            {
                self.hide();
                return false;
            }
    
            let Some(rect) = get_window_visual_rect(fg) else {
                self.hide();
                return false;
            };
            if is_invalid_or_minimized_rect(rect) || !is_rect_visible_on_any_monitor(rect) {
                self.hide();
                return false;
            }
    
            // 拖动/缩放零滞后状态机：
            // 1) 若当前目标正处于拖拽隐身态，仅记录最新坐标，保持隐身零拖影；切到其他窗口则立刻解除。
            if let Some(mut drag) = self.drag_hide {
                if drag.target_raw == target_id {
                    if rect != drag.last_seen_rect {
                        drag.last_seen_rect = rect;
                        drag.last_motion_at = Instant::now();
                        self.drag_hide = Some(drag);
                        return false;
                    }
                    if !should_resume_after_drag(
                        drag.is_system_movesize,
                        is_mouse_drag_button_down(),
                        drag.last_motion_at.elapsed().as_millis(),
                    ) {
                        return false;
                    }
                    self.drag_hide = None;
                } else {
                    self.drag_hide = None;
                }
            }
    
            // 2) 自绘标题栏拖拽/缩放自动嗅探（微信/Chrome/VS Code/Electron 等不发 MOVESIZESTART）：
            //    当前窗口边框已可见且鼠标左/右键按住并带动窗口位置或尺寸变化 -> 0ms 瞬间隐藏防拖尾！
            if self.visible
                && self.last_target == target_id
                && self.last_rect != rect
                && is_mouse_drag_button_down()
            {
                self.drag_hide = Some(DragHideState {
                    target_raw: target_id,
                    is_system_movesize: false,
                    last_seen_rect: rect,
                    last_motion_at: Instant::now(),
                });
                self.hide_overlay_window_only();
                return false;
            }
    
            let is_zoomed = unsafe { IsZoomed(fg).as_bool() };
            let target_topmost = (fg_ex & WS_EX_TOPMOST.0) != 0;
    
            let accent = resolve_color_or_accent(
                &cfg.focus_border.border_color,
                &cfg.accent_color,
                [0.23, 0.51, 0.96],
            );
            let dpi = get_window_dpi(fg);
            let scale = (dpi as f32 / 96.0).max(1.0);
            let bw = (cfg.focus_border.border_width.clamp(1, 8) as f32 * scale).round();
            let radius = if is_zoomed {
                0.0
            } else {
                cfg.focus_border.corner_radius.clamp(0, 24) as f32 * scale
            };
            let layout = compute_focus_border_layout(
                rect,
                query_monitor_work_bounds(rect),
                bw,
                scale,
                is_zoomed,
            );
            let bx = layout.overlay_x;
            let by = layout.overlay_y;
            let w = layout.overlay_w;
            let h = layout.overlay_h;
            let alpha = cfg.focus_border.opacity.clamp(0.15, 1.0);
    
            let visual_key = RenderedVisualKey {
                w,
                h,
                inset_left_bits: layout.stroke_left.to_bits(),
                inset_top_bits: layout.stroke_top.to_bits(),
                inset_right_bits: layout.stroke_right.to_bits(),
                inset_bottom_bits: layout.stroke_bottom.to_bits(),
                bw_bits: bw.to_bits(),
                radius_bits: radius.to_bits(),
                alpha_bits: alpha.to_bits(),
                accent_bits: [accent[0].to_bits(), accent[1].to_bits(), accent[2].to_bits()],
                is_zoomed,
                scale_bits: scale.to_bits(),
            };
    
            // 零开销早退前必须校验 Z-Order 健康度：
            // 若用户点击微信/资源管理器等触发 Win32 重排导致边框窗掉到目标窗（甚至相邻旁窗）后面，
            // 绝不早退，立刻走下方零重绘路径单次 SetWindowPos 将边框重新紧锚到目标正上方！
            if self.visible
                && self.last_target == target_id
                && self.last_rect == rect
                && self.last_zoomed == is_zoomed
                && self.last_target_topmost == target_topmost
                && self.last_visual_key == Some(visual_key)
                && let Some(bh) = self.overlay_hwnd {
                    if is_border_strictly_above_target(fg, bh, target_topmost) {
                        return false;
                    }
                    let z_anchor = resolve_border_z_anchor(fg, bh, target_topmost);
                    unsafe {
                        if !target_topmost && ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) != 0 {
                            let _ = SetWindowPos(
                                bh,
                                Some(HWND_NOTOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                            );
                        }
                        if target_topmost
                            && ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) == 0
                        {
                            let _ = SetWindowPos(
                                bh,
                                Some(HWND_TOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                            );
                        }
                        let _ = SetWindowPos(
                            bh,
                            Some(z_anchor),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        );
                    }
                    return false;
                }
    
            if self.overlay_hwnd.is_none() {
                self.overlay_hwnd = create_focus_border_window();
                self.last_visual_key = None;
            }
            let Some(bh) = self.overlay_hwnd else {
                self.hide();
                return false;
            };
    
            // 计算精准 Z-Order 锚点：若目标窗口为普通窗则紧贴其正上方（绝不压住右键菜单/输入法）
            let z_anchor = resolve_border_z_anchor(fg, bh, target_topmost);
            let need_redraw = self.last_visual_key != Some(visual_key);
    
            if !need_redraw {
                // 240Hz 零重绘硬件瞬移（如键盘切分屏/跨屏/切同尺寸窗）：单次原子显示+紧锚，绝不再补 ShowWindow 破坏 Z 序！
                unsafe {
                    if !target_topmost
                        && (self.last_target_topmost
                            || ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) != 0)
                    {
                        let _ = SetWindowPos(
                            bh,
                            Some(HWND_NOTOPMOST),
                            bx,
                            by,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        );
                    }
                    if target_topmost
                        && ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) == 0
                    {
                        let _ = SetWindowPos(
                            bh,
                            Some(HWND_TOPMOST),
                            bx,
                            by,
                            0,
                            0,
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                        );
                    }
                    let show_flag = if !self.visible { SWP_SHOWWINDOW } else { Default::default() };
                    let _ = SetWindowPos(
                        bh,
                        Some(z_anchor),
                        bx,
                        by,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | show_flag,
                    );
                }
                self.last_target = target_id;
                self.last_rect = rect;
                self.last_overlay_pos = (bx, by);
                self.last_zoomed = is_zoomed;
                self.last_target_topmost = target_topmost;
                self.visible = true;
                return false;
            }
    
            let Some(g) = SharedGraphics::ensure(gfx) else {
                // 严防旧窗口（如已切走或最小化的微信）残影僵死在屏幕上！
                if self.visible && self.last_target != target_id {
                    self.hide();
                }
                return false;
            };
    
            let _ = g;
            let render_ok = overlay_graphics_renderer().render_border_window(&BorderRenderParams {
                hwnd: bh,
                overlay_x: bx,
                overlay_y: by,
                overlay_w: w,
                overlay_h: h,
                stroke_left: layout.stroke_left,
                stroke_top: layout.stroke_top,
                stroke_right: layout.stroke_right,
                stroke_bottom: layout.stroke_bottom,
                border_width: bw,
                radius,
                color_rgb: accent,
                stroke_alpha: alpha,
                glow_alpha: if is_zoomed { 0.0 } else { alpha * 0.28 },
                glow_width: bw + 2.4 * scale,
                is_zoomed,
            });
    
            if !render_ok {
                if self.visible && self.last_target != target_id {
                    self.hide();
                }
                return false;
            }
    
            unsafe {
                if !target_topmost
                    && (self.last_target_topmost
                        || ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) != 0)
                {
                    let _ = SetWindowPos(
                        bh,
                        Some(HWND_NOTOPMOST),
                        bx,
                        by,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
                if target_topmost
                    && ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) == 0
                {
                    let _ = SetWindowPos(
                        bh,
                        Some(HWND_TOPMOST),
                        bx,
                        by,
                        w,
                        h,
                        SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
                let show_flag = if !self.visible { SWP_SHOWWINDOW } else { Default::default() };
                let _ = SetWindowPos(
                    bh,
                    Some(z_anchor),
                    bx,
                    by,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER | show_flag,
                );
            }
            self.last_target = target_id;
            self.last_rect = rect;
            self.last_overlay_pos = (bx, by);
            self.last_zoomed = is_zoomed;
            self.last_target_topmost = target_topmost;
            self.last_visual_key = Some(visual_key);
            self.visible = true;
            true
        }
    
        /// Action 23: 在目标窗口（默认前台设置窗）外沿即时亮框预览焦点边框或置顶边框参数（持续 1.2s 自动收起）
        pub fn preview_style_on_foreground(
            &mut self,
            color_hex: &str,
            width_px: i32,
            corner_radius: i32,
            opacity: f32,
            cfg: &WindowKitConfig,
            gfx: Option<&SharedGraphics>,
        ) -> bool {
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() || unsafe { !IsWindow(Some(fg)).as_bool() || IsIconic(fg).as_bool() } {
                return false;
            }
            let Some(rect) = get_window_visual_rect(fg) else {
                return false;
            };
            if is_invalid_or_minimized_rect(rect) {
                return false;
            }
            if self.overlay_hwnd.is_none() {
                self.overlay_hwnd = create_focus_border_window();
            }
            let (Some(bh), Some(g)) = (self.overlay_hwnd, gfx) else {
                return false;
            };
    
            let accent = resolve_color_or_accent(color_hex, &cfg.accent_color, [0.23, 0.51, 0.96]);
            let dpi = get_window_dpi(fg);
            let scale = (dpi as f32 / 96.0).max(1.0);
            let is_zoomed = unsafe { IsZoomed(fg).as_bool() };
            let bw = (width_px.clamp(1, 8) as f32 * scale).round();
            let radius = if is_zoomed {
                0.0
            } else {
                corner_radius.clamp(0, 24) as f32 * scale
            };
            let monitor_bounds = query_monitor_work_bounds(rect);
            let layout = compute_focus_border_layout(rect, monitor_bounds, bw, scale, is_zoomed);
            let bx = layout.overlay_x;
            let by = layout.overlay_y;
            let w = layout.overlay_w;
            let h = layout.overlay_h;
            let alpha = opacity.clamp(0.25, 1.0);
    
            let _ = g;
            let ok = overlay_graphics_renderer().render_border_window(&BorderRenderParams {
                hwnd: bh,
                overlay_x: bx,
                overlay_y: by,
                overlay_w: w,
                overlay_h: h,
                stroke_left: layout.stroke_left,
                stroke_top: layout.stroke_top,
                stroke_right: layout.stroke_right,
                stroke_bottom: layout.stroke_bottom,
                border_width: bw,
                radius,
                color_rgb: accent,
                stroke_alpha: alpha,
                glow_alpha: if is_zoomed { 0.0 } else { alpha * 0.30 },
                glow_width: bw + 3.0 * scale,
                is_zoomed,
            });
            if !ok {
                return false;
            }
            unsafe {
                let _ = SetWindowPos(
                    bh,
                    Some(HWND_TOPMOST),
                    bx,
                    by,
                    w,
                    h,
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                );
            }
            self.drag_hide = None;
            self.visible = true;
            self.last_target = 0; // 预览结束后刷新时重新评估
            self.last_visual_key = None;
            self.last_target_topmost = true;
            true
        }
    
        /// 仅隐藏浮层窗口本身，保留 `drag_hide` 状态与缓存的 `last_visual_key` 供松手瞬间零重绘复现
        fn hide_overlay_window_only(&mut self) {
            if self.visible {
                if let Some(bh) = self.overlay_hwnd {
                    unsafe {
                        if IsWindow(Some(bh)).as_bool() {
                            let _ = ShowWindow(bh, SW_HIDE);
                        }
                    }
                }
                self.visible = false;
            }
        }
    
        pub fn hide(&mut self) {
            self.drag_hide = None;
            if self.visible {
                if let Some(bh) = self.overlay_hwnd {
                    unsafe {
                        if IsWindow(Some(bh)).as_bool() {
                            let _ = ShowWindow(bh, SW_HIDE);
                        }
                    }
                }
                self.visible = false;
                self.last_target = 0;
                self.last_rect = RectI::default();
                self.last_zoomed = false;
            }
        }
    
        pub fn destroy(&mut self) {
            self.drag_hide = None;
            if let Some(bh) = self.overlay_hwnd.take() {
                unsafe {
                    if IsWindow(Some(bh)).as_bool() {
                        let _ = DestroyWindow(bh);
                    }
                }
            }
            self.visible = false;
            self.last_target = 0;
            self.last_rect = RectI::default();
            self.last_zoomed = false;
            self.last_visual_key = None;
        }
    }

    impl Default for FocusBorderManager {
        fn default() -> Self {
            Self::new()
        }
    }
    
    impl Drop for FocusBorderManager {
        fn drop(&mut self) {
            self.destroy();
        }
    }
    
    /// 验证焦点/置顶边框窗是否真实处于目标窗口正上方（且同属正确置顶带、未掉到目标窗或旁窗后面）
    pub(crate) fn is_border_strictly_above_target(
        fg: HWND,
        border_hwnd: HWND,
        target_topmost: bool,
    ) -> bool {
        unsafe {
            if !IsWindow(Some(border_hwnd)).as_bool() || !IsWindowVisible(border_hwnd).as_bool() {
                return false;
            }
            let bh_topmost = ((GetWindowLongPtrW(border_hwnd, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) != 0;
            if bh_topmost != target_topmost {
                return false;
            }
            // 从 fg 沿 GW_HWNDPREV 向上回溯：若未遇实体普通遮挡窗即找到 border_hwnd，说明边框严丝合缝位于 fg 正上方
            let mut cur = GetWindow(fg, GW_HWNDPREV).unwrap_or_default();
            let mut steps = 0;
            while !cur.0.is_null() && steps < 64 {
                steps += 1;
                if cur == border_hwnd {
                    return true;
                }
                if IsWindowVisible(cur).as_bool() && !is_window_cloaked(cur) {
                    let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
                    let cur_topmost = (ex & WS_EX_TOPMOST.0) != 0;
                    if cur_topmost == target_topmost
                        && !is_layered_zero_alpha(cur, ex)
                        && (ex & WS_EX_TRANSPARENT.0) == 0
                    {
                        // 中间夹进了另一个同层实体窗口，说明边框已落后失锚
                        return false;
                    }
                }
                cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
            }
            false
        }
    }
    
    /// 求解边框最精准的 Z-Order 插入锚点：
    /// - 在目标窗口所属层级带（置顶带或普通带）内沿 GW_HWNDPREV 跳过不可见/透明穿透/0 透明度/Cloaked 幽灵工具窗，
    ///   寻找其正上方最近一个同层实体窗并紧贴插入其下方（即严丝合缝位于目标窗口正上方）；
    /// - 若目标窗口本身已是所属带最顶层，则返回 HWND_TOPMOST（置顶带）或 HWND_TOP（普通带）。
    pub(crate) fn resolve_border_z_anchor(fg: HWND, border_hwnd: HWND, target_topmost: bool) -> HWND {
        unsafe {
            let mut cur = GetWindow(fg, GW_HWNDPREV).unwrap_or_default();
            let mut steps = 0;
            while !cur.0.is_null() && steps < 64 {
                steps += 1;
                if cur == border_hwnd {
                    cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
                    continue;
                }
                if IsWindowVisible(cur).as_bool() && !is_window_cloaked(cur) {
                    let ex = GetWindowLongPtrW(cur, GWL_EXSTYLE) as u32;
                    let cur_topmost = (ex & WS_EX_TOPMOST.0) != 0;
                    if cur_topmost == target_topmost
                        && (ex & WS_EX_TRANSPARENT.0) == 0
                        && !is_layered_zero_alpha(cur, ex)
                    {
                        return cur;
                    }
                }
                cur = GetWindow(cur, GW_HWNDPREV).unwrap_or_default();
            }
        }
        if target_topmost {
            HWND_TOPMOST
        } else {
            HWND_TOP
        }
    }
    
    fn ensure_focus_border_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(FOCUS_BORDER_WINDOW_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(focus_border_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }
    
    fn create_focus_border_window() -> Option<HWND> {
        ensure_focus_border_class();
        unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(FOCUS_BORDER_WINDOW_CLASS);
            // 不再写死 WS_EX_TOPMOST，改由 resolve_border_z_anchor 按目标窗口层级动态精准贴合
            let ex_style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            CreateWindowExW(
                ex_style,
                PCWSTR(cls.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(hinst),
                None,
            )
            .ok()
        }
    }
    
    unsafe extern "system" fn focus_border_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}
#[cfg(feature = "windows-pal")]
pub use win_impl::{FocusBorderManager, is_mouse_drag_button_down, is_layered_zero_alpha, is_rect_visible_on_any_monitor};
#[cfg(feature = "windows-pal")]
pub(crate) use win_impl::{is_border_strictly_above_target, resolve_border_z_anchor};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_offscreen_minimized_sentinel_rects_immediately() {
        assert!(is_invalid_or_minimized_rect(RectI::from_xywh(-32000, -32000, 160, 28)));
        assert!(is_invalid_or_minimized_rect(RectI::from_xywh(100, 100, 20, 20)));
        assert!(!is_invalid_or_minimized_rect(RectI::from_xywh(120, 80, 1024, 720)));
    }

    #[test]
    fn drag_hide_resumes_immediately_after_mouse_release_and_never_while_holding() {
        assert!(!should_resume_after_drag(false, true, 500));
        assert!(!should_resume_after_drag(true, true, 500));
        assert!(!should_resume_after_drag(false, false, 10));
        assert!(should_resume_after_drag(false, false, 24));
        assert!(!should_resume_after_drag(true, false, 80));
        assert!(should_resume_after_drag(true, false, 140));
    }

    #[test]
    fn focus_border_layout_straddles_visual_edges_and_clamps_monitor_boundaries() {
        let mon = RectI::new(0, 0, 1920, 1040);

        // 1. 屏幕内部常规窗口：四边均匀外扩容纳柔光晕，描边骑跨窗口边界清晰可见
        let mid = RectI::from_xywh(200, 160, 800, 600);
        let lay_mid = compute_focus_border_layout(mid, Some(mon), 2.0, 1.0, false);
        assert_eq!(lay_mid.overlay_x, 195);
        assert_eq!(lay_mid.overlay_y, 155);
        assert_eq!(lay_mid.overlay_w, 810);
        assert_eq!(lay_mid.overlay_h, 610);
        assert!((lay_mid.stroke_left - 4.5).abs() < 0.01);
        assert!((lay_mid.stroke_right - (810.0 - 4.5)).abs() < 0.01);

        // 2. 右下贴边窗口（紧贴屏右缘与任务栏顶缘）：贴边两侧自动零外扩并内缩至 half_bw，四边绝不被截断
        let edge = RectI::new(1120, 440, 1920, 1040);
        let lay_edge = compute_focus_border_layout(edge, Some(mon), 2.0, 1.0, false);
        assert_eq!(lay_edge.overlay_x, 1115);
        assert_eq!(lay_edge.overlay_y, 435);
        assert_eq!(lay_edge.overlay_x + lay_edge.overlay_w, 1920);
        assert_eq!(lay_edge.overlay_y + lay_edge.overlay_h, 1040);
        assert!(lay_edge.stroke_right <= lay_edge.overlay_w as f32 - 1.0 + 0.01);
        assert!(lay_edge.stroke_bottom <= lay_edge.overlay_h as f32 - 1.0 + 0.01);

        // 3. 最大化窗口：严格贴合内缘且零溢出副屏
        let lay_max = compute_focus_border_layout(mon, Some(mon), 3.0, 1.5, true);
        assert_eq!(lay_max.overlay_x, 0);
        assert_eq!(lay_max.overlay_y, 0);
        assert_eq!(lay_max.overlay_w, 1920);
        assert_eq!(lay_max.overlay_h, 1040);
        assert!((lay_max.stroke_left - 1.5).abs() < 0.01);
    }
}
