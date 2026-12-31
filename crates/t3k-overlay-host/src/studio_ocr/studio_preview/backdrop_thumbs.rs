//! 演播室 49 款真实背景缩略图画廊缓存与舞台真实弥散/模糊背景引擎 (`studio_preview/backdrop_thumbs.rs`)。
//!
//! 职责：
//! 1. 进程级懒加载并缓存全部 49 款官方背景的真实 `64x64` BGRA 缩略图（21 张壁纸真实解码 + Cover 裁剪，
//!    28 款程序化 `render_studio_mesh_backdrop_bgra` 真实弥散渲染），彻底淘汰“双色方块假色卡”；
//! 2. 为中央演播室舞台生成真实壁纸 / 高清弥散渐变背景，并按 `background_blur` 实时施加
//!    `t3k_graphics::ops::box_blur_3pass_fast` 景深模糊（按 `(key, custom_path, blur_q)` 缓存，帧间 O(1)）。

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use t3k_capture_record::{
    STUDIO_BACKDROP_PRESETS, StudioBackdropPreset, render_studio_mesh_backdrop_bgra,
    resolve_studio_backdrop_preset, safe_clamp_f32,
};
use t3k_graphics::ops::{box_blur_3pass_fast, resize_high_quality_simd};
use t3k_graphics::{ImageBuf, PixelFormat};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};

use super::persistence::resolve_wallpaper_file_path;
use super::render::create_bitmap_from_bgra8_direct;
use super::video_decoder::load_image_bgra_wic;

pub(crate) const THUMB_SIZE_PX: u32 = 64;
const STAGE_BG_WIDTH_PX: u32 = 480;
const STAGE_BG_HEIGHT_PX: u32 = 270;

struct BackdropThumbCpuStore {
    /// preset_idx -> 64x64 BGRA 真实缩略图字节
    thumbs: HashMap<usize, Vec<u8>>,
    /// (preset_key_or_custom_path) -> 舞台未模糊基图 `(w, h, bgra)`
    stage_base: HashMap<String, (u32, u32, Vec<u8>)>,
}

static BACKDROP_CPU_STORE: OnceLock<Mutex<BackdropThumbCpuStore>> = OnceLock::new();

fn cpu_store() -> &'static Mutex<BackdropThumbCpuStore> {
    BACKDROP_CPU_STORE.get_or_init(|| {
        Mutex::new(BackdropThumbCpuStore {
            thumbs: HashMap::with_capacity(STUDIO_BACKDROP_PRESETS.len()),
            stage_base: HashMap::with_capacity(8),
        })
    })
}

/// 将任意 BGRA 图居中 Cover 裁剪并高质量缩放到 `dst_w x dst_h`。
fn cover_resize_bgra(src_w: u32, src_h: u32, src_bgra: &[u8], dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    if src_w < 2 || src_h < 2 || dst_w < 2 || dst_h < 2 {
        return None;
    }
    let expected = (src_w as usize).checked_mul(src_h as usize)?.checked_mul(4)?;
    if src_bgra.len() < expected {
        return None;
    }
    let src_ratio = src_w as f32 / src_h as f32;
    let dst_ratio = dst_w as f32 / dst_h as f32;
    let (cx, cy, cw, ch) = if src_ratio > dst_ratio {
        let cw = ((src_h as f32) * dst_ratio).round().clamp(2.0, src_w as f32) as u32;
        ((src_w - cw) / 2, 0, cw, src_h)
    } else {
        let ch = ((src_w as f32) / dst_ratio).round().clamp(2.0, src_h as f32) as u32;
        (0, (src_h - ch) / 2, src_w, ch)
    };

    let mut cropped = ImageBuf::new_zeroed(cw, ch, PixelFormat::Bgra8Straight)?;
    let row_bytes = (cw as usize) * 4;
    for y in 0..ch {
        let s_off = (((cy + y) * src_w + cx) as usize) * 4;
        cropped
            .row_mut(y)
            .copy_from_slice(&src_bgra[s_off..s_off + row_bytes]);
    }
    let resized = resize_high_quality_simd(&cropped, dst_w, dst_h)?;
    Some(resized.as_bytes().to_vec())
}

