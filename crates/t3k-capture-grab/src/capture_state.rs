//! `1eb79530` 截屏覆盖层强互斥状态机、正交视口投影层与独立领域模型。
//!
//! 架构契约（对标 `src/capture/core/CaptureState.h` 重构）：
//! 1. **`CaptureSessionVariant` 4 态强互斥 enum**：
//!    `LiveScreenshot` / `RecordRegion` / `ModelessPinEdit` / `HistoryRecall`
//!    由 Rust 类型系统在编译期强制互斥，彻底消灭平行布尔组合爆炸与串味隐患；
//! 2. **`LongCanvasViewState` 正交可叠加视口投影层**：
//!    独立于 4 态会话之外，允许正交叠加于 `LiveScreenshot`（长截图拼接预览）
//!    与 `ModelessPinEdit`（`#464` 超屏大图贴图再标注平移/缩放），不进 4 态互斥；
//! 3. **独立领域模型剥离**：
//!    - `CaptureDeliveryPolicy`：录屏/截图剪贴板与保存 Toast 交付策略（0 IO 纯策略）；
//!    - `CaptureRecordSetupModel`：录屏取景选项、目标窗口/显示器与音麦静音模型；
//! 4. 严格遵守 `capture_dag` Rule 2b：零反向依赖 `t3k-capture-markup`/`scroll`/`pin`/`record`。

use serde::{Deserialize, Serialize};
use t3k_graphics::{PointF, RectF, RectI};

use crate::dirty_bounds::{
    ActivePopupOverlayState, BeautyShellFingerprint, CaptureOverlaySceneState,
    OverlayLifecycleState, OverlayModeKind,
};
use crate::selection::AspectRatioPreset;

/// 录屏目标类型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordTargetKind {
    #[default]
    Region,
    Window,
    Monitor,
    Fullscreen,
}

/// 1) 实时冻屏截图会话状态 (`LiveScreenshot`)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveScreenshotSessionState {
    pub lifecycle: OverlayLifecycleState,
    pub selection_rect: RectI,
    pub aspect_ratio: AspectRatioPreset,
    pub corner_radius: f32,
    pub show_crosshair: bool,
    pub show_magnifier: bool,
    pub dragging_selection: bool,
    pub dragging_toolbar: bool,
    pub has_custom_toolbar_pos: bool,
    pub custom_toolbar_origin: PointF,
    pub beauty_shell: BeautyShellFingerprint,
    pub element_detect_enabled: bool,
}

impl Default for LiveScreenshotSessionState {
    fn default() -> Self {
        Self {
            lifecycle: OverlayLifecycleState::Selecting,
            selection_rect: RectI::default(),
            aspect_ratio: AspectRatioPreset::Free,
            corner_radius: 0.0,
            show_crosshair: true,
            show_magnifier: true,
            dragging_selection: false,
            dragging_toolbar: false,
            has_custom_toolbar_pos: false,
            custom_toolbar_origin: PointF::default(),
            beauty_shell: BeautyShellFingerprint::default(),
            element_detect_enabled: true,
        }
    }
}

/// 2) 录屏取景会话状态 (`RecordRegion`)。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordRegionSessionState {
    pub lifecycle: OverlayLifecycleState,
    pub selection_rect: RectI,
    pub is_recording: bool,
    pub is_paused: bool,
    pub elapsed_ms: u64,
    pub dragging_selection: bool,
    pub dragging_toolbar: bool,
    pub setup: CaptureRecordSetupModel,
}

impl Default for RecordRegionSessionState {
    fn default() -> Self {
        Self {
            lifecycle: OverlayLifecycleState::Selecting,
            selection_rect: RectI::default(),
            is_recording: false,
            is_paused: false,
            elapsed_ms: 0,
            dragging_selection: false,
            dragging_toolbar: false,
            setup: CaptureRecordSetupModel::default(),
        }
    }
}

/// 3) `#464` 非模态贴图再标注会话状态 (`ModelessPinEdit`)。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelessPinEditSessionState {
    pub pin_id: u64,
    pub base_image_size: (i32, i32),
    pub canvas_origin: (i32, i32),
    pub selection_rect: RectI,
    pub expanded_canvas_rect: RectI,
    pub has_transparency: bool,
    pub adjusting_selection: bool,
    pub dragging_toolbar: bool,
    pub sidecar_dirty: bool,
    pub corner_radius: f32,
}

