//! 贴图原生窗口家族全量宿主池 (`capture/pin_windows/mod.rs`)。
//!
//! 覆盖全部贴图家族 9 类真实 Win32 HWND + D2D 渲染，并真实接入 `t3k-capture-pin` 底层四大引擎：
//! - `PinGifDecoder`（多帧动图解码与帧延迟调度）；
//! - `PinSpawnCalculator` + `PinCascadeTracker`（智能避让落点与 6 步对角级联）；
//! - `compute_adaptive_pin_grid_tile_layout`（自适应不重叠网格整理贴图）；
//! - `PinMemoryGovernor` + `PinLosslessImageSlot`（热冷无损压缩内存治理）。

pub mod actions;
pub mod crop_and_color;
pub mod drag_out;
pub mod edit_and_ocr;
pub mod ledger_sync;
pub mod paste_coordinator;
pub mod pin_text_drag;
pub mod save_and_sidecar;
pub mod wheel_zoom;
#[cfg(test)]
mod tests;

pub use actions::*;
pub use crop_and_color::*;
pub use drag_out::*;
pub use ledger_sync::*;
pub use save_and_sidecar::*;
pub use wheel_zoom::*;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_capture_markup::{
    MarkupElement, MarkupSidecarStore, PointI, RestoredSidecarPin, TextReplaceBgMode,
};
use t3k_capture_pin::{
    DecodedGifAnimation, GifPlaybackScheduler, PinAutoFitPolicy, PinBorderStyle, PinCascadeTracker,
    PinDoubleClickAction, PinFloatingBarKind, PinFoldCropPlan, PinFoldThumbnailMode,
    PinGifDecoder, PinGridItemInput, PinGroupManager, PinLosslessImageSlot, PinManager,
    PinMemoryGovernor, PinMiddleClickAction, PinSpawnCalculator, PinSpawnInput, PinSpawnOrigin,
    PinToolbarTriggerMode, PinWheelAccumulator, PinZoomAnchorSession, apply_image_transforms_bgra,
    compute_adaptive_pin_grid_tile_layout, compute_pin_content_fingerprint,
    compute_pin_image_fingerprint,
};
use t3k_graphics::{ColorF, FloatingOverlayStyle, ImageBuf, RectI};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};

use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, TextReplaceSessionState, TranslateSessionState,
};
use crate::capture::pin_window_native::wheel_zoom_fast::{
    PinZoomRuntimeState, invalidate_pin_fast_zoom_source,
};
use crate::capture::pin_window_native::wheel_zoom_stage::{
    invalidate_pin_zoom_stage_texture, refresh_pin_zoom_stage_texture_if_active,
};
use crate::capture::pin_window_native::{
    destroy_and_clear_pin_host_windows, refresh_global_group_bar_window, sync_pin_border_chrome,
    sync_pin_floating_bar, sync_pin_group_bar_window, sync_pin_main_window,
    sync_pin_note_caption_window, sync_pin_translate_bar_window,
};
use crate::ipc_client::{OverlayIpcClient, read_bgra_frame_from_shm};
use crate::native_win::{
    compute_effective_ui_scale_for_point, hide_native_window, load_sandbox_config, now_epoch_ms,
    query_primary_work_area,
};
use crate::overlay_i18n::OverlayI18n;
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::OverlayThemeHub;

static NEXT_PIN_ID: AtomicU64 = AtomicU64::new(100);

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PinGroupBarDisplayMode {
    #[default]
    Off,
    AutoPeek,
    Always,
}

