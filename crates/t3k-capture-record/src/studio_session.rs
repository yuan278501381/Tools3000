//! `StudioSessionStore` — 演播室工程自动保存与 `#556` 毒丸崩溃恢复熔断器 (SSOT)。
//!
//! 核心不变量：
//! 1. 启动恢复前先将 `recovery_attempt_count` 同步原子 `+1` 落盘，确保哪怕 1 秒内硬崩溃，下次启动仍可见计数递增；
//! 2. 窗口稳态运行满 **`4000ms`** 后复位清零 `recovery_attempt_count` 并原子落盘；
//! 3. 连续 **`>= 2` 次**未稳态崩溃即触发熔断，将 `session.t3kstudio.json` 原子隔离移至
//!    `studio_recovery/quarantine/`，且 **100% 严禁删除原始 MP4 录屏文件**；
//! 4. 严格校验 Schema、7 天有效期、16 MiB 体积上界、无符号链接/重解析点与原片 MP4 存活。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::{atomic_write_str, ensure_directory_safe_no_reparse, path_contains_reparse_point};

use crate::constants::{
    STUDIO_MAX_RECOVERY_AGE_SECONDS, STUDIO_MAX_RECOVERY_ATTEMPTS_BEFORE_QUARANTINE,
    STUDIO_MAX_SESSION_FILE_BYTES, STUDIO_QUARANTINE_DIR_NAME,
    STUDIO_RECOVERY_STABILITY_CONFIRM_DELAY_MS, STUDIO_SESSION_FILE_NAME,
    STUDIO_SESSION_SCHEMA_VERSION,
};
use crate::studio_timeline::{
    StudioExportOptions, StudioRenderConfig, StudioTimelineData, StudioVideoClip,
};

/// 演播室崩溃恢复工程完整快照。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioRecoverySession {
    pub schema_version: u32,
    pub raw_video_path_utf8: String,
    pub bitrate_mbps: u32,
    pub recorded_duration_sec: f64,
    pub playhead_kept_sec: f64,
    pub saved_at_epoch_sec: i64,
    /// 连续自动恢复未达稳态计数（毒丸熔断器状态核心）。
    pub recovery_attempt_count: u32,
    pub last_recovery_attempt_epoch_sec: i64,
    #[serde(default)]
    pub config: StudioRenderConfig,
    #[serde(default)]
    pub timeline: StudioTimelineData,
    #[serde(default)]
    pub video_clips: Vec<StudioVideoClip>,
    #[serde(default)]
    pub export_opts: StudioExportOptions,
}

impl Default for StudioRecoverySession {
    fn default() -> Self {
        Self {
            schema_version: STUDIO_SESSION_SCHEMA_VERSION,
            raw_video_path_utf8: String::new(),
            bitrate_mbps: 12,
            recorded_duration_sec: 0.0,
            playhead_kept_sec: 0.0,
            saved_at_epoch_sec: 0,
            recovery_attempt_count: 0,
            last_recovery_attempt_epoch_sec: 0,
            config: StudioRenderConfig::default(),
            timeline: StudioTimelineData::default(),
            video_clips: Vec::new(),
            export_opts: StudioExportOptions::default(),
        }
    }
}

/// 启动自动恢复毒丸熔断器裁决结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioRecoveryGateDecision {
    /// 不存在有效可恢复会话。
    NoSession,
    /// 允许本次恢复（已先将 `recovery_attempt_count + 1` 同步原子落盘）。
    ProceedRecovery,
    /// 连续未稳态崩溃达到上限（`>= 2`），已将毒丸 JSON 移至 `quarantine/` 且 100% 保留原始 MP4。
    Quarantined,
}

/// 启动自动恢复门禁执行结果。
#[derive(Debug, Clone, PartialEq)]
pub struct StudioRecoveryGateResult {
    pub decision: StudioRecoveryGateDecision,
    pub session: Option<StudioRecoverySession>,
    pub quarantined_session_path: Option<PathBuf>,
    pub preserved_raw_video_path_utf8: String,
    pub previous_attempt_count: u32,
}

impl Default for StudioRecoveryGateResult {
    fn default() -> Self {
        Self {
            decision: StudioRecoveryGateDecision::NoSession,
            session: None,
            quarantined_session_path: None,
            preserved_raw_video_path_utf8: String::new(),
            previous_attempt_count: 0,
        }
    }
}

/// 窗口稳态 4000ms 确认跟踪器（纯单调毫秒时间戳驱动，100% 确定性可测）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryStabilityTracker {
    started_monotonic_ms: Option<u64>,
    required_stable_ms: u64,
    confirmed: bool,
}

impl Default for RecoveryStabilityTracker {
    fn default() -> Self {
        Self::new(STUDIO_RECOVERY_STABILITY_CONFIRM_DELAY_MS)
    }
}

