// ─────────────────────────────────────────────────────────────────────────────
// renderer/mod.rs — Direct3D11 + DirectComposition + Direct2D 1.1 + DirectWrite
//                   硬件加速矢量自绘引擎（高分屏 100%~250%+ 原生超清 · 6 大物理动效）
// ─────────────────────────────────────────────────────────────────────────────

mod helpers;
mod hud;
mod resources;
mod scene;
#[cfg(test)]
mod tests;

pub use helpers::RenderError;

pub(super) use crate::caption_pill::{
    draw_bottom_caption_pill, draw_hud_pill_surface, draw_overlay_drag_handle_pill,
    draw_rounded_card_shadow, draw_toast_pill, draw_zoom_badge_pill, BottomCaptionDrawContext,
};
#[cfg(test)]
pub(super) use crate::caption_pill::measure_text_width;
pub(super) use crate::constants::{
    CLOSE_BACKDROP_START_RATIO, CLOSE_HUD_FADEOUT_RATIO, CLOSE_IMAGE_IMPLODE_RATIO,
    COLOR_BACKDROP_GLASS, COLOR_BACKDROP_LIGHT, COLOR_BACKDROP_SOLID_DARK, COLOR_BAR_BG,
    COLOR_HUD_PILL_BORDER, COLOR_HUD_PILL_TEXT_META, COLOR_HUD_PILL_TEXT_SEP, COLOR_PANEL_BG,
    COLOR_PANEL_BORDER, COLOR_PANEL_TOP_SHEEN, COLOR_TEXT_PRIMARY, COLOR_TEXT_SECONDARY,
    COLOR_WINDOWED_BG_LIGHT, COLOR_WINDOWED_BG_SOLID_DARK,
    FILMSTRIP_DIM_OPACITY, FILMSTRIP_ITEM_GAP_DIP, FONT_MONO_FAMILY, FONT_UI_FAMILY,
    MAX_THUMB_CACHE_ENTRIES, OPEN_START_SCALE_RATIO, PHOTO_SHADOW_AMBIENT_OFFSET_Y_DIP,
    PHOTO_SHADOW_AMBIENT_OPACITY, PHOTO_SHADOW_AMBIENT_SPREAD_DIP,
    PHOTO_SHADOW_CONTACT_OFFSET_Y_DIP, PHOTO_SHADOW_CONTACT_OPACITY,
    PHOTO_SHADOW_CONTACT_SPREAD_DIP, SLIDE_FAST_OFFSET_DIP, SLIDE_MICRO_OFFSET_DIP,
    THUMB_INITIAL_STAGGER_SEC, THUMB_ITEM_GROW_DURATION_SEC, THUMB_MAX_STAGGER_SEC,
    THUMB_WAVE_START_DELAY_SEC, TOOLBAR_HEIGHT_DIP,
};
pub(super) use crate::i18n::ViewerLanguage;
pub(super) use crate::panorama::{PanoramaCamera, PanoramaGpuRenderer};
pub(super) use crate::physics::{
    close_implode_curve, ease_out_back_soft, ease_out_cubic, ease_out_picasa_open, ease_out_quad,
    ease_out_quart, smoothstep_s_curve,
};
pub(super) use crate::theme::{effective_ui_font_size, ViewerVisualTheme};
pub(super) use crate::types::{
    format_file_size, BackdropMode, CloseImplodeSnapshot, DecodeError, ImageFrame, RectF,
    SharedImage, SlideshowPortalSnapshot, ThumbnailBitmap, ToolbarAction,
};
pub(super) use crate::ui_layout::{HitTarget, ToolbarButtonLayout, ViewerUiLayout};
pub(super) use crate::viewport::ViewportCamera;
pub(super) use std::collections::{HashMap, HashSet};
pub(super) use std::path::{Path, PathBuf};
pub(super) use std::time::Instant;
pub(super) use windows::core::Interface;
pub(super) use windows::Foundation::Numerics::{Matrix3x2, Vector2 as D2D_POINT_2F};
pub(super) use windows::Win32::Foundation::{HMODULE, HWND};
pub(super) use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
pub(super) use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1BitmapBrush1, ID2D1Device, ID2D1DeviceContext,
    ID2D1Factory1, ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1SolidColorBrush,
    ID2D1StrokeStyle, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_NONE,
    D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1, D2D1_CAP_STYLE_FLAT,
    D2D1_CAP_STYLE_ROUND, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_DRAW_TEXT_OPTIONS_CLIP,
    D2D1_ELLIPSE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_INTERPOLATION_MODE_LINEAR,
    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_LAYER_PARAMETERS1, D2D1_LINE_JOIN_ROUND,
    D2D1_PRIMITIVE_BLEND_ADD, D2D1_PRIMITIVE_BLEND_SOURCE_OVER, D2D1_ROUNDED_RECT,
    D2D1_STROKE_STYLE_PROPERTIES1, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
