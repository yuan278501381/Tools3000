// ─────────────────────────────────────────────────────────────────────────────
// capture/capture_overlay.rs — 多屏截屏/标注覆盖层统一宿主 (`CaptureOverlayMultiMonitor`)
//
// 集成：
//   - t3k-screen-selector: 4 态互斥 / LivePassthrough <-> FrozenFrame 软联动;
//   - t3k-capture-grab: CaptureSessionController (4 态 CaptureSessionVariant) +
//     正交 LongCanvasViewState + MultiMonitorOverlayHost + PointerCoalescer +
//     WindowElementDetector + #501/#554 焦点自愈与脏区 SSOT;
//   - t3k-capture-markup: CaptureToolbarState + 9 分支 ActiveCapturePopup +
//     MarkupDocument (有界 Undo/Redo 栈) + MarkupRasterizer + BeautyShell + Watermark;
//   - 统一渲染管线：SurfacePresenterKind (DComp FLIP_SEQUENTIAL <-> Layered 回退)。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use t3k_capture_grab::{
    AspectRatioPreset, CaptureFrameVisualBounds, CaptureNormalizedModifiers,
    CaptureOverlayRendererPreference, CaptureOverlaySceneState, CaptureSessionController,
    CaptureSessionVariant, CaptureViewportDirtyPlan, CursorVelocityTracker,
    DetectedElementCandidate, DetectionOscillationFilter, HdrDisplayInfo, HitArea,
    ModalFocusRecoveryContext, MultiMonitorOverlayHost, OverlayLifecycleState,
    PointerCoalesceDecision, PointerCoalescer, SelectionSpringAnimator, ToolbarDragSceneCache,
    WindowElementDetector, build_capture_monitor_viewports, evaluate_core_capture_shortcut,
    should_reclaim_modal_focus_on_deactivate,
};
use t3k_capture_markup::{
    ActiveCapturePopup, BeautyShellOptions, CaptureToolbarState, MarkupDocument, MarkupElement,
    MarkupPreferences, MarkupRasterizer, MarkupTool, WatermarkConfig, WatermarkContext,
};
use t3k_graphics::first_run_guide::CaptureFirstRunGuideState;
use t3k_graphics::{ImageBuf, MonitorWorkArea, RectF, RectI};
use t3k_screen_selector::{
    ScreenRect, SelectorCaptureMode, SelectorClientRole, SelectorFeatureFlags,
    SelectorSessionState,
};
use windows::Win32::Foundation::HWND;

use crate::capture::inplace_translate_flow::{TextReplaceSessionState, TranslateSessionState};
use crate::dcomp_presenter::DCompPresenter;
use crate::surface_host::{
    SurfacePresenterKind, compute_overlay_dirty_plan_ssot, mark_window_hidden,
    mark_window_visible,
};
use crate::theme_sync::{OverlayThemeHub, apply_overlay_rounded_corners};

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 实时内联文本编辑会话状态（供 `markup_d2d::draw_active_inline_text_editor_d2d` 与输入路由共享）。
#[derive(Debug, Clone, Default)]
pub struct InlineTextEditState {
    pub element_id: u64,
    pub caret_pos: usize,
    pub sel_range: Option<(usize, usize)>,
    pub blink_start_ms: u64,
}

/// 尺寸 HUD 原地行内编辑状态（双击尺寸胶囊或点击「自定义尺寸」激活，支持输入 `W x H`）。
#[derive(Debug, Clone, Default)]
pub struct SizeInlineEditState {
    pub active: bool,
    pub width_buf: String,
    pub height_buf: String,
    pub editing_height: bool,
    pub replace_on_first_digit: bool,
    pub last_input_ms: u64,
}

