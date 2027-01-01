// ─────────────────────────────────────────────────────────────────────────────
// features/always_on_top.rs — 窗口置顶与自适应微光边框引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{
    AOT_RESULT_FAILED_PERMISSION, AOT_RESULT_PINNED, AOT_RESULT_UNPINNED,
};

#[cfg(feature = "windows-pal")]
use crate::core::config::{resolve_color_or_accent, WindowKitConfig};
#[cfg(feature = "windows-pal")]
use crate::core::constants::{
    ANIM_AOT_PULSE_MS, HOST_ALWAYS_ON_TOP_RESULT_MSG_NAME, HOST_MESSAGE_WINDOW_CLASS,
    PIN_BORDER_WINDOW_CLASS,
};
#[cfg(feature = "windows-pal")]
use crate::core::geometry::RectI;
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    get_window_dpi, get_window_visual_rect, is_foreground_fullscreen, is_hung_window,
    is_manageable_window, is_window_cloaked, resolve_foreground_or_target_hwnd, to_wide,
};
#[cfg(feature = "windows-pal")]
use crate::features::focus_border::{
    compute_focus_border_layout, is_border_strictly_above_target, is_invalid_or_minimized_rect,
    is_layered_zero_alpha, is_mouse_drag_button_down, is_rect_visible_on_any_monitor,
    query_monitor_work_bounds, resolve_border_z_anchor, should_resume_after_drag,
};
#[cfg(feature = "windows-pal")]
use crate::pal::{ease_out_cubic, overlay_graphics_renderer, BorderRenderParams, SharedGraphics};
#[cfg(feature = "windows-pal")]
use crate::{wk_info, wk_warn};
#[cfg(feature = "windows-pal")]
use std::collections::HashMap;
#[cfg(feature = "windows-pal")]
use std::sync::Once;
#[cfg(feature = "windows-pal")]
use std::time::Instant;
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetForegroundWindow,
    GetWindowLongPtrW, IsIconic, IsWindow, IsWindowVisible, IsZoomed, LoadCursorW, PostMessageW,
    RegisterClassExW, RegisterWindowMessageW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW,
    GWL_EXSTYLE, HWND_NOTOPMOST, HWND_TOPMOST, IDC_ARROW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_SHOWWINDOW, SW_HIDE, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlwaysOnTopToggleOutcome {
    Pinned,
    Unpinned,
    FailedPermission,
    Ignored,
}

impl AlwaysOnTopToggleOutcome {
    /// 转换为回告 Tools3000 宿主的 WPARAM 状态码（Ignored 不触发 Toast）
    pub fn to_host_code(self) -> Option<usize> {
        match self {
            Self::Pinned => Some(AOT_RESULT_PINNED),
            Self::Unpinned => Some(AOT_RESULT_UNPINNED),
            Self::FailedPermission => Some(AOT_RESULT_FAILED_PERMISSION),
            Self::Ignored => None,
        }
    }
}

/// 根据切换前后的真实 WS_EX_TOPMOST 位与 SetWindowPos 返回值，精确归类置顶结果。
/// 针对管理员提权目标窗口（UIPI 拦截），SetWindowPos 可能返回 Err 或返回 Ok 但未真正改变样式位，
/// 统一判定为 FailedPermission 以给出明确提示而非盲切假边框。
pub fn classify_topmost_toggle_outcome(
    was_topmost: bool,
    set_pos_ok: bool,
    is_now_topmost: bool,
) -> AlwaysOnTopToggleOutcome {
    if was_topmost {
        if set_pos_ok && !is_now_topmost {
            AlwaysOnTopToggleOutcome::Unpinned
        } else {
            AlwaysOnTopToggleOutcome::FailedPermission
        }
    } else if set_pos_ok && is_now_topmost {
        AlwaysOnTopToggleOutcome::Pinned
    } else {
        AlwaysOnTopToggleOutcome::FailedPermission
    }
}

