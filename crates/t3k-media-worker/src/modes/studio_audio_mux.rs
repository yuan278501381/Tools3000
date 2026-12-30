//! 演播室导出源音轨提取、多段剪辑变速重采样、增益限幅与 MF 音视频探针模块。
//!
//! 架构红线：
//! - 严禁静态导入 `mfplat.dll` / `mfreadwrite.dll`，全部通过 `studio_media_io::DynamicMfApi` 动态按需加载；
//! - 原片无音轨（纯画面 MP4、GIF、WebP、PNG）时安全返回 `Ok(None)`，绝不报错中断导出；
//! - 按 `StudioVideoClip` 精确执行裁剪拼接、逐段倍速抗混叠重采样、片段切点防爆音微淡入淡出、
//!   `audio_volume` / `audio_muted` 增益控制与 `soft_limit_sample` 软限幅防爆音。

use std::ffi::c_void;
use std::path::Path;

use t3k_capture_record::{
    StudioRenderConfig, StudioVideoClip, safe_clamp_f32, soft_limit_sample,
};
use windows::Win32::Media::MediaFoundation::{
    IMFMediaBuffer, IMFMediaType, IMFSourceReader, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_AUDIO_STREAM,
    MF_SOURCE_READERF_ENDOFSTREAM, MFAudioFormat_Float, MFAudioFormat_PCM, MFMediaType_Audio,
};
use windows::core::{Interface, PCWSTR};

use crate::modes::studio_media_io::{DynamicMfApi, ScopedMfSession, wide_null};

/// 演播室统一内部音频总线采样率（48 kHz，匹配 AAC/Opus 与 WASAPI 黄金管线）。
pub(crate) const STUDIO_AUDIO_SAMPLE_RATE: u32 = 48_000;
/// 演播室统一内部音频总线声道数（立体声 2ch）。
pub(crate) const STUDIO_AUDIO_CHANNELS: u16 = 2;
/// 剪辑片段切点防咔哒爆音微淡入淡出时长（3ms = 144 帧 @ 48kHz）。
const CLIP_EDGE_FADE_FRAMES: usize = 144;
/// 单次导出内存音轨保护上限（约 2 小时 48kHz 立体声 float32，防止畸形文件耗尽内存）。
const MAX_AUDIO_FRAMES: usize = 48_000 * 60 * 120;

/// 解码或剪辑后的标准 48kHz 立体声交错 f32 PCM 音轨。
#[derive(Debug, Clone)]
pub(crate) struct DecodedAudioTrack {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    /// 交错布局 `[L0, R0, L1, R1, ...]`，值域 `[-1.0, 1.0]`。
    pub(crate) samples_f32: Vec<f32>,
}

impl DecodedAudioTrack {
    pub(crate) fn total_frames(&self) -> usize {
        let ch = self.channels.max(1) as usize;
        self.samples_f32.len() / ch
    }

    #[cfg(test)]
    pub(crate) fn duration_ms(&self) -> i64 {
        if self.sample_rate == 0 {
            return 0;
        }
        ((self.total_frames() as f64) * 1000.0 / (self.sample_rate as f64)).round() as i64
    }

    /// 计算音轨整体 RMS 能量（用于校验非静音真实音轨）。
    #[cfg(test)]
    pub(crate) fn rms_energy(&self) -> f32 {
        if self.samples_f32.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = self
            .samples_f32
            .iter()
            .map(|&s| {
                let v = s as f64;
                v * v
            })
            .sum();
        (sum_sq / (self.samples_f32.len() as f64)).sqrt() as f32
    }
}

/// Media Foundation 音视频轨道真实探针结果（供端到端校验与诊断）。
#[cfg(test)]
#[derive(Debug, Clone, Default)]
pub(crate) struct MfAvTrackProbeResult {
    pub(crate) has_video: bool,
    pub(crate) video_width: u32,
    pub(crate) video_height: u32,
    pub(crate) video_frame_count: u32,
    pub(crate) has_audio: bool,
    pub(crate) audio_sample_rate: u32,
    pub(crate) audio_channels: u16,
    pub(crate) audio_decoded_frames: usize,
    pub(crate) audio_duration_ms: i64,
    pub(crate) audio_rms: f32,
    pub(crate) container_duration_ms: i64,
}

