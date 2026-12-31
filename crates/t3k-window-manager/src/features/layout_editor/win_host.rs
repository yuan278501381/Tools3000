// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/win_host.rs — 全屏编辑器 Win32 窗口、输入调度与会话管理器
// ─────────────────────────────────────────────────────────────────────────────

use super::interaction::ClickOutcome;
use super::state::{
    can_editor_wheel_switch_layout, should_ignore_modifier_auto_repeat, snapshot_from_layout,
    ActiveSnapGuide, CanvasHandle, EditorCloseOutcome, EditorSnapshot, GridDividerHit,
    OpenEditorRequest,
};
use super::win_render::{EditorGraphics, EditorSurface};
use crate::core::config::{
    cycle_non_empty_layout, parse_hex_color, WindowKitConfig, ZoneLayout, ZoneLayoutType,
};
use crate::core::constants::{
    FILE_LAYOUT_EDITOR_RESULT, HOST_EDITOR_RESULT_MSG_NAME, HOST_MESSAGE_WINDOW_CLASS,
    LAYOUT_EDITOR_WINDOW_CLASS, WM_WK_INTERNAL_EDITOR_EVENT,
};
use crate::core::geometry::{NormalizedZone, RectI};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::core::json::JsonValue;
use crate::core::win_utils::{
    enumerate_monitors, enumerate_visible_windows_on_monitor, get_current_virtual_desktop_id,
    get_virtual_desktop_name, monitor_for_point, to_wide, write_text_file_atomic, MonitorInfo,
    RealWindowSnapshot,
};
use crate::pal::SharedGraphics;
use crate::{wk_debug, wk_info, wk_warn};
use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicI64, AtomicIsize, AtomicU32, Ordering};
use std::sync::Once;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, ReleaseCapture, SetFocus, VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetCursorPos, IsWindow,
    LoadCursorW, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SetCursor,
    SetForegroundWindow, SetWindowPos, ShowWindow, CS_DBLCLKS, CS_HREDRAW, CS_VREDRAW, HCURSOR,
    HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS,
    IDC_SIZENWSE, IDC_SIZEWE, SC_CONTEXTHELP, SC_KEYMENU, SW_HIDE, SW_SHOW, WM_CAPTURECHANGED,
    WM_CLOSE, WM_HELP, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SYSCOMMAND, WM_SYSKEYDOWN,
    WM_SYSKEYUP, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 窗口过程与主线程之间的无锁事件转发契约
// ─────────────────────────────────────────────────────────────────────────────

static EDITOR_CONTROL_HWND: AtomicIsize = AtomicIsize::new(0);
pub(super) static EDITOR_CURSOR_KIND: AtomicU32 = AtomicU32::new(0);
static EDITOR_LATEST_PT: AtomicI64 = AtomicI64::new(0);
static EDITOR_MOVE_PENDING: AtomicU32 = AtomicU32::new(0);
static HOST_EDITOR_RESULT_MSG: AtomicU32 = AtomicU32::new(0);

pub(super) const CURSOR_ARROW: u32 = 0;
pub(super) const CURSOR_HAND: u32 = 1;
pub(super) const CURSOR_SIZEALL: u32 = 2;
pub(super) const CURSOR_SIZEWE: u32 = 3;
pub(super) const CURSOR_SIZENS: u32 = 4;
pub(super) const CURSOR_SIZENWSE: u32 = 5;
pub(super) const CURSOR_SIZENESW: u32 = 6;

const ED_EVT_MOUSEMOVE: usize = 1;
const ED_EVT_LBUTTONDOWN: usize = 2;
const ED_EVT_LBUTTONUP: usize = 3;
const ED_EVT_LBUTTONDBLCLK: usize = 4;
const ED_EVT_RBUTTONDOWN: usize = 5;
const ED_EVT_KEYDOWN: usize = 6;
const ED_EVT_KEYUP: usize = 7;
const ED_EVT_CAPTURE_LOST: usize = 8;
const ED_EVT_CLOSE: usize = 9;
const ED_EVT_MOUSEWHEEL: usize = 10;

pub(super) const MIN_CANVAS_W: f64 = 0.06;
pub(super) const MIN_CANVAS_H: f64 = 0.06;

fn pack_xy(x: i32, y: i32) -> i64 {
    ((x as u32 as u64) | ((y as u32 as u64) << 32)) as i64
}

fn unpack_xy(v: i64) -> (i32, i32) {
    let u = v as u64;
    ((u & 0xFFFF_FFFF) as u32 as i32, (u >> 32) as u32 as i32)
}