/// 通过宿主隐藏消息窗口异步回告置顶切换结果（零磁盘 I/O、零阻塞、不抢焦点）
#[cfg(feature = "windows-pal")]
mod win_impl {
    use super::*;
    pub fn notify_host_always_on_top_result(
        target_hwnd: HWND,
        outcome: AlwaysOnTopToggleOutcome,
        trace_id: &str,
    ) -> bool {
        let Some(code) = outcome.to_host_code() else {
            return false;
        };
        let mut ev = crate::core::json::JsonValue::object();
        ev.insert("code", crate::core::json::JsonValue::from_usize(code));
        ev.insert(
            "hwnd",
            crate::core::json::JsonValue::from_i64(target_hwnd.0 as i64),
        );
        if crate::pal::emit_host_event("alwaysOnTopResult", &ev.to_string_compact()) {
            return true;
        }
        let host_cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
        let msg_wide = to_wide(HOST_ALWAYS_ON_TOP_RESULT_MSG_NAME);
        let ok = unsafe {
            match FindWindowW(PCWSTR(host_cls.as_ptr()), PCWSTR::null()) {
                Ok(host_hwnd) if !host_hwnd.0.is_null() && IsWindow(Some(host_hwnd)).as_bool() => {
                    let msg_id = RegisterWindowMessageW(PCWSTR(msg_wide.as_ptr()));
                    if msg_id == 0 {
                        false
                    } else {
                        PostMessageW(
                            Some(host_hwnd),
                            msg_id,
                            WPARAM(code),
                            LPARAM(target_hwnd.0 as isize),
                        )
                        .is_ok()
                    }
                }
                _ => false,
            }
        };
        wk_info!(
            trace_id,
            "alwaysOnTop",
            "notified host outcome={:?} hwnd=0x{:x} ok={}",
            outcome,
            target_hwnd.0 as isize,
            ok
        );
        ok
    }
    
    struct PinnedEntry {
        target: HWND,
        border_hwnd: Option<HWND>,
        last_rect: RectI,
        last_zoomed: bool,
        last_visible: bool,
        last_rendered_size: (i32, i32),
        /// 置顶开启瞬间触发的 230ms 柔和光晕脉冲计时器（收敛后立即清空，静止 0 CPU）
        pulse_started: Option<Instant>,
        /// 拖动/缩放期零滞后隐身态：(is_system_movesize, last_seen_rect, last_motion_at)
        drag_hidden: Option<(bool, RectI, Instant)>,
    }
    
    pub struct AlwaysOnTopManager {
        pinned: HashMap<isize, PinnedEntry>,
    }
    
    impl AlwaysOnTopManager {
        pub fn new() -> Self {
            Self {
                pinned: HashMap::new(),
            }
        }
    
        pub fn pinned_count(&self) -> usize {
            self.pinned.len()
        }
    
        pub fn has_active_animation(&self) -> bool {
            self.pinned
                .values()
                .any(|e| e.pulse_started.is_some() || e.drag_hidden.is_some())
        }
    
        /// 拖动/缩放已置顶窗口瞬间 0ms 隐藏边框（对标微软 PowerToys AlwaysOnTop，杜绝拖影滞后）
        pub fn on_move_size_start(&mut self, hwnd: HWND) {
            let key = hwnd.0 as isize;
            if let Some(entry) = self.pinned.get_mut(&key) {
                let rect = get_window_visual_rect(hwnd).unwrap_or(entry.last_rect);
                entry.drag_hidden = Some((true, rect, Instant::now()));
                if entry.last_visible {
                    if let Some(bh) = entry.border_hwnd {
                        unsafe {
                            let _ = ShowWindow(bh, SW_HIDE);
                        }
                    }
                    entry.last_visible = false;
                }
            }
        }
    
        pub fn on_move_size_end(&mut self, hwnd: HWND) {
            let key = hwnd.0 as isize;
            if let Some(entry) = self.pinned.get_mut(&key) {
                entry.drag_hidden = None;
            }
        }
    
