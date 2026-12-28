//! 贴图原生窗口家族全量宿主池 (`capture/pin_windows/mod.rs`)。
//!
//! 覆盖全部贴图家族 9 类真实 Win32 HWND + D2D 渲染：
//!   1. `Tools3000_PinWindow`（主贴图窗 + F3 Sidecar 还原 + 50ms SHM 原地重建 `SWP_NOACTIVATE`）
//!   2. `Tools3000_PinBorderChromeWindow`（外扩柔光边框高亮窗）
//!   3. `Tools3000_PinFloatingBarWindow`（`FloatingGlassBar` 纯矢量悬浮操作栏）
//!   4. `Tools3000_PinContextMenu`（16 语种微晶右键菜单 + 滑块 + 级联子菜单）
//!   5. `Tools3000_PinGroupBarOverlay`（分组导览彩色胶囊栏）
//!   6. `Tools3000_PinFoldPeekWindow`（折叠胶囊悬停 >120ms 高清局部偷窥窗）
//!   7. `Tools3000_PinNoteCaptionWindow` & 8. `Tools3000_PinNotePopup`（不抢焦备注字幕条与原生 EDIT 编辑窗）
//!   9. `Tools3000_PinTranslateBarWindow`（贴图原位翻译控制条）

pub mod actions;
pub mod ledger_sync;

pub use actions::*;
pub use ledger_sync::*;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_capture_markup::{MarkupSidecarStore, RestoredSidecarPin};
use t3k_capture_pin::{
    GifPlaybackScheduler, PinAutoFitPolicy, PinBorderStyle, PinDoubleClickAction, PinFoldCropPlan,
    PinFoldThumbnailMode, PinGroupManager, PinManager, PinMiddleClickAction, PinSpawnOrigin,
    PinWheelAccumulator, PinZoomAnchorSession, apply_image_transforms_bgra,
};
use t3k_graphics::{FloatingOverlayStyle, ImageBuf, RectI};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};