fn unpack_lparam_xy(lp: isize) -> (i32, i32) {
    let x = (lp as u32 & 0xFFFF) as i16 as i32;
    let y = (((lp as u32) >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

pub(super) fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

pub(super) fn cursor_handle_for_kind(kind: u32) -> HCURSOR {
    unsafe {
        let id = match kind {
            CURSOR_HAND => IDC_HAND,
            CURSOR_SIZEALL => IDC_SIZEALL,
            CURSOR_SIZEWE => IDC_SIZEWE,
            CURSOR_SIZENS => IDC_SIZENS,
            CURSOR_SIZENWSE => IDC_SIZENWSE,
            CURSOR_SIZENESW => IDC_SIZENESW,
            _ => IDC_ARROW,
        };
        LoadCursorW(None, id).unwrap_or_default()
    }
}

fn host_result_message_id() -> u32 {
    let cached = HOST_EDITOR_RESULT_MSG.load(Ordering::Acquire);
    if cached != 0 {
        return cached;
    }
    let name = to_wide(HOST_EDITOR_RESULT_MSG_NAME);
    let msg = unsafe { RegisterWindowMessageW(PCWSTR(name.as_ptr())) };
    HOST_EDITOR_RESULT_MSG.store(msg, Ordering::Release);
    msg
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 复用型 32bpp Direct2D 分层渲染表面（编辑期 0 重分配，退出即完全销毁归还内存）
// ─────────────────────────────────────────────────────────────────────────────

/// 预构建 Direct2D / DirectWrite 渲染资源缓存（随 EditorSurface 生命周期复用，鼠标滑动热路径 0 COM 分配）


#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DockButtonId {
    DragGrip,
    ModeGrid,
    ModeCanvas,
    AddOrPreset,
    CaptureWindows,
    GapMinus,
    GapPlus,
    Undo,
    Cancel,
    Save,
}

#[derive(Debug, Clone)]
pub(super) struct DockButtonRect {
    pub(super) id: DockButtonId,
    pub(super) rect: RectI, // 相对编辑器窗口局部坐标
    pub(super) label: String,
    pub(super) active: bool,
    pub(super) primary: bool,
    pub(super) accent_outline: bool,
    pub(super) disabled: bool,
}

#[derive(Debug, Clone)]
pub(super) enum ActiveDrag {
    DockMove {
        offset_x: i32,
        offset_y: i32,
    },
    GridDivider {
        is_vertical: bool,
        track_index: usize,
    },
    GridMarquee {
        start_x: i32,
        start_y: i32,
        cur_x: i32,
        cur_y: i32,
        start_zone: Option<usize>,
    },
    CanvasTransform {
        zone_idx: usize,
        handle: CanvasHandle,
        start_x: i32,
        start_y: i32,
        orig_zone: NormalizedZone,
        pushed_undo: bool,
    },
}


pub(super) struct EditorSession {
    pub(super) hwnd: HWND,
    pub(super) surface: EditorSurface,
    pub(super) monitor: MonitorInfo,
    pub(super) desktop_id: Option<String>,
    pub(super) desktop_label: String,
    pub(super) per_virtual_desktop: bool,
    pub(super) source_layout_id: String,
    pub(super) source_layout_name: String,
    pub(super) source_display_name: String,
    pub(super) source_built_in: bool,
    pub(super) source_show_spacing: bool,
    pub(super) source_highlight_distance: Option<i32>,
    pub(super) source_hotkey_digit: Option<u8>,
    pub(super) return_to_hub: bool,
    pub(super) dirty: bool,
    pub(super) lang: WindowKitLanguage,
    pub(super) ui_scale_pref: String,
    pub(super) dark_theme: bool,
    pub(super) accent_rgb: [f32; 3],
    pub(super) restore_settings_hwnd: Option<isize>,
    pub(super) state: EditorSnapshot,
    pub(super) undo_stack: Vec<EditorSnapshot>,
    pub(super) preset_cycle: usize,
    pub(super) real_windows: Vec<RealWindowSnapshot>,
    pub(super) selected_zone: Option<usize>,
    pub(super) hovered_zone: Option<usize>,
    pub(super) hovered_divider: Option<GridDividerHit>,
    pub(super) hovered_dock_btn: Option<DockButtonId>,
    pub(super) cursor_local: (i32, i32),
    pub(super) shift_down: bool,
    pub(super) alt_down: bool,
    pub(super) dock_x: i32,
    pub(super) dock_y: i32,
    pub(super) dock_rect: RectI,
    pub(super) dock_buttons: Vec<DockButtonRect>,
    pub(super) drag: Option<ActiveDrag>,
    pub(super) active_guides: Vec<ActiveSnapGuide>,
    pub(super) status_toast: Option<(String, Instant)>,
}

pub struct LayoutEditorManager {
    control_hwnd: HWND,
    session: Option<EditorSession>,
}

impl LayoutEditorManager {
    pub fn new(control_hwnd: HWND) -> Self {
        Self {
            control_hwnd,
            session: None,
        }
    }

    pub fn set_control_hwnd(&mut self, hwnd: HWND) {
        self.control_hwnd = hwnd;
        EDITOR_CONTROL_HWND.store(hwnd.0 as isize, Ordering::Release);
    }

    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    /// 启动 1:1 全屏原生 Direct2D 布局编辑器（自动识别目标显示器、当前虚拟桌面与底层真实窗口）
    pub fn open(
        &mut self,
        req: OpenEditorRequest,
        cfg: &WindowKitConfig,
        gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) -> bool {
        // 若已开启则直接置顶聚焦
        if let Some(sess) = &self.session {
            unsafe {
                let _ = SetForegroundWindow(sess.hwnd);
                let _ = SetFocus(Some(sess.hwnd));
            }
            return true;
        }
        let Some(g) = gfx else {
            wk_warn!(trace_id, "layoutEditor", "SharedGraphics unavailable");
            return false;
        };
        let monitors = enumerate_monitors();
        if monitors.is_empty() {
            return false;
        }

        // 1. 解析目标显示器（优先显式指定 monitorId，否则取光标所在显示器）
        let target_mon = req
            .monitor_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .and_then(|mid| {
                monitors
                    .iter()
                    .find(|m| m.id.eq_ignore_ascii_case(mid))
                    .cloned()
            })
            .or_else(|| {
                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    monitor_for_point(pt.x, pt.y, &monitors)
                } else {
                    None
                }
            })
            .or_else(|| monitors.first().cloned());
        let Some(mon) = target_mon else {
            return false;
        };

        // 2. 解析当前虚拟桌面 GUID 与自定义名称
        let desktop_id = req
            .desktop_id
            .filter(|s| !s.trim().is_empty())
            .or_else(get_current_virtual_desktop_id);
        let desktop_label = desktop_id
            .as_deref()
            .and_then(get_virtual_desktop_name)
            .unwrap_or_default();

        // 3. 解析待编辑布局（支持从 Hub 新建网格/画布自定义布局或编辑既有布局）
        let lang = WindowKitLanguage::resolve_with_fallback(&req.ui_lang, &cfg.ui_lang);
        let chosen_layout: ZoneLayout = if req.is_new_custom {
            let mode = match req.initial_mode {
                Some(ZoneLayoutType::Canvas) => ZoneLayoutType::Canvas,
                _ => ZoneLayoutType::Grid,
            };
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let name = req
                .custom_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| lang.text(UiKey::EdCustomLayoutDefault).to_string());
            if mode == ZoneLayoutType::Canvas {
                ZoneLayout::new_canvas(
                    format!("custom_{ts}"),
                    name,
                    false,
                    vec![NormalizedZone {
                        index: 0,
                        x: 0.28,
                        y: 0.18,
                        width: 0.44,
                        height: 0.62,
                    }],
                    Some(cfg.snap_zones.zone_gap),
                )
            } else {
                ZoneLayout::new_grid(
                    format!("custom_{ts}"),
                    name,
                    false,
                    1,
                    2,
                    vec![100.0],
                    vec![50.0, 50.0],
                    vec![vec![0, 1]],
                    Some(cfg.snap_zones.zone_gap),
                )
            }
        } else {
            req.layout_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .and_then(|lid| cfg.find_layout(lid))
                .unwrap_or_else(|| {
                    cfg.resolve_layout_for_monitor(
                        &mon,
                        if cfg.snap_zones.per_virtual_desktop {
                            desktop_id.as_deref()
                        } else {
                            None
                        },
                    )
                })
                .clone()
        };

        let work = mon.work_rect;
        let w = work.width();
        let h = work.height();
        if w < 200 || h < 160 {
            return false;
        }

        // 4. 在覆盖层显示前，先采集底层真实可见窗口（排除触发编辑器的设置窗）
        let exclude_hwnd = req
            .restore_settings_hwnd
            .filter(|&raw| raw > 0)
            .map(|raw| HWND(raw as *mut c_void));
        let real_windows = enumerate_visible_windows_on_monitor(&mon, exclude_hwnd, &[]);

        // 5. 创建复用表面与全屏分层交互窗口
        let scale = cfg.effective_ui_scale(&mon);
        let dark_theme = cfg.is_dark_theme();
        let accent_rgb = parse_hex_color(&cfg.accent_color, [0.23, 0.51, 0.96]);
        let _ = g;
        let ed_gfx = match EditorGraphics::new() {
            Ok(eg) => eg,
            Err(e) => {
                wk_warn!(trace_id, "layoutEditor", "graphics init failed: {}", e);
                return false;
            }
        };
        let surface = match EditorSurface::new(&ed_gfx, w, h, scale, dark_theme, accent_rgb, lang) {
            Ok(s) => s,
            Err(e) => {
                wk_warn!(trace_id, "layoutEditor", "surface init failed: {}", e);
                return false;
            }
        };
        let Some(hwnd) = create_layout_editor_window(work) else {
            wk_warn!(trace_id, "layoutEditor", "create editor window failed");
            return false;
        };

        let state = snapshot_from_layout(&chosen_layout, chosen_layout.effective_gap(cfg.snap_zones.zone_gap));
        let selected_zone = if state.mode == ZoneLayoutType::Canvas && !state.canvas_zones.is_empty() {
            Some(0)
        } else {
            None
        };

        let mut sess = EditorSession {
            hwnd,
            surface,
            monitor: mon.clone(),
            desktop_id,
            desktop_label,
            per_virtual_desktop: cfg.snap_zones.per_virtual_desktop,
            source_layout_id: chosen_layout.id.clone(),
            source_layout_name: chosen_layout.name.clone(),
            source_display_name: lang.layout_display_name(&chosen_layout),
            source_built_in: chosen_layout.built_in,
            source_show_spacing: chosen_layout.show_spacing,
            source_highlight_distance: chosen_layout.highlight_distance,
            source_hotkey_digit: chosen_layout.hotkey_digit,
            return_to_hub: req.return_to_hub,
            dirty: req.is_new_custom,
            lang,
            ui_scale_pref: cfg.ui_scale.clone(),
            dark_theme,
            accent_rgb,
            restore_settings_hwnd: req.restore_settings_hwnd,
            state,
            undo_stack: Vec::new(),
            preset_cycle: 0,
            real_windows,
            selected_zone,
            hovered_zone: None,
            hovered_divider: None,
            hovered_dock_btn: None,
            cursor_local: (w / 2, h / 2),
            shift_down: is_vk_down(VK_SHIFT.0),
            alt_down: is_vk_down(VK_MENU.0),
            dock_x: 0,
            dock_y: (18.0 * scale).round() as i32,
            dock_rect: RectI::default(),
            dock_buttons: Vec::new(),
            drag: None,
            active_guides: Vec::new(),
            status_toast: None,
        };
        sess.rebuild_dock_geometry(true);
        sess.render();

        unsafe {
            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), work.left, work.top, w, h, Default::default());
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            let _ = SetFocus(Some(hwnd));
        }

        EDITOR_CURSOR_KIND.store(CURSOR_ARROW, Ordering::Release);
        wk_info!(
            trace_id,
            "layoutEditor",
            "opened 1:1 fullscreen editor on {} ({}x{} @{}%) layout='{}' realWindows={}",
            mon.friendly_name,
            w,
            h,
            mon.scale_percent,
            chosen_layout.id,
            sess.real_windows.len()
        );
        self.session = Some(sess);
        true
    }

    /// 多屏拔插、旋转或分辨率变化时原地重建 Surface 并自适应重排，避免花屏或卡死
    pub fn on_topology_changed(&mut self, gfx: Option<&SharedGraphics>) {
        let _ = gfx;
        let Some(sess) = self.session.as_mut() else {
            return;
        };
        let monitors = enumerate_monitors();
        if monitors.is_empty() {
            return;
        }
        let next_mon = monitors
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(&sess.monitor.id))
            .cloned()
            .unwrap_or_else(|| monitors[0].clone());
        let w = next_mon.work_rect.width();
        let h = next_mon.work_rect.height();
        if w < 200 || h < 160 {
            return;
        }
        if next_mon.work_rect != sess.monitor.work_rect || next_mon.dpi != sess.monitor.dpi {
            let next_scale = crate::core::ui_scale::effective_ui_scale_for_monitor(
                &sess.ui_scale_pref,
                &next_mon,
            );
            if let Ok(ed_gfx) = EditorGraphics::new()
                && let Ok(new_surface) = EditorSurface::new(
                    &ed_gfx,
                    w,
                    h,
                    next_scale,
                    sess.dark_theme,
                    sess.accent_rgb,
                    sess.lang,
                ) {
                    sess.surface = new_surface;
                    sess.monitor = next_mon.clone();
                    sess.rebuild_dock_geometry(true);
                    unsafe {
                        let _ = SetWindowPos(
                            sess.hwnd,
                            Some(HWND_TOPMOST),
                            next_mon.work_rect.left,
                            next_mon.work_rect.top,
                            w,
                            h,
                            Default::default(),
                        );
                    }
                    sess.render();
                }
        }
    }

    /// 处理由窗口过程转发来的交互事件
    pub fn handle_event(
        &mut self,
        evt: usize,
        payload: isize,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) -> EditorCloseOutcome {
        let Some(sess) = self.session.as_mut() else {
            return EditorCloseOutcome::StillOpen;
        };

        let mut need_render = false;
        let mut finish_action: Option<bool> = None; // Some(true)=保存, Some(false)=取消

        match evt {
            ED_EVT_MOUSEMOVE => {
                EDITOR_MOVE_PENDING.store(0, Ordering::Release);
                let (lx, ly) = unpack_xy(EDITOR_LATEST_PT.load(Ordering::Acquire));
                sess.cursor_local = (lx, ly);
                sess.shift_down = is_vk_down(VK_SHIFT.0);
                sess.alt_down = is_vk_down(VK_MENU.0);
                need_render = sess.on_mouse_move(lx, ly);
            }
            ED_EVT_LBUTTONDOWN => {
                let (lx, ly) = unpack_lparam_xy(payload);
                sess.cursor_local = (lx, ly);
                sess.shift_down = is_vk_down(VK_SHIFT.0);
                sess.alt_down = is_vk_down(VK_MENU.0);
                match sess.on_lbutton_down(lx, ly) {
                    ClickOutcome::None => {}
                    ClickOutcome::Redraw => need_render = true,
                    ClickOutcome::Save => finish_action = Some(true),
                    ClickOutcome::Cancel => finish_action = Some(false),
                }
            }
            ED_EVT_LBUTTONUP => {
                let (lx, ly) = unpack_lparam_xy(payload);
                sess.cursor_local = (lx, ly);
                need_render = sess.on_lbutton_up(lx, ly);
            }
            ED_EVT_LBUTTONDBLCLK => {
                let (lx, ly) = unpack_lparam_xy(payload);
                sess.cursor_local = (lx, ly);
                need_render = sess.on_lbutton_dblclk(lx, ly);
            }
            ED_EVT_RBUTTONDOWN => {
                if sess.drag.is_some() {
                    sess.drag = None;
                    sess.active_guides.clear();
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    need_render = true;
                }
            }
            ED_EVT_KEYDOWN => {
                let vk = payload as u16;
                let prev_shift = sess.shift_down;
                let prev_alt = sess.alt_down;
                sess.shift_down = is_vk_down(VK_SHIFT.0);
                sess.alt_down = is_vk_down(VK_MENU.0);
                // 若此时已有最新鼠标坐标，立刻同步避免使用旧坐标重绘造成画面倒退/抖动
                if EDITOR_MOVE_PENDING.load(Ordering::Acquire) != 0 {
                    sess.cursor_local = unpack_xy(EDITOR_LATEST_PT.load(Ordering::Acquire));
                }
                if vk == VK_SHIFT.0 || vk == VK_MENU.0 || vk == VK_CONTROL.0 {
                    // 纯修饰键仅在状态真正翻转时重绘（彻底阻断长按 Shift 30Hz 重复重绘洪水）
                    if prev_shift != sess.shift_down || prev_alt != sess.alt_down {
                        need_render = true;
                    }
                } else {
                    match sess.on_key_down(vk) {
                        ClickOutcome::None => {}
                        ClickOutcome::Redraw => need_render = true,
                        ClickOutcome::Save => finish_action = Some(true),
                        ClickOutcome::Cancel => finish_action = Some(false),
                    }
                }
            }
            ED_EVT_KEYUP => {
                let prev_shift = sess.shift_down;
                let prev_alt = sess.alt_down;
                sess.shift_down = is_vk_down(VK_SHIFT.0);
                sess.alt_down = is_vk_down(VK_MENU.0);
                if prev_shift != sess.shift_down || prev_alt != sess.alt_down {
                    need_render = true;
                }
            }
            ED_EVT_CAPTURE_LOST => {
                if sess.drag.is_some() {
                    sess.drag = None;
                    sess.active_guides.clear();
                    need_render = true;
                }
            }
            ED_EVT_CLOSE => {
                finish_action = Some(false);
            }
            ED_EVT_MOUSEWHEEL => {
                let wheel_delta = payload as i16;
                let (lx, ly) = sess.cursor_local;
                let in_dock = sess.dock_rect.contains_point(lx, ly);
                if can_editor_wheel_switch_layout(sess.drag.is_some(), sess.dirty, in_dock)
                    && let Some(step) =
                        crate::features::snap_zones::snap_wheel_step_from_delta(wheel_delta)
                        && let Some((next_idx, total, next_lay)) = cycle_non_empty_layout(
                            &cfg.snap_zones.layouts,
                            &sess.source_layout_id,
                            step,
                        ) {
                            let chosen = next_lay.clone();
                            let gap = chosen.effective_gap(cfg.snap_zones.zone_gap);
                            let next_state = snapshot_from_layout(&chosen, gap);
                            let next_display = sess.lang.layout_display_name(&chosen);
                            sess.source_layout_id = chosen.id.clone();
                            sess.source_layout_name = chosen.name.clone();
                            sess.source_display_name = next_display.clone();
                            sess.source_built_in = chosen.built_in;
                            sess.source_show_spacing = chosen.show_spacing;
                            sess.source_highlight_distance = chosen.highlight_distance;
                            sess.source_hotkey_digit = chosen.hotkey_digit;
                            sess.selected_zone = if next_state.mode == ZoneLayoutType::Canvas
                                && !next_state.canvas_zones.is_empty()
                            {
                                Some(0)
                            } else {
                                None
                            };
                            sess.state = next_state;
                            sess.undo_stack.clear();
                            sess.hovered_zone = None;
                            sess.hovered_divider = None;
                            sess.active_guides.clear();
                            sess.rebuild_dock_geometry(false);
                            sess.status_toast = Some((
                                format!("{} ({}/{})", next_display, next_idx + 1, total),
                                Instant::now(),
                            ));
                            need_render = true;
                        }
            }
            _ => {}
        }

        if let Some(save) = finish_action {
            return self.finish_and_close(save, cfg, config_dir, trace_id);
        }

        if need_render {
            let _ = gfx;
            if let Some(sess) = self.session.as_mut() {
                sess.render();
            }
        }
        EditorCloseOutcome::StillOpen
    }

    pub fn close_discard(&mut self, trace_id: &str) {
        if let Some(sess) = self.session.take() {
            let mut cancel_ev = JsonValue::object();
            cancel_ev.insert("saved", JsonValue::Bool(false));
            cancel_ev.insert("restoreSettings", JsonValue::Bool(false));
            let ipc_sent = crate::pal::emit_host_event("editorResult", &cancel_ev.to_string_compact());
            destroy_editor_session(sess, false, false, ipc_sent, trace_id);
        }
    }

    fn finish_and_close(
        &mut self,
        save: bool,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) -> EditorCloseOutcome {
        let Some(sess) = self.session.take() else {
            return EditorCloseOutcome::StillOpen;
        };
        let return_to_hub = sess.return_to_hub;
        let mut ipc_sent = false;
        let mut actually_saved = false;
        if save {
            let (out_id, out_name, out_builtin) = if sess.source_built_in && sess.dirty {
                let ts = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                let suffix = sess.lang.text(UiKey::EdCustomSuffix);
                (
                    format!("custom-{ts}"),
                    format!("{} ({suffix})", sess.source_display_name),
                    false,
                )
            } else {
                (
                    sess.source_layout_id.clone(),
                    sess.source_layout_name.clone(),
                    sess.source_built_in,
                )
            };

            let mut final_layout = sess.state.to_zone_layout(out_id, out_name, out_builtin);
            final_layout.show_spacing = sess.source_show_spacing || sess.state.zone_gap > 0;
            final_layout.highlight_distance = sess.source_highlight_distance;
            final_layout.hotkey_digit = sess.source_hotkey_digit;
            // 保留用户对「参与滚轮切换」复选框的设置（含从内置模板另存为自定义时继承源布局）
            final_layout.wheel_switch_enabled = cfg
                .find_layout(&final_layout.id)
                .or_else(|| cfg.find_layout(&sess.source_layout_id))
                .map(|l| l.wheel_switch_enabled)
                .unwrap_or(true);

            // 即刻同步进运行期内存配置，回 Hub 时 0 延迟立即可见并预览！
            if let Some(existing) = cfg
                .snap_zones
                .layouts
                .iter_mut()
                .find(|l| l.id == final_layout.id)
            {
                *existing = final_layout.clone();
            } else {
                cfg.snap_zones.layouts.push(final_layout.clone());
            }
            let bind_desktop = if sess.per_virtual_desktop {
                sess.desktop_id.as_deref().unwrap_or("")
            } else {
                ""
            };
            cfg.snap_zones
                .bind_monitor_layout(&sess.monitor.id, bind_desktop, &final_layout.id);
            cfg.snap_zones.active_layout_id = final_layout.id.clone();

            let mut root = JsonValue::object();
            root.insert("saved", JsonValue::Bool(true));
            root.insert("monitorId", JsonValue::String(sess.monitor.id.clone()));
            root.insert(
                "desktopId",
                JsonValue::String(sess.desktop_id.clone().unwrap_or_default()),
            );
            root.insert(
                "perVirtualDesktop",
                JsonValue::Bool(sess.per_virtual_desktop),
            );
            root.insert("zoneGap", JsonValue::from_i32(sess.state.zone_gap));
            root.insert("layout", final_layout.to_json());

            let result_path = config_dir.join(FILE_LAYOUT_EDITOR_RESULT);
            match write_text_file_atomic(&result_path, &root.to_string_pretty()) {
                Ok(()) => {
                    actually_saved = true;
                    let mut ipc_ev = JsonValue::object();
                    ipc_ev.insert("saved", JsonValue::Bool(true));
                    ipc_ev.insert("restoreSettings", JsonValue::Bool(!return_to_hub && sess.restore_settings_hwnd.is_some()));
                    ipc_ev.insert("resultPath", JsonValue::String(result_path.to_string_lossy().into_owned()));
                    ipc_ev.insert("result", root);
                    ipc_sent = crate::pal::emit_host_event("editorResult", &ipc_ev.to_string_compact());
                    wk_info!(
                        trace_id,
                        "layoutEditor",
                        "saved layout id='{}' mode={:?} monitor='{}' desktop={:?} gap={}px -> {}",
                        final_layout.id,
                        final_layout.layout_type,
                        sess.monitor.id,
                        sess.desktop_id,
                        sess.state.zone_gap,
                        result_path.display()
                    );
                }
                Err(e) => {
                    wk_warn!(
                        trace_id,
                        "layoutEditor",
                        "failed to write editor result: {}",
                        e
                    );
                }
            }
        } else {
            let mut cancel_ev = JsonValue::object();
            cancel_ev.insert("saved", JsonValue::Bool(false));
            cancel_ev.insert(
                "restoreSettings",
                JsonValue::Bool(!return_to_hub && sess.restore_settings_hwnd.is_some()),
            );
            ipc_sent = crate::pal::emit_host_event("editorResult", &cancel_ev.to_string_compact());
            wk_debug!(trace_id, "layoutEditor", "closed editor without saving");
        }
        destroy_editor_session(sess, actually_saved, !return_to_hub, ipc_sent, trace_id);
        EditorCloseOutcome::Closed {
            saved: actually_saved,
            return_to_hub,
        }
    }
}

