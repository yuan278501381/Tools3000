//! 演播室导出动态 FFmpeg WebM (VP9 CQ + Opus 立体声) 编码复用器。
//!
//! 架构红线：
//! - 零静态链接 FFmpeg，全量经 `FfmpegDynamicApi::global()` 按需延迟加载；
//! - 本机缺失 FFmpeg 运行库时返回明确可诊断错误 `"ffmpeg_runtime_dll_unavailable_for_webm_vp9"`，绝不崩溃；
//! - 先写同目录 `.tmp` 临时文件，封尾完成后原子重命名落盘（目标占用自动 `_1`/`_2` 救援）。

use std::ffi::{CString, c_int, c_void};
use std::path::{Path, PathBuf};

use t3k_capture_record::ffmpeg_ffi::{
    AV_CODEC_FLAG_GLOBAL_HEADER, AV_CODEC_ID_OPUS, AV_CODEC_ID_VP9, AV_COL_PRI_BT709,
    AV_COL_RANGE_MPEG, AV_COL_SPC_BT709, AV_COL_TRC_BT709, AV_OPT_SEARCH_CHILDREN,
    AV_PICTURE_TYPE_I, AV_PICTURE_TYPE_NONE, AV_SAMPLE_FMT_FLT, AV_SAMPLE_FMT_FLTP, AVERROR_EAGAIN,
    AVERROR_EOF, AVFMT_GLOBALHEADER, AVFMT_NOFILE, AVIO_FLAG_WRITE, AvChannelLayout,
    AvFormatContextPrefix, AvFramePrefix, AvPacketPrefix, AvPixelFormat, AvRational,
    AvStreamPrefix,
};
use t3k_capture_record::{FfmpegDynamicApi, StudioExportQuality};
use t3k_graphics::ImageBuf;

use crate::modes::record_encode_gif::convert_bgr_to_yuv420p_bt709_direct;
use crate::modes::studio_media_io::{
    commit_temp_output_atomically_or_rescue, crop_or_pad_even_frame, make_sibling_temp_path,
};

const STUDIO_AUDIO_SAMPLE_RATE: u32 = 48_000;
const STUDIO_AUDIO_CHANNELS: u32 = 2;

/// 动态 FFmpeg WebM (VP9 CQ + Opus 立体声) 演播室导出编码器。
pub(crate) struct FfmpegWebmWriter {
    api: &'static FfmpegDynamicApi,
    fmt_ctx: *mut c_void,
    video_ctx: *mut c_void,
    video_stream: *mut c_void,
    video_frame: *mut c_void,
    video_pkt: *mut c_void,
    video_tb: AvRational,
    audio_ctx: *mut c_void,
    audio_stream: *mut c_void,
    audio_frame: *mut c_void,
    audio_pkt: *mut c_void,
    audio_swr: *mut c_void,
    audio_tb: AvRational,
    audio_frame_size: usize,
    audio_fifo: Vec<f32>,
    next_audio_pts: i64,
    width: u32,
    height: u32,
    header_written: bool,
    temp_path: PathBuf,
    final_path: PathBuf,
}

unsafe impl Send for FfmpegWebmWriter {}