/// 确保并获取指定预设下标对应的真实 `64x64` BGRA 缩略图（进程级缓存）。
pub(crate) fn get_or_build_preset_thumb_bgra(preset_idx: usize) -> Option<Vec<u8>> {
    let idx = preset_idx.min(STUDIO_BACKDROP_PRESETS.len().saturating_sub(1));
    if let Ok(guard) = cpu_store().lock()
        && let Some(cached) = guard.thumbs.get(&idx)
    {
        return Some(cached.clone());
    }

    let preset = &STUDIO_BACKDROP_PRESETS[idx];
    let bgra = build_single_preset_thumb_bgra(preset)?;
    if let Ok(mut guard) = cpu_store().lock() {
        guard.thumbs.entry(idx).or_insert_with(|| bgra.clone());
    }
    Some(bgra)
}

fn build_single_preset_thumb_bgra(preset: &StudioBackdropPreset) -> Option<Vec<u8>> {
    if !preset.wallpaper_filename.is_empty()
        && let Some(path) = resolve_wallpaper_file_path(preset.wallpaper_filename)
        && let Some((w, h, raw)) = load_image_bgra_wic(&path.display().to_string())
        && let Some(thumb) = cover_resize_bgra(w, h, &raw, THUMB_SIZE_PX, THUMB_SIZE_PX)
    {
        return Some(thumb);
    }
    render_studio_mesh_backdrop_bgra(&preset.mesh_spec, THUMB_SIZE_PX, THUMB_SIZE_PX)
        .map(|img| img.as_bytes().to_vec())
}

/// 构建舞台完整背景 BGRA（真实壁纸 / 真实 `render_studio_mesh_backdrop_bgra` + 真实 `box_blur_3pass_fast` 景深模糊）。
pub(crate) fn build_stage_backdrop_bgra(
    preset_key: &str,
    custom_path: &str,
    bg_blur_px: f32,
) -> Option<(u32, u32, Vec<u8>)> {
    let cache_key = if !custom_path.trim().is_empty() {
        format!("custom:{}", custom_path.trim())
    } else {
        let resolved = resolve_studio_backdrop_preset(preset_key);
        format!("preset:{}", resolved.key)
    };

    let base = if let Ok(guard) = cpu_store().lock()
        && let Some(hit) = guard.stage_base.get(&cache_key)
    {
        hit.clone()
    } else {
        let built = if !custom_path.trim().is_empty() {
            let (w, h, raw) = load_image_bgra_wic(custom_path.trim())?;
            if w > STAGE_BG_WIDTH_PX * 2 || h > STAGE_BG_HEIGHT_PX * 2 {
                let scaled = cover_resize_bgra(w, h, &raw, STAGE_BG_WIDTH_PX * 2, STAGE_BG_HEIGHT_PX * 2)?;
                (STAGE_BG_WIDTH_PX * 2, STAGE_BG_HEIGHT_PX * 2, scaled)
            } else {
                (w, h, raw)
            }
        } else {
            let resolved = resolve_studio_backdrop_preset(preset_key);
            if !resolved.wallpaper_filename.is_empty()
                && let Some(path) = resolve_wallpaper_file_path(resolved.wallpaper_filename)
                && let Some((w, h, raw)) = load_image_bgra_wic(&path.display().to_string())
            {
                if let Some(scaled) = cover_resize_bgra(w, h, &raw, 640, 360) {
                    (640, 360, scaled)
                } else {
                    (w, h, raw)
                }
            } else {
                let img = render_studio_mesh_backdrop_bgra(
                    &resolved.mesh_spec,
                    STAGE_BG_WIDTH_PX,
                    STAGE_BG_HEIGHT_PX,
                )?;
                (img.width(), img.height(), img.as_bytes().to_vec())
            }
        };
        if let Ok(mut guard) = cpu_store().lock() {
            if guard.stage_base.len() > 16 {
                guard.stage_base.clear();
            }
            guard.stage_base.insert(cache_key, built.clone());
        }
        built
    };

    let blur_r = safe_clamp_f32(bg_blur_px, 0.0, 40.0);
    if blur_r <= 0.4 {
        return Some(base);
    }

    let (bw, bh, raw) = base;
    let stride = (bw as usize).checked_mul(4)?;
    let img = ImageBuf::from_vec(bw, bh, stride, PixelFormat::Bgra8Straight, raw)?;
    // 按分辨率等比缩放模糊半径，使 0..40px 滑块呈现电影级背景虚化
    let eff_sigma = (blur_r * (bw as f32 / 640.0)).clamp(0.8, 32.0);
    let mut blurred = box_blur_3pass_fast(&img, eff_sigma);
    // 保证 Alpha 通道不透明（D2D 预乘位图要求 Alpha=255）
    for px in blurred.as_bytes_mut().as_chunks_mut::<4>().0 {
        px[3] = 0xFF;
    }
    Some((bw, bh, blurred.as_bytes().to_vec()))
}