fn is_image_only_container(header: &[u8]) -> bool {
    if header.starts_with(b"GIF89a") || header.starts_with(b"GIF87a") {
        return true;
    }
    if header.len() >= 12 && &header[0..4] == b"RIFF" && &header[8..12] == b"WEBP" {
        return true;
    }
    if header.starts_with(b"\x89PNG\r\n\x1a\n") {
        return true;
    }
    false
}

/// 将任意采样率/声道数交错 f32 PCM 重采样并声道归一化至 48kHz 立体声。
fn resample_interleaved_to_48k_stereo(
    src_f32: &[f32],
    src_rate: u32,
    src_channels: u16,
) -> Vec<f32> {
    let in_ch = src_channels.max(1) as usize;
    let src_frames = src_f32.len() / in_ch;
    if src_frames == 0 || src_rate == 0 {
        return Vec::new();
    }
    if src_rate == STUDIO_AUDIO_SAMPLE_RATE && in_ch == STUDIO_AUDIO_CHANNELS as usize {
        return src_f32[..src_frames * 2].to_vec();
    }

    let ratio = (src_rate as f64) / (STUDIO_AUDIO_SAMPLE_RATE as f64);
    let out_frames = (((src_frames as f64) / ratio).round() as usize).clamp(1, MAX_AUDIO_FRAMES);
    let mut out = Vec::with_capacity(out_frames * 2);

    for i in 0..out_frames {
        let pos = (i as f64) * ratio;
        let i0 = (pos.floor() as usize).min(src_frames - 1);
        let i1 = (i0 + 1).min(src_frames - 1);
        let frac = (pos - (i0 as f64)) as f32;

        let l0 = src_f32[i0 * in_ch];
        let l1 = src_f32[i1 * in_ch];
        let l = l0 + (l1 - l0) * frac;

        let r = if in_ch == 1 {
            l
        } else {
            let r0 = src_f32[i0 * in_ch + 1];
            let r1 = src_f32[i1 * in_ch + 1];
            r0 + (r1 - r0) * frac
        };

        out.push(if l.is_finite() { l.clamp(-1.0, 1.0) } else { 0.0 });
        out.push(if r.is_finite() { r.clamp(-1.0, 1.0) } else { 0.0 });
    }
    out
}