impl SizeInlineEditState {
    pub fn begin(&mut self, cur_w: i32, cur_h: i32, now_ms: u64) {
        self.active = true;
        self.width_buf = cur_w.max(1).to_string();
        self.height_buf = cur_h.max(1).to_string();
        self.editing_height = false;
        self.replace_on_first_digit = true;
        self.last_input_ms = now_ms;
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 独立无贴图 Sidecar 重标注会话元数据（剪贴板/文件重新标注，绝不在桌面建幽灵贴图）。
#[derive(Debug, Clone, Default)]
pub struct StandaloneSidecarSessionMeta {
    pub source_image_path: PathBuf,
    pub sidecar_dir: PathBuf,
    pub base_group_key: String,
    pub source_clipboard_id: Option<u64>,
    pub replace_same_base: bool,
}

/// 长截图 / 拼图工作台独立标注会话元数据（彻底隔离于贴图 `pin_id`）。
#[derive(Debug, Clone)]
pub struct StandaloneImageSessionMeta {
    pub source_kind: crate::capture::scroll_overlay::StandaloneEditSourceKind,
    pub source_app: String,
    pub window_title: String,
    pub export_format: String,
    pub export_quality: u8,
    pub filename_template: String,
    pub save_dir: Option<PathBuf>,
    pub frame_count: usize,
}

impl Default for StandaloneImageSessionMeta {
    fn default() -> Self {
        Self {
            source_kind: crate::capture::scroll_overlay::StandaloneEditSourceKind::CollageWorkbench,
            source_app: "Tools3000".to_string(),
            window_title: "Collage".to_string(),
            export_format: "png".to_string(),
            export_quality: 92,
            filename_template: String::new(),
            save_dir: None,
            frame_count: 1,
        }
    }
}

/// 强类型非模态编辑会话目标枚举（物理隔离于 `pin_id`，彻底消灭 `pin_id = 0` 错判）。
#[derive(Debug, Clone, Default)]
pub enum ModelessEditTarget {
    #[default]
    None,
    Pin(u64),
    StandaloneSidecar(StandaloneSidecarSessionMeta),
    StandaloneImage(StandaloneImageSessionMeta),
}

impl ModelessEditTarget {
    #[inline]
    pub const fn is_modeless(&self) -> bool {
        !matches!(self, Self::None)
    }

    #[inline]
    pub const fn pin_id(&self) -> Option<u64> {
        match self {
            Self::Pin(id) if *id != 0 => Some(*id),
            _ => None,
        }
    }
}

/// `#501/#464/#554` 统一多屏截屏取景与矢量标注覆盖层宿主状态机。
pub struct CaptureOverlayMultiMonitor {
    pub selector: SelectorSessionState,
    pub controller: CaptureSessionController,
    pub mm_host: MultiMonitorOverlayHost,
    pub detector: WindowElementDetector,
    pub spring_animator: SelectionSpringAnimator,
    pub velocity_tracker: CursorVelocityTracker,
    pub oscillation_filter: DetectionOscillationFilter,
    pub pointer_coalescer: PointerCoalescer,
    pub drag_cache: ToolbarDragSceneCache,
    pub toolbar: CaptureToolbarState,
    pub active_popup: ActiveCapturePopup,
    pub preferences: MarkupPreferences,
    pub runtime_prefs: crate::capture::live_window::prefs_io::CaptureRuntimePrefs,
    pub prefs_dirty: bool,
    /// 最近一次偏好标脏的时间戳（ms，用于 150ms 防抖异步原子落盘，D-08）。
    pub prefs_dirty_since_ms: u64,
    pub rasterizer: MarkupRasterizer,
    pub presenter_kind: SurfacePresenterKind,
    pub frozen_canvas: Option<Arc<ImageBuf>>,
    pub scene: CaptureOverlaySceneState,
    pub visual_bounds: CaptureFrameVisualBounds,
    pub canvas_size: (i32, i32),
    pub virtual_bounds: RectI,
    pub monitor_works: Vec<MonitorWorkArea>,
    pub monitor_topology: Option<crate::capture::live_window::screen_grab::MonitorTopologySnapshot>,
    pub hdr_displays: Vec<HdrDisplayInfo>,
    pub active_tool: Option<MarkupTool>,
    pub watermark_enabled: bool,
    pub watermark_config: WatermarkConfig,
    pub watermark_context: WatermarkContext,
    pub beauty_shell: BeautyShellOptions,
    pub document: MarkupDocument,
    pub selected_element_id: Option<u64>,
    pub inline_text_edit: Option<InlineTextEditState>,
    pub translate_session: Option<TranslateSessionState>,
    pub text_replace_session: Option<TextReplaceSessionState>,
    pub aspect_ratio: AspectRatioPreset,
    pub size_unit_dp: bool,
    pub show_pos_in_hud: bool,
    pub show_unit_in_hud: bool,
    pub hovered_handle: HitArea,
    pub snap_hierarchy_depth: usize,
    pub element_candidates: Vec<DetectedElementCandidate>,
    pub hovered_snap_rect: Option<RectI>,
    pub cursor_pos: (i32, i32),
    pub loupe_color_format: usize,
    pub loupe_toast_text: String,
    pub loupe_toast_until_ms: u64,
    pub hierarchy_badge_text: String,
    pub hierarchy_badge_until_ms: u64,
    pub qr_chip_results: Vec<String>,
    pub qr_chip_active_idx: usize,
    pub toolbar_order: Vec<String>,
    pub toolbar_hidden: Vec<String>,
    pub modeless_target: ModelessEditTarget,
    pub modeless_base_rect: Option<RectI>,
    /// 选定态调整手柄/拖移选区主体标志（与初次拉框 `scene.dragging` 物理隔离，彻底杜绝选定态误弹 Loupe）。
    pub is_adjusting_selection: bool,
    /// 独立 1:1 长画布滚卷状态。
    pub is_long_canvas_session: bool,
    pub long_canvas_scroll_y: f32,
    pub long_canvas_zoom: f32,
    /// 历史截图活画布穿梭态（无 Shift `/` 进入，`,` / `.` 翻页）。
    pub history_recall_active: bool,
    pub history_recall_index: usize,
    pub history_total_count: usize,
    pub live_frozen_backup: Option<Arc<ImageBuf>>,
    pub live_selection_backup: Option<RectI>,
    /// 首次截图顶部微晶引导胶囊状态。
    pub first_run_guide: CaptureFirstRunGuideState,
    /// 启动截屏前记录的原前台窗口句柄（退出后安全归还焦点）。
    pub prev_foreground_hwnd: usize,
    pub record_scope_idx: usize,
    pub record_format_idx: usize,
    pub record_preferred_video_format_idx: usize,
    pub record_fps: u32,
    pub record_bitrate_mbps: u32,
    pub record_studio_mode: bool,
    /// 全局默认 `/recording/studioMode` 真值镜像（供「更多设置 -> 记住默认录后模式」勾选展示）。
    pub record_default_studio_mode: bool,
    /// `#565` 单次关闭演播室前保存的运镜模式（0=关, 1=2D, 2=3D），重新开启时无损恢复。
    pub record_saved_zoom_effect_mode: i32,
    pub record_show_click_effects: bool,
    pub record_zoom_effect_mode: i32,
    pub record_include_keycast: bool,
    pub record_mic: bool,
    pub record_sys: bool,
    pub record_sys_device_id: String,
    pub record_countdown_sec: u32,
    pub record_hide_desktop_icons: bool,
    pub record_hide_taskbar: bool,
    pub record_typing_auto_zoom: bool,
    pub record_voice_enhance: bool,
    pub record_target_app_audio_only: bool,
    pub record_copy_to_clipboard: bool,
    pub record_target_window_hwnd: usize,
    pub record_mic_device_id: String,
    pub record_mic_device_label: String,
    pub dropdown_scroll_offset: usize,
    /// `ToolbarCustomizer` 当前模式：`true` = 2 列「更多工具」快捷面板，`false` = 3 列分组自定义面板。
    pub customizer_more_mode: bool,
    /// `DropdownMenu` 当前展开的级联二级子菜单父项索引。
    pub dropdown_active_parent_idx: Option<usize>,
    /// 当前活跃弹出层的精确触发按钮锚点矩形（SSOT，禁止退化为整条工具栏居中）。
    pub popup_anchor_rect: RectF,
    /// 锁定的主工具栏防跳动锚点 `(x, y, secondary_below)`，开关工具栏 0px 位移。
    pub locked_toolbar_anchor: Option<(f32, f32, bool)>,
    /// 侧边栏「全屏/还原」圆钮切换前的历史选区备份。
    pub saved_selection_before_invert: Option<RectI>,
    /// 尺寸 HUD 原地精确尺寸输入状态。
    pub size_inline_edit: SizeInlineEditState,
    /// 悬停预览美化外壳前的原配置快照（取消或移出弹窗时无损恢复）。
    pub beauty_preview_backup: Option<BeautyShellOptions>,
    /// 工具栏悬停自动展开 + 安全走廊状态机。
    pub hover_menu: crate::capture::live_window::hover_menu::HoverMenuState,
    /// 截图阶段多区拼图连续捕获状态（1:1 对照 `main:CaptureCollage`）。
    pub collage: crate::capture::live_window::collage_capture::CaptureCollageState,
    pub active: bool,
    pub hwnd_raw: usize,
}

impl Default for CaptureOverlayMultiMonitor {
    fn default() -> Self {
        let virtual_rect = RectI::new(0, 0, 1920, 1080);
        let plan = build_capture_monitor_viewports(
            virtual_rect,
            &[virtual_rect],
            (960, 540),
            &[1.0],
            true,
        );
        let dcomp_ok = DCompPresenter::should_prefer_dcomp();
        Self {
            selector: SelectorSessionState::new_idle(
                ScreenRect::new(0, 0, 1920, 1080),
                SelectorFeatureFlags::default(),
            ),
            controller: CaptureSessionController::new(),
            mm_host: MultiMonitorOverlayHost::new(
                plan,
                CaptureOverlayRendererPreference::Auto,
                dcomp_ok,
                false,
            ),
            detector: WindowElementDetector::default(),
            spring_animator: SelectionSpringAnimator::default(),
            velocity_tracker: CursorVelocityTracker::default(),
            oscillation_filter: DetectionOscillationFilter::default(),
            pointer_coalescer: PointerCoalescer::new(60),
            drag_cache: ToolbarDragSceneCache::default(),
            toolbar: CaptureToolbarState::default(),
            active_popup: ActiveCapturePopup::None,
            preferences: MarkupPreferences::default(),
            runtime_prefs: crate::capture::live_window::prefs_io::CaptureRuntimePrefs::default(),
            prefs_dirty: false,
            prefs_dirty_since_ms: 0,
            rasterizer: MarkupRasterizer,
            presenter_kind: if dcomp_ok {
                SurfacePresenterKind::DirectComposition
            } else {
                SurfacePresenterKind::LayeredFallback
            },
            frozen_canvas: None,
            scene: CaptureOverlaySceneState::default(),
            visual_bounds: CaptureFrameVisualBounds::default(),
            canvas_size: (1920, 1080),
            virtual_bounds: virtual_rect,
            monitor_works: vec![MonitorWorkArea::new(
                RectF::new(0.0, 0.0, 1920.0, 1040.0),
                1.0,
            )],
            monitor_topology: None,
            hdr_displays: Vec::new(),
            active_tool: None,
            watermark_enabled: false,
            watermark_config: WatermarkConfig::default(),
            watermark_context: WatermarkContext::default(),
            beauty_shell: BeautyShellOptions::default(),
            document: MarkupDocument::new(),
            selected_element_id: None,
            inline_text_edit: None,
            translate_session: None,
            text_replace_session: None,
            aspect_ratio: AspectRatioPreset::Free,
            size_unit_dp: false,
            show_pos_in_hud: true,
            show_unit_in_hud: true,
            hovered_handle: HitArea::None,
            snap_hierarchy_depth: 0,
            element_candidates: Vec::new(),
            hovered_snap_rect: None,
            cursor_pos: (0, 0),
            loupe_color_format: 0,
            loupe_toast_text: String::new(),
            loupe_toast_until_ms: 0,
            hierarchy_badge_text: String::new(),
            hierarchy_badge_until_ms: 0,
            qr_chip_results: Vec::new(),
            qr_chip_active_idx: 0,
            toolbar_order: Vec::new(),
            toolbar_hidden: Vec::new(),
            modeless_target: ModelessEditTarget::None,
            modeless_base_rect: None,
            is_adjusting_selection: false,
            is_long_canvas_session: false,
            long_canvas_scroll_y: 0.0,
            long_canvas_zoom: 1.0,
            history_recall_active: false,
            history_recall_index: 0,
            history_total_count: 0,
            live_frozen_backup: None,
            live_selection_backup: None,
            first_run_guide: CaptureFirstRunGuideState::default(),
            prev_foreground_hwnd: 0,
            record_scope_idx: 0,
            record_format_idx: 0,
            record_preferred_video_format_idx: 0,
            record_fps: 30,
            record_bitrate_mbps: 8,
            record_studio_mode: true,
            record_default_studio_mode: true,
            record_saved_zoom_effect_mode: 1,
            record_show_click_effects: false,
            record_zoom_effect_mode: 1,
            record_include_keycast: true,
            record_mic: false,
            record_sys: true,
            record_sys_device_id: String::new(),
            record_countdown_sec: 3,
            record_hide_desktop_icons: false,
            record_hide_taskbar: false,
            record_typing_auto_zoom: false,
            record_voice_enhance: true,
            record_target_app_audio_only: false,
            record_copy_to_clipboard: true,
            record_target_window_hwnd: 0,
            record_mic_device_id: String::new(),
            record_mic_device_label: String::new(),
            dropdown_scroll_offset: 0,
            customizer_more_mode: false,
            dropdown_active_parent_idx: None,
            popup_anchor_rect: RectF::default(),
            locked_toolbar_anchor: None,
            saved_selection_before_invert: None,
            size_inline_edit: SizeInlineEditState::default(),
            beauty_preview_backup: None,
            hover_menu: crate::capture::live_window::hover_menu::HoverMenuState::default(),
            collage: crate::capture::live_window::collage_capture::CaptureCollageState::default(),
            active: false,
            hwnd_raw: 0,
        }
    }
}

impl CaptureOverlayMultiMonitor {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<CaptureOverlayMultiMonitor>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(CaptureOverlayMultiMonitor::default()))
    }

