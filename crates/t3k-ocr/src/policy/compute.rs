//! 离线 OCR 计算后端路由、慢 GPU 延迟感知淘汰、`#477` 0-quad Canary 零误杀守卫、
//! 600s 安全 CPU 冷却锁存、SVTR DirectML 甜点桶与 DBNet 3 档检测桶 LRU-2 策略（SSOT）。

use crate::types::{DeepOcrRunStats, DetProbMapDiagnostics, OcrImage};

/// 常规多行长图单阶段心跳续期超时（45s）。
pub const OCR_STAGE_TIMEOUT_MS: u32 = 45_000;
/// 首次冷启/DirectML 着色器编译预算（30s）。
pub const OCR_COLD_START_TIMEOUT_MS: u32 = 30_000;
/// 安全 CPU 模式冷却 TTL（10 分钟 = 600s）。
pub const SAFE_CPU_COOLDOWN_SECONDS: i64 = 600;
/// 触发安全 CPU 冷却的连续超时次数（首次超时立即锁存，绝不让用户二次白等）。
pub const CONSECUTIVE_TIMEOUTS_FOR_SAFE_MODE: u32 = 1;

/// 探针期慢 GPU 自动淘汰阈值（仅 `"auto"` 模式生效）。
pub const SLOW_GPU_PROBE_TOTAL_THRESHOLD_MS: i64 = 6_000;
pub const SLOW_GPU_PROBE_INFER_THRESHOLD_MS: i64 = 2_500;
pub const SLOW_GPU_PROBE_MIN_INFER_FOR_RATIO_MS: i64 = 1_000;

/// 运行期病态慢 GPU 推理判定阈值（精准覆盖 Issue `#454` 单行 19.2s，绝不误判大批量多行长图）。
pub const SLOW_GPU_RUNTIME_REC_THRESHOLD_MS: i64 = 6_000;
pub const SLOW_GPU_RUNTIME_TOTAL_THRESHOLD_MS: i64 = 10_000;
pub const SLOW_GPU_RUNTIME_MAX_STRIPS: u32 = 4;

/// `#477` DBNet 语义 Canary 探针校验与运行时零误杀退化复检阈值（SSOT）。
pub const DET_PROBE_MIN_PEAK_PROB: f32 = 0.35;
pub const DET_PROBE_MIN_DYNAMIC_RANGE: f32 = 0.05;
pub const RUNTIME_CANARY_SUSPICIOUS_MAX_PROB: f32 = 0.05;
pub const TEXT_CONTRAST_MIN_IMAGE_DIM: u32 = 24;
pub const TEXT_CONTRAST_MAX_ANALYSIS_SIDE: u32 = 640;
pub const TEXT_CONTRAST_MIN_DYNAMIC_RANGE: i32 = 48;
pub const TEXT_CONTRAST_STRONG_EDGE_DELTA: i32 = 40;
pub const TEXT_CONTRAST_MIN_ROW_TRANSITIONS: u32 = 6;
pub const TEXT_CONTRAST_MIN_ACTIVE_ROWS: u32 = 3;
pub const TEXT_CONTRAST_MIN_STRONG_EDGE_RATIO: f32 = 0.0015;

/// DirectML GPU 检测画布 3 档零重编译桶尺寸 `[width, height]` 与最大 LRU 驻留数（2）。
pub const DBNET_DET_BUCKETS: [DetCanvasBucket; 3] = [
    DetCanvasBucket {
        index: 0,
        width: 960,
        height: 640,
        label: "960x640",
    },
    DetCanvasBucket {
        index: 1,
        width: 1280,
        height: 1024,
        label: "1280x1024",
    },
    DetCanvasBucket {
        index: 2,
        width: 960,
        height: 1280,
        label: "960x1280",
    },
];
pub const MAX_DIRECTML_DET_BUCKETS: usize = 2;