/// 尝试为 `IMFSourceReader` 配置 48kHz 立体声 f32 Float PCM（或降级 16-bit PCM / 原生 Float PCM）输出。
fn configure_reader_audio_pcm_output(
    reader: &IMFSourceReader,
    api: &DynamicMfApi,
) -> Result<Option<(u32, u16, bool, u32)>, String> {
    let create_type = api.mf_create_media_type.ok_or("mf_create_media_type_missing")?;

    // 取消全部流并仅选定首条音频流；如果容器无音频流，Media Foundation 会返回错误，此时安全返回 Ok(None)
    unsafe {
        let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
        if reader
            .SetStreamSelection(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, true)
            .is_err()
        {
            return Ok(None);
        }
    }

    // 尝试顺序：
    // 1. 48000Hz 2ch 32-bit IEEE Float (首选，零量化损失)
    // 2. 任意采样率/声道 32-bit IEEE Float (避免某些 MFT 拒绝内置重采样)
    // 3. 48000Hz 2ch 16-bit PCM
    // 4. 任意采样率/声道 16-bit PCM
    let attempts = [
        (true, true),
        (true, false),
        (false, true),
        (false, false),
    ];

    let mut configured = false;
    for (want_float, fix_48k_stereo) in attempts {
        let mut raw_type: *mut c_void = std::ptr::null_mut();
        if unsafe { create_type(&mut raw_type) }.is_err() || raw_type.is_null() {
            return Err("mf_create_audio_media_type_failed".to_string());
        }
        let mt: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_type) };
        unsafe {
            let _ = mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
            if want_float {
                let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float);
                if fix_48k_stereo {
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 32);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, STUDIO_AUDIO_CHANNELS as u32);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, STUDIO_AUDIO_SAMPLE_RATE);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 8);
                    let _ = mt.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        STUDIO_AUDIO_SAMPLE_RATE * 8,
                    );
                }
            } else {
                let _ = mt.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
                if fix_48k_stereo {
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, STUDIO_AUDIO_CHANNELS as u32);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, STUDIO_AUDIO_SAMPLE_RATE);
                    let _ = mt.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 4);
                    let _ = mt.SetUINT32(
                        &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                        STUDIO_AUDIO_SAMPLE_RATE * 4,
                    );
                }
            }
            if reader
                .SetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32, None, &mt)
                .is_ok()
            {
                configured = true;
                break;
            }
        }
    }

    if !configured {
        return Ok(None);
    }

    let cur = unsafe { reader.GetCurrentMediaType(MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32) }
        .map_err(|e| format!("mf_get_audio_current_type_failed:0x{:08X}", e.code().0 as u32))?;
    let subtype = unsafe { cur.GetGUID(&MF_MT_SUBTYPE) }.unwrap_or(MFAudioFormat_PCM);
    let is_float = subtype == MFAudioFormat_Float;
    let sample_rate = unsafe { cur.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND) }
        .unwrap_or(STUDIO_AUDIO_SAMPLE_RATE)
        .max(8_000);
    let channels = unsafe { cur.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) }
        .unwrap_or(STUDIO_AUDIO_CHANNELS as u32)
        .clamp(1, 8) as u16;
    let bits = unsafe { cur.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE) }
        .unwrap_or(if is_float { 32 } else { 16 });

    Ok(Some((sample_rate, channels, is_float, bits)))
}