/// 4) 历史回溯活画布会话状态 (`HistoryRecall`)。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct HistoryRecallSessionState {
    pub history_index: i32,
    pub total_entries: usize,
    pub entry_id: u64,
    pub selection_rect: RectI,
    pub has_editable_sidecar: bool,
    pub dragging_toolbar: bool,
    pub source_app: String,
    pub window_title: String,
}

/// 顶层 4 态强互斥覆盖层会话状态机（编译期保证四种模式绝不同时激活）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "variant", rename_all = "snake_case")]
pub enum CaptureSessionVariant {
    LiveScreenshot(LiveScreenshotSessionState),
    RecordRegion(RecordRegionSessionState),
    ModelessPinEdit(ModelessPinEditSessionState),
    HistoryRecall(HistoryRecallSessionState),
}

impl Default for CaptureSessionVariant {
    fn default() -> Self {
        Self::LiveScreenshot(LiveScreenshotSessionState::default())
    }
}

impl CaptureSessionVariant {
    #[inline]
    pub fn new_live_screenshot() -> Self {
        Self::LiveScreenshot(LiveScreenshotSessionState::default())
    }

    #[inline]
    pub fn new_record_region(setup: CaptureRecordSetupModel) -> Self {
        Self::RecordRegion(RecordRegionSessionState {
            selection_rect: setup.region,
            setup,
            ..Default::default()
        })
    }

    #[inline]
    pub fn new_modeless_pin_edit(pin_id: u64, base_w: i32, base_h: i32) -> Self {
        let rc = RectI::from_xywh(0, 0, base_w.max(0), base_h.max(0));
        Self::ModelessPinEdit(ModelessPinEditSessionState {
            pin_id,
            base_image_size: (base_w.max(0), base_h.max(0)),
            selection_rect: rc,
            expanded_canvas_rect: rc,
            ..Default::default()
        })
    }

    #[inline]
    pub fn new_history_recall(history_index: i32, total_entries: usize, entry_id: u64) -> Self {
        Self::HistoryRecall(HistoryRecallSessionState {
            history_index,
            total_entries,
            entry_id,
            ..Default::default()
        })
    }

    #[inline]
    pub const fn is_live_screenshot(&self) -> bool {
        matches!(self, Self::LiveScreenshot(_))
    }

    #[inline]
    pub const fn is_record_region(&self) -> bool {
        matches!(self, Self::RecordRegion(_))
    }

    #[inline]
    pub const fn is_modeless_pin_edit(&self) -> bool {
        matches!(self, Self::ModelessPinEdit(_))
    }

    #[inline]
    pub const fn is_history_recall(&self) -> bool {
        matches!(self, Self::HistoryRecall(_))
    }

    /// 映射到覆写层模式标签（当 `long_canvas_active` 为真且为 `LiveScreenshot` 时呈现 `LongImage`）。
    #[inline]
    pub const fn overlay_mode_kind(&self, long_canvas_active: bool) -> OverlayModeKind {
        match self {
            Self::LiveScreenshot(_) if long_canvas_active => OverlayModeKind::LongImage,
            Self::LiveScreenshot(_) | Self::ModelessPinEdit(_) | Self::HistoryRecall(_) => {
                OverlayModeKind::Screenshot
            }
            Self::RecordRegion(_) => OverlayModeKind::RecordRegion,
        }
    }

    /// 是否允许正交叠加 `LongCanvasViewState`（长截图预览与 `#464` 超屏大图贴图再标注）。
    #[inline]
    pub const fn supports_long_canvas_projection(&self) -> bool {
        matches!(self, Self::LiveScreenshot(_) | Self::ModelessPinEdit(_))
    }

    #[inline]
    pub fn selection_rect(&self) -> RectI {
        match self {
            Self::LiveScreenshot(s) => s.selection_rect,
            Self::RecordRegion(s) => s.selection_rect,
            Self::ModelessPinEdit(s) => s.selection_rect,
            Self::HistoryRecall(s) => s.selection_rect,
        }
    }

