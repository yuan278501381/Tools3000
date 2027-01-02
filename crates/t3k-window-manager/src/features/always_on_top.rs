// ─────────────────────────────────────────────────────────────────────────────
// features/always_on_top.rs — 窗口置顶与自适应微光边框引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{
    AOT_RESULT_FAILED_PERMISSION, AOT_RESULT_PINNED, AOT_RESULT_UNPINNED, AOT_RESULT_UNPINNED_ALL,
};

#[cfg(feature = "windows-pal")]
use std::path::PathBuf;
#[cfg(feature = "windows-pal")]
use t3k_system::external_window_lease::{
    ExternalWindowLeaseRecord, ExternalWindowMutationKind, SharedExternalWindowLeaseStore,
    capture_hwnd_process_identity, is_hwnd_currently_topmost, is_hwnd_process_identity_alive,
    safe_release_external_topmost_hwnd,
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
    UnpinnedAll,
    Ignored,
}

impl AlwaysOnTopToggleOutcome {
    /// 转换为回告 Tools3000 宿主的 WPARAM 状态码（Ignored 不触发 Toast）
    pub fn to_host_code(self) -> Option<usize> {
        match self {
            Self::Pinned => Some(AOT_RESULT_PINNED),
            Self::Unpinned => Some(AOT_RESULT_UNPINNED),
            Self::FailedPermission => Some(AOT_RESULT_FAILED_PERMISSION),
            Self::UnpinnedAll => Some(AOT_RESULT_UNPINNED_ALL),
            Self::Ignored => None,
        }
    }
}