    /// `#565` 根据全局默认配置初始化本次录屏会话的演播室开关与运镜模式（GIF 格式自动关闭）。
    pub fn init_studio_session_from_defaults(
        &mut self,
        default_studio_mode: bool,
        default_auto_zoom: bool,
        default_zoom_mode: i32,
    ) {
        let clamped_zoom = default_zoom_mode.clamp(0, 2);
        let eff_zoom = if default_auto_zoom { clamped_zoom } else { 0 };
        self.record_default_studio_mode = default_studio_mode;
        self.record_saved_zoom_effect_mode = if eff_zoom > 0 { eff_zoom } else { clamped_zoom.max(1) };
        if self.record_format_idx == 3 {
            // GIF 格式自动禁用演播室
            self.record_studio_mode = false;
            self.record_zoom_effect_mode = 0;
        } else {
            self.record_studio_mode = default_studio_mode;
            self.record_zoom_effect_mode = if default_studio_mode { eff_zoom } else { 0 };
        }
    }

    /// `#565` 单次会话切换准备栏演播室开关：
    /// - GIF 格式自动禁用，拒绝点亮；
    /// - 关闭时记住 `record_saved_zoom_effect_mode` 并将本次 `record_zoom_effect_mode = 0`；
    /// - 重新点亮时无损恢复 `record_saved_zoom_effect_mode`；
    /// - **严禁写盘修改全局 `/recording/studioMode`**。
    pub fn toggle_session_studio_mode(&mut self) -> bool {
        if self.record_format_idx == 3 {
            self.record_studio_mode = false;
            self.record_zoom_effect_mode = 0;
            return false;
        }
        if self.record_studio_mode {
            if self.record_zoom_effect_mode > 0 {
                self.record_saved_zoom_effect_mode = self.record_zoom_effect_mode;
            }
            self.record_studio_mode = false;
            self.record_zoom_effect_mode = 0;
        } else {
            self.record_studio_mode = true;
            if self.record_saved_zoom_effect_mode > 0 {
                self.record_zoom_effect_mode = self.record_saved_zoom_effect_mode;
            }
        }
        self.record_studio_mode
    }