impl FfmpegWebmWriter {
    pub(crate) fn open(
        width: u32,
        height: u32,
        fps: u32,
        quality: StudioExportQuality,
        enable_audio: bool,
        final_path: &Path,
    ) -> Result<Self, String> {
        let api = FfmpegDynamicApi::global();
        if !api.has_encode_mux_api() {
            return Err("ffmpeg_runtime_dll_unavailable_for_webm_vp9".to_string());
        }

        let mut v_codec = api.find_encoder_by_name("libvpx-vp9");
        if v_codec.is_null() {
            v_codec = api.find_encoder_by_id(AV_CODEC_ID_VP9);
        }
        if v_codec.is_null() {
            return Err("ffmpeg_vp9_encoder_not_found".to_string());
        }

        if let Some(parent) = final_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let temp_path = make_sibling_temp_path(final_path, "ff_webm");
        let c_fmt = CString::new("webm").map_err(|_| "invalid_webm_format")?;
        let c_out = CString::new(temp_path.to_string_lossy().as_ref())
            .map_err(|_| "invalid_webm_temp_path")?;

        let mut fmt_ctx: *mut c_void = std::ptr::null_mut();
        let alloc_res = unsafe {
            api.avformat_alloc_output_context2(
                &mut fmt_ctx,
                std::ptr::null(),
                c_fmt.as_ptr(),
                c_out.as_ptr(),
            )
        };
        let Some(mut fmt_nn) = std::ptr::NonNull::new(fmt_ctx.cast::<AvFormatContextPrefix>())
        else {
            return Err(format!("webm_alloc_output_context_failed:{alloc_res}"));
        };
        if alloc_res < 0 {
            unsafe { api.avformat_free_context(fmt_nn.as_ptr().cast()) };
            return Err(format!("webm_alloc_output_context_failed:{alloc_res}"));
        }

        let oformat_flags = unsafe {
            let fc = fmt_nn.as_ref();
            if let Some(ofmt) = std::ptr::NonNull::new(fc.oformat.cast_mut()) {
                ofmt.as_ref().flags
            } else {
                0
            }
        };

        let mut video_ctx = unsafe { api.avcodec_alloc_context3(v_codec) };
        if video_ctx.is_null() {
            unsafe { api.avformat_free_context(fmt_ctx) };
            return Err("webm_alloc_video_ctx_failed".to_string());
        }

        let video_tb = AvRational {
            num: 1,
            den: fps.max(1) as c_int,
        };
        let crf_val = match quality {
            StudioExportQuality::High => 24i64,
            StudioExportQuality::Compact => 37i64,
            StudioExportQuality::Recommended => 31i64,
        };

        unsafe {
            let _ = api.av_opt_set_image_size(
                video_ctx,
                c"video_size".as_ptr(),
                width as c_int,
                height as c_int,
                0,
            );
            let _ = api.av_opt_set_pixel_fmt(
                video_ctx,
                c"pixel_fmt".as_ptr(),
                AvPixelFormat::Yuv420p as c_int,
                0,
            );
            let _ = api.av_opt_set_q(video_ctx, c"time_base".as_ptr(), video_tb, 0);
            let _ = api.av_opt_set_int(video_ctx, c"b".as_ptr(), 0, 0);
            let _ = api.av_opt_set_int(video_ctx, c"crf".as_ptr(), crf_val, AV_OPT_SEARCH_CHILDREN);
            let _ = api.av_opt_set_int(video_ctx, c"cpu-used".as_ptr(), 4, AV_OPT_SEARCH_CHILDREN);
            let _ = api.av_opt_set(
                video_ctx,
                c"deadline".as_ptr(),
                c"good".as_ptr(),
                AV_OPT_SEARCH_CHILDREN,
            );
            let _ = api.av_opt_set_int(video_ctx, c"row-mt".as_ptr(), 1, AV_OPT_SEARCH_CHILDREN);
            if (oformat_flags & AVFMT_GLOBALHEADER) != 0 {
                let mut cf = 0i64;
                let _ = api.av_opt_get_int(video_ctx, c"flags".as_ptr(), 0, &mut cf);
                let _ = api.av_opt_set_int(
                    video_ctx,
                    c"flags".as_ptr(),
                    cf | AV_CODEC_FLAG_GLOBAL_HEADER,
                    0,
                );
            }
        }

        if unsafe { api.avcodec_open2(video_ctx, v_codec, std::ptr::null_mut()) } < 0 {
            unsafe {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
            }
            return Err("webm_open_vp9_encoder_failed".to_string());
        }

        let video_stream = unsafe { api.avformat_new_stream(fmt_ctx, v_codec) };
        if video_stream.is_null() {
            unsafe {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
            }
            return Err("webm_new_video_stream_failed".to_string());
        }
        unsafe {
            let st = &mut *(video_stream.cast::<AvStreamPrefix>());
            if api.avcodec_parameters_from_context(st.codecpar, video_ctx) < 0 {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
                return Err("webm_video_codecpar_failed".to_string());
            }
            st.time_base = video_tb;
        }

        let mut writer = Self {
            api,
            fmt_ctx,
            video_ctx,
            video_stream,
            video_frame: std::ptr::null_mut(),
            video_pkt: std::ptr::null_mut(),
            video_tb,
            audio_ctx: std::ptr::null_mut(),
            audio_stream: std::ptr::null_mut(),
            audio_frame: std::ptr::null_mut(),
            audio_pkt: std::ptr::null_mut(),
            audio_swr: std::ptr::null_mut(),
            audio_tb: AvRational {
                num: 1,
                den: STUDIO_AUDIO_SAMPLE_RATE as c_int,
            },
            audio_frame_size: 960,
            audio_fifo: Vec::new(),
            next_audio_pts: 0,
            width,
            height,
            header_written: false,
            temp_path,
            final_path: final_path.to_path_buf(),
        };

        if enable_audio && api.has_swresample() {
            writer.try_init_opus_audio_stream(quality, oformat_flags);
        }

        if (oformat_flags & AVFMT_NOFILE) == 0 {
            let pb_ptr = unsafe { &mut fmt_nn.as_mut().pb };
            if unsafe { api.avio_open(pb_ptr, c_out.as_ptr(), AVIO_FLAG_WRITE) } < 0 {
                return Err("webm_avio_open_failed".to_string());
            }
        }

        let hdr_ret = unsafe { api.avformat_write_header(fmt_ctx, std::ptr::null_mut()) };
        if hdr_ret < 0 {
            return Err(format!("webm_write_header_failed:{hdr_ret}"));
        }
        writer.header_written = true;

        let raw_vframe = api.av_frame_alloc();
        writer.video_frame = raw_vframe;
        writer.video_pkt = api.av_packet_alloc();
        let Some(mut vf_nn) = std::ptr::NonNull::new(raw_vframe.cast::<AvFramePrefix>()) else {
            return Err("webm_video_frame_alloc_failed".to_string());
        };
        if writer.video_pkt.is_null() {
            return Err("webm_video_frame_alloc_failed".to_string());
        }
        unsafe {
            let vf = vf_nn.as_mut();
            vf.format = AvPixelFormat::Yuv420p as c_int;
            vf.width = width as c_int;
            vf.height = height as c_int;
            vf.colorspace = AV_COL_SPC_BT709;
            vf.color_primaries = AV_COL_PRI_BT709;
            vf.color_trc = AV_COL_TRC_BT709;
            vf.color_range = AV_COL_RANGE_MPEG;
            if api.av_frame_get_buffer(vf_nn.as_ptr().cast(), 0) < 0 {
                return Err("webm_video_frame_get_buffer_failed".to_string());
            }
        }

        Ok(writer)
    }

