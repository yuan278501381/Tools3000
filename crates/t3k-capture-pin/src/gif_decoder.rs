//! 纯 Rust `gif` crate 多帧动图贴图解码与帧延迟调度引擎（100% 零 OpenCV、零 WIC）。
//!
//! 核心安全与性能红线：
//! 1. 严格实施 **300 帧上限** 与 **64 MiB 总像素内存硬保护上限**，畸形或超大分辨率 GIF 自动温和降采样或截断，绝不爆内存；
//! 2. 完整实现 GIF 帧局部偏移合成与处置状态机 (`Keep` / `Background` / `Previous`)；
//! 3. 帧延迟 `< 20ms` 按浏览器惯例兜底 `100ms`，单帧延迟封顶 `10000ms`；
//! 4. 提供 `GifPlaybackScheduler` 负责播放/暂停、循环次数计数与精准跳帧推进。

use std::fs;
use std::io::Cursor;
use std::path::Path;

use gif::{ColorOutput, DecodeOptions, DisposalMethod};
use t3k_graphics::{ImageBuf, PixelFormat, resize_area};

use crate::constants::{
    GIF_FALLBACK_DELAY_MS, GIF_MAX_DELAY_MS, GIF_MAX_FRAMES, GIF_MAX_SINGLE_DIM,
    GIF_MAX_TOTAL_PIXEL_BYTES, GIF_MAX_WORKING_DIM, GIF_MIN_DELAY_THRESHOLD_MS,
};

/// 解码硬保护预算配置（默认 300 帧 / 64 MiB，允许单元测试注入更紧预算验证防 OOM 边界）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GifDecodeLimits {
    pub max_frames: usize,
    pub max_working_dim: u32,
    pub max_single_dim: u32,
    pub max_total_pixel_bytes: u64,
}

impl Default for GifDecodeLimits {
    fn default() -> Self {
        Self {
            max_frames: GIF_MAX_FRAMES,
            max_working_dim: GIF_MAX_WORKING_DIM,
            max_single_dim: GIF_MAX_SINGLE_DIM,
            max_total_pixel_bytes: GIF_MAX_TOTAL_PIXEL_BYTES,
        }
    }
}

/// 解码完成的多帧 GIF 动图数据结构（全帧均为完整画布 `Bgra8Straight`）。
#[derive(Debug, Clone)]
pub struct DecodedGifAnimation {
    pub frames: Vec<ImageBuf>,
    pub delays_ms: Vec<u32>,
    pub canvas_width: u32,
    pub canvas_height: u32,
    /// `0` 表示无限循环。
    pub loop_count: u16,
    pub total_pixel_bytes: u64,
    pub truncated_by_frame_limit: bool,
    pub truncated_by_memory_limit: bool,
    pub downsampled_for_budget: bool,
}

impl DecodedGifAnimation {
    #[inline]
    pub fn is_valid(&self) -> bool {
        !self.frames.is_empty()
            && self.frames.len() == self.delays_ms.len()
            && self.canvas_width > 0
            && self.canvas_height > 0
    }

    #[inline]
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
}

/// 规整 GIF 帧延迟（输入为 GIF 原生 10ms 厘秒单位）。
#[inline]
pub fn normalize_gif_delay_ms(raw_centisecs: u16) -> u32 {
    let ms = (raw_centisecs as u32).saturating_mul(10);
    if ms < GIF_MIN_DELAY_THRESHOLD_MS {
        GIF_FALLBACK_DELAY_MS
    } else {
        ms.min(GIF_MAX_DELAY_MS)
    }
}

/// 纯 Rust 多帧 GIF 解码器。
pub struct PinGifDecoder;

