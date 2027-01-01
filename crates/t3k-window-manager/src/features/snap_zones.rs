// ─────────────────────────────────────────────────────────────────────────────
// features/snap_zones.rs — SnapZones 智能多屏分屏引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{
    SNAP_LAYOUT_INDICATOR_FADE_MS, SNAP_LAYOUT_INDICATOR_HOLD_MS,
};
use crate::pal::ease_out_cubic;
use std::sync::atomic::AtomicBool;

#[cfg(feature = "windows-pal")]
use crate::core::config::{
    cycle_non_empty_layout, parse_hex_color, SnapTriggerMode, WindowKitConfig, ZoneLayoutType,
};
#[cfg(feature = "windows-pal")]
use crate::core::constants::{
    ANIM_SNAP_OVERLAY_FADE_MS, SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX, SNAP_TOP_EDGE_CANCEL_PX,
    SNAP_TOP_EDGE_TRIGGER_PX, SNAP_UNSNAP_RESTORE_DRAG_PX, SNAP_ZONES_WINDOW_CLASS,
};
#[cfg(feature = "windows-pal")]
use crate::core::geometry::{
    hit_test_zones, merge_zone_rects, resolve_zone_by_index, RectI, ResolvedZone,
};
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    enumerate_monitors, get_window_class_name, get_window_process_info, get_window_visual_rect,
    is_auto_snap_candidate, is_hung_window, is_manageable_window, monitor_for_hwnd,
    monitor_for_point, place_window_visual_rect, resolve_foreground_or_target_hwnd,
    resolve_window_or_current_desktop_id, to_wide, MonitorInfo,
};
#[cfg(feature = "windows-pal")]
use crate::pal::{
    exp_damp_f32, overlay_graphics_renderer, SharedGraphics, SnapOverlayRenderParams,
    SnapZoneRenderItem,
};
#[cfg(feature = "windows-pal")]
use crate::{wk_debug, wk_info};
#[cfg(feature = "windows-pal")]
use std::collections::{HashMap, HashSet};
#[cfg(feature = "windows-pal")]
use std::sync::atomic::Ordering;
#[cfg(feature = "windows-pal")]
use std::sync::Once;
#[cfg(feature = "windows-pal")]
use std::time::Instant;
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
#[cfg(feature = "windows-pal")]
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_SHIFT};
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetCursorPos, IsIconic, IsWindow, IsZoomed,
    LoadCursorW, RegisterClassExW, SetWindowPos, ShowWindow, CS_HREDRAW, CS_VREDRAW, HWND_TOPMOST,
    IDC_ARROW, SWP_NOACTIVATE, SW_HIDE, SW_SHOWNOACTIVATE, WNDCLASSEXW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

/// 拖拽吸附分屏浮层实时可见原子标志（供独立低级鼠标钩子线程 0 锁判别是否拦截滚轮切布局）
pub static HOOK_SNAP_OVERLAY_VISIBLE: AtomicBool = AtomicBool::new(false);

/// 纯函数：依据滚轮指示胶囊已展示时长计算平滑淡出透明度 [0.0..=1.0]（前 1320ms 全亮，后 280ms 柔和淡出）
#[inline]
pub fn compute_layout_indicator_alpha(elapsed_ms: f32) -> f32 {
    if elapsed_ms < 0.0 || elapsed_ms < SNAP_LAYOUT_INDICATOR_HOLD_MS {
        return 1.0;
    }
    let fade_elapsed = elapsed_ms - SNAP_LAYOUT_INDICATOR_HOLD_MS;
    if fade_elapsed >= SNAP_LAYOUT_INDICATOR_FADE_MS {
        return 0.0;
    }
    let t = (fade_elapsed / SNAP_LAYOUT_INDICATOR_FADE_MS).clamp(0.0, 1.0);
    (1.0 - ease_out_cubic(t)).clamp(0.0, 1.0)
}

/// 纯函数：将 Win32 滚轮 delta 转换为布局循环步进方向（向下 `< 0` -> `+1` 下一布局；向上 `> 0` -> `-1` 上一布局）
#[inline]
pub fn snap_wheel_step_from_delta(wheel_delta: i16) -> Option<i32> {
    if wheel_delta < 0 {
        Some(1)
    } else if wheel_delta > 0 {
        Some(-1)
    } else {
        None
    }
}

#[cfg(feature = "windows-pal")]
mod win_impl {
    use super::*;
    
    pub(super) struct LayoutSwitchIndicator {
        pub(super) text: String,
        shown_at: Instant,
    }
    
    pub(super) struct DragSession {
        pub(super) dragged_hwnd: HWND,
        pub(super) process_name: String,
        pub(super) start_cursor: (i32, i32),
        pub(super) unsnap_restored: bool,
        pub(super) right_click_toggled: bool,
        pub(super) top_edge_latched: bool,
        pub(super) cancelled: bool,
        pub(super) monitors: Vec<MonitorInfo>,
        pub(super) active_monitor_id: String,
        pub(super) active_desktop_id: Option<String>,
        pub(super) active_layout_id: String,
        pub(super) active_layout_name: String,
        pub(super) active_highlight_distance_px: i32,
        pub(super) active_layout_is_none: bool,
        pub(super) active_zones: Vec<ResolvedZone>,
        pub(super) hovered_indices: Vec<usize>,
        /// 按住 Ctrl 拖动框选多区时的起始锚点分区索引（复刻 FancyZones Ctrl 多区跨选）
        pub(super) ctrl_anchor_zone: Option<usize>,
        /// 每分区独立悬停动画权重 [0.0..1.0]，丝滑过渡，收敛后停止重绘
        pub(super) zone_weights: Vec<f32>,
        pub(super) overlay_fade_started: Option<Instant>,
        pub(super) last_anim_tick: Instant,
        pub(super) overlay_visible: bool,
        /// 滚轮切换布局后居中顶部 1.6s 微晶指示胶囊（如 "优先网格 (3/6)"）
        pub(super) layout_indicator: Option<LayoutSwitchIndicator>,
        /// 本次拖拽会话是否经滚轮切过布局，供拖拽结束时统一持久化至宿主配置
        pub(super) layout_binding_dirty: bool,
        pub(super) last_render_key: (String, String, Vec<usize>, u8),
    }
    
    struct PreviewAnimState {
        started_at: Instant,
        done: bool,
    }
    
    pub struct SnapZonesManager {
        overlay_hwnd: Option<HWND>,
        pub(super) drag: Option<DragSession>,
        preview_state: Option<PreviewAnimState>,
        /// 记住每个进程最近一次停靠的分区索引（rememberLastZone）
        last_zone_by_proc: HashMap<String, usize>,
        /// 已自动处理过 rememberLastZone 的窗口句柄集合（防同一窗口重复拉扯）
        auto_snapped_hwnds: HashSet<isize>,
        /// 记录窗口首次停靠前的原始位置（用于拖出恢复原尺寸与 Action 8 还原）
        pre_snap_rects: HashMap<isize, RectI>,
        /// 记录窗口当前所处分区索引（用于 Action 5/6 顺序循环切换与拖出判定）
        current_zone_by_hwnd: HashMap<isize, usize>,
        /// 拖拽期间滚轮切布局后待持久化回写宿主配置的脏标志
        pending_layout_sync: bool,
    }
    