/// DirectML GPU SVTR 识别 4 档甜点桶：`16x160`、`16x320`、`4x640`、`2x960`（全保留 LRU 上限 4）。
pub const SVTR_DML_REC_BUCKETS: [SvtrRecBucket; 4] = [
    SvtrRecBucket {
        index: 0,
        batch_size: 16,
        width: 160,
        height: 48,
        label: "16x160",
    },
    SvtrRecBucket {
        index: 1,
        batch_size: 16,
        width: 320,
        height: 48,
        label: "16x320",
    },
    SvtrRecBucket {
        index: 2,
        batch_size: 4,
        width: 640,
        height: 48,
        label: "4x640",
    },
    SvtrRecBucket {
        index: 3,
        batch_size: 2,
        width: 960,
        height: 48,
        label: "2x960",
    },
];
pub const MAX_DIRECTML_REC_BUCKETS: usize = 4;
/// 超短词条数 `<= 8` 时并入主力 `16x320` 桶，免去额外编译 `16x160` 会话节省 ~200MB 显存。
pub const TINY_BUCKET_COALESCE_MAX_STRIPS: usize = 8;

/// DBNet 检测固定画布桶规格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetCanvasBucket {
    pub index: usize,
    pub width: u32,
    pub height: u32,
    pub label: &'static str,
}

/// SVTR 识别固定微批桶规格。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SvtrRecBucket {
    pub index: usize,
    pub batch_size: usize,
    pub width: u32,
    pub height: u32,
    pub label: &'static str,
}

/// WinML / ORT 推理会话职责分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WinMlSessionRole {
    Det,
    Rec,
    Cls,
    ServerRec,
    ExtRec,
}

/// 统一决策 `CloseModelOnSessionCreation` 策略（Issue `#477` 防回退 SSOT）：
/// CPU 与 DirectML GPU 路径均恒返回 `false`，杜绝提前关闭模型导致静默全零概率图。
#[inline]
pub const fn should_close_winml_model_on_session_creation(
    _using_directml_gpu: bool,
    _role: WinMlSessionRole,
) -> bool {
    false
}

/// 判断有限非空 DBNet 概率图是否退化为无空间对比度的恒定常量图（例如全 0.0 或全 1.0）。
#[inline]
pub const fn is_degenerate_constant_det_prob_map(diag: &DetProbMapDiagnostics) -> bool {
    !diag.is_empty && !diag.has_non_finite && diag.dynamic_range() < DET_PROBE_MIN_DYNAMIC_RANGE
}

/// 运行时 0 quads 零误杀哨兵动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuntimeZeroQuadAction {
    None,
    RunOneShotCanaryRecheck,
    ImmediateBackendFault,
}

/// 评估深度检测产出 0 quads 时的运行时兜底动作（`#477` 纯函数，零误杀）。
#[inline]
pub const fn evaluate_runtime_zero_quad_guard(
    using_accelerated_runtime: bool,
    input_has_strong_text_contrast: bool,
    diag: &DetProbMapDiagnostics,
    canary_already_checked_in_call: bool,
) -> RuntimeZeroQuadAction {
    if !using_accelerated_runtime {
        return RuntimeZeroQuadAction::None;
    }
    if diag.is_empty || diag.has_non_finite {
        return RuntimeZeroQuadAction::ImmediateBackendFault;
    }
    if canary_already_checked_in_call || !input_has_strong_text_contrast {
        return RuntimeZeroQuadAction::None;
    }
    let suspicious = (diag.max_val <= RUNTIME_CANARY_SUSPICIOUS_MAX_PROB)
        || is_degenerate_constant_det_prob_map(diag);
    if suspicious {
        RuntimeZeroQuadAction::RunOneShotCanaryRecheck
    } else {
        RuntimeZeroQuadAction::None
    }
}

/// 探针期是否触发 CPU 基准对比测速。
#[inline]
pub const fn is_gpu_probe_slow_candidate(
    gpu_compile_and_probe_ms: i64,
    gpu_self_test_infer_ms: i64,
) -> bool {
    gpu_compile_and_probe_ms > SLOW_GPU_PROBE_TOTAL_THRESHOLD_MS
        || gpu_self_test_infer_ms > SLOW_GPU_PROBE_INFER_THRESHOLD_MS
}

/// 探针期慢 GPU 对比淘汰判定。
#[inline]
pub const fn should_demote_slow_gpu_by_benchmark(
    gpu_compile_and_probe_ms: i64,
    gpu_self_test_infer_ms: i64,
    cpu_self_test_ms: i64,
) -> bool {
    if !is_gpu_probe_slow_candidate(gpu_compile_and_probe_ms, gpu_self_test_infer_ms)
        || cpu_self_test_ms <= 0
    {
        return false;
    }
    let infer_much_slower = (gpu_self_test_infer_ms >= SLOW_GPU_PROBE_MIN_INFER_FOR_RATIO_MS)
        && (cpu_self_test_ms.saturating_mul(2) < gpu_self_test_infer_ms);
    let compile_and_infer_both_slow = (gpu_compile_and_probe_ms
        > SLOW_GPU_PROBE_TOTAL_THRESHOLD_MS)
        && (gpu_self_test_infer_ms >= cpu_self_test_ms);
    infer_much_slower || compile_and_infer_both_slow
}

