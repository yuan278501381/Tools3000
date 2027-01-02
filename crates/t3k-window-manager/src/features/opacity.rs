// ─────────────────────────────────────────────────────────────────────────────
// features/opacity.rs — 窗口无级透明度调节（快捷键步进 + Alt+滚轮微调）
//                       精准维护 WS_EX_LAYERED 归属权：回到 100% 时自动移除附加标志
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::WindowKitConfig;
use crate::core::constants::{OPACITY_MAX_PERCENT, OPACITY_MIN_PERCENT_FLOOR};
use crate::core::geometry::clamp_i32_safe;
use crate::core::win_utils::{
    is_hung_window, is_manageable_window, register_opacity_recovery_hwnd,
    resolve_foreground_or_target_hwnd, unregister_opacity_recovery_hwnd,
};
use crate::wk_info;
use std::collections::HashMap;
use t3k_system::external_window_lease::{
    ExternalWindowLeaseRecord, ExternalWindowMutationKind, SharedExternalWindowLeaseStore,
    capture_hwnd_process_identity,
};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GetLayeredWindowAttributes, GetWindowLongPtrW, IsWindow,
    SetLayeredWindowAttributes, SetWindowLongPtrW, WindowFromPoint, GWL_EXSTYLE, LWA_ALPHA,
    WS_EX_LAYERED,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, GetCursorPos, GA_ROOT};

struct OpacityState {
    percent: u8,
    added_layered_style: bool,
}

pub struct OpacityManager {
    tracked: HashMap<isize, OpacityState>,
    lease_store: Option<SharedExternalWindowLeaseStore>,
}

impl OpacityManager {
    pub fn new() -> Self {
        Self {
            tracked: HashMap::new(),
            lease_store: None,
        }
    }

    /// 挂载共享外部窗口状态租约账本（崩溃/强杀重启后自动还原残留半透明窗口）。
    pub fn attach_shared_lease_store(&mut self, store: SharedExternalWindowLeaseStore) {
        self.lease_store = Some(store);
    }

    fn record_opacity_lease(&self, hwnd: HWND, added_layered_style: bool) {
        let Some(store) = self.lease_store.as_ref() else {
            return;
        };
        let raw = hwnd.0 as usize;
        if raw == 0 {
            return;
        }
        let ident = capture_hwnd_process_identity(raw);
        store.upsert(ExternalWindowLeaseRecord {
            hwnd: raw,
            pid: ident.map(|i| i.pid).unwrap_or(0),
            process_creation_time: ident.map(|i| i.process_creation_time).unwrap_or(0),
            kind: ExternalWindowMutationKind::Opacity,
            added_ex_style: if added_layered_style {
                WS_EX_LAYERED.0
            } else {
                0
            },
            title_hint: String::new(),
            process_name: String::new(),
            acquired_at_ms: 0,
        });
    }

    fn release_opacity_lease(&self, hwnd: HWND) {
        if let Some(store) = self.lease_store.as_ref() {
            let _ = store.remove(hwnd.0 as usize, &ExternalWindowMutationKind::Opacity);
        }
    }

    /// 调整当前前台窗口透明度（delta_steps > 0 增透更不透明，< 0 降低不透明度）
    pub fn adjust_foreground(
        &mut self,
        delta_steps: i32,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        self.adjust_window(HWND::default(), delta_steps, cfg, trace_id)
    }

    /// 调整鼠标光标下方根窗口透明度（用于 Alt + 鼠标滚轮）
    pub fn adjust_under_cursor(
        &mut self,
        wheel_delta: i16,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        let child = unsafe { WindowFromPoint(pt) };
        if child.0.is_null() {
            return false;
        }
        let root = unsafe { GetAncestor(child, GA_ROOT) };
        let target = if root.0.is_null() { child } else { root };
        let steps = if wheel_delta >= 0 { 1 } else { -1 };
        self.adjust_window(target, steps, cfg, trace_id)
    }

    /// 重置当前前台窗口为 100% 不透明
    pub fn reset_foreground(&mut self, cfg: &WindowKitConfig, trace_id: &str) -> bool {
        self.reset_window(HWND::default(), cfg, trace_id)
    }

    /// 重置指定 HWND（或空时回退当前前台窗）为 100% 不透明
    pub fn reset_window(&mut self, hwnd: HWND, cfg: &WindowKitConfig, trace_id: &str) -> bool {
        self.reset_window_inner(hwnd, cfg, trace_id, false)
    }