    impl SnapZonesManager {
        pub fn new() -> Self {
            Self {
                overlay_hwnd: None,
                drag: None,
                preview_state: None,
                last_zone_by_proc: HashMap::new(),
                auto_snapped_hwnds: HashSet::new(),
                pre_snap_rects: HashMap::new(),
                current_zone_by_hwnd: HashMap::new(),
                pending_layout_sync: false,
            }
        }
    
        pub fn is_dragging(&self) -> bool {
            self.drag.is_some()
        }
    
        /// 消费拖拽会话结束时产生的布局绑定持久化同步需求
        pub fn take_pending_layout_sync(&mut self) -> bool {
            std::mem::replace(&mut self.pending_layout_sync, false)
        }
    
        /// 预览模式是否存在尚未收敛的 110ms 淡入动画
        pub fn has_active_animation(&self) -> bool {
            self.preview_state.as_ref().map(|p| !p.done).unwrap_or(false)
        }
    
        /// 推进预览层 110ms EaseOutCubic 零重绘硬件淡入（仅通过 ULW_ALPHA 更新整层透明度，0 DIB 分配、0% 冗余重绘！）
        pub fn tick_animation(&mut self, _cfg: &WindowKitConfig, _gfx: Option<&SharedGraphics>) -> bool {
            let Some(p) = self.preview_state.as_mut() else {
                return false;
            };
            if p.done {
                return false;
            }
            let elapsed = p.started_at.elapsed().as_secs_f32() * 1000.0;
            let t = (elapsed / ANIM_SNAP_OVERLAY_FADE_MS).clamp(0.0, 1.0);
            let alpha = (48.0 + ease_out_cubic(t) * 207.0).round().clamp(48.0, 255.0) as u8;
            if let Some(oh) = self.overlay_hwnd {
                overlay_graphics_renderer().update_layered_alpha(oh, alpha);
            }
            if t >= 1.0 {
                p.done = true;
            }
            self.has_active_animation()
        }
    
        /// 响应 EVENT_SYSTEM_MOVESIZESTART（或 Alt+Drag 起拖）：启动轻量拖拽跟踪
        pub fn on_move_size_start(&mut self, hwnd: HWND, cfg: &WindowKitConfig, muted: bool) -> bool {
            if !cfg.features.snap_zones || muted {
                return false;
            }
            let excluded = cfg.combined_excluded_apps(&cfg.snap_zones.excluded_apps);
            if !is_manageable_window(hwnd, false, &excluded) {
                return false;
            }
            let (_, process_name, _) = get_window_process_info(hwnd);
            let monitors = enumerate_monitors();
            if monitors.is_empty() {
                return false;
            }
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            self.preview_state = None;
            HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
            self.drag = Some(DragSession {
                dragged_hwnd: hwnd,
                process_name,
                start_cursor: (pt.x, pt.y),
                unsnap_restored: false,
                right_click_toggled: false,
                top_edge_latched: false,
                cancelled: false,
                monitors,
                active_monitor_id: String::new(),
                active_desktop_id: None,
                active_layout_id: String::new(),
                active_layout_name: String::new(),
                active_highlight_distance_px: SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX,
                active_layout_is_none: false,
                active_zones: Vec::new(),
                hovered_indices: Vec::new(),
                ctrl_anchor_zone: None,
                zone_weights: Vec::new(),
                overlay_fade_started: None,
                last_anim_tick: Instant::now(),
                overlay_visible: false,
                layout_indicator: None,
                layout_binding_dirty: false,
                last_render_key: (String::new(), String::new(), Vec::new(), 0),
            });
            true
        }
    
        /// 拖拽吸附浮层激活期间通过鼠标滚轮即时轮换当前显示器分屏布局（对标 PowerToys FancyZones）
        /// 返回 `Some((monitor_id, desktop_id, new_layout_id))` 表示已切换至新布局并更新内存配置
        pub fn cycle_layout_during_drag(
            &mut self,
            delta: i32,
            cfg: &mut WindowKitConfig,
            trace_id: &str,
        ) -> Option<(String, String, String)> {
            if delta == 0 || !cfg.features.snap_zones || !cfg.snap_zones.scroll_wheel_switch_layout {
                return None;
            }
            let drag = self.drag.as_mut()?;
            if !drag.overlay_visible || drag.cancelled {
                return None;
            }
            let mon = drag
                .monitors
                .iter()
                .find(|m| m.id == drag.active_monitor_id)
                .cloned()
                .or_else(|| {
                    let mut pt = POINT::default();
                    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                        monitor_for_point(pt.x, pt.y, &drag.monitors)
                    } else {
                        None
                    }
                })
                .or_else(|| drag.monitors.first().cloned())?;
    
            let (next_idx, total, next_layout) =
                cycle_non_empty_layout(&cfg.snap_zones.layouts, &drag.active_layout_id, delta)?;
            let next_layout_cloned = next_layout.clone();
    
            let lang = cfg.resolved_language();
            let display_name = lang.layout_display_name(&next_layout_cloned);
            let gap = next_layout_cloned.effective_gap(cfg.snap_zones.zone_gap);
            let next_zones = next_layout_cloned.resolve(mon.work_rect, gap);
            if next_zones.is_empty() {
                return None;
            }
    
            let desktop_str = if cfg.snap_zones.per_virtual_desktop {
                drag.active_desktop_id.as_deref().unwrap_or("")
            } else {
                ""
            };
            let mon_id = mon.id.clone();
            let new_layout_id = next_layout_cloned.id.clone();
    
            cfg.snap_zones
                .bind_monitor_layout(&mon_id, desktop_str, &new_layout_id);
            if cfg.snap_zones.monitor_bindings.len() <= 1 && desktop_str.is_empty() {
                cfg.snap_zones.active_layout_id = new_layout_id.clone();
            }
    
            drag.active_monitor_id = mon_id.clone();
            drag.active_layout_id = new_layout_id.clone();
            drag.active_layout_name = display_name.clone();
            drag.active_highlight_distance_px =
                next_layout_cloned.effective_highlight_distance(cfg.snap_zones.edge_threshold_px);
            drag.active_layout_is_none = false;
            drag.active_zones = next_zones;
            drag.zone_weights = vec![0.0; drag.active_zones.len()];
            drag.hovered_indices.clear();
            drag.ctrl_anchor_zone = None;
            drag.overlay_fade_started = None;
            drag.last_render_key = (String::new(), String::new(), Vec::new(), 0);
            drag.layout_binding_dirty = true;
            drag.layout_indicator = Some(LayoutSwitchIndicator {
                text: format!("{} ({}/{})", display_name, next_idx + 1, total),
                shown_at: Instant::now(),
            });
    