    fn try_init_opus_audio_stream(&mut self, quality: StudioExportQuality, oformat_flags: c_int) {
        let api = self.api;
        let mut a_codec = api.find_encoder_by_name("libopus");
        if a_codec.is_null() {
            a_codec = api.find_encoder_by_name("opus");
        }
        if a_codec.is_null() {
            a_codec = api.find_encoder_by_id(AV_CODEC_ID_OPUS);
        }
        if a_codec.is_null() {
            return;
        }
        let mut a_ctx = unsafe { api.avcodec_alloc_context3(a_codec) };
        if a_ctx.is_null() {
            return;
        }
        let opus_bitrate = match quality {
            StudioExportQuality::High => 128_000i64,
            StudioExportQuality::Compact => 64_000i64,
            StudioExportQuality::Recommended => 96_000i64,
        };
        let mut out_layout = AvChannelLayout::default();
        unsafe {
            api.av_channel_layout_default(&mut out_layout, STUDIO_AUDIO_CHANNELS as c_int);
            let _ = api.av_opt_set_int(a_ctx, c"ar".as_ptr(), STUDIO_AUDIO_SAMPLE_RATE as i64, 0);
            let _ = api.av_opt_set_chlayout(a_ctx, c"ch_layout".as_ptr(), &out_layout, 0);
            let _ = api.av_opt_set_int(a_ctx, c"b".as_ptr(), opus_bitrate, 0);
            if (oformat_flags & AVFMT_GLOBALHEADER) != 0 {
                let mut cf = 0i64;
                let _ = api.av_opt_get_int(a_ctx, c"flags".as_ptr(), 0, &mut cf);
                let _ = api.av_opt_set_int(
                    a_ctx,
                    c"flags".as_ptr(),
                    cf | AV_CODEC_FLAG_GLOBAL_HEADER,
                    0,
                );
            }
        }

        let mut chosen_fmt = AV_SAMPLE_FMT_FLTP;
        let mut opened = false;
        for candidate_fmt in [AV_SAMPLE_FMT_FLTP, AV_SAMPLE_FMT_FLT] {
            unsafe {
                let _ = api.av_opt_set_sample_fmt(a_ctx, c"sample_fmt".as_ptr(), candidate_fmt, 0);
            }
            if unsafe { api.avcodec_open2(a_ctx, a_codec, std::ptr::null_mut()) } >= 0 {
                chosen_fmt = candidate_fmt;
                opened = true;
                break;
            }
        }
        if !opened {
            unsafe {
                api.avcodec_free_context(&mut a_ctx);
                api.av_channel_layout_uninit(&mut out_layout);
            }
            return;
        }

        let mut fs = 0i64;
        let _ = unsafe { api.av_opt_get_int(a_ctx, c"frame_size".as_ptr(), 0, &mut fs) };
        let frame_samples = if fs > 0 { fs as usize } else { 960 };

        let mut in_layout = AvChannelLayout::default();
        let mut swr_ctx: *mut c_void = std::ptr::null_mut();
        unsafe {
            api.av_channel_layout_default(&mut in_layout, STUDIO_AUDIO_CHANNELS as c_int);
        }
        let swr_ok = unsafe {
            api.swr_alloc_set_opts2(
                &mut swr_ctx,
                &out_layout,
                chosen_fmt,
                STUDIO_AUDIO_SAMPLE_RATE as c_int,
                &in_layout,
                AV_SAMPLE_FMT_FLT,
                STUDIO_AUDIO_SAMPLE_RATE as c_int,
                0,
                std::ptr::null_mut(),
            ) >= 0
                && !swr_ctx.is_null()
                && api.swr_init(swr_ctx) >= 0
        };
        unsafe { api.av_channel_layout_uninit(&mut in_layout) };

        let a_stream = if swr_ok {
            unsafe { api.avformat_new_stream(self.fmt_ctx, a_codec) }
        } else {
            std::ptr::null_mut()
        };
        let a_par_ok = !a_stream.is_null()
            && unsafe {
                let st = &mut *(a_stream.cast::<AvStreamPrefix>());
                st.time_base = self.audio_tb;
                api.avcodec_parameters_from_context(st.codecpar, a_ctx) >= 0
            };
        let a_frame = api.av_frame_alloc();
        let a_pkt = api.av_packet_alloc();
        let a_buf_ok = a_par_ok
            && !a_frame.is_null()
            && !a_pkt.is_null()
            && unsafe {
                let fr = &mut *(a_frame.cast::<AvFramePrefix>());
                fr.nb_samples = frame_samples as c_int;
                fr.format = chosen_fmt;
                fr.sample_rate = STUDIO_AUDIO_SAMPLE_RATE as c_int;
                let _ = api.av_channel_layout_copy(&mut fr.ch_layout, &out_layout);
                api.av_frame_get_buffer(a_frame, 0) >= 0
            };
        unsafe { api.av_channel_layout_uninit(&mut out_layout) };

        if a_buf_ok {
            self.audio_ctx = a_ctx;
            self.audio_stream = a_stream;
            self.audio_frame = a_frame;
            self.audio_pkt = a_pkt;
            self.audio_swr = swr_ctx;
            self.audio_frame_size = frame_samples;
        } else {
            unsafe {
                if !a_pkt.is_null() {
                    let mut p = a_pkt;
                    api.av_packet_free(&mut p);
                }
                if !a_frame.is_null() {
                    let mut f = a_frame;
                    api.av_frame_free(&mut f);
                }
                if !swr_ctx.is_null() {
                    let mut s = swr_ctx;
                    api.swr_free(&mut s);
                }
                api.avcodec_free_context(&mut a_ctx);
            }
        }
    }