impl RecoveryStabilityTracker {
    pub const fn new(required_stable_ms: u64) -> Self {
        Self {
            started_monotonic_ms: None,
            required_stable_ms,
            confirmed: false,
        }
    }

    /// 标记恢复会话窗口启动时刻。
    pub fn arm(&mut self, now_monotonic_ms: u64) {
        self.started_monotonic_ms = Some(now_monotonic_ms);
        self.confirmed = false;
    }

    /// 推进单调时钟，若窗口已持续稳态运行满 `4000ms` 则返回 `true`（仅触发一次确认复位）。
    pub fn poll_reached_stability(&mut self, now_monotonic_ms: u64) -> bool {
        if self.confirmed {
            return false;
        }
        let Some(started) = self.started_monotonic_ms else {
            return false;
        };
        if now_monotonic_ms.saturating_sub(started) >= self.required_stable_ms {
            self.confirmed = true;
            return true;
        }
        false
    }

    pub const fn is_confirmed(&self) -> bool {
        self.confirmed
    }
}

fn current_epoch_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn is_regular_non_symlink_session_file(path: &Path) -> Option<u64> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() {
        return None;
    }
    if path_contains_reparse_point(path) {
        return None;
    }
    Some(meta.len())
}

fn read_session_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let sz = is_regular_non_symlink_session_file(path)?;
    if sz == 0 || sz > max_bytes {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn is_valid_existing_raw_video_file(raw_video_path_utf8: &str) -> bool {
    if raw_video_path_utf8.trim().is_empty() {
        return false;
    }
    let p = Path::new(raw_video_path_utf8);
    match fs::metadata(p) {
        Ok(m) => m.is_file() && m.len() > 0,
        Err(_) => false,
    }
}

fn is_recovery_age_valid(saved_at_epoch_sec: i64, now_epoch_sec: i64) -> bool {
    if saved_at_epoch_sec <= 0 {
        return false;
    }
    let effective_now = if now_epoch_sec > 0 {
        now_epoch_sec
    } else {
        current_epoch_seconds()
    };
    effective_now.saturating_sub(saved_at_epoch_sec) <= STUDIO_MAX_RECOVERY_AGE_SECONDS
}

fn cleanup_stale_temp_files(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if lower.starts_with("session.t3kstudio.json.") && lower.ends_with(".tmp") {
            let _ = fs::remove_file(&path);
        }
    }
}

/// 演播室工程自动保存与 `#556` 毒丸崩溃恢复存储引擎。
#[derive(Debug, Clone)]
pub struct StudioSessionStore {
    recovery_dir: PathBuf,
}

impl StudioSessionStore {
    pub fn new(recovery_dir: impl Into<PathBuf>) -> Self {
        Self {
            recovery_dir: recovery_dir.into(),
        }
    }

    pub fn recovery_dir(&self) -> &Path {
        &self.recovery_dir
    }

    pub fn session_file_path_for(dir: &Path) -> PathBuf {
        dir.join(STUDIO_SESSION_FILE_NAME)
    }

    pub fn quarantine_dir_for(dir: &Path) -> PathBuf {
        dir.join(STUDIO_QUARANTINE_DIR_NAME)
    }

    pub fn serialize_session_json(session: &StudioRecoverySession) -> Result<String, serde_json::Error> {
        let mut normalized = session.clone();
        normalized.schema_version = STUDIO_SESSION_SCHEMA_VERSION;
        normalized.bitrate_mbps = normalized.bitrate_mbps.clamp(2, 80);
        if !normalized.recorded_duration_sec.is_finite() || normalized.recorded_duration_sec < 0.0 {
            normalized.recorded_duration_sec = 0.0;
        }
        if !normalized.playhead_kept_sec.is_finite() || normalized.playhead_kept_sec < 0.0 {
            normalized.playhead_kept_sec = 0.0;
        }
        if normalized.saved_at_epoch_sec <= 0 {
            normalized.saved_at_epoch_sec = current_epoch_seconds();
        }
        serde_json::to_string_pretty(&normalized)
    }

    pub fn deserialize_session_json(json_text: &str) -> Option<StudioRecoverySession> {
        if json_text.is_empty() {
            return None;
        }
        let mut session: StudioRecoverySession = serde_json::from_str(json_text).ok()?;
        if session.schema_version != STUDIO_SESSION_SCHEMA_VERSION {
            return None;
        }
        if session.raw_video_path_utf8.trim().is_empty() {
            return None;
        }
        session.bitrate_mbps = session.bitrate_mbps.clamp(2, 80);
        if !session.recorded_duration_sec.is_finite() || session.recorded_duration_sec < 0.0 {
            session.recorded_duration_sec = 0.0;
        }
        if !session.playhead_kept_sec.is_finite() || session.playhead_kept_sec < 0.0 {
            session.playhead_kept_sec = 0.0;
        }
        Some(session)
    }