            wk_info!(
                trace_id,
                "snapZones",
                "wheel cycled drag layout on monitor='{}' (desktop='{}') -> '{}' ({}/{})",
                mon_id,
                desktop_str,
                new_layout_id,
                next_idx + 1,
                total
            );
            Some((mon_id, desktop_str.to_string(), new_layout_id))
        }
    
        /// 右键触发模式：在拖拽期间单击右键即可切换分屏叠加层显隐
        pub fn on_right_click_during_drag(&mut self) {
            if let Some(drag) = self.drag.as_mut() {
                drag.right_click_toggled = !drag.right_click_toggled;
                drag.cancelled = false;
            }
        }
    
        /// 拖拽期间 80Hz~120Hz 丝滑驱动（仅在 drag != None 时由定时器驱动，闲置 0 CPU）
        pub fn on_drag_tick(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: Option<&SharedGraphics>,
            muted: bool,
        ) {
            let (drag_hwnd, start_cursor, already_restored, drag_cancelled) = match self.drag.as_ref() {
                Some(d) => (d.dragged_hwnd, d.start_cursor, d.unsnap_restored, d.cancelled),
                None => return,
            };
    
            if muted || !cfg.features.snap_zones || is_hung_window(drag_hwnd) {
                self.hide_overlay_only();
                return;
            }
            // 允许用户在拖拽过程中按 Esc 临时取消分屏叠加层
            if is_key_down(VK_ESCAPE.0 as i32) {
                if let Some(d) = self.drag.as_mut() {
                    d.cancelled = true;
                }
                self.hide_overlay_only();
                return;
            }
            if drag_cancelled {
                return;
            }
    
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_err() {
                return;
            }
    
            // 对标 PowerToys FancyZones 灵魂手感：拖出已吸附分区超过阈值时自动还原原始窗口尺寸并跟手锚定！
            if cfg.snap_zones.restore_original_size && !already_restored {
                let key = drag_hwnd.0 as isize;
                if self.current_zone_by_hwnd.contains_key(&key) {
                    let dx = (pt.x - start_cursor.0).abs();
                    let dy = (pt.y - start_cursor.1).abs();
                    let mon_scale = self
                        .drag
                        .as_ref()
                        .and_then(|d| monitor_for_point(pt.x, pt.y, &d.monitors))
                        .map(|m| (m.dpi as f32 / 96.0).max(1.0))
                        .unwrap_or(1.0);
                    let threshold = ((SNAP_UNSNAP_RESTORE_DRAG_PX as f32) * mon_scale).round() as i32;
                    if dx >= threshold || dy >= threshold {
                        if let Some(orig) = self.pre_snap_rects.get(&key).copied() {
                            if let Some(cur) = get_window_visual_rect(drag_hwnd) {
                                let cur_w = cur.width().max(1) as f64;
                                let ratio_x = ((pt.x - cur.left) as f64 / cur_w).clamp(0.15, 0.85);
                                let restored_w = orig.width();
                                let restored_h = orig.height();
                                let new_left = pt.x - ((restored_w as f64) * ratio_x).round() as i32;
                                let new_top = cur.top;
                                let target_rect =
                                    RectI::from_xywh(new_left, new_top, restored_w, restored_h);
                                let _ = place_window_visual_rect(drag_hwnd, target_rect);
                            }
                            self.current_zone_by_hwnd.remove(&key);
                            self.pre_snap_rects.remove(&key);
                        }
                        if let Some(d) = self.drag.as_mut() {
                            d.unsnap_restored = true;
                        }
                    }
                }
            }
    
            let Some(drag) = self.drag.as_mut() else {
                return;
            };
            let Some(mon) = monitor_for_point(pt.x, pt.y, &drag.monitors) else {
                return;
            };
    
            let dpi_scale = (mon.dpi as f32 / 96.0).max(1.0);
            let shift_down = is_key_down(VK_SHIFT.0 as i32);
            let ctrl_down = is_key_down(VK_CONTROL.0 as i32);
    
            let triggered = match cfg.snap_zones.trigger_mode {
                SnapTriggerMode::Shift => shift_down,
                SnapTriggerMode::RightClick => drag.right_click_toggled || shift_down,
                SnapTriggerMode::TopEdge => {
                    let trigger_y = mon.work_rect.top
                        + ((SNAP_TOP_EDGE_TRIGGER_PX as f32) * dpi_scale).round() as i32;
                    let cancel_y = mon.work_rect.top
                        + ((SNAP_TOP_EDGE_CANCEL_PX as f32) * dpi_scale).round() as i32;
                    if pt.y <= trigger_y {
                        drag.top_edge_latched = true;
                    } else if drag.top_edge_latched && pt.y > cancel_y && !shift_down && drag.hovered_indices.is_empty() {
                        drag.top_edge_latched = false;
                    }
                    drag.top_edge_latched || shift_down
                }
                SnapTriggerMode::Always => true,
            };
    
            if !triggered {
                drag.ctrl_anchor_zone = None;
                if drag.overlay_visible {
                    drag.overlay_visible = false;
                    HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
                    drag.hovered_indices.clear();
                    drag.overlay_fade_started = None;
                    drag.layout_indicator = None;
                    drag.zone_weights.fill(0.0);
                    drag.last_render_key = (String::new(), String::new(), Vec::new(), 0);
                    if let Some(oh) = self.overlay_hwnd {
                        unsafe {
                            let _ = ShowWindow(oh, SW_HIDE);
                        }
                    }
                }
                return;
            }
    
            // 切换显示器或首次激活时重新求解分区布局（4 级解析：含虚拟桌面、横/竖屏默认与无布局静默）
            if drag.active_monitor_id != mon.id || (drag.active_zones.is_empty() && !drag.active_layout_is_none) {
                let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                    resolve_window_or_current_desktop_id(drag.dragged_hwnd)
                } else {
                    None
                };
                let layout = cfg.resolve_layout_for_monitor(&mon, desktop_id.as_deref());
                let lang = cfg.resolved_language();
                drag.active_monitor_id = mon.id.clone();
                drag.active_desktop_id = desktop_id;
                drag.active_layout_id = layout.id.clone();
                drag.active_layout_name = lang.layout_display_name(layout);
                drag.active_highlight_distance_px =
                    layout.effective_highlight_distance(cfg.snap_zones.edge_threshold_px);
                drag.active_layout_is_none = layout.layout_type == ZoneLayoutType::None;
                let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
                drag.active_zones = layout.resolve(mon.work_rect, gap);
                drag.zone_weights = vec![0.0; drag.active_zones.len()];
                drag.ctrl_anchor_zone = None;
                drag.layout_indicator = None;
                drag.last_render_key = (String::new(), String::new(), Vec::new(), 0);
            }
    
            // 若该屏显式配置为「无布局」，保持完全静默不干扰原生拖拽
            if drag.active_layout_is_none || drag.active_zones.is_empty() {
                if drag.overlay_visible {
                    self.hide_overlay_only();
                }
                return;
            }
    