use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, TextReplaceSessionState, TranslateSessionState,
};
use crate::capture::pin_window_native::{
    destroy_pin_host_windows, read_clipboard_dib_as_image_buf, refresh_global_group_bar_window,
    sync_pin_group_bar_window, sync_pin_main_window, sync_pin_note_caption_window,
};
use crate::ipc_client::{OverlayIpcClient, delegate_to_worker, read_bgra_frame_from_shm};
use crate::native_win::{
    hide_native_window, load_sandbox_config, now_epoch_ms, query_primary_work_area,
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
            "auto_peek" => Self::AutoPeek,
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct PinFloatingBarWindow {
    pub hwnd_raw: usize,
    pub owner_pin_id: u64,
    pub visible: bool,
    pub floating_style: FloatingOverlayStyle,
    pub anchor_rect: RectI,
    pub hover_action: Option<String>,
    pub hover_index: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinSubmenuKind {
    None,
    Transform,
    Group,
    DoubleClickAction,
    #[allow(dead_code)]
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
    pub active_submenu: PinContextSubmenuState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinContextSubmenuState {
    pub kind: PinSubmenuKind,
    pub visible: bool,
    pub rect: RectI,
    pub hovered_index: Option<usize>,
}

impl Default for PinContextSubmenuState {
    fn default() -> Self {
        Self {
            kind: PinSubmenuKind::None,
            visible: false,
            rect: RectI::default(),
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
    pub transformed_cache: Option<ImageBuf>,
    pub rotation_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub grayscale: bool,
    pub inverted: bool,
    pub double_click_action: PinDoubleClickAction,
    pub middle_click_action: PinMiddleClickAction,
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
    pub translate_state: TranslateSessionState,
    pub text_replace_state: TextReplaceSessionState,
    pub text_replace_mode: bool,
    pub zoom_anchor_session: PinZoomAnchorSession,
    pub wheel_accumulator: PinWheelAccumulator,
    pub zoom_hud_text: String,
    pub zoom_hud_until_ms: u64,
    pub last_metadata_sync_ms: u64,
    pub metadata_dirty: bool,
    pub gif_scheduler: Option<GifPlaybackScheduler>,
    pub border_chrome: PinBorderChromeWindow,
    pub floating_bar: PinFloatingBarWindow,
    pub context_menu: PinContextMenu,
    pub fold_peek: PinFoldPeekWindow,
    pub note_caption: PinNoteCaptionWindow,
    pub note_popup: PinNotePopup,
    pub translate_bar: PinTranslateBarWindow,
}

impl PinHostInstance {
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
    #[allow(dead_code)]
    pub peek_until_ms: u64,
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
    pub last_closed_stack: Vec<PinClosedSnapshot>,
    pub all_hidden_flag: bool,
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
    pub rotation_deg: i32,
    pub flip_h: bool,
    pub flip_v: bool,
    pub grayscale: bool,
    pub inverted: bool,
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
    pub translate_target_lang: String,
    pub context_menu_items: Vec<String>,
}

impl PinHostDefaults {
    pub fn load_once() -> Self {
        let cfg = load_sandbox_config();
        let dbl_raw = cfg
            .get("capture")
            .and_then(|c| c.get("pinDoubleClickAction"))
            .and_then(|v| v.as_str())
            .unwrap_or("edit");
        let mid_raw = cfg
            .get("capture")
            .and_then(|c| c.get("pinMiddleClickAction"))
            .and_then(|v| v.as_str())
            .unwrap_or("reset_scale");
        let fold_raw = cfg
            .get("capture")
            .and_then(|c| c.get("pinFoldThumbnailMode"))
            .and_then(|v| v.as_str())
            .unwrap_or("smart");
        let tr_raw = cfg
            .get("capture")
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
        transformed_cache: None,
        rotation_deg: 0,
        flip_h: false,
        flip_v: false,
        grayscale: false,
        inverted: false,
        double_click_action: defaults.double_click_action,
        middle_click_action: defaults.middle_click_action,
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
        translate_state: TranslateSessionState {
            target_lang: target_lang.clone(),
            ..Default::default()
        },
        text_replace_state: TextReplaceSessionState::default(),
        text_replace_mode: false,
        zoom_anchor_session: PinZoomAnchorSession::default(),
        wheel_accumulator: PinWheelAccumulator::default(),
        zoom_hud_text: String::new(),
        zoom_hud_until_ms: 0,
        last_metadata_sync_ms: 0,
        metadata_dirty: false,
        gif_scheduler: None,
        border_chrome: PinBorderChromeWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            style: PinBorderStyle::SoftGlow,
            border_color_hex: "#3b82f6".to_string(),
            rect,
        },
        floating_bar: PinFloatingBarWindow {
            hwnd_raw: 0,
            owner_pin_id: pin_id,
            visible: false,
            floating_style,
            anchor_rect: rect,
            hover_action: None,
            hover_index: None,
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
        },
    }
}

/// 将剪贴板文本或色值条目离线渲染为高分 D2D 卡片 `ImageBuf`，供屏幕贴图直接上屏。
fn render_clipboard_text_or_color_pin_card(
    kind: &str,
    text: &str,
    color_hex: Option<&str>,
    source_app: &str,
) -> Option<ImageBuf> {
    use crate::overlays::clipboard_hover_preview::{
        ClipboardHoverPreviewItem, ClipboardHoverPreviewSceneModel, HoverPreviewKind,
        render_clipboard_hover_preview_scene_d2d,
    };
    use crate::overlays::shared_ui::overlay_theme_parts;
    use crate::visual_snapshot::render_d2d_offscreen_premul;

    let is_color = kind.eq_ignore_ascii_case("color")
        || color_hex.is_some_and(|c| !c.trim().is_empty());
    let (card_w, card_h, item) = if is_color {
        let hex = color_hex
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| text.trim());
        (
            320u32,
            228u32,
            ClipboardHoverPreviewItem {
                kind: HoverPreviewKind::Color,
                content: text.to_string(),
                color_hex: hex.to_string(),
                source_app: source_app.to_string(),
                ..Default::default()
            },
        )
    } else {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let line_count = trimmed.lines().count().max(1);
        let wrapped: usize = trimmed
            .lines()
            .take(28)
            .map(|ln| ln.chars().count().max(1).div_ceil(48))
            .sum();
        let h = ((108 + wrapped.max(line_count).clamp(2, 22) * 20) as u32).clamp(156, 520);
        (
            460u32,
            h,
            ClipboardHoverPreviewItem {
                kind: HoverPreviewKind::Text,
                content: trimmed.to_string(),
                source_app: source_app.to_string(),
                char_count: trimmed.chars().count(),
                line_count,
                ..Default::default()
            },
        )
    };

    let (_, palette, style) = overlay_theme_parts();
    let model = ClipboardHoverPreviewSceneModel { item, scale: 1.0 };
    crate::native_win::with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, card_w, card_h, |rt| {
            render_clipboard_hover_preview_scene_d2d(
                gfx,
                rt,
                card_w as f32,
                card_h as f32,
                &model,
                &palette,
                style,
                None,
            );
        })
        .ok()
    })
    .flatten()
}

