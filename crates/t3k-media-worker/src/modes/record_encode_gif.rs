//! 实时录屏零拷贝边界校验、单遍 BT.709 YUV420P 平面直写与优化 GIF 帧间差分编码后端。

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use gif::{DisposalMethod, Encoder as GifCrateEncoder, Frame as GifCrateFrame, Repeat as GifRepeat};
use t3k_capture_record::{
    GifPaletteOptimizer, RecAudioChunkWire, RecVideoFrameWire, RecWirePixelFormat,
};
use t3k_graphics::{ImageBuf, PixelFormat};

use crate::modes::record_encode::RecordEncoderBackend;
use crate::modes::studio_media_io::{
    commit_temp_output_atomically_or_rescue, make_sibling_temp_path,
};

const GIF_LIVE_PALETTE_WARMUP_MAX_FRAMES: usize = 32;
const GIF_LIVE_PALETTE_WARMUP_MAX_BYTES: usize = 16 * 1024 * 1024;

/// 零拷贝校验 SHM 像素切片的行步长与高度边界，防止越界读取同时消除整帧白拷浪费。
#[inline]
pub(crate) fn validate_shm_frame_bounds(
    shm_pixels: &[u8],
    stride: usize,
    width: u32,
    height: u32,
    bpp: usize,
) -> Result<(), String> {
    if width == 0 || height == 0 || (bpp != 3 && bpp != 4) {
        return Err("shm_frame_bounds_invalid".to_string());
    }
    let min_row = (width as usize)
        .checked_mul(bpp)
        .ok_or_else(|| "shm_frame_bounds_invalid".to_string())?;
    if stride < min_row {
        return Err("shm_frame_bounds_invalid".to_string());
    }
    let last_row_off = stride
        .checked_mul((height - 1) as usize)
        .and_then(|v| v.checked_add(min_row))
        .ok_or_else(|| "shm_frame_bounds_invalid".to_string())?;
    if shm_pixels.len() < last_row_off {
        return Err("shm_frame_bounds_invalid".to_string());
    }
    Ok(())
}