    fn drain_packets(&mut self, is_audio: bool) -> Result<(), String> {
        let (ctx, stream, pkt, src_tb) = if is_audio {
            (self.audio_ctx, self.audio_stream, self.audio_pkt, self.audio_tb)
        } else {
            (self.video_ctx, self.video_stream, self.video_pkt, self.video_tb)
        };
        if ctx.is_null() || stream.is_null() || pkt.is_null() {
            return Ok(());
        }
        loop {
            let r = unsafe { self.api.avcodec_receive_packet(ctx, pkt) };
            if r == AVERROR_EAGAIN || r == AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(format!("webm_receive_packet_failed:{r}"));
            }
            unsafe {
                let st = &*(stream.cast::<AvStreamPrefix>());
                self.api.av_packet_rescale_ts(pkt, src_tb, st.time_base);
                let p = &mut *(pkt.cast::<AvPacketPrefix>());
                p.stream_index = st.index;
                let w = self.api.av_interleaved_write_frame(self.fmt_ctx, pkt);
                self.api.av_packet_unref(pkt);
                if w < 0 {
                    return Err(format!("webm_write_packet_failed:{w}"));
                }
            }
        }
    }

    pub(crate) fn write_frame(&mut self, frame: &ImageBuf, frame_idx: i64) -> Result<(), String> {
        if unsafe { self.api.av_frame_make_writable(self.video_frame) } < 0 {
            return Err("webm_video_frame_not_writable".to_string());
        }
        let cropped = crop_or_pad_even_frame(frame, self.width, self.height);
        let wu = self.width as usize;
        let hu = self.height as usize;
        unsafe {
            let vf = &mut *(self.video_frame.cast::<AvFramePrefix>());
            let y_ptr = vf.data[0];
            let u_ptr = vf.data[1];
            let v_ptr = vf.data[2];
            let y_ls = usize::try_from(vf.linesize[0]).unwrap_or(0);
            let u_ls = usize::try_from(vf.linesize[1]).unwrap_or(0);
            let v_ls = usize::try_from(vf.linesize[2]).unwrap_or(0);
            let cw = wu / 2;
            let ch = hu / 2;
            if y_ptr.is_null() || u_ptr.is_null() || v_ptr.is_null() || y_ls < wu || u_ls < cw || v_ls < cw {
                return Err("webm_video_frame_planes_invalid".to_string());
            }
            let y_slice = std::slice::from_raw_parts_mut(y_ptr, y_ls * hu);
            let u_slice = std::slice::from_raw_parts_mut(u_ptr, u_ls * ch);
            let v_slice = std::slice::from_raw_parts_mut(v_ptr, v_ls * ch);
            if !convert_bgr_to_yuv420p_bt709_direct(
                cropped.as_bytes(),
                self.width,
                self.height,
                cropped.stride(),
                cropped.format().bytes_per_pixel(),
                y_slice,
                y_ls,
                u_slice,
                u_ls,
                v_slice,
                v_ls,
            ) {
                return Err("webm_bt709_csc_failed".to_string());
            }
            vf.pts = frame_idx;
            vf.pict_type = if frame_idx == 0 {
                AV_PICTURE_TYPE_I
            } else {
                AV_PICTURE_TYPE_NONE
            };
            if self.api.avcodec_send_frame(self.video_ctx, self.video_frame) < 0 {
                return Err("webm_send_video_frame_failed".to_string());
            }
        }
        self.drain_packets(false)
    }

    fn encode_audio_block(&mut self, nb_samples: usize, pts: i64) -> Result<(), String> {
        let Some(mut af_nn) = std::ptr::NonNull::new(self.audio_frame.cast::<AvFramePrefix>())
        else {
            return Ok(());
        };
        if self.audio_ctx.is_null() || self.audio_swr.is_null() || nb_samples == 0 {
            return Ok(());
        }
        if unsafe { self.api.av_frame_make_writable(af_nn.as_ptr().cast()) } < 0 {
            return Err("webm_audio_frame_not_writable".to_string());
        }
        let total = nb_samples * (STUDIO_AUDIO_CHANNELS as usize);
        let input_planes: [*const u8; 1] = [self.audio_fifo.as_ptr().cast::<u8>()];
        unsafe {
            let af = af_nn.as_mut();
            af.nb_samples = nb_samples as c_int;
            let converted = self.api.swr_convert(
                self.audio_swr,
                af.data.as_ptr().cast(),
                nb_samples as c_int,
                input_planes.as_ptr(),
                nb_samples as c_int,
            );
            if converted < 0 {
                return Err(format!("webm_swr_convert_failed:{converted}"));
            }
            af.pts = pts;
            af.nb_samples = converted;
            if self.api.avcodec_send_frame(self.audio_ctx, af_nn.as_ptr().cast()) < 0 {
                return Err("webm_send_audio_frame_failed".to_string());
            }
        }
        self.audio_fifo.drain(..total.min(self.audio_fifo.len()));
        self.drain_packets(true)
    }

    pub(crate) fn write_audio_samples(
        &mut self,
        interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_samples: i64,
    ) -> Result<(), String> {
        if self.audio_ctx.is_null() || nb_samples == 0 || channels != STUDIO_AUDIO_CHANNELS {
            return Ok(());
        }
        let need = (nb_samples as usize) * (channels as usize);
        if interleaved_f32.len() < need {
            return Err("webm_audio_chunk_truncated".to_string());
        }
        if self.audio_fifo.is_empty() && pts_samples > self.next_audio_pts {
            self.next_audio_pts = pts_samples;
        }
        self.audio_fifo.extend_from_slice(&interleaved_f32[..need]);
        let block = self.audio_frame_size.max(1);
        let block_floats = block * (STUDIO_AUDIO_CHANNELS as usize);
        while self.audio_fifo.len() >= block_floats {
            let pts = self.next_audio_pts;
            self.next_audio_pts += block as i64;
            self.encode_audio_block(block, pts)?;
        }
        Ok(())
    }

    fn cleanup(&mut self) {
        unsafe {
            if !self.audio_pkt.is_null() {
                self.api.av_packet_free(&mut self.audio_pkt);
            }
            if !self.audio_swr.is_null() {
                self.api.swr_free(&mut self.audio_swr);
            }
            if !self.audio_frame.is_null() {
                self.api.av_frame_free(&mut self.audio_frame);
            }
            if !self.audio_ctx.is_null() {
                self.api.avcodec_free_context(&mut self.audio_ctx);
            }
            if !self.video_pkt.is_null() {
                self.api.av_packet_free(&mut self.video_pkt);
            }
            if !self.video_frame.is_null() {
                self.api.av_frame_free(&mut self.video_frame);
            }
            if !self.video_ctx.is_null() {
                self.api.avcodec_free_context(&mut self.video_ctx);
            }
            if let Some(mut fc_nn) =
                std::ptr::NonNull::new(self.fmt_ctx.cast::<AvFormatContextPrefix>())
            {
                let fc = fc_nn.as_mut();
                if !fc.pb.is_null() {
                    let _ = self.api.avio_closep(&mut fc.pb);
                }
                self.api.avformat_free_context(fc_nn.as_ptr().cast());
                self.fmt_ctx = std::ptr::null_mut();
            }
        }
        self.header_written = false;
    }

    pub(crate) fn finalize(mut self) -> Result<PathBuf, String> {
        if !self.audio_ctx.is_null() && !self.audio_fifo.is_empty() {
            let ch = STUDIO_AUDIO_CHANNELS as usize;
            let rem = self.audio_fifo.len() / ch;
            if rem > 0 {
                let pad_to = self.audio_frame_size.max(rem);
                self.audio_fifo.resize(pad_to * ch, 0.0);
                let pts = self.next_audio_pts;
                self.next_audio_pts += pad_to as i64;
                let _ = self.encode_audio_block(pad_to, pts);
            }
        }
        if !self.video_ctx.is_null()
            && unsafe { self.api.avcodec_send_frame(self.video_ctx, std::ptr::null()) } >= 0
        {
            let _ = self.drain_packets(false);
        }
        if !self.audio_ctx.is_null()
            && unsafe { self.api.avcodec_send_frame(self.audio_ctx, std::ptr::null()) } >= 0
        {
            let _ = self.drain_packets(true);
        }
        let tr_ok = self.header_written
            && unsafe { self.api.av_write_trailer(self.fmt_ctx) } >= 0;
        self.cleanup();
        if !tr_ok {
            let _ = std::fs::remove_file(&self.temp_path);
            return Err("webm_write_trailer_failed".to_string());
        }
        commit_temp_output_atomically_or_rescue(&self.temp_path, &self.final_path)
    }
}

impl Drop for FfmpegWebmWriter {
    fn drop(&mut self) {
        self.cleanup();
        if self.temp_path.exists() {
            let _ = std::fs::remove_file(&self.temp_path);
        }
    }
}