impl Drop for LayoutEditorManager {
    fn drop(&mut self) {
        self.close_discard("drop");
    }
}

fn destroy_editor_session(
    sess: EditorSession,
    saved: bool,
    allow_restore_settings: bool,
    ipc_sent: bool,
    trace_id: &str,
) {
    let hwnd = sess.hwnd;
    let restore_flag = if allow_restore_settings && sess.restore_settings_hwnd.is_some() {
        1isize
    } else {
        0isize
    };
    // 先释放 D2D Surface（Drop），再销毁窗口
    drop(sess);
    unsafe {
        let _ = ReleaseCapture();
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = DestroyWindow(hwnd);
        }
    }
    EDITOR_CURSOR_KIND.store(CURSOR_ARROW, Ordering::Release);

    if ipc_sent {
        return;
    }

    // 独立兼容回退：仅未走命名空间隔离管道时通知旧宿主消息窗
    let cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
    if let Ok(host_hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) }
        && !host_hwnd.0.is_null() {
            let msg_id = host_result_message_id();
            if msg_id != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(host_hwnd),
                        msg_id,
                        WPARAM(if saved { 1 } else { 0 }),
                        LPARAM(restore_flag),
                    );
                }
                wk_debug!(
                    trace_id,
                    "layoutEditor",
                    "notified host message window saved={} restoreSettings={}",
                    saved,
                    restore_flag
                );
            }
        }
}


