// ─────────────────────────────────────────────────────────────────────────────
// drag_move.rs — 跨 UI 引擎通用层无焦指针直拖原语（方案 A）
//
// 领域背景与世界级做法（对齐 Windows Win+V / Ditto / Floating Toolbar）：
//   - 无焦点悬浮窗（`WS_EX_NOACTIVATE`）若依赖 `PostMessageW(WM_SYSCOMMAND, SC_MOVE|HTCAPTION)`
//     拖移，内核要求窗口先处于前景激活态；在 Medium-IL 进程或 `WM_MOUSEACTIVATE -> MA_NOACTIVATE`
//     下会被 Windows 前景锁静默中止，导致必须先点进输入框激活才能拖窗。
//   - 本模块提供零抢焦、零 `SWP_FRAMECHANGED`、零前景锁依赖的通用指针增量直拖会话：
//     按下可拖区域时通过 `SetCapture(hwnd)` 捕获指针，在 `WM_MOUSEMOVE` 中以屏幕物理像素增量
//     直接 `SetWindowPos(..., SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER)`
//     跟手平移，并支持跨混合 DPI 显示器比例重锚、虚拟桌面安全钳制与 `Esc`/右键取消回退。
//   - 拖移全过程不抢占目标应用（IDE / Word / 浏览器）的输入光标焦点。
// ─────────────────────────────────────────────────────────────────────────────

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetSystemMetrics, GetWindowRect, IsWindow, IsZoomed, KillTimer, SetTimer,
    SetWindowPos, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER,
};

/// 通用无焦直拖内部高刷追踪定时器 ID（8ms / 125Hz）：
/// Windows 内核 `SetCapture` 在非前景 `WS_EX_NOACTIVATE` 窗口上无法捕获窗外鼠标事件；
/// 叠加 8ms 轻量定时器采样全局 `GetCursorPos` + `GetAsyncKeyState`，兼顾窗内 0ms 零延迟跟手与
/// 极速甩动越界、跨高权限前景窗时 100% 不丢帧、不漏松手。
pub const NO_ACTIVATE_DRAG_TIMER_ID: usize = 0x5433_444D; // "T3DM"
pub const NO_ACTIVATE_DRAG_TIMER_MS: u32 = 8;

/// 水平方向至少保留在虚拟桌面内的可视抓手宽度（物理像素），防窗口完全拖出屏幕丢失。
pub const NO_ACTIVATE_DRAG_MIN_VISIBLE_X_PX: i32 = 64;
/// 顶部拖栏至少保留在虚拟桌面内的可视高度（物理像素），防标题栏被拖至任务栏下方或顶边之外。
pub const NO_ACTIVATE_DRAG_MIN_VISIBLE_Y_PX: i32 = 36;

/// 无焦直拖会话单步推进结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoActivateDragStep {
    /// 当前未处于直拖会话，调用方按常规消息继续分发。
    NotActive,
    /// 本帧窗口已平滑移动到新坐标。
    Moved { left: i32, top: i32 },
    /// 仍在拖拽中，但光标未产生新的整数像素位移。
    Unchanged,
    /// 检测到物理主键已松开，会话已自动收尾（`moved` 指示是否发生过实际位移）。
    Finished { moved: bool },
    /// 检测到用户按 `Esc` 或点击副键取消本次拖拽，窗口已无焦还原至起拖原点。
    Cancelled,
}

/// `WM_MOUSEMOVE` `wParam` 物理键位掩码（与 Win32 `MK_LBUTTON` / `MK_RBUTTON` 对齐）。
pub const MK_LBUTTON_FLAG: u32 = 0x0001;
pub const MK_RBUTTON_FLAG: u32 = 0x0002;

/// 纯判定：`WM_MOUSEMOVE` 携带的内核 `wParam` 按键位对无焦直拖会话的指令。
/// 在跨 UIPI 场景（Medium-IL 窗位于 High-IL 前景窗之上）下，`GetAsyncKeyState` 会被内核清零，
/// 但 `WM_MOUSEMOVE` `wParam` 仍由内核如实注入，可 100% 精准判定松手与右键取消。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoActivateDragMouseEval {
    Continue,
    Release,
    Cancel,
}

