//! 播客级 48kHz 实时音频 DSP 处理链 (`VoiceEnhancer`) 与双轨无损混音器 (`DualTrackAudioMixer`)。
//!
//! 处理链路（严格仅作用于麦克风输入通道，系统扬声器环回 100% 原样直通，不做闪避压低）：
//! 1. 85Hz 二阶 Butterworth 高通滤波 (HPF)：滤除空调低频嗡鸣、桌面敲击与喷麦噗声；
//! 2. 自适应底噪本底追踪与平滑降噪门：静音间隙柔化环境风扇嘶嘶声，2ms 瞬态开启、160ms 字尾保持；
//! 3. 双二阶播客均衡器 (Biquad EQ)：260Hz (-2.2dB) 去闷 + 3.4kHz (+3.2dB) 提亮人声清晰度；
//! 4. 广播级 3:1 柔和压缩器 + `-1.0 dBFS (0.89)` Tanh 无削波软限幅。

use std::f64::consts::PI;

use crate::constants::{
    VOICE_COMP_THRESHOLD, VOICE_DEFAULT_SAMPLE_RATE, VOICE_GATE_FLOOR_GAIN, VOICE_HPF_CUTOFF_HZ,
    VOICE_HPF_Q, VOICE_LIMITER_CEILING, VOICE_MAKEUP_GAIN, VOICE_MIN_SAMPLE_RATE,
    VOICE_MUD_CUT_GAIN_DB, VOICE_MUD_CUT_HZ, VOICE_MUD_CUT_Q, VOICE_PRESENCE_BOOST_GAIN_DB,
    VOICE_PRESENCE_BOOST_HZ, VOICE_PRESENCE_BOOST_Q, VOICE_SOFT_KNEE_START,
};

#[derive(Debug, Clone, Copy)]
struct BiquadState {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1_l: f64,
    z2_l: f64,
    z1_r: f64,
    z2_r: f64,
}

impl Default for BiquadState {
    fn default() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }
}

impl BiquadState {
    fn configure_high_pass(&mut self, sr: u32, freq_hz: f64, q: f64) {
        let w0 = 2.0 * PI * freq_hz / (sr as f64);
        let cosw = w0.cos();
        let sinw = w0.sin();
        let alpha = sinw / (2.0 * q);
        let a0 = 1.0 + alpha;
        self.b0 = ((1.0 + cosw) * 0.5) / a0;
        self.b1 = -(1.0 + cosw) / a0;
        self.b2 = ((1.0 + cosw) * 0.5) / a0;
        self.a1 = (-2.0 * cosw) / a0;
        self.a2 = (1.0 - alpha) / a0;
    }

    fn configure_peaking_eq(&mut self, sr: u32, freq_hz: f64, q: f64, gain_db: f64) {
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * freq_hz / (sr as f64);
        let cosw = w0.cos();
        let sinw = w0.sin();
        let alpha = sinw / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        self.b0 = (1.0 + alpha * a) / a0;
        self.b1 = (-2.0 * cosw) / a0;
        self.b2 = (1.0 - alpha * a) / a0;
        self.a1 = (-2.0 * cosw) / a0;
        self.a2 = (1.0 - alpha / a) / a0;
    }