            if !drag.overlay_visible {
                drag.overlay_fade_started = Some(Instant::now());
                drag.last_anim_tick = Instant::now();
            }
    
            let base_edge = drag
                .active_highlight_distance_px
                .max(SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX / 2);
            let edge_px = ((base_edge as f32) * dpi_scale).round() as i32;
            // 严格遵守 allow_multi_zone_span 开关：关闭后彻底禁用接缝跨区与按住 Ctrl 框选跨区合并
            let allow_multi = cfg.snap_zones.allow_multi_zone_span;
            let mut hovered = hit_test_zones(&drag.active_zones, pt.x, pt.y, allow_multi, edge_px);
    
            // 复刻 FancyZones 标志性按住 Ctrl 多区框选跨区合并：
            // 从首次按 Ctrl 的起始锚点分区到当前光标所在分区的外接包围盒相交全部分区自动融合！
            if allow_multi && ctrl_down {
                if let Some(&first_hit) = hovered.first() {
                    let anchor = *drag.ctrl_anchor_zone.get_or_insert(first_hit);
                    if anchor != first_hit
                        && let Some(span_box) = merge_zone_rects(&drag.active_zones, &[anchor, first_hit]) {
                            let spanned: Vec<usize> = drag
                                .active_zones
                                .iter()
                                .filter(|z| z.rect.intersect(&span_box).is_some())
                                .map(|z| z.index)
                                .collect();
                            if !spanned.is_empty() {
                                hovered = spanned;
                            }
                        }
                }
            } else {
                drag.ctrl_anchor_zone = None;
            }
            drag.hovered_indices = hovered.clone();
    
            // 推进 144Hz 丝滑动效（蒙层淡入 + 每分区独立悬停权重平滑插值）
            let now = Instant::now();
            let dt_ms = (now.duration_since(drag.last_anim_tick).as_secs_f32() * 1000.0).clamp(1.0, 50.0);
            drag.last_anim_tick = now;
    
            let mut anim_in_progress = false;
            let fade_alpha = if let Some(started) = drag.overlay_fade_started {
                let t = (started.elapsed().as_secs_f32() * 1000.0) / ANIM_SNAP_OVERLAY_FADE_MS;
                if t >= 1.0 {
                    drag.overlay_fade_started = None;
                    1.0
                } else {
                    anim_in_progress = true;
                    ease_out_cubic(t)
                }
            } else {
                1.0
            };
    
            if drag.zone_weights.len() != drag.active_zones.len() {
                drag.zone_weights = vec![0.0; drag.active_zones.len()];
            }
            for (slot, z) in drag.active_zones.iter().enumerate() {
                let target = if hovered.contains(&z.index) { 1.0 } else { 0.0 };
                let next = exp_damp_f32(drag.zone_weights[slot], target, dt_ms, 26.0);
                if (next - target).abs() > 0.015 {
                    drag.zone_weights[slot] = next;
                    anim_in_progress = true;
                } else if (drag.zone_weights[slot] - target).abs() > 0.0001 {
                    drag.zone_weights[slot] = target;
                    anim_in_progress = true;
                }
            }
    
            // 计算滚轮切换布局指示胶囊的停留/淡出状态（前 1320ms 静默稳定 0 冗余重绘，后 280ms 平滑淡出）
            let mut indicator_text_opt: Option<String> = None;
            let mut indicator_alpha: f32 = 0.0;
            let mut indicator_bucket: u8 = 0;
            if let Some(ind) = drag.layout_indicator.as_ref() {
                let elapsed_ms = ind.shown_at.elapsed().as_secs_f32() * 1000.0;
                let a = compute_layout_indicator_alpha(elapsed_ms);
                if a <= 0.001 {
                    drag.layout_indicator = None;
                } else {
                    indicator_text_opt = Some(ind.text.clone());
                    indicator_alpha = a;
                    indicator_bucket = (a * 255.0).round().clamp(1.0, 255.0) as u8;
                    if elapsed_ms >= SNAP_LAYOUT_INDICATOR_HOLD_MS {
                        anim_in_progress = true;
                    }
                }
            }
    
            let render_key = (
                mon.id.clone(),
                drag.active_layout_id.clone(),
                hovered.clone(),
                indicator_bucket,
            );
            if drag.overlay_visible && drag.last_render_key == render_key && !anim_in_progress {
                return;
            }
    