    #[inline]
    pub fn lifecycle(&self) -> OverlayLifecycleState {
        match self {
            Self::LiveScreenshot(s) => s.lifecycle,
            Self::RecordRegion(s) => s.lifecycle,
            Self::ModelessPinEdit(_) | Self::HistoryRecall(_) => OverlayLifecycleState::Selected,
        }
    }
}

/// 正交可叠加视口投影层（独立于 `CaptureSessionVariant` 4 态互斥）：
/// - 叠加在 `LiveScreenshot` 上：承载长截图滚动拼接预览画布；
/// - 叠加在 `ModelessPinEdit` 上：守护 `#464` 超屏大图贴图再标注的平移/缩放视口。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LongCanvasViewState {
    pub active: bool,
    pub canvas_width: i32,
    pub canvas_height: i32,
    pub viewport_offset_x: f32,
    pub viewport_offset_y: f32,
    pub zoom_scale: f32,
    pub stitched_scroll_height: i32,
    pub is_scroll_capturing: bool,
    pub source_pin_id: Option<u64>,
}

impl Default for LongCanvasViewState {
    fn default() -> Self {
        Self {
            active: false,
            canvas_width: 0,
            canvas_height: 0,
            viewport_offset_x: 0.0,
            viewport_offset_y: 0.0,
            zoom_scale: 1.0,
            stitched_scroll_height: 0,
            is_scroll_capturing: false,
            source_pin_id: None,
        }
    }
}

impl LongCanvasViewState {
    pub const MIN_ZOOM: f32 = 0.1;
    pub const MAX_ZOOM: f32 = 8.0;

    /// 激活正交长画布视口投影（仅在 `LiveScreenshot` 或 `ModelessPinEdit` 会话中允许激活）。
    pub fn try_activate_for_session(
        &mut self,
        session: &CaptureSessionVariant,
        canvas_w: i32,
        canvas_h: i32,
    ) -> bool {
        if !session.supports_long_canvas_projection() || canvas_w <= 0 || canvas_h <= 0 {
            return false;
        }
        self.active = true;
        self.canvas_width = canvas_w;
        self.canvas_height = canvas_h;
        self.stitched_scroll_height = canvas_h;
        self.zoom_scale = 1.0;
        self.viewport_offset_x = 0.0;
        self.viewport_offset_y = 0.0;
        self.source_pin_id = match session {
            CaptureSessionVariant::ModelessPinEdit(pin) => Some(pin.pin_id),
            _ => None,
        };
        true
    }

    pub fn deactivate(&mut self) {
        *self = Self::default();
    }

    pub fn set_zoom(&mut self, next_scale: f32) {
        if next_scale.is_finite() {
            self.zoom_scale = next_scale.clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        }
    }

    pub fn pan_clamped(&mut self, dx: f32, dy: f32, viewport_w: f32, viewport_h: f32) {
        if !self.active || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let scaled_w = (self.canvas_width.max(0) as f32) * self.zoom_scale;
        let scaled_h = (self.canvas_height.max(0) as f32) * self.zoom_scale;
        let max_x = (scaled_w - viewport_w.max(0.0)).max(0.0);
        let max_y = (scaled_h - viewport_h.max(0.0)).max(0.0);
        self.viewport_offset_x = (self.viewport_offset_x + dx).clamp(0.0, max_x);
        self.viewport_offset_y = (self.viewport_offset_y + dy).clamp(0.0, max_y);
    }
}

/// 录屏与截图剪贴板/保存 Toast 交付策略（剥离非状态 I/O 逻辑至纯领域模型）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureDeliveryPolicy {
    pub copy_screenshot_to_clipboard: bool,
    pub copy_recording_file_to_clipboard: bool,
    pub auto_save_screenshot: bool,
    pub auto_save_recording: bool,
    pub screenshot_save_dir: String,
    pub recording_save_dir: String,
    pub show_saved_toast: bool,
    pub play_shutter_sound: bool,
    pub close_overlay_on_commit: bool,
}

impl Default for CaptureDeliveryPolicy {
    fn default() -> Self {
        Self {
            copy_screenshot_to_clipboard: true,
            copy_recording_file_to_clipboard: true,
            auto_save_screenshot: false,
            auto_save_recording: true,
            screenshot_save_dir: String::new(),
            recording_save_dir: String::new(),
            show_saved_toast: true,
            play_shutter_sound: false,
            close_overlay_on_commit: true,
        }
    }
}