    fn reset_state(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    #[inline]
    fn process_frame(&mut self, left: &mut f32, right: &mut f32) {
        let in_l = *left as f64;
        let out_l = self.b0 * in_l + self.z1_l;
        self.z1_l = self.b1 * in_l - self.a1 * out_l + self.z2_l;
        self.z2_l = self.b2 * in_l - self.a2 * out_l;
        *left = out_l as f32;

        let in_r = *right as f64;
        let out_r = self.b0 * in_r + self.z1_r;
        self.z1_r = self.b1 * in_r - self.a1 * out_r + self.z2_r;
        self.z2_r = self.b2 * in_r - self.a2 * out_r;
        *right = out_r as f32;
    }
}

/// 无削波平滑软限幅器（`-1.0 dBFS` 天花板，防止爆音与硬削波失真）。
#[inline]
pub fn soft_limit_sample(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= VOICE_SOFT_KNEE_START {
        return x;
    }
    let sign = if x >= 0.0 { 1.0 } else { -1.0 };
    let excess = (ax - VOICE_SOFT_KNEE_START) / (1.0 - VOICE_SOFT_KNEE_START);
    let limited = sign * (VOICE_SOFT_KNEE_START + (VOICE_LIMITER_CEILING - VOICE_SOFT_KNEE_START) * excess.tanh());
    limited.clamp(-VOICE_LIMITER_CEILING, VOICE_LIMITER_CEILING)
}

/// 48kHz 播客级实时人声增强引擎。
#[derive(Debug, Clone)]
pub struct VoiceEnhancer {
    sample_rate: u32,
    high_pass_85hz: BiquadState,
    mud_cut_260hz: BiquadState,
    presence_boost_3400hz: BiquadState,
    fast_env: f32,
    noise_floor: f32,
    gate_gain: f32,
    comp_env: f32,
    voice_hold_sec: f32,
}

impl Default for VoiceEnhancer {
    fn default() -> Self {
        Self::new(VOICE_DEFAULT_SAMPLE_RATE)
    }
}

impl VoiceEnhancer {
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(VOICE_MIN_SAMPLE_RATE);
        let mut enhancer = Self {
            sample_rate: sr,
            high_pass_85hz: BiquadState::default(),
            mud_cut_260hz: BiquadState::default(),
            presence_boost_3400hz: BiquadState::default(),
            fast_env: 0.0,
            noise_floor: 0.0018,
            gate_gain: 1.0,
            comp_env: 0.0,
            voice_hold_sec: 0.0,
        };
        enhancer.init_filters();
        enhancer
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 系统音频直通增益乘数（恒为 `1.0`，系统声音 100% 原样保留不做闪避压低）。
    #[inline]
    pub const fn current_system_ducking_gain(&self) -> f32 {
        1.0
    }

    fn init_filters(&mut self) {
        self.high_pass_85hz
            .configure_high_pass(self.sample_rate, VOICE_HPF_CUTOFF_HZ, VOICE_HPF_Q);
        self.mud_cut_260hz.configure_peaking_eq(
            self.sample_rate,
            VOICE_MUD_CUT_HZ,
            VOICE_MUD_CUT_Q,
            VOICE_MUD_CUT_GAIN_DB,
        );
        self.presence_boost_3400hz.configure_peaking_eq(
            self.sample_rate,
            VOICE_PRESENCE_BOOST_HZ,
            VOICE_PRESENCE_BOOST_Q,
            VOICE_PRESENCE_BOOST_GAIN_DB,
        );
    }

    pub fn reset(&mut self) {
        self.high_pass_85hz.reset_state();
        self.mud_cut_260hz.reset_state();
        self.presence_boost_3400hz.reset_state();
        self.fast_env = 0.0;
        self.noise_floor = 0.0018;
        self.gate_gain = 1.0;
        self.comp_env = 0.0;
        self.voice_hold_sec = 0.0;
    }