/// 从源媒体文件中提取完整音轨（归一化至 48kHz 立体声交错 f32 PCM）。
///
/// 若原片本身无音轨（如 GIF/WebP/PNG 或纯视频 MP4），安全返回 `Ok(None)` 绝不报错。
pub(crate) fn extract_source_audio_track(path: &Path) -> Result<Option<DecodedAudioTrack>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let mut head = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open(path) {
        use std::io::Read;
        let n = f.read(&mut head).unwrap_or(0);
        if is_image_only_container(&head[..n]) {
            return Ok(None);
        }
    }

    let _session = match ScopedMfSession::start() {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    let api = DynamicMfApi::get();
    let Some(create_reader) = api.mf_create_source_reader_from_url else {
        return Ok(None);
    };

    let w_url = wide_null(&path.to_string_lossy());
    let mut raw_reader: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create_reader(PCWSTR(w_url.as_ptr()), std::ptr::null_mut(), &mut raw_reader) };
    if hr.is_err() || raw_reader.is_null() {
        return Ok(None);
    }
    let reader: IMFSourceReader = unsafe { IMFSourceReader::from_raw(raw_reader) };

    let Some((src_rate, src_channels, is_float, bits_per_sample)) =
        configure_reader_audio_pcm_output(&reader, api)?
    else {
        return Ok(None);
    };

    let ch = src_channels as usize;
    let bytes_per_sample = ((bits_per_sample / 8) as usize).max(2);
    let frame_bytes = bytes_per_sample * ch;
    let mut raw_pcm_f32: Vec<f32> = Vec::new();
    let mut decoded_frames: usize = 0;

    loop {
        let mut flags = 0u32;
        let mut ts_hns = 0i64;
        let mut sample_opt = None;
        let rd = unsafe {
            reader.ReadSample(
                MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
                0,
                None,
                Some(&mut flags),
                Some(&mut ts_hns),
                Some(&mut sample_opt),
            )
        };
        if rd.is_err() {
            break;
        }
        if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
            break;
        }
        let Some(sample) = sample_opt else {
            continue;
        };

        // 如果音频时间戳相对已解码流存在显著前向空洞 (> 50ms)，补静音帧对齐时间轴
        if ts_hns > 0 {
            let expected_frames =
                (((ts_hns as f64) / 10_000_000.0) * (src_rate as f64)).round() as usize;
            let gap_threshold = (src_rate as usize) / 20; // 50ms
            if expected_frames > decoded_frames + gap_threshold {
                let pad_frames = (expected_frames - decoded_frames)
                    .min(MAX_AUDIO_FRAMES.saturating_sub(decoded_frames));
                if pad_frames > 0 {
                    raw_pcm_f32.resize(raw_pcm_f32.len() + pad_frames * ch, 0.0);
                    decoded_frames += pad_frames;
                }
            }
        }

        let Ok(buf): Result<IMFMediaBuffer, _> = (unsafe { sample.ConvertToContiguousBuffer() })
        else {
            continue;
        };
        let mut ptr: *mut u8 = std::ptr::null_mut();
        let mut cur_len = 0u32;
        if unsafe { buf.Lock(&mut ptr, None, Some(&mut cur_len)) }.is_err()
            || ptr.is_null()
            || cur_len == 0
        {
            if !ptr.is_null() {
                let _ = unsafe { buf.Unlock() };
            }
            continue;
        }
        let byte_slice = unsafe { std::slice::from_raw_parts(ptr, cur_len as usize) };
        let frames_in_buf = byte_slice.len() / frame_bytes;
        let allow_frames = frames_in_buf.min(MAX_AUDIO_FRAMES.saturating_sub(decoded_frames));
        let sample_count = allow_frames * ch;

        raw_pcm_f32.reserve(sample_count);
        if is_float && bytes_per_sample == 4 {
            for &b4 in byte_slice[..sample_count * 4].as_chunks::<4>().0 {
                let v = f32::from_le_bytes(b4);
                raw_pcm_f32.push(if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 });
            }
        } else if !is_float && bytes_per_sample == 2 {
            for &b2 in byte_slice[..sample_count * 2].as_chunks::<2>().0 {
                let v = (i16::from_le_bytes(b2) as f32) / 32768.0;
                raw_pcm_f32.push(v.clamp(-1.0, 1.0));
            }
        } else if !is_float && bytes_per_sample == 3 {
            for b3 in byte_slice[..sample_count * 3].as_chunks::<3>().0 {
                let raw_i32 = ((b3[0] as i32) << 8)
                    | ((b3[1] as i32) << 16)
                    | ((b3[2] as i32) << 24);
                let v = ((raw_i32 >> 8) as f32) / 8_388_608.0;
                raw_pcm_f32.push(v.clamp(-1.0, 1.0));
            }
        } else if !is_float && bytes_per_sample == 4 {
            for &b4 in byte_slice[..sample_count * 4].as_chunks::<4>().0 {
                let v = (i32::from_le_bytes(b4) as f32) / 2_147_483_648.0;
                raw_pcm_f32.push(v.clamp(-1.0, 1.0));
            }
        }
        let _ = unsafe { buf.Unlock() };

        decoded_frames += allow_frames;
        if decoded_frames >= MAX_AUDIO_FRAMES {
            break;
        }
    }

    // 显式在 _session 析构前释放 reader COM 接口
    drop(reader);

    if raw_pcm_f32.is_empty() {
        return Ok(None);
    }

    let stereo_48k = resample_interleaved_to_48k_stereo(&raw_pcm_f32, src_rate, src_channels);
    if stereo_48k.is_empty() {
        return Ok(None);
    }

    Ok(Some(DecodedAudioTrack {
        sample_rate: STUDIO_AUDIO_SAMPLE_RATE,
        channels: STUDIO_AUDIO_CHANNELS,
        samples_f32: stereo_48k,
    }))
}

