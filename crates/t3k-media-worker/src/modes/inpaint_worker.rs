//! `--worker=inpaint` 真实隔离图像智能消除处理器（方案 A+ 域 4）。
//!
//! 职责边界：
//! - 消费 `InpaintJobContract` JSON 作业文件（`--job=<path>`）；
//! - 消费 `t3k-system::resource_profile` 硬件分档 `inpaint_plan` 与 `inpaint_cache_max_bytes`
//!   （按主机内存/显存动态收敛最大推理边长、预览/精修策略与进程内有界 LRU 缓存上限，替代硬编码 `false`）；
//! - 纯 Rust 解码源 PNG 与遮罩 PNG，执行 `t3k-capture-markup::inpaint_region_auto`
//!   （2D 最小二乘渐变平面拟合 / FMM Telea 金字塔算法，100% 零 OpenCV）；
//! - 经 `t3k-system::fs_atomic::atomic_write_bytes` 原子写盘，绝不产出半残文件。

use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use t3k_capture_markup::{
    InpaintQualityTier, decode_png_bytes_to_bgra, encode_image_png_bytes, inpaint_region_auto,
};
use t3k_graphics::{ImageBuf, PixelFormat, resize_area, resize_bilinear};
use t3k_logging::t3k_info;
use t3k_system::fs_atomic::atomic_write_bytes;
use t3k_system::resource_profile::{
    AdaptiveResourceBudgets, HostHardwareSnapshot, InpaintExecutionPlan, MemoryTier,
    compute_adaptive_resource_budgets,
};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::extension_slots::InpaintJobContract;

const DEFAULT_INPAINT_STRENGTH: i32 = 8;
/// 单帧 BGRA + 遮罩 + 临时工作缓冲估算倍率（约 3 份 BGRA 帧内存）。
const ESTIMATED_WORKING_SET_FRAME_MULTIPLIER: u64 = 12;
const MIN_CLAMPED_WORKING_SIDE: u32 = 64;

/// 基于硬件分档 `AdaptiveResourceBudgets` 推导出的本次 Inpaint 运行期执行决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InpaintRuntimeDecision {
    pub memory_tier: MemoryTier,
    pub plan: InpaintExecutionPlan,
    pub cache_max_bytes: usize,
    pub cache_max_entries: usize,
    pub effective_max_side: u32,
    pub use_fast_preview: bool,
}

/// 纯函数：消费 `AdaptiveResourceBudgets`（`inpaint_plan` + `inpaint_cache_max_bytes`）
/// 推导单次消除任务的最大工作边长与是否启用低内存快速金字塔路径。
pub fn resolve_inpaint_runtime_decision(
    budgets: &AdaptiveResourceBudgets,
    width: u32,
    height: u32,
) -> InpaintRuntimeDecision {
    let plan = budgets.inpaint_plan;
    let cache_max_bytes = (budgets.inpaint_cache_max_bytes as usize).max(4 * 1024 * 1024);
    let cache_max_entries = budgets.inpaint_cache_max_entries.max(2);

    // 1. 按硬件推理分档上限 (256 / 384 / 512) 限制复杂纹理处理边长，避免低配机 OOM
    let plan_side_cap = plan.max_infer_side.max(MIN_CLAMPED_WORKING_SIDE);

    // 2. 结合 `inpaint_cache_max_bytes` 计算最大安全工作像素上限
    let max_working_pixels = (budgets.inpaint_cache_max_bytes / ESTIMATED_WORKING_SET_FRAME_MULTIPLIER)
        .max(u64::from(MIN_CLAMPED_WORKING_SIDE) * u64::from(MIN_CLAMPED_WORKING_SIDE));
    let cur_pixels = u64::from(width.max(1)).saturating_mul(u64::from(height.max(1)));
    let mem_side_cap = if cur_pixels > max_working_pixels {
        let ratio = (max_working_pixels as f64 / cur_pixels as f64).sqrt();
        ((width.max(height) as f64 * ratio).floor() as u32).max(MIN_CLAMPED_WORKING_SIDE)
    } else {
        width.max(height).max(MIN_CLAMPED_WORKING_SIDE)
    };

    // 3. 当图像边长超出硬件分档或工作集预算时，启用受控上限与快速金字塔模式
    let effective_max_side = if budgets.memory_tier == MemoryTier::HighCapacity && plan.use_directml_gpu {
        // 高配独显主机放宽至 2x 推理边长（上限 1024），同时仍严守缓存内存预算
        plan_side_cap.saturating_mul(2).min(1024).min(mem_side_cap)
    } else if budgets.memory_tier == MemoryTier::Balanced {
        plan_side_cap.saturating_mul(2).min(768).min(mem_side_cap)
    } else {
        plan_side_cap.min(mem_side_cap)
    };

    // 仅在受限内存档（<= 8GB RAM）、非 GPU 低档 plan (max_infer_side <= 256) 或触发内存预算压缩时走快速预览档
    let use_fast_preview = budgets.memory_tier == MemoryTier::Constrained
        || (!plan.use_directml_gpu && plan.max_infer_side <= 256)
        || cur_pixels > max_working_pixels;

    InpaintRuntimeDecision {
        memory_tier: budgets.memory_tier,
        plan,
        cache_max_bytes,
        cache_max_entries,
        effective_max_side,
        use_fast_preview,
    }
}

