// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/win_host.rs — 全屏编辑器 Win32 窗口、输入调度与会话管理器
// ─────────────────────────────────────────────────────────────────────────────

use super::state::{
    build_snap_targets, can_editor_wheel_switch_layout, canvas_render_order,
    capture_zones_from_real_windows, clamp_canvas_zone, compute_grid_slicer_preview,
    grid_snapshot_to_canvas_zones, resolve_active_canvas_zone, should_ignore_modifier_auto_repeat,
    snap_coord_to_targets, snapshot_from_layout, ActiveSnapGuide, CanvasHandle,
    EditorCloseOutcome, EditorSnapshot, GridDividerHit, GridSlicerPreview, OpenEditorRequest, GRID_SLICER_SNAP_THRESHOLD_DIP, MAX_UNDO_STEPS, SNAP_THRESHOLD_DIP,
};
use super::win_render::{measure_dwrite_text_width, EditorGraphics, EditorSurface};
use crate::core::config::{
    cycle_non_empty_layout, parse_hex_color, WindowKitConfig, ZoneLayout, ZoneLayoutType,
};
use crate::core::constants::{
    FILE_LAYOUT_EDITOR_RESULT, HOST_EDITOR_RESULT_MSG_NAME, HOST_MESSAGE_WINDOW_CLASS,
    LAYOUT_EDITOR_WINDOW_CLASS, WM_WK_INTERNAL_EDITOR_EVENT,
};
use crate::core::geometry::{
    clamp_finite_f32, clamp_finite_f64, clamp_i32_safe, NormalizedZone, RectI, ResolvedZone,
};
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
    GetAsyncKeyState, ReleaseCapture, SetCapture, SetFocus, VK_BACK, VK_CONTROL, VK_DELETE,
    VK_DOWN, VK_ESCAPE, VK_LEFT, VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, FindWindowW, GetCursorPos, IsWindow,
    LoadCursorW, PostMessageW, RegisterClassExW, RegisterWindowMessageW, SetCursor,
    SetForegroundWindow, SetWindowPos, ShowWindow, CS_DBLCLKS, CS_HREDRAW,
    CS_VREDRAW, HCURSOR, HTCLIENT, HWND_TOPMOST, IDC_ARROW, IDC_HAND, IDC_SIZEALL, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, SW_HIDE, SW_SHOW, WM_CAPTURECHANGED,
    WM_CLOSE, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_SETCURSOR, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSEXW,
    WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

// ─────────────────────────────────────────────────────────────────────────────
// 1. 窗口过程与主线程之间的无锁事件转发契约
// ─────────────────────────────────────────────────────────────────────────────

static EDITOR_CONTROL_HWND: AtomicIsize = AtomicIsize::new(0);
static EDITOR_CURSOR_KIND: AtomicU32 = AtomicU32::new(0);
static EDITOR_LATEST_PT: AtomicI64 = AtomicI64::new(0);
static EDITOR_MOVE_PENDING: AtomicU32 = AtomicU32::new(0);
static HOST_EDITOR_RESULT_MSG: AtomicU32 = AtomicU32::new(0);

const CURSOR_ARROW: u32 = 0;
const CURSOR_HAND: u32 = 1;
const CURSOR_SIZEALL: u32 = 2;
const CURSOR_SIZEWE: u32 = 3;
const CURSOR_SIZENS: u32 = 4;
const CURSOR_SIZENWSE: u32 = 5;
const CURSOR_SIZENESW: u32 = 6;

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

const MIN_CANVAS_W: f64 = 0.06;
const MIN_CANVAS_H: f64 = 0.06;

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

fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

fn cursor_handle_for_kind(kind: u32) -> HCURSOR {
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
            destroy_editor_session(sess, false, false, trace_id);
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
            wk_debug!(trace_id, "layoutEditor", "closed editor without saving");
        }
        destroy_editor_session(sess, actually_saved, !return_to_hub, trace_id);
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

    // 异步零阻塞通知 C++ 宿主读取保存结果并恢复设置窗口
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

enum ClickOutcome {
    None,
    Redraw,
    Save,
    Cancel,
}

impl EditorSession {
    pub(super) fn scale(&self) -> f32 {
        crate::core::ui_scale::effective_ui_scale_for_monitor(&self.ui_scale_pref, &self.monitor)
    }

    pub(super) fn work_w(&self) -> i32 {
        self.monitor.work_rect.width().max(1)
    }

    pub(super) fn work_h(&self) -> i32 {
        self.monitor.work_rect.height().max(1)
    }

    fn push_undo(&mut self) {
        self.undo_stack.push(self.state.clone());
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.dirty = true;
    }

    fn show_toast(&mut self, msg: String) {
        self.status_toast = Some((msg, Instant::now()));
    }

    pub(super) fn resolved_zones(&self) -> Vec<ResolvedZone> {
        self.state.resolve(self.monitor.work_rect)
    }

    pub(super) fn local_rect(&self, screen_rect: RectI) -> RectI {
        let work = self.monitor.work_rect;
        RectI::new(
            screen_rect.left - work.left,
            screen_rect.top - work.top,
            screen_rect.right - work.left,
            screen_rect.bottom - work.top,
        )
    }