/// 在立体声交错 f32 PCM 缓冲中按浮点帧位置采样（加速倍速 `speed > 1.25` 时使用抗混叠多点窗口平均）。
#[inline]
fn sample_stereo_antialiased(src: &[f32], total_frames: usize, pos: f64, speed: f64) -> (f32, f32) {
    if total_frames == 0 || pos < 0.0 || pos >= (total_frames as f64) {
        return (0.0, 0.0);
    }
    if speed > 1.25 {
        // 简单高效的盒式抗混叠滤波（抑制 2x/4x 加速带来的高频折返失真）
        let taps = (speed.ceil() as usize).clamp(2, 8);
        let half_span = (speed - 1.0) * 0.5;
        let mut sum_l = 0.0_f32;
        let mut sum_r = 0.0_f32;
        let inv_taps = 1.0 / (taps as f32);
        for t in 0..taps {
            let frac_t = if taps > 1 {
                (t as f64) / ((taps - 1) as f64) - 0.5
            } else {
                0.0
            };
            let p = (pos + frac_t * half_span * 2.0).clamp(0.0, (total_frames - 1) as f64);
            let i0 = p.floor() as usize;
            let i1 = (i0 + 1).min(total_frames - 1);
            let f = (p - (i0 as f64)) as f32;
            let l = src[i0 * 2] + (src[i1 * 2] - src[i0 * 2]) * f;
            let r = src[i0 * 2 + 1] + (src[i1 * 2 + 1] - src[i0 * 2 + 1]) * f;
            sum_l += l;
            sum_r += r;
        }
        return (sum_l * inv_taps, sum_r * inv_taps);
    }

    let i0 = (pos.floor() as usize).min(total_frames - 1);
    let i1 = (i0 + 1).min(total_frames - 1);
    let frac = (pos - (i0 as f64)) as f32;
    let l = src[i0 * 2] + (src[i1 * 2] - src[i0 * 2]) * frac;
    let r = src[i0 * 2 + 1] + (src[i1 * 2 + 1] - src[i0 * 2 + 1]) * frac;
    (l, r)
}

/// 按时间轴保留片段 `clips` 执行精确音频剪裁、逐段倍速重采样、音量/静音控制与软限幅防爆音。
///
/// - 当 `config.audio_muted == true` 或有效音量 `<= 0.0001` 时返回 `None`（跳过音频流，确保导出无声）；
/// - 删掉的片段自动跳过并无缝拼接，非连续片段边界施加 3ms 微淡入淡出彻底消除咔哒声；
/// - 最终输出音频长度严格对齐 `StudioTimelineAnalyzer::total_kept_duration_ms(clips)`。
pub(crate) fn build_edited_audio_track(
    source: &DecodedAudioTrack,
    clips: &[StudioVideoClip],
    config: &StudioRenderConfig,
) -> Option<DecodedAudioTrack> {
    if config.audio_muted || clips.is_empty() || source.total_frames() == 0 {
        return None;
    }
    let gain = safe_clamp_f32(config.audio_volume, 0.0, 4.0);
    if gain <= 0.0001 {
        return None;
    }

    let normalized_src = if source.sample_rate == STUDIO_AUDIO_SAMPLE_RATE
        && source.channels == STUDIO_AUDIO_CHANNELS
    {
        std::borrow::Cow::Borrowed(source.samples_f32.as_slice())
    } else {
        std::borrow::Cow::Owned(resample_interleaved_to_48k_stereo(
            &source.samples_f32,
            source.sample_rate,
            source.channels,
        ))
    };

    let src_total_frames = normalized_src.len() / 2;
    if src_total_frames == 0 {
        return None;
    }

    let frames_per_ms = (STUDIO_AUDIO_SAMPLE_RATE as f64) / 1000.0; // 48.0
    let total_kept_ms: i64 = clips.iter().map(StudioVideoClip::kept_duration_ms).sum();
    let est_out_frames = ((total_kept_ms.max(1) as f64) * frames_per_ms).round() as usize;
    let mut out_pcm = Vec::with_capacity(est_out_frames.min(MAX_AUDIO_FRAMES) * 2);

    for (clip_idx, clip) in clips.iter().enumerate() {
        let kept_ms = clip.kept_duration_ms().max(1);
        let speed = safe_clamp_f32(clip.speed, 0.25, 8.0) as f64;
        let clip_out_frames = (((kept_ms as f64) * frames_per_ms).round() as usize).max(1);
        let src_start_frame = (clip.src_start_ms.max(0) as f64) * frames_per_ms;
        let src_end_frame = (clip.src_end_ms.max(clip.src_start_ms) as f64) * frames_per_ms;

        // 仅在切点不连续或发生变速时做 3ms 端点平滑防咔哒
        let fade_in = clip_idx > 0 && {
            let prev = &clips[clip_idx - 1];
            (prev.src_end_ms - clip.src_start_ms).abs() > 2
                || (prev.speed - clip.speed).abs() > 0.01
        };
        let fade_out = clip_idx + 1 < clips.len() && {
            let next = &clips[clip_idx + 1];
            (clip.src_end_ms - next.src_start_ms).abs() > 2
                || (clip.speed - next.speed).abs() > 0.01
        };
        let fade_len = CLIP_EDGE_FADE_FRAMES.min(clip_out_frames / 3);

        for i in 0..clip_out_frames {
            if out_pcm.len() / 2 >= MAX_AUDIO_FRAMES {
                break;
            }
            let src_pos = src_start_frame + (i as f64) * speed;
            let (mut l, mut r) = if src_pos < src_end_frame {
                sample_stereo_antialiased(&normalized_src, src_total_frames, src_pos, speed)
            } else {
                (0.0, 0.0)
            };

            let mut env = 1.0_f32;
            if fade_in && fade_len > 0 && i < fade_len {
                env *= (i as f32) / (fade_len as f32);
            }
            if fade_out && fade_len > 0 && i + fade_len >= clip_out_frames {
                let rem = clip_out_frames.saturating_sub(1).saturating_sub(i);
                env *= (rem as f32) / (fade_len as f32);
            }

            l = soft_limit_sample(l * gain * env);
            r = soft_limit_sample(r * gain * env);
            out_pcm.push(l);
            out_pcm.push(r);
        }
    }

    if out_pcm.is_empty() {
        return None;
    }

    Some(DecodedAudioTrack {
        sample_rate: STUDIO_AUDIO_SAMPLE_RATE,
        channels: STUDIO_AUDIO_CHANNELS,
        samples_f32: out_pcm,
    })
}