/// 纯函数：根据 `WM_MOUSEMOVE` `wParam` 与左右键互换标志解析拖拽延续/松手/取消动作。
#[inline]
pub const fn evaluate_no_activate_drag_mouse_move_flags(
    wparam_flags: u32,
    buttons_swapped: bool,
) -> NoActivateDragMouseEval {
    let primary_mask = if buttons_swapped {
        MK_RBUTTON_FLAG
    } else {
        MK_LBUTTON_FLAG
    };
    let secondary_mask = if buttons_swapped {
        MK_LBUTTON_FLAG
    } else {
        MK_RBUTTON_FLAG
    };
    if (wparam_flags & secondary_mask) != 0 {
        NoActivateDragMouseEval::Cancel
    } else if (wparam_flags & primary_mask) == 0 {
        NoActivateDragMouseEval::Release
    } else {
        NoActivateDragMouseEval::Continue
    }
}

/// 纯数据会话快照（100% 离线可测，零 Win32 句柄耦合）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoActivateDragState {
    pub hwnd_raw: isize,
    pub start_cursor_x: i32,
    pub start_cursor_y: i32,
    pub start_win_left: i32,
    pub start_win_top: i32,
    pub win_width: i32,
    pub win_height: i32,
    pub last_applied_x: i32,
    pub last_applied_y: i32,
    pub moved: bool,
    /// 起拖瞬间采样 `GetAsyncKeyState(primary)` 是否可读：
    /// - `true`：同完整性级别或本窗已在前台，8ms 定时器可直接信任 `GetAsyncKeyState`；
    /// - `false`：High-IL 前景窗触发 UIPI 屏蔽 `GetAsyncKeyState`，严禁据此提前中断拖拽，
    ///   改由 `WM_MOUSEMOVE(wParam)`、`WM_LBUTTONUP` 与高权限 P1 低级钩子协同收尾。
    pub async_key_state_trustworthy: bool,
}

/// 纯函数：依据虚拟桌面边界计算安全钳制后的窗口目标左上角物理坐标。
/// - 水平允许窗口局部移出边缘，但始终保留至少 `min(win_width, 64px)` 可抓回区域；
/// - 垂直严禁顶边高于虚拟桌面顶沿（防顶栏消失），且至少保留 `min(win_height, 36px)` 在虚拟桌面底沿之上。
#[inline]
#[allow(clippy::too_many_arguments)]
pub const fn compute_clamped_no_activate_drag_origin(
    start_win_left: i32,
    start_win_top: i32,
    win_width: i32,
    win_height: i32,
    start_cursor_x: i32,
    start_cursor_y: i32,
    cur_cursor_x: i32,
    cur_cursor_y: i32,
    vscreen_left: i32,
    vscreen_top: i32,
    vscreen_right: i32,
    vscreen_bottom: i32,
) -> (i32, i32) {
    let raw_x = start_win_left.saturating_add(cur_cursor_x.saturating_sub(start_cursor_x));
    let raw_y = start_win_top.saturating_add(cur_cursor_y.saturating_sub(start_cursor_y));

    if vscreen_right <= vscreen_left || vscreen_bottom <= vscreen_top {
        return (raw_x, raw_y);
    }

    let safe_w = if win_width > 0 { win_width } else { 1 };
    let safe_h = if win_height > 0 { win_height } else { 1 };
    let keep_x = if safe_w < NO_ACTIVATE_DRAG_MIN_VISIBLE_X_PX {
        safe_w
    } else {
        NO_ACTIVATE_DRAG_MIN_VISIBLE_X_PX
    };
    let keep_y = if safe_h < NO_ACTIVATE_DRAG_MIN_VISIBLE_Y_PX {
        safe_h
    } else {
        NO_ACTIVATE_DRAG_MIN_VISIBLE_Y_PX
    };

    let min_x = vscreen_left.saturating_sub(safe_w.saturating_sub(keep_x));
    let max_x = vscreen_right.saturating_sub(keep_x);
    let min_y = vscreen_top;
    let max_y = vscreen_bottom.saturating_sub(keep_y);

    let clamped_x = if min_x <= max_x {
        if raw_x < min_x {
            min_x
        } else if raw_x > max_x {
            max_x
        } else {
            raw_x
        }
    } else {
        raw_x
    };

    let clamped_y = if min_y <= max_y {
        if raw_y < min_y {
            min_y
        } else if raw_y > max_y {
            max_y
        } else {
            raw_y
        }
    } else {
        raw_y
    };

    (clamped_x, clamped_y)
}