    /// 重建顶部可拖动玻璃悬浮控制舱按钮精确矩形（基于 DirectWrite 真实测宽自适应 16 种语言长度，永不裁切重叠）
    fn rebuild_dock_geometry(&mut self, center_horizontally: bool) {
        let s = self.scale();
        let pad_x = (10.0 * s).round() as i32;
        let gap = (6.0 * s).round() as i32;
        let btn_h = (32.0 * s).round() as i32;
        let dock_h = (48.0 * s).round() as i32;
        let btn_top_off = (dock_h - btn_h) / 2;

        let lang = self.lang;
        let is_grid = self.state.mode == ZoneLayoutType::Grid;
        let measure_btn_w = |label: &str, bold: bool, min_dip: f32| -> i32 {
            let fmt_opt = if bold {
                self.surface.cache.dock_bold_fmt.as_ref()
            } else {
                self.surface.cache.dock_fmt.as_ref()
            };
            let measured = fmt_opt
                .and_then(|fmt| measure_dwrite_text_width(&self.surface.dwrite_factory, label, fmt))
                .unwrap_or_else(|| label.chars().count() as f32 * 8.2 * s);
            (measured + 22.0 * s).max(min_dip * s).ceil() as i32
        };

        let mut specs: Vec<(DockButtonId, String, i32, bool, bool, bool, bool)> = Vec::new();
        // (id, label, width_px, active, primary, accent_outline, disabled)
        specs.push((
            DockButtonId::DragGrip,
            String::new(),
            (22.0 * s).round() as i32,
            false,
            false,
            false,
            false,
        ));
        let lbl_grid = lang.text(UiKey::EdBtnGrid).to_string();
        specs.push((
            DockButtonId::ModeGrid,
            lbl_grid.clone(),
            measure_btn_w(&lbl_grid, is_grid, 56.0),
            is_grid,
            false,
            false,
            false,
        ));
        let lbl_canvas = lang.text(UiKey::EdBtnCanvas).to_string();
        specs.push((
            DockButtonId::ModeCanvas,
            lbl_canvas.clone(),
            measure_btn_w(&lbl_canvas, !is_grid, 68.0),
            !is_grid,
            false,
            false,
            false,
        ));
        let lbl_add_preset = if is_grid {
            lang.text(UiKey::EdBtnPreset)
        } else {
            lang.text(UiKey::EdBtnAddZone)
        }
        .to_string();
        specs.push((
            DockButtonId::AddOrPreset,
            lbl_add_preset.clone(),
            measure_btn_w(&lbl_add_preset, false, 68.0),
            false,
            false,
            false,
            false,
        ));
        let lbl_capture = lang.text(UiKey::EdBtnCaptureWins).to_string();
        specs.push((
            DockButtonId::CaptureWindows,
            lbl_capture.clone(),
            measure_btn_w(&lbl_capture, true, 102.0),
            false,
            false,
            true,
            false,
        ));
        specs.push((
            DockButtonId::GapMinus,
            "-".to_string(),
            (28.0 * s).round() as i32,
            false,
            false,
            false,
            self.state.zone_gap <= 0,
        ));
        specs.push((
            DockButtonId::GapPlus,
            "+".to_string(),
            (28.0 * s).round() as i32,
            false,
            false,
            false,
            self.state.zone_gap >= 48,
        ));
        let lbl_undo = lang.ed_btn_undo(self.undo_stack.len());
        specs.push((
            DockButtonId::Undo,
            lbl_undo.clone(),
            measure_btn_w(&lbl_undo, false, 74.0),
            false,
            false,
            false,
            self.undo_stack.is_empty(),
        ));
        let lbl_cancel = lang.text(UiKey::HubCancel).to_string();
        specs.push((
            DockButtonId::Cancel,
            lbl_cancel.clone(),
            measure_btn_w(&lbl_cancel, false, 58.0),
            false,
            false,
            false,
            false,
        ));
        let lbl_save = lang.text(UiKey::EdBtnSave).to_string();
        specs.push((
            DockButtonId::Save,
            lbl_save.clone(),
            measure_btn_w(&lbl_save, true, 72.0),
            false,
            true,
            false,
            false,
        ));

        let gap_label_w = (46.0 * s).round() as i32;
        let sep_w = (10.0 * s).round() as i32;
        let compute_total = |items: &[(DockButtonId, String, i32, bool, bool, bool, bool)]| -> i32 {
            let mut sum = pad_x * 2;
            for (i, sp) in items.iter().enumerate() {
                sum += sp.2;
                if sp.0 == DockButtonId::GapMinus {
                    sum += gap_label_w;
                }
                if matches!(
                    sp.0,
                    DockButtonId::DragGrip | DockButtonId::ModeCanvas | DockButtonId::Undo
                ) {
                    sum += sep_w;
                }
                if i + 1 < items.len() {
                    sum += gap;
                }
            }
            sum
        };

        let w = self.work_w();
        let h = self.work_h();
        let max_dock_w = (w - 24).max(320);
        let mut total_w = compute_total(&specs);
        // 极端窄屏 + 超长语种（如德语/俄语在 1024px 屏）兜底：按比例压缩文本按钮宽度保证整条 Dock 永不溢屏
        if total_w > max_dock_w {
            let fixed_w: i32 = specs
                .iter()
                .filter(|sp| matches!(sp.0, DockButtonId::DragGrip | DockButtonId::GapMinus | DockButtonId::GapPlus))
                .map(|sp| sp.2)
                .sum::<i32>()
                + (total_w - specs.iter().map(|sp| sp.2).sum::<i32>());
            let flex_w = (total_w - fixed_w).max(1);
            let avail_flex = (max_dock_w - fixed_w).max(120);
            let ratio = clamp_finite_f32(avail_flex as f32 / flex_w as f32, 0.55, 1.0);
            for sp in &mut specs {
                if !matches!(
                    sp.0,
                    DockButtonId::DragGrip | DockButtonId::GapMinus | DockButtonId::GapPlus
                ) {
                    sp.2 = ((sp.2 as f32) * ratio).floor().max(40.0 * s) as i32;
                }
            }
            total_w = compute_total(&specs);
        }
        if center_horizontally {
            self.dock_x = ((w - total_w) / 2).max(12);
        }
        self.dock_x = clamp_i32_safe(self.dock_x, 12, (w - total_w - 12).max(12));
        self.dock_y = clamp_i32_safe(self.dock_y, 12, (h - dock_h - 48).max(12));
        self.dock_rect = RectI::from_xywh(self.dock_x, self.dock_y, total_w, dock_h);

        let mut cursor_x = self.dock_x + pad_x;
        self.dock_buttons.clear();
        for (id, label, bw, active, primary, accent_outline, disabled) in specs {
            let rect = RectI::from_xywh(cursor_x, self.dock_y + btn_top_off, bw, btn_h);
            self.dock_buttons.push(DockButtonRect {
                id,
                rect,
                label,
                active,
                primary,
                accent_outline,
                disabled,
            });
            cursor_x += bw + gap;
            if id == DockButtonId::GapMinus {
                cursor_x += gap_label_w;
            }
            if matches!(
                id,
                DockButtonId::DragGrip | DockButtonId::ModeCanvas | DockButtonId::Undo
            ) {
                cursor_x += sep_w;
            }
        }
    }