/// 绑定到当前 Direct2D RenderTarget 的真实缩略图与舞台背景位图缓存（随 epoch 自动重建）。
#[derive(Default)]
pub(crate) struct StudioBackdropGpuBank {
    pub thumb_bmps: HashMap<usize, ID2D1Bitmap>,
    pub stage_bg_key: String,
    pub stage_bg_bmp: Option<ID2D1Bitmap>,
}

impl StudioBackdropGpuBank {
    pub fn clear(&mut self) {
        self.thumb_bmps.clear();
        self.stage_bg_key.clear();
        self.stage_bg_bmp = None;
    }

    /// 按需确保指定索引列表的真实 `64x64` 缩略图已上传至当前 `ID2D1RenderTarget`。
    pub fn ensure_thumbs_uploaded(&mut self, rt: &ID2D1RenderTarget, indices: &[usize]) {
        for &idx in indices {
            if self.thumb_bmps.contains_key(&idx) {
                continue;
            }
            if let Some(bgra) = get_or_build_preset_thumb_bgra(idx)
                && let Some(bmp) = create_bitmap_from_bgra8_direct(rt, THUMB_SIZE_PX, THUMB_SIZE_PX, &bgra)
            {
                self.thumb_bmps.insert(idx, bmp);
            }
        }
    }

    /// 按 `(preset_key, custom_path, blur_half_px)` 命中缓存或构建带真实模糊的舞台背景 `ID2D1Bitmap`。
    pub fn get_or_upload_stage_bg(
        &mut self,
        rt: &ID2D1RenderTarget,
        preset_key: &str,
        custom_path: &str,
        bg_blur_px: f32,
    ) -> Option<&ID2D1Bitmap> {
        let blur_q = (safe_clamp_f32(bg_blur_px, 0.0, 40.0) * 2.0).round() as u32;
        let resolved_key = if !custom_path.trim().is_empty() {
            format!("c|{}|{blur_q}", custom_path.trim())
        } else {
            format!("p|{}|{blur_q}", resolve_studio_backdrop_preset(preset_key).key)
        };
        if self.stage_bg_key != resolved_key || self.stage_bg_bmp.is_none() {
            if let Some((w, h, bgra)) = build_stage_backdrop_bgra(preset_key, custom_path, bg_blur_px)
                && let Some(bmp) = create_bitmap_from_bgra8_direct(rt, w, h, &bgra)
            {
                self.stage_bg_key = resolved_key;
                self.stage_bg_bmp = Some(bmp);
            }
        }
        self.stage_bg_bmp.as_ref()
    }
}