/// 运行期病态慢 GPU 推理判定（多行长图 `strip_count > 4` 绝不误判）。
pub fn is_pathologically_slow_gpu_inference(stats: &DeepOcrRunStats) -> bool {
    if !stats.active_backend.is_empty()
        && stats.active_backend != "winml_dml_gpu"
        && stats.active_backend != "ort_dml_gpu"
    {
        return false;
    }
    if stats.strip_count > SLOW_GPU_RUNTIME_MAX_STRIPS {
        return false;
    }
    stats.rec_ms >= SLOW_GPU_RUNTIME_REC_THRESHOLD_MS
        || stats.total_ms >= SLOW_GPU_RUNTIME_TOTAL_THRESHOLD_MS
}

/// 规范化 OCR 计算后端偏好：`"auto"` | `"gpu"` | `"cpu"`。
pub fn normalize_compute_backend(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "gpu" => "gpu",
        "cpu" => "cpu",
        _ => "auto",
    }
}

/// 严格校验 OCR 计算后端枚举输入是否合法。
pub fn is_valid_compute_backend_input(raw: &str) -> bool {
    matches!(
        raw.trim().to_ascii_lowercase().as_str(),
        "auto" | "gpu" | "cpu"
    )
}

/// 600s 安全 CPU 冷却锁存状态机（首次 DirectML 超时或运行期病态慢 GPU 立即锁存，到期自动解封重探）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SafeCpuCooldownLatch {
    cooldown_until_unix_sec: i64,
    consecutive_timeouts: u32,
    last_reason: String,
}

impl SafeCpuCooldownLatch {
    pub const fn new() -> Self {
        Self {
            cooldown_until_unix_sec: 0,
            consecutive_timeouts: 0,
            last_reason: String::new(),
        }
    }

    /// 记录一次超时；达到阈值（默认 1）立即锁存 600s 安全 CPU 冷却并返回 `true`。
    pub fn record_timeout(&mut self, now_unix_sec: i64, reason: impl Into<String>) -> bool {
        self.consecutive_timeouts = self.consecutive_timeouts.saturating_add(1);
        if self.consecutive_timeouts >= CONSECUTIVE_TIMEOUTS_FOR_SAFE_MODE {
            self.engage(now_unix_sec, reason);
            true
        } else {
            false
        }
    }

    /// 立即锁存安全 CPU 冷却（用于病态慢 GPU / 驱动异常崩溃自愈）。
    pub fn engage(&mut self, now_unix_sec: i64, reason: impl Into<String>) {
        self.cooldown_until_unix_sec = now_unix_sec.saturating_add(SAFE_CPU_COOLDOWN_SECONDS);
        self.last_reason = reason.into();
    }

    /// 成功完成一次正常 GPU 推理后清零连续超时计数。
    pub fn record_success(&mut self) {
        self.consecutive_timeouts = 0;
    }

    /// 手动重置安全冷却与超时计数（设置页手动恢复 GPU 时调用）。
    pub fn reset(&mut self) {
        self.cooldown_until_unix_sec = 0;
        self.consecutive_timeouts = 0;
        self.last_reason.clear();
    }

    /// 当前是否处于安全 CPU 冷却锁存态。
    #[inline]
    pub const fn is_latched(&self, now_unix_sec: i64) -> bool {
        self.cooldown_until_unix_sec > now_unix_sec
    }

    /// 剩余冷却秒数（`0` 表示已过期或未锁存）。
    #[inline]
    pub const fn remaining_seconds(&self, now_unix_sec: i64) -> i64 {
        let diff = self.cooldown_until_unix_sec - now_unix_sec;
        if diff > 0 { diff } else { 0 }
    }

    pub fn last_reason(&self) -> &str {
        &self.last_reason
    }
}