/// 纯函数：跨混合 DPI 显示器拖移触发 `WM_DPICHANGED` 改变窗口物理尺寸时，
/// 按光标在标题栏中的原始相对比例重新锚定窗口左上角，防止跨屏瞬间窗口跳离光标。
pub fn reanchor_drag_state_for_dpi_resize(
    state: &mut NoActivateDragState,
    new_width: i32,
    new_height: i32,
    cur_cursor_x: i32,
    cur_cursor_y: i32,
) -> (i32, i32) {
    let old_w = state.win_width.max(1) as f64;
    let old_h = state.win_height.max(1) as f64;
    let new_w = new_width.max(1);
    let new_h = new_height.max(1);

    let rel_x = ((cur_cursor_x - state.last_applied_x) as f64 / old_w).clamp(0.05, 0.95);
    let rel_y = ((cur_cursor_y - state.last_applied_y) as f64 / old_h).clamp(0.0, 0.35);

    let anchored_x = cur_cursor_x - (rel_x * (new_w as f64)).round() as i32;
    let anchored_y = cur_cursor_y - (rel_y * (new_h as f64)).round() as i32;

    state.start_cursor_x = cur_cursor_x;
    state.start_cursor_y = cur_cursor_y;
    state.start_win_left = anchored_x;
    state.start_win_top = anchored_y;
    state.win_width = new_w;
    state.win_height = new_h;
    state.last_applied_x = anchored_x;
    state.last_applied_y = anchored_y;
    state.moved = true;

    (anchored_x, anchored_y)
}

#[inline]
fn is_primary_mouse_down_now() -> bool {
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let vk = if swapped {
            VK_RBUTTON.0 as i32
        } else {
            VK_LBUTTON.0 as i32
        };
        (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
    }
}

#[inline]
fn is_secondary_mouse_down_now() -> bool {
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let vk = if swapped {
            VK_LBUTTON.0 as i32
        } else {
            VK_RBUTTON.0 as i32
        };
        (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
    }
}

#[inline]
fn is_escape_down_now() -> bool {
    unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 }
}

#[inline]
fn query_virtual_screen_bounds() -> (i32, i32, i32, i32) {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
        let vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
        (vx, vy, vx.saturating_add(vw), vy.saturating_add(vh))
    }
}

/// 线程局部（或单窗绑定）的无焦指针直拖控制器。
#[derive(Debug, Default)]
pub struct NoActivateDragSession {
    state: Option<NoActivateDragState>,
}

impl NoActivateDragSession {
    pub const fn new() -> Self {
        Self { state: None }
    }

    #[inline]
    pub const fn is_active(&self) -> bool {
        self.state.is_some()
    }

    #[inline]
    pub fn is_active_for(&self, hwnd: HWND) -> bool {
        self.state
            .is_some_and(|st| st.hwnd_raw == hwnd.0 as isize && !hwnd.0.is_null())
    }

    #[inline]
    pub fn is_async_key_state_trustworthy(&self) -> bool {
        self.state
            .is_some_and(|st| st.async_key_state_trustworthy)
    }