    fn hit_test_dock_button(&self, lx: i32, ly: i32) -> Option<DockButtonId> {
        if !self.dock_rect.contains_point(lx, ly) {
            return None;
        }
        for btn in &self.dock_buttons {
            if btn.rect.contains_point(lx, ly) {
                return Some(btn.id);
            }
        }
        // 点击控制舱空白处也可拖动控制舱
        Some(DockButtonId::DragGrip)
    }

    /// 枚举当前 Grid 布局中所有真实可见的内部分割线（跨合并区的消除边不会返回）
    pub(super) fn compute_grid_dividers(&self) -> Vec<GridDividerHit> {
        if self.state.mode != ZoneLayoutType::Grid {
            return Vec::new();
        }
        let work = self.monitor.work_rect;
        let w = work.width().max(1) as f64;
        let h = work.height().max(1) as f64;
        let mut col_px = vec![0i32; self.state.columns + 1];
        let mut acc = 0.0f64;
        for c in 0..self.state.columns {
            acc += self.state.col_weights[c];
            col_px[c + 1] = ((acc / 100.0) * w).round() as i32;
        }
        let mut row_px = vec![0i32; self.state.rows + 1];
        let mut acc_r = 0.0f64;
        for r in 0..self.state.rows {
            acc_r += self.state.row_weights[r];
            row_px[r + 1] = ((acc_r / 100.0) * h).round() as i32;
        }

        let mut out = Vec::new();
        // 纵向分割线（列之间）
        for c in 0..self.state.columns.saturating_sub(1) {
            let mut r = 0usize;
            while r < self.state.rows {
                if self.state.cell_map[r][c] != self.state.cell_map[r][c + 1] {
                    let start_r = r;
                    while r < self.state.rows
                        && self.state.cell_map[r][c] != self.state.cell_map[r][c + 1]
                    {
                        r += 1;
                    }
                    out.push(GridDividerHit {
                        is_vertical: true,
                        track_index: c,
                        local_px: col_px[c + 1],
                        span_start_px: row_px[start_r],
                        span_end_px: row_px[r],
                    });
                } else {
                    r += 1;
                }
            }
        }
        // 横向分割线（行之间）
        for r in 0..self.state.rows.saturating_sub(1) {
            let mut c = 0usize;
            while c < self.state.columns {
                if self.state.cell_map[r][c] != self.state.cell_map[r + 1][c] {
                    let start_c = c;
                    while c < self.state.columns
                        && self.state.cell_map[r][c] != self.state.cell_map[r + 1][c]
                    {
                        c += 1;
                    }
                    out.push(GridDividerHit {
                        is_vertical: false,
                        track_index: r,
                        local_px: row_px[r + 1],
                        span_start_px: col_px[start_c],
                        span_end_px: col_px[c],
                    });
                } else {
                    c += 1;
                }
            }
        }
        out
    }

    fn hit_test_grid_divider(&self, lx: i32, ly: i32) -> Option<GridDividerHit> {
        let hit_r = ((10.0 * self.scale()).round() as i32).max(self.state.zone_gap / 2 + 6);
        for d in self.compute_grid_dividers() {
            if d.is_vertical {
                if (lx - d.local_px).abs() <= hit_r && ly >= d.span_start_px && ly <= d.span_end_px {
                    return Some(d);
                }
            } else if (ly - d.local_px).abs() <= hit_r && lx >= d.span_start_px && lx <= d.span_end_px {
                return Some(d);
            }
        }
        None
    }

    pub(super) fn active_canvas_zone(&self) -> Option<usize> {
        let drag_zone = match self.drag {
            Some(ActiveDrag::CanvasTransform { zone_idx, .. }) => Some(zone_idx),
            _ => None,
        };
        resolve_active_canvas_zone(
            self.state.mode,
            drag_zone,
            self.hovered_zone,
            self.selected_zone,
            self.state.canvas_zones.len(),
        )
    }

    fn hit_test_canvas_edge_or_corner(
        lr: RectI,
        lx: i32,
        ly: i32,
        edge_r: i32,
        corner_r: i32,
    ) -> Option<CanvasHandle> {
        if lx < lr.left - edge_r
            || lx > lr.right + edge_r
            || ly < lr.top - edge_r
            || ly > lr.bottom + edge_r
        {
            return None;
        }
        let near_l = (lx - lr.left).abs() <= corner_r;
        let near_r = (lx - lr.right).abs() <= corner_r;
        let near_t = (ly - lr.top).abs() <= corner_r;
        let near_b = (ly - lr.bottom).abs() <= corner_r;

        if near_l && near_t {
            return Some(CanvasHandle::NW);
        }
        if near_r && near_t {
            return Some(CanvasHandle::NE);
        }
        if near_l && near_b {
            return Some(CanvasHandle::SW);
        }
        if near_r && near_b {
            return Some(CanvasHandle::SE);
        }
        if (lx - lr.left).abs() <= edge_r && ly >= lr.top && ly <= lr.bottom {
            return Some(CanvasHandle::W);
        }
        if (lx - lr.right).abs() <= edge_r && ly >= lr.top && ly <= lr.bottom {
            return Some(CanvasHandle::E);
        }
        if (ly - lr.top).abs() <= edge_r && lx >= lr.left && lx <= lr.right {
            return Some(CanvasHandle::N);
        }
        if (ly - lr.bottom).abs() <= edge_r && lx >= lr.left && lx <= lr.right {
            return Some(CanvasHandle::S);
        }
        None
    }