pub(super) use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1,
};
pub(super) use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING,
};
pub(super) use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
pub(super) use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, IDWriteTextFormat, DWRITE_FACTORY_TYPE_SHARED,
    DWRITE_FONT_WEIGHT_BOLD, DWRITE_FONT_WEIGHT_MEDIUM, DWRITE_FONT_WEIGHT_SEMI_BOLD,
};
#[cfg(test)]
pub(super) use windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_RIGHT_TO_LEFT;
pub(super) use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
pub(super) use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter1, IDXGIDevice, IDXGIDevice3, IDXGIFactory2, IDXGIFactory6,
    IDXGISurface, IDXGISwapChain1, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_GPU_PREFERENCE_MINIMUM_POWER,
    DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT,
};


/// 离场旧图快照（用于常规快速切图或幻灯片 650ms 双图层柔和叠化）
pub(super) struct OutgoingSlide {
    pub(super) bitmap: ID2D1Bitmap1,
    pub(super) img_w: f32,
    pub(super) img_h: f32,
    pub(super) has_alpha: bool,
    pub(super) rotation_deg: f32,
    pub(super) flip_x: f32,
    pub(super) flip_y: f32,
    pub(super) zoom: f32,
    pub(super) pan_x: f32,
    pub(super) pan_y: f32,
    pub(super) dpi_scale: f32,
}

pub(super) struct UploadedThumb {
    pub(super) bitmap: ID2D1Bitmap1,
    pub(super) orig_w: u32,
    pub(super) orig_h: u32,
    pub(super) last_used_tick: u64,
}

pub struct RenderFrameParams<'a> {
    pub now: Instant,
    pub open_started_at: Instant,
    pub lang: ViewerLanguage,
    pub view_w: f32,
    pub view_h: f32,
    pub dpi: f32,
    pub backdrop_open_progress: f32,
    pub open_anim_armed: bool,
    pub open_progress: f32,
    pub close_progress: f32,
    pub close_snapshot: Option<CloseImplodeSnapshot>,
    pub slide_progress: f32,
    pub slide_dir: f32,
    pub slide_is_crossfade: bool,
    pub slide_fast_repeat: bool,
    pub cinema_dim: f32,
    pub slideshow_portal: Option<SlideshowPortalSnapshot>,
    pub close_hover_anim: f32,
    pub play_hover_anim: f32,
    pub backdrop: BackdropMode,
    pub visual_theme: ViewerVisualTheme,
    /// 仅在 `--dump-ui` 离线核验时模拟半透明下方的桌面底色
    pub simulated_desktop_bg: Option<[f32; 4]>,
    pub camera: &'a ViewportCamera,
    pub image: Option<&'a SharedImage>,
    pub fallback_thumb_path: Option<&'a PathBuf>,
    pub frame_index: usize,
    pub error: Option<&'a DecodeError>,
    pub loading_name: Option<&'a str>,
    pub show_loading_box: bool,
    pub current_index: usize,
    pub sibling_paths: &'a [PathBuf],
    pub is_slideshow: bool,
    pub is_windowed: bool,
    pub layout: &'a ViewerUiLayout,
    pub hovered: HitTarget,
    pub anim_speed: f32,
    pub selection_box: Option<RectF>,
    pub toast_text: Option<&'a str>,
    pub show_info: bool,
    pub zoom_badge_alpha: f32,
    pub panorama_mode: bool,
    pub panorama_camera: &'a PanoramaCamera,
}