impl PinGifDecoder {
    /// 判断路径是否为 `.gif` 扩展名（大小写无关）。
    pub fn has_gif_extension(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("gif"))
            .unwrap_or(false)
    }

    /// 轻量探测 GIF 文件是否为多帧动图（帧数 > 1）。
    pub fn is_animated_gif_bytes(bytes: &[u8]) -> bool {
        let mut opts = DecodeOptions::new();
        opts.set_color_output(ColorOutput::Indexed);
        let Ok(mut decoder) = opts.read_info(Cursor::new(bytes)) else {
            return false;
        };
        let mut count = 0usize;
        while let Ok(Some(_)) = decoder.read_next_frame() {
            count += 1;
            if count > 1 {
                return true;
            }
        }
        false
    }

    /// 从磁盘路径解码 GIF 动图（采用默认 300 帧 / 64 MiB 硬上限）。
    pub fn decode_file(path: &Path) -> Result<DecodedGifAnimation, String> {
        let bytes = fs::read(path).map_err(|e| format!("read gif file failed: {e}"))?;
        Self::decode_bytes(&bytes)
    }

    /// 从内存字节流解码 GIF 动图（默认 300 帧 / 64 MiB 硬上限）。
    pub fn decode_bytes(bytes: &[u8]) -> Result<DecodedGifAnimation, String> {
        Self::decode_bytes_with_limits(bytes, GifDecodeLimits::default())
    }

    /// 从内存字节流按显式预算解码多帧 GIF（带 Disposal 状态机与 300 帧 / 64 MiB 内存硬保护）。
    pub fn decode_bytes_with_limits(
        bytes: &[u8],
        limits: GifDecodeLimits,
    ) -> Result<DecodedGifAnimation, String> {
        if bytes.len() < 6 || (&bytes[..6] != b"GIF87a" && &bytes[..6] != b"GIF89a") {
            return Err("invalid gif signature".to_string());
        }

        let mut opts = DecodeOptions::new();
        opts.set_color_output(ColorOutput::RGBA);
        let mut decoder = opts
            .read_info(Cursor::new(bytes))
            .map_err(|e| format!("gif header parse failed: {e}"))?;

        let logical_w = decoder.width() as u32;
        let logical_h = decoder.height() as u32;
        if logical_w == 0
            || logical_h == 0
            || logical_w > limits.max_working_dim
            || logical_h > limits.max_working_dim
        {
            return Err(format!(
                "gif dimensions out of safe bounds: {logical_w}x{logical_h}"
            ));
        }

        let loop_count = match decoder.repeat() {
            gif::Repeat::Infinite => 0,
            gif::Repeat::Finite(n) => n,
        };

        // 依据单边上限预计算目标输出尺寸；若单帧就超过 64 MiB 也会自动缩放保护
        let (mut out_w, mut out_h) = (logical_w, logical_h);
        if out_w > limits.max_single_dim || out_h > limits.max_single_dim {
            let s = limits.max_single_dim as f64 / out_w.max(out_h) as f64;
            out_w = ((out_w as f64 * s).round() as u32).max(1);
            out_h = ((out_h as f64 * s).round() as u32).max(1);
        }

        // 若假设满上限帧数可能超过内存预算，且画幅很大时先检查至少 2 帧预算；
        // 精确预算同时在逐帧循环内做硬截断守护，绝对守住 max_total_pixel_bytes！
        let single_frame_bytes = (out_w as u64) * (out_h as u64) * 4;
        if single_frame_bytes > limits.max_total_pixel_bytes && single_frame_bytes > 0 {
            let s = (limits.max_total_pixel_bytes as f64 / single_frame_bytes as f64).sqrt();
            out_w = ((out_w as f64 * s).floor() as u32).max(16);
            out_h = ((out_h as f64 * s).floor() as u32).max(16);
            while out_w > 16
                && out_h > 16
                && (out_w as u64) * (out_h as u64) * 4 > limits.max_total_pixel_bytes
            {
                out_w -= 1;
                out_h -= 1;
            }
        }
        let need_downsample = out_w != logical_w || out_h != logical_h;

        let mut canvas = ImageBuf::new_zeroed(logical_w, logical_h, PixelFormat::Bgra8Straight)
            .ok_or_else(|| "failed to allocate gif working canvas".to_string())?;

        let mut frames = Vec::new();
        let mut delays_ms = Vec::new();
        let mut total_bytes = 0u64;
        let mut truncated_by_frame = false;
        let mut truncated_by_mem = false;

        while let Some(frame) = decoder
            .read_next_frame()
            .map_err(|e| format!("gif frame decode failed: {e}"))?
        {
            if frames.len() >= limits.max_frames {
                truncated_by_frame = true;
                break;
            }

            let fw = frame.width as u32;
            let fh = frame.height as u32;
            let fl = frame.left as u32;
            let ft = frame.top as u32;
            let delay_ms = normalize_gif_delay_ms(frame.delay);
            let disposal = frame.dispose;

            let previous_canvas = if disposal == DisposalMethod::Previous {
                Some(canvas.clone())
            } else {
                None
            };

            // 合成 RGBA 补丁至完整工作画布
            composite_rgba_patch_onto_bgra(&mut canvas, &frame.buffer, fl, ft, fw, fh);

            let out_frame = if need_downsample {
                resize_area(&canvas, out_w, out_h)
                    .ok_or_else(|| "gif frame downsample failed".to_string())?
            } else {
                canvas.clone()
            };

            let frame_bytes = out_frame.as_bytes().len() as u64;
            if total_bytes.saturating_add(frame_bytes) > limits.max_total_pixel_bytes {
                // 若连第 1 帧都超出预算则进一步降采样一次保证仍有可用首帧
                if frames.is_empty() {
                    let s = (limits.max_total_pixel_bytes as f64 / frame_bytes.max(1) as f64)
                        .sqrt()
                        .clamp(0.05, 1.0);
                    let safe_w = ((out_w as f64 * s).floor() as u32).max(1);
                    let safe_h = ((out_h as f64 * s).floor() as u32).max(1);
                    if let Some(shrunk) = resize_area(&canvas, safe_w, safe_h)
                        && (shrunk.as_bytes().len() as u64) <= limits.max_total_pixel_bytes
                    {
                        out_w = safe_w;
                        out_h = safe_h;
                        total_bytes += shrunk.as_bytes().len() as u64;
                        frames.push(shrunk);
                        delays_ms.push(delay_ms);
                    }
                }
                truncated_by_mem = true;
                break;
            }

            total_bytes += frame_bytes;
            frames.push(out_frame);
            delays_ms.push(delay_ms);

            // 执行帧后处置状态机
            match disposal {
                DisposalMethod::Background => {
                    clear_rect_transparent(&mut canvas, fl, ft, fw, fh);
                }
                DisposalMethod::Previous => {
                    if let Some(prev) = previous_canvas {
                        canvas = prev;
                    } else {
                        clear_rect_transparent(&mut canvas, 0, 0, logical_w, logical_h);
                    }
                }
                DisposalMethod::Any | DisposalMethod::Keep => {}
            }
        }

        if frames.is_empty() {
            return Err("gif contains no decodable frames".to_string());
        }

        Ok(DecodedGifAnimation {
            frames,
            delays_ms,
            canvas_width: out_w,
            canvas_height: out_h,
            loop_count,
            total_pixel_bytes: total_bytes,
            truncated_by_frame_limit: truncated_by_frame,
            truncated_by_memory_limit: truncated_by_mem,
            downsampled_for_budget: need_downsample,
        })
    }
}