/// 从内存图像创建真实 `Tools3000_PinWindow` HWND（支持 85% 自动适配缩放并通知 P1 上账 SHM）。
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
    let pin_id = requested_pin_id
        .filter(|&id| id != 0)
        .unwrap_or_else(|| NEXT_PIN_ID.fetch_add(1, Ordering::AcqRel));
    let floating_style = OverlayThemeHub::global().current_floating_style();

    let work = query_work_area_for_rect(rect);
    let img_w = image.width().max(1) as i32;
    let img_h = image.height().max(1) as i32;
    let origin_kind = if rect.width() == img_w && rect.height() == img_h && (img_w > work.width() || img_h > work.height()) {
        PinSpawnOrigin::ClipboardImage
    } else {
        PinSpawnOrigin::ImageFile
    };
    let auto_fit = PinAutoFitPolicy::compute_initial_scale(
        img_w,
        img_h,
        work.width(),
        work.height(),
        1.0,
        origin_kind,
        true,
    );
    let fit_scale = if auto_fit.fitted {
        auto_fit.scale
    } else {
        let max_w = ((work.width() as f32) * 0.85).max(160.0);
        let max_h = ((work.height() as f32) * 0.85).max(120.0);
        (max_w / img_w as f32).min(max_h / img_h as f32).min(1.0)
    };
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
    let fitted_rect = RectI::from_xywh(clamped_x, clamped_y, target_w, target_h);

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
    sync_pin_main_window(&mut inst, false)?;
    if notify_p1 {
        notify_host_upsert_pin_bgra(&inst);
    }

    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let _ = reg.pin_manager.pins().len();
        reg.instances.insert(pin_id, inst);
    }
    refresh_global_group_bar_window();
    Ok(pin_id)
}