    /// 原地处理交错立体声浮点采样（`[L0, R0, L1, R1, ...]`），返回当前块语音活跃度 `[0.0, 1.0]`。
    pub fn process_interleaved_stereo(&mut self, samples: &mut [f32]) -> f32 {
        let frame_count = samples.len() / 2;
        if frame_count == 0 {
            return 0.0;
        }

        let sr = self.sample_rate as f32;
        let dt = 1.0 / sr;
        let env_attack = (-1.0 / (0.0025 * sr)).exp();
        let env_release = (-1.0 / (0.045 * sr)).exp();
        let gate_open_coeff = (-1.0 / (0.0020 * sr)).exp();
        let gate_close_coeff = (-1.0 / (0.140 * sr)).exp();
        let comp_attack = (-1.0 / (0.008 * sr)).exp();
        let comp_release = (-1.0 / (0.160 * sr)).exp();

        let mut active_speech_frames = 0usize;

        for frame in samples.as_chunks_mut::<2>().0 {
            let mut l = if frame[0].is_finite() { frame[0] } else { 0.0 };
            let mut r = if frame[1].is_finite() { frame[1] } else { 0.0 };

            // 1. 85Hz 高通除低频震动与喷麦
            self.high_pass_85hz.process_frame(&mut l, &mut r);

            // 2. 自适应底噪本底追踪与平滑降噪门
            let abs_peak = l.abs().max(r.abs());
            if abs_peak > self.fast_env {
                self.fast_env = env_attack * self.fast_env + (1.0 - env_attack) * abs_peak;
            } else {
                self.fast_env = env_release * self.fast_env + (1.0 - env_release) * abs_peak;
            }

            if self.fast_env < self.noise_floor {
                self.noise_floor = 0.996 * self.noise_floor + 0.004 * self.fast_env;
            } else if self.fast_env < self.noise_floor * 2.1 {
                self.noise_floor = 0.99985 * self.noise_floor + 0.00015 * self.fast_env;
            }
            self.noise_floor = self.noise_floor.clamp(0.00025, 0.016);

            let speech_threshold = (self.noise_floor * 2.85).max(0.0065);
            let is_speech = self.fast_env >= speech_threshold;
            if is_speech {
                self.voice_hold_sec = 0.16;
                active_speech_frames += 1;
            } else if self.voice_hold_sec > 0.0 {
                self.voice_hold_sec = (self.voice_hold_sec - dt).max(0.0);
            }

            let target_gate = if is_speech || self.voice_hold_sec > 0.0 {
                1.0
            } else {
                VOICE_GATE_FLOOR_GAIN
            };
            if target_gate > self.gate_gain {
                self.gate_gain =
                    gate_open_coeff * self.gate_gain + (1.0 - gate_open_coeff) * target_gate;
            } else {
                self.gate_gain =
                    gate_close_coeff * self.gate_gain + (1.0 - gate_close_coeff) * target_gate;
            }

            l *= self.gate_gain;
            r *= self.gate_gain;

            // 3. 播客双二阶均衡
            self.mud_cut_260hz.process_frame(&mut l, &mut r);
            self.presence_boost_3400hz.process_frame(&mut l, &mut r);

            // 4. 自动增益柔和压缩与 -1.0 dBFS 软限幅
            l *= VOICE_MAKEUP_GAIN;
            r *= VOICE_MAKEUP_GAIN;
            let post_eq_peak = l.abs().max(r.abs());
            if post_eq_peak > self.comp_env {
                self.comp_env = comp_attack * self.comp_env + (1.0 - comp_attack) * post_eq_peak;
            } else {
                self.comp_env =
                    comp_release * self.comp_env + (1.0 - comp_release) * post_eq_peak;
            }

            let comp_gain = if self.comp_env > VOICE_COMP_THRESHOLD {
                let target_out =
                    VOICE_COMP_THRESHOLD + (self.comp_env - VOICE_COMP_THRESHOLD) * 0.34;
                target_out / (self.comp_env + 1e-6)
            } else {
                1.0
            };
            l *= comp_gain;
            r *= comp_gain;

            frame[0] = soft_limit_sample(l);
            frame[1] = soft_limit_sample(r);
        }

        (active_speech_frames as f32) / (frame_count as f32)
    }
}

/// 双轨混音器实时电平表快照。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AudioMixerMeterSnapshot {
    pub system_peak: f32,
    pub microphone_peak: f32,
    pub mixed_peak: f32,
    pub voice_activity: f32,
}

/// 系统环回 + 麦克风双轨混音器（支持独立增益、独立静音与可选人声增强）。
#[derive(Debug, Clone)]
pub struct DualTrackAudioMixer {
    system_volume: f32,
    microphone_volume: f32,
    system_muted: bool,
    microphone_muted: bool,
    voice_enhance_enabled: bool,
    enhancer: VoiceEnhancer,
    mic_scratch: Vec<f32>,
}

impl Default for DualTrackAudioMixer {
    fn default() -> Self {
        Self::new(VOICE_DEFAULT_SAMPLE_RATE, true)
    }
}

impl DualTrackAudioMixer {
    pub fn new(sample_rate: u32, voice_enhance_enabled: bool) -> Self {
        Self {
            system_volume: 1.0,
            microphone_volume: 1.0,
            system_muted: false,
            microphone_muted: false,
            voice_enhance_enabled,
            enhancer: VoiceEnhancer::new(sample_rate),
            mic_scratch: Vec::new(),
        }
    }

