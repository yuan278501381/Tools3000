//! 三档内存策略、HDD 零驱逐存储策略、重查询并发门禁与合作式让权检查点（SSOT）。

use std::sync::{Condvar, Mutex};

use windows::Win32::System::Memory::{
    GetProcessHeap, HEAP_FLAGS, HeapCompact, SETPROCESSWORKINGSETSIZEEX_FLAGS,
    SetProcessWorkingSetSizeEx,
};
use windows::Win32::System::Threading::GetCurrentProcess;

use crate::win_utils::query_self_memory_usage;

/// 管道工作线程与重型查询并发常量（与 C++ `ServiceLifecyclePolicy.h` 100% 对齐）。
pub const MIN_MAIN_PIPE_WORKERS: usize = 6;
pub const MAX_MAIN_PIPE_WORKERS: usize = 8;
pub const COMPAT_PIPE_WORKER_COUNT: usize = 2;
pub const RESERVED_CONTROL_PIPE_WORKERS: usize = 2;
pub const MAX_CONCURRENT_HEAVY_QUERIES_HDD: usize = 2;
pub const MAX_CONCURRENT_HEAVY_QUERIES_SSD: usize = 4;

/// 介质感知增量 USN 与压实策略常量（与 C++ `ServiceMemoryPolicy.h` 100% 对齐）。
pub const SSD_MAX_INCREMENTAL_USN_SPAN_BYTES: u64 = 256 * 1024 * 1024;
pub const HDD_MAX_INCREMENTAL_USN_SPAN_BYTES: u64 = 512 * 1024 * 1024;
pub const STARTUP_CATCH_UP_COMPACT_USN_SPAN_BYTES: u64 = 64 * 1024 * 1024;
pub const SSD_MAX_SYNC_CATCH_UP_STAT_REFRESH: usize = 256;
pub const HDD_MAX_SYNC_CATCH_UP_STAT_REFRESH: usize = 64;
pub const AUTO_DELTA_COMPACT_RECORD_THRESHOLD: usize = 32_768;
pub const MAX_MAPPED_DELTA_HYDRATION_RECORDS: usize = 16_384;

pub const DELTA_SIDECAR_MIN_COOLDOWN_MS: u64 = 5 * 60 * 1000;
pub const DELTA_SIDECAR_MAX_INTERVAL_MS: u64 = 60 * 60 * 1000;
pub const DELTA_SIDECAR_MUTATION_THRESHOLD: u64 = 2_048;
pub const DELTA_SIDECAR_INTERVAL_MIN_MUTATIONS: u64 = 32;
pub const DELTA_SIDECAR_INTERVAL_MIN_USN_SPAN_BYTES: u64 = 2 * 1024 * 1024;
pub const DELTA_SIDECAR_SHUTDOWN_MIN_USN_SPAN_BYTES: u64 = 1024 * 1024;

pub const FULL_COMPACT_DELTA_RECORD_THRESHOLD: usize = 65_536;
pub const FULL_COMPACT_MIN_SIDECAR_BYTES: u64 = 24 * 1024 * 1024;
pub const FULL_COMPACT_SOFT_PRIVATE_BYTES: u64 = 128 * 1024 * 1024;
pub const FULL_COMPACT_EMERGENCY_PRIVATE_BYTES: u64 = 256 * 1024 * 1024;
pub const FULL_COMPACT_COOLDOWN_SMALL_DB_MS: u64 = 2 * 60 * 60 * 1000;
pub const FULL_COMPACT_COOLDOWN_MEDIUM_DB_MS: u64 = 6 * 60 * 60 * 1000;
pub const FULL_COMPACT_COOLDOWN_LARGE_DB_MS: u64 = 12 * 60 * 60 * 1000;

/// 三档内存策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ServiceMemoryMode {
    FullResident = 0,
    IdleTrim = 1,
    IdleStop = 2,
}

impl ServiceMemoryMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "full_resident" => Self::FullResident,
            "idle_stop" => Self::IdleStop,
            _ => Self::IdleTrim,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FullResident => "full_resident",
            Self::IdleTrim => "idle_trim",
            Self::IdleStop => "idle_stop",
        }
    }

    pub const fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::FullResident,
            2 => Self::IdleStop,
            _ => Self::IdleTrim,
        }
    }
}

/// 计算主命名管道工作线程数（钳制于 `[6, 8]`）。
pub const fn compute_main_pipe_worker_count(hardware_threads: usize) -> usize {
    let scaled = hardware_threads / 2;
    if scaled < MIN_MAIN_PIPE_WORKERS {
        MIN_MAIN_PIPE_WORKERS
    } else if scaled > MAX_MAIN_PIPE_WORKERS {
        MAX_MAIN_PIPE_WORKERS
    } else {
        scaled
    }
}