/// 从 P1 SHM 映射、磁盘图片路径、剪贴板文本/色卡或系统剪贴板 DIB 创建真实 `Tools3000_PinWindow`。
pub fn create_pin_from_shm_or_clipboard(payload: &serde_json::Value) -> Result<u64, String> {
    let pin_id = payload.get("pinId").and_then(|v| v.as_u64());
    let shm_name = payload
        .get("shmMappingName")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let image_path = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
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
    let source_app = payload
        .get("sourceApp")
        .and_then(|v| v.as_str())
        .unwrap_or("");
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

    let (img, already_in_shm) = if !shm_name.is_empty() {
        let mapped = read_bgra_frame_from_shm(shm_name)?;
        (mapped.image, true)
    } else if !image_path.is_empty() {
        let decoded = crate::capture::collage_editor::decode_image_file_wic(image_path)
            .ok_or_else(|| format!("decode_image_file_wic failed for {image_path}"))?;
        (decoded, false)
    } else if color_hex.is_some_and(|c| !c.trim().is_empty())
        || kind.eq_ignore_ascii_case("color")
        || !text.trim().is_empty()
    {
        let card = render_clipboard_text_or_color_pin_card(kind, text, color_hex, source_app)
            .ok_or_else(|| "render clipboard text/color pin card failed".to_string())?;
        (card, false)
    } else if let Some(clip) = read_clipboard_dib_as_image_buf() {
        (clip, false)
    } else {
        return Err("no SHM mapping, imagePath, text/color or CF_DIB bitmap available".to_string());
    };

    let drop_x = payload.get("dropX").and_then(|v| v.as_i64()).map(|v| v as i32);
    let drop_y = payload.get("dropY").and_then(|v| v.as_i64()).map(|v| v as i32);
    let work = if let Some(r) = payload.get("rect") {
        let rx = r.get("x").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        let ry = r.get("y").and_then(|v| v.as_i64()).unwrap_or(0) as i32;
        query_work_area_for_rect(RectI::from_xywh(rx, ry, 1, 1))
    } else if let (Some(dx), Some(dy)) = (drop_x, drop_y) {
        query_work_area_for_rect(RectI::from_xywh(dx, dy, 1, 1))
    } else {
        let mut pt = windows::Win32::Foundation::POINT::default();
        if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok() {
            query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1))
        } else {
            query_primary_work_area()
        }
    };
    let w = img.width().max(64) as i32;
    let h = img.height().max(64) as i32;
    let default_x = work.left + (work.width() - w.min(work.width())) / 2;
    let default_y = work.top + (work.height() - h.min(work.height())) / 2;
    let rect = if let Some(r) = payload.get("rect") {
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
        RectI::new(default_x, default_y, default_x + w, default_y + h)
    };

    let created_id = create_pin_from_image_with_clipboard_meta(
        pin_id,
        img,
        rect,
        note,
        sidecar_key,
        clipboard_item_id,
        content_hash,
        !already_in_shm,
    )?;

    if auto_ocr {
        actions::toggle_pin_ocr_mode(created_id);
    } else if auto_translate {
        actions::start_pin_inplace_translate(created_id, None);
    }
    Ok(created_id)
}

pub fn toggle_all_pins_visibility() {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.all_hidden_flag = !reg.all_hidden_flag;
    let hide = reg.all_hidden_flag;
    for inst in reg.instances.values_mut() {
        inst.all_hidden = hide;
        if hide {
            hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
            hide_native_window(&format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
            hide_native_window(&format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
            hide_native_window(&format!("pin_border_{}", inst.pin_id), inst.border_chrome.hwnd_raw);
            hide_native_window(&format!("pin_tr_{}", inst.pin_id), inst.translate_bar.hwnd_raw);
            hide_native_window(&format!("pin_fold_{}", inst.pin_id), inst.fold_peek.hwnd_raw);
        } else {
            let _ = sync_pin_main_window(inst, true);
        }
    }
    drop(reg);
    refresh_global_group_bar_window();
}

pub fn hide_all_pins() {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    reg.all_hidden_flag = true;
    for inst in reg.instances.values_mut() {
        inst.all_hidden = true;
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        hide_native_window(&format!("pin_caption_{}", inst.pin_id), inst.note_caption.hwnd_raw);
        hide_native_window(&format!("pin_bar_{}", inst.pin_id), inst.floating_bar.hwnd_raw);
        hide_native_window(&format!("pin_border_{}", inst.pin_id), inst.border_chrome.hwnd_raw);
        hide_native_window(&format!("pin_tr_{}", inst.pin_id), inst.translate_bar.hwnd_raw);
        hide_native_window(&format!("pin_fold_{}", inst.pin_id), inst.fold_peek.hwnd_raw);
    }
    drop(reg);
    refresh_global_group_bar_window();
}

pub fn arrange_all_pins() {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let filter = reg.global_group_bar.active_filter;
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
    ids.sort_unstable();
    let work = ids
        .first()
        .and_then(|id| reg.instances.get(id))
        .map(|inst| query_work_area_for_rect(inst.rect))
        .unwrap_or_else(|| {
            let mut pt = windows::Win32::Foundation::POINT::default();
            if unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt) }.is_ok() {
                query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1))
            } else {
                query_primary_work_area()
            }
        });
    let mut x = work.left + 24;
    let mut y = work.top + 56;
    let mut row_h = 0;
    for id in ids {
        if let Some(inst) = reg.instances.get_mut(&id) {
            let w = inst.rect.width().max(48);
            let h = inst.rect.height().max(48);
            if x + w > work.right - 24 {
                x = work.left + 24;
                y += row_h + 16;
                row_h = 0;
            }
            inst.rect = RectI::new(x, y, x + w, y + h);
            x += w + 16;
            row_h = row_h.max(h);
            let _ = sync_pin_main_window(inst, true);
            let _ = sync_pin_note_caption_window(inst);
            notify_host_update_pin_metadata(inst, true);
        }
    }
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
    inst.rotation_deg = snap.rotation_deg;
    inst.flip_h = snap.flip_h;
    inst.flip_v = snap.flip_v;
    inst.grayscale = snap.grayscale;
    inst.inverted = snap.inverted;
    inst.rebuild_transformed_cache();
    let _ = sync_pin_main_window(&mut inst, false);
    notify_host_upsert_pin_bgra(&inst);
    notify_host_update_pin_metadata(&inst, true);
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let _ = reg.pin_manager.pins().len();
        reg.instances.insert(inst.pin_id, inst);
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
    let removed = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.remove(&pin_id)
    };
    if let Some(inst) = removed {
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
            rotation_deg: inst.rotation_deg,
            flip_h: inst.flip_h,
            flip_v: inst.flip_v,
            grayscale: inst.grayscale,
            inverted: inst.inverted,
        };
        let hwnd = HWND(inst.hwnd_raw as *mut _);
        destroy_pin_host_windows(&inst);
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