    /// 原子落盘 `session.t3kstudio.json`（安全无重解析点目录 + 临时文件刷盘替换）。
    pub fn save_session_to_dir(dir: &Path, session: &StudioRecoverySession) -> bool {
        if dir.as_os_str().is_empty() || session.raw_video_path_utf8.trim().is_empty() {
            return false;
        }
        if ensure_directory_safe_no_reparse(dir).is_err() {
            t3k_warn!("StudioSessionStore: 无法创建安全恢复目录 {}", dir.display());
            return false;
        }
        let Ok(payload) = Self::serialize_session_json(session) else {
            return false;
        };
        if payload.is_empty() || (payload.len() as u64) > STUDIO_MAX_SESSION_FILE_BYTES {
            return false;
        }
        let target = Self::session_file_path_for(dir);
        if atomic_write_str(&target, &payload).is_err() {
            t3k_warn!("StudioSessionStore: 原子落盘恢复文件失败 {}", target.display());
            return false;
        }
        cleanup_stale_temp_files(dir);
        true
    }

    /// 读取并校验恢复工程（Schema / 体积 <= 16 MiB / 7 天有效期 / 原片 MP4 存活）。
    pub fn load_recoverable_session_from_dir(
        dir: &Path,
        now_epoch_sec: i64,
        auto_clean_invalid: bool,
    ) -> Option<StudioRecoverySession> {
        let session_path = Self::session_file_path_for(dir);
        if !session_path.exists() {
            return None;
        }
        let clean = || {
            if auto_clean_invalid {
                Self::clear_recovery_directory(dir);
            }
        };

        let Some(raw_json) =
            read_session_file_bounded(&session_path, STUDIO_MAX_SESSION_FILE_BYTES)
        else {
            clean();
            return None;
        };
        let Some(session) = Self::deserialize_session_json(&raw_json) else {
            clean();
            return None;
        };
        if !is_recovery_age_valid(session.saved_at_epoch_sec, now_epoch_sec) {
            clean();
            return None;
        }
        if !is_valid_existing_raw_video_file(&session.raw_video_path_utf8) {
            clean();
            return None;
        }
        Some(session)
    }

    /// 将毒丸 `session.t3kstudio.json` 原子隔离移至 `studio_recovery/quarantine/`。
    ///
    /// **铁律**：此函数只操作会话元数据 JSON，100% 严禁触碰或删除原始 MP4 视频文件！
    pub fn quarantine_poison_session_in_dir(
        dir: &Path,
        now_epoch_sec: i64,
    ) -> Option<PathBuf> {
        let src_path = Self::session_file_path_for(dir);
        is_regular_non_symlink_session_file(&src_path)?;

        let quarantine_dir = Self::quarantine_dir_for(dir);
        if ensure_directory_safe_no_reparse(&quarantine_dir).is_err() {
            return None;
        }

        let ts = if now_epoch_sec > 0 {
            now_epoch_sec
        } else {
            current_epoch_seconds()
        };
        let pid = std::process::id();
        let mut dst_path = None;
        for seq in 0..100u32 {
            let name = if seq == 0 {
                format!("session_poison_{ts}_{pid}.t3kstudio.json")
            } else {
                format!("session_poison_{ts}_{pid}_{seq}.t3kstudio.json")
            };
            let cand = quarantine_dir.join(name);
            if !cand.exists() {
                dst_path = Some(cand);
                break;
            }
        }
        let dst = dst_path.unwrap_or_else(|| {
            quarantine_dir.join(format!("session_poison_{ts}_{pid}.t3kstudio.json"))
        });

        let moved = if fs::rename(&src_path, &dst).is_ok() {
            true
        } else if let Some(payload) =
            read_session_file_bounded(&src_path, STUDIO_MAX_SESSION_FILE_BYTES)
            && atomic_write_str(&dst, &payload).is_ok()
        {
            let _ = fs::remove_file(&src_path);
            !src_path.exists()
        } else {
            false
        };

        cleanup_stale_temp_files(dir);
        if moved {
            t3k_warn!(
                "StudioSessionStore: 毒丸恢复会话已原子隔离至 {}（原始 MP4 100% 保留）",
                dst.display()
            );
            Some(dst)
        } else {
            None
        }
    }