    fn hit_test_canvas_handle(&self, lx: i32, ly: i32) -> Option<(usize, CanvasHandle)> {
        if self.state.mode != ZoneLayoutType::Canvas {
            return None;
        }
        let zones = self.resolved_zones();
        if zones.is_empty() {
            return None;
        }
        let edge_r = (11.0 * self.scale()).round() as i32;
        let corner_r = (16.0 * self.scale()).round() as i32;

        // 阶段 1：优先命中当前唯一激活区域的 8 向边角缩放手柄（避免重叠邻区抢走正在抓的手柄）
        if let Some(active) = self.active_canvas_zone()
            && let Some(z) = zones.get(active) {
                let lr = self.local_rect(z.rect);
                if let Some(handle) =
                    Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
                {
                    return Some((active, handle));
                }
            }

        // 阶段 2：按“面积从小到大优先（嵌套内区可达），同面积后建置顶”排序命中内部或边缘
        let mut candidates: Vec<(usize, RectI, i64)> = zones
            .iter()
            .enumerate()
            .map(|(i, z)| {
                let lr = self.local_rect(z.rect);
                (i, lr, lr.area())
            })
            .collect();
        candidates.sort_by(|a, b| a.2.cmp(&b.2).then_with(|| b.0.cmp(&a.0)));

        // 先匹配鼠标指针明确落在内部的区域（确保光标所在区域 100% 成为唯一激活区）
        for &(idx, lr, _) in &candidates {
            if lr.contains_point(lx, ly) {
                if let Some(handle) =
                    Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
                {
                    return Some((idx, handle));
                }
                return Some((idx, CanvasHandle::Move));
            }
        }

        // 再兜底匹配落在区域外缘 edge_r 容差带上的缩放手柄
        for &(idx, lr, _) in &candidates {
            if let Some(handle) = Self::hit_test_canvas_edge_or_corner(lr, lx, ly, edge_r, corner_r)
            {
                return Some((idx, handle));
            }
        }
        None
    }

    fn hit_test_zone_at(&self, lx: i32, ly: i32) -> Option<usize> {
        let zones = self.resolved_zones();
        let mut matches: Vec<&ResolvedZone> = zones
            .iter()
            .filter(|z| self.local_rect(z.rect).contains_point(lx, ly))
            .collect();
        matches.sort_by_key(|z| z.rect.area());
        matches.first().map(|z| z.index)
    }

    pub(super) fn compute_slicer_for_zone(
        &self,
        zone_local: RectI,
        cursor_local: (i32, i32),
        horizontal: bool,
    ) -> GridSlicerPreview {
        let base_thr = (GRID_SLICER_SNAP_THRESHOLD_DIP * self.scale()).round() as i32;
        // 横切/矮分区短轴动态收紧磁吸上限，避免相邻等分点与窗口边缘死区连片发粘
        let axis_len = if horizontal {
            zone_local.height().max(1)
        } else {
            zone_local.width().max(1)
        };
        let thr = base_thr.min(((axis_len as f32) * 0.018).round().max(3.0) as i32);
        compute_grid_slicer_preview(
            zone_local,
            self.monitor.work_rect,
            cursor_local,
            horizontal,
            self.alt_down,
            &self.real_windows,
            thr,
            self.lang,
        )
    }

    fn set_cursor_kind(&self, kind: u32) {
        let prev = EDITOR_CURSOR_KIND.swap(kind, Ordering::AcqRel);
        if prev != kind {
            unsafe {
                let _ = SetCursor(Some(cursor_handle_for_kind(kind)));
            }
        }
    }