/// 根据原图尺寸选择最佳 DBNet 检测固定画布桶（`960x640` / `1280x1024` / `960x1280`）。
pub fn select_det_canvas_bucket(orig_width: u32, orig_height: u32) -> DetCanvasBucket {
    let w = orig_width.max(1);
    let h = orig_height.max(1);
    if w <= DBNET_DET_BUCKETS[0].width && h <= DBNET_DET_BUCKETS[0].height {
        return DBNET_DET_BUCKETS[0];
    }
    if h > w && (h as f32) >= (w as f32) * 1.15 {
        DBNET_DET_BUCKETS[2]
    } else {
        DBNET_DET_BUCKETS[1]
    }
}

/// 为文本条带缩放至高 48px 后的内容宽度选择 SVTR 甜点桶索引（`0..=3`）。
pub fn select_svtr_rec_bucket_index(content_width_48: u32) -> usize {
    if content_width_48 <= SVTR_DML_REC_BUCKETS[0].width {
        0
    } else if content_width_48 <= SVTR_DML_REC_BUCKETS[1].width {
        1
    } else if content_width_48 <= SVTR_DML_REC_BUCKETS[2].width {
        2
    } else {
        3
    }
}

/// 将一批文本条带宽度按 DirectML 4 档甜点桶分组；若超短词条数 `<= 8` 则并入 `16x320` 主力桶省显存。
pub fn assign_strips_to_svtr_buckets(strip_widths_48: &[u32]) -> [Vec<usize>; 4] {
    let mut buckets: [Vec<usize>; 4] = Default::default();
    for (idx, &w) in strip_widths_48.iter().enumerate() {
        let tier = select_svtr_rec_bucket_index(w);
        buckets[tier].push(idx);
    }
    if !buckets[0].is_empty() && buckets[0].len() <= TINY_BUCKET_COALESCE_MAX_STRIPS {
        let mut tiny = std::mem::take(&mut buckets[0]);
        buckets[1].append(&mut tiny);
    }
    buckets
}

/// 从 DirectML 桶 LRU 访问时间戳表中挑选最久未使用的待驱逐槽位；无需驱逐返回 `None`。
pub fn select_directml_lru_eviction_slot<const N: usize>(
    active_mask: &[bool; N],
    last_used_ticks: &[u64; N],
    target_slot: usize,
    max_active_buckets: usize,
) -> Option<usize> {
    if target_slot >= N || active_mask[target_slot] || max_active_buckets == 0 {
        return None;
    }
    let mut active_count = 0usize;
    let mut victim: Option<usize> = None;
    let mut oldest_tick = u64::MAX;
    for i in 0..N {
        if !active_mask[i] {
            continue;
        }
        active_count += 1;
        if i == target_slot {
            continue;
        }
        if victim.is_none() || last_used_ticks[i] < oldest_tick {
            oldest_tick = last_used_ticks[i];
            victim = Some(i);
        }
    }
    if active_count < max_active_buckets {
        None
    } else {
        victim
    }
}

/// 3 档检测桶 LRU-2 状态追踪器（自动维护驻留集与驱逐决策）。
#[derive(Debug, Clone, Default)]
pub struct DetBucketLruTracker {
    active: [bool; 3],
    last_used: [u64; 3],
    tick: u64,
}

impl DetBucketLruTracker {
    pub const fn new() -> Self {
        Self {
            active: [false; 3],
            last_used: [0; 3],
            tick: 0,
        }
    }

    /// 激活指定检测桶，如触发 LRU-2 驱逐则返回被淘汰的旧桶索引。
    pub fn touch(&mut self, bucket_index: usize) -> Option<usize> {
        if bucket_index >= 3 {
            return None;
        }
        let evicted = select_directml_lru_eviction_slot(
            &self.active,
            &self.last_used,
            bucket_index,
            MAX_DIRECTML_DET_BUCKETS,
        );
        if let Some(victim) = evicted {
            self.active[victim] = false;
            self.last_used[victim] = 0;
        }
        self.tick = self.tick.saturating_add(1);
        self.active[bucket_index] = true;
        self.last_used[bucket_index] = self.tick;
        evicted
    }

    pub fn active_count(&self) -> usize {
        self.active.iter().filter(|&&b| b).count()
    }

    pub fn is_active(&self, bucket_index: usize) -> bool {
        self.active.get(bucket_index).copied().unwrap_or(false)
    }
}