/// 录屏交付执行计划。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordingDeliveryPlan {
    pub write_file_drop_to_clipboard: bool,
    pub show_toast: bool,
    pub toast_summary: String,
}

impl CaptureDeliveryPolicy {
    /// 纯策略计算：生成录屏保存完成后的剪贴板与 Toast 交付计划（零阻塞 Win32 调用）。
    pub fn build_recording_delivery_plan(
        &self,
        file_name: &str,
        duration_secs: u64,
        file_size_bytes: u64,
    ) -> RecordingDeliveryPlan {
        let kb = (file_size_bytes / 1024).max(1);
        let size_text = if kb >= 1024 {
            format!("{:.1} MB", kb as f64 / 1024.0)
        } else {
            format!("{kb} KB")
        };
        let suffix = if self.copy_recording_file_to_clipboard {
            " | clipboard_ready"
        } else {
            ""
        };
        RecordingDeliveryPlan {
            write_file_drop_to_clipboard: self.copy_recording_file_to_clipboard,
            show_toast: self.show_saved_toast,
            toast_summary: format!("{file_name} ({duration_secs}s, {size_text}{suffix})"),
        }
    }
}

/// 录屏取景选项与目标/音麦控制模型（剥离出 `CaptureState`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureRecordSetupModel {
    pub target_kind: RecordTargetKind,
    pub target_window_hwnd: Option<isize>,
    pub target_monitor_id: String,
    pub target_title: String,
    pub region: RectI,
    pub fps: u32,
    pub bitrate_kbps: u32,
    pub capture_system_audio: bool,
    pub capture_microphone: bool,
    pub mute_system_audio: bool,
    pub mute_microphone: bool,
    pub show_cursor: bool,
    pub show_click_highlight: bool,
    pub format_ext: String,
}

impl Default for CaptureRecordSetupModel {
    fn default() -> Self {
        Self {
            target_kind: RecordTargetKind::Region,
            target_window_hwnd: None,
            target_monitor_id: String::new(),
            target_title: String::new(),
            region: RectI::default(),
            fps: 60,
            bitrate_kbps: 12_000,
            capture_system_audio: true,
            capture_microphone: false,
            mute_system_audio: false,
            mute_microphone: false,
            show_cursor: true,
            show_click_highlight: false,
            format_ext: "mp4".to_string(),
        }
    }
}

impl CaptureRecordSetupModel {
    pub fn select_region(&mut self, region: RectI, virtual_bounds: RectI) {
        self.target_kind = RecordTargetKind::Region;
        self.target_window_hwnd = None;
        self.region = RectI::new(
            region.left.max(virtual_bounds.left),
            region.top.max(virtual_bounds.top),
            region.right.min(virtual_bounds.right),
            region.bottom.min(virtual_bounds.bottom),
        );
    }

    pub fn select_window(&mut self, hwnd: isize, title: impl Into<String>, bounds: RectI) {
        self.target_kind = RecordTargetKind::Window;
        self.target_window_hwnd = Some(hwnd);
        self.target_title = title.into();
        self.region = bounds;
    }

    pub fn toggle_mute_system_audio(&mut self) -> bool {
        self.mute_system_audio = !self.mute_system_audio;
        self.mute_system_audio
    }

    pub fn toggle_mute_microphone(&mut self) -> bool {
        self.mute_microphone = !self.mute_microphone;
        self.mute_microphone
    }
}

/// 截屏覆盖层聚合状态机容器（4 态互斥会话 + 正交长画布投影 + 独立策略/录屏模型）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaptureSessionController {
    pub session: CaptureSessionVariant,
    pub long_canvas: LongCanvasViewState,
    pub delivery_policy: CaptureDeliveryPolicy,
    pub record_setup: CaptureRecordSetupModel,
}

impl CaptureSessionController {
    pub fn new() -> Self {
        Self::default()
    }

    /// 切换至实时冻屏截图（重置不兼容的长画布或复用显式关闭）。
    pub fn switch_to_live_screenshot(&mut self) {
        self.long_canvas.deactivate();
        self.session = CaptureSessionVariant::new_live_screenshot();
    }