    #[cfg(test)]
    fn reset_window_inner(
        &mut self,
        hwnd: HWND,
        cfg: &WindowKitConfig,
        trace_id: &str,
        allow_self_pid_in_test: bool,
    ) -> bool {
        let target = if !hwnd.0.is_null() {
            hwnd
        } else {
            resolve_foreground_or_target_hwnd()
        };
        self.set_window_percent_inner(
            target,
            OPACITY_MAX_PERCENT,
            cfg,
            trace_id,
            allow_self_pid_in_test,
        )
    }

    #[cfg(not(test))]
    fn reset_window_inner(
        &mut self,
        hwnd: HWND,
        cfg: &WindowKitConfig,
        trace_id: &str,
        _allow_self_pid_in_test: bool,
    ) -> bool {
        let target = if !hwnd.0.is_null() {
            hwnd
        } else {
            resolve_foreground_or_target_hwnd()
        };
        self.set_window_percent_inner(target, OPACITY_MAX_PERCENT, cfg, trace_id, false)
    }

    /// 调整指定 HWND（或空时回退当前前台窗）透明度（delta_steps > 0 增透更不透明，< 0 降低不透明度）
    pub fn adjust_window(
        &mut self,
        hwnd: HWND,
        delta_steps: i32,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        self.adjust_window_inner(hwnd, delta_steps, cfg, trace_id, false)
    }

    fn adjust_window_inner(
        &mut self,
        hwnd: HWND,
        delta_steps: i32,
        cfg: &WindowKitConfig,
        trace_id: &str,
        allow_self_pid_in_test: bool,
    ) -> bool {
        let target = if !hwnd.0.is_null() {
            hwnd
        } else {
            resolve_foreground_or_target_hwnd()
        };
        if target.0.is_null()
            || (!allow_self_pid_in_test && !is_manageable_window(target, false, &cfg.excluded_apps))
        {
            return false;
        }
        let current = self.read_current_percent(target);
        let step = cfg.opacity.step_percent.max(1) as i32;
        let min_p = cfg
            .opacity
            .min_percent
            .clamp(OPACITY_MIN_PERCENT_FLOOR, OPACITY_MAX_PERCENT) as i32;
        let next = clamp_i32_safe(
            current as i32 + delta_steps * step,
            min_p,
            OPACITY_MAX_PERCENT as i32,
        ) as u8;
        self.set_window_percent_inner(target, next, cfg, trace_id, allow_self_pid_in_test)
    }

    pub fn set_window_percent(
        &mut self,
        hwnd: HWND,
        percent: u8,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        self.set_window_percent_inner(hwnd, percent, cfg, trace_id, false)
    }

    fn set_window_percent_inner(
        &mut self,
        hwnd: HWND,
        percent: u8,
        cfg: &WindowKitConfig,
        trace_id: &str,
        allow_self_pid_in_test: bool,
    ) -> bool {
        if hwnd.0.is_null()
            || is_hung_window(hwnd)
            || (!allow_self_pid_in_test && !is_manageable_window(hwnd, false, &cfg.excluded_apps))
        {
            return false;
        }
        let min_p = cfg
            .opacity
            .min_percent
            .clamp(OPACITY_MIN_PERCENT_FLOOR, OPACITY_MAX_PERCENT);
        let clamped = clamp_i32_safe(percent as i32, min_p as i32, OPACITY_MAX_PERCENT as i32) as u8;
        let key = hwnd.0 as isize;

        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let has_layered = (ex_style & WS_EX_LAYERED.0) != 0;

            if clamped >= OPACITY_MAX_PERCENT {
                let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                unregister_opacity_recovery_hwnd(hwnd);
                self.release_opacity_lease(hwnd);
                if let Some(st) = self.tracked.remove(&key)
                    && st.added_layered_style && has_layered {
                        let new_style = (ex_style & !WS_EX_LAYERED.0) as isize;
                        let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
                    }
                wk_info!(trace_id, "opacity", "reset hwnd=0x{:x} to 100%", key);
                return true;
            }

            let entry = self.tracked.entry(key).or_insert(OpacityState {
                percent: OPACITY_MAX_PERCENT,
                added_layered_style: !has_layered,
            });
            let added_layered = entry.added_layered_style;
            if !has_layered {
                let new_style = (ex_style | WS_EX_LAYERED.0) as isize;
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, new_style);
            }
            let alpha = ((clamped as f32 / 100.0) * 255.0).round().clamp(1.0, 255.0) as u8;
            if SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA).is_ok() {
                register_opacity_recovery_hwnd(hwnd);
                entry.percent = clamped;
                self.record_opacity_lease(hwnd, added_layered);
                wk_info!(
                    trace_id,
                    "opacity",
                    "set hwnd=0x{:x} opacity={}% (alpha={})",
                    key,
                    clamped,
                    alpha
                );
                return true;
            }
        }
        false
    }

    fn read_current_percent(&mut self, hwnd: HWND) -> u8 {
        let key = hwnd.0 as isize;
        if let Some(st) = self.tracked.get(&key) {
            return st.percent;
        }
        unsafe {
            let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_LAYERED.0) != 0 {
                let mut alpha = 255u8;
                let mut flags = windows::Win32::UI::WindowsAndMessaging::LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                if GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)).is_ok()
                    && (flags.0 & LWA_ALPHA.0) != 0
                {
                    return ((alpha as f32 / 255.0) * 100.0).round() as u8;
                }
            }
        }
        OPACITY_MAX_PERCENT
    }

    /// 退出或关闭特性时清理已失效句柄并恢复所有由我们附加的透明度窗口
    pub fn restore_all(&mut self) {
        let tracked: Vec<(isize, OpacityState)> = self.tracked.drain().collect();
        for (key, st) in tracked {
            let hwnd = HWND(key as *mut std::ffi::c_void);
            unregister_opacity_recovery_hwnd(hwnd);
            self.release_opacity_lease(hwnd);
            unsafe {
                if IsWindow(Some(hwnd)).as_bool() && !is_hung_window(hwnd) {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                    if st.added_layered_style {
                        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
                        if (ex_style & WS_EX_LAYERED.0) != 0 {
                            let _ = SetWindowLongPtrW(
                                hwnd,
                                GWL_EXSTYLE,
                                (ex_style & !WS_EX_LAYERED.0) as isize,
                            );
                        }
                    }
                }
            }
        }
    }
}