struct CachedInpaintResult {
    key: u64,
    png_bytes: Vec<u8>,
    tier: InpaintQualityTier,
    inserted_at: Instant,
}

struct BoundedInpaintResultCache {
    entries: VecDeque<CachedInpaintResult>,
    total_bytes: usize,
}

impl BoundedInpaintResultCache {
    fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            total_bytes: 0,
        }
    }

    fn evict_expired(&mut self, idle_unload_timeout_ms: u64) {
        if idle_unload_timeout_ms == 0 {
            return;
        }
        let ttl = Duration::from_millis(idle_unload_timeout_ms);
        let now = Instant::now();
        while let Some(front) = self.entries.front() {
            if now.saturating_duration_since(front.inserted_at) >= ttl {
                if let Some(ev) = self.entries.pop_front() {
                    self.total_bytes = self.total_bytes.saturating_sub(ev.png_bytes.len());
                }
            } else {
                break;
            }
        }
    }

    fn get(&mut self, key: u64, idle_unload_timeout_ms: u64) -> Option<(Vec<u8>, InpaintQualityTier)> {
        self.evict_expired(idle_unload_timeout_ms);
        let pos = self.entries.iter().position(|e| e.key == key)?;
        let mut item = self.entries.remove(pos)?;
        item.inserted_at = Instant::now();
        let out = (item.png_bytes.clone(), item.tier);
        self.entries.push_back(item);
        Some(out)
    }

    fn put(
        &mut self,
        key: u64,
        png_bytes: Vec<u8>,
        tier: InpaintQualityTier,
        max_entries: usize,
        max_bytes: usize,
        idle_unload_timeout_ms: u64,
    ) {
        self.evict_expired(idle_unload_timeout_ms);
        let size = png_bytes.len();
        if size > max_bytes {
            return;
        }
        if let Some(pos) = self.entries.iter().position(|e| e.key == key)
            && let Some(old) = self.entries.remove(pos)
        {
            self.total_bytes = self.total_bytes.saturating_sub(old.png_bytes.len());
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= max_entries || self.total_bytes.saturating_add(size) > max_bytes)
        {
            if let Some(ev) = self.entries.pop_front() {
                self.total_bytes = self.total_bytes.saturating_sub(ev.png_bytes.len());
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(size);
        self.entries.push_back(CachedInpaintResult {
            key,
            png_bytes,
            tier,
            inserted_at: Instant::now(),
        });
    }
}

fn process_resource_budgets() -> &'static AdaptiveResourceBudgets {
    static BUDGETS: OnceLock<AdaptiveResourceBudgets> = OnceLock::new();
    BUDGETS.get_or_init(|| {
        let hw = HostHardwareSnapshot::probe();
        compute_adaptive_resource_budgets(&hw)
    })
}

fn process_result_cache() -> &'static Mutex<BoundedInpaintResultCache> {
    static CACHE: OnceLock<Mutex<BoundedInpaintResultCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedInpaintResultCache::new()))
}

fn compute_job_cache_key(
    input_bytes: &[u8],
    mask_bytes: &[u8],
    strength: i32,
    decision: &InpaintRuntimeDecision,
) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(input_bytes);
    mix(&[0xFF]);
    mix(mask_bytes);
    mix(&strength.to_le_bytes());
    mix(&decision.effective_max_side.to_le_bytes());
    mix(&[u8::from(decision.use_fast_preview)]);
    hash
}