/// 单遍 2x2 块 BT.709 (MPEG 16..235) BGRA/BGR24 -> YUV420P 平面直写（零中间堆缓冲与二次拆包拷贝）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn convert_bgr_to_yuv420p_bt709_direct(
    src: &[u8],
    width: u32,
    height: u32,
    src_stride: usize,
    bpp: usize,
    dst_y: &mut [u8],
    y_stride: usize,
    dst_u: &mut [u8],
    u_stride: usize,
    dst_v: &mut [u8],
    v_stride: usize,
) -> bool {
    let w = width as usize;
    let h = height as usize;
    if w < 2 || h < 2 || !w.is_multiple_of(2) || !h.is_multiple_of(2) || (bpp != 3 && bpp != 4) {
        return false;
    }
    if validate_shm_frame_bounds(src, src_stride, width, height, bpp).is_err() {
        return false;
    }
    let cw = w / 2;
    let ch = h / 2;
    if y_stride < w || u_stride < cw || v_stride < cw {
        return false;
    }
    if dst_y.len() < (h - 1) * y_stride + w
        || dst_u.len() < (ch - 1) * u_stride + cw
        || dst_v.len() < (ch - 1) * v_stride + cw
    {
        return false;
    }

    for cy in 0..ch {
        let y0 = cy * 2;
        let y1 = y0 + 1;
        let srow0 = &src[y0 * src_stride..];
        let srow1 = &src[y1 * src_stride..];
        let (y_row0_full, y_rest) = dst_y[y0 * y_stride..].split_at_mut(y_stride);
        let y_out0 = &mut y_row0_full[..w];
        let y_out1 = &mut y_rest[..w];
        let u_out = &mut dst_u[cy * u_stride..cy * u_stride + cw];
        let v_out = &mut dst_v[cy * v_stride..cy * v_stride + cw];

        for cx in 0..cw {
            let x0 = cx * 2;
            let o0 = x0 * bpp;
            let o1 = o0 + bpp;

            let (b00, g00, r00) = (srow0[o0] as i32, srow0[o0 + 1] as i32, srow0[o0 + 2] as i32);
            let (b01, g01, r01) = (srow0[o1] as i32, srow0[o1 + 1] as i32, srow0[o1 + 2] as i32);
            let (b10, g10, r10) = (srow1[o0] as i32, srow1[o0 + 1] as i32, srow1[o0 + 2] as i32);
            let (b11, g11, r11) = (srow1[o1] as i32, srow1[o1 + 1] as i32, srow1[o1 + 2] as i32);

            y_out0[x0] =
                (((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_out0[x0 + 1] =
                (((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_out1[x0] =
                (((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16).clamp(16, 235) as u8;
            y_out1[x0 + 1] =
                (((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16).clamp(16, 235) as u8;

            let r_avg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g_avg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b_avg = (b00 + b01 + b10 + b11 + 2) >> 2;
            u_out[cx] = (((-26 * r_avg - 87 * g_avg + 112 * b_avg + 128) >> 8) + 128)
                .clamp(16, 240) as u8;
            v_out[cx] = (((112 * r_avg - 102 * g_avg - 10 * b_avg + 128) >> 8) + 128)
                .clamp(16, 240) as u8;
        }
    }
    true
}

/// 实时录屏优化 GIF 编码后端（多帧采样 2-pass 255 色调色板 + 合法 GCE 透明帧间差分脏矩形裁剪 + 原子落盘）。
pub(crate) struct InProcGifEncoderBackend {
    width: u32,
    height: u32,
    delay_cs: u16,
    output_path: PathBuf,
    temp_path: PathBuf,
    optimizer: GifPaletteOptimizer,
    warmup_frames: Vec<ImageBuf>,
    warmup_bytes: usize,
    stream_encoder: Option<GifCrateEncoder<BufWriter<File>>>,
    frames_written: u64,
}

impl InProcGifEncoderBackend {
    pub(crate) fn new(
        width: u32,
        height: u32,
        fps: u32,
        output_path: &str,
    ) -> Result<Self, String> {
        let _w16 = u16::try_from(width).map_err(|_| "gif_width_overflow".to_string())?;
        let _h16 = u16::try_from(height).map_err(|_| "gif_height_overflow".to_string())?;
        let delay_cs = (100 / fps.clamp(1, 50)) as u16;
        let final_path = PathBuf::from(output_path);
        let temp_path = make_sibling_temp_path(&final_path, "rec_gif");
        Ok(Self {
            width,
            height,
            delay_cs: delay_cs.max(2),
            output_path: final_path,
            temp_path,
            optimizer: GifPaletteOptimizer::new(true, true, true),
            warmup_frames: Vec::new(),
            warmup_bytes: 0,
            stream_encoder: None,
            frames_written: 0,
        })
    }

    fn flush_warmup_and_open_stream(&mut self) -> Result<(), String> {
        if self.stream_encoder.is_some() || self.warmup_frames.is_empty() {
            return Ok(());
        }
        let w16 = u16::try_from(self.width).map_err(|_| "gif_width_overflow".to_string())?;
        let h16 = u16::try_from(self.height).map_err(|_| "gif_height_overflow".to_string())?;

        self.optimizer.reset_histogram();
        for f in &self.warmup_frames {
            self.optimizer.accumulate_histogram(f);
        }
        self.optimizer.finalize_palette_from_histogram();

        let mut gct = Vec::with_capacity(256 * 3);
        for i in 0..256 {
            gct.push(self.optimizer.palette_r[i]);
            gct.push(self.optimizer.palette_g[i]);
            gct.push(self.optimizer.palette_b[i]);
        }

        if let Some(parent) = self.temp_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let file =
            File::create(&self.temp_path).map_err(|e| format!("gif_temp_create_failed:{e}"))?;
        let mut enc = GifCrateEncoder::new(BufWriter::new(file), w16, h16, &gct)
            .map_err(|e| format!("gif_encoder_init_failed:{e}"))?;
        let _ = enc.set_repeat(GifRepeat::Infinite);
        self.stream_encoder = Some(enc);

        let buffered = std::mem::take(&mut self.warmup_frames);
        self.warmup_bytes = 0;
        for f in &buffered {
            self.write_quantized_frame_to_stream(f)?;
        }
        Ok(())
    }

    fn write_quantized_frame_to_stream(&mut self, buf: &ImageBuf) -> Result<(), String> {
        let q = self
            .optimizer
            .quantize_frame(buf)
            .ok_or_else(|| "gif_quantize_failed".to_string())?;
        let Some(enc) = self.stream_encoder.as_mut() else {
            return Err("gif_encoder_not_opened".to_string());
        };
        let is_first = self.frames_written == 0;
        let (left, top, fw, fh, sub_buf) = if is_first {
            (0u16, 0u16, self.width as u16, self.height as u16, q.indices)
        } else {
            let dl = q.dirty_left.min(self.width.saturating_sub(1));
            let dt = q.dirty_top.min(self.height.saturating_sub(1));
            let dr = q.dirty_right.clamp(dl + 1, self.width);
            let db = q.dirty_bottom.clamp(dt + 1, self.height);
            let sub_w = (dr - dl) as usize;
            let sub_h = (db - dt) as usize;
            let mut cropped = Vec::with_capacity(sub_w * sub_h);
            for y in dt..db {
                let row_start = (y as usize) * (self.width as usize) + (dl as usize);
                cropped.extend_from_slice(&q.indices[row_start..row_start + sub_w]);
            }
            (dl as u16, dt as u16, sub_w as u16, sub_h as u16, cropped)
        };
        let mut gf = GifCrateFrame::from_indexed_pixels(
            fw,
            fh,
            sub_buf,
            if is_first { None } else { Some(255) },
        );
        gf.left = left;
        gf.top = top;
        gf.delay = self.delay_cs;
        gf.dispose = DisposalMethod::Keep;
        enc.write_frame(&gf)
            .map_err(|e| format!("gif_write_frame_failed:{e}"))?;
        self.frames_written += 1;
        Ok(())
    }
}

impl RecordEncoderBackend for InProcGifEncoderBackend {
    fn encode_video_frame(
        &mut self,
        shm_pixels: &[u8],
        frame: &RecVideoFrameWire,
    ) -> Result<(), String> {
        let fmt = RecWirePixelFormat::from_i32(frame.pixel_format)
            .ok_or_else(|| "invalid_pixel_format".to_string())?;
        let stride = usize::try_from(frame.stride).map_err(|_| "invalid_stride".to_string())?;
        let gfx_fmt = match fmt {
            RecWirePixelFormat::Bgra32 => PixelFormat::Bgra8Straight,
            RecWirePixelFormat::Bgr24 => PixelFormat::Bgr8,
        };
        validate_shm_frame_bounds(
            shm_pixels,
            stride,
            self.width,
            self.height,
            fmt.bytes_per_pixel(),
        )?;
        let total = stride
            .checked_mul(self.height as usize)
            .ok_or_else(|| "frame_size_overflow".to_string())?;
        let buf = ImageBuf::from_vec(
            self.width,
            self.height,
            stride,
            gfx_fmt,
            shm_pixels[..total].to_vec(),
        )
        .ok_or_else(|| "image_buf_construct_failed".to_string())?;

        if self.stream_encoder.is_some() {
            return self.write_quantized_frame_to_stream(&buf);
        }

        self.warmup_bytes = self.warmup_bytes.saturating_add(total);
        self.warmup_frames.push(buf);
        if self.warmup_frames.len() >= GIF_LIVE_PALETTE_WARMUP_MAX_FRAMES
            || self.warmup_bytes >= GIF_LIVE_PALETTE_WARMUP_MAX_BYTES
        {
            self.flush_warmup_and_open_stream()?;
        }
        Ok(())
    }

    fn encode_audio_chunk(
        &mut self,
        _interleaved_f32_pcm: &[f32],
        _chunk: &RecAudioChunkWire,
    ) -> Result<(), String> {
        Ok(())
    }

    fn finalize(&mut self) -> Result<bool, String> {
        if self.stream_encoder.is_none() && !self.warmup_frames.is_empty() {
            self.flush_warmup_and_open_stream()?;
        }
        if let Some(enc) = self.stream_encoder.take() {
            let mut bw = enc
                .into_inner()
                .map_err(|e| format!("gif_finalize_flush_failed:{e}"))?;
            bw.flush()
                .map_err(|e| format!("gif_bufwriter_flush_failed:{e}"))?;
            drop(bw);
            let _ = commit_temp_output_atomically_or_rescue(&self.temp_path, &self.output_path)?;
        }
        Ok(true)
    }

    fn abort(&mut self) {
        self.warmup_frames.clear();
        self.stream_encoder.take();
        if self.temp_path.exists() {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}

impl Drop for InProcGifEncoderBackend {
    fn drop(&mut self) {
        self.stream_encoder.take();
        if self.temp_path.exists() {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use t3k_capture_record::encode_frames_to_gif89a;

    #[test]
    fn direct_yuv420p_bt709_converts_pure_white_and_rejects_short_buffers() {
        // 4x4 纯白 BGRA (255,255,255,255) -> BT.709 limited range Y=235, U=128, V=128
        let src = vec![255u8; 4 * 4 * 4];
        let mut y = vec![0u8; 4 * 4];
        let mut u = vec![0u8; 2 * 2];
        let mut v = vec![0u8; 2 * 2];
        assert!(convert_bgr_to_yuv420p_bt709_direct(
            &src, 4, 4, 16, 4, &mut y, 4, &mut u, 2, &mut v, 2
        ));
        assert!(y.iter().all(|&p| (234..=235).contains(&p)));
        assert!(u.iter().all(|&p| (127..=129).contains(&p)));
        assert!(v.iter().all(|&p| (127..=129).contains(&p)));

        // 截断缓冲必须安全拒绝
        assert!(!convert_bgr_to_yuv420p_bt709_direct(
            &src[..10], 4, 4, 16, 4, &mut y, 4, &mut u, 2, &mut v, 2
        ));

        // #556 极扁非 64B 对齐分辨率 394x64 BGR24 (tight stride=1182B) 零越界精确转换
        let flat_w = 394u32;
        let flat_h = 64u32;
        let flat_stride = (flat_w as usize) * 3;
        let flat_src = vec![200u8; flat_stride * (flat_h as usize)];
        let y_ls = 448usize; // 模拟 FFmpeg 64B 对齐 linesize
        let uv_ls = 256usize;
        let mut fy = vec![0u8; y_ls * (flat_h as usize)];
        let mut fu = vec![0u8; uv_ls * (flat_h as usize / 2)];
        let mut fv = vec![0u8; uv_ls * (flat_h as usize / 2)];
        assert!(convert_bgr_to_yuv420p_bt709_direct(
            &flat_src, flat_w, flat_h, flat_stride, 3, &mut fy, y_ls, &mut fu, uv_ls, &mut fv, uv_ls
        ));
        assert!((180..=195).contains(&fy[0]));
        assert!((126..=130).contains(&fu[0]));
        assert!((126..=130).contains(&fv[0]));
    }

    #[test]
    fn live_gif_backend_uses_transparent_delta_to_shrink_mostly_static_recording() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("t3k_live_gif_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out_path = dir.join("live.gif");

        let w = 160u32;
        let h = 120u32;
        let mut base = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..h {
            let row = base.row_mut(y);
            for x in 0..w {
                let o = (x as usize) * 4;
                row[o] = ((x * 5 + y * 3) & 0xFF) as u8;
                row[o + 1] = ((x * 2 + y * 7) & 0xFF) as u8;
                row[o + 2] = (((x * 11) ^ (y * 13)) & 0xFF) as u8;
                row[o + 3] = 255;
            }
        }

        // 构造 10 帧仅移动一个小 8x8 光标方块的典型录屏序列
        let mut frames = Vec::new();
        for i in 0..10u32 {
            let mut f = base.clone();
            for y in (10 + i * 2)..(18 + i * 2) {
                let row = f.row_mut(y);
                for x in (10 + i * 4)..(18 + i * 4) {
                    let o = (x as usize) * 4;
                    row[o..o + 4].copy_from_slice(&[20, 240, 240, 255]);
                }
            }
            frames.push(f);
        }

        let mut backend = InProcGifEncoderBackend::new(w, h, 10, &out_path.to_string_lossy()).unwrap();
        for (idx, f) in frames.iter().enumerate() {
            let wf = RecVideoFrameWire {
                pts: idx as i64,
                width: w as i32,
                height: h as i32,
                stride: f.stride() as i32,
                pixel_format: RecWirePixelFormat::Bgra32 as i32,
                is_key_frame: i32::from(idx == 0),
                reuse_previous_frame: 0,
            };
            backend.encode_video_frame(f.as_bytes(), &wf).unwrap();
        }
        assert!(backend.finalize().unwrap());

        let optimized_bytes = std::fs::read(&out_path).unwrap();
        assert!(optimized_bytes.starts_with(b"GIF89a"));

        let legacy_bytes = encode_frames_to_gif89a(&frames, 10, 0, true).unwrap();
        assert!(
            optimized_bytes.len() * 2 < legacy_bytes.len(),
            "delta-compressed live GIF ({}B) should be < 50% of un-diffed GIF ({}B)",
            optimized_bytes.len(),
            legacy_bytes.len()
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