pub fn tick_gif_animations(delta_ms: u32) -> usize {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let mut advanced = 0usize;
    for inst in reg.instances.values_mut() {
        if let Some(ref mut sched) = inst.gif_scheduler
            && sched.advance(delta_ms)
        {
            advanced += 1;
        }
    }
    advanced
}

pub fn restore_pin_sidecar_for_f3(
    store: &MarkupSidecarStore,
    pin_id: u64,
) -> Option<RestoredSidecarPin> {
    let image = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id)?.image.clone()
    };
    store.restore_clean_pin_from_sidecar(&image).ok().flatten()
}

pub fn start_pin_ole_drag_via_worker(pin_id: u64, format: &str) -> Result<serde_json::Value, String> {
    let rect = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .get(&pin_id)
            .map(|p| p.rect)
            .ok_or_else(|| format!("pin {pin_id} not found"))?
    };
    delegate_to_worker(
        "ole-drag",
        &json!({
            "pinId": pin_id,
            "format": format,
            "rect": { "left": rect.left, "top": rect.top, "right": rect.right, "bottom": rect.bottom }
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
    use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
    use crate::native_win::lock_test_ui;

    fn make_solid_image(w: u32, h: u32, b: u8, g: u8, r: u8, a: u8) -> ImageBuf {
        ImageBuf::filled_bgra(w, h, t3k_graphics::PixelFormat::Bgra8Premul, [b, g, r, a])
            .expect("ImageBuf::filled_bgra")
    }

    #[test]
    fn autofit_fine_zoom_fold_transform_f2_note_and_modeless_edit_flow() {
        let _ui_guard = lock_test_ui();
        close_all_pins();

        // 1) 4K 图像自动适配 <= 85% 工作区
        let huge_img = make_solid_image(3840, 2160, 20, 120, 220, 255);
        let huge_pin = create_pin_from_image(
            None,
            huge_img,
            RectI::from_xywh(120, 120, 3840, 2160),
            String::new(),
            String::new(),
            false,
        )
        .expect("create_pin_from_image 4K");
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&huge_pin).expect("pin exists");
            let work = query_work_area_for_rect(inst.rect);
            assert!(inst.rect.width() <= ((work.width() as f32) * 0.86).ceil() as i32);
            assert!(inst.rect.height() <= ((work.height() as f32) * 0.86).ceil() as i32);
            assert!(inst.hwnd_raw != 0);
        }
        let _ = close_pin_window(huge_pin);

        // 2) 创建标准尺寸贴图测试 Alt 1% 精细缩放与普通 10% 缩放（零舞台零激活）
        let std_img = make_solid_image(480, 320, 20, 120, 220, 255);
        let pin_id = create_pin_from_image(
            None,
            std_img,
            RectI::from_xywh(160, 160, 480, 320),
            String::new(),
            String::new(),
            false,
        )
        .expect("create_pin_from_image std");
        let base_zoom = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            reg.instances.get(&pin_id).unwrap().zoom_scale
        };
        assert!((base_zoom - 1.0).abs() < 0.001);
        handle_pin_zoom_wheel_at(pin_id, 120, true, Some((240.0, 240.0)));
        let after_fine = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            reg.instances.get(&pin_id).unwrap().zoom_scale
        };
        assert!((after_fine - 1.01).abs() < 0.015, "fine zoom={after_fine}");

        // 3) 显著性折叠胶囊与零漂移展开 + >120ms 偷窥窗
        let unfolded_before = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            reg.instances.get(&pin_id).unwrap().rect
        };
        toggle_pin_fold(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(inst.collapsed);
            assert!(inst.fold_crop_plan.is_some());
        }
        update_pin_fold_peek_hover(pin_id, true);
        std::thread::sleep(std::time::Duration::from_millis(135));
        update_pin_fold_peek_hover(pin_id, true);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            assert!(reg.instances.get(&pin_id).unwrap().fold_peek.visible);
        }
        update_pin_fold_peek_hover(pin_id, false);
        toggle_pin_fold(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(!inst.collapsed);
            assert!(!inst.fold_peek.visible);
            assert_eq!(inst.rect, unfolded_before);
        }

        // 4) 旋转/翻转/灰度/反色
        rotate_pin_cw(pin_id);
        flip_pin_horizontal(pin_id);
        toggle_pin_grayscale(pin_id);
        toggle_pin_invert(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert_eq!(inst.rotation_deg, 90);
            assert!(inst.flip_h);
            assert!(inst.grayscale);
            assert!(inst.inverted);
            assert!(inst.transformed_cache.is_some());
        }

        // 5) F2 备注弹窗打开时强制隐藏悬浮条，提交后显式展示字幕条
        handle_pin_click_action(pin_id);
        handle_pin_f2_shortcut(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(inst.note_popup.open);
            assert!(!inst.floating_bar.visible);
        }
        handle_pin_note_commit(pin_id, "验收备注".to_string());
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(!inst.note_popup.open);
            assert!(inst.note_caption.visible);
            assert_eq!(inst.note_caption.caption, "验收备注");
        }

        // 6) 非模态二次标注：扩画布更新 (含滤镜归零与显式新矩形回写) + Esc/None 恢复
        let bigger = make_solid_image(420, 260, 10, 200, 30, 255);
        finish_modeless_pin_edit_with_rect(
            pin_id,
            Some(bigger),
            Some(RectI::from_xywh(140, 140, 420, 260)),
        );
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert_eq!(inst.base_width, 420);
            assert_eq!(inst.base_height, 260);
            assert_eq!(inst.rect, RectI::from_xywh(140, 140, 420, 260));
            assert!((inst.zoom_scale - 1.0).abs() < 0.001);
            assert_eq!(inst.rotation_deg, 0);
            assert!(!inst.flip_h);
            assert!(!inst.grayscale);
            assert!(!inst.inverted);
            assert!(inst.note_caption.visible);
        }
        finish_modeless_pin_edit(pin_id, None);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(!inst.all_hidden);
            assert!(inst.note_caption.visible);
        }

        close_all_pins();
        assert_eq!(live_pin_count(), 0);
    }

    #[test]
    fn ledger_restore_batch_restores_8_pins_with_transforms_under_50ms() {
        let _ui_guard = lock_test_ui();
        close_all_pins();

        let img = make_solid_image(160, 100, 40, 80, 160, 255);
        let entries: Vec<RestoredPinEntry> = (1..=8)
            .map(|idx| RestoredPinEntry {
                record: LedgerPinRecord {
                    pin_id: 9000 + idx,
                    rect: LedgerRectDto {
                        x: 80 + (idx as i32) * 30,
                        y: 80 + (idx as i32) * 20,
                        width: 160,
                        height: 100,
                    },
                    dpi: 96,
                    opacity: 0.9,
                    zoom_scale: 1.0,
                    collapsed: false,
                    locked: idx % 2 == 0,
                    click_through: false,
                    group_id: "group_test".to_string(),
                    note_text: format!("pin-{idx}"),
                    shm_mapping_name: String::new(),
                    sidecar_key: String::new(),
                    width: 160,
                    height: 100,
                    stride: 160 * 4,
                    color_profile_crc: 0,
                    rotation_deg: if idx == 1 { 90 } else { 0 },
                    flip_h: idx == 1,
                    flip_v: false,
                    grayscale: idx == 2,
                    inverted: idx == 3,
                    translate_mode: "bilingual".to_string(),
                    translate_target_lang: "en".to_string(),
                    clipboard_item_id: 700 + idx,
                    content_hash: format!("hash_{idx}"),
                },
                image: img.clone(),
                no_activate: true,
            })
            .collect();

        let _ = OverlayThemeHub::global().snapshot();
        crate::native_win::with_overlay_gfx(|_| {});
        apply_restored_pins_from_ledger(&[]);

        struct CleanupPins;
        impl Drop for CleanupPins {
            fn drop(&mut self) {
                close_all_pins();
            }
        }
        let _cleanup = CleanupPins;

        let t0 = std::time::Instant::now();
        apply_restored_pins_from_ledger(&entries);
        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!(live_pin_count(), 8);
        assert!(
            elapsed_ms < 50,
            "8-pin ledger restore took {elapsed_ms}ms (limit < 50ms)"
        );

        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let p1 = reg.instances.get(&9001).unwrap();
            assert_eq!(p1.rotation_deg, 90);
            assert!(p1.flip_h);
            assert!(matches!(p1.translate_state.mode, InPlaceTranslateMode::Bilingual));
            assert_eq!(p1.translate_bar.target_lang, "en");
            assert!(reg.instances.get(&9002).unwrap().grayscale);
            assert!(reg.instances.get(&9003).unwrap().inverted);
            assert_ne!(p1.note_caption.hwnd_raw, 0);
            assert_ne!(p1.translate_bar.hwnd_raw, 0);
            assert_eq!(p1.clipboard_item_id, 701);
            assert_eq!(p1.content_hash, "hash_1");
        }
    }

    #[test]
    fn create_pin_from_clipboard_color_and_text_preserves_drop_anchor_and_note_meta() {
        let _ui_guard = lock_test_ui();
        close_all_pins();

        struct CleanupPins;
        impl Drop for CleanupPins {
            fn drop(&mut self) {
                close_all_pins();
            }
        }
        let _cleanup = CleanupPins;

        let color_pin = create_pin_from_shm_or_clipboard(&json!({
            "kind": "color",
            "colorHex": "#10B981",
            "text": "#10B981",
            "note": "品牌主色",
            "clipboardItemId": 4201,
            "contentHash": "sha256_color_4201",
            "dropX": 480,
            "dropY": 360
        }))
        .expect("create color pin");
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&color_pin).expect("color pin exists");
            assert_eq!(inst.clipboard_item_id, 4201);
            assert_eq!(inst.content_hash, "sha256_color_4201");
            assert_eq!(inst.note_caption.caption, "品牌主色");
            assert!(inst.rect.width() >= 200);
        }

        let text_pin = create_pin_from_shm_or_clipboard(&json!({
            "kind": "text",
            "text": "第一行剪贴板内容\n第二行待参考内容",
            "clipboardItemId": 4202,
            "contentHash": "sha256_text_4202"
        }))
        .expect("create text pin");
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&text_pin).expect("text pin exists");
            assert_eq!(inst.clipboard_item_id, 4202);
            assert_eq!(inst.content_hash, "sha256_text_4202");
        }
    }
}