fn run_budgeted_inpaint(
    input_bgra: &ImageBuf,
    mask_gray8: &ImageBuf,
    strength: i32,
    decision: &InpaintRuntimeDecision,
) -> Result<(ImageBuf, InpaintQualityTier), WorkerError> {
    let (orig_w, orig_h) = (input_bgra.width(), input_bgra.height());
    let longest = orig_w.max(orig_h);

    if longest > decision.effective_max_side {
        let scale = decision.effective_max_side as f32 / longest as f32;
        let scaled_w = ((orig_w as f32 * scale).round() as u32).max(8);
        let scaled_h = ((orig_h as f32 * scale).round() as u32).max(8);
        let small_in = resize_area(input_bgra, scaled_w, scaled_h).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to downscale inpaint input within hardware budget".to_string())
        })?;
        let small_mask_soft = resize_area(mask_gray8, scaled_w, scaled_h).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to downscale inpaint mask within hardware budget".to_string())
        })?;
        let mut small_mask = ImageBuf::new_zeroed(scaled_w, scaled_h, PixelFormat::Gray8).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to allocate downscaled Gray8 mask".to_string())
        })?;
        for y in 0..scaled_h {
            let srow = small_mask_soft.row(y);
            let drow = small_mask.row_mut(y);
            for x in 0..(scaled_w as usize) {
                drow[x] = if srow[x] > 16 { 255 } else { 0 };
            }
        }
        let (small_repaired, tier, _) =
            inpaint_region_auto(&small_in, &small_mask, strength, decision.use_fast_preview)
                .ok_or_else(|| {
                    WorkerError::ExecutionFailed(
                        "inpaint_region_auto returned empty result on budgeted scale".to_string(),
                    )
                })?;
        let upscaled = resize_bilinear(&small_repaired, orig_w, orig_h).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to upscale budgeted inpaint output".to_string())
        })?;

        // 仅回填遮罩像素，确保非遮罩区保持 100% 原始无损画质
        let mut merged = input_bgra.convert_to(PixelFormat::Bgra8Straight);
        for y in 0..orig_h {
            let mrow = mask_gray8.row(y);
            let urow = upscaled.row(y);
            let drow = merged.row_mut(y);
            for (x, &mv) in mrow.iter().enumerate().take(orig_w as usize) {
                if mv > 0 {
                    let o = x * 4;
                    drow[o..o + 4].copy_from_slice(&urow[o..o + 4]);
                }
            }
        }
        return Ok((merged, tier));
    }

    let (repaired, tier, _) =
        inpaint_region_auto(input_bgra, mask_gray8, strength, decision.use_fast_preview)
            .ok_or_else(|| {
                WorkerError::ExecutionFailed("inpaint_region_auto returned empty result".to_string())
            })?;
    Ok((repaired, tier))
}

/// 真实 `--worker=inpaint` 隔离图像消除处理器。
#[derive(Debug, Default)]
pub struct InpaintWorkerHandler;

impl InpaintWorkerHandler {
    fn bgra_mask_to_gray8(mask_bgra: &ImageBuf) -> Result<ImageBuf, WorkerError> {
        let w = mask_bgra.width();
        let h = mask_bgra.height();
        let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to allocate Gray8 inpaint mask".to_string())
        })?;

        for y in 0..h {
            let src = mask_bgra.row(y);
            let dst = out.row_mut(y);
            for (x, pixel) in dst.iter_mut().enumerate().take(w as usize) {
                let o = x * 4;
                let max_rgb = src[o].max(src[o + 1]).max(src[o + 2]);
                *pixel = if max_rgb >= 128 { 255 } else { 0 };
            }
        }
        Ok(out)
    }

    pub fn execute_contract(contract: &InpaintJobContract) -> Result<(), WorkerError> {
        let budgets = process_resource_budgets();
        Self::execute_contract_with_budgets(contract, budgets)
    }

    pub fn execute_contract_with_budgets(
        contract: &InpaintJobContract,
        budgets: &AdaptiveResourceBudgets,
    ) -> Result<(), WorkerError> {
        let input_bytes = std::fs::read(&contract.input_image_path)
            .map_err(|e| WorkerError::Io(format!("read inpaint input image: {e}")))?;
        let mask_bytes = std::fs::read(&contract.mask_image_path)
            .map_err(|e| WorkerError::Io(format!("read inpaint mask image: {e}")))?;

        let input_bgra = decode_png_bytes_to_bgra(&input_bytes)
            .map_err(|e| WorkerError::InvalidJob(format!("failed to decode inpaint input PNG: {e}")))?;
        let mask_bgra = decode_png_bytes_to_bgra(&mask_bytes)
            .map_err(|e| WorkerError::InvalidJob(format!("failed to decode inpaint mask PNG: {e}")))?;

        if input_bgra.width() != mask_bgra.width() || input_bgra.height() != mask_bgra.height() {
            return Err(WorkerError::InvalidJob(format!(
                "inpaint input ({}x{}) and mask ({}x{}) dimensions mismatch",
                input_bgra.width(),
                input_bgra.height(),
                mask_bgra.width(),
                mask_bgra.height()
            )));
        }

        let strength = contract
            .strength
            .unwrap_or(DEFAULT_INPAINT_STRENGTH)
            .clamp(1, 32);
        let decision =
            resolve_inpaint_runtime_decision(budgets, input_bgra.width(), input_bgra.height());
        let cache_key = compute_job_cache_key(&input_bytes, &mask_bytes, strength, &decision);

        if let Ok(mut cache) = process_result_cache().lock()
            && let Some((cached_png, cached_tier)) =
                cache.get(cache_key, decision.plan.idle_unload_timeout_ms)
        {
            atomic_write_bytes(Path::new(&contract.output_image_path), &cached_png, true)
                .map_err(|e| WorkerError::Io(format!("atomic write cached repaired PNG: {e}")))?;
            t3k_info!(
                "InpaintWorkerHandler 命中硬件预算 LRU 缓存: {}x{} tier={:?} memTier={:?} cacheMaxMB={} trace={}",
                input_bgra.width(),
                input_bgra.height(),
                cached_tier,
                decision.memory_tier,
                decision.cache_max_bytes / (1024 * 1024),
                contract.trace_id
            );
            return Ok(());
        }

        let mask_gray8 = Self::bgra_mask_to_gray8(&mask_bgra)?;
        let (repaired, tier) = run_budgeted_inpaint(&input_bgra, &mask_gray8, strength, &decision)?;

        let out_png = encode_image_png_bytes(&repaired, png::Compression::Fast)
            .map_err(|e| WorkerError::ExecutionFailed(format!("failed to encode repaired PNG: {e}")))?;
        atomic_write_bytes(Path::new(&contract.output_image_path), &out_png, true)
            .map_err(|e| WorkerError::Io(format!("atomic write repaired PNG: {e}")))?;

        if let Ok(mut cache) = process_result_cache().lock() {
            cache.put(
                cache_key,
                out_png,
                tier,
                decision.cache_max_entries,
                decision.cache_max_bytes,
                decision.plan.idle_unload_timeout_ms,
            );
        }

        t3k_info!(
            "InpaintWorkerHandler 修复完成: {}x{} tier={:?} memTier={:?} fastPreview={} maxSide={} dml={} cacheMaxMB={} trace={}",
            repaired.width(),
            repaired.height(),
            tier,
            decision.memory_tier,
            decision.use_fast_preview,
            decision.effective_max_side,
            decision.plan.use_directml_gpu,
            decision.cache_max_bytes / (1024 * 1024),
            contract.trace_id
        );
        Ok(())
    }
}