    /// 在 `WM_LBUTTONDOWN` 同步回调中启动无焦直拖：
    /// - 仅调用 `SetCapture(hwnd)` + 8ms 追踪定时器，绝不改变窗口激活态或前景焦点；
    /// - 跨 UIPI 兼容（High-IL 窗口如 `antigravity.exe` 位于前台时，Medium-IL 进程调用
    ///   `GetAsyncKeyState(VK_LBUTTON)` 会被 Windows 内核静默返回 0）：绝不因此拒拖，
    ///   而是自动标记 `async_key_state_trustworthy = false`，无缝切换至 `WM_MOUSEMOVE(wParam)` +
    ///   `WM_LBUTTONUP` + 高权限 P1 低级钩子协同松手检测。
    pub fn begin(&mut self, hwnd: HWND) -> bool {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return false;
        }
        if unsafe { IsZoomed(hwnd).as_bool() } {
            return false;
        }
        let async_key_state_trustworthy = is_primary_mouse_down_now();
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if unsafe { GetCursorPos(&mut pt).is_err() || GetWindowRect(hwnd, &mut rc).is_err() } {
            return false;
        }
        let w = (rc.right - rc.left).max(1);
        let h = (rc.bottom - rc.top).max(1);
        unsafe {
            let _ = SetCapture(hwnd);
            let _ = SetTimer(
                Some(hwnd),
                NO_ACTIVATE_DRAG_TIMER_ID,
                NO_ACTIVATE_DRAG_TIMER_MS,
                None,
            );
        }
        self.state = Some(NoActivateDragState {
            hwnd_raw: hwnd.0 as isize,
            start_cursor_x: pt.x,
            start_cursor_y: pt.y,
            start_win_left: rc.left,
            start_win_top: rc.top,
            win_width: w,
            win_height: h,
            last_applied_x: rc.left,
            last_applied_y: rc.top,
            moved: false,
            async_key_state_trustworthy,
        });
        true
    }

    fn apply_cursor_translation(&mut self, hwnd: HWND) -> NoActivateDragStep {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_err() } {
            return NoActivateDragStep::Unchanged;
        }
        let (vl, vt, vr, vb) = query_virtual_screen_bounds();
        let Some(st) = self.state.as_mut() else {
            return NoActivateDragStep::NotActive;
        };
        let (nx, ny) = compute_clamped_no_activate_drag_origin(
            st.start_win_left,
            st.start_win_top,
            st.win_width,
            st.win_height,
            st.start_cursor_x,
            st.start_cursor_y,
            pt.x,
            pt.y,
            vl,
            vt,
            vr,
            vb,
        );
        if nx == st.last_applied_x && ny == st.last_applied_y {
            return NoActivateDragStep::Unchanged;
        }
        st.last_applied_x = nx;
        st.last_applied_y = ny;
        st.moved = true;
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                nx,
                ny,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
        NoActivateDragStep::Moved { left: nx, top: ny }
    }

    /// 响应 `WM_MOUSEMOVE` 推进一次零延迟屏幕像素平移（直接校验内核 `wParam` 的 `MK_LBUTTON` / `MK_RBUTTON`，100% 穿透 UIPI）。
    pub fn update_from_mouse_move(&mut self, hwnd: HWND, wparam_flags: u32) -> NoActivateDragStep {
        if !self.is_active_for(hwnd) {
            return NoActivateDragStep::NotActive;
        }
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
        match evaluate_no_activate_drag_mouse_move_flags(wparam_flags, swapped) {
            NoActivateDragMouseEval::Cancel => {
                let _ = self.cancel(hwnd);
                return NoActivateDragStep::Cancelled;
            }
            NoActivateDragMouseEval::Release => {
                let moved = self.finish(hwnd).unwrap_or(false);
                return NoActivateDragStep::Finished { moved };
            }
            NoActivateDragMouseEval::Continue => {}
        }
        if let Some(st) = self.state.as_mut()
            && !st.async_key_state_trustworthy
            && is_primary_mouse_down_now()
        {
            st.async_key_state_trustworthy = true;
        }
        self.apply_cursor_translation(hwnd)
    }

    /// 响应 `WM_TIMER(NO_ACTIVATE_DRAG_TIMER_ID)` 推进一次 125Hz 跟手平移（始终携带 `SWP_NOACTIVATE`）：
    /// - 同 IL 态 (`async_key_state_trustworthy == true`)：全量监测 `Esc`/副键取消与主键松手；
    /// - 跨 High-IL UIPI 态 (`async_key_state_trustworthy == false`)：绝不把 UIPI 清零的 `GetAsyncKeyState` 误判为松手，
    ///   若前景切回同 IL 自动升级恢复信任，同时持续跟手平移让窗口紧贴光标承接 `WM_LBUTTONUP`。
    pub fn update(&mut self, hwnd: HWND) -> NoActivateDragStep {
        if !self.is_active_for(hwnd) {
            return NoActivateDragStep::NotActive;
        }
        let trustworthy = self.is_async_key_state_trustworthy();
        if trustworthy {
            if is_escape_down_now() || is_secondary_mouse_down_now() {
                let _ = self.cancel(hwnd);
                return NoActivateDragStep::Cancelled;
            }
            if !is_primary_mouse_down_now() {
                let moved = self.finish(hwnd).unwrap_or(false);
                return NoActivateDragStep::Finished { moved };
            }
        } else if is_primary_mouse_down_now()
            && let Some(st) = self.state.as_mut()
        {
            st.async_key_state_trustworthy = true;
        }
        self.apply_cursor_translation(hwnd)
    }

    /// 拖移途中跨越混合 DPI 屏幕收到 `WM_DPICHANGED` 时，按建议尺寸平滑重锚并保持不抢焦。
    pub fn handle_dpi_changed(&mut self, hwnd: HWND, suggested_rect: RECT) -> bool {
        if !self.is_active_for(hwnd) {
            return false;
        }
        let new_w = (suggested_rect.right - suggested_rect.left).max(1);
        let new_h = (suggested_rect.bottom - suggested_rect.top).max(1);
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt).is_err() } {
            return false;
        }
        let Some(st) = self.state.as_mut() else {
            return false;
        };
        let (nx, ny) = reanchor_drag_state_for_dpi_resize(st, new_w, new_h, pt.x, pt.y);
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                nx,
                ny,
                new_w,
                new_h,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
        true
    }

    /// 正常结束直拖（`WM_LBUTTONUP` / `WM_CAPTURECHANGED` / `WM_CANCELMODE`），返回 `Some(moved)`。
    pub fn finish(&mut self, hwnd: HWND) -> Option<bool> {
        let st = self.state.take()?;
        if !hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(hwnd), NO_ACTIVATE_DRAG_TIMER_ID);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
        Some(st.moved)
    }

    /// 取消本次直拖（例如用户拖拽中途按 `Esc` 或右键），将窗口无焦还原回起拖原点。
    pub fn cancel(&mut self, hwnd: HWND) -> bool {
        let Some(st) = self.state.take() else {
            return false;
        };
        if !hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(hwnd), NO_ACTIVATE_DRAG_TIMER_ID);
                if GetCapture() == hwnd {
                    let _ = ReleaseCapture();
                }
            }
        }
        if st.moved && !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)).as_bool() } {
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    st.start_win_left,
                    st.start_win_top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
        true
    }

    /// 强制清空内部状态（供窗口销毁或句柄清理调用）。
    pub fn reset(&mut self) {
        self.state = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_drag_origin_tracks_delta_and_protects_top_bar_across_negative_secondary_monitor() {
        // 副屏在左侧 (-1920..0)，主屏 0..3456，总虚拟桌面 (-1920, 0) -> (3456, 2160)
        let (x, y) = compute_clamped_no_activate_drag_origin(
            400, 200, 800, 600, 500, 220, 650, 310, -1920, 0, 3456, 2160,
        );
        assert_eq!((x, y), (550, 290));

        // 允许拖入左副屏负坐标区
        let (lx, ly) = compute_clamped_no_activate_drag_origin(
            100, 200, 800, 600, 200, 220, -600, 250, -1920, 0, 3456, 2160,
        );
        assert_eq!((lx, ly), (-700, 230));

        // 绝不允许把顶栏拖出虚拟桌面顶沿或底沿以下
        let (_, top_clamped) = compute_clamped_no_activate_drag_origin(
            400, 100, 800, 600, 500, 120, 500, -500, 0, 0, 3456, 2160,
        );
        assert_eq!(top_clamped, 0);

        let (_, bottom_clamped) = compute_clamped_no_activate_drag_origin(
            400, 100, 800, 600, 500, 120, 500, 3000, 0, 0, 3456, 2160,
        );
        assert_eq!(bottom_clamped, 2160 - NO_ACTIVATE_DRAG_MIN_VISIBLE_Y_PX);

        // 水平极端越界时至少保留 64px 可抓回边缘
        let (right_clamped, _) = compute_clamped_no_activate_drag_origin(
            400, 100, 800, 600, 500, 120, 5000, 120, 0, 0, 3456, 2160,
        );
        assert_eq!(right_clamped, 3456 - NO_ACTIVATE_DRAG_MIN_VISIBLE_X_PX);
    }

    #[test]
    fn dpi_resize_reanchor_preserves_cursor_ratio_without_jumping() {
        let mut st = NoActivateDragState {
            hwnd_raw: 1,
            start_cursor_x: 600,
            start_cursor_y: 120,
            start_win_left: 200,
            start_win_top: 100,
            win_width: 800,
            win_height: 600,
            last_applied_x: 200,
            last_applied_y: 100,
            moved: true,
            async_key_state_trustworthy: true,
        };
        // 光标原本在窗口水平 50% (x=600, left=200, w=800)，切屏缩放为 600x450 后仍应贴合光标水平 50% (left=300)
        let (nx, ny) = reanchor_drag_state_for_dpi_resize(&mut st, 600, 450, 600, 120);
        assert_eq!(nx, 300);
        assert!((100..=120).contains(&ny));
        assert_eq!(st.win_width, 600);
        assert_eq!(st.win_height, 450);
    }

    #[test]
    fn mouse_move_wparam_eval_handles_normal_and_swapped_buttons_across_uipi() {
        // 标准右手鼠标：MK_LBUTTON 按住继续，松开结束，按右键取消
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(MK_LBUTTON_FLAG, false),
            NoActivateDragMouseEval::Continue
        );
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(0, false),
            NoActivateDragMouseEval::Release
        );
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(MK_LBUTTON_FLAG | MK_RBUTTON_FLAG, false),
            NoActivateDragMouseEval::Cancel
        );

        // 左手互换鼠标：MK_RBUTTON 为主键，MK_LBUTTON 为取消副键
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(MK_RBUTTON_FLAG, true),
            NoActivateDragMouseEval::Continue
        );
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(0, true),
            NoActivateDragMouseEval::Release
        );
        assert_eq!(
            evaluate_no_activate_drag_mouse_move_flags(MK_RBUTTON_FLAG | MK_LBUTTON_FLAG, true),
            NoActivateDragMouseEval::Cancel
        );
    }
}