    /// 启动恢复毒丸熔断器入口 (`#556`)：
    /// - 若 `recovery_attempt_count >= 2`：立刻熔断，将毒丸 JSON 移至 `quarantine/`，完好保留原片 MP4；
    /// - 若 `recovery_attempt_count < 2`：在渲染加载前**先将 `recovery_attempt_count + 1` 同步原子落盘**再放行。
    pub fn begin_recovery_attempt_from_dir(
        dir: &Path,
        now_epoch_sec: i64,
        auto_clean_invalid: bool,
    ) -> StudioRecoveryGateResult {
        let mut result = StudioRecoveryGateResult::default();
        let Some(mut session) =
            Self::load_recoverable_session_from_dir(dir, now_epoch_sec, auto_clean_invalid)
        else {
            return result;
        };

        let effective_now = if now_epoch_sec > 0 {
            now_epoch_sec
        } else {
            current_epoch_seconds()
        };
        result.previous_attempt_count = session.recovery_attempt_count;
        result.preserved_raw_video_path_utf8 = session.raw_video_path_utf8.clone();

        if session.recovery_attempt_count >= STUDIO_MAX_RECOVERY_ATTEMPTS_BEFORE_QUARANTINE {
            result.quarantined_session_path =
                Self::quarantine_poison_session_in_dir(dir, effective_now);
            result.decision = StudioRecoveryGateDecision::Quarantined;
            return result;
        }

        // 先落盘递增计数，再放行恢复加载（即使窗口在 1 秒内硬崩溃，下次启动依然精准捕获计数递增）
        session.recovery_attempt_count = session.recovery_attempt_count.saturating_add(1);
        session.last_recovery_attempt_epoch_sec = effective_now;
        if !Self::save_session_to_dir(dir, &session) {
            result.quarantined_session_path =
                Self::quarantine_poison_session_in_dir(dir, effective_now);
            result.decision = StudioRecoveryGateDecision::Quarantined;
            return result;
        }

        result.decision = StudioRecoveryGateDecision::ProceedRecovery;
        result.session = Some(session);
        result
    }

    /// 窗口稳态运行满 `4000ms` 后复位清零 `recovery_attempt_count` 并同步原子落盘。
    pub fn mark_recovery_stable_in_dir(dir: &Path, now_epoch_sec: i64) -> bool {
        let session_path = Self::session_file_path_for(dir);
        if !session_path.exists() {
            return true;
        }
        let Some(mut session) = Self::load_recoverable_session_from_dir(dir, now_epoch_sec, false)
        else {
            return false;
        };
        if session.recovery_attempt_count == 0 && session.last_recovery_attempt_epoch_sec == 0 {
            return true;
        }
        session.recovery_attempt_count = 0;
        session.last_recovery_attempt_epoch_sec = 0;
        let ok = Self::save_session_to_dir(dir, &session);
        if ok {
            t3k_info!("StudioSessionStore: 恢复会话达成 4000ms 稳态，已将崩溃尝试计数清零");
        }
        ok
    }

    /// 结合 `RecoveryStabilityTracker` 检查是否达到 4000ms 稳态并自动执行落盘清零。
    pub fn poll_stability_and_confirm(
        &self,
        tracker: &mut RecoveryStabilityTracker,
        now_monotonic_ms: u64,
        now_epoch_sec: i64,
    ) -> bool {
        if tracker.poll_reached_stability(now_monotonic_ms) {
            return Self::mark_recovery_stable_in_dir(&self.recovery_dir, now_epoch_sec);
        }
        false
    }

    /// 清理恢复目录中的 `session.t3kstudio.json` 与残留 `.tmp` 临时文件（绝不触碰原始 MP4 与 `quarantine/`）。
    pub fn clear_recovery_directory(dir: &Path) {
        let session_path = Self::session_file_path_for(dir);
        if session_path.exists() {
            let _ = fs::remove_file(&session_path);
        }
        cleanup_stale_temp_files(dir);
    }

    // ── 实例便捷方法 ─────────────────────────────────────────────────────────

    pub fn save_immediate(&self, session: &StudioRecoverySession) -> bool {
        Self::save_session_to_dir(&self.recovery_dir, session)
    }

    pub fn begin_recovery_attempt(
        &self,
        now_epoch_sec: i64,
        auto_clean_invalid: bool,
    ) -> StudioRecoveryGateResult {
        Self::begin_recovery_attempt_from_dir(
            &self.recovery_dir,
            now_epoch_sec,
            auto_clean_invalid,
        )
    }

    pub fn mark_recovery_stable(&self, now_epoch_sec: i64) -> bool {
        Self::mark_recovery_stable_in_dir(&self.recovery_dir, now_epoch_sec)
    }

    pub fn load_recoverable_session(
        &self,
        now_epoch_sec: i64,
        auto_clean_invalid: bool,
    ) -> Option<StudioRecoverySession> {
        Self::load_recoverable_session_from_dir(
            &self.recovery_dir,
            now_epoch_sec,
            auto_clean_invalid,
        )
    }

    pub fn has_recoverable_session(&self, now_epoch_sec: i64) -> bool {
        Self::load_recoverable_session_from_dir(&self.recovery_dir, now_epoch_sec, false).is_some()
    }

    pub fn clear_active_recovery(&self) {
        Self::clear_recovery_directory(&self.recovery_dir);
    }
}