impl Default for OpacityManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OpacityManager {
    fn drop(&mut self) {
        self.restore_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_target_opacity_adjust_and_reset_work_for_non_foreground_window() {
        use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, SetWindowPos, WNDCLASSEXW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
        };
        use windows::core::PCWSTR;

        unsafe extern "system" fn test_wnd_proc(
            h: HWND,
            m: u32,
            w: WPARAM,
            l: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }

        let cls = crate::core::win_utils::to_wide("T3kOpacityTargetTestWnd");
        let title = crate::core::win_utils::to_wide("OpacityTargetTest");
        let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(test_wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_APPWINDOW,
                PCWSTR(cls.as_ptr()),
                PCWSTR(title.as_ptr()),
                WS_OVERLAPPEDWINDOW,
                160,
                140,
                360,
                260,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        }
        .expect("create opacity target window");
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                160,
                140,
                360,
                260,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        struct Cleanup(HWND);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _guard = Cleanup(hwnd);

        let mut cfg = WindowKitConfig::default();
        cfg.opacity.step_percent = 10;
        let lease_dir = std::env::temp_dir().join(format!(
            "t3k_opacity_lease_test_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&lease_dir);
        let lease_path = lease_dir.join("external_window_leases.json");
        let shared_lease = SharedExternalWindowLeaseStore::open(lease_path.clone());
        let mut mgr = OpacityManager::new();
        mgr.attach_shared_lease_store(shared_lease.clone());

        // 生产公开接口仍拦截同进程窗口
        assert!(!mgr.adjust_window(hwnd, -1, &cfg, "op_self_guard"));

        // 显式目标窗降 2 步 (100% -> 80%, alpha=204) 并挂载 WS_EX_LAYERED 与持久化租约
        assert!(mgr.adjust_window_inner(hwnd, -2, &cfg, "op_test", true));
        assert!(shared_lease.contains(hwnd.0 as usize, &ExternalWindowMutationKind::Opacity));
        assert!(lease_path.is_file());
        let ex1 = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        assert_ne!(ex1 & WS_EX_LAYERED.0, 0);
        let mut alpha = 0u8;
        let ok = unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None) }.is_ok();
        assert!(ok);
        assert_eq!(alpha, 204);

        // 重置恢复 100% 并剥离额外附加的 WS_EX_LAYERED 与清空租约文件
        assert!(mgr.reset_window_inner(hwnd, &cfg, "op_test", true));
        assert!(!shared_lease.contains(hwnd.0 as usize, &ExternalWindowMutationKind::Opacity));
        assert!(!lease_path.exists());
        let ex2 = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        assert_eq!(ex2 & WS_EX_LAYERED.0, 0);
        let _ = std::fs::remove_dir_all(&lease_dir);
    }
}