/// 通过 Media Foundation `IMFSourceReader` 真实探测目标容器文件的视频轨与音频轨元数据及解码能量。
#[cfg(test)]
pub(crate) fn probe_mf_audio_video_tracks(path: &Path) -> Result<MfAvTrackProbeResult, String> {
    use windows::Win32::Media::MediaFoundation::{
        MF_MT_FRAME_SIZE, MF_PD_DURATION, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
        MF_SOURCE_READER_MEDIASOURCE,
    };
    use windows::Win32::System::Variant::{VT_I8, VT_UI8};
    use crate::modes::studio_media_io::{OwnedPropVar, unpack_u32_pair};

    let mut res = MfAvTrackProbeResult::default();
    if !path.is_file() {
        return Err(format!("missing_media_file:{}", path.display()));
    }

    let _session = ScopedMfSession::start()?;
    let api = DynamicMfApi::get();
    let create_reader = api
        .mf_create_source_reader_from_url
        .ok_or("mf_create_source_reader_missing")?;
    let w_url = wide_null(&path.to_string_lossy());

    // 1. 探测容器总时长 + 视频轨
    {
        let mut raw_reader: *mut c_void = std::ptr::null_mut();
        let hr =
            unsafe { create_reader(PCWSTR(w_url.as_ptr()), std::ptr::null_mut(), &mut raw_reader) };
        if hr.is_err() || raw_reader.is_null() {
            return Err(format!("mf_probe_open_failed:0x{:08X}", hr.0 as u32));
        }
        let reader: IMFSourceReader = unsafe { IMFSourceReader::from_raw(raw_reader) };

        if let Ok(pv) = unsafe {
            reader.GetPresentationAttribute(
                MF_SOURCE_READER_MEDIASOURCE.0 as u32,
                &MF_PD_DURATION,
            )
        } {
            let owned = OwnedPropVar(pv);
            unsafe {
                let vt = owned.0.Anonymous.Anonymous.vt;
                if vt == VT_UI8 {
                    res.container_duration_ms =
                        (owned.0.Anonymous.Anonymous.Anonymous.uhVal / 10_000) as i64;
                } else if vt == VT_I8 {
                    res.container_duration_ms = owned.0.Anonymous.Anonymous.Anonymous.hVal / 10_000;
                }
            }
        }

        if let Ok(vtype) =
            unsafe { reader.GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, 0) }
            && let Ok(packed) = unsafe { vtype.GetUINT64(&MF_MT_FRAME_SIZE) }
        {
            let (w, h) = unpack_u32_pair(packed);
            res.video_width = w;
            res.video_height = h;
            res.has_video = w > 0 && h > 0;
        }

        // 统计视频帧数（仅选视频流避免音视频交错干扰计数）
        if res.has_video {
            unsafe {
                let _ = reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false);
                let _ = reader
                    .SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32, true);
            }
            loop {
                let mut flags = 0u32;
                let mut sample_opt = None;
                if unsafe {
                    reader.ReadSample(
                        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32,
                        0,
                        None,
                        Some(&mut flags),
                        None,
                        Some(&mut sample_opt),
                    )
                }
                .is_err()
                {
                    break;
                }
                if (flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32)) != 0 {
                    break;
                }
                if sample_opt.is_some() {
                    res.video_frame_count += 1;
                }
            }
        }
        drop(reader);
    }

    // 2. 探测并真实解码音频轨
    if let Some(audio) = extract_source_audio_track(path)? {
        res.has_audio = audio.total_frames() > 0;
        res.audio_sample_rate = audio.sample_rate;
        res.audio_channels = audio.channels;
        res.audio_decoded_frames = audio.total_frames();
        res.audio_duration_ms = audio.duration_ms();
        let sum_sq: f64 = audio
            .samples_f32
            .iter()
            .map(|&s| {
                let v = s as f64;
                v * v
            })
            .sum();
        if !audio.samples_f32.is_empty() {
            res.audio_rms = (sum_sq / (audio.samples_f32.len() as f64)).sqrt() as f32;
        }
    }

    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    fn make_sine_track(duration_ms: i64, freq_hz: f32, amp: f32) -> DecodedAudioTrack {
        let frames = ((duration_ms as f64) * 48.0).round() as usize;
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let t = (i as f32) / (STUDIO_AUDIO_SAMPLE_RATE as f32);
            let s = (TAU * freq_hz * t).sin() * amp;
            samples.push(s);
            samples.push(s);
        }
        DecodedAudioTrack {
            sample_rate: STUDIO_AUDIO_SAMPLE_RATE,
            channels: STUDIO_AUDIO_CHANNELS,
            samples_f32: samples,
        }
    }

    #[test]
    fn edited_audio_trims_speeds_up_applies_gain_and_soft_limits() {
        // 1500ms 正弦波：0..500ms (1.0x) + [500..1000ms 删除] + 1000..1500ms (2.0x -> 250ms)
        // 预期成片总音频时长 = 750ms
        let src = make_sine_track(1500, 440.0, 0.8);
        let clips = vec![
            StudioVideoClip {
                src_start_ms: 0,
                src_end_ms: 500,
                speed: 1.0,
            },
            StudioVideoClip {
                src_start_ms: 1000,
                src_end_ms: 1500,
                speed: 2.0,
            },
        ];

        let cfg = StudioRenderConfig {
            audio_volume: 2.5,
            audio_muted: false,
            ..StudioRenderConfig::default()
        };
        let edited = build_edited_audio_track(&src, &clips, &cfg).expect("must produce audio");
        assert_eq!(edited.sample_rate, 48_000);
        assert_eq!(edited.channels, 2);
        assert!(
            (edited.duration_ms() - 750).abs() <= 2,
            "expected ~750ms, got {}ms",
            edited.duration_ms()
        );
        assert!(edited.rms_energy() > 0.3);
        // 2.5x 增益经过软限幅后所有样本必须严格落在 [-1.0, 1.0]
        assert!(edited.samples_f32.iter().all(|&s| s.is_finite() && (-1.0..=1.0).contains(&s)));

        // 静音配置返回 None
        let muted_cfg = StudioRenderConfig {
            audio_muted: true,
            ..cfg
        };
        assert!(build_edited_audio_track(&src, &clips, &muted_cfg).is_none());
    }
}