    /// 启动截图 / 录屏取景 / 非模态贴图再编辑会话（4 态互斥收敛）。
    pub fn begin_session(
        &mut self,
        role: SelectorClientRole,
        virtual_bounds: RectI,
        monitors: &[RectI],
        dpi_scales: &[f32],
        frozen_bgra: Option<ImageBuf>,
    ) {
        let dcomp_ok = DCompPresenter::should_prefer_dcomp();
        self.presenter_kind = if dcomp_ok {
            SurfacePresenterKind::DirectComposition
        } else {
            SurfacePresenterKind::LayeredFallback
        };
        self.virtual_bounds = virtual_bounds;
        self.selector = SelectorSessionState::new_idle(
            ScreenRect::new(
                virtual_bounds.left,
                virtual_bounds.top,
                virtual_bounds.width(),
                virtual_bounds.height(),
            ),
            SelectorFeatureFlags::default(),
        );
        let _ = self.selector.begin_for_role(role);
        let plan = build_capture_monitor_viewports(
            virtual_bounds,
            monitors,
            (960, 540),
            dpi_scales,
            true,
        );
        self.mm_host = MultiMonitorOverlayHost::new(
            plan,
            CaptureOverlayRendererPreference::Auto,
            dcomp_ok,
            false,
        );
        self.monitor_works = monitors
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let s = dpi_scales.get(i).copied().unwrap_or(1.0).clamp(1.0, 5.0);
                MonitorWorkArea::new(r.to_rect_f(), s)
            })
            .collect();
        if self.monitor_works.is_empty() {
            self.monitor_works.push(MonitorWorkArea::new(
                virtual_bounds.to_rect_f(),
                dpi_scales.first().copied().unwrap_or(1.0).clamp(1.0, 5.0),
            ));
        }
        self.canvas_size = (
            virtual_bounds.width().max(1),
            virtual_bounds.height().max(1),
        );
        self.frozen_canvas = frozen_bgra.map(|img| {
            // 一次性转为 Bgra8Premul（桌面截屏 Alpha=255 等价，避免每帧 30MB CPU 预乘循环）并 Arc 零拷贝共享
            let ready = if img.format() == t3k_graphics::PixelFormat::Bgra8Premul {
                img
            } else {
                img.convert_to(t3k_graphics::PixelFormat::Bgra8Premul)
            };
            Arc::new(ready)
        });
        self.active = true;
        self.prefs_dirty = false;
        self.prefs_dirty_since_ms = 0;
        self.document = MarkupDocument::new();
        self.selected_element_id = None;
        self.inline_text_edit = None;
        self.translate_session = None;
        self.text_replace_session = None;
        self.active_tool = None;
        self.hovered_handle = HitArea::None;
        self.snap_hierarchy_depth = 0;
        self.element_candidates.clear();
        self.hovered_snap_rect = None;
        self.loupe_toast_text.clear();
        self.loupe_toast_until_ms = 0;
        self.hierarchy_badge_text.clear();
        self.hierarchy_badge_until_ms = 0;
        self.qr_chip_results.clear();
        self.qr_chip_active_idx = 0;
        self.modeless_target = ModelessEditTarget::None;
        self.modeless_base_rect = None;
        self.is_adjusting_selection = false;
        self.is_long_canvas_session = false;
        self.long_canvas_scroll_y = 0.0;
        self.long_canvas_zoom = 1.0;
        self.history_recall_active = false;
        self.history_recall_index = 0;
        self.history_total_count = 0;
        self.live_frozen_backup = None;
        self.live_selection_backup = None;
        self.spring_animator.reset();
        self.velocity_tracker.reset();
        self.oscillation_filter.reset();
        self.first_run_guide.reset();
        self.scene.modeless_pin_edit = false;
        self.scene.dpi_scale = dpi_scales.first().copied().unwrap_or(1.0).clamp(1.0, 4.0);
        self.scene.lifecycle = OverlayLifecycleState::Selecting;
        self.scene.dragging = false;
        self.scene.is_markup_tool_active = false;
        self.scene.has_custom_toolbar_pos = false;
        self.scene.is_dragging_toolbar = false;
        self.popup_anchor_rect = RectF::default();
        self.locked_toolbar_anchor = None;
        self.saved_selection_before_invert = None;
        self.size_inline_edit.reset();
        self.beauty_preview_backup = None;
        self.hover_menu.reset();
        self.collage.reset();
        self.set_active_popup(ActiveCapturePopup::None);

        match role {
            SelectorClientRole::Recording => self.controller.switch_to_record_region(),
            _ => self.controller.switch_to_live_screenshot(),
        }
        let hwnd = HWND(self.hwnd_raw as *mut _);
        let _ = apply_overlay_rounded_corners(
            hwnd,
            virtual_bounds.width(),
            virtual_bounds.height(),
            0,
        );
        mark_window_visible(
            "capture_overlay",
            hwnd,
            virtual_bounds.width().max(1),
            virtual_bounds.height().max(1),
            0,
            now_ms(),
        );
    }

    /// 当前是否处于任意非模态二次标注或独立图像编辑会话（绝不再依赖 `pin_id != 0`）。
    #[inline]
    pub fn is_modeless_session(&self) -> bool {
        self.modeless_target.is_modeless() || self.scene.modeless_pin_edit
    }

    /// `#464` 启动非模态贴图/独立图像/独立 Sidecar 二次编辑会话：
    /// 完整导入未压平 `clean_base` 与 `existing_elements`（绝不清空原矢量图层！），并按需启用 1:1 长画布滚卷视口。
    pub fn begin_modeless_edit_with_elements(
        &mut self,
        target: ModelessEditTarget,
        canvas_rect: RectI,
        clean_base: ImageBuf,
        existing_elements: Vec<MarkupElement>,
        use_long_canvas: bool,
    ) {
        // 非模态编辑窗口统一创建为 WS_EX_LAYERED + LayeredPresenter（配合复合 SetWindowRgn 透明穿透），
        // 必须与实际 CAPTURE_PRESENTER 严格对齐为 LayeredFallback，杜绝 DComp/Layered 失配。
        self.presenter_kind = SurfacePresenterKind::LayeredFallback;
        let pin_id = target.pin_id().unwrap_or(0);
        // [R-5] 必须先按真实虚拟桌面边界（含负坐标左/上副屏）初始化 selector，
        // 严禁沿用默认 (0,0,1920,1080) 导致负坐标副屏选区被截断或归零！
        let vb = if self.virtual_bounds.is_valid() {
            self.virtual_bounds
        } else {
            canvas_rect
        };
        self.selector = SelectorSessionState::new_idle(
            ScreenRect::new(vb.left, vb.top, vb.width().max(1), vb.height().max(1)),
            SelectorFeatureFlags::default(),
        );
        let _ = self.selector.begin_for_role(SelectorClientRole::Screenshot);
        self.controller
            .switch_to_modeless_pin_edit(pin_id, canvas_rect.width(), canvas_rect.height());
        let _ = self
            .controller
            .activate_long_canvas(canvas_rect.width(), canvas_rect.height());
        let _ = self.selector.set_selection_clamped(
            ScreenRect::new(
                canvas_rect.left,
                canvas_rect.top,
                canvas_rect.width(),
                canvas_rect.height(),
            ),
            4,
        );
        self.scene.drag_start = (canvas_rect.left, canvas_rect.top);
        self.scene.drag_end = (canvas_rect.right, canvas_rect.bottom);
        self.scene.modeless_pin_edit = true;
        self.modeless_target = target;
        self.modeless_base_rect = Some(canvas_rect);
        self.is_adjusting_selection = false;
        self.is_long_canvas_session = use_long_canvas;
        self.long_canvas_scroll_y = 0.0;
        self.long_canvas_zoom = 1.0;
        self.history_recall_active = false;
        self.live_frozen_backup = None;
        self.live_selection_backup = None;
        self.first_run_guide.reset();
        self.frozen_canvas = Some(Arc::new(clean_base));
        self.prefs_dirty = false;
        self.prefs_dirty_since_ms = 0;
        self.document = MarkupDocument::new();
        for mut el in existing_elements {
            el.translate(canvas_rect.left, canvas_rect.top);
            let _ = self.document.push_element(el);
        }
        self.selected_element_id = None;
        self.inline_text_edit = None;
        self.active_tool = Some(self.preferences.current_tool);
        self.active = true;
        self.scene.mode = t3k_capture_grab::OverlayModeKind::Screenshot;
        self.scene.lifecycle = OverlayLifecycleState::Selected;
        self.scene.dragging = false;
        self.scene.is_dragging_toolbar = false;
        self.scene.is_markup_tool_active = true;
        self.locked_toolbar_anchor = None;
        self.collage.reset();
        self.set_active_popup(ActiveCapturePopup::None);
        mark_window_visible(
            "capture_overlay_pin_edit",
            HWND(self.hwnd_raw as *mut _),
            canvas_rect.width().max(1),
            canvas_rect.height().max(1),
            8,
            now_ms(),
        );
    }

    /// `#464` 兼容入口：启动非模态贴图编辑会话（保留旧签名供单测直调）。
    pub fn begin_modeless_pin_edit(&mut self, pin_id: u64, canvas_rect: RectI, image: ImageBuf) {
        let target = if pin_id != 0 {
            ModelessEditTarget::Pin(pin_id)
        } else {
            ModelessEditTarget::StandaloneImage(StandaloneImageSessionMeta::default())
        };
        self.begin_modeless_edit_with_elements(target, canvas_rect, image, Vec::new(), false);
    }

    /// 软联动切换至录屏 LivePassthrough（保留当前取景框）。
    pub fn switch_to_recording_live_passthrough(&mut self) -> Result<(), String> {
        let _trans = self
            .selector
            .soft_link_switch_to_recording()
            .map_err(|e| format!("soft link switch failed: {e:?}"))?;
        self.controller.switch_to_record_region();
        self.scene.lifecycle = OverlayLifecycleState::Selected;
        self.set_active_popup(ActiveCapturePopup::None);
        Ok(())
    }

    /// 1000Hz 指针合批路由（返回是否允许重绘及当前各屏脏区裁切计划）。
    pub fn on_pointer_move(
        &mut self,
        x_screen: i32,
        y_screen: i32,
        now_ms_tick: f64,
    ) -> Option<Vec<CaptureViewportDirtyPlan>> {
        if !self.active {
            return None;
        }
        self.cursor_pos = (x_screen, y_screen);
        self.scene.current_cursor = (x_screen, y_screen);
        let dec = self
            .pointer_coalescer
            .push_pointer_sample((x_screen, y_screen), now_ms_tick, false);
        if matches!(dec, PointerCoalesceDecision::DeferTailTimer { .. }) {
            return None;
        }
        let specs: Vec<_> = self.mm_host.viewports().iter().map(|v| v.spec).collect();
        let (union, per_monitor) = compute_overlay_dirty_plan_ssot(
            &specs,
            &self.visual_bounds,
            &self.scene,
            (
                self.canvas_size.0.max(1) as f32,
                self.canvas_size.1.max(1) as f32,
            ),
            self.scene.primary_toolbar_rect,
            RectF::default(),
            self.scene.lifecycle == OverlayLifecycleState::Selected,
        );
        self.visual_bounds = union;
        Some(per_monitor)
    }

    /// 9 分支互斥子弹窗开关（同一时刻至多展开 1 项，防止菜单重叠遮挡；同步 dirty_bounds SSOT）。
    pub fn set_active_popup(&mut self, next: ActiveCapturePopup) {
        self.dropdown_scroll_offset = 0;
        self.dropdown_active_parent_idx = None;
        if !next.is_open() {
            self.popup_anchor_rect = RectF::default();
            self.hover_menu.active = false;
            self.hover_menu.target = None;
            self.hover_menu.pending_close = false;
        }
        self.toolbar.active_popup = next.clone();
        self.active_popup = next;
        self.sync_active_popups_dirty_ssot();
    }

    /// 打开弹出层并记录精确触发按钮锚点。
    pub fn set_active_popup_with_anchor(&mut self, next: ActiveCapturePopup, anchor_rect: RectF) {
        self.set_active_popup(next);
        if self.active_popup.is_open() && anchor_rect.is_valid() {
            self.popup_anchor_rect = anchor_rect;
        }
    }

    /// 关闭所有弹窗；若 `restore_preview` 为 true 且存在美化外壳悬停预览备份，自动无损恢复原配置。
    pub fn close_all_popups(&mut self, restore_preview: bool) {
        if restore_preview && let Some(backup) = self.beauty_preview_backup.take() {
            self.beauty_shell = backup;
        } else {
            self.beauty_preview_backup = None;
        }
        self.size_inline_edit.reset();
        self.hover_menu.reset();
        self.set_active_popup(ActiveCapturePopup::None);
    }

    /// 将 `ActiveCapturePopup` 同步至 `CaptureOverlaySceneState::active_popups` 单一事实源。
    pub fn sync_active_popups_dirty_ssot(&mut self) {
        let ap = &mut self.scene.active_popups;
        ap.toolbar_customizer_panel_rect = None;
        ap.style_popover_rect = None;
        ap.dropdown_menu_rect = None;
        ap.dropdown_child_menu_rect = None;
        ap.slider_popup_rect = None;
        ap.open_submenu_rect = None;
        ap.size_menu_rect = None;
        ap.aspect_ratio_popup_rect = None;
        ap.qr_result_popup_rect = None;
        match &self.active_popup {
            ActiveCapturePopup::None => {}
            ActiveCapturePopup::ToolbarCustomizer(s) => {
                ap.toolbar_customizer_panel_rect = Some(s.rect.into());
                ap.customizer_scale = s.scale;
            }
            ActiveCapturePopup::StylePopover(s) => {
                ap.style_popover_rect = Some(s.rect.into());
            }
            ActiveCapturePopup::DropdownMenu(s) => {
                ap.dropdown_menu_rect = Some(s.rect.into());
                ap.dropdown_child_menu_rect = s.child_menu_rect.map(Into::into);
            }
            ActiveCapturePopup::SliderPopup(s) => {
                ap.slider_popup_rect = Some(s.rect.into());
            }
            ActiveCapturePopup::SubmenuPopup(s) => {
                ap.open_submenu_rect = Some(s.rect.into());
            }
            ActiveCapturePopup::SizeMenuPopup(s) => {
                ap.size_menu_rect = Some(s.rect.into());
            }
            ActiveCapturePopup::AspectRatioPopup(s) => {
                ap.aspect_ratio_popup_rect = Some(s.rect.into());
            }
            ActiveCapturePopup::QrResultPopup(s) => {
                ap.qr_result_popup_rect = Some(s.rect.into());
            }
        }
    }

    /// 标记偏好配置为脏并记录防抖时间戳（150ms 后由渲染定时器触发后台异步原子落盘，D-08）。
    #[inline]
    pub fn mark_prefs_dirty(&mut self, now_epoch_ms: u64) {
        self.prefs_dirty = true;
        self.prefs_dirty_since_ms = now_epoch_ms;
    }

    /// 获取供二级属性条与弹窗展示的零污染偏好视图（有选中图元时回显图元真实属性，绝不污染工具默认 Profile，D-08）。
    #[inline]
    pub fn effective_preferences_for_ui(&self) -> std::borrow::Cow<'_, MarkupPreferences> {
        let selected = self
            .selected_element_id
            .and_then(|id| self.document.elements().iter().find(|e| e.id == id));
        self.preferences.effective_for_ui(selected)
    }

    /// 同步 `self.toolbar.preferences` 为当前 UI 检视视图（不触碰默认 `self.preferences`）。
    #[inline]
    pub fn sync_toolbar_ui_preferences(&mut self) {
        self.toolbar.preferences = self.effective_preferences_for_ui().into_owned();
    }

    /// 切换当前标注工具并同步 16 工具独立持久化 Profile；切工具前自动提交并静默清理空文本框。
    pub fn select_markup_tool(&mut self, tool: MarkupTool) {
        crate::capture::live_window::text_ime::commit_inline_text_edit(self);
        if let Some(sel_id) = self.selected_element_id
            && self
                .document
                .elements()
                .iter()
                .find(|e| e.id == sel_id)
                .is_some_and(|e| e.tool != tool)
        {
            self.selected_element_id = None;
        }
        self.close_all_popups(true);
        self.preferences.select_tool(tool);
        self.active_tool = Some(tool);
        self.scene.is_markup_tool_active = true;
        self.scene.lifecycle = OverlayLifecycleState::Selected;
        self.sync_toolbar_ui_preferences();
    }

    /// 1:1 对照 `main:CaptureInput::toggleOrSetTool`：再次点击已激活标注工具退出至选区调整态。
    pub fn toggle_or_set_markup_tool(&mut self, tool: MarkupTool) {
        if self.active_tool == Some(tool) && self.scene.is_markup_tool_active {
            self.deactivate_markup_tool();
        } else {
            self.select_markup_tool(tool);
        }
    }

    /// 退出标注工具回到选区拖动态（自动提交内联文本并静默删空框）。
    pub fn deactivate_markup_tool(&mut self) {
        crate::capture::live_window::text_ime::commit_inline_text_edit(self);
        self.close_all_popups(true);
        self.inline_text_edit = None;
        self.selected_element_id = None;
        self.active_tool = None;
        self.scene.is_markup_tool_active = false;
        self.sync_toolbar_ui_preferences();
    }

    /// 提交新图元到 `MarkupDocument`（按 `should_auto_select_after_commit` 分流：
    /// 自由画笔/荧光笔/自由打码/消除落笔清空选中态保障顺滑连画，几何构造图元自动选中便于微调，D-01）。
    pub fn push_annotation(&mut self, element: MarkupElement) -> u64 {
        let auto_select = t3k_capture_markup::should_auto_select_after_commit(&element);
        let id = self.document.push_element(element);
        self.selected_element_id = if auto_select { Some(id) } else { None };
        self.sync_toolbar_ui_preferences();
        id
    }

    /// 撤销一步标注操作（内联文本编辑态保活不强踢出；常规态清空陈旧选中框并同步刷新属性栏，D-20）。
    pub fn undo_annotation(&mut self) -> bool {
        let editing_id = self.inline_text_edit.as_ref().map(|ie| ie.element_id);
        let ok = self.document.undo();
        if let Some(eid) = editing_id {
            if let Some(el) = self.document.elements().iter().find(|e| e.id == eid) {
                let len = el.text.chars().count();
                if let Some(ref mut ie) = self.inline_text_edit {
                    ie.caret_pos = ie.caret_pos.min(len);
                    ie.sel_range = None;
                }
            } else {
                self.inline_text_edit = None;
                self.selected_element_id = None;
            }
        } else if ok {
            // D-20：对齐 main:CaptureInputKeyboard.cpp:1798-1827，非文本编辑态 Undo 清空陈旧选中框并刷新属性栏
            self.selected_element_id = None;
        }
        if let Some(sel_id) = self.selected_element_id
            && !self.document.elements().iter().any(|e| e.id == sel_id)
        {
            self.selected_element_id = None;
        }
        self.sync_toolbar_ui_preferences();
        ok
    }

    /// 重做一步标注操作（内联文本编辑态保活；常规态清空陈旧选中框并同步刷新属性栏，D-20）。
    pub fn redo_annotation(&mut self) -> bool {
        let editing_id = self.inline_text_edit.as_ref().map(|ie| ie.element_id);
        let ok = self.document.redo();
        if let Some(eid) = editing_id {
            if let Some(el) = self.document.elements().iter().find(|e| e.id == eid) {
                let len = el.text.chars().count();
                if let Some(ref mut ie) = self.inline_text_edit {
                    ie.caret_pos = ie.caret_pos.min(len);
                    ie.sel_range = None;
                }
            } else {
                self.inline_text_edit = None;
                self.selected_element_id = None;
            }
        } else if ok {
            self.selected_element_id = None;
        }
        if let Some(sel_id) = self.selected_element_id
            && !self.document.elements().iter().any(|e| e.id == sel_id)
        {
            self.selected_element_id = None;
        }
        self.sync_toolbar_ui_preferences();
        ok
    }

    /// 清空全部标注（支持单步 Undo 恢复）。
    pub fn clear_annotations(&mut self) -> bool {
        self.inline_text_edit = None;
        self.selected_element_id = None;
        let ok = self.document.clear();
        self.sync_toolbar_ui_preferences();
        ok
    }

    /// 删除当前选中图元（支持 Undo 恢复）。
    pub fn delete_selected_annotation(&mut self) -> bool {
        let Some(id) = self.selected_element_id else {
            return false;
        };
        if self.document.remove_element(id).is_some() {
            self.selected_element_id = None;
            self.inline_text_edit = None;
            self.sync_toolbar_ui_preferences();
            true
        } else {
            false
        }
    }

    /// `#554` 失活焦点自愈判定（避免输入法/工具栏子弹窗夺走模态截屏快捷键控制权）。
    #[allow(dead_code)]
    pub fn should_reclaim_focus(
        &self,
        new_fg_is_child_or_self: bool,
        switching_mode: bool,
    ) -> bool {
        let variant_is_modal =
            !matches!(self.controller.session, CaptureSessionVariant::ModelessPinEdit(_));
        let ctx = ModalFocusRecoveryContext {
            overlay_active: self.active && variant_is_modal && !switching_mode,
            modeless_pin_edit: !variant_is_modal,
            modal_dialog_active: false,
            binding_popup_editing: false,
            text_editing_active: self.inline_text_edit.is_some(),
            activated_window_is_owned: new_fg_is_child_or_self,
        };
        should_reclaim_modal_focus_on_deactivate(&ctx)
    }

    /// 处理核心快捷键（Esc 退出/收起二级弹窗、Ctrl+Z 撤销等）。
    #[allow(dead_code)]
    pub fn handle_shortcut_vk(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        let mods = CaptureNormalizedModifiers {
            ctrl,
            shift,
            alt,
            win: false,
            stale_ctrl_detected: false,
            stale_shift_detected: false,
            stale_alt_detected: false,
            stale_win_detected: false,
        };
        let has_sel = self.selector.selection.is_some_and(|r| !r.is_empty());
        let _action = evaluate_core_capture_shortcut(
            vk,
            mods,
            self.inline_text_edit.is_some(),
            has_sel,
            0,
        );
        true
    }

    /// 当前取景模式是否需要穿透内部鼠标（`LivePassthrough` 录屏选框态）。
    pub fn is_live_passthrough(&self) -> bool {
        self.selector.mode == SelectorCaptureMode::LivePassthrough
    }

    /// 同步当前全局主题调色板到工具栏。
    #[allow(dead_code)]
    pub fn sync_theme(&self) -> t3k_graphics::ThemePalette {
        OverlayThemeHub::global().current_palette()
    }

    /// 将当前矢量标注列表光栅化到目标图像（按 `origin` 平移至目标图像局部坐标，用于导出/贴图前合层）。
    pub fn rasterize_annotations_into_origin(&self, origin: (i32, i32), target: &mut ImageBuf) {
        if self.document.is_empty() {
            return;
        }
        let _ = &self.rasterizer;
        let mut shifted = self.document.elements().to_vec();
        if origin != (0, 0) {
            for el in &mut shifted {
                el.translate(-origin.0, -origin.1);
            }
        }
        if let Some(composited) = MarkupRasterizer::composite(target, &shifted) {
            *target = composited;
        }
    }

    pub fn close(&mut self) {
        self.active = false;
        self.set_active_popup(ActiveCapturePopup::None);
        self.detector.end_session();
        self.spring_animator.reset();
        self.velocity_tracker.reset();
        self.oscillation_filter.reset();
        self.first_run_guide.reset();
        self.frozen_canvas = None;
        self.live_frozen_backup = None;
        self.live_selection_backup = None;
        self.history_recall_active = false;
        self.history_recall_index = 0;
        self.history_total_count = 0;
        self.prefs_dirty = false;
        self.prefs_dirty_since_ms = 0;
        self.document = MarkupDocument::new();
        self.selected_element_id = None;
        self.inline_text_edit = None;
        self.translate_session = None;
        self.text_replace_session = None;
        self.scene.modeless_pin_edit = false;
        self.scene.dragging = false;
        self.scene.is_dragging_toolbar = false;
        self.is_adjusting_selection = false;
        self.is_long_canvas_session = false;
        self.long_canvas_scroll_y = 0.0;
        self.long_canvas_zoom = 1.0;
        self.modeless_target = ModelessEditTarget::None;
        self.modeless_base_rect = None;
        self.locked_toolbar_anchor = None;
        self.saved_selection_before_invert = None;
        self.size_inline_edit.reset();
        self.beauty_preview_backup = None;
        self.hover_menu.reset();
        self.collage.reset();
        self.drag_cache.release_on_drag_end();
        let hwnd = HWND(self.hwnd_raw as *mut _);
        mark_window_hidden("capture_overlay", hwnd, now_ms());
        mark_window_hidden("capture_overlay_pin_edit", hwnd, now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::{MarkupColor, PointI, PopupRect, SliderPopupState, SliderPopupType};

    #[test]
    fn capture_overlay_4state_and_9popup_transitions_stay_coherent() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let monitors = [RectI::new(0, 0, 1920, 1080), RectI::new(1920, 0, 3840, 1080)];
        ov.begin_session(
            SelectorClientRole::Screenshot,
            RectI::new(0, 0, 3840, 1080),
            &monitors,
            &[1.0, 1.25],
            None,
        );
        assert!(ov.active);
        assert!(!ov.is_live_passthrough());

        ov.selector
            .set_selection_clamped(ScreenRect::new(100, 100, 640, 480), 16)
            .unwrap();
        ov.switch_to_recording_live_passthrough().unwrap();
        assert!(ov.is_live_passthrough());
        assert!(matches!(
            ov.controller.session,
            CaptureSessionVariant::RecordRegion(_)
        ));

        ov.set_active_popup(ActiveCapturePopup::SliderPopup(SliderPopupState {
            kind: SliderPopupType::StrokeWidth,
            rect: PopupRect::new(100.0, 600.0, 280.0, 650.0),
            value: 6.0,
        }));
        assert!(ov.scene.active_popups.slider_popup_rect.is_some());

        ov.close();
        assert!(!ov.active);
        assert!(ov.scene.active_popups.slider_popup_rect.is_none());
    }

    #[test]
    fn capture_overlay_markup_document_undo_redo_and_delete() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mut n = MarkupElement::new(0, MarkupTool::Number);
        n.start_pt = PointI::new(40, 40);
        n.number_value = 0;
        let id1 = ov.push_annotation(n);
        assert_eq!(ov.document.len(), 1);
        assert_eq!(ov.document.elements()[0].number_value, 1);

        let mut r = MarkupElement::new(0, MarkupTool::Rectangle);
        r.start_pt = PointI::new(80, 80);
        r.end_pt = PointI::new(160, 140);
        r.color = MarkupColor::BLUE;
        let id2 = ov.push_annotation(r);
        assert_eq!(ov.document.len(), 2);
        assert_eq!(ov.selected_element_id, Some(id2));

        assert!(ov.delete_selected_annotation());
        assert_eq!(ov.document.len(), 1);
        assert!(ov.undo_annotation());
        assert_eq!(ov.document.len(), 2);
        assert!(ov.undo_annotation());
        assert_eq!(ov.document.len(), 1);
        assert!(ov.redo_annotation());
        assert_eq!(ov.document.len(), 2);
        assert_eq!(ov.document.elements()[0].id, id1);
    }
}