    pub fn set_volumes(&mut self, system_volume: f32, microphone_volume: f32) {
        self.system_volume = system_volume.clamp(0.0, 2.0);
        self.microphone_volume = microphone_volume.clamp(0.0, 2.0);
    }

    pub fn set_system_muted(&mut self, muted: bool) {
        self.system_muted = muted;
    }

    pub fn set_microphone_muted(&mut self, muted: bool) {
        self.microphone_muted = muted;
    }

    pub fn toggle_system_muted(&mut self) -> bool {
        self.system_muted = !self.system_muted;
        self.system_muted
    }

    pub fn toggle_microphone_muted(&mut self) -> bool {
        self.microphone_muted = !self.microphone_muted;
        self.microphone_muted
    }

    pub const fn is_system_muted(&self) -> bool {
        self.system_muted
    }

    pub const fn is_microphone_muted(&self) -> bool {
        self.microphone_muted
    }

    pub fn set_voice_enhance_enabled(&mut self, enabled: bool) {
        self.voice_enhance_enabled = enabled;
        if !enabled {
            self.enhancer.reset();
        }
    }

    /// 混音一块交错立体声帧（`system_pcm` 与 `mic_pcm` 均可选，长度按 `out_mixed` 偶数帧对齐）。
    ///
    /// - 系统声音 100% 保持原样动态直通，不受人声增强或闪避影响；
    /// - 麦克风静音时输出严格为 `0.0`，不影响系统音轨；
    /// - 混音总输出经防削波限幅，确保任意输入下绝不超过 `[-1.0, 1.0]`。
    pub fn mix_interleaved_stereo(
        &mut self,
        system_pcm: Option<&[f32]>,
        mic_pcm: Option<&[f32]>,
        out_mixed: &mut [f32],
    ) -> AudioMixerMeterSnapshot {
        let samples = out_mixed.len() & !1;
        out_mixed[..samples].fill(0.0);
        if samples == 0 {
            return AudioMixerMeterSnapshot::default();
        }

        let mut meter = AudioMixerMeterSnapshot::default();

        // 1. 预处理麦克风轨（若存在且未静音）
        let has_active_mic = !self.microphone_muted && mic_pcm.is_some();
        if has_active_mic && let Some(src_mic) = mic_pcm {
            let copy_len = samples.min(src_mic.len() & !1);
            self.mic_scratch.resize(samples, 0.0);
            self.mic_scratch[..copy_len].copy_from_slice(&src_mic[..copy_len]);
            self.mic_scratch[copy_len..samples].fill(0.0);

            if self.voice_enhance_enabled {
                meter.voice_activity = self
                    .enhancer
                    .process_interleaved_stereo(&mut self.mic_scratch[..samples]);
            }
            let gain = self.microphone_volume;
            for s in &mut self.mic_scratch[..samples] {
                *s *= gain;
                meter.microphone_peak = meter.microphone_peak.max(s.abs());
            }
        }

        // 2. 叠加系统音轨（原样无损直通）+ 麦克风轨 + 总线防削波软限幅
        let sys_gain = if self.system_muted {
            0.0
        } else {
            self.system_volume * self.enhancer.current_system_ducking_gain()
        };
        for i in 0..samples {
            let sys_sample = system_pcm
                .and_then(|s| s.get(i).copied())
                .filter(|v| v.is_finite())
                .unwrap_or(0.0)
                * sys_gain;
            meter.system_peak = meter.system_peak.max(sys_sample.abs());

            let mic_sample = if has_active_mic {
                self.mic_scratch[i]
            } else {
                0.0
            };

            let combined = sys_sample + mic_sample;
            let limited = if combined.abs() > 0.92 {
                soft_limit_sample(combined).clamp(-0.98, 0.98)
            } else {
                combined.clamp(-1.0, 1.0)
            };
            out_mixed[i] = limited;
            meter.mixed_peak = meter.mixed_peak.max(limited.abs());
        }

        meter
    }
}