    /// 切换至录屏取景（强制退出任何长画布投影，编译器与运行时双保险互斥）。
    pub fn switch_to_record_region(&mut self) {
        self.long_canvas.deactivate();
        self.session = CaptureSessionVariant::new_record_region(self.record_setup.clone());
    }

    /// 切换至 `#464` 非模态贴图再标注（仅当超屏大图需要正交视口投影时可激活 `LongCanvasViewState`）。
    pub fn switch_to_modeless_pin_edit(&mut self, pin_id: u64, base_w: i32, base_h: i32) {
        self.long_canvas.deactivate();
        self.session = CaptureSessionVariant::new_modeless_pin_edit(pin_id, base_w, base_h);
    }

    /// 切换至历史回溯活画布（强制关闭长画布投影）。
    pub fn switch_to_history_recall(&mut self, index: i32, total: usize, entry_id: u64) {
        self.long_canvas.deactivate();
        self.session = CaptureSessionVariant::new_history_recall(index, total, entry_id);
    }

    /// 正交激活长画布视口投影（仅在 `LiveScreenshot` 或 `ModelessPinEdit` 下有效）。
    pub fn activate_long_canvas(&mut self, canvas_w: i32, canvas_h: i32) -> bool {
        self.long_canvas
            .try_activate_for_session(&self.session, canvas_w, canvas_h)
    }