/// 静态预烘焙高频矢量几何体集合（彻底消除 120~240Hz 渲染循环中的每帧 PathGeometry 分配）
pub(super) struct StaticGeometries {
    pub(super) play_tri_unit: Option<ID2D1PathGeometry>,
    pub(super) crystal_cap_unit: Option<ID2D1PathGeometry>,
    pub(super) wing_left: Option<ID2D1PathGeometry>,
    pub(super) wing_right: Option<ID2D1PathGeometry>,
    pub(super) rot_ccw_arc: Option<ID2D1PathGeometry>,
    pub(super) rot_ccw_head: Option<ID2D1PathGeometry>,
    pub(super) rot_cw_arc: Option<ID2D1PathGeometry>,
    pub(super) rot_cw_head: Option<ID2D1PathGeometry>,
    pub(super) flip_h_left: Option<ID2D1PathGeometry>,
    pub(super) flip_h_right: Option<ID2D1PathGeometry>,
    pub(super) flip_v_top: Option<ID2D1PathGeometry>,
    pub(super) flip_v_bot: Option<ID2D1PathGeometry>,
    pub(super) ocr_frame: Option<ID2D1PathGeometry>,
    pub(super) printer_icon: Option<ID2D1PathGeometry>,
}

pub struct ViewerRenderer {
    pub(super) d3d_device: ID3D11Device,
    pub(super) d3d_ctx: ID3D11DeviceContext,
    pub(super) d2d_factory: ID2D1Factory1,
    pub(super) _d2d_device: ID2D1Device,
    pub(super) d2d_ctx: ID2D1DeviceContext,
    pub(super) dwrite: IDWriteFactory,
    pub(super) dcomp_device: Option<IDCompositionDevice>,
    pub(super) _dcomp_target: Option<IDCompositionTarget>,
    pub(super) _dcomp_visual: Option<IDCompositionVisual>,
    pub(super) swap_chain: Option<IDXGISwapChain1>,
    pub(super) offscreen_tex: Option<ID3D11Texture2D>,
    pub(super) target_bitmap: Option<ID2D1Bitmap1>,
    pub(super) brush: ID2D1SolidColorBrush,
    pub(super) pill_meta_brush: ID2D1SolidColorBrush,
    pub(super) pill_sep_brush: ID2D1SolidColorBrush,
    pub(super) checker_brush: ID2D1BitmapBrush1,
    pub(super) shadow_9slice: ID2D1Bitmap1,
    pub(super) bar_grad_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) refl_fade_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) sphere_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) cap_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) wing_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) key_brush: Option<ID2D1LinearGradientBrush>,
    pub(super) geoms: StaticGeometries,
    pub(super) stroke_round: ID2D1StrokeStyle,
    pub(super) stroke_flat: ID2D1StrokeStyle,
    pub(super) fmt_ui: IDWriteTextFormat,
    pub(super) fmt_ui_center: IDWriteTextFormat,
    pub(super) fmt_status_bold: IDWriteTextFormat,
    pub(super) fmt_status_bold_ltr: IDWriteTextFormat,
    pub(super) fmt_mono: IDWriteTextFormat,
    pub(super) fmt_mono_center: IDWriteTextFormat,
    pub(super) fmt_zoom_badge: IDWriteTextFormat,
    pub(super) fmt_error_title: IDWriteTextFormat,
    pub(super) fmt_error_detail: IDWriteTextFormat,
    pub(super) fmt_btn_1to1: IDWriteTextFormat,
    pub(super) fmt_title: IDWriteTextFormat,
    pub(super) fmt_title_rtl: IDWriteTextFormat,

    pub(super) phys_w: u32,
    pub(super) phys_h: u32,
    pub(super) dpi: f32,
    pub(super) is_warp: bool,
    pub(super) text_scale_factor: f32,
    pub(super) max_bitmap_size: u32,

    pub(super) uploaded_key: Option<(PathBuf, usize)>,
    pub(super) main_bitmap: Option<ID2D1Bitmap1>,
    pub(super) main_texture: Option<ID3D11Texture2D>,
    pub(super) main_texture_rev: u64,
    pub(super) pano_gpu: Option<PanoramaGpuRenderer>,
    pub(super) pano_gpu_failed: bool,
    pub(super) upload_error: Option<DecodeError>,
    pub(super) outgoing_slide: Option<OutgoingSlide>,
    pub(super) thumb_lru_tick: u64,
    pub(super) thumb_bitmaps: HashMap<PathBuf, UploadedThumb>,
    pub(super) failed_thumbs: HashSet<PathBuf>,
    pub(super) thumb_born_at: HashMap<PathBuf, Instant>,
    pub(super) thumb_hover_anim: HashMap<usize, f32>,
}