fn composite_rgba_patch_onto_bgra(
    canvas: &mut ImageBuf,
    patch_rgba: &[u8],
    left: u32,
    top: u32,
    patch_w: u32,
    patch_h: u32,
) {
    let cw = canvas.width();
    let ch = canvas.height();
    let expected = (patch_w as usize) * (patch_h as usize) * 4;
    if patch_rgba.len() < expected {
        return;
    }
    for py in 0..patch_h {
        let gy = top.saturating_add(py);
        if gy >= ch {
            break;
        }
        let drow = canvas.row_mut(gy);
        let srow_off = (py as usize) * (patch_w as usize) * 4;
        for px in 0..patch_w {
            let gx = left.saturating_add(px);
            if gx >= cw {
                break;
            }
            let so = srow_off + (px as usize) * 4;
            let sa = patch_rgba[so + 3];
            if sa == 0 {
                continue;
            }
            let doff = (gx as usize) * 4;
            if sa == 255 {
                drow[doff] = patch_rgba[so + 2];
                drow[doff + 1] = patch_rgba[so + 1];
                drow[doff + 2] = patch_rgba[so];
                drow[doff + 3] = 255;
            } else {
                let a = sa as u32;
                let inv = 255 - a;
                let da = drow[doff + 3] as u32;
                let out_a = a + (da * inv + 127) / 255;
                let da_scaled = (da * inv) / 255;
                if let Some(b) = (patch_rgba[so + 2] as u32 * a + drow[doff] as u32 * da_scaled)
                    .checked_div(out_a)
                {
                    drow[doff] = b as u8;
                    drow[doff + 1] = (patch_rgba[so + 1] as u32 * a
                        + drow[doff + 1] as u32 * da_scaled)
                        .checked_div(out_a)
                        .unwrap_or(0) as u8;
                    drow[doff + 2] = (patch_rgba[so] as u32 * a + drow[doff + 2] as u32 * da_scaled)
                        .checked_div(out_a)
                        .unwrap_or(0) as u8;
                    drow[doff + 3] = out_a.min(255) as u8;
                } else {
                    drow[doff..doff + 4].fill(0);
                }
            }
        }
    }
}