impl WorkerHandler for InpaintWorkerHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Inpaint
    }

    fn name(&self) -> &'static str {
        "t3k_inpaint_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = std::fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read inpaint job json: {e}")))?;
        let contract: InpaintJobContract = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse InpaintJobContract: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        Self::execute_contract(&contract)?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_system::resource_profile::{GpuAdapterClass, StorageMediaKind};

    #[test]
    fn inpaint_runtime_decision_respects_hardware_memory_tier_and_plan() {
        let low_hw = HostHardwareSnapshot {
            total_phys_memory_bytes: 8 * 1024 * 1024 * 1024,
            os_build_number: 22_621,
            system_drive_rotational: false,
            storage_media: StorageMediaKind::Ssd,
            is_remote_session: false,
            gpu_class: GpuAdapterClass::NoneOrSoftware,
            best_dedicated_vram_bytes: 0,
            simulated_ram_override_gb: None,
        };
        let low_budgets = compute_adaptive_resource_budgets(&low_hw);
        let low_dec = resolve_inpaint_runtime_decision(&low_budgets, 1920, 1080);
        assert_eq!(low_dec.memory_tier, MemoryTier::Constrained);
        assert!(low_dec.use_fast_preview);
        assert!(low_dec.effective_max_side <= low_budgets.inpaint_plan.max_infer_side);
        assert_eq!(
            low_dec.cache_max_bytes as u64,
            low_budgets.inpaint_cache_max_bytes
        );

        let high_hw = HostHardwareSnapshot {
            total_phys_memory_bytes: 32 * 1024 * 1024 * 1024,
            os_build_number: 26_100,
            system_drive_rotational: false,
            storage_media: StorageMediaKind::Ssd,
            is_remote_session: false,
            gpu_class: GpuAdapterClass::Discrete,
            best_dedicated_vram_bytes: 8 * 1024 * 1024 * 1024,
            simulated_ram_override_gb: None,
        };
        let high_budgets = compute_adaptive_resource_budgets(&high_hw);
        let high_dec = resolve_inpaint_runtime_decision(&high_budgets, 512, 512);
        assert_eq!(high_dec.memory_tier, MemoryTier::HighCapacity);
        assert!(!high_dec.use_fast_preview);
        assert!(high_dec.plan.use_directml_gpu);
        assert!(high_dec.effective_max_side >= high_budgets.inpaint_plan.max_infer_side);
    }
}
