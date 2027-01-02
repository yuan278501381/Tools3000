//! 平台抽象与上层宿主解耦契约 (`pal`)。
//!
//! 1. 将原 `window_kit` 中的 `ui_native`/`render::d2d` 视觉层与核心领域状态机彻底解耦，
//!    供 `M4-B` (`crates/t3k-overlay-host`) 注入原生 D2D/DirectWrite 实现；
//! 2. 定义 `AppsFolderIconDelegate` 与 `PathIconDelegate` 隔离委托，
//!    杜绝进程内未经批准的 Shell 图标 COM/路径解析调用
//!    触发资源卫生 `Rule-H1` 违规（所有真实 Shell 图标提取统一外包给 `Tools3000_Worker.exe`）。

use crate::core::geometry::RectI;
use crate::core::i18n::WindowKitLanguage;
use std::sync::{Arc, OnceLock, RwLock};

#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::HWND;

// ─────────────────────────────────────────────────────────────────────────────
// 1. 跨线程原生 5 窗视图模型与 UI 事件契约（100% 对齐原 WindowKit ui_native）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct SlintThemeSpec {
    pub dark: bool,
    pub accent_hex: String,
    pub lang: WindowKitLanguage,
    pub ui_scale: f32,
}

#[derive(Debug, Clone)]
pub struct QuickSwitchRowData {
    pub index: i32,
    pub title: String,
    pub app_name: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub number_label: String,
    pub is_minimized: bool,
    pub is_pinned: bool,
    pub is_tray: bool,
    pub state_badge: String,
}