#[allow(dead_code)]
impl PinGroupBarDisplayMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "always" => Self::Always,
            "auto_peek" | "autopeek" => Self::AutoPeek,
            _ => Self::Off,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::AutoPeek => "auto_peek",
            Self::Always => "always",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinBorderChromeWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub style: PinBorderStyle,
    pub border_color_hex: String,
    pub rect: RectI,
    #[serde(default = "default_true")]
    pub show_border: bool,
    #[serde(default = "default_true")]
    pub show_shadow: bool,
    #[serde(default)]
    pub force_border_override: bool,
    #[serde(default)]
    pub hovered: bool,
    #[serde(default)]
    pub focused: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinFloatingBarWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub floating_style: FloatingOverlayStyle,
    pub anchor_rect: RectI,
    pub win_rect: RectI,
    pub hover_action: Option<String>,
    pub hover_index: Option<usize>,
    pub mode: PinFloatingBarKind,
    pub sticky: bool,
    pub hover_outside_since_ms: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PinSubmenuKind {
    #[default]
    None,
    Transform,
    OcrAndTranslate,
    BorderStyle,
    Group,
    GroupColor,
    MultiPin,
    DoubleClickAction,
    OcrScript,
    TranslateTarget,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinContextMenu {
    pub hwnd_raw: usize,
    pub submenu_hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub screen_x: i32,
    pub screen_y: i32,
    pub items: Vec<String>,
    pub hovered_header: Option<usize>,
    pub hovered_item: Option<usize>,
    pub dragging_slider: bool,
    #[serde(skip)]
    pub root_rect: RectI,
    #[serde(skip)]
    pub standalone_kind: PinSubmenuKind,
    #[serde(skip)]
    pub active_submenu: PinContextSubmenuState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinContextSubmenuState {
    pub kind: PinSubmenuKind,
    pub visible: bool,
    pub rect: RectI,
    pub anchor_y: i32,
    pub hovered_index: Option<usize>,
}

impl Default for PinContextSubmenuState {
    fn default() -> Self {
        Self {
            kind: PinSubmenuKind::None,
            visible: false,
            rect: RectI::default(),
            anchor_y: 0,
            hovered_index: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinGroupBarOverlay {
    pub hwnd_raw: usize,
    pub group_id: String,
    pub group_color_hex: String,
    pub visible: bool,
    pub bar_rect: RectI,
    pub member_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinFoldPeekWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub peek_rect: RectI,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinNoteCaptionWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub caption: String,
    pub rect: RectI,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinNotePopup {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub open: bool,
    pub draft_text: String,
    pub rect: RectI,
    pub opened_tick_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinTranslateBarWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub target_lang: String,
    pub showing_translation: bool,
    pub rect: RectI,
    pub hovered_button: Option<usize>,
    #[serde(default = "default_auto_lang")]
    pub ocr_script_mode: String,
    #[serde(skip)]
    pub hover_outside_since_ms: u64,
}

fn default_auto_lang() -> String {
    "auto".to_string()
}

/// 贴图本地撤销/重做快照条目（覆盖 OCR 选字批注、原位改字与历史图片切换）。
#[derive(Debug, Clone)]
pub struct PinEditUndoEntry {
    pub image: ImageBuf,
    pub clean_base_image: Option<ImageBuf>,
    pub markup_elements: Vec<MarkupElement>,
}

#[derive(Debug)]
pub struct PinHostInstance {
    pub pin_id: u64,
    pub hwnd_raw: usize,
    pub rect: RectI,
    pub base_width: i32,
    pub base_height: i32,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub collapsed: bool,
    pub always_on_top: bool,
    pub locked: bool,
    pub click_through: bool,
    pub all_hidden: bool,
    pub group_id: String,
    pub sidecar_key: String,
    pub clipboard_item_id: u64,
    pub content_hash: String,
    pub image: ImageBuf,
    pub clean_base_image: Option<ImageBuf>,
    pub image_slot: Option<PinLosslessImageSlot>,
    pub transformed_cache: Option<ImageBuf>,
    pub lod_cache: Option<(u32, u32, ImageBuf)>,
    pub rotation_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub grayscale: bool,
    pub inverted: bool,
    pub double_click_action: PinDoubleClickAction,
    pub middle_click_action: PinMiddleClickAction,
    pub toolbar_trigger_mode: PinToolbarTriggerMode,
    pub unfolded_rect: Option<RectI>,
    pub fold_capsule_moved: bool,
    pub fold_crop_plan: Option<PinFoldCropPlan>,
    pub fold_thumb_mode: PinFoldThumbnailMode,
    pub fold_hover_since_ms: u64,
    pub ocr_lines: Vec<OcrLineBox>,
    pub ocr_loading: bool,
    pub ocr_selection_mode: bool,
    pub ocr_drag_start: Option<(i32, i32)>,
    pub ocr_drag_end: Option<(i32, i32)>,
    pub ocr_selected_rects: Vec<RectI>,
    pub ocr_selected_text: String,
    pub markup_elements: Vec<MarkupElement>,
    pub undo_stack: Vec<PinEditUndoEntry>,
    pub redo_stack: Vec<PinEditUndoEntry>,
    pub history_images: Vec<ImageBuf>,
    pub history_index: usize,
    pub translate_state: TranslateSessionState,
    pub text_replace_state: TextReplaceSessionState,
    pub text_replace_mode: bool,
    pub text_replace_bg_mode: TextReplaceBgMode,
    pub text_replace_font_delta: f32,
    pub text_replace_font_weight: u16,
    pub text_replace_edit_hwnd_raw: usize,
    pub is_text_card: bool,
    pub pinned_source_text: String,
    pub content_fingerprint: u64,
    pub card_corner_radius: f32,
    pub live_ocr_auto_triggered: bool,
    pub click_toolbar_pinned: bool,
    pub crop_mode: bool,
    pub crop_dragging: bool,
    pub crop_client_start: Option<(i32, i32)>,
    pub crop_client_end: Option<(i32, i32)>,
    pub pre_crop_undo: Option<PinPreCropSnapshot>,
    pub color_pick_swatch: Option<ColorF>,
    pub last_right_click_client_pt: Option<(i32, i32)>,
    pub pending_reedit_ctx: Option<PinPendingReeditContext>,
    pub zoom_anchor_session: PinZoomAnchorSession,
    pub wheel_accumulator: PinWheelAccumulator,
    pub display_image_generation: u64,
    pub zoom_anim: PinZoomRuntimeState,
    pub zoom_hud_text: String,
    pub zoom_hud_until_ms: u64,
    pub last_metadata_sync_ms: u64,
    pub metadata_dirty: bool,
    pub last_active_seq: u64,
    pub gif_animation: Option<DecodedGifAnimation>,
    pub gif_scheduler: Option<GifPlaybackScheduler>,
    pub gif_source_path: Option<PathBuf>,
    pub gif_source_bytes: Option<Vec<u8>>,
    pub border_chrome: PinBorderChromeWindow,
    pub floating_bar: PinFloatingBarWindow,
    pub context_menu: PinContextMenu,
    pub fold_peek: PinFoldPeekWindow,
    pub note_caption: PinNoteCaptionWindow,
    pub note_popup: PinNotePopup,
    pub translate_bar: PinTranslateBarWindow,
}

impl PinHostInstance {
    /// 推入当前状态至本地撤销栈（最多保留 32 步），并清空重做栈。
    pub fn push_edit_undo_snapshot(&mut self) {
        if self.undo_stack.len() >= 32 {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(PinEditUndoEntry {
            image: self.image.clone(),
            clean_base_image: self.clean_base_image.clone(),
            markup_elements: self.markup_elements.clone(),
        });
        self.redo_stack.clear();
    }

    /// 返回可供非破坏性矢量化重绘的干净底图引用（未发生编辑前直接零拷贝借用 `image`）。
    #[inline]
    pub fn clean_base_image_ref(&self) -> &ImageBuf {
        self.clean_base_image.as_ref().unwrap_or(&self.image)
    }

    /// 记入历史图像队列（首次写入时自动先沉淀当前图，避免建窗期提前克隆像素缓冲）。
    pub fn push_history_image(&mut self, next: ImageBuf) {
        if self.history_images.is_empty() {
            self.history_images.push(self.image.clone());
        }
        self.history_images.push(next);
        self.history_index = self.history_images.len().saturating_sub(1);
    }

    /// 热态图像像素占用字节数（冷态压缩后返回 0）。
    #[inline]
    pub fn hot_image_bytes(&self) -> u64 {
        if self.is_image_cold() {
            0
        } else {
            self.image.as_bytes().len() as u64
        }
    }

    /// 当前贴图是否已被 `PinMemoryGovernor` 无损压入冷态 PNG。
    #[inline]
    pub fn is_image_cold(&self) -> bool {
        self.image_slot.as_ref().is_some_and(|s| s.is_cold())
    }

    /// 按需将当前贴图无损压入 `PinLosslessImageSlot` 冷态 PNG，并释放内存治理槽位热副本。
    pub fn compress_image_to_cold(&mut self) -> Result<u64, String> {
        let mut slot = PinLosslessImageSlot::from_hot(self.image.clone());
        let freed = slot.compress_to_cold()?;
        self.image_slot = Some(slot);
        self.transformed_cache = None;
        Ok(freed)
    }

    /// 标记贴图恢复为热态并释放旧冷态槽位（热态仅持有单一 `image`，杜绝双倍内存占用）。
    pub fn sync_hot_image_slot(&mut self) {
        self.image_slot = None;
    }

    /// 若当前贴图处于冷态 PNG 压缩态，瞬时无损解压还原至热态像素缓冲。
    pub fn ensure_hot_image_materialized(&mut self) {
        if let Some(slot) = self.image_slot.as_mut()
            && slot.is_cold()
            && let Ok(restored) = slot.materialize_hot()
        {
            self.image = restored.clone();
            self.image_slot = None;
            self.rebuild_transformed_cache();
        }
    }

    /// 当前贴图是否为多帧动图。
    #[inline]
    pub fn is_animated_gif(&self) -> bool {
        self.gif_animation
            .as_ref()
            .is_some_and(|a| a.frame_count() > 1)
            && self.gif_scheduler.is_some()
    }

    /// 动图当前是否正在播放。
    #[inline]
    pub fn is_gif_playing(&self) -> bool {
        self.gif_scheduler
            .as_ref()
            .is_some_and(|s| s.is_playing())
    }

    /// 贴图是否已有译图结果可供 `Tab` 0ms 瞬切对照。
    #[inline]
    pub fn has_translation_result(&self) -> bool {
        self.translate_state.rendered_translated.is_some()
            || !self.translate_state.translated_lines.is_empty()
    }

    /// 计算当前贴图悬浮工具栏应当呈现的三态模式（常规 / 选字工坊 / 原位改字精调）。
    pub fn resolve_floating_bar_mode(&self) -> PinFloatingBarKind {
        if self.text_replace_mode {
            PinFloatingBarKind::TextReplaceControls
        } else if self.ocr_selection_mode || !self.ocr_selected_rects.is_empty() {
            PinFloatingBarKind::SelectedTextWorkshop
        } else {
            PinFloatingBarKind::HoverToolbar
        }
    }

    /// 递增贴图显示图像代际号，并失效快路径预乘源图缓存、LOD 缓存与硬件缩放舞台 GPU 纹理缓存。
    pub fn bump_image_generation(&mut self) {
        self.display_image_generation = self.display_image_generation.wrapping_add(1).max(1);
        self.lod_cache = None;
        invalidate_pin_fast_zoom_source(self.pin_id);
        invalidate_pin_zoom_stage_texture(self.pin_id);
    }

    /// 接入 `PinMemoryGovernor::should_downscale_to_lod`：针对 `>= 16MP` 且 `zoom_scale <= 0.45` 的超大巨图，
    /// 生成并复用与当前窗口尺寸匹配的轻量预乘 LOD 纹理，避免反复向 D2D 上传巨幅位图。
    pub(crate) fn ensure_lod_image_if_needed(&mut self) {
        if self.is_animated_gif() || self.collapsed {
            return;
        }
        let bw = self.base_width.max(1) as u32;
        let bh = self.base_height.max(1) as u32;
        if !PinMemoryGovernor::should_downscale_to_lod(bw, bh, self.zoom_scale) {
            self.lod_cache = None;
            return;
        }
        let target_w = self.rect.width().max(1) as u32;
        let target_h = self.rect.height().max(1) as u32;
        if let Some((cw, ch, _)) = self.lod_cache
            && cw == target_w
            && ch == target_h
        {
            return;
        }
        let resampled = self.with_active_render_image(|src| {
            crate::capture::pin_window_native::wheel_zoom_fast::resample_premul_high_quality(
                src, target_w, target_h,
            )
        });
        if let Some(lod_img) = resampled {
            self.lod_cache = Some((target_w, target_h, lod_img));
        }
    }

    /// 带 LOD 命中的零克隆绘制访问（仅在 `should_downscale_to_lod` 激活且缓存尺寸一致时返回轻量 LOD 纹理）。
    pub(crate) fn with_active_render_image_lod<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&ImageBuf) -> R,
    {
        if !self.is_animated_gif()
            && !self.collapsed
            && PinMemoryGovernor::should_downscale_to_lod(
                self.base_width.max(1) as u32,
                self.base_height.max(1) as u32,
                self.zoom_scale,
            )
            && let Some((cw, ch, ref lod_img)) = self.lod_cache
            && cw == self.rect.width().max(1) as u32
            && ch == self.rect.height().max(1) as u32
        {
            return f(lod_img);
        }
        self.with_active_render_image(f)
    }

    /// 重新计算经过旋转/翻转/灰度/反色后的有效底图并更新 `base_width` / `base_height`。
    pub fn rebuild_transformed_cache(&mut self) {
        let norm_rot = self.rotation_deg.rem_euclid(360);
        if norm_rot == 0 && !self.flip_h && !self.flip_v && !self.grayscale && !self.inverted {
            self.transformed_cache = None;
            self.base_width = self.image.width().max(1) as i32;
            self.base_height = self.image.height().max(1) as i32;
        } else if let Some(out) = apply_image_transforms_bgra(
            &self.image,
            norm_rot,
            self.flip_h,
            self.flip_v,
            self.grayscale,
            self.inverted,
        ) {
            self.base_width = out.width().max(1) as i32;
            self.base_height = out.height().max(1) as i32;
            self.transformed_cache = Some(out);
        }
        self.bump_image_generation();
    }

    /// 获取当前应当在主贴图窗绘制的最终 `ImageBuf`（自动叠加原位翻译译图/双语对照层与图像变换滤镜）。
    pub fn active_render_image(&self) -> ImageBuf {
        let base_or_translated = match self.translate_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => self.translate_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => self.translate_state.rendered_bilingual.as_ref(),
        };
        if let Some(tr_img) = base_or_translated {
            if let Some(t) = apply_image_transforms_bgra(
                tr_img,
                self.rotation_deg,
                self.flip_h,
                self.flip_v,
                self.grayscale,
                self.inverted,
            ) {
                return t;
            }
            return tr_img.clone();
        }
        if let Some(ref cached) = self.transformed_cache {
            cached.clone()
        } else {
            self.image.clone()
        }
    }

    /// 零克隆只读访问当前应当在主贴图窗绘制的最终 `ImageBuf`（高速重构路径专用）。
    pub(crate) fn with_active_render_image<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&ImageBuf) -> R,
    {
        let base_or_translated = match self.translate_state.mode {
            InPlaceTranslateMode::Source => None,
            InPlaceTranslateMode::Translated => self.translate_state.rendered_translated.as_ref(),
            InPlaceTranslateMode::Bilingual => self.translate_state.rendered_bilingual.as_ref(),
        };
        if let Some(tr_img) = base_or_translated {
            if let Some(t) = apply_image_transforms_bgra(
                tr_img,
                self.rotation_deg,
                self.flip_h,
                self.flip_v,
                self.grayscale,
                self.inverted,
            ) {
                return f(&t);
            }
            return f(tr_img);
        }
        if let Some(ref cached) = self.transformed_cache {
            f(cached)
        } else {
            f(&self.image)
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalGroupBarRuntime {
    pub hwnd_raw: usize,
    pub edit_popup_hwnd_raw: usize,
    pub mode: PinGroupBarDisplayMode,
    pub visible: bool,
    pub rect: RectI,
    pub active_filter: i32,
    pub hovered_chip: Option<usize>,
    pub renaming_group_id: Option<i32>,
    pub peek_until_ms: u64,
    pub mode_initialized: bool,
}

impl Default for GlobalGroupBarRuntime {
    fn default() -> Self {
        Self {
            hwnd_raw: 0,
            edit_popup_hwnd_raw: 0,
            mode: PinGroupBarDisplayMode::Off,
            visible: false,
            rect: RectI::default(),
            active_filter: -1,
            hovered_chip: None,
            renaming_group_id: None,
            peek_until_ms: 0,
            mode_initialized: false,
        }
    }
}

#[derive(Default)]
pub struct PinHostRegistry {
    pub instances: HashMap<u64, PinHostInstance>,
    pub group_bars: HashMap<String, PinGroupBarOverlay>,
    pub global_group_bar: GlobalGroupBarRuntime,
    pub pin_manager: PinManager,
    pub group_manager: PinGroupManager,
    pub cascade_tracker: PinCascadeTracker,
    pub memory_governor: PinMemoryGovernor,
    pub active_seq: u64,
    pub last_closed_stack: Vec<PinClosedSnapshot>,
    pub all_hidden_flag: bool,
}

impl PinHostRegistry {
    pub(crate) fn next_active_seq(&mut self) -> u64 {
        self.active_seq = self.active_seq.saturating_add(1);
        self.active_seq
    }

    /// 按配置初始化一次顶部贴图分组栏显示模式（严格默认 `Off`，绝不擅自强改）。
    pub(crate) fn ensure_group_bar_mode_loaded(&mut self) {
        if self.global_group_bar.mode_initialized {
            return;
        }
        let cfg = load_sandbox_config();
        let raw = cfg
            .get("capture")
            .and_then(|c| c.get("pinGroupBarMode"))
            .and_then(|v| v.as_str())
            .unwrap_or("off");
        self.global_group_bar.mode = PinGroupBarDisplayMode::parse(raw);
        self.global_group_bar.mode_initialized = true;
    }

    /// 执行热冷分级内存治理：总热字节超过 `PinMemoryGovernor` 预算时，优先将折叠/隐藏或最久未交互的贴图无损降冷为 PNG。
    pub(crate) fn enforce_memory_budget_locked(&mut self) -> (usize, u64) {
        let mut total_hot: u64 = self
            .instances
            .values()
            .map(|inst| inst.hot_image_bytes())
            .sum();
        if total_hot <= self.memory_governor.hot_pixel_budget_bytes {
            return (0, 0);
        }
        let mut order: Vec<(u8, u64, u64)> = self
            .instances
            .values()
            .filter(|inst| !inst.is_image_cold() && !inst.is_animated_gif())
            .map(|inst| {
                let pri = if inst.all_hidden || inst.collapsed {
                    0u8
                } else {
                    1u8
                };
                (pri, inst.last_active_seq, inst.pin_id)
            })
            .collect();
        order.sort_unstable();

        let mut compressed = 0usize;
        let mut freed_bytes = 0u64;
        for (_, _, pid) in order {
            if total_hot <= self.memory_governor.hot_pixel_budget_bytes {
                break;
            }
            if let Some(inst) = self.instances.get_mut(&pid)
                && let Ok(freed) = inst.compress_image_to_cold()
                && freed > 0
            {
                total_hot = total_hot.saturating_sub(freed);
                freed_bytes = freed_bytes.saturating_add(freed);
                compressed += 1;
            }
        }
        (compressed, freed_bytes)
    }
}

#[derive(Clone)]
pub struct PinClosedSnapshot {
    pub pin_id: u64,
    pub rect: RectI,
    pub dpi: u32,
    pub opacity: f32,
    pub zoom_scale: f32,
    pub group_id: String,
    pub note_text: String,
    pub sidecar_key: String,
    pub clipboard_item_id: u64,
    pub content_hash: String,
    pub image: ImageBuf,
    pub clean_base_image: Option<ImageBuf>,
    pub markup_elements: Vec<MarkupElement>,
    pub rotation_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub grayscale: bool,
    pub inverted: bool,
    pub is_text_card: bool,
    pub pinned_source_text: String,
    pub gif_source_path: Option<PathBuf>,
}

pub(crate) fn pin_registry() -> &'static Mutex<PinHostRegistry> {
    static REG: OnceLock<Mutex<PinHostRegistry>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(PinHostRegistry::default()))
}

pub(crate) fn query_work_area_for_rect(rect: RectI) -> RectI {
    let pt = windows::Win32::Foundation::POINT {
        x: rect.left + rect.width() / 2,
        y: rect.top + rect.height() / 2,
    };
    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !mon.is_invalid()
        && unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() }
    {
        let wa = mi.rcWork;
        if wa.right > wa.left && wa.bottom > wa.top {
            return RectI::new(wa.left, wa.top, wa.right, wa.bottom);
        }
    }
    query_primary_work_area()
}

#[allow(dead_code)]
pub(crate) fn query_work_area_for_hwnd(hwnd: HWND) -> RectI {
    if !hwnd.is_invalid() && !hwnd.0.is_null() {
        let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !mon.is_invalid()
            && unsafe { windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool() }
        {
            let wa = mi.rcWork;
            if wa.right > wa.left && wa.bottom > wa.top {
                return RectI::new(wa.left, wa.top, wa.right, wa.bottom);
            }
        }
    }
    query_primary_work_area()
}

#[derive(Clone)]
pub(crate) struct PinHostDefaults {
    pub double_click_action: PinDoubleClickAction,
    pub middle_click_action: PinMiddleClickAction,
    pub fold_thumb_mode: PinFoldThumbnailMode,
    pub border_style: PinBorderStyle,
    pub show_border: bool,
    pub show_shadow: bool,
    pub border_color_hex: String,
    pub corner_radius: f32,
    pub ocr_script_mode: String,
    pub toolbar_trigger_mode: PinToolbarTriggerMode,
    pub group_bar_mode: PinGroupBarDisplayMode,
    pub translate_target_lang: String,
    pub context_menu_items: Vec<String>,
}

type PinDefaultsCacheKey = (String, u8, Option<std::time::SystemTime>, u64);

impl PinHostDefaults {
    pub fn load_once() -> Self {
        static CACHE: OnceLock<Mutex<Option<(PinDefaultsCacheKey, PinHostDefaults)>>> =
            OnceLock::new();
        let ns = t3k_isolation::RuntimeNamespace::from_env();
        let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
        let nested_cfg = app_dir.join("config").join("config.json");
        let cfg_path = if nested_cfg.is_file() || !app_dir.join("config.json").is_file() {
            nested_cfg
        } else {
            app_dir.join("config.json")
        };
        let meta = std::fs::metadata(&cfg_path).ok();
        let mtime = meta.as_ref().and_then(|m| m.modified().ok());
        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
        let lang_code = OverlayI18n::global().current_language() as u8;
        let key: PinDefaultsCacheKey = (ns.prefix.clone(), lang_code, mtime, len);
        let cache = CACHE.get_or_init(|| Mutex::new(None));
        if let Ok(guard) = cache.lock()
            && let Some((cached_key, cached_val)) = guard.as_ref()
            && *cached_key == key
        {
            return cached_val.clone();
        }
        let cfg = crate::native_win::load_sandbox_config_from_dir(&app_dir);
        let parsed = Self::from_config_value(&cfg);
        if let Ok(mut guard) = cache.lock() {
            *guard = Some((key, parsed.clone()));
        }
        parsed
    }

    pub(crate) fn from_config_value(cfg: &serde_json::Value) -> Self {
        let cap = cfg.get("capture");
        let dbl_raw = cap
            .and_then(|c| c.get("pinDoubleClickAction"))
            .and_then(|v| v.as_str())
            .unwrap_or("edit");
        let mid_raw = cap
            .and_then(|c| c.get("pinMiddleClickAction"))
            .and_then(|v| v.as_str())
            .unwrap_or("reset_scale");
        let fold_raw = cap
            .and_then(|c| c.get("pinFoldThumbnailMode"))
            .and_then(|v| v.as_str())
            .unwrap_or("smart");
        let border_raw = cap
            .and_then(|c| c.get("pinBorderStyle"))
            .and_then(|v| v.as_str())
            .unwrap_or("soft_glow");
        let trigger_raw = cap
            .and_then(|c| c.get("pinToolbarTriggerMode"))
            .and_then(|v| v.as_str())
            .unwrap_or("hover");
        let group_bar_raw = cap
            .and_then(|c| c.get("pinGroupBarMode"))
            .and_then(|v| v.as_str())
            .unwrap_or("off");
        let show_border = cap
            .and_then(|c| c.get("pinShowBorder"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let show_shadow = cap
            .and_then(|c| c.get("pinShowShadow"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let border_color_hex = cap
            .and_then(|c| c.get("pinBorderColor"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| s.starts_with('#') && s.len() >= 4)
            .unwrap_or("#3b82f6")
            .to_string();
        let corner_radius = cap
            .and_then(|c| c.get("pinCornerRadius"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            .clamp(0.0, 48.0) as f32;
        let ocr_script_mode = cfg
            .get("ocr")
            .and_then(|o| o.get("scriptMode"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("auto")
            .to_string();
        let tr_raw = cap
            .and_then(|c| c.get("pinTranslateTargetLang"))
            .or_else(|| cfg.get("translate").and_then(|t| t.get("targetLang")))
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        let translate_target_lang = if tr_raw == "auto" || tr_raw.trim().is_empty() {
            let ui_lang = OverlayI18n::global().current_language();
            if matches!(ui_lang, t3k_i18n::UiLanguage::EnUS) {
                "en".to_string()
            } else {
                ui_lang.canonical_tag().to_string()
            }
        } else {
            tr_raw.to_string()
        };
        let i18n = OverlayI18n::global();
        Self {
            double_click_action: PinDoubleClickAction::parse(dbl_raw),
            middle_click_action: PinMiddleClickAction::parse(mid_raw),
            fold_thumb_mode: PinFoldThumbnailMode::parse(fold_raw),
            border_style: PinBorderStyle::parse(border_raw),
            show_border,
            show_shadow,
            border_color_hex,
            corner_radius,
            ocr_script_mode,
            toolbar_trigger_mode: PinToolbarTriggerMode::parse(trigger_raw),
            group_bar_mode: PinGroupBarDisplayMode::parse(group_bar_raw),
            translate_target_lang,
            context_menu_items: vec![
                i18n.tr("复制", "Copy"),
                i18n.tr("标注", "Annotate"),
                i18n.tr("贴图备注 (F2)", "Pin Note (F2)"),
                i18n.tr("折叠胶囊 (M)", "Fold Capsule (M)"),
                i18n.tr("始终置顶", "Always on Top"),
                i18n.tr("鼠标穿透 (幽灵模式)", "Click-Through (Ghost)"),
                i18n.tr("原位翻译", "Translate"),
                i18n.tr("关闭贴图 (Esc)", "Close Pin (Esc)"),
            ],
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pin_host_instance(
    pin_id: u64,
    rect: RectI,
    dpi: u32,
    opacity: f32,
    zoom_scale: f32,
    collapsed: bool,
    locked: bool,
    click_through: bool,
    group_id: String,
    note_text: String,
    sidecar_key: String,
    image: ImageBuf,
    floating_style: FloatingOverlayStyle,
) -> PinHostInstance {
    let defaults = PinHostDefaults::load_once();
    build_pin_host_instance_with_defaults(
        pin_id,
        rect,
        dpi,
        opacity,
        zoom_scale,
        collapsed,
        locked,
        click_through,
        group_id,
        note_text,
        sidecar_key,
        image,
        floating_style,
        &defaults,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_pin_host_instance_with_defaults(
    pin_id: u64,
    rect: RectI,
    dpi: u32,
    opacity: f32,
    zoom_scale: f32,
    collapsed: bool,
    locked: bool,
    click_through: bool,
    group_id: String,
    note_text: String,
    sidecar_key: String,
    image: ImageBuf,
    floating_style: FloatingOverlayStyle,
    defaults: &PinHostDefaults,
) -> PinHostInstance {
    let base_w = image.width().max(1) as i32;
    let base_h = image.height().max(1) as i32;
    let target_lang = defaults.translate_target_lang.clone();
    let initial_fingerprint = compute_pin_image_fingerprint(&image);
    PinHostInstance {
        pin_id,
        hwnd_raw: 0,
        rect,
        base_width: base_w,
        base_height: base_h,
        dpi: dpi.max(96),
        opacity: opacity.clamp(0.1, 1.0),
        zoom_scale: zoom_scale.clamp(0.1, 16.0),
        collapsed,
        always_on_top: true,
        locked,
        click_through,
        all_hidden: false,
        group_id,
        sidecar_key,
        clipboard_item_id: 0,
        content_hash: String::new(),
        image,
        clean_base_image: None,
        image_slot: None,
        transformed_cache: None,
        lod_cache: None,
        rotation_deg: 0,
        flip_h: false,
        flip_v: false,
        grayscale: false,
        inverted: false,
        double_click_action: defaults.double_click_action,
        middle_click_action: defaults.middle_click_action,
        toolbar_trigger_mode: defaults.toolbar_trigger_mode,
        unfolded_rect: None,
        fold_capsule_moved: false,
        fold_crop_plan: None,
        fold_thumb_mode: defaults.fold_thumb_mode,
        fold_hover_since_ms: 0,
        ocr_lines: Vec::new(),
        ocr_loading: false,
        ocr_selection_mode: false,
        ocr_drag_start: None,
        ocr_drag_end: None,
        ocr_selected_rects: Vec::new(),
        ocr_selected_text: String::new(),
        markup_elements: Vec::new(),
        undo_stack: Vec::new(),
        redo_stack: Vec::new(),
        history_images: Vec::new(),
        history_index: 0,
        translate_state: TranslateSessionState {
            target_lang: target_lang.clone(),
            ..Default::default()
        },
        text_replace_state: TextReplaceSessionState::default(),
        text_replace_mode: false,
        text_replace_bg_mode: TextReplaceBgMode::Auto,
        text_replace_font_delta: 0.0,
        text_replace_font_weight: 500,
        text_replace_edit_hwnd_raw: 0,
        is_text_card: false,
        pinned_source_text: String::new(),
        content_fingerprint: initial_fingerprint,
        card_corner_radius: defaults.corner_radius,
        live_ocr_auto_triggered: false,
        click_toolbar_pinned: false,
        crop_mode: false,
        crop_dragging: false,
        crop_client_start: None,
        crop_client_end: None,
        pre_crop_undo: None,
        color_pick_swatch: None,
        last_right_click_client_pt: None,
        pending_reedit_ctx: None,
        zoom_anchor_session: PinZoomAnchorSession::default(),
        wheel_accumulator: PinWheelAccumulator::default(),
        display_image_generation: 1,
        zoom_anim: PinZoomRuntimeState::default(),
        zoom_hud_text: String::new(),
        zoom_hud_until_ms: 0,
        last_metadata_sync_ms: 0,
        metadata_dirty: false,
        last_active_seq: 0,
        gif_animation: None,
        gif_scheduler: None,
        gif_source_path: None,
        gif_source_bytes: None,
        border_chrome: {
            let want_border =
                defaults.show_border && defaults.border_style != PinBorderStyle::None;
            PinBorderChromeWindow {
                hwnd_raw: 0,
                owner_pin_id: pin_id,
                visible: want_border || defaults.show_shadow,
                style: defaults.border_style,
                border_color_hex: defaults.border_color_hex.clone(),
                rect,
                show_border: want_border,
                show_shadow: defaults.show_shadow,
                force_border_override: false,
                hovered: false,
                focused: false,
            }
        },
        floating_bar: PinFloatingBarWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            floating_style,
            anchor_rect: rect,
            win_rect: rect,
            hover_action: None,
            hover_index: None,
            mode: PinFloatingBarKind::HoverToolbar,
            sticky: false,
            hover_outside_since_ms: 0,
        },
        context_menu: PinContextMenu {
            hwnd_raw: 0,
            submenu_hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            screen_x: rect.left,
            screen_y: rect.top,
            items: defaults.context_menu_items.clone(),
            hovered_header: None,
            hovered_item: None,
            dragging_slider: false,
            root_rect: RectI::default(),
            standalone_kind: PinSubmenuKind::None,
            active_submenu: PinContextSubmenuState::default(),
        },
        fold_peek: PinFoldPeekWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            peek_rect: rect,
        },
        note_caption: PinNoteCaptionWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: !note_text.is_empty(),
            caption: note_text.clone(),
            rect: RectI::new(rect.left, rect.bottom + 6, rect.right, rect.bottom + 36),
        },
        note_popup: PinNotePopup {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            open: false,
            draft_text: note_text,
            rect,
            opened_tick_ms: 0,
        },
        translate_bar: PinTranslateBarWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            target_lang,
            showing_translation: false,
            rect,
            hovered_button: None,
            ocr_script_mode: defaults.ocr_script_mode.clone(),
            hover_outside_since_ms: 0,
        },
    }
}

/// 将剪贴板文本或色值条目离线渲染为高分 D2D 微晶字签或专业色卡签 `ImageBuf`，供屏幕贴图直接上屏。
#[allow(dead_code)]
pub(crate) fn render_clipboard_text_or_color_pin_card(
    kind: &str,
    text: &str,
    color_hex: Option<&str>,
    _source_app: &str,
) -> Option<ImageBuf> {
    paste_coordinator::render_pin_text_or_color_card_with_blocks(kind, text, color_hex, None)
        .map(|card| card.image)
}

/// 从内存图像创建真实 `Tools3000_PinWindow` HWND（支持 85% 自动适配缩放、严格默认未分组与内存治理）。
pub fn create_pin_from_image(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    notify_p1: bool,
) -> Result<u64, String> {
    create_pin_from_image_with_clipboard_meta(
        requested_pin_id,
        image,
        rect,
        note_text,
        sidecar_key,
        0,
        String::new(),
        notify_p1,
    )
}

/// 从内存图像创建真实 `Tools3000_PinWindow` 并显式指定生成来源（例如 F1 原位区域截图 `RegionCaptureInPlace`）。
#[allow(dead_code)]
#[allow(clippy::too_many_arguments)]
pub fn create_pin_from_image_with_origin(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    origin: PinSpawnOrigin,
    notify_p1: bool,
) -> Result<u64, String> {
    create_pin_internal_with_origin(
        requested_pin_id,
        image,
        None,
        rect,
        note_text,
        sidecar_key,
        0,
        String::new(),
        Some(origin),
        notify_p1,
    )
}

/// 从内存图像创建真实 `Tools3000_PinWindow` 并绑定剪贴板来源元数据（支撑剪贴板 <-> 贴图双向备注同步）。
#[allow(clippy::too_many_arguments)]
pub fn create_pin_from_image_with_clipboard_meta(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    clipboard_item_id: u64,
    content_hash: String,
    notify_p1: bool,
) -> Result<u64, String> {
    create_pin_internal_with_origin(
        requested_pin_id,
        image,
        None,
        rect,
        note_text,
        sidecar_key,
        clipboard_item_id,
        content_hash,
        None,
        notify_p1,
    )
}

/// 从 GIF 动图字节流创建带实时帧调度的动态贴图（接入 `PinGifDecoder` 300 帧 / 64 MiB 硬保护）。
#[allow(dead_code)]
pub fn create_pin_from_gif_bytes(
    gif_bytes: &[u8],
    rect: Option<RectI>,
    note_text: String,
    notify_p1: bool,
) -> Result<u64, String> {
    let anim = PinGifDecoder::decode_bytes(gif_bytes)?;
    let first = anim
        .frames
        .first()
        .cloned()
        .ok_or_else(|| "decoded gif has no frames".to_string())?;
    let target_rect = rect.unwrap_or_else(|| {
        compute_smart_spawn_rect(
            first.width().max(64) as i32,
            first.height().max(64) as i32,
            None,
            None,
            None,
        )
    });
    let created_id = create_pin_internal_with_origin(
        None,
        first,
        Some(anim),
        target_rect,
        note_text,
        String::new(),
        0,
        String::new(),
        Some(PinSpawnOrigin::GifAnimation),
        notify_p1,
    )?;
    if let Ok(mut reg) = pin_registry().lock()
        && let Some(inst) = reg.instances.get_mut(&created_id)
    {
        inst.gif_source_bytes = Some(gif_bytes.to_vec());
    }
    Ok(created_id)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_pin_internal(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    gif_animation: Option<DecodedGifAnimation>,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    clipboard_item_id: u64,
    content_hash: String,
    notify_p1: bool,
) -> Result<u64, String> {
    create_pin_internal_with_origin(
        requested_pin_id,
        image,
        gif_animation,
        rect,
        note_text,
        sidecar_key,
        clipboard_item_id,
        content_hash,
        None,
        notify_p1,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn create_pin_internal_with_origin(
    requested_pin_id: Option<u64>,
    image: ImageBuf,
    gif_animation: Option<DecodedGifAnimation>,
    rect: RectI,
    note_text: String,
    sidecar_key: String,
    clipboard_item_id: u64,
    content_hash: String,
    origin_override: Option<PinSpawnOrigin>,
    notify_p1: bool,
) -> Result<u64, String> {
    let pin_id = requested_pin_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| NEXT_PIN_ID.fetch_add(1, Ordering::AcqRel));
    let floating_style = OverlayThemeHub::global().current_floating_style();

    let work = query_work_area_for_rect(rect);
    let img_w = image.width().max(1) as i32;
    let img_h = image.height().max(1) as i32;
    let origin_kind = origin_override.unwrap_or_else(|| {
        if gif_animation.is_some() {
            PinSpawnOrigin::GifAnimation
        } else if sidecar_key.starts_with("sc_") {
            // F1 原地截图贴图链与独立原位编辑贴图严格保持 1:1 像素对齐
            PinSpawnOrigin::RegionCaptureInPlace
        } else if sidecar_key.starts_with("scroll_") {
            PinSpawnOrigin::LongCapture
        } else if sidecar_key.starts_with("collage_") {
            PinSpawnOrigin::Collage
        } else if rect.width() == img_w
            && rect.height() == img_h
            && (img_w > work.width() || img_h > work.height())
        {
            PinSpawnOrigin::ClipboardImage
        } else {
            PinSpawnOrigin::ImageFile
        }
    });
    let auto_fit_enabled = PinRuntimePreferences::load().auto_fit_oversized;
    let dpi_scale = compute_effective_ui_scale_for_point((
        rect.left + rect.width() / 2,
        rect.top + rect.height() / 2,
    ))
    .clamp(1.0, 3.5);
    let auto_fit = PinAutoFitPolicy::compute_initial_scale(
        img_w,
        img_h,
        work.width(),
        work.height(),
        dpi_scale,
        origin_kind,
        auto_fit_enabled,
    );
    let fit_scale = auto_fit.scale;
    let fitted_rect = if origin_kind == PinSpawnOrigin::RegionCaptureInPlace && !auto_fit.fitted {
        rect
    } else {
        let target_w = ((rect.width().max(1) as f32) * fit_scale).round().max(48.0) as i32;
        let target_h = ((rect.height().max(1) as f32) * fit_scale).round().max(48.0) as i32;
        let cx = rect.left + (rect.width() - target_w) / 2;
        let cy = rect.top + (rect.height() - target_h) / 2;
        let clamped_x = if work.width() >= target_w {
            cx.clamp(work.left, work.right - target_w)
        } else {
            work.left
        };
        let clamped_y = if work.height() >= target_h {
            cy.clamp(work.top, work.bottom - target_h)
        } else {
            work.top
        };
        RectI::from_xywh(clamped_x, clamped_y, target_w, target_h)
    };

    // 新建贴图严格默认未分组 (`""`)，不自动强行塞进任何分组
    let mut inst = build_pin_host_instance(
        pin_id,
        fitted_rect,
        96,
        1.0,
        fit_scale,
        false,
        false,
        false,
        String::new(),
        note_text,
        sidecar_key,
        image,
        floating_style,
    );
    inst.clipboard_item_id = clipboard_item_id;
    inst.content_hash = content_hash;
    if let Some(anim) = gif_animation {
        inst.gif_scheduler = Some(GifPlaybackScheduler::from_animation(&anim));
        inst.gif_animation = Some(anim);
    }
    sync_pin_main_window(&mut inst, false)?;
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(&mut inst);
    }
    if notify_p1 {
        notify_host_upsert_pin_bgra(&inst);
    }

    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.ensure_group_bar_mode_loaded();
        let seq = reg.next_active_seq();
        inst.last_active_seq = seq;
        let _ = reg.pin_manager.pins().len();
        reg.instances.insert(pin_id, inst);
        let _ = reg.enforce_memory_budget_locked();
    }
    refresh_global_group_bar_window();
    Ok(pin_id)
}

/// 接入 `PinSpawnCalculator` + `PinCascadeTracker` 求解智能避让落点（多贴图不重叠、避让剪贴板面板）。
pub(crate) fn compute_smart_spawn_rect(
    w: i32,
    h: i32,
    cursor_override: Option<(i32, i32)>,
    avoid_rect: Option<RectI>,
    work_override: Option<RectI>,
) -> RectI {
    compute_smart_spawn_rect_with_stack(w, h, cursor_override, avoid_rect, work_override, false)
}

/// 接入 `PinSpawnCalculator` + `PinCascadeTracker` 求解智能避让落点（文本/色卡支持垂直便签栈无遮挡堆叠）。
pub(crate) fn compute_smart_spawn_rect_with_stack(
    w: i32,
    h: i32,
    cursor_override: Option<(i32, i32)>,
    avoid_rect: Option<RectI>,
    work_override: Option<RectI>,
    stack_vertically_on_intersect: bool,
) -> RectI {
    let cursor_pt = cursor_override.unwrap_or_else(|| {
        let mut pt = windows::Win32::Foundation::POINT::default();
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok() {
            (pt.x, pt.y)
        } else {
            let wa = query_primary_work_area();
            (wa.left + wa.width() / 2, wa.top + wa.height() / 2)
        }
    });
    let work = work_override.unwrap_or_else(|| {
        query_work_area_for_rect(RectI::from_xywh(cursor_pt.0, cursor_pt.1, 1, 1))
    });
    let ui_scale = compute_effective_ui_scale_for_point(cursor_pt).clamp(1.0, 3.0);

    let (existing_pins, cascade_slot) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let existing: Vec<RectI> = reg
            .instances
            .values()
            .filter(|p| !p.all_hidden)
            .map(|p| p.rect)
            .collect();
        let slot = reg.cascade_tracker.next_slot(now_epoch_ms());
        (existing, slot)
    };

    let origin = if avoid_rect.is_some() {
        PinSpawnCalculator::compute_cascaded_origin(
            w,
            h,
            work,
            avoid_rect,
            cascade_slot,
            ui_scale,
        )
    } else {
        PinSpawnCalculator::calculate(&PinSpawnInput {
            image_width: w,
            image_height: h,
            cursor: PointI::new(cursor_pt.0, cursor_pt.1),
            work_area: work,
            virtual_screen: work,
            existing_pins,
            cascade_offset: (28.0 * ui_scale).round() as i32,
            stack_vertically_on_intersect,
            stack_gap: (8.0 * ui_scale).round().max(4.0) as i32,
            ..Default::default()
        })
    };
    RectI::from_xywh(origin.x, origin.y, w.max(32), h.max(32))
}

/// 从 P1 SHM 映射、磁盘图片/GIF 路径、剪贴板文本/色卡或系统剪贴板多格式与历史队列创建真实 `Tools3000_PinWindow`。
pub fn create_pin_from_shm_or_clipboard(payload: &serde_json::Value) -> Result<u64, String> {
    let pin_id = payload.get("pinId").and_then(|v| v.as_u64());
    let shm_name = payload
        .get("shmMappingName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let image_path = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .or_else(|| payload.get("filePath"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");
    let kind = payload
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let text = payload
        .get("text")
        .or_else(|| payload.get("content"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let color_hex = payload
        .get("colorHex")
        .or_else(|| payload.get("color"))
        .and_then(|v| v.as_str());
    let hotkey_uses_shift = payload
        .get("hotkeyUsesShift")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let note = payload
        .get("noteText")
        .or_else(|| payload.get("note"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let sidecar_key = payload
        .get("sidecarKey")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let clipboard_item_id = payload
        .get("clipboardItemId")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let content_hash = payload
        .get("contentHash")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let auto_ocr = payload
        .get("autoOcr")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let auto_translate = payload
        .get("autoTranslate")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let has_explicit_source = !shm_name.is_empty()
        || !image_path.is_empty()
        || color_hex.is_some_and(|c| !c.trim().is_empty())
        || kind.eq_ignore_ascii_case("color")
        || !text.trim().is_empty();

    // 全局 F3 / 托盘贴图 / 触发角贴图（无显式载荷）：统一走世界级多格式剪贴板 + 连续历史回溯协调器
    if !has_explicit_source {
        let created_id =
            paste_coordinator::paste_next_history_or_clipboard_live(hotkey_uses_shift, None)?;
        if auto_ocr {
            edit_and_ocr::toggle_pin_ocr_mode(created_id);
        } else if auto_translate {
            edit_and_ocr::start_pin_inplace_translate(created_id, None);
        }
        return Ok(created_id);
    }

    let mut decoded_gif: Option<DecodedGifAnimation> = None;
    let mut gif_source_path: Option<PathBuf> = None;
    let mut is_text_card = false;
    let mut pinned_source_text = String::new();
    let mut card_corner_radius = 0.0f32;
    let mut precomputed_ocr_lines: Vec<OcrLineBox> = Vec::new();
    let (img, already_in_shm) = if !shm_name.is_empty() {
        let mapped = read_bgra_frame_from_shm(shm_name)?;
        (mapped.image, true)
    } else if !image_path.is_empty() {
        let p = Path::new(image_path);
        if PinGifDecoder::has_gif_extension(p)
            && let Ok(anim) = PinGifDecoder::decode_file(p)
            && anim.is_valid()
        {
            let first = anim.frames[0].clone();
            if anim.frame_count() > 1 {
                decoded_gif = Some(anim);
                gif_source_path = Some(p.to_path_buf());
            }
            (first, false)
        } else {
            let decoded = crate::capture::collage_editor::decode_image_file_wic(image_path)
                .ok_or_else(|| format!("decode_image_file_wic failed for {image_path}"))?;
            (decoded, false)
        }
    } else {
        is_text_card = true;
        let rendered = paste_coordinator::render_pin_text_or_color_card_with_blocks(
            kind, text, color_hex, None,
        )
        .ok_or_else(|| "render clipboard text/color pin card failed".to_string())?;
        pinned_source_text = rendered.source_text;
        card_corner_radius = rendered.corner_radius_px;
        precomputed_ocr_lines = rendered.precomputed_ocr_lines;
        (rendered.image, false)
    };

    let drop_x = payload.get("dropX").and_then(|v| v.as_i64()).map(|v| v as i32);
    let drop_y = payload.get("dropY").and_then(|v| v.as_i64()).map(|v| v as i32);
    let avoid_rect = payload.get("avoidRect").and_then(|r| {
        let ax = r.get("x").or_else(|| r.get("left")).and_then(|v| v.as_i64())? as i32;
        let ay = r.get("y").or_else(|| r.get("top")).and_then(|v| v.as_i64())? as i32;
        let aw = r
            .get("width")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .or_else(|| r.get("right").and_then(|v| v.as_i64()).map(|rr| rr as i32 - ax))?;
        let ah = r
            .get("height")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32)
            .or_else(|| r.get("bottom").and_then(|v| v.as_i64()).map(|bb| bb as i32 - ay))?;
        (aw > 0 && ah > 0).then_some(RectI::from_xywh(ax, ay, aw, ah))
    });

    let w = img.width().max(32) as i32;
    let h = img.height().max(32) as i32;
    let rect = if let Some(r) = payload.get("rect") {
        let work = query_work_area_for_rect(RectI::from_xywh(
            r.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            r.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32,
            1,
            1,
        ));
        let default_x = work.left + (work.width() - w.min(work.width())) / 2;
        let default_y = work.top + (work.height() - h.min(work.height())) / 2;
        let x = r.get("x").and_then(|v| v.as_i64()).unwrap_or(default_x as i64) as i32;
        let y = r.get("y").and_then(|v| v.as_i64()).unwrap_or(default_y as i64) as i32;
        let rw = r.get("width").and_then(|v| v.as_i64()).unwrap_or(w as i64) as i32;
        let rh = r.get("height").and_then(|v| v.as_i64()).unwrap_or(h as i64) as i32;
        RectI::new(x, y, x + rw.max(32), y + rh.max(32))
    } else if let (Some(dx), Some(dy)) = (drop_x, drop_y) {
        let x = dx - w / 2;
        let y = dy - h / 2;
        RectI::new(x, y, x + w, y + h)
    } else {
        compute_smart_spawn_rect_with_stack(w, h, None, avoid_rect, None, is_text_card)
    };

    let content_fp = compute_pin_content_fingerprint(
        &img,
        &pinned_source_text,
        gif_source_path.as_deref().and_then(|p| p.to_str()),
    );
    let spawn_origin = if decoded_gif.is_some() {
        Some(PinSpawnOrigin::GifAnimation)
    } else if is_text_card {
        Some(PinSpawnOrigin::TextCard)
    } else if !image_path.is_empty() {
        Some(PinSpawnOrigin::ImageFile)
    } else {
        None
    };
    let created_id = create_pin_internal_with_origin(
        pin_id,
        img,
        decoded_gif,
        rect,
        note,
        sidecar_key,
        clipboard_item_id,
        content_hash,
        spawn_origin,
        !already_in_shm,
    )?;

    if let Ok(mut reg) = pin_registry().lock()
        && let Some(inst) = reg.instances.get_mut(&created_id)
    {
        inst.content_fingerprint = content_fp;
        inst.card_corner_radius = card_corner_radius;
        if is_text_card {
            inst.is_text_card = true;
            inst.pinned_source_text = pinned_source_text;
            if !precomputed_ocr_lines.is_empty() {
                inst.ocr_lines = precomputed_ocr_lines;
            }
            inst.live_ocr_auto_triggered = true;
        }
        if gif_source_path.is_some() {
            inst.gif_source_path = gif_source_path;
        }
    }

    if auto_ocr {
        edit_and_ocr::toggle_pin_ocr_mode(created_id);
    } else if auto_translate {
        edit_and_ocr::start_pin_inplace_translate(created_id, None);
    }
    Ok(created_id)
}

pub fn toggle_all_pins_visibility() {
    let active_zoom_pins: Vec<u64> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .iter()
            .filter(|(_, p)| p.zoom_anim.stage_active || p.zoom_anim.animating || p.zoom_anim.refine_pending)
            .map(|(&id, _)| id)
            .collect()
    };
    for pid in active_zoom_pins {
        stop_pin_zoom_session(pid, false, false);
    }
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.all_hidden_flag = !reg.all_hidden_flag;
        let hide = reg.all_hidden_flag;
        for inst in reg.instances.values_mut() {
            inst.all_hidden = hide;
            if hide {
                hide_batch.push_pin_aux(inst);
                hide_batch.push_pin_main(inst);
            } else {
                inst.ensure_hot_image_materialized();
                let _ = sync_pin_main_window(inst, true);
                if inst.border_chrome.visible && !inst.collapsed {
                    let _ = sync_pin_border_chrome(inst);
                }
            }
        }
        let _ = reg.enforce_memory_budget_locked();
    }
    hide_batch.execute_unlocked();
    refresh_global_group_bar_window();
}

pub fn hide_all_pins() {
    let active_zoom_pins: Vec<u64> = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .iter()
            .filter(|(_, p)| p.zoom_anim.stage_active || p.zoom_anim.animating || p.zoom_anim.refine_pending)
            .map(|(&id, _)| id)
            .collect()
    };
    for pid in active_zoom_pins {
        stop_pin_zoom_session(pid, false, false);
    }
    let mut hide_batch = PinHideBatch::default();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.all_hidden_flag = true;
        for inst in reg.instances.values_mut() {
            inst.all_hidden = true;
            hide_batch.push_pin_aux(inst);
            hide_batch.push_pin_main(inst);
        }
        let _ = reg.enforce_memory_budget_locked();
    }
    hide_batch.execute_unlocked();
    refresh_global_group_bar_window();
}

/// 显式设置全部贴图隐藏状态（幂等：`hide == false` 时仅在当前全隐藏态恢复显示）。
pub fn set_all_pins_hidden(hide: bool) {
    let currently_hidden = pin_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .all_hidden_flag;
    if hide {
        if !currently_hidden {
            hide_all_pins();
        }
    } else if currently_hidden {
        toggle_all_pins_visibility();
    }
}

/// 锁内采集待隐藏的贴图 HWND 批次，严格在 `drop(reg)` 释放 `pin_registry()` 后统一调用 Win32 `ShowWindow(SW_HIDE)`，
/// 彻底杜绝前台聚焦贴图同步派发 `WM_KILLFOCUS` 导致的同线程自死锁。
#[derive(Default)]
pub(crate) struct PinHideBatch {
    targets: Vec<(String, usize)>,
}

impl PinHideBatch {
    pub fn push(&mut self, tag: String, hwnd_raw: usize) {
        if hwnd_raw != 0 {
            self.targets.push((tag, hwnd_raw));
        }
    }

    pub fn push_pin_main(&mut self, inst: &PinHostInstance) {
        self.push(format!("pin_{}", inst.pin_id), inst.hwnd_raw);
    }

    pub fn push_pin_context_menu(&mut self, inst: &mut PinHostInstance) {
        inst.context_menu.visible = false;
        inst.context_menu.standalone_kind = PinSubmenuKind::None;
        inst.context_menu.active_submenu.visible = false;
        inst.context_menu.active_submenu.kind = PinSubmenuKind::None;
        inst.context_menu.active_submenu.hovered_index = None;
        self.push(format!("pin_menu_{}", inst.pin_id), inst.context_menu.hwnd_raw);
        self.push(
            format!("pin_submenu_{}", inst.pin_id),
            inst.context_menu.submenu_hwnd_raw,
        );
    }

    pub fn push_pin_text_replace_edit(&mut self, inst: &mut PinHostInstance) {
        let tr_raw =
            crate::capture::pin_window_native::mark_pin_text_replace_edit_popup_closed(inst);
        self.push(format!("pin_tr_edit_{}", inst.pin_id), tr_raw);
    }

    pub fn push_pin_aux(&mut self, inst: &mut PinHostInstance) {
        self.push_pin_context_menu(inst);
        self.push_pin_text_replace_edit(inst);
        if inst.note_popup.hwnd_raw != 0 {
            inst.note_popup.open = false;
            crate::capture::pin_window_native::mark_pin_note_popup_closed(inst.note_popup.hwnd_raw);
            self.push(
                format!("pin_note_popup_{}", inst.pin_id),
                inst.note_popup.hwnd_raw,
            );
        }
        self.push(format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
        self.push(format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
        self.push(format!("pin_border_{}", inst.pin_id), inst.border_chrome.hwnd_raw);
        self.push(format!("pin_tr_{}", inst.pin_id), inst.translate_bar.hwnd_raw);
        self.push(format!("pin_fold_{}", inst.pin_id), inst.fold_peek.hwnd_raw);
    }

    pub fn execute_unlocked(self) {
        for (tag, raw) in self.targets {
            hide_native_window(&tag, raw);
        }
    }
}

/// 接入 `compute_adaptive_pin_grid_tile_layout`：对当前可见贴图执行不重叠自适应网格整理。
pub fn arrange_all_pins() {
    let filter = {
        pin_registry()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .global_group_bar
            .active_filter
    };
    arrange_pins_matching_filter(filter);
}

/// 对指定分组贴图执行自适应不重叠网格整理。
#[allow(dead_code)]
pub fn arrange_group_pins(group_id: i32) {
    arrange_pins_matching_filter(group_id);
}

fn arrange_pins_matching_filter(filter: i32) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut ids: Vec<u64> = reg
        .instances
        .iter()
        .filter(|(_, inst)| {
            if inst.all_hidden {
                return false;
            }
            if filter == -1 {
                true
            } else if filter == 0 {
                inst.group_id.trim().is_empty() || inst.group_id == "0"
            } else {
                inst.group_id == filter.to_string()
            }
        })
        .map(|(id, _)| *id)
        .collect();
    if ids.is_empty() {
        return;
    }
    ids.sort_unstable();

    let work = ids
        .first()
        .and_then(|id| reg.instances.get(id))
        .map(|inst| query_work_area_for_rect(inst.rect))
        .unwrap_or_else(query_primary_work_area);
    let ui_scale =
        compute_effective_ui_scale_for_point((work.left + work.width() / 2, work.top + 40))
            .clamp(1.0, 3.0);
    let reserve_top = reg.global_group_bar.visible;

    let inputs: Vec<PinGridItemInput> = ids
        .iter()
        .filter_map(|id| reg.instances.get(id))
        .map(|inst| PinGridItemInput {
            width: if inst.collapsed {
                inst.rect.width().max(32)
            } else {
                inst.base_width.max(32)
            },
            height: if inst.collapsed {
                inst.rect.height().max(32)
            } else {
                inst.base_height.max(32)
            },
            preserve_size: inst.collapsed,
        })
        .collect();

    let cells = compute_adaptive_pin_grid_tile_layout(work, &inputs, ui_scale, reserve_top);

    for (id, cell) in ids.into_iter().zip(cells) {
        if let Some(inst) = reg.instances.get_mut(&id) {
            inst.rect = cell;
            if !inst.collapsed && inst.base_width > 0 {
                inst.zoom_scale = (cell.width() as f32 / inst.base_width as f32).clamp(0.1, 10.0);
            }
            let _ = sync_pin_main_window(inst, true);
            if inst.border_chrome.visible && !inst.collapsed {
                let _ = sync_pin_border_chrome(inst);
            }
            if inst.floating_bar.visible && !inst.collapsed && !inst.note_popup.open {
                let _ = sync_pin_floating_bar(inst);
            }
            if inst.translate_bar.visible && !inst.collapsed {
                let _ = sync_pin_translate_bar_window(inst);
            }
            let _ = sync_pin_note_caption_window(inst);
            notify_host_update_pin_metadata(inst, true);
        }
    }
}

/// 主动触发 `PinMemoryGovernor` 热冷分级内存治理（返回 `(降冷张数, 释放热字节)`）。
#[allow(dead_code)]
pub fn enforce_pin_memory_budget() -> (usize, u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.enforce_memory_budget_locked()
}

pub fn undo_close_last_pin() -> Option<u64> {
    let snap = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.last_closed_stack.pop()
    }?;
    let floating_style = OverlayThemeHub::global().current_floating_style();
    let mut inst = build_pin_host_instance(
        snap.pin_id,
        snap.rect,
        snap.dpi,
        snap.opacity,
        snap.zoom_scale,
        false,
        false,
        false,
        snap.group_id,
        snap.note_text,
        snap.sidecar_key,
        snap.image,
        floating_style,
    );
    inst.clipboard_item_id = snap.clipboard_item_id;
    inst.content_hash = snap.content_hash;
    inst.clean_base_image = snap.clean_base_image;
    inst.markup_elements = snap.markup_elements;
    inst.rotation_deg = snap.rotation_deg;
    inst.flip_h = snap.flip_h;
    inst.flip_v = snap.flip_v;
    inst.grayscale = snap.grayscale;
    inst.inverted = snap.inverted;
    inst.is_text_card = snap.is_text_card;
    inst.pinned_source_text = snap.pinned_source_text;
    inst.gif_source_path = snap.gif_source_path;
    inst.rebuild_transformed_cache();
    let _ = sync_pin_main_window(&mut inst, false);
    if inst.border_chrome.visible {
        let _ = sync_pin_border_chrome(&mut inst);
    }
    notify_host_upsert_pin_bgra(&inst);
    notify_host_update_pin_metadata(&inst, true);
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let seq = reg.next_active_seq();
        inst.last_active_seq = seq;
        let _ = reg.pin_manager.pins().len();
        reg.instances.insert(inst.pin_id, inst);
        let _ = reg.enforce_memory_budget_locked();
    }
    refresh_global_group_bar_window();
    Some(snap.pin_id)
}

pub fn show_group_bar(group_id: &str, color_hex: &str, bar_rect: RectI, member_count: usize) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let _ = reg.group_manager.active_filter;
    let bar = reg
        .group_bars
        .entry(group_id.to_string())
        .or_insert_with(|| PinGroupBarOverlay {
            hwnd_raw: 0,
            group_id: group_id.to_string(),
            group_color_hex: color_hex.to_string(),
            visible: true,
            bar_rect,
            member_count,
        });
    bar.visible = true;
    bar.bar_rect = bar_rect;
    bar.member_count = member_count;
    let _ = sync_pin_group_bar_window(&mut bar.hwnd_raw, group_id, member_count, bar_rect, true);
}

pub fn close_pin_window(pin_id: u64) -> bool {
    stop_pin_zoom_session(pin_id, false, false);
    let removed = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.remove(&pin_id)
    };
    if let Some(mut inst) = removed {
        inst.ensure_hot_image_materialized();
        let snap = PinClosedSnapshot {
            pin_id: inst.pin_id,
            rect: inst.rect,
            dpi: inst.dpi,
            opacity: inst.opacity,
            zoom_scale: inst.zoom_scale,
            group_id: inst.group_id.clone(),
            note_text: inst.note_caption.caption.clone(),
            sidecar_key: inst.sidecar_key.clone(),
            clipboard_item_id: inst.clipboard_item_id,
            content_hash: inst.content_hash.clone(),
            image: inst.image.clone(),
            clean_base_image: inst.clean_base_image.clone(),
            markup_elements: inst.markup_elements.clone(),
            rotation_deg: inst.rotation_deg,
            flip_h: inst.flip_h,
            flip_v: inst.flip_v,
            grayscale: inst.grayscale,
            inverted: inst.inverted,
            is_text_card: inst.is_text_card,
            pinned_source_text: inst.pinned_source_text.clone(),
            gif_source_path: inst.gif_source_path.clone(),
        };
        let hwnd = HWND(inst.hwnd_raw as *mut _);
        destroy_and_clear_pin_host_windows(&mut inst);
        mark_window_hidden(&format!("pin_{pin_id}"), hwnd, now_epoch_ms());
        if let Ok(mut reg) = pin_registry().lock() {
            if reg.last_closed_stack.len() >= 16 {
                reg.last_closed_stack.remove(0);
            }
            reg.last_closed_stack.push(snap);
        }
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host("pin.closed", json!({ "pinId": pin_id }));
        }
        refresh_global_group_bar_window();
        true
    } else {
        false
    }
}

pub fn close_other_pins(keep_pin_id: u64) {
    let ids: Vec<u64> = {
        pin_registry()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .instances
            .keys()
            .copied()
            .filter(|&id| id != keep_pin_id)
            .collect()
    };
    for id in ids {
        let _ = close_pin_window(id);
    }
}

pub fn close_all_pins() {
    let ids: Vec<u64> = {
        pin_registry()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .instances
            .keys()
            .copied()
            .collect()
    };
    for id in ids {
        let _ = close_pin_window(id);
    }
}

pub fn live_pin_count() -> usize {
    pin_registry()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .instances
        .len()
}

/// 推进全部 GIF 动图贴图帧调度器，切帧时真实更新图像帧并刷新主贴图窗。
pub fn tick_gif_animations(delta_ms: u32) -> usize {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut advanced = 0usize;
    for inst in reg.instances.values_mut() {
        if inst.all_hidden {
            continue;
        }
        let next_idx = if let Some(ref mut sched) = inst.gif_scheduler
            && sched.advance(delta_ms)
        {
            Some(sched.current_frame())
        } else {
            None
        };
        if let Some(frame_idx) = next_idx {
            if let Some(frame) = inst
                .gif_animation
                .as_ref()
                .and_then(|anim| anim.frames.get(frame_idx))
                .cloned()
            {
                inst.image = frame;
                inst.rebuild_transformed_cache();
                if inst.zoom_anim.stage_active {
                    let pid = inst.pin_id;
                    let gen_id = inst.display_image_generation;
                    inst.with_active_render_image(|img| {
                        let _ = refresh_pin_zoom_stage_texture_if_active(pid, gen_id, img);
                    });
                } else if inst.hwnd_raw != 0 {
                    let _ = sync_pin_main_window(inst, true);
                }
            }
            advanced += 1;
        }
    }
    advanced
}

/// 将已恢复的 Sidecar 无损矢量载荷（干净底图、矢量列表、无水印渲染图与底图哈希）写回指定 `PinHostInstance`。
/// 供 `restore_pin_sidecar_for_f3` 与 1B `ipc_dispatch.rs` 无缝调用。
pub fn apply_restored_sidecar_to_pin(pin_id: u64, restored: &RestoredSidecarPin) -> bool {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return false;
    };
    inst.clean_base_image = Some(restored.clean_base.clone());
    inst.markup_elements = restored.elements.clone();
    inst.image = restored.clean_rendered.clone();
    if !restored.base_hash.is_empty() {
        inst.sidecar_key = restored.base_hash.clone();
    }
    inst.sync_hot_image_slot();
    inst.rebuild_transformed_cache();
    if !inst.all_hidden && inst.hwnd_raw != 0 {
        let _ = sync_pin_main_window(inst, true);
    }
    true
}

/// F3 查 `MarkupSidecarStore` 离线恢复无水印可编辑图层，并立即写回 `PinHostInstance`（不再丢弃恢复结果）。
pub fn restore_pin_sidecar_for_f3(
    store: &MarkupSidecarStore,
    pin_id: u64,
) -> Option<RestoredSidecarPin> {
    let image = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id)?;
        inst.ensure_hot_image_materialized();
        inst.image.clone()
    };
    let restored = store.restore_clean_pin_from_sidecar(&image).ok().flatten()?;
    let _ = apply_restored_sidecar_to_pin(pin_id, &restored);
    Some(restored)
}