/// 计算允许同时执行重型全盘扫描的最大并发查询数（预留 2 控制槽；HDD 限 2 路，SSD 限 4 路）。
pub const fn compute_max_concurrent_heavy_queries(
    main_pipe_workers: usize,
    db_on_rotational_hdd: bool,
) -> usize {
    let available = if main_pipe_workers > RESERVED_CONTROL_PIPE_WORKERS {
        main_pipe_workers - RESERVED_CONTROL_PIPE_WORKERS
    } else {
        1
    };
    let media_cap = if db_on_rotational_hdd {
        MAX_CONCURRENT_HEAVY_QUERIES_HDD
    } else {
        MAX_CONCURRENT_HEAVY_QUERIES_SSD
    };
    if available < media_cap {
        available
    } else {
        media_cap
    }
}

/// 机械盘/SSD 感知物理工作集驱逐判定（HDD 自动修剪严禁驱逐只读 mmap 页！）。
pub const fn should_evict_working_set_to_pagefile(
    pagefile_or_db_on_hdd: bool,
    is_manual_trim: bool,
) -> bool {
    is_manual_trim || !pagefile_or_db_on_hdd
}

/// 计算单调时钟下的真实用户闲置时长（毫秒）。
pub const fn compute_elapsed_idle_ms(now_tick_ms: u64, last_user_activity_tick_ms: u64) -> u64 {
    if last_user_activity_tick_ms > 0 && now_tick_ms > last_user_activity_tick_ms {
        now_tick_ms - last_user_activity_tick_ms
    } else {
        0
    }
}

/// 空闲修剪中止原因（合作式让权检查点 SSOT）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleTrimAbortReason {
    Allowed,
    ServiceStopping,
    IndexNotReady,
    FullResidentMode,
    ActiveUserQuery,
    BackgroundJobActive,
    NotIdleLongEnough,
    ActivityEpochAdvanced,
}

impl IdleTrimAbortReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allowed => "allowed",
            Self::ServiceStopping => "service_stopping",
            Self::IndexNotReady => "index_not_ready",
            Self::FullResidentMode => "full_resident_mode",
            Self::ActiveUserQuery => "active_user_query",
            Self::BackgroundJobActive => "background_job_active",
            Self::NotIdleLongEnough => "not_idle_long_enough",
            Self::ActivityEpochAdvanced => "activity_epoch_advanced",
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct IdleTrimEligibilityInput {
    pub is_manual_trim: bool,
    pub service_running: bool,
    pub search_index_ready: bool,
    pub is_full_resident_mode: bool,
    pub in_flight_user_queries: usize,
    pub rebuild_in_progress: bool,
    pub snapshot_in_progress: bool,
    pub initial_index_workers: usize,
    pub dynamic_index_workers: usize,
    pub now_tick_ms: u64,
    pub last_user_activity_tick_ms: u64,
    pub trim_threshold_ms: u64,
}