#[derive(Debug, Clone)]
pub struct QuickSwitchViewState {
    pub session_gen: u64,
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub items: Vec<QuickSwitchRowData>,
    pub items_changed: bool,
    pub selected_index: i32,
    pub selected_title: String,
    pub selected_app_name: String,
    pub selected_icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub selected_is_pinned: bool,
    pub allow_pin_action: bool,
    pub filter_text: String,
    pub search_visible: bool,
    pub search_locked: bool,
    pub show_numbers: bool,
    pub show_app_names: bool,
    pub compact_list: bool,
    pub same_app_mode: bool,
    pub scope_title: String,
    pub list_width_ratio: f32,
    pub show_live_preview: bool,
    pub preview_in_desktop_position: bool,
    pub preview_target_hwnd: isize,
    pub preview_target_minimized: bool,
    pub preview_target_norm_rect: Option<(f32, f32, f32, f32)>,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutThumbData {
    pub rx: f32,
    pub ry: f32,
    pub rw: f32,
    pub rh: f32,
    pub layer: i32,
}

#[derive(Debug, Clone)]
pub struct LayoutMonitorData {
    pub index: i32,
    pub badge_num: String,
    pub resolution: String,
    pub scale_text: String,
    pub friendly_name: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutDesktopData {
    pub id: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutCardData {
    pub id: String,
    pub name: String,
    pub is_builtin: bool,
    pub is_no_layout: bool,
    pub is_layered: bool,
    pub is_active: bool,
    pub hotkey_badge: String,
    pub thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct LayoutHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub reposition_window: bool,
    pub monitors: Vec<LayoutMonitorData>,
    pub desktops: Vec<LayoutDesktopData>,
    pub template_layouts: Vec<LayoutCardData>,
    pub custom_layouts: Vec<LayoutCardData>,
    pub modal_mode: i32,
    pub modal_title: String,
    pub draft_layout_id: String,
    pub draft_name: String,
    pub draft_zone_count: i32,
    pub draft_show_spacing: bool,
    pub draft_spacing: i32,
    pub draft_highlight_distance: i32,
    pub draft_hotkey_index: i32,
    pub draft_default_horizontal: bool,
    pub draft_default_vertical: bool,
    pub draft_create_canvas: bool,
    pub draft_is_layered: bool,
    pub draft_thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceCaptureViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub detected_windows: usize,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceProgressViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub workspace_name: String,
    pub status_text: String,
    pub progress: f32,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubTabData {
    pub id: String,
    pub label: String,
    pub count: i32,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubRowData {
    pub index: i32,
    pub workspace_id: String,
    pub workspace_name: String,
    pub app_index: i32,
    pub title: String,
    pub subtitle: String,
    pub kind_badge: String,
    pub number_label: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub is_folder: bool,
    pub has_directory: bool,
    pub is_running: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub has_any_workspaces: bool,
    pub tabs: Vec<WorkspaceHubTabData>,
    pub items: Vec<WorkspaceHubRowData>,
    pub items_changed: bool,
    pub selected_index: i32,
    pub active_workspace_id: String,
    pub active_workspace_name: String,
    pub active_workspace_count: i32,
    pub filter_text: String,
    pub is_dialog_context: bool,
    pub dialog_banner_text: String,
    pub pinned: bool,
    pub maximized: bool,
    pub status_toast: String,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub enum SlintUiEvent {
    // QuickSwitch 事件
    QsSelectRow(i32),
    QsActivateRow(i32),
    QsCloseRow(i32),
    QsFilterChanged(String),
    QsClearFilter,
    QsSearchEngaged,
    QsAction(String),
    QsKeyCommand {
        key: String,
        shift: bool,
    },
    QsDismissed,
    QsBoundsChanged {
        rect: RectI,
        list_width_ratio: f32,
    },

    // LayoutHub 事件
    HubSelectMonitor(i32),
    HubSelectDesktop(String),
    HubSelectLayout(String),
    HubOpenTemplateEditor(String),
    HubCustomMenuAction {
        action: String,
        layout_id: String,
    },
    HubOpenCreateModal,
    HubDraftPreviewChanged {
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
    },
    HubModalSave {
        name: String,
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
        hotkey_index: i32,
        default_horizontal: bool,
        default_vertical: bool,
    },
    HubModalCancel,
    HubModalDuplicate,
    HubModalDelete,
    HubModalOpenFullscreenZones,
    HubCreateConfirm {
        name: String,
        is_canvas: bool,
    },
    HubClosed,

    // WorkspaceCapture 事件
    CaptureConfirm,
    CaptureCancel,

    // WorkspaceHub 事件
    WsHubSelectTab(String),
    WsHubSelectRow(i32),
    WsHubActivateRow {
        index: i32,
        mode: String,
    },
    WsHubLaunchWorkspace(String),
    WsHubFilterChanged(String),
    WsHubClearFilter,
    WsHubKeyCommand {
        key: String,
        alt: bool,
        ctrl: bool,
        shift: bool,
    },
    WsHubRequestCapture,
    WsHubRequestManage,
    WsHubTogglePin,
    WsHubBoundsChanged {
        rect: RectI,
        scale: f32,
        maximized: bool,
    },
    WsHubFocusLost,
    WsHubDismissed,
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 5 窗原生 UI 宿主抽象接口（由 t3k-overlay-host 实现并注入）
// ─────────────────────────────────────────────────────────────────────────────

pub trait OverlayUiHost: Send + Sync {
    fn begin_quick_switch_session(&self) -> u64;
    fn invalidate_quick_switch_session(&self, expected_gen: u64);
    fn show_or_update_quick_switch(&self, state: QuickSwitchViewState) -> bool;
    fn focus_quick_switch_search(&self, expected_gen: u64);
    fn hide_quick_switch(&self, closing_gen: u64);
    fn hide_quick_switch_and_activate(&self, target_hwnd_raw: isize, closing_gen: u64);

    fn show_or_update_layout_hub(&self, state: LayoutHubViewState) -> bool;
    fn hide_layout_hub(&self);
    fn raise_layout_hub_above_preview(&self);

    fn show_or_update_workspace_capture(&self, state: WorkspaceCaptureViewState) -> bool;
    fn hide_workspace_capture(&self);

    fn show_or_update_workspace_progress(&self, state: WorkspaceProgressViewState);
    fn hide_workspace_progress(&self);

    fn show_or_update_workspace_hub(&self, state: WorkspaceHubViewState) -> bool;
    fn keep_workspace_hub_on_top(&self, reclaim_focus_if_cursor_inside: bool);
    fn hide_workspace_hub_and_restore(&self, restore_hwnd_raw: isize);
}

#[derive(Debug, Default)]
pub struct NoopOverlayUiHost;

impl OverlayUiHost for NoopOverlayUiHost {
    fn begin_quick_switch_session(&self) -> u64 {
        1
    }
    fn invalidate_quick_switch_session(&self, _expected_gen: u64) {}
    fn show_or_update_quick_switch(&self, _state: QuickSwitchViewState) -> bool {
        true
    }
    fn focus_quick_switch_search(&self, _expected_gen: u64) {}
    fn hide_quick_switch(&self, _closing_gen: u64) {}
    fn hide_quick_switch_and_activate(&self, _target_hwnd_raw: isize, _closing_gen: u64) {}
    fn show_or_update_layout_hub(&self, _state: LayoutHubViewState) -> bool {
        true
    }
    fn hide_layout_hub(&self) {}
    fn raise_layout_hub_above_preview(&self) {}
    fn show_or_update_workspace_capture(&self, _state: WorkspaceCaptureViewState) -> bool {
        true
    }
    fn hide_workspace_capture(&self) {}
    fn show_or_update_workspace_progress(&self, _state: WorkspaceProgressViewState) {}
    fn hide_workspace_progress(&self) {}
    fn show_or_update_workspace_hub(&self, _state: WorkspaceHubViewState) -> bool {
        true
    }
    fn keep_workspace_hub_on_top(&self, _reclaim_focus_if_cursor_inside: bool) {}
    fn hide_workspace_hub_and_restore(&self, _restore_hwnd_raw: isize) {}
}

static OVERLAY_UI_HOST: OnceLock<RwLock<Arc<dyn OverlayUiHost>>> = OnceLock::new();

fn ui_host_slot() -> &'static RwLock<Arc<dyn OverlayUiHost>> {
    OVERLAY_UI_HOST.get_or_init(|| RwLock::new(Arc::new(NoopOverlayUiHost)))
}

pub fn register_overlay_ui_host(host: Arc<dyn OverlayUiHost>) {
    if let Ok(mut guard) = ui_host_slot().write() {
        *guard = host;
    }
}

pub fn overlay_ui_host() -> Arc<dyn OverlayUiHost> {
    ui_host_slot()
        .read()
        .map(|g| Arc::clone(&g))
        .unwrap_or_else(|_| Arc::new(NoopOverlayUiHost))
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. Rule-H1 合规：Shell 图标外包委托接口（由 Tools3000_Worker.exe 隔离执行）
// ─────────────────────────────────────────────────────────────────────────────

pub trait AppsFolderIconDelegate: Send + Sync {
    /// 从 `shell:AppsFolder\{aumid}` 提取高清 RGBA8 图标（隔离在 Worker 子进程）。
    fn extract_apps_folder_rgba8(&self, aumid: &str, target_px: u32) -> Option<(u32, u32, Vec<u8>)>;
}

static APPS_FOLDER_ICON_DELEGATE: OnceLock<RwLock<Option<Arc<dyn AppsFolderIconDelegate>>>> =
    OnceLock::new();

pub fn register_apps_folder_icon_delegate(delegate: Arc<dyn AppsFolderIconDelegate>) {
    let lock = APPS_FOLDER_ICON_DELEGATE.get_or_init(|| RwLock::new(None));
    if let Ok(mut g) = lock.write() {
        *g = Some(delegate);
    }
}

pub fn apps_folder_icon_delegate() -> Option<Arc<dyn AppsFolderIconDelegate>> {
    APPS_FOLDER_ICON_DELEGATE
        .get()
        .and_then(|lock| lock.read().ok().and_then(|g| g.clone()))
}

// ─────────────────────────────────────────────────────────────────────────────
// 3.5 P3 -> P1 跨进程控制面事件回传抽象（替代旧 C++ FindWindowW 隐藏消息窗）
// ─────────────────────────────────────────────────────────────────────────────

pub trait WindowKitHostEventSink: Send + Sync {
    /// 向 P1 宿主发射 WindowKit 控制面事件（`editorResult` / `workspaceCaptured` / `dialogJump` / `openManager`）。
    fn emit_host_event(&self, event_name: &str, payload_json: &str) -> bool;
}

static HOST_EVENT_SINK: OnceLock<RwLock<Option<Arc<dyn WindowKitHostEventSink>>>> = OnceLock::new();

pub fn register_host_event_sink(sink: Arc<dyn WindowKitHostEventSink>) {
    let lock = HOST_EVENT_SINK.get_or_init(|| RwLock::new(None));
    if let Ok(mut g) = lock.write() {
        *g = Some(sink);
    }
}

pub fn emit_host_event(event_name: &str, payload_json: &str) -> bool {
    HOST_EVENT_SINK
        .get()
        .and_then(|lock| lock.read().ok().and_then(|g| g.clone()))
        .map(|sink| sink.emit_host_event(event_name, payload_json))
        .unwrap_or(false)
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. Windows PAL 图形层解耦桥（供 Overlay 边框/分区/编辑器调用）
// ─────────────────────────────────────────────────────────────────────────────

/// 轻量不透明 D2D 共享图形上下文（具体实现由 `t3k-overlay-host` 注入）。
#[cfg(feature = "windows-pal")]
#[derive(Default)]
pub struct SharedGraphics {
    _private: (),
}

#[cfg(feature = "windows-pal")]
impl SharedGraphics {
    pub fn ensure(slot: &mut Option<Self>) -> Option<&mut Self> {
        if slot.is_none() {
            *slot = Some(Self::default());
        }
        slot.as_mut()
    }
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Clone, Copy)]
pub struct BorderRenderParams {
    pub hwnd: HWND,
    pub overlay_x: i32,
    pub overlay_y: i32,
    pub overlay_w: i32,
    pub overlay_h: i32,
    pub stroke_left: f32,
    pub stroke_top: f32,
    pub stroke_right: f32,
    pub stroke_bottom: f32,
    pub border_width: f32,
    pub radius: f32,
    pub color_rgb: [f32; 3],
    pub stroke_alpha: f32,
    pub glow_alpha: f32,
    pub glow_width: f32,
    pub is_zoomed: bool,
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Clone)]
pub struct SnapZoneRenderItem {
    pub index: usize,
    pub rect: RectI,
    pub hovered: bool,
    pub weight: f32,
    pub label: String,
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Clone)]
pub struct SnapOverlayRenderParams {
    pub hwnd: HWND,
    pub monitor_rect: RectI,
    pub layout_name: String,
    pub indicator_text: Option<String>,
    pub indicator_alpha: f32,
    pub accent_rgb: [f32; 3],
    pub dark: bool,
    pub dpi_scale: f32,
    pub overlay_alpha: u8,
    pub zones: Vec<SnapZoneRenderItem>,
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Clone)]
pub struct LayoutHubPreviewRenderParams {
    pub hwnd: HWND,
    pub monitor_rect: RectI,
    pub zones: Vec<RectI>,
    pub accent_rgb: [f32; 3],
    pub dark: bool,
    pub dpi_scale: f32,
}

#[cfg(feature = "windows-pal")]
pub trait OverlayGraphicsRenderer: Send + Sync {
    fn render_border_window(&self, params: &BorderRenderParams) -> bool;
    fn render_snap_zones_overlay(&self, params: &SnapOverlayRenderParams) -> bool;
    fn update_layered_alpha(&self, hwnd: HWND, alpha: u8);
    fn render_layout_hub_preview(&self, params: &LayoutHubPreviewRenderParams) -> bool;
}

#[cfg(feature = "windows-pal")]
#[derive(Debug, Default)]
pub struct NoopOverlayGraphicsRenderer;

#[cfg(feature = "windows-pal")]
impl OverlayGraphicsRenderer for NoopOverlayGraphicsRenderer {
    fn render_border_window(&self, _params: &BorderRenderParams) -> bool {
        false
    }
    fn render_snap_zones_overlay(&self, _params: &SnapOverlayRenderParams) -> bool {
        false
    }
    fn update_layered_alpha(&self, _hwnd: HWND, _alpha: u8) {}
    fn render_layout_hub_preview(&self, _params: &LayoutHubPreviewRenderParams) -> bool {
        false
    }
}

#[cfg(feature = "windows-pal")]
static OVERLAY_GRAPHICS_RENDERER: OnceLock<RwLock<Arc<dyn OverlayGraphicsRenderer>>> =
    OnceLock::new();

#[cfg(feature = "windows-pal")]
pub fn register_overlay_graphics_renderer(renderer: Arc<dyn OverlayGraphicsRenderer>) {
    let lock =
        OVERLAY_GRAPHICS_RENDERER.get_or_init(|| RwLock::new(Arc::new(NoopOverlayGraphicsRenderer)));
    if let Ok(mut g) = lock.write() {
        *g = renderer;
    }
}

#[cfg(feature = "windows-pal")]
pub fn overlay_graphics_renderer() -> Arc<dyn OverlayGraphicsRenderer> {
    let lock =
        OVERLAY_GRAPHICS_RENDERER.get_or_init(|| RwLock::new(Arc::new(NoopOverlayGraphicsRenderer)));
    lock.read()
        .map(|g| Arc::clone(&g))
        .unwrap_or_else(|_| Arc::new(NoopOverlayGraphicsRenderer))
}

#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

#[inline]
pub fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

#[inline]
pub fn exp_damp_f32(current: f32, target: f32, speed: f32, dt_sec: f32) -> f32 {
    if !current.is_finite() || !target.is_finite() {
        return target;
    }
    let factor = 1.0 - (-speed * dt_sec.max(0.0)).exp();
    lerp_f32(current, target, factor)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct TestUiHost {
        last_gen: AtomicU64,
        last_activated: AtomicU64,
    }

    impl OverlayUiHost for TestUiHost {
        fn begin_quick_switch_session(&self) -> u64 {
            self.last_gen.fetch_add(1, Ordering::AcqRel) + 1
        }
        fn invalidate_quick_switch_session(&self, _expected_gen: u64) {}
        fn show_or_update_quick_switch(&self, state: QuickSwitchViewState) -> bool {
            state.session_gen == self.last_gen.load(Ordering::Acquire)
        }
        fn focus_quick_switch_search(&self, _expected_gen: u64) {}
        fn hide_quick_switch(&self, _closing_gen: u64) {}
        fn hide_quick_switch_and_activate(&self, target_hwnd_raw: isize, _closing_gen: u64) {
            self.last_activated
                .store(target_hwnd_raw as u64, Ordering::Release);
        }
        fn show_or_update_layout_hub(&self, _state: LayoutHubViewState) -> bool {
            true
        }
        fn hide_layout_hub(&self) {}
        fn raise_layout_hub_above_preview(&self) {}
        fn show_or_update_workspace_capture(&self, _state: WorkspaceCaptureViewState) -> bool {
            true
        }
        fn hide_workspace_capture(&self) {}
        fn show_or_update_workspace_progress(&self, _state: WorkspaceProgressViewState) {}
        fn hide_workspace_progress(&self) {}
        fn show_or_update_workspace_hub(&self, _state: WorkspaceHubViewState) -> bool {
            true
        }
        fn keep_workspace_hub_on_top(&self, _reclaim_focus_if_cursor_inside: bool) {}
        fn hide_workspace_hub_and_restore(&self, _restore_hwnd_raw: isize) {}
    }

    struct TestIconDelegate;
    impl AppsFolderIconDelegate for TestIconDelegate {
        fn extract_apps_folder_rgba8(
            &self,
            aumid: &str,
            target_px: u32,
        ) -> Option<(u32, u32, Vec<u8>)> {
            if aumid.is_empty() {
                return None;
            }
            let sz = target_px.max(16);
            Some((sz, sz, vec![255; (sz * sz * 4) as usize]))
        }
    }

    #[test]
    fn overlay_ui_host_pal_and_icon_delegate_work_through_trait_dispatch() {
        let host = Arc::new(TestUiHost {
            last_gen: AtomicU64::new(10),
            last_activated: AtomicU64::new(0),
        });
        register_overlay_ui_host(Arc::clone(&host) as Arc<dyn OverlayUiHost>);
        let bound = overlay_ui_host();
        let g = bound.begin_quick_switch_session();
        assert_eq!(g, 11);
        bound.hide_quick_switch_and_activate(0x4567, g);
        assert_eq!(host.last_activated.load(Ordering::Acquire), 0x4567);

        struct TestSink(std::sync::Mutex<Vec<(String, String)>>);
        impl WindowKitHostEventSink for TestSink {
            fn emit_host_event(&self, event_name: &str, payload_json: &str) -> bool {
                self.0
                    .lock()
                    .unwrap()
                    .push((event_name.to_string(), payload_json.to_string()));
                true
            }
        }
        let sink = Arc::new(TestSink(std::sync::Mutex::new(Vec::new())));
        register_host_event_sink(Arc::clone(&sink) as Arc<dyn WindowKitHostEventSink>);
        assert!(emit_host_event("editorResult", r#"{"saved":true}"#));
        assert!(emit_host_event("workspaceCaptured", r#"{"captured":true}"#));
        assert!(emit_host_event("dialogJump", r#"{"path":"C:\\Work"}"#));
        assert!(emit_host_event("openManager", r#"{"tab":"workspaces"}"#));
        assert_eq!(sink.0.lock().unwrap().len(), 4);

        register_apps_folder_icon_delegate(Arc::new(TestIconDelegate));
        let del = apps_folder_icon_delegate().expect("icon delegate");
        let (w, h, px) = del.extract_apps_folder_rgba8("Microsoft.Terminal", 32).unwrap();
        assert_eq!((w, h, px.len()), (32, 32, 32 * 32 * 4));
    }

    #[test]
    fn pal_easing_and_exp_damp_handle_non_finite_and_bounds() {
        assert!((ease_out_cubic(-0.5) - 0.0).abs() < 1e-6);
        assert!((ease_out_cubic(1.5) - 1.0).abs() < 1e-6);
        assert!(ease_out_cubic(0.5) > 0.5);
        assert!((lerp_f32(10.0, 20.0, 0.25) - 12.5).abs() < 1e-6);
        assert!((exp_damp_f32(f32::NAN, 42.0, 10.0, 0.016) - 42.0).abs() < 1e-6);
        let damped = exp_damp_f32(0.0, 100.0, 12.0, 0.05);
        assert!(damped > 0.0 && damped < 100.0);
    }
}