/// 纯策略判定：在给定「窗口置顶功能开关」与「目标窗当前是否已置顶」条件下是否允许执行切换。
/// - 目标窗尚未置顶（准备新置顶）：必须 `feature_enabled == true`，杜绝开关关闭时静默写入 `WS_EX_TOPMOST`；
/// - 目标窗已经置顶（准备取消置顶）：始终放行，作为安全逃生舱允许用户随时解绑置顶窗。
#[inline]
pub fn should_allow_topmost_toggle(feature_enabled: bool, is_currently_topmost: bool) -> bool {
    is_currently_topmost || feature_enabled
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
        lease_store: Option<SharedExternalWindowLeaseStore>,
    }

    impl AlwaysOnTopManager {
        pub fn new() -> Self {
            Self {
                pinned: HashMap::new(),
                lease_store: None,
            }
        }

        /// 挂载共享持久化外部窗口状态租约账本（推荐：与 Opacity/MinimizeToTray 共用单一事实源防互相覆盖）。
        pub fn attach_shared_lease_store(&mut self, store: SharedExternalWindowLeaseStore) {
            self.lease_store = Some(store);
        }

        /// 挂载独立路径的持久化外部窗口状态租约账本（便于单测与独立调用）。
        pub fn attach_lease_store(&mut self, lease_path: PathBuf) {
            self.lease_store = Some(SharedExternalWindowLeaseStore::open(lease_path));
        }

        fn record_topmost_lease(&mut self, target_hwnd: HWND) {
            let Some(store) = self.lease_store.as_ref() else {
                return;
            };
            let raw = target_hwnd.0 as usize;
            if raw == 0 {
                return;
            }
            let ident = capture_hwnd_process_identity(raw);
            store.upsert(ExternalWindowLeaseRecord {
                hwnd: raw,
                pid: ident.map(|i| i.pid).unwrap_or(0),
                process_creation_time: ident.map(|i| i.process_creation_time).unwrap_or(0),
                kind: ExternalWindowMutationKind::AlwaysOnTop,
                added_ex_style: WS_EX_TOPMOST.0,
                title_hint: String::new(),
                process_name: String::new(),
                acquired_at_ms: 0,
            });
        }

        fn release_topmost_lease(&mut self, hwnd_raw: usize) {
            if let Some(store) = self.lease_store.as_ref() {
                let _ = store.remove(hwnd_raw, &ExternalWindowMutationKind::AlwaysOnTop);
            }
        }

        /// 启动/重启对账：扫描持久化租约账本中仍存活且仍为 `WS_EX_TOPMOST` 的历史置顶窗口：
        /// - 若 `cfg.enabled && cfg.features.always_on_top`：原地接管并重新挂接可见高亮边框（绝不产生无边框幽灵置顶）；
        /// - 若功能已关闭：通过 `(hwnd, pid, process_creation_time)` 身份校验安全解除置顶并清理租约。
        ///
        /// 返回 `(adopted_count, unpinned_orphan_count)`。
        pub fn reconcile_persisted_leases_on_startup(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: &mut Option<SharedGraphics>,
            trace_id: &str,
        ) -> (usize, usize) {
            let live_leases = match self.lease_store.as_ref() {
                Some(store) => store.prune_dead_by_kind(
                    &ExternalWindowMutationKind::AlwaysOnTop,
                    |rec| {
                        is_hwnd_process_identity_alive(
                            rec.hwnd,
                            rec.pid,
                            rec.process_creation_time,
                        ) && is_hwnd_currently_topmost(rec.hwnd)
                    },
                ),
                None => return (0, 0),
            };
            if live_leases.is_empty() {
                return (0, 0);
            }

            let allow_keep = cfg.enabled && cfg.features.always_on_top;
            let mut adopted = 0usize;
            let mut unpinned = 0usize;

            for rec in live_leases {
                let key = rec.hwnd as isize;
                let hwnd = HWND(rec.hwnd as *mut std::ffi::c_void);
                if allow_keep {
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
                            pulse_started: None,
                            drag_hidden: None,
                        });
                        adopted += 1;
                    }
                } else {
                    if safe_release_external_topmost_hwnd(
                        rec.hwnd,
                        rec.pid,
                        rec.process_creation_time,
                    ) {
                        unpinned += 1;
                    }
                    self.release_topmost_lease(rec.hwnd);
                }
            }

            if adopted > 0 {
                wk_info!(
                    trace_id,
                    "alwaysOnTop",
                    "re-adopted {} persisted topmost window(s) with visible borders after restart",
                    adopted
                );
                self.sync_borders(cfg, gfx, false);
            }
            if unpinned > 0 {
                wk_info!(
                    trace_id,
                    "alwaysOnTop",
                    "auto-unpinned {} orphaned topmost window(s) on startup (feature disabled)",
                    unpinned
                );
            }
            (adopted, unpinned)
        }

        /// 统一释放由 Tools3000 托管的全部置顶窗口（用于关闭开关、优雅退出/热升级及一键逃生舱），
        /// 同步销毁边框覆盖层并清空 `AlwaysOnTop` 租约记录，杜绝任何无主幽灵置顶窗残留。
        pub fn unpin_all_managed(&mut self, trace_id: &str) -> usize {
            let mut unpinned = 0usize;
            let mut released_hwnds = std::collections::HashSet::new();

            for (key, entry) in self.pinned.drain() {
                destroy_border_hwnd(entry.border_hwnd);
                let raw = key as usize;
                released_hwnds.insert(raw);
                let hwnd = entry.target;
                if unsafe { IsWindow(Some(hwnd)).as_bool() } {
                    let ex_before = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 };
                    if (ex_before & WS_EX_TOPMOST.0) != 0 {
                        let ok = unsafe {
                            SetWindowPos(
                                hwnd,
                                Some(HWND_NOTOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            )
                            .is_ok()
                        };
                        let ex_after = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 };
                        if ok && (ex_after & WS_EX_TOPMOST.0) == 0 {
                            unpinned += 1;
                        }
                    }
                }
            }

            if let Some(store) = self.lease_store.as_ref() {
                for rec in store.take_all_by_kind(&ExternalWindowMutationKind::AlwaysOnTop) {
                    if released_hwnds.contains(&rec.hwnd) {
                        continue;
                    }
                    if safe_release_external_topmost_hwnd(
                        rec.hwnd,
                        rec.pid,
                        rec.process_creation_time,
                    ) {
                        unpinned += 1;
                    }
                }
            }

            if unpinned > 0 {
                wk_info!(
                    trace_id,
                    "alwaysOnTop",
                    "unpinned all {} managed topmost window(s)",
                    unpinned
                );
            }
            unpinned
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
            self.record_topmost_lease(hwnd);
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

            if !should_allow_topmost_toggle(cfg.features.always_on_top, is_currently_topmost) {
                wk_info!(
                    trace_id,
                    "alwaysOnTop",
                    "pin blocked because features.alwaysOnTop is disabled (hwnd=0x{:x})",
                    key
                );
                return AlwaysOnTopToggleOutcome::Ignored;
            }

            if is_currently_topmost || self.pinned.contains_key(&key) {
                // 若外部工具已提前取消置顶，则直接清理本地边框与租约并返回 Unpinned
                if !is_currently_topmost {
                    if let Some(entry) = self.pinned.remove(&key) {
                        destroy_border_hwnd(entry.border_hwnd);
                    }
                    self.release_topmost_lease(key as usize);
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
                    self.release_topmost_lease(key as usize);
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
                    self.record_topmost_lease(target_hwnd);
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
                self.release_topmost_lease(k as usize);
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

    #[test]
    fn topmost_toggle_policy_blocks_new_pin_when_disabled_but_allows_unpin_escape_hatch() {
        assert!(!should_allow_topmost_toggle(false, false));
        assert!(should_allow_topmost_toggle(false, true));
        assert!(should_allow_topmost_toggle(true, false));
        assert!(should_allow_topmost_toggle(true, true));
        assert_eq!(
            AlwaysOnTopToggleOutcome::UnpinnedAll.to_host_code(),
            Some(AOT_RESULT_UNPINNED_ALL)
        );
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn startup_lease_reconciliation_unpins_orphan_when_disabled_and_adopts_when_enabled() {
        use t3k_system::external_window_lease::{
            EXTERNAL_WINDOW_LEASE_FILENAME, ExternalWindowLeaseRecord, ExternalWindowLeaseStore,
            ExternalWindowMutationKind, capture_hwnd_process_identity, is_hwnd_currently_topmost,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
        };

        let temp_dir = std::env::temp_dir().join(format!(
            "t3k_aot_lease_reconcile_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&temp_dir);
        std::fs::create_dir_all(&temp_dir).unwrap();
        let lease_path = temp_dir.join(EXTERNAL_WINDOW_LEASE_FILENAME);

        let cls = to_wide("STATIC");
        let make_topmost_hwnd = || {
            unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                    WS_POPUP,
                    -32000,
                    -32000,
                    64,
                    64,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("create topmost test window")
        };

        // 场景 A：功能关闭 (features.always_on_top == false) 时重启发现残留置顶租约 -> 自动解除置顶并清理文件
        let h_orphan = make_topmost_hwnd();
        let raw_orphan = h_orphan.0 as usize;
        let ident_orphan = capture_hwnd_process_identity(raw_orphan).expect("ident_orphan");
        {
            let mut store = ExternalWindowLeaseStore::open(lease_path.clone());
            store.upsert(ExternalWindowLeaseRecord {
                hwnd: raw_orphan,
                pid: ident_orphan.pid,
                process_creation_time: ident_orphan.process_creation_time,
                kind: ExternalWindowMutationKind::AlwaysOnTop,
                added_ex_style: WS_EX_TOPMOST.0,
                title_hint: "Orphan".into(),
                process_name: "chrome.exe".into(),
                acquired_at_ms: 1,
            });
        }
        assert!(is_hwnd_currently_topmost(raw_orphan));
        let mut mgr_disabled = AlwaysOnTopManager::new();
        mgr_disabled.attach_lease_store(lease_path.clone());
        let mut cfg_disabled = WindowKitConfig {
            enabled: true,
            ..WindowKitConfig::default()
        };
        cfg_disabled.features.always_on_top = false;
        let mut gfx = None;
        let (adopted, unpinned) =
            mgr_disabled.reconcile_persisted_leases_on_startup(&cfg_disabled, &mut gfx, "test");
        assert_eq!((adopted, unpinned), (0, 1));
        assert!(!is_hwnd_currently_topmost(raw_orphan));
        assert!(!lease_path.exists());
        unsafe {
            let _ = DestroyWindow(h_orphan);
        }

        // 场景 B：功能开启 (features.always_on_top == true) 时重启 -> 原地接管进入 pinned 集合，随后 unpin_all_managed 全部释放
        let h_adopt = make_topmost_hwnd();
        let raw_adopt = h_adopt.0 as usize;
        let ident_adopt = capture_hwnd_process_identity(raw_adopt).expect("ident_adopt");
        {
            let mut store = ExternalWindowLeaseStore::open(lease_path.clone());
            store.upsert(ExternalWindowLeaseRecord {
                hwnd: raw_adopt,
                pid: ident_adopt.pid,
                process_creation_time: ident_adopt.process_creation_time,
                kind: ExternalWindowMutationKind::AlwaysOnTop,
                added_ex_style: WS_EX_TOPMOST.0,
                title_hint: "Adopted".into(),
                process_name: "chrome.exe".into(),
                acquired_at_ms: 2,
            });
        }
        let mut mgr_enabled = AlwaysOnTopManager::new();
        mgr_enabled.attach_lease_store(lease_path.clone());
        let mut cfg_enabled = WindowKitConfig {
            enabled: true,
            ..WindowKitConfig::default()
        };
        cfg_enabled.features.always_on_top = true;
        cfg_enabled.always_on_top.show_border = false;
        let (adopted2, unpinned2) =
            mgr_enabled.reconcile_persisted_leases_on_startup(&cfg_enabled, &mut gfx, "test");
        assert_eq!((adopted2, unpinned2), (1, 0));
        assert_eq!(mgr_enabled.pinned_count(), 1);
        assert!(is_hwnd_currently_topmost(raw_adopt));

        let released = mgr_enabled.unpin_all_managed("test_shutdown");
        assert_eq!(released, 1);
        assert_eq!(mgr_enabled.pinned_count(), 0);
        assert!(!is_hwnd_currently_topmost(raw_adopt));
        assert!(!lease_path.exists());
        unsafe {
            let _ = DestroyWindow(h_adopt);
        }
        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