fn clear_rect_transparent(canvas: &mut ImageBuf, left: u32, top: u32, w: u32, h: u32) {
    let cw = canvas.width();
    let ch = canvas.height();
    let x1 = left.saturating_add(w).min(cw);
    let y1 = top.saturating_add(h).min(ch);
    for y in top.min(ch)..y1 {
        let row = canvas.row_mut(y);
        for x in left.min(cw)..x1 {
            let o = (x as usize) * 4;
            row[o..o + 4].fill(0);
        }
    }
}

/// GIF 帧延迟播放调度器（无定时器线程依赖，供 UI/渲染循环按 `delta_ms` 驱动）。
#[derive(Debug, Clone)]
pub struct GifPlaybackScheduler {
    delays_ms: Vec<u32>,
    loop_count: u16,
    current_frame: usize,
    elapsed_in_frame_ms: u32,
    completed_loops: u16,
    playing: bool,
}

impl GifPlaybackScheduler {
    pub fn from_animation(anim: &DecodedGifAnimation) -> Self {
        Self {
            delays_ms: anim.delays_ms.clone(),
            loop_count: anim.loop_count,
            current_frame: 0,
            elapsed_in_frame_ms: 0,
            completed_loops: 0,
            playing: true,
        }
    }

    #[inline]
    pub fn current_frame(&self) -> usize {
        self.current_frame
    }

    #[inline]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing = playing;
    }

    /// 推进经过的毫秒数，返回本次是否发生了切帧。
    pub fn advance(&mut self, delta_ms: u32) -> bool {
        if !self.playing || self.delays_ms.len() <= 1 || delta_ms == 0 {
            return false;
        }
        let prev = self.current_frame;
        self.elapsed_in_frame_ms = self.elapsed_in_frame_ms.saturating_add(delta_ms);

        // 单次最多推进 64 帧防止系统休眠恢复后卡死循环
        for _ in 0..64 {
            let delay = self.delays_ms[self.current_frame].max(GIF_MIN_DELAY_THRESHOLD_MS);
            if self.elapsed_in_frame_ms < delay {
                break;
            }
            self.elapsed_in_frame_ms -= delay;
            let next = self.current_frame + 1;
            if next < self.delays_ms.len() {
                self.current_frame = next;
            } else if self.loop_count == 0 || self.completed_loops + 1 < self.loop_count {
                self.completed_loops = self.completed_loops.saturating_add(1);
                self.current_frame = 0;
            } else {
                // 达到有限循环次数后停在末帧
                self.playing = false;
                self.elapsed_in_frame_ms = 0;
                break;
            }
        }
        self.current_frame != prev
    }

    /// 查询距离下一次切帧还需等待的毫秒数（供按需定时器调度省电）。
    pub fn ms_until_next_frame(&self) -> Option<u32> {
        if !self.playing || self.delays_ms.len() <= 1 {
            return None;
        }
        let delay = self.delays_ms[self.current_frame].max(GIF_MIN_DELAY_THRESHOLD_MS);
        Some(delay.saturating_sub(self.elapsed_in_frame_ms))
    }
}