/// 锁内权威二次原子重检（杜绝 Watchdog TOCTOU 竞态撞死活跃查询）。
pub const fn evaluate_idle_trim_eligibility(input: &IdleTrimEligibilityInput) -> IdleTrimAbortReason {
    if !input.service_running {
        return IdleTrimAbortReason::ServiceStopping;
    }
    if input.is_manual_trim {
        return IdleTrimAbortReason::Allowed;
    }
    if !input.search_index_ready {
        return IdleTrimAbortReason::IndexNotReady;
    }
    if input.is_full_resident_mode {
        return IdleTrimAbortReason::FullResidentMode;
    }
    if input.in_flight_user_queries > 0 {
        return IdleTrimAbortReason::ActiveUserQuery;
    }
    if input.rebuild_in_progress
        || input.snapshot_in_progress
        || input.initial_index_workers > 0
        || input.dynamic_index_workers > 0
    {
        return IdleTrimAbortReason::BackgroundJobActive;
    }
    if compute_elapsed_idle_ms(input.now_tick_ms, input.last_user_activity_tick_ms)
        < input.trim_threshold_ms
    {
        return IdleTrimAbortReason::NotIdleLongEnough;
    }
    IdleTrimAbortReason::Allowed
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CooperativeTrimCheckpointInput {
    pub is_manual_trim: bool,
    pub service_running: bool,
    pub in_flight_user_queries: usize,
    pub rebuild_in_progress: bool,
    pub snapshot_in_progress: bool,
    pub initial_index_workers: usize,
    pub dynamic_index_workers: usize,
    pub start_activity_epoch: u64,
    pub current_activity_epoch: u64,
}

/// 后台自动修剪多阶段合作式让权检查点。
pub const fn evaluate_cooperative_trim_yield(
    input: &CooperativeTrimCheckpointInput,
) -> IdleTrimAbortReason {
    if !input.service_running {
        return IdleTrimAbortReason::ServiceStopping;
    }
    if input.is_manual_trim {
        return IdleTrimAbortReason::Allowed;
    }
    if input.in_flight_user_queries > 0 {
        return IdleTrimAbortReason::ActiveUserQuery;
    }
    if input.current_activity_epoch != input.start_activity_epoch {
        return IdleTrimAbortReason::ActivityEpochAdvanced;
    }
    if input.rebuild_in_progress
        || input.snapshot_in_progress
        || input.initial_index_workers > 0
        || input.dynamic_index_workers > 0
    {
        return IdleTrimAbortReason::BackgroundJobActive;
    }
    IdleTrimAbortReason::Allowed
}

/// 持久化动作决策（EASYDB03 主库 vs EASYDL01 轻量侧车 WAL）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SnapshotPersistenceAction {
    None,
    SaveDeltaSidecar,
    CompactFullSnapshot,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PeriodicPersistenceInput {
    pub all_populated_volumes_mapped: bool,
    pub any_unmapped_populated_volume: bool,
    pub has_baseline_snapshot: bool,
    pub existing_db_bytes: u64,
    pub delta_sidecar_bytes: u64,
    pub total_delta_records: usize,
    pub total_private_index_bytes: u64,
    pub meaningful_mutations_since_persist: u64,
    pub max_usn_span_since_persist_bytes: u64,
    pub any_volume_near_usn_wrap: bool,
    pub since_last_delta_or_full_save_ms: u64,
    pub since_last_full_compact_ms: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ShutdownPersistenceInput {
    pub force_save: bool,
    pub has_baseline_snapshot: bool,
    pub all_populated_volumes_mapped: bool,
    pub any_unmapped_populated_volume: bool,
    pub existing_db_bytes: u64,
    pub delta_sidecar_bytes: u64,
    pub total_delta_records: usize,
    pub total_private_index_bytes: u64,
    pub meaningful_mutations_since_persist: u64,
    pub max_usn_span_since_persist_bytes: u64,
    pub any_usn_advanced_since_persist: bool,
}

pub const fn compute_full_compact_cooldown_ms(existing_db_bytes: u64) -> u64 {
    if existing_db_bytes >= 300 * 1024 * 1024 {
        FULL_COMPACT_COOLDOWN_LARGE_DB_MS
    } else if existing_db_bytes >= 100 * 1024 * 1024 {
        FULL_COMPACT_COOLDOWN_MEDIUM_DB_MS
    } else {
        FULL_COMPACT_COOLDOWN_SMALL_DB_MS
    }
}

pub const fn compute_full_compact_sidecar_limit_bytes(existing_db_bytes: u64) -> u64 {
    let proportional = existing_db_bytes / 20;
    if proportional > FULL_COMPACT_MIN_SIDECAR_BYTES {
        proportional
    } else {
        FULL_COMPACT_MIN_SIDECAR_BYTES
    }
}

pub const fn decide_periodic_persistence_action(
    input: &PeriodicPersistenceInput,
) -> SnapshotPersistenceAction {
    if input.any_unmapped_populated_volume
        || input.total_private_index_bytes >= FULL_COMPACT_EMERGENCY_PRIVATE_BYTES
    {
        return SnapshotPersistenceAction::CompactFullSnapshot;
    }
    let cooldown = compute_full_compact_cooldown_ms(input.existing_db_bytes);
    let sidecar_limit = compute_full_compact_sidecar_limit_bytes(input.existing_db_bytes);
    let wants_full = input.total_delta_records >= FULL_COMPACT_DELTA_RECORD_THRESHOLD
        || input.delta_sidecar_bytes >= sidecar_limit
        || input.total_private_index_bytes >= FULL_COMPACT_SOFT_PRIVATE_BYTES;
    if wants_full && input.since_last_full_compact_ms >= cooldown {
        return SnapshotPersistenceAction::CompactFullSnapshot;
    }
    if !input.has_baseline_snapshot || !input.all_populated_volumes_mapped {
        return SnapshotPersistenceAction::None;
    }
    if input.since_last_delta_or_full_save_ms < DELTA_SIDECAR_MIN_COOLDOWN_MS {
        return SnapshotPersistenceAction::None;
    }
    if input.any_volume_near_usn_wrap
        || input.meaningful_mutations_since_persist >= DELTA_SIDECAR_MUTATION_THRESHOLD
    {
        return SnapshotPersistenceAction::SaveDeltaSidecar;
    }
    if input.since_last_delta_or_full_save_ms >= DELTA_SIDECAR_MAX_INTERVAL_MS
        && (input.meaningful_mutations_since_persist >= DELTA_SIDECAR_INTERVAL_MIN_MUTATIONS
            || input.max_usn_span_since_persist_bytes >= DELTA_SIDECAR_INTERVAL_MIN_USN_SPAN_BYTES)
    {
        return SnapshotPersistenceAction::SaveDeltaSidecar;
    }
    SnapshotPersistenceAction::None
}

pub const fn decide_shutdown_persistence_action(
    input: &ShutdownPersistenceInput,
) -> SnapshotPersistenceAction {
    if input.force_save
        || input.any_unmapped_populated_volume
        || !input.has_baseline_snapshot
        || !input.all_populated_volumes_mapped
    {
        if input.force_save
            || input.any_unmapped_populated_volume
            || input.any_usn_advanced_since_persist
            || input.total_delta_records > 0
        {
            return SnapshotPersistenceAction::CompactFullSnapshot;
        }
        return SnapshotPersistenceAction::None;
    }
    let sidecar_limit = compute_full_compact_sidecar_limit_bytes(input.existing_db_bytes);
    if input.total_delta_records >= FULL_COMPACT_DELTA_RECORD_THRESHOLD
        || input.delta_sidecar_bytes >= sidecar_limit
        || input.total_private_index_bytes >= FULL_COMPACT_SOFT_PRIVATE_BYTES
    {
        return SnapshotPersistenceAction::CompactFullSnapshot;
    }
    if input.meaningful_mutations_since_persist > 0
        || input.max_usn_span_since_persist_bytes >= DELTA_SIDECAR_SHUTDOWN_MIN_USN_SPAN_BYTES
    {
        return SnapshotPersistenceAction::SaveDeltaSidecar;
    }
    SnapshotPersistenceAction::None
}

/// 可被最新查询代次或 `cancel` 0ms 抢占中断的重型查询并发门禁。
pub struct QueryConcurrencyGate {
    state: Mutex<usize>,
    cv: Condvar,
}

impl Default for QueryConcurrencyGate {
    fn default() -> Self {
        Self::new()
    }
}

impl QueryConcurrencyGate {
    pub const fn new() -> Self {
        Self {
            state: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    /// 阻塞等待并发槽位，或当 `should_abort` 为 true 时立即放弃返回 `None`。
    pub fn acquire_or_cancel<F>(&self, max_concurrent: usize, should_abort: F) -> Option<QueryLease<'_>>
    where
        F: Fn() -> bool,
    {
        let cap = max_concurrent.max(1);
        let mut active = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while *active >= cap && !should_abort() {
            active = self.cv.wait(active).unwrap_or_else(|e| e.into_inner());
        }
        if should_abort() {
            return None;
        }
        *active += 1;
        Some(QueryLease { gate: self })
    }

    pub fn notify_all(&self) {
        let _guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.cv.notify_all();
    }

    pub fn active_count(&self) -> usize {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn release_one(&self) {
        let mut active = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if *active > 0 {
            *active -= 1;
        }
        self.cv.notify_all();
    }
}

/// 重型查询并发槽位 RAII 租约。
pub struct QueryLease<'a> {
    gate: &'a QueryConcurrencyGate,
}

impl Drop for QueryLease<'_> {
    fn drop(&mut self) {
        self.gate.release_one();
    }
}

/// 仅紧缩当前进程私有堆碎片，绝不调用 `SetProcessWorkingSetSizeEx(-1, -1)` 驱逐活跃只读索引工作集。
pub fn compact_process_heap_only() {
    // SAFETY: GetProcessHeap 与 HeapCompact 属于线程安全标准堆紧缩 API。
    unsafe {
        if let Ok(heap) = GetProcessHeap() {
            let _ = HeapCompact(heap, HEAP_FLAGS(0));
        }
    }
}

/// 执行进程堆紧缩与介质感知工作集收缩（返回 `(before_ws, after_ws, working_set_evicted)`）。
///
/// 严格执行冷路径铁律：HDD 且 `is_manual_trim == false` 时绝对不调用
/// `SetProcessWorkingSetSizeEx(-1, -1)` 驱逐只读 mmap 页！
pub fn perform_process_memory_trim(
    db_on_rotational_hdd: bool,
    is_manual_trim: bool,
) -> (u64, u64, bool) {
    let (before_ws, _) = query_self_memory_usage();

    compact_process_heap_only();

    let mut evicted = false;
    if should_evict_working_set_to_pagefile(db_on_rotational_hdd, is_manual_trim) {
        // SAFETY: 传入 usize::MAX (-1) 指示操作系统温和收缩当前进程工作集。
        unsafe {
            let _ = SetProcessWorkingSetSizeEx(
                GetCurrentProcess(),
                usize::MAX,
                usize::MAX,
                SETPROCESSWORKINGSETSIZEEX_FLAGS(0),
            );
        }
        evicted = true;
    }

    let (after_ws, _) = query_self_memory_usage();
    (before_ws, after_ws, evicted)
}