    /// 投影生成供 `dirty_bounds` 脏区包络与拖拽静帧缓存使用的 `CaptureOverlaySceneState`。
    pub fn build_scene_state_snapshot(
        &self,
        dpi_scale: f32,
        current_cursor: (i32, i32),
        active_popups: ActivePopupOverlayState,
        primary_toolbar_rect: RectF,
    ) -> CaptureOverlaySceneState {
        let sel = self.session.selection_rect();
        let (is_dragging_toolbar, dragging, corner_radius, beauty_shell, show_crosshair) =
            match &self.session {
                CaptureSessionVariant::LiveScreenshot(s) => (
                    s.dragging_toolbar,
                    s.dragging_selection,
                    s.corner_radius,
                    s.beauty_shell,
                    s.show_crosshair,
                ),
                CaptureSessionVariant::RecordRegion(s) => (
                    s.dragging_toolbar,
                    s.dragging_selection,
                    0.0,
                    BeautyShellFingerprint::default(),
                    false,
                ),
                CaptureSessionVariant::ModelessPinEdit(s) => (
                    s.dragging_toolbar,
                    s.adjusting_selection,
                    s.corner_radius,
                    BeautyShellFingerprint::default(),
                    false,
                ),
                CaptureSessionVariant::HistoryRecall(s) => (
                    s.dragging_toolbar,
                    false,
                    0.0,
                    BeautyShellFingerprint::default(),
                    false,
                ),
            };
        let history_index = match &self.session {
            CaptureSessionVariant::HistoryRecall(h) => h.history_index,
            _ => -1,
        };
        CaptureOverlaySceneState {
            lifecycle: self.session.lifecycle(),
            mode: self.session.overlay_mode_kind(self.long_canvas.active),
            dpi_scale,
            show_crosshair,
            current_cursor,
            drag_start: (sel.left, sel.top),
            drag_end: (sel.right, sel.bottom),
            dragging,
            is_dragging_toolbar,
            has_custom_toolbar_pos: matches!(
                &self.session,
                CaptureSessionVariant::LiveScreenshot(s) if s.has_custom_toolbar_pos
            ),
            custom_toolbar_origin: match &self.session {
                CaptureSessionVariant::LiveScreenshot(s) => s.custom_toolbar_origin,
                _ => PointF::default(),
            },
            corner_radius,
            beauty_shell,
            primary_toolbar_rect,
            active_popups,
            is_long_image_mode: self.long_canvas.active && self.session.is_live_screenshot(),
            collage_active: false,
            modeless_pin_edit: self.session.is_modeless_pin_edit(),
            history_mode: self.session.is_history_recall(),
            history_index,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dirty_bounds::can_use_toolbar_drag_scene_cache_for_state;

    #[test]
    fn session_variant_enforces_four_way_mutual_exclusion() {
        let mut ctrl = CaptureSessionController::new();
        assert!(ctrl.session.is_live_screenshot());
        assert!(!ctrl.session.is_record_region());
        assert!(!ctrl.session.is_modeless_pin_edit());
        assert!(!ctrl.session.is_history_recall());

        // 切到录屏：LiveScreenshot 自动消失，且激活长画布被拒绝
        ctrl.switch_to_record_region();
        assert!(ctrl.session.is_record_region());
        assert!(!ctrl.session.is_live_screenshot());
        assert!(!ctrl.activate_long_canvas(1920, 4000));
        assert!(!ctrl.long_canvas.active);

        // 切到历史回溯：同样拒绝叠加长画布，并在场景快照中正确投影 history_mode=true
        ctrl.switch_to_history_recall(2, 10, 42);
        assert!(ctrl.session.is_history_recall());
        assert!(!ctrl.activate_long_canvas(1920, 4000));
        let scene = ctrl.build_scene_state_snapshot(
            1.0,
            (100, 100),
            ActivePopupOverlayState::default(),
            RectF::default(),
        );
        assert!(scene.history_mode);
        assert!(!scene.modeless_pin_edit);
        assert_eq!(scene.history_index, 2);
    }

    #[test]
    fn long_canvas_projects_orthogonally_on_live_screenshot_and_issue_464_pin_edit() {
        let mut ctrl = CaptureSessionController::new();
        // 1. LiveScreenshot + LongCanvas -> 长截图滚动预览
        assert!(ctrl.activate_long_canvas(1200, 4800));
        assert!(ctrl.long_canvas.active);
        assert_eq!(
            ctrl.session.overlay_mode_kind(ctrl.long_canvas.active),
            OverlayModeKind::LongImage
        );
        ctrl.long_canvas.set_zoom(1.5);
        ctrl.long_canvas.pan_clamped(200.0, 1000.0, 1000.0, 800.0);
        assert!((ctrl.long_canvas.viewport_offset_x - 200.0).abs() < 1e-3);
        assert!((ctrl.long_canvas.viewport_offset_y - 1000.0).abs() < 1e-3);

        // 2. #464 超屏大图非模态贴图再标注 + LongCanvas 正交叠加（绝不进 4 态互斥）
        ctrl.switch_to_modeless_pin_edit(777, 3840, 2400);
        assert!(ctrl.session.is_modeless_pin_edit());
        assert!(!ctrl.long_canvas.active);
        assert!(ctrl.activate_long_canvas(3840, 2400));
        assert_eq!(ctrl.long_canvas.source_pin_id, Some(777));
        let scene = ctrl.build_scene_state_snapshot(
            1.5,
            (500, 500),
            ActivePopupOverlayState::default(),
            RectF::new(100.0, 200.0, 500.0, 244.0),
        );
        assert!(scene.modeless_pin_edit);
        // modeless_pin_edit 模式下禁用截屏静帧预烘焙快路径
        assert!(!can_use_toolbar_drag_scene_cache_for_state(&scene));
    }

    #[test]
    fn delivery_policy_and_record_setup_model_work_independently() {
        let mut policy = CaptureDeliveryPolicy::default();
        let plan1 = policy.build_recording_delivery_plan("demo.mp4", 12, 2 * 1024 * 1024);
        assert!(plan1.write_file_drop_to_clipboard);
        assert!(plan1.show_toast);
        assert!(plan1.toast_summary.contains("2.0 MB"));
        assert!(plan1.toast_summary.contains("clipboard_ready"));

        policy.copy_recording_file_to_clipboard = false;
        let plan2 = policy.build_recording_delivery_plan("clip.mp4", 5, 512 * 1024);
        assert!(!plan2.write_file_drop_to_clipboard);
        assert!(!plan2.toast_summary.contains("clipboard_ready"));

        let mut setup = CaptureRecordSetupModel::default();
        let vbounds = RectI::new(-1920, 0, 2560, 1440);
        setup.select_region(RectI::new(-2500, -100, 400, 800), vbounds);
        assert_eq!(setup.region, RectI::new(-1920, 0, 400, 800));
        assert!(setup.toggle_mute_system_audio());
        assert!(setup.toggle_mute_microphone());
        setup.select_window(0xBEEF, "Editor", RectI::new(100, 100, 900, 700));
        assert_eq!(setup.target_kind, RecordTargetKind::Window);
        assert_eq!(setup.target_window_hwnd, Some(0xBEEF));
    }
}