fn ensure_layout_editor_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let cls = to_wide(LAYOUT_EDITOR_WINDOW_CLASS);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS,
            lpfnWndProc: Some(layout_editor_wnd_proc),
            hInstance: hinst,
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            lpszClassName: PCWSTR(cls.as_ptr()),
            ..Default::default()
        };
        let _ = RegisterClassExW(&wc);
    });
}

fn create_layout_editor_window(work_rect: RectI) -> Option<HWND> {
    ensure_layout_editor_class();
    unsafe {
        let hinst = HINSTANCE(GetModuleHandleW(None).unwrap_or_default().0);
        let cls = to_wide(LAYOUT_EDITOR_WINDOW_CLASS);
        let ex_style = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        CreateWindowExW(
            ex_style,
            PCWSTR(cls.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            work_rect.left,
            work_rect.top,
            work_rect.width().max(1),
            work_rect.height().max(1),
            None,
            None,
            Some(hinst),
            None,
        )
        .ok()
    }
}

unsafe extern "system" fn layout_editor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT { unsafe {
    if msg == WM_HELP {
        return LRESULT(0);
    }
    if msg == WM_SYSCOMMAND {
        let cmd = (wparam.0 as u32) & 0xFFF0;
        if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
            return LRESULT(0);
        }
    }
    if msg == WM_SETCURSOR {
        let hit_test = (lparam.0 as u32) & 0xFFFF;
        if hit_test == HTCLIENT {
            let kind = EDITOR_CURSOR_KIND.load(Ordering::Acquire);
            let _ = SetCursor(Some(cursor_handle_for_kind(kind)));
            return LRESULT(1);
        }
    }

    let ctrl_raw = EDITOR_CONTROL_HWND.load(Ordering::Acquire);
    if ctrl_raw != 0 {
        let ctrl_hwnd = HWND(ctrl_raw as *mut c_void);
        match msg {
            WM_MOUSEMOVE => {
                let (x, y) = unpack_lparam_xy(lparam.0);
                EDITOR_LATEST_PT.store(pack_xy(x, y), Ordering::Release);
                if EDITOR_MOVE_PENDING.swap(1, Ordering::AcqRel) == 0 {
                    let _ = PostMessageW(
                        Some(ctrl_hwnd),
                        WM_WK_INTERNAL_EDITOR_EVENT,
                        WPARAM(ED_EVT_MOUSEMOVE),
                        LPARAM(0),
                    );
                }
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_LBUTTONDOWN),
                    lparam,
                );
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_LBUTTONUP),
                    lparam,
                );
                return LRESULT(0);
            }
            WM_LBUTTONDBLCLK => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_LBUTTONDBLCLK),
                    lparam,
                );
                return LRESULT(0);
            }
            WM_RBUTTONDOWN => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_RBUTTONDOWN),
                    lparam,
                );
                return LRESULT(0);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                // 在窗口过程源头直接丢弃 Shift/Alt/Ctrl 长按 30Hz 自动重复消息，
                // 杜绝主线程消息队列被无效重复键刷爆导致按住 Shift 拖动水平切割线卡顿！
                if should_ignore_modifier_auto_repeat(wparam.0 as u16, lparam.0) {
                    return LRESULT(0);
                }
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_KEYDOWN),
                    LPARAM(wparam.0 as isize),
                );
                return LRESULT(0);
            }
            WM_KEYUP | WM_SYSKEYUP => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_KEYUP),
                    LPARAM(wparam.0 as isize),
                );
                return LRESULT(0);
            }
            WM_CAPTURECHANGED => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_CAPTURE_LOST),
                    LPARAM(0),
                );
                return LRESULT(0);
            }
            WM_CLOSE => {
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_CLOSE),
                    LPARAM(0),
                );
                return LRESULT(0);
            }
            WM_MOUSEWHEEL => {
                let delta = ((wparam.0 >> 16) & 0xFFFF) as i16 as isize;
                let _ = PostMessageW(
                    Some(ctrl_hwnd),
                    WM_WK_INTERNAL_EDITOR_EVENT,
                    WPARAM(ED_EVT_MOUSEWHEEL),
                    LPARAM(delta),
                );
                return LRESULT(0);
            }
            _ => {}
        }
    }

    DefWindowProcW(hwnd, msg, wparam, lparam)
}}
