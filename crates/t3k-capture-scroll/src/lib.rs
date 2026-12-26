//! `t3k-capture-scroll` — Tools3000 纯 Rust 2024 零 OpenCV 1D 长截图拼接、2D 全景画布与多图拼图引擎。
//!
//! 核心算法全部纯 Rust 实现并原生支持 x64 与 ARM64：
//! - `fft_phase`：`rustfft` 行列可分离 2D FFT + Hann 窗 + 归一化互功率谱多峰相位相关；
//! - `zncc_match`：`f64` 2D 积分图 + FFT 加速 ZNCC 模板匹配（1:1 数学等价 `TM_CCOEFF_NORMED`）+ 次峰比 + 自重复检测；
//! - `distance_transform`：Felzenszwalb-Huttenlocher $O(W \cdot H)$ 精确欧氏距离变换；
//! - `scroll_1d`：1D 垂直长截图拼接状态机、固定页眉/页脚剥离与视觉守卫加固；
//! - `scroll_pan_2d`：2D 全向/横向自由平移全景画布 + First-Write-Wins 羽化 + `fast_image_resize` 实时胶片条；
//! - `collage`：6 布局 + 6 背景 + `tiny-skia` 抗锯齿圆角投影 + 分块无损旋转 + `png` 无损编码导出。
//!
//! Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.

pub mod collage;
pub mod distance_transform;
pub mod fft_phase;
pub mod module;
pub mod scroll_1d;
pub mod scroll_pan_2d;
pub mod zncc_match;

pub use collage::{
    CollageBackgroundStyle, CollageLayoutEngine, CollageLayoutMode, CollageLayoutResult,
    CollageStyleOptions, CollageTileItem, FreeformSnapGuide, FreeformSnapOutcome,
};
pub use distance_transform::{
    compute_seam_feather_weights, edt_1d_squared, euclidean_distance_transform,
    euclidean_distance_transform_sq,
};
pub use fft_phase::{
    PhaseCorrelateOptions, PhasePeak, create_hann_window, fft_2d_inplace, optimal_fft_dim,
    phase_correlate_f32_multi_peak, phase_correlate_images, phase_correlate_shift,
};
pub use module::{CAPTURE_SCROLL_MODULE_ID, CaptureScrollFeatureModule};
pub use scroll_1d::{
    FrameAbsDiffStats, ManualResyncDecision, ManualResyncGuard, ManualResyncPolicy,
    OverlapVerification, ScrollFrameTransition, VerticalScrollStitcher, analyze_frame_transition,
    compute_absdiff_stats, compute_content_horiz_roi, compute_frame_texture_std,
    compute_row_activity, detect_dynamic_anomaly_regions, detect_sticky_vertical_margins,
    evaluate_overlap_at_delta, stitch_vertical_frames,
};
pub use scroll_pan_2d::{
    PAN_DEFAULT_BUDGET_BYTES, PanAddResult, ScrollPanCanvas, estimate_pan_displacement,
    resize_image_high_quality,
};
pub use zncc_match::{
    IntegralImage, SelfRepetitionReport, ZnccPeakAnalysis, ZnccResponseMap, detect_self_repetition,
    find_primary_and_secondary_peaks, zncc_match_gray_u8, zncc_match_template,
};