    fn on_mouse_move(&mut self, lx: i32, ly: i32) -> bool {
        if let Some(drag) = self.drag.clone() {
            match drag {
                ActiveDrag::DockMove { offset_x, offset_y } => {
                    self.dock_x = lx - offset_x;
                    self.dock_y = ly - offset_y;
                    self.rebuild_dock_geometry(false);
                    self.set_cursor_kind(CURSOR_SIZEALL);
                    return true;
                }
                ActiveDrag::GridDivider {
                    is_vertical,
                    track_index,
                } => {
                    let threshold = (SNAP_THRESHOLD_DIP * self.scale()).round() as i32;
                    let raw = if is_vertical { lx } else { ly };
                    let (snapped_px, guide) = if self.alt_down {
                        (raw, None)
                    } else {
                        let (xs, ys) = build_snap_targets(
                            self.monitor.work_rect,
                            &[],
                            &self.real_windows,
                            self.state.zone_gap,
                            self.lang,
                        );
                        snap_coord_to_targets(
                            raw,
                            if is_vertical { &xs } else { &ys },
                            threshold,
                            is_vertical,
                        )
                    };
                    self.active_guides = guide.into_iter().collect();
                    let denom = if is_vertical {
                        self.work_w() as f64
                    } else {
                        self.work_h() as f64
                    };
                    let frac = clamp_finite_f64(snapped_px as f64 / denom.max(1.0), 0.02, 0.98);
                    let _ = self
                        .state
                        .move_grid_divider(is_vertical, track_index, frac);
                    self.dirty = true;
                    self.set_cursor_kind(if is_vertical {
                        CURSOR_SIZEWE
                    } else {
                        CURSOR_SIZENS
                    });
                    return true;
                }
                ActiveDrag::GridMarquee {
                    start_x,
                    start_y,
                    start_zone,
                    ..
                } => {
                    self.drag = Some(ActiveDrag::GridMarquee {
                        start_x,
                        start_y,
                        cur_x: lx,
                        cur_y: ly,
                        start_zone,
                    });
                    return true;
                }
                ActiveDrag::CanvasTransform {
                    zone_idx,
                    handle,
                    start_x,
                    start_y,
                    orig_zone,
                    pushed_undo,
                } => {
                    if zone_idx >= self.state.canvas_zones.len() {
                        return false;
                    }
                    if !pushed_undo && ((lx - start_x).abs() >= 2 || (ly - start_y).abs() >= 2) {
                        self.push_undo();
                        if let Some(ActiveDrag::CanvasTransform { pushed_undo: pu, .. }) =
                            self.drag.as_mut()
                        {
                            *pu = true;
                        }
                    }
                    self.apply_canvas_transform(zone_idx, handle, start_x, start_y, lx, ly, &orig_zone);
                    return true;
                }
            }
        }

        // 悬停态光标与高亮更新
        let prev_btn = self.hovered_dock_btn;
        let prev_div = self.hovered_divider;
        let prev_zone = self.hovered_zone;

        if let Some(btn) = self.hit_test_dock_button(lx, ly) {
            self.hovered_dock_btn = Some(btn);
            self.hovered_divider = None;
            self.hovered_zone = None;
            self.set_cursor_kind(if btn == DockButtonId::DragGrip {
                CURSOR_SIZEALL
            } else {
                CURSOR_HAND
            });
            return prev_btn != self.hovered_dock_btn || prev_div.is_some() || prev_zone.is_some();
        }
        self.hovered_dock_btn = None;

        if self.state.mode == ZoneLayoutType::Grid {
            if let Some(div) = self.hit_test_grid_divider(lx, ly) {
                self.hovered_divider = Some(div);
                self.hovered_zone = None;
                self.set_cursor_kind(if div.is_vertical {
                    CURSOR_SIZEWE
                } else {
                    CURSOR_SIZENS
                });
                return prev_div != self.hovered_divider || prev_zone.is_some() || prev_btn.is_some();
            }
            self.hovered_divider = None;
            self.hovered_zone = self.hit_test_zone_at(lx, ly);
            self.set_cursor_kind(if self.hovered_zone.is_some() {
                CURSOR_HAND
            } else {
                CURSOR_ARROW
            });
            // Grid 模式下悬停在分区内部时，实时跟着光标绘制切分引导虚线，所以需要重绘
            self.hovered_zone.is_some() || prev_zone.is_some() || prev_div.is_some() || prev_btn.is_some()
        } else {
            self.hovered_divider = None;
            if let Some((idx, handle)) = self.hit_test_canvas_handle(lx, ly) {
                self.hovered_zone = Some(idx);
                let cur = match handle {
                    CanvasHandle::Move => CURSOR_SIZEALL,
                    CanvasHandle::N | CanvasHandle::S => CURSOR_SIZENS,
                    CanvasHandle::E | CanvasHandle::W => CURSOR_SIZEWE,
                    CanvasHandle::NW | CanvasHandle::SE => CURSOR_SIZENWSE,
                    CanvasHandle::NE | CanvasHandle::SW => CURSOR_SIZENESW,
                };
                self.set_cursor_kind(cur);
            } else {
                self.hovered_zone = None;
                self.set_cursor_kind(CURSOR_ARROW);
            }
            prev_zone != self.hovered_zone || prev_btn.is_some()
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_canvas_transform(
        &mut self,
        zone_idx: usize,
        handle: CanvasHandle,
        start_x: i32,
        start_y: i32,
        lx: i32,
        ly: i32,
        orig: &NormalizedZone,
    ) {
        let w = self.work_w();
        let h = self.work_h();
        let dx = lx - start_x;
        let dy = ly - start_y;

        let orig_l = (orig.x * w as f64).round() as i32;
        let orig_t = (orig.y * h as f64).round() as i32;
        let orig_r = ((orig.x + orig.width) * w as f64).round() as i32;
        let orig_b = ((orig.y + orig.height) * h as f64).round() as i32;
        let min_w_px = ((MIN_CANVAS_W * w as f64).round() as i32).max(110);
        let min_h_px = ((MIN_CANVAS_H * h as f64).round() as i32).max(76);

        let all_resolved = self.resolved_zones();
        let others: Vec<ResolvedZone> = all_resolved
            .into_iter()
            .filter(|z| z.index != zone_idx)
            .collect();
        let (xs, ys) = if self.alt_down {
            (Vec::new(), Vec::new())
        } else {
            build_snap_targets(
                self.monitor.work_rect,
                &others,
                &self.real_windows,
                self.state.zone_gap,
                self.lang,
            )
        };
        let thr = (SNAP_THRESHOLD_DIP * self.scale()).round() as i32;

        let mut guides = Vec::new();
        let (mut nl, mut nt, mut nr, mut nb) = (orig_l, orig_t, orig_r, orig_b);

        match handle {
            CanvasHandle::Move => {
                let bw = orig_r - orig_l;
                let bh = orig_b - orig_t;
                let mut raw_l = clamp_i32_safe(orig_l + dx, 0, (w - bw).max(0));
                let mut raw_t = clamp_i32_safe(orig_t + dy, 0, (h - bh).max(0));
                if !self.alt_down {
                    // 优先尝试左边缘磁吸，否则右边缘磁吸
                    let (sl, gl) = snap_coord_to_targets(raw_l, &xs, thr, true);
                    if let Some(g) = gl {
                        raw_l = clamp_i32_safe(sl, 0, (w - bw).max(0));
                        guides.push(g);
                    } else {
                        let (sr, gr) = snap_coord_to_targets(raw_l + bw, &xs, thr, true);
                        if let Some(g) = gr {
                            raw_l = clamp_i32_safe(sr - bw, 0, (w - bw).max(0));
                            guides.push(g);
                        }
                    }
                    // 优先尝试上边缘磁吸，否则下边缘磁吸
                    let (st, gt) = snap_coord_to_targets(raw_t, &ys, thr, false);
                    if let Some(g) = gt {
                        raw_t = clamp_i32_safe(st, 0, (h - bh).max(0));
                        guides.push(g);
                    } else {
                        let (sb, gb) = snap_coord_to_targets(raw_t + bh, &ys, thr, false);
                        if let Some(g) = gb {
                            raw_t = clamp_i32_safe(sb - bh, 0, (h - bh).max(0));
                            guides.push(g);
                        }
                    }
                }
                nl = raw_l;
                nt = raw_t;
                nr = raw_l + bw;
                nb = raw_t + bh;
            }
            _ => {
                let adj_l = matches!(handle, CanvasHandle::W | CanvasHandle::NW | CanvasHandle::SW);
                let adj_r = matches!(handle, CanvasHandle::E | CanvasHandle::NE | CanvasHandle::SE);
                let adj_t = matches!(handle, CanvasHandle::N | CanvasHandle::NW | CanvasHandle::NE);
                let adj_b = matches!(handle, CanvasHandle::S | CanvasHandle::SW | CanvasHandle::SE);

                if adj_l {
                    let raw = clamp_i32_safe(orig_l + dx, 0, orig_r - min_w_px);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &xs, thr, true)
                    };
                    nl = clamp_i32_safe(sv, 0, orig_r - min_w_px);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_r {
                    let raw = clamp_i32_safe(orig_r + dx, orig_l + min_w_px, w);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &xs, thr, true)
                    };
                    nr = clamp_i32_safe(sv, orig_l + min_w_px, w);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_t {
                    let raw = clamp_i32_safe(orig_t + dy, 0, orig_b - min_h_px);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &ys, thr, false)
                    };
                    nt = clamp_i32_safe(sv, 0, orig_b - min_h_px);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
                if adj_b {
                    let raw = clamp_i32_safe(orig_b + dy, orig_t + min_h_px, h);
                    let (sv, g) = if self.alt_down {
                        (raw, None)
                    } else {
                        snap_coord_to_targets(raw, &ys, thr, false)
                    };
                    nb = clamp_i32_safe(sv, orig_t + min_h_px, h);
                    if let Some(gg) = g {
                        guides.push(gg);
                    }
                }
            }
        }