        /// 强制将指定窗口设为置顶状态（用于 Workspaces 场景态置顶叠加）
        pub fn ensure_pinned_hwnd(
            &mut self,
            hwnd: HWND,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            trace_id: &str,
        ) -> bool {
            if hwnd.0.is_null() || !is_manageable_window(hwnd, false, &cfg.excluded_apps) {
                return false;
            }
            let key = hwnd.0 as isize;
            let set_ok = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
                .is_ok()
            };
            let is_now_topmost =
                (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 } & WS_EX_TOPMOST.0) != 0;
            if !set_ok || !is_now_topmost {
                wk_warn!(
                    trace_id,
                    "alwaysOnTop",
                    "workspace-pin denied (possibly elevated target) hwnd=0x{:x} set_ok={} topmost={}",
                    key,
                    set_ok,
                    is_now_topmost
                );
                return false;
            }
            if let std::collections::hash_map::Entry::Vacant(e) = self.pinned.entry(key) {
                let border_hwnd = if cfg.always_on_top.show_border {
                    create_border_window()
                } else {
                    None
                };
                e.insert(PinnedEntry {
                        target: hwnd,
                        border_hwnd,
                        last_rect: RectI::default(),
                        last_zoomed: false,
                        last_visible: false,
                        last_rendered_size: (0, 0),
                        pulse_started: Some(Instant::now()),
                        drag_hidden: None,
                    });
                wk_info!(trace_id, "alwaysOnTop", "workspace-pinned hwnd=0x{:x}", key);
            }
            self.sync_borders(cfg, gfx, false);
            true
        }
    
        /// 切换指定目标窗口的置顶状态，真实校验 SetWindowPos 与最终 WS_EX_TOPMOST 位。
        /// 支持由宿主 WindowKitController 定向透传 HWND 或由 QuickSwitch / 全局热键直接调用。
        pub fn toggle_window(
            &mut self,
            target_hwnd: HWND,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            trace_id: &str,
        ) -> AlwaysOnTopToggleOutcome {
            if target_hwnd.0.is_null()
                || !unsafe { IsWindow(Some(target_hwnd)).as_bool() }
                || !is_manageable_window(target_hwnd, false, &cfg.excluded_apps)
            {
                return AlwaysOnTopToggleOutcome::Ignored;
            }
            let key = target_hwnd.0 as isize;
            let ex_style = unsafe { GetWindowLongPtrW(target_hwnd, GWL_EXSTYLE) as u32 };
            let is_currently_topmost = (ex_style & WS_EX_TOPMOST.0) != 0;
    
            if is_currently_topmost || self.pinned.contains_key(&key) {
                // 若外部工具已提前取消置顶，则直接清理本地边框并返回 Unpinned
                if !is_currently_topmost {
                    if let Some(entry) = self.pinned.remove(&key) {
                        destroy_border_hwnd(entry.border_hwnd);
                    }
                    wk_info!(
                        trace_id,
                        "alwaysOnTop",
                        "unpinned (already non-topmost) hwnd=0x{:x}",
                        key
                    );
                    return AlwaysOnTopToggleOutcome::Unpinned;
                }
    
                let set_ok = unsafe {
                    SetWindowPos(
                        target_hwnd,
                        Some(HWND_NOTOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                    .is_ok()
                };
                let is_now_topmost = (unsafe { GetWindowLongPtrW(target_hwnd, GWL_EXSTYLE) as u32 }
                    & WS_EX_TOPMOST.0)
                    != 0;
                let outcome = classify_topmost_toggle_outcome(true, set_ok, is_now_topmost);
                if outcome == AlwaysOnTopToggleOutcome::Unpinned {
                    if let Some(entry) = self.pinned.remove(&key) {
                        destroy_border_hwnd(entry.border_hwnd);
                    }
                    wk_info!(trace_id, "alwaysOnTop", "unpinned hwnd=0x{:x}", key);
                } else {
                    wk_warn!(
                        trace_id,
                        "alwaysOnTop",
                        "unpin failed (possibly elevated target) hwnd=0x{:x} set_ok={} topmost={}",
                        key,
                        set_ok,
                        is_now_topmost
                    );
                }
                outcome
            } else {
                let set_ok = unsafe {
                    SetWindowPos(
                        target_hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                    .is_ok()
                };
                let is_now_topmost = (unsafe { GetWindowLongPtrW(target_hwnd, GWL_EXSTYLE) as u32 }
                    & WS_EX_TOPMOST.0)
                    != 0;
                let outcome = classify_topmost_toggle_outcome(false, set_ok, is_now_topmost);
                if outcome == AlwaysOnTopToggleOutcome::Pinned {
                    let border_hwnd = if cfg.always_on_top.show_border {
                        create_border_window()
                    } else {
                        None
                    };
                    self.pinned.insert(
                        key,
                        PinnedEntry {
                            target: target_hwnd,
                            border_hwnd,
                            last_rect: RectI::default(),
                            last_zoomed: false,
                            last_visible: false,
                            last_rendered_size: (0, 0),
                            pulse_started: Some(Instant::now()),
                            drag_hidden: None,
                        },
                    );
                    wk_info!(trace_id, "alwaysOnTop", "pinned hwnd=0x{:x}", key);
                    self.sync_borders(cfg, gfx, false);
                } else {
                    wk_warn!(
                        trace_id,
                        "alwaysOnTop",
                        "pin failed (possibly elevated target) hwnd=0x{:x} set_ok={} topmost={}",
                        key,
                        set_ok,
                        is_now_topmost
                    );
                }
                outcome
            }
        }
    
        /// 切换当前前台合法用户窗口的置顶状态（返回解析到的目标窗口句柄与精确切换结果）
        pub fn toggle_foreground(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            trace_id: &str,
        ) -> (HWND, AlwaysOnTopToggleOutcome) {
            let fg = resolve_foreground_or_target_hwnd();
            let outcome = self.toggle_window(fg, cfg, gfx, trace_id);
            (fg, outcome)
        }
    
        /// 动画帧驱动：仅在刚置顶后的 230ms 内执行光晕收束，收敛后自动结束返回 false
        pub fn tick_animation(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            muted: bool,
        ) -> bool {
            if !self.has_active_animation() {
                return false;
            }
            self.sync_borders(cfg, gfx, muted);
            self.has_active_animation()
        }
    
        /// 同步所有已置顶窗口的边框位置与可见性（仅在确实需要重绘像素时才按需构建 SharedGraphics）。
        /// 返回值表示本次巡检是否发生了至少一次 D2D 像素重绘。
        pub fn sync_borders(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            muted: bool,
        ) -> bool {
            if self.pinned.is_empty() {
                return false;
            }
            let mut did_redraw = false;
            let mut stale_keys = Vec::new();
            let border_color = resolve_color_or_accent(
                &cfg.always_on_top.border_color,
                &cfg.accent_color,
                [0.96, 0.62, 0.04],
            );
            let fg_now = unsafe { GetForegroundWindow() };
            let fg_is_fullscreen = is_foreground_fullscreen();
            let show_border = cfg.always_on_top.show_border && cfg.features.always_on_top && !muted;
    
            for (&key, entry) in self.pinned.iter_mut() {
                let valid = unsafe { IsWindow(Some(entry.target)).as_bool() };
                if !valid {
                    stale_keys.push(key);
                    continue;
                }
                let ex_style = unsafe { GetWindowLongPtrW(entry.target, GWL_EXSTYLE) as u32 };
                if (ex_style & WS_EX_TOPMOST.0) == 0 {
                    // 用户通过外部工具取消了置顶
                    stale_keys.push(key);
                    continue;
                }
    
                // 对标 PowerToys AlwaysOnTop：检测 DWMWA_CLOAKED（切虚拟桌面自动隐去）、最小化、零透明与独占全屏避让
                let occluded_by_fullscreen = fg_is_fullscreen && fg_now != entry.target;
                let visible_target = unsafe {
                    IsWindowVisible(entry.target).as_bool()
                        && !IsIconic(entry.target).as_bool()
                        && !is_hung_window(entry.target)
                        && !is_window_cloaked(entry.target)
                        && !is_layered_zero_alpha(entry.target, ex_style)
                        && !occluded_by_fullscreen
                };
    
                if !show_border || !visible_target {
                    entry.pulse_started = None;
                    entry.drag_hidden = None;
                    if entry.last_visible {
                        if let Some(bh) = entry.border_hwnd {
                            unsafe {
                                let _ = ShowWindow(bh, SW_HIDE);
                            }
                        }
                        entry.last_visible = false;
                    }
                    continue;
                }
    
                let Some(rect) = get_window_visual_rect(entry.target) else {
                    continue;
                };
                if is_invalid_or_minimized_rect(rect) || !is_rect_visible_on_any_monitor(rect) {
                    if entry.last_visible {
                        if let Some(bh) = entry.border_hwnd {
                            unsafe {
                                let _ = ShowWindow(bh, SW_HIDE);
                            }
                        }
                        entry.last_visible = false;
                    }
                    continue;
                }
    
                // 拖动/缩放零滞后抑制（支持标准 MOVESIZE 及自绘标题栏拖拽）
                let mouse_down = is_mouse_drag_button_down();
                if let Some((is_sys, last_seen, last_at)) = entry.drag_hidden {
                    if rect != last_seen {
                        entry.drag_hidden = Some((is_sys, rect, Instant::now()));
                        continue;
                    }
                    if !should_resume_after_drag(is_sys, mouse_down, last_at.elapsed().as_millis()) {
                        continue;
                    }
                    entry.drag_hidden = None;
                } else if entry.last_visible && rect != entry.last_rect && mouse_down {
                    entry.drag_hidden = Some((false, rect, Instant::now()));
                    if let Some(bh) = entry.border_hwnd {
                        unsafe {
                            let _ = ShowWindow(bh, SW_HIDE);
                        }
                    }
                    entry.last_visible = false;
                    continue;
                }
    
                if entry.border_hwnd.is_none() {
                    entry.border_hwnd = create_border_window();
                    entry.last_rendered_size = (0, 0);
                }
                let Some(bh) = entry.border_hwnd else {
                    continue;
                };
    
                let is_zoomed = unsafe { IsZoomed(entry.target).as_bool() };
                let pulse_factor = if let Some(started) = entry.pulse_started {
                    let elapsed = started.elapsed().as_secs_f32() * 1000.0;
                    if elapsed >= ANIM_AOT_PULSE_MS {
                        entry.pulse_started = None;
                        0.0
                    } else {
                        1.0 - ease_out_cubic(elapsed / ANIM_AOT_PULSE_MS)
                    }
                } else {
                    0.0
                };
    
                if rect == entry.last_rect
                    && is_zoomed == entry.last_zoomed
                    && entry.last_visible
                    && entry.pulse_started.is_none()
                {
                    if is_border_strictly_above_target(entry.target, bh, true) {
                        continue;
                    }
                    let z_anchor = resolve_border_z_anchor(entry.target, bh, true);
                    unsafe {
                        if ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) == 0 {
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
                    continue;
                }
    
                let dpi = get_window_dpi(entry.target);
                let scale = (dpi as f32 / 96.0).max(1.0);
                let base_bw = (cfg.always_on_top.border_width.clamp(1, 8) as f32 * scale).round();
                let bw = base_bw + pulse_factor * 1.8 * scale;
                let monitor_bounds = query_monitor_work_bounds(rect);
                let layout = compute_focus_border_layout(rect, monitor_bounds, base_bw, scale, is_zoomed);
                let bx = layout.overlay_x;
                let by = layout.overlay_y;
                let w = layout.overlay_w;
                let h = layout.overlay_h;
                let radius = if is_zoomed { 0.0 } else { 8.0 * scale };
    
                let need_redraw = entry.pulse_started.is_some()
                    || entry.last_rendered_size != (w, h)
                    || entry.last_zoomed != is_zoomed;
    
                if need_redraw {
                    let Some(g) = SharedGraphics::ensure(gfx) else {
                        continue;
                    };
                    let _ = g;
                    let glow_alpha = if is_zoomed { 0.0 } else { 0.16 + pulse_factor * 0.34 };
                    let glow_width = bw + (2.5 + pulse_factor * 3.0) * scale;
                    let _ = overlay_graphics_renderer().render_border_window(&BorderRenderParams {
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
                        color_rgb: border_color,
                        stroke_alpha: 0.94,
                        glow_alpha,
                        glow_width,
                        is_zoomed,
                    });
                    entry.last_rendered_size = (w, h);
                    did_redraw = true;
                }
    
                let z_anchor = resolve_border_z_anchor(entry.target, bh, true);
                unsafe {
                    if ((GetWindowLongPtrW(bh, GWL_EXSTYLE) as u32) & WS_EX_TOPMOST.0) == 0 {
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
                    let show_flag = if !entry.last_visible { SWP_SHOWWINDOW } else { Default::default() };
                    let _ = SetWindowPos(
                        bh,
                        Some(z_anchor),
                        bx,
                        by,
                        w,
                        h,
                        if need_redraw {
                            SWP_NOACTIVATE | SWP_NOOWNERZORDER | show_flag
                        } else {
                            SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | show_flag
                        },
                    );
                }
                entry.last_rect = rect;
                entry.last_zoomed = is_zoomed;
                entry.last_visible = true;
            }
    
            for k in stale_keys {
                if let Some(entry) = self.pinned.remove(&k) {
                    destroy_border_hwnd(entry.border_hwnd);
                }
            }
            did_redraw
        }
    
        /// 隐藏并释放所有边框窗口（不撤销用户主动设置的置顶，防止打断用户工作流；仅在关闭边框时清理覆盖层）
        pub fn cleanup_overlays(&mut self) {
            for (_, entry) in self.pinned.drain() {
                destroy_border_hwnd(entry.border_hwnd);
            }
        }
    }

    impl Default for AlwaysOnTopManager {
        fn default() -> Self {
            Self::new()
        }
    }
    
    impl Drop for AlwaysOnTopManager {
        fn drop(&mut self) {
            self.cleanup_overlays();
        }
    }
    
    fn destroy_border_hwnd(hwnd: Option<HWND>) {
        if let Some(h) = hwnd {
            unsafe {
                if IsWindow(Some(h)).as_bool() {
                    let _ = DestroyWindow(h);
                }
            }
        }
    }
    
    fn ensure_pin_border_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(PIN_BORDER_WINDOW_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(pin_border_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }
    
    fn create_border_window() -> Option<HWND> {
        ensure_pin_border_class();
        unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(PIN_BORDER_WINDOW_CLASS);
            let ex_style = WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE;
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
    
    unsafe extern "system" fn pin_border_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

#[cfg(feature = "windows-pal")]
pub use win_impl::{notify_host_always_on_top_result, AlwaysOnTopManager};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_pin_succeeds_only_when_api_ok_and_topmost_bit_set() {
        assert_eq!(
            classify_topmost_toggle_outcome(false, true, true),
            AlwaysOnTopToggleOutcome::Pinned
        );
        assert_eq!(
            classify_topmost_toggle_outcome(false, false, false),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
        assert_eq!(
            classify_topmost_toggle_outcome(false, true, false),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
        assert_eq!(
            classify_topmost_toggle_outcome(false, false, true),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
    }

    #[test]
    fn classify_unpin_succeeds_only_when_api_ok_and_topmost_bit_cleared() {
        assert_eq!(
            classify_topmost_toggle_outcome(true, true, false),
            AlwaysOnTopToggleOutcome::Unpinned
        );
        assert_eq!(
            classify_topmost_toggle_outcome(true, false, true),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
        assert_eq!(
            classify_topmost_toggle_outcome(true, true, true),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
        assert_eq!(
            classify_topmost_toggle_outcome(true, false, false),
            AlwaysOnTopToggleOutcome::FailedPermission
        );
    }

    #[test]
    fn host_outcome_codes_match_ipc_contract() {
        assert_eq!(
            AlwaysOnTopToggleOutcome::Pinned.to_host_code(),
            Some(AOT_RESULT_PINNED)
        );
        assert_eq!(
            AlwaysOnTopToggleOutcome::Unpinned.to_host_code(),
            Some(AOT_RESULT_UNPINNED)
        );
        assert_eq!(
            AlwaysOnTopToggleOutcome::FailedPermission.to_host_code(),
            Some(AOT_RESULT_FAILED_PERMISSION)
        );
        assert_eq!(AlwaysOnTopToggleOutcome::Ignored.to_host_code(), None);
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn toggle_window_ignores_null_hwnd_without_mutating_state() {
        let mut mgr = AlwaysOnTopManager::new();
        let cfg = WindowKitConfig::default();
        let mut gfx = None;
        let outcome = mgr.toggle_window(HWND::default(), &cfg, &mut gfx, "test");
        assert_eq!(outcome, AlwaysOnTopToggleOutcome::Ignored);
        assert_eq!(mgr.pinned_count(), 0);
    }
}