/// 检测输入图像是否显著包含高对比度文字笔画边缘特征（用于 `#477` 运行时 Canary 零误杀复检）。
pub fn has_strong_text_like_edge_contrast(img: &OcrImage) -> bool {
    if img.is_empty()
        || img.width < TEXT_CONTRAST_MIN_IMAGE_DIM
        || img.height < TEXT_CONTRAST_MIN_IMAGE_DIM
    {
        return false;
    }

    let mut gray = img.to_gray8();
    let max_side = gray.width.max(gray.height);
    if max_side > TEXT_CONTRAST_MAX_ANALYSIS_SIDE {
        let scale = (TEXT_CONTRAST_MAX_ANALYSIS_SIDE as f64) / (max_side as f64);
        let scaled_w = ((gray.width as f64 * scale).round() as u32).max(TEXT_CONTRAST_MIN_IMAGE_DIM);
        let scaled_h =
            ((gray.height as f64 * scale).round() as u32).max(TEXT_CONTRAST_MIN_IMAGE_DIM);
        if let Some(resized) = gray.resize_area(scaled_w, scaled_h) {
            gray = resized;
        }
    }

    let mut min_lum = 255u8;
    let mut max_lum = 0u8;
    for &p in &gray.data {
        min_lum = min_lum.min(p);
        max_lum = max_lum.max(p);
    }
    if (max_lum as i32) - (min_lum as i32) < TEXT_CONTRAST_MIN_DYNAMIC_RANGE {
        return false;
    }

    let rows = gray.height;
    let cols = gray.width as usize;
    let mut total_strong_edges = 0usize;
    let mut active_rows = 0u32;

    for y in 0..rows {
        let row = gray.row(y);
        let mut row_transitions = 0u32;
        let mut prev_strong = false;
        for x in 1..cols.saturating_sub(1) {
            let grad = ((row[x + 1] as i32) - (row[x - 1] as i32)).abs();
            if grad >= TEXT_CONTRAST_STRONG_EDGE_DELTA {
                total_strong_edges += 1;
                if !prev_strong {
                    row_transitions += 1;
                    prev_strong = true;
                }
            } else {
                prev_strong = false;
            }
        }
        if row_transitions >= TEXT_CONTRAST_MIN_ROW_TRANSITIONS {
            active_rows += 1;
        }
    }

    let interior_pixels = (rows as usize) * cols.saturating_sub(2).max(1);
    let strong_ratio = (total_strong_edges as f32) / (interior_pixels.max(1) as f32);
    active_rows >= TEXT_CONTRAST_MIN_ACTIVE_ROWS
        && strong_ratio >= TEXT_CONTRAST_MIN_STRONG_EDGE_RATIO
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::OcrPixelFormat;

    #[test]
    fn issue_477_zero_quad_guard_zero_false_positive() {
        let flat_zero = DetProbMapDiagnostics {
            is_empty: false,
            has_non_finite: false,
            min_val: 0.0,
            max_val: 0.0,
            mean_val: 0.0,
            total_pixels: 1024,
            above_binary_thresh_pixels: 0,
        };
        // 空白/渐变图绝不触发复检或拉黑
        assert_eq!(
            evaluate_runtime_zero_quad_guard(true, false, &flat_zero, false),
            RuntimeZeroQuadAction::None
        );
        // 高对比度真文字图遇到全零退化概率图 -> 触发一次 Canary 复检
        assert_eq!(
            evaluate_runtime_zero_quad_guard(true, true, &flat_zero, false),
            RuntimeZeroQuadAction::RunOneShotCanaryRecheck
        );
        // 本调用已复检过 -> 不再重复触发
        assert_eq!(
            evaluate_runtime_zero_quad_guard(true, true, &flat_zero, true),
            RuntimeZeroQuadAction::None
        );
        // NaN/Inf 物理非法输出 -> 无论输入内容为何直接故障熔断
        let nan_diag = DetProbMapDiagnostics {
            is_empty: false,
            has_non_finite: true,
            ..Default::default()
        };
        assert_eq!(
            evaluate_runtime_zero_quad_guard(true, false, &nan_diag, false),
            RuntimeZeroQuadAction::ImmediateBackendFault
        );
        // 恒定 0.85 退化常量图也应识别为退化
        let const_high = DetProbMapDiagnostics {
            is_empty: false,
            has_non_finite: false,
            min_val: 0.85,
            max_val: 0.86,
            mean_val: 0.855,
            total_pixels: 1024,
            above_binary_thresh_pixels: 1024,
        };
        assert!(is_degenerate_constant_det_prob_map(&const_high));
        assert_eq!(
            evaluate_runtime_zero_quad_guard(true, true, &const_high, false),
            RuntimeZeroQuadAction::RunOneShotCanaryRecheck
        );
        assert!(!should_close_winml_model_on_session_creation(
            false,
            WinMlSessionRole::Det
        ));
    }

    #[test]
    fn slow_gpu_demotion_and_600s_cooldown_latch() {
        // 仅冷编稍慢（7s），推理 80ms 远快于 CPU 350ms -> 保留 GPU
        assert!(!should_demote_slow_gpu_by_benchmark(7000, 80, 350));
        // 推理 3000ms > 2x CPU 500ms -> 淘汰 GPU
        assert!(should_demote_slow_gpu_by_benchmark(4000, 3000, 500));
        // 编译 7000ms 且推理 400ms >= CPU 350ms -> 淘汰 GPU
        assert!(should_demote_slow_gpu_by_benchmark(7000, 400, 350));

        // Issue #454 单行 19.2s 病态慢 GPU 判定；多行长图 (>4) 绝不误杀
        let slow_short = DeepOcrRunStats {
            active_backend: "ort_dml_gpu".into(),
            strip_count: 1,
            rec_ms: 19_200,
            total_ms: 19_500,
            ..Default::default()
        };
        assert!(is_pathologically_slow_gpu_inference(&slow_short));
        let long_doc = DeepOcrRunStats {
            active_backend: "ort_dml_gpu".into(),
            strip_count: 24,
            rec_ms: 9_000,
            total_ms: 12_000,
            ..Default::default()
        };
        assert!(!is_pathologically_slow_gpu_inference(&long_doc));

        // 600s 冷却锁存
        let mut latch = SafeCpuCooldownLatch::new();
        assert!(!latch.is_latched(1000));
        assert!(latch.record_timeout(1000, "dml_cold_start_timeout"));
        assert!(latch.is_latched(1000));
        assert_eq!(latch.remaining_seconds(1200), 400);
        assert!(!latch.is_latched(1600));
        latch.reset();
        assert!(!latch.is_latched(1000));
    }

    #[test]
    fn buckets_and_det_lru_2_policy() {
        assert_eq!(select_det_canvas_bucket(800, 500).label, "960x640");
        assert_eq!(select_det_canvas_bucket(1920, 1080).label, "1280x1024");
        assert_eq!(select_det_canvas_bucket(800, 1400).label, "960x1280");

        let mut lru = DetBucketLruTracker::new();
        assert_eq!(lru.touch(0), None);
        assert_eq!(lru.touch(1), None);
        assert_eq!(lru.active_count(), 2);
        // 再次触碰 0 使其更新，再进 2 应驱逐最久未用的 1
        assert_eq!(lru.touch(0), None);
        assert_eq!(lru.touch(2), Some(1));
        assert!(lru.is_active(0));
        assert!(!lru.is_active(1));
        assert!(lru.is_active(2));

        // 超短词 <= 8 条自动并入 16x320 主力桶
        let merged = assign_strips_to_svtr_buckets(&[80, 100, 120, 280, 520, 880]);
        assert!(merged[0].is_empty());
        assert_eq!(merged[1].len(), 4);
        assert_eq!(merged[2].len(), 1);
        assert_eq!(merged[3].len(), 1);

        // 超短词 > 8 条独立走 16x160 桶
        let many_tiny = assign_strips_to_svtr_buckets(&[80; 10]);
        assert_eq!(many_tiny[0].len(), 10);
    }

    #[test]
    fn contrast_detector_separates_blank_from_text_strokes() {
        let blank = OcrImage::filled(200, 80, OcrPixelFormat::Gray8, [255, 0, 0, 0]).unwrap();
        assert!(!has_strong_text_like_edge_contrast(&blank));

        let mut text_like =
            OcrImage::filled(200, 80, OcrPixelFormat::Gray8, [250, 0, 0, 0]).unwrap();
        for y in 20..50 {
            for x in (20..180).step_by(8) {
                text_like.set_pixel(x, y, &[15]);
                text_like.set_pixel(x + 1, y, &[15]);
            }
        }
        assert!(has_strong_text_like_edge_contrast(&text_like));
    }
}