            if let Some(g) = gfx {
                let zones_clone = drag.active_zones.clone();
                let weights_clone = drag.zone_weights.clone();
                let layout_name = drag.active_layout_name.clone();
                let indicator_ref = indicator_text_opt
                    .as_deref()
                    .map(|t| (t, indicator_alpha));
                if self.ensure_and_render_overlay(
                    g,
                    &mon,
                    &zones_clone,
                    &hovered,
                    &weights_clone,
                    fade_alpha,
                    &layout_name,
                    indicator_ref,
                    false,
                    cfg,
                )
                    && let Some(d) = self.drag.as_mut() {
                        d.overlay_visible = true;
                        HOOK_SNAP_OVERLAY_VISIBLE.store(true, Ordering::Release);
                        d.last_render_key = render_key;
                    }
            }
        }
    
        /// 响应 EVENT_SYSTEM_MOVESIZEEND：若停靠叠加层激活且命中分区则执行两阶段 DWM 精准停靠，随后立即释放叠加层
        /// 返回 true 表示需要调度 2000ms 延迟冷路径内存修剪
        pub fn on_move_size_end(
            &mut self,
            hwnd: HWND,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            let Some(drag) = self.drag.take() else {
                HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
                return false;
            };
            if drag.layout_binding_dirty {
                self.pending_layout_sync = true;
            }
            let was_visible = drag.overlay_visible;
            HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
            self.destroy_overlay_immediately();
    
            if !was_visible || drag.cancelled || drag.hovered_indices.is_empty() {
                return was_visible;
            }
    
            let target_hwnd = if hwnd.0.is_null() {
                drag.dragged_hwnd
            } else {
                hwnd
            };
            if let Some(target_rect) = merge_zone_rects(&drag.active_zones, &drag.hovered_indices) {
                self.record_pre_snap_if_absent(target_hwnd);
                if place_window_visual_rect(target_hwnd, target_rect) {
                    let first_zone = drag.hovered_indices[0];
                    self.current_zone_by_hwnd
                        .insert(target_hwnd.0 as isize, first_zone);
                    if cfg.snap_zones.remember_last_zone && !drag.process_name.is_empty() {
                        self.last_zone_by_proc
                            .insert(drag.process_name.to_ascii_lowercase(), first_zone);
                    }
                    wk_info!(
                        trace_id,
                        "snapZones",
                        "snapped hwnd=0x{:x} proc={} zones={:?} rect=({},{},{},{})",
                        target_hwnd.0 as isize,
                        drag.process_name,
                        drag.hovered_indices,
                        target_rect.left,
                        target_rect.top,
                        target_rect.right,
                        target_rect.bottom
                    );
                }
            }
            true
        }
    
        /// 响应 EVENT_OBJECT_SHOW：若开启 rememberLastZone 且该进程存在历史停靠记录，自动将新开窗口吸附回上次分区
        /// 返回 true 表示已执行自动停靠（避免紧随其后的 centerNewWindows 覆盖）
        pub fn on_window_shown(
            &mut self,
            hwnd: HWND,
            cfg: &WindowKitConfig,
            muted: bool,
            trace_id: &str,
        ) -> bool {
            if muted || !cfg.features.snap_zones || !cfg.snap_zones.remember_last_zone || hwnd.0.is_null() {
                return false;
            }
            let key = hwnd.0 as isize;
            if self.auto_snapped_hwnds.contains(&key) || self.current_zone_by_hwnd.contains_key(&key) {
                return false;
            }
            if unsafe { IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() } {
                return false;
            }
            let excluded = cfg.combined_excluded_apps(&cfg.snap_zones.excluded_apps);
            if !is_auto_snap_candidate(hwnd, &excluded) {
                return false;
            }
            let (_, proc_name, _) = get_window_process_info(hwnd);
            if proc_name.is_empty() {
                return false;
            }
            let proc_key = proc_name.to_ascii_lowercase();
            let Some(&last_zone) = self.last_zone_by_proc.get(&proc_key) else {
                return false;
            };
    
            let monitors = enumerate_monitors();
            let Some(mon) = monitor_for_hwnd(hwnd, &monitors) else {
                return false;
            };
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                resolve_window_or_current_desktop_id(hwnd)
            } else {
                None
            };
            let layout = cfg.resolve_layout_for_monitor(&mon, desktop_id.as_deref());
            if layout.layout_type == ZoneLayoutType::None {
                return false;
            }
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            let Some(rect) = resolve_zone_by_index(&zones, last_zone) else {
                return false;
            };
    
            // 定期清理已销毁窗口句柄，杜绝 HashSet 长期增长
            if self.auto_snapped_hwnds.len() > 256 {
                self.auto_snapped_hwnds
                    .retain(|&raw| unsafe { IsWindow(Some(HWND(raw as *mut std::ffi::c_void))).as_bool() });
            }
            self.auto_snapped_hwnds.insert(key);
    
            if self.snap_hwnd_to_zone_rect(hwnd, last_zone, rect, cfg, trace_id) {
                let class_name = get_window_class_name(hwnd);
                wk_info!(
                    trace_id,
                    "snapZones",
                    "rememberLastZone auto-snapped new hwnd=0x{:x} proc={} class={} to zone={}",
                    key,
                    proc_name,
                    class_name,
                    last_zone
                );
                return true;
            }
            false
        }
    
        /// 窗口销毁时回收记录表条目
        pub fn on_window_destroyed(&mut self, hwnd: HWND) {
            let key = hwnd.0 as isize;
            self.auto_snapped_hwnds.remove(&key);
            self.current_zone_by_hwnd.remove(&key);
            self.pre_snap_rects.remove(&key);
        }
    
        /// Action 5 / 6: 快捷键将当前前台窗口循环移至下一个 (+1) 或上一个 (-1) 分区
        pub fn move_foreground_relative(
            &mut self,
            delta: i32,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.move_window_relative(HWND::default(), delta, cfg, trace_id)
        }

        /// 将指定 HWND（或空时回退当前前台窗）循环移至下一个 (+1) 或上一个 (-1) 分区
        pub fn move_window_relative(
            &mut self,
            hwnd: HWND,
            delta: i32,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.move_window_relative_inner(hwnd, delta, cfg, trace_id, false)
        }

        pub(super) fn move_window_relative_inner(
            &mut self,
            hwnd: HWND,
            delta: i32,
            cfg: &WindowKitConfig,
            trace_id: &str,
            allow_self_pid_in_test: bool,
        ) -> bool {
            let target = if !hwnd.0.is_null() {
                hwnd
            } else {
                resolve_foreground_or_target_hwnd()
            };
            let excluded = cfg.combined_excluded_apps(&cfg.snap_zones.excluded_apps);
            if target.0.is_null()
                || (!allow_self_pid_in_test && !is_manageable_window(target, false, &excluded))
            {
                return false;
            }
            let monitors = enumerate_monitors();
            let Some(mon) = monitor_for_hwnd(target, &monitors) else {
                return false;
            };
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                resolve_window_or_current_desktop_id(target)
            } else {
                None
            };
            let layout = cfg.resolve_layout_for_monitor(&mon, desktop_id.as_deref());
            if layout.layout_type == ZoneLayoutType::None {
                return false;
            }
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            if zones.is_empty() {
                return false;
            }
    
            let key = target.0 as isize;
            let current = self.current_zone_by_hwnd.get(&key).copied();
            let next_pos = match current {
                Some(cur_idx) => {
                    let pos = zones
                        .iter()
                        .position(|z| z.index == cur_idx)
                        .unwrap_or(0) as i32;
                    (pos + delta).rem_euclid(zones.len() as i32) as usize
                }
                None => {
                    if delta >= 0 {
                        0
                    } else {
                        zones.len() - 1
                    }
                }
            };
            let target_zone = &zones[next_pos];
            self.snap_hwnd_to_zone_rect(target, target_zone.index, target_zone.rect, cfg, trace_id)
        }
    
        /// Action 7: 将当前前台窗口精准停靠到 0-based 指定分区索引
        pub fn move_foreground_to_zone_index(
            &mut self,
            zone_index: usize,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.move_window_to_zone_index(HWND::default(), zone_index, cfg, trace_id)
        }

        /// 将指定 HWND（或空时回退当前前台窗）精准停靠到 0-based 指定分区索引
        pub fn move_window_to_zone_index(
            &mut self,
            hwnd: HWND,
            zone_index: usize,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.move_window_to_zone_index_inner(hwnd, zone_index, cfg, trace_id, false)
        }

        pub(super) fn move_window_to_zone_index_inner(
            &mut self,
            hwnd: HWND,
            zone_index: usize,
            cfg: &WindowKitConfig,
            trace_id: &str,
            allow_self_pid_in_test: bool,
        ) -> bool {
            let target = if !hwnd.0.is_null() {
                hwnd
            } else {
                resolve_foreground_or_target_hwnd()
            };
            let excluded = cfg.combined_excluded_apps(&cfg.snap_zones.excluded_apps);
            if target.0.is_null()
                || (!allow_self_pid_in_test && !is_manageable_window(target, false, &excluded))
            {
                return false;
            }
            let monitors = enumerate_monitors();
            let Some(mon) = monitor_for_hwnd(target, &monitors) else {
                return false;
            };
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                resolve_window_or_current_desktop_id(target)
            } else {
                None
            };
            let layout = cfg.resolve_layout_for_monitor(&mon, desktop_id.as_deref());
            if layout.layout_type == ZoneLayoutType::None {
                return false;
            }
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            let Some(rect) = resolve_zone_by_index(&zones, zone_index) else {
                return false;
            };
            self.snap_hwnd_to_zone_rect(target, zone_index, rect, cfg, trace_id)
        }
    
        /// Action 8: 将当前前台窗口从分区还原至停靠前原始大小与坐标
        pub fn restore_foreground_from_zone(&mut self, cfg: &WindowKitConfig, trace_id: &str) -> bool {
            self.restore_window_from_zone(HWND::default(), cfg, trace_id)
        }

        /// 将指定 HWND（或空时回退当前前台窗）从分区还原至停靠前原始大小与坐标
        pub fn restore_window_from_zone(
            &mut self,
            hwnd: HWND,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.restore_window_from_zone_inner(hwnd, cfg, trace_id, false)
        }

        pub(super) fn restore_window_from_zone_inner(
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
            let excluded = cfg.combined_excluded_apps(&cfg.snap_zones.excluded_apps);
            if target.0.is_null()
                || (!allow_self_pid_in_test && !is_manageable_window(target, false, &excluded))
            {
                return false;
            }
            let key = target.0 as isize;
            self.current_zone_by_hwnd.remove(&key);
            let Some(orig) = self.pre_snap_rects.remove(&key) else {
                return false;
            };
            let ok = place_window_visual_rect(target, orig);
            if ok {
                wk_info!(
                    trace_id,
                    "snapZones",
                    "restored hwnd=0x{:x} to original rect ({},{},{},{})",
                    key,
                    orig.left,
                    orig.top,
                    orig.right,
                    orig.bottom
                );
            }
            ok
        }
    
        /// Action 19: 在当前活动显示器上弹出实时 SnapZones Direct2D 预览层（带 110ms 柔滑淡入，lParam=0 立即关闭）
        pub fn show_preview_overlay(
            &mut self,
            cfg: &WindowKitConfig,
            gfx: Option<&SharedGraphics>,
            show: bool,
            trace_id: &str,
        ) -> bool {
            if !show {
                self.hide_preview_overlay();
                return true;
            }
            let Some(g) = gfx else {
                return false;
            };
            let monitors = enumerate_monitors();
            let fg = resolve_foreground_or_target_hwnd();
            let mon = if !fg.0.is_null() {
                monitor_for_hwnd(fg, &monitors)
            } else {
                monitors.first().cloned()
            };
            let Some(mon) = mon else {
                return false;
            };
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                resolve_window_or_current_desktop_id(fg)
            } else {
                None
            };
            let layout = cfg.resolve_layout_for_monitor(&mon, desktop_id.as_deref());
            if layout.layout_type == ZoneLayoutType::None {
                return false;
            }
            let gap = layout.effective_gap(cfg.snap_zones.zone_gap);
            let zones = layout.resolve(mon.work_rect, gap);
            if zones.is_empty() {
                return false;
            }
            let mut weights = vec![0.0f32; zones.len()];
            weights[0] = 1.0;
            let layout_display = cfg.resolved_language().layout_display_name(layout);
            // 仅渲染 1 次 4K 分层表面（初始 SourceConstantAlpha=56），后续 110ms 淡入 100% 走零重绘 ULW_ALPHA
            let ok = self.ensure_and_render_overlay(
                g,
                &mon,
                &zones,
                &[0],
                &weights,
                0.22,
                &layout_display,
                None,
                true,
                cfg,
            );
            if ok {
                self.preview_state = Some(PreviewAnimState {
                    started_at: Instant::now(),
                    done: false,
                });
                wk_debug!(
                    trace_id,
                    "snapZones",
                    "showing preview overlay layout='{}' zones={}",
                    layout.id,
                    zones.len()
                );
            }
            ok
        }
    
        /// Action 21: 通过布局快捷数字键 (0..=9) 瞬切当前显示器(+虚拟桌面)的活动分屏布局
        pub fn apply_layout_by_hotkey_digit(
            &mut self,
            digit: u8,
            cfg: &mut WindowKitConfig,
            trace_id: &str,
        ) -> Option<(String, Option<String>, String)> {
            if digit > 9 {
                return None;
            }
            let layout_id = cfg
                .snap_zones
                .layouts
                .iter()
                .find(|l| l.hotkey_digit == Some(digit))
                .map(|l| l.id.clone())?;
            self.apply_layout_by_id(&layout_id, cfg, trace_id)
        }
    
        /// Action 25: 按指定 layoutId 一键切换当前光标/前台显示器(+虚拟桌面)的活动分屏布局（供鼠标手势内置命令调用）
        pub fn apply_layout_by_id(
            &mut self,
            layout_id: &str,
            cfg: &mut WindowKitConfig,
            trace_id: &str,
        ) -> Option<(String, Option<String>, String)> {
            let trimmed = layout_id.trim();
            if trimmed.is_empty() || cfg.find_layout(trimmed).is_none() {
                return None;
            }
            let monitors = enumerate_monitors();
            let fg = resolve_foreground_or_target_hwnd();
            let mut cursor_pt = POINT::default();
            let mon = if unsafe { GetCursorPos(&mut cursor_pt) }.is_ok() {
                monitor_for_point(cursor_pt.x, cursor_pt.y, &monitors)
            } else {
                None
            }
            .or_else(|| {
                if !fg.0.is_null() {
                    monitor_for_hwnd(fg, &monitors)
                } else {
                    None
                }
            })
            .or_else(|| monitors.first().cloned())?;
            let desktop_id = if cfg.snap_zones.per_virtual_desktop {
                resolve_window_or_current_desktop_id(fg)
            } else {
                None
            };
            cfg.snap_zones.bind_monitor_layout(
                &mon.id,
                desktop_id.as_deref().unwrap_or(""),
                trimmed,
            );
            wk_info!(
                trace_id,
                "snapZones",
                "switched monitor '{}' (desktop={:?}) to layout '{}'",
                mon.id,
                desktop_id,
                trimmed
            );
            Some((mon.id, desktop_id, trimmed.to_string()))
        }
    
        /// 多屏拔插、旋转或虚拟桌面变更时自动自愈，避免遗留旧分辨率半屏叠加层
        pub fn on_topology_changed(&mut self, cfg: &WindowKitConfig, gfx: Option<&SharedGraphics>) {
            if let Some(drag) = self.drag.as_mut() {
                drag.monitors = enumerate_monitors();
                drag.active_monitor_id.clear();
                drag.active_layout_id.clear();
                drag.active_zones.clear();
                drag.layout_indicator = None;
                drag.last_render_key = (String::new(), String::new(), Vec::new(), 0);
            } else if self.preview_state.is_some() {
                let _ = self.show_preview_overlay(cfg, gfx, true, "topo");
            }
        }
    
        pub fn hide_preview_overlay(&mut self) {
            self.preview_state = None;
            if self.drag.is_none() {
                self.destroy_overlay_immediately();
            }
        }
    
        pub fn cancel_and_cleanup(&mut self) {
            if let Some(drag) = self.drag.take()
                && drag.layout_binding_dirty {
                    self.pending_layout_sync = true;
                }
            self.preview_state = None;
            HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
            self.destroy_overlay_immediately();
        }
    
        fn snap_hwnd_to_zone_rect(
            &mut self,
            hwnd: HWND,
            zone_index: usize,
            rect: RectI,
            cfg: &WindowKitConfig,
            trace_id: &str,
        ) -> bool {
            self.record_pre_snap_if_absent(hwnd);
            if place_window_visual_rect(hwnd, rect) {
                let key = hwnd.0 as isize;
                self.current_zone_by_hwnd.insert(key, zone_index);
                if cfg.snap_zones.remember_last_zone {
                    let (_, proc_name, _) = get_window_process_info(hwnd);
                    if !proc_name.is_empty() {
                        self.last_zone_by_proc
                            .insert(proc_name.to_ascii_lowercase(), zone_index);
                    }
                }
                wk_info!(
                    trace_id,
                    "snapZones",
                    "keyboard snapped hwnd=0x{:x} zone={} rect=({},{},{},{})",
                    key,
                    zone_index,
                    rect.left,
                    rect.top,
                    rect.right,
                    rect.bottom
                );
                true
            } else {
                false
            }
        }
    
        fn record_pre_snap_if_absent(&mut self, hwnd: HWND) {
            let key = hwnd.0 as isize;
            if !self.pre_snap_rects.contains_key(&key)
                && let Some(vis) = get_window_visual_rect(hwnd) {
                    self.pre_snap_rects.insert(key, vis);
                }
        }
    
        fn hide_overlay_only(&mut self) {
            HOOK_SNAP_OVERLAY_VISIBLE.store(false, Ordering::Release);
            if let Some(d) = self.drag.as_mut() {
                d.overlay_visible = false;
                d.hovered_indices.clear();
                d.ctrl_anchor_zone = None;
                d.overlay_fade_started = None;
                d.layout_indicator = None;
                d.last_render_key = (String::new(), String::new(), Vec::new(), 0);
            }
            if let Some(oh) = self.overlay_hwnd {
                unsafe {
                    if IsWindow(Some(oh)).as_bool() {
                        let _ = ShowWindow(oh, SW_HIDE);
                    }
                }
            }
        }
    
        fn destroy_overlay_immediately(&mut self) {
            if let Some(oh) = self.overlay_hwnd.take() {
                unsafe {
                    if IsWindow(Some(oh)).as_bool() {
                        let _ = ShowWindow(oh, SW_HIDE);
                        let _ = DestroyWindow(oh);
                    }
                }
            }
        }
    
        #[allow(clippy::too_many_arguments)]
        fn ensure_and_render_overlay(
            &mut self,
            gfx: &SharedGraphics,
            mon: &MonitorInfo,
            zones: &[ResolvedZone],
            hovered: &[usize],
            zone_weights: &[f32],
            fade_alpha: f32,
            layout_name: &str,
            switch_indicator: Option<(&str, f32)>,
            is_preview: bool,
            cfg: &WindowKitConfig,
        ) -> bool {
            if self.overlay_hwnd.is_none() {
                self.overlay_hwnd = create_snap_overlay_window();
            }
            let Some(oh) = self.overlay_hwnd else {
                return false;
            };
    
            let work = mon.work_rect;
            let w = work.width();
            let h = work.height();
            if w <= 0 || h <= 0 {
                return false;
            }
    
            let _ = (gfx, is_preview, merge_zone_rects(zones, hovered));
            let dark = cfg.is_dark_theme();
            let accent = parse_hex_color(&cfg.accent_color, [0.23, 0.51, 0.96]);
            let scale = cfg.effective_ui_scale(mon);
            let source_alpha = (fade_alpha.clamp(0.10, 1.0) * 255.0).round() as u8;
            let items: Vec<SnapZoneRenderItem> = zones
                .iter()
                .enumerate()
                .map(|(slot, z)| SnapZoneRenderItem {
                    index: z.index,
                    rect: z.rect,
                    hovered: hovered.contains(&z.index),
                    weight: zone_weights
                        .get(slot)
                        .copied()
                        .unwrap_or_else(|| if hovered.contains(&z.index) { 1.0 } else { 0.0 })
                        .clamp(0.0, 1.0),
                    label: (z.index + 1).to_string(),
                })
                .collect();
            let rendered = overlay_graphics_renderer().render_snap_zones_overlay(&SnapOverlayRenderParams {
                hwnd: oh,
                monitor_rect: work,
                layout_name: layout_name.to_string(),
                indicator_text: switch_indicator.map(|(t, _)| t.to_string()),
                indicator_alpha: switch_indicator.map(|(_, a)| a).unwrap_or(0.0),
                accent_rgb: accent,
                dark,
                dpi_scale: scale,
                overlay_alpha: source_alpha,
                zones: items,
            });
            let _ = rendered;
            unsafe {
                let _ = SetWindowPos(oh, Some(HWND_TOPMOST), work.left, work.top, w, h, SWP_NOACTIVATE);
                let _ = ShowWindow(oh, SW_SHOWNOACTIVATE);
            }
            true
        }
    }

    impl Default for SnapZonesManager {
        fn default() -> Self {
            Self::new()
        }
    }
    
    impl Drop for SnapZonesManager {
        fn drop(&mut self) {
            self.cancel_and_cleanup();
        }
    }
    
    fn is_key_down(vk: i32) -> bool {
        unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 }
    }
    
    fn ensure_snap_overlay_class() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(SNAP_ZONES_WINDOW_CLASS);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(snap_overlay_wnd_proc),
                hInstance: hinst,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: PCWSTR(cls.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }
    
    fn create_snap_overlay_window() -> Option<HWND> {
        ensure_snap_overlay_class();
        unsafe {
            let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
            let cls = to_wide(SNAP_ZONES_WINDOW_CLASS);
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
    
    unsafe extern "system" fn snap_overlay_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    
}
#[cfg(feature = "windows-pal")]
pub use win_impl::SnapZonesManager;
#[cfg(all(test, feature = "windows-pal"))]
use win_impl::DragSession;
#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(feature = "windows-pal")]
    use crate::core::geometry::RectI;
    #[cfg(feature = "windows-pal")]
    use crate::core::win_utils::MonitorInfo;

    #[cfg(feature = "windows-pal")]
    fn test_monitor() -> MonitorInfo {
        MonitorInfo {
            hmonitor: 1,
            id: "MON-TEST-1".to_string(),
            device_name: r"\\.\DISPLAY1".to_string(),
            friendly_name: "Test Display".to_string(),
            physical_rect: RectI::new(0, 0, 2560, 1440),
            work_rect: RectI::new(0, 0, 2560, 1400),
            dpi: 96,
            scale_percent: 100,
            is_primary: true,
        }
    }

    #[test]
    fn snap_wheel_step_and_indicator_alpha_fade_curve() {
        assert_eq!(snap_wheel_step_from_delta(-120), Some(1));
        assert_eq!(snap_wheel_step_from_delta(-30), Some(1));
        assert_eq!(snap_wheel_step_from_delta(120), Some(-1));
        assert_eq!(snap_wheel_step_from_delta(30), Some(-1));
        assert_eq!(snap_wheel_step_from_delta(0), None);

        assert!((compute_layout_indicator_alpha(0.0) - 1.0).abs() < 1e-6);
        assert!((compute_layout_indicator_alpha(1200.0) - 1.0).abs() < 1e-6);
        let mid = compute_layout_indicator_alpha(SNAP_LAYOUT_INDICATOR_HOLD_MS + 140.0);
        assert!(mid > 0.0 && mid < 1.0, "mid fade alpha should decay smoothly: {mid}");
        assert_eq!(
            compute_layout_indicator_alpha(
                SNAP_LAYOUT_INDICATOR_HOLD_MS + SNAP_LAYOUT_INDICATOR_FADE_MS
            ),
            0.0
        );
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn cycle_layout_during_drag_updates_session_binds_config_and_marks_dirty() {
        let mut cfg = WindowKitConfig {
            enabled: true,
            ui_lang: "en-US".to_string(),
            ..Default::default()
        };
        cfg.features.snap_zones = true;

        let mon = test_monitor();
        let initial_layout = cfg.find_layout("template_columns").unwrap().clone();
        let initial_zones = initial_layout.resolve(mon.work_rect, 16);

        let mut mgr = SnapZonesManager::new();
        mgr.drag = Some(DragSession {
            dragged_hwnd: HWND::default(),
            process_name: "notepad.exe".to_string(),
            start_cursor: (100, 100),
            unsnap_restored: false,
            right_click_toggled: false,
            top_edge_latched: false,
            cancelled: false,
            monitors: vec![mon.clone()],
            active_monitor_id: mon.id.clone(),
            active_desktop_id: None,
            active_layout_id: initial_layout.id.clone(),
            active_layout_name: "Columns".to_string(),
            active_highlight_distance_px: 20,
            active_layout_is_none: false,
            active_zones: initial_zones,
            hovered_indices: vec![0],
            ctrl_anchor_zone: Some(0),
            zone_weights: vec![1.0, 0.0, 0.0],
            overlay_fade_started: None,
            last_anim_tick: Instant::now(),
            overlay_visible: false,
            layout_indicator: None,
            layout_binding_dirty: false,
            last_render_key: (mon.id.clone(), initial_layout.id.clone(), vec![0], 0),
        });

        // 浮层未显示时不切换
        assert!(mgr.cycle_layout_during_drag(1, &mut cfg, "t1").is_none());

        // 激活浮层后关闭开关不切换
        mgr.drag.as_mut().unwrap().overlay_visible = true;
        cfg.snap_zones.scroll_wheel_switch_layout = false;
        assert!(mgr.cycle_layout_during_drag(1, &mut cfg, "t2").is_none());

        // 开启开关后向下滚轮 (+1)：从 template_columns -> template_rows
        cfg.snap_zones.scroll_wheel_switch_layout = true;
        let res = mgr
            .cycle_layout_during_drag(1, &mut cfg, "t3")
            .expect("should switch to next layout");
        assert_eq!(res, ("MON-TEST-1".to_string(), String::new(), "template_rows".to_string()));
        assert_eq!(cfg.resolve_layout_for_monitor(&mon, None).id, "template_rows");

        {
            let drag = mgr.drag.as_ref().unwrap();
            assert_eq!(drag.active_layout_id, "template_rows");
            assert_eq!(drag.ctrl_anchor_zone, None);
            assert!(drag.layout_binding_dirty);
            let ind = drag.layout_indicator.as_ref().expect("indicator capsule must be populated");
            assert!(ind.text.contains("(3/5)"), "unexpected indicator text: {}", ind.text);
        }

        // 结束拖拽后消费脏标记同步宿主（仅消费一次）
        mgr.cancel_and_cleanup();
        assert!(mgr.take_pending_layout_sync());
        assert!(!mgr.take_pending_layout_sync());
        assert!(!HOOK_SNAP_OVERLAY_VISIBLE.load(Ordering::Acquire));
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn explicit_target_snap_move_and_restore_work_for_non_foreground_window() {
        use std::ffi::c_void;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
            SetThreadDpiAwarenessContext,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassExW, SWP_NOACTIVATE,
            SWP_SHOWWINDOW, SetWindowPos, WNDCLASSEXW, WS_EX_APPWINDOW, WS_OVERLAPPEDWINDOW,
        };
        use windows::core::PCWSTR;

        struct DpiCtxGuard(DPI_AWARENESS_CONTEXT);
        impl Drop for DpiCtxGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = SetThreadDpiAwarenessContext(self.0);
                }
            }
        }
        let _dpi_guard = DpiCtxGuard(unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
        });

        unsafe extern "system" fn test_wnd_proc(
            h: HWND,
            m: u32,
            w: WPARAM,
            l: LPARAM,
        ) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }

        let cls = crate::core::win_utils::to_wide("T3kSnapTargetTestWnd");
        let title = crate::core::win_utils::to_wide("SnapTargetTest");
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
                420,
                320,
                None,
                None,
                Some(hinst.into()),
                None,
            )
        }
        .expect("create snap target window");
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                None,
                160,
                140,
                420,
                320,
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

        let mut cfg = WindowKitConfig {
            enabled: true,
            ui_lang: "en-US".to_string(),
            ..Default::default()
        };
        cfg.features.snap_zones = true;

        let mut mgr = SnapZonesManager::new();
        let orig_vis = get_window_visual_rect(hwnd).expect("orig visual rect");
        // 生产公开接口对同进程自身窗口保持过滤拦截
        assert!(!mgr.move_window_to_zone_index(hwnd, 0, &cfg, "snap_self_guard"));
        // 显式非前台目标 HWND 绕过 GetForegroundWindow() 锁定，直接搬移/顺移/还原
        assert!(mgr.move_window_to_zone_index_inner(hwnd, 0, &cfg, "snap_test", true));
        let snapped_vis = get_window_visual_rect(hwnd).expect("snapped visual rect");
        assert_ne!(
            snapped_vis, orig_vis,
            "explicit target window must move to zone 0 even without SetForegroundWindow"
        );

        assert!(mgr.move_window_relative_inner(hwnd, 1, &cfg, "snap_test", true));
        let next_vis = get_window_visual_rect(hwnd).expect("next visual rect");
        assert_ne!(
            next_vis, snapped_vis,
            "move_window_relative(+1) must move explicit target to zone 1"
        );

        assert!(mgr.restore_window_from_zone_inner(hwnd, &cfg, "snap_test", true));
        let restored_vis = get_window_visual_rect(hwnd).expect("restored visual rect");
        assert_eq!(restored_vis, orig_vis);
        let _ = std::ptr::null::<c_void>();
    }
}