        self.active_guides = guides;
        let updated = clamp_canvas_zone(NormalizedZone {
            index: zone_idx,
            x: nl as f64 / w as f64,
            y: nt as f64 / h as f64,
            width: (nr - nl) as f64 / w as f64,
            height: (nb - nt) as f64 / h as f64,
        });
        self.state.canvas_zones[zone_idx] = updated;
        self.dirty = true;
    }

    fn on_lbutton_down(&mut self, lx: i32, ly: i32) -> ClickOutcome {
        // 1. 优先响应悬浮控制舱点击
        if let Some(btn) = self.hit_test_dock_button(lx, ly) {
            return self.handle_dock_click(btn, lx, ly);
        }

        // 2. Grid 模式：拖分割线或起手框选/单击切分
        if self.state.mode == ZoneLayoutType::Grid {
            if let Some(div) = self.hit_test_grid_divider(lx, ly) {
                self.push_undo();
                self.drag = Some(ActiveDrag::GridDivider {
                    is_vertical: div.is_vertical,
                    track_index: div.track_index,
                });
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                return ClickOutcome::Redraw;
            }
            let hit_z = self.hit_test_zone_at(lx, ly);
            self.selected_zone = None;
            self.drag = Some(ActiveDrag::GridMarquee {
                start_x: lx,
                start_y: ly,
                cur_x: lx,
                cur_y: ly,
                start_zone: hit_z,
            });
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
            return ClickOutcome::Redraw;
        }

        // 3. Canvas 模式：先检查右上角圆形 x 快捷删除按钮（与视觉 Z-Order 一致：当前激活置顶区最优先），再检测 8 向缩放边/角或区内部移动
        if self.state.canvas_zones.len() > 1 {
            let zones = self.resolved_zones();
            let s = self.scale();
            let btn_sz = (24.0 * s).round() as i32;
            let pad = (8.0 * s).round() as i32;
            let active_z = self.active_canvas_zone();
            let render_ord = canvas_render_order(zones.len(), active_z);
            for &zi in render_ord.iter().rev() {
                let z = &zones[zi];
                let lr = self.local_rect(z.rect);
                if lr.width() >= btn_sz * 2 + pad && lr.height() >= btn_sz * 2 + pad {
                    let close_rc = RectI::from_xywh(lr.right - pad - btn_sz, lr.top + pad, btn_sz, btn_sz);
                    if close_rc.contains_point(lx, ly) {
                        self.selected_zone = Some(z.index);
                        self.hovered_zone = None;
                        let _ = self.delete_selected_zone();
                        return ClickOutcome::Redraw;
                    }
                }
            }
        }
        if let Some((idx, handle)) = self.hit_test_canvas_handle(lx, ly) {
            self.selected_zone = Some(idx);
            self.hovered_zone = Some(idx);
            let orig_zone = self.state.canvas_zones[idx].clone();
            self.drag = Some(ActiveDrag::CanvasTransform {
                zone_idx: idx,
                handle,
                start_x: lx,
                start_y: ly,
                orig_zone,
                pushed_undo: false,
            });
            unsafe {
                let _ = SetCapture(self.hwnd);
            }
            return ClickOutcome::Redraw;
        }

        self.selected_zone = None;
        ClickOutcome::Redraw
    }

    fn on_lbutton_up(&mut self, lx: i32, ly: i32) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        unsafe {
            let _ = ReleaseCapture();
        }
        self.active_guides.clear();

        match drag {
            ActiveDrag::GridMarquee {
                start_x,
                start_y,
                start_zone,
                ..
            } => {
                let moved = (lx - start_x).abs().max((ly - start_y).abs());
                if moved >= 14 {
                    // 跨多区框选 -> 合并
                    let sel_rect = RectI::new(
                        start_x.min(lx),
                        start_y.min(ly),
                        start_x.max(lx),
                        start_y.max(ly),
                    );
                    let zones = self.resolved_zones();
                    let hit_ids: Vec<usize> = zones
                        .iter()
                        .filter(|z| self.local_rect(z.rect).intersect(&sel_rect).is_some())
                        .map(|z| z.index)
                        .collect();
                    if hit_ids.len() >= 2 {
                        self.push_undo();
                        if self.state.merge_grid_zones(&hit_ids) {
                            let msg = self.lang.ed_toast_merged(hit_ids.len());
                            self.show_toast(msg);
                        }
                    }
                } else if let Some(zid) = start_zone {
                    // 单击格子内部 -> 使用与光刀预览完全一致的微磁吸坐标落刀切分（所见即所得！）
                    let horiz = self.shift_down;
                    let zones = self.resolved_zones();
                    let frac = if let Some(z) = zones.iter().find(|item| item.index == zid) {
                        let lr = self.local_rect(z.rect);
                        let slicer = self.compute_slicer_for_zone(lr, (lx, ly), horiz);
                        self.state.zone_split_abs_fraction(zid, horiz, &slicer)
                    } else if horiz {
                        clamp_finite_f64(ly as f64 / self.work_h().max(1) as f64, 0.05, 0.95)
                    } else {
                        clamp_finite_f64(lx as f64 / self.work_w().max(1) as f64, 0.05, 0.95)
                    };
                    self.push_undo();
                    if !self.state.split_grid_zone_at(zid, horiz, frac) {
                        let _ = self.undo_stack.pop();
                        self.show_toast(self.lang.text(UiKey::EdToastMaxGrid).to_string());
                    }
                }
                self.selected_zone = None;
                self.hovered_zone = self.hit_test_zone_at(lx, ly);
                self.rebuild_dock_geometry(false);
                true
            }
            ActiveDrag::GridDivider { .. } | ActiveDrag::CanvasTransform { .. } | ActiveDrag::DockMove { .. } => {
                self.rebuild_dock_geometry(false);
                true
            }
        }
    }

    fn on_lbutton_dblclk(&mut self, lx: i32, ly: i32) -> bool {
        if self.dock_rect.contains_point(lx, ly) {
            return false;
        }
        if self.state.mode == ZoneLayoutType::Canvas && self.hit_test_canvas_handle(lx, ly).is_none() {
            self.add_canvas_zone_at(lx as f64 / self.work_w() as f64, ly as f64 / self.work_h() as f64);
            return true;
        }
        false
    }

    fn on_key_down(&mut self, vk: u16) -> ClickOutcome {
        let ctrl = is_vk_down(VK_CONTROL.0);
        if vk == VK_ESCAPE.0 {
            if self.drag.is_some() {
                self.drag = None;
                self.active_guides.clear();
                unsafe {
                    let _ = ReleaseCapture();
                }
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::Cancel;
        }
        if vk == VK_RETURN.0 || (ctrl && (vk == b'S' as u16)) {
            return ClickOutcome::Save;
        }
        if ctrl && vk == b'Z' as u16 {
            if self.perform_undo() {
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::None;
        }
        if !ctrl && vk == b'C' as u16 {
            self.capture_current_windows();
            return ClickOutcome::Redraw;
        }
        if ctrl && vk == b'D' as u16 && self.state.mode == ZoneLayoutType::Canvas
            && let Some(sel) = self.active_canvas_zone()
                && let Some(src) = self.state.canvas_zones.get(sel).cloned() {
                    self.push_undo();
                    let next_idx = self.state.canvas_zones.len();
                    let dup = clamp_canvas_zone(NormalizedZone {
                        index: next_idx,
                        x: src.x + 0.03,
                        y: src.y + 0.03,
                        width: src.width,
                        height: src.height,
                    });
                    self.state.canvas_zones.push(dup);
                    self.selected_zone = Some(next_idx);
                    self.hovered_zone = None;
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
        if vk == VK_DELETE.0 || vk == VK_BACK.0 {
            if self.delete_selected_zone() {
                return ClickOutcome::Redraw;
            }
            return ClickOutcome::None;
        }
        // Ctrl+Tab 在 Canvas 区域间循环切换焦点（复刻 FancyZones 图 6 快捷键）
        if self.state.mode == ZoneLayoutType::Canvas && ctrl && vk == VK_TAB.0 {
            let total = self.state.canvas_zones.len();
            if total > 0 {
                let base = self.active_canvas_zone();
                let next = match base {
                    Some(cur) => {
                        if self.shift_down {
                            (cur + total - 1) % total
                        } else {
                            (cur + 1) % total
                        }
                    }
                    None => 0,
                };
                self.selected_zone = Some(next);
                self.hovered_zone = None;
                return ClickOutcome::Redraw;
            }
        }
        // Canvas 模式精准物理像素微调（复刻 FancyZones 图 6）：
        // 方向键 = 移动 10px，Ctrl+方向键 = 移动 1px；
        // Shift+方向键 = 改大小 10px，Ctrl+Shift+方向键 = 改大小 2px。
        if self.state.mode == ZoneLayoutType::Canvas
            && matches!(vk, x if x == VK_LEFT.0 || x == VK_RIGHT.0 || x == VK_UP.0 || x == VK_DOWN.0)
            && let Some(sel) = self.active_canvas_zone()
                && sel < self.state.canvas_zones.len() {
                    self.selected_zone = Some(sel);
                    let px_step = if self.shift_down {
                        if ctrl { 2.0 } else { 10.0 }
                    } else if ctrl {
                        1.0
                    } else {
                        10.0
                    };
                    let step_x = px_step / self.work_w().max(1) as f64;
                    let step_y = px_step / self.work_h().max(1) as f64;
                    self.push_undo();
                    let z = &mut self.state.canvas_zones[sel];
                    if self.shift_down {
                        if vk == VK_LEFT.0 {
                            z.width -= step_x;
                        } else if vk == VK_RIGHT.0 {
                            z.width += step_x;
                        } else if vk == VK_UP.0 {
                            z.height -= step_y;
                        } else if vk == VK_DOWN.0 {
                            z.height += step_y;
                        }
                    } else if vk == VK_LEFT.0 {
                        z.x -= step_x;
                    } else if vk == VK_RIGHT.0 {
                        z.x += step_x;
                    } else if vk == VK_UP.0 {
                        z.y -= step_y;
                    } else if vk == VK_DOWN.0 {
                        z.y += step_y;
                    }
                    *z = clamp_canvas_zone(z.clone());
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
        // Shift / Alt 状态变化触发重绘（实时更新横/纵切分引导线）
        if vk == VK_SHIFT.0 || vk == VK_MENU.0 {
            return ClickOutcome::Redraw;
        }
        ClickOutcome::None
    }

    fn handle_dock_click(&mut self, btn: DockButtonId, lx: i32, ly: i32) -> ClickOutcome {
        match btn {
            DockButtonId::DragGrip => {
                self.drag = Some(ActiveDrag::DockMove {
                    offset_x: lx - self.dock_x,
                    offset_y: ly - self.dock_y,
                });
                unsafe {
                    let _ = SetCapture(self.hwnd);
                }
                ClickOutcome::Redraw
            }
            DockButtonId::ModeGrid => {
                if self.state.mode != ZoneLayoutType::Grid {
                    self.push_undo();
                    self.state.mode = ZoneLayoutType::Grid;
                    self.selected_zone = None;
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::ModeCanvas => {
                if self.state.mode != ZoneLayoutType::Canvas {
                    self.push_undo();
                    self.state.canvas_zones = grid_snapshot_to_canvas_zones(
                        self.state.rows,
                        self.state.columns,
                        &self.state.row_weights,
                        &self.state.col_weights,
                        &self.state.cell_map,
                    );
                    self.state.mode = ZoneLayoutType::Canvas;
                    self.selected_zone = Some(0);
                    self.rebuild_dock_geometry(false);
                    self.show_toast(self.lang.text(UiKey::EdToastCanvasMode).to_string());
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::AddOrPreset => {
                if self.state.mode == ZoneLayoutType::Canvas {
                    self.add_canvas_zone_at(0.5, 0.5);
                } else {
                    self.cycle_grid_preset();
                }
                ClickOutcome::Redraw
            }
            DockButtonId::CaptureWindows => {
                self.capture_current_windows();
                ClickOutcome::Redraw
            }
            DockButtonId::GapMinus => {
                if self.state.zone_gap > 0 {
                    self.push_undo();
                    self.state.zone_gap = (self.state.zone_gap - 2).max(0);
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::GapPlus => {
                if self.state.zone_gap < 48 {
                    self.push_undo();
                    self.state.zone_gap = (self.state.zone_gap + 2).min(48);
                    self.rebuild_dock_geometry(false);
                    return ClickOutcome::Redraw;
                }
                ClickOutcome::None
            }
            DockButtonId::Undo => {
                if self.perform_undo() {
                    ClickOutcome::Redraw
                } else {
                    ClickOutcome::None
                }
            }
            DockButtonId::Cancel => ClickOutcome::Cancel,
            DockButtonId::Save => ClickOutcome::Save,
        }
    }

    fn add_canvas_zone_at(&mut self, center_x: f64, center_y: f64) {
        self.push_undo();
        let w = 0.34;
        let h = 0.42;
        let idx = self.state.canvas_zones.len();
        let offset = (idx % 4) as f64 * 0.025;
        let z = clamp_canvas_zone(NormalizedZone {
            index: idx,
            x: center_x - w * 0.5 + offset,
            y: center_y - h * 0.5 + offset,
            width: w,
            height: h,
        });
        self.state.canvas_zones.push(z);
        self.selected_zone = Some(idx);
        self.hovered_zone = None;
        self.rebuild_dock_geometry(false);
    }

    fn cycle_grid_preset(&mut self) {
        self.push_undo();
        #[allow(clippy::type_complexity)]
        let presets: &[(usize, usize, &[f64], &[f64], &[&[usize]], UiKey)] = &[
            (1, 2, &[100.0], &[50.0, 50.0], &[&[0, 1]], UiKey::EdPreset2Col),
            (
                1,
                3,
                &[100.0],
                &[25.0, 50.0, 25.0],
                &[&[0, 1, 2]],
                UiKey::EdPresetPriority,
            ),
            (
                2,
                2,
                &[50.0, 50.0],
                &[50.0, 50.0],
                &[&[0, 1], &[2, 3]],
                UiKey::EdPreset2x2,
            ),
            (
                2,
                2,
                &[50.0, 50.0],
                &[60.0, 40.0],
                &[&[0, 1], &[0, 2]],
                UiKey::EdPresetMainStack,
            ),
        ];
        let p = &presets[self.preset_cycle % presets.len()];
        self.preset_cycle = self.preset_cycle.wrapping_add(1);
        self.state.rows = p.0;
        self.state.columns = p.1;
        self.state.row_weights = p.2.to_vec();
        self.state.col_weights = p.3.to_vec();
        self.state.cell_map = p.4.iter().map(|r| r.to_vec()).collect();
        self.rebuild_dock_geometry(false);
        let preset_name = self.lang.text(p.5);
        self.show_toast(self.lang.ed_toast_applied_preset(preset_name));
    }

    fn capture_current_windows(&mut self) {
        let captured = capture_zones_from_real_windows(self.monitor.work_rect, &self.real_windows);
        if captured.is_empty() {
            self.show_toast(self.lang.text(UiKey::EdToastNoWindows).to_string());
            return;
        }
        let count = captured.len();
        self.push_undo();
        self.state.mode = ZoneLayoutType::Canvas;
        self.state.canvas_zones = captured;
        self.selected_zone = Some(0);
        self.hovered_zone = None;
        self.rebuild_dock_geometry(false);
        self.show_toast(self.lang.ed_toast_captured(count));
    }

    fn delete_selected_zone(&mut self) -> bool {
        let target = if self.state.mode == ZoneLayoutType::Grid {
            self.selected_zone.or(self.hovered_zone)
        } else {
            self.active_canvas_zone()
        };
        let Some(sel) = target else {
            return false;
        };
        if self.state.mode == ZoneLayoutType::Canvas {
            if self.state.canvas_zones.len() <= 1 || sel >= self.state.canvas_zones.len() {
                self.show_toast(self.lang.text(UiKey::EdToastMinOneZone).to_string());
                return true;
            }
            self.push_undo();
            self.state.canvas_zones.remove(sel);
            for (i, z) in self.state.canvas_zones.iter_mut().enumerate() {
                z.index = i;
            }
            self.selected_zone = Some(sel.min(self.state.canvas_zones.len() - 1));
            self.hovered_zone = None;
            self.rebuild_dock_geometry(false);
            return true;
        }
        self.push_undo();
        if self.state.delete_grid_zone(sel) {
            self.selected_zone = None;
            self.rebuild_dock_geometry(false);
            true
        } else {
            let _ = self.undo_stack.pop();
            false
        }
    }

    fn perform_undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.state = prev;
        self.selected_zone = None;
        self.active_guides.clear();
        self.rebuild_dock_geometry(false);
        self.show_toast(self.lang.text(UiKey::EdToastUndid).to_string());
        true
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
