//! 企业级 JSONL 结构化审计日志写入器 (`data_dir/audit/audit.jsonl`，大小轮转，0 遥测外发)。

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_isolation::probe_current_session_identity;
use t3k_logging::TraceId;

use crate::constants::{
    AUDIT_DEFAULT_MAX_BACKUPS, AUDIT_DEFAULT_MAX_FILE_BYTES, AUDIT_DIR_NAME, AUDIT_LOG_FILENAME,
};
use crate::fs_atomic::ensure_directory_safe_no_reparse;

/// 单条企业合规审计记录（严格本地持久化，禁止任何网络遥测外发）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditRecord {
    pub timestamp_utc: String,
    pub trace_id: String,
    pub caller_pid: u32,
    pub user_sid: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    pub policy_tier: String,
}

impl AuditRecord {
    /// 构建审计记录并自动填充当前 UTC ISO-8601 时间戳（缺省 `trace_id` 自动取当前线程上下文）。
    pub fn new(
        caller_pid: u32,
        user_sid: impl Into<String>,
        action: impl Into<String>,
        target: impl Into<String>,
        outcome: impl Into<String>,
        policy_tier: impl Into<String>,
    ) -> Self {
        Self {
            timestamp_utc: format_utc_now_iso8601(),
            trace_id: TraceId::current().as_str().to_string(),
            caller_pid,
            user_sid: user_sid.into(),
            action: action.into(),
            target: target.into(),
            outcome: outcome.into(),
            policy_tier: policy_tier.into(),
        }
    }

    pub fn with_trace_id(mut self, trace_id: impl Into<String>) -> Self {
        let tid = trace_id.into();
        if !tid.trim().is_empty() {
            self.trace_id = tid;
        }
        self
    }
}

/// 审计日志写入器配置。
#[derive(Debug, Clone)]
pub struct AuditLoggerConfig {
    pub audit_dir: PathBuf,
    pub max_file_bytes: u64,
    pub max_backups: usize,
}

impl AuditLoggerConfig {
    pub fn for_data_dir(data_dir: &Path) -> Self {
        Self {
            audit_dir: data_dir.join(AUDIT_DIR_NAME),
            max_file_bytes: AUDIT_DEFAULT_MAX_FILE_BYTES,
            max_backups: AUDIT_DEFAULT_MAX_BACKUPS,
        }
    }
}

struct AuditWriterState {
    config: AuditLoggerConfig,
    active_path: PathBuf,
    writer: Option<BufWriter<File>>,
    current_bytes: u64,
}

/// 线程安全 JSONL 审计日志写入器（支持按大小自动轮转与抗重解析目录防护）。
pub struct AuditLogger {
    state: Mutex<AuditWriterState>,
    default_user_sid: String,
    default_pid: u32,
}

impl AuditLogger {
    /// 基于配置初始化审计日志器（自动创建安全目录）。
    pub fn open(config: AuditLoggerConfig) -> io::Result<Self> {
        ensure_directory_safe_no_reparse(&config.audit_dir)?;
        let active_path = config.audit_dir.join(AUDIT_LOG_FILENAME);
        let current_bytes = fs::metadata(&active_path).map(|m| m.len()).unwrap_or(0);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&active_path)?;

        let (default_pid, default_user_sid) = match probe_current_session_identity() {
            Ok(id) => (id.pid, id.user_sid),
            Err(_) => (std::process::id(), "UNKNOWN".to_string()),
        };

        Ok(Self {
            state: Mutex::new(AuditWriterState {
                config,
                active_path,
                writer: Some(BufWriter::new(file)),
                current_bytes,
            }),
            default_user_sid,
            default_pid,
        })
    }

    pub fn for_data_dir(data_dir: &Path) -> io::Result<Self> {
        Self::open(AuditLoggerConfig::for_data_dir(data_dir))
    }

    pub fn log_path(&self) -> PathBuf {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .active_path
            .clone()
    }

    /// 写入一条完整 `AuditRecord`（超限自动轮转）。
    pub fn write_record(&self, record: &AuditRecord) -> io::Result<()> {
        let mut line = serde_json::to_string(record)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        line.push('\n');
        let line_bytes = line.as_bytes();

        let mut st = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let max_bytes = st.config.max_file_bytes.max(1024);
        if st.current_bytes > 0 && st.current_bytes.saturating_add(line_bytes.len() as u64) > max_bytes {
            Self::rotate_locked(&mut st)?;
        }

        if st.writer.is_none() {
            let file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&st.active_path)?;
            st.writer = Some(BufWriter::new(file));
        }

        if let Some(ref mut w) = st.writer {
            w.write_all(line_bytes)?;
            w.flush()?;
            st.current_bytes = st.current_bytes.saturating_add(line_bytes.len() as u64);
        }
        Ok(())
    }

    /// 便捷记录当前进程动作（自动带入当前 PID、`user_sid`、`trace_id` 与 UTC 时间戳）。
    pub fn record_event(
        &self,
        action: impl Into<String>,
        target: impl Into<String>,
        outcome: impl Into<String>,
        policy_tier: impl Into<String>,
    ) -> io::Result<()> {
        let rec = AuditRecord::new(
            self.default_pid,
            self.default_user_sid.clone(),
            action,
            target,
            outcome,
            policy_tier,
        );
        self.write_record(&rec)
    }

    fn rotate_locked(st: &mut AuditWriterState) -> io::Result<()> {
        if let Some(mut w) = st.writer.take() {
            let _ = w.flush();
        }
        let max_backups = st.config.max_backups;
        if max_backups > 0 {
            let oldest = backup_path_for(&st.active_path, max_backups);
            let _ = fs::remove_file(&oldest);
            for idx in (1..max_backups).rev() {
                let src = backup_path_for(&st.active_path, idx);
                let dst = backup_path_for(&st.active_path, idx + 1);
                if src.exists() {
                    let _ = fs::rename(&src, &dst);
                }
            }
            if st.active_path.exists() {
                let first_backup = backup_path_for(&st.active_path, 1);
                let _ = fs::rename(&st.active_path, &first_backup);
            }
        } else if st.active_path.exists() {
            let _ = fs::remove_file(&st.active_path);
        }

        let file = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(&st.active_path)?;
        st.writer = Some(BufWriter::new(file));
        st.current_bytes = 0;
        Ok(())
    }
}

fn backup_path_for(active_path: &Path, idx: usize) -> PathBuf {
    let parent = active_path.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!("audit.{idx}.jsonl"))
}

/// 将 `SystemTime::now()` 转换为 ISO-8601 UTC 字符串 (`YYYY-MM-DDTHH:MM:SS.mmmZ`)。
pub fn format_utc_now_iso8601() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format_unix_millis_utc(dur.as_millis() as u64)
}

/// 纯函数：将 Unix 毫秒时间戳转换为 ISO-8601 UTC 字符串（Howard Hinnant 公历算法）。
pub fn format_unix_millis_utc(unix_ms: u64) -> String {
    let total_secs = (unix_ms / 1000) as i64;
    let millis = (unix_ms % 1000) as u32;
    let days = total_secs.div_euclid(86_400);
    let secs_of_day = total_secs.rem_euclid(86_400) as u32;

    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };

    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("t3k_audit_{tag}_{}_{}", std::process::id(), id));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn utc_formatting_and_jsonl_rotation_work() {
        assert_eq!(format_unix_millis_utc(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_unix_millis_utc(1_798_354_544_123),
            "2026-12-27T06:55:44.123Z"
        );

        let dir = unique_dir("rotate");
        let cfg = AuditLoggerConfig {
            audit_dir: dir.join("audit"),
            max_file_bytes: 1024,
            max_backups: 2,
        };
        let logger = AuditLogger::open(cfg).unwrap();

        for i in 0..25 {
            logger
                .write_record(
                    &AuditRecord::new(
                        1234,
                        "S-1-5-21-1-2-3-1001",
                        "config.write",
                        format!("/general/item{i}"),
                        "ok",
                        "L2",
                    )
                    .with_trace_id(format!("tr-audit-{i}")),
                )
                .unwrap();
        }

        let active = dir.join("audit").join("audit.jsonl");
        let rot1 = dir.join("audit").join("audit.1.jsonl");
        assert!(active.is_file());
        assert!(rot1.is_file());

        let content = fs::read_to_string(&active).unwrap();
        let first_line = content.lines().next().unwrap();
        let parsed: AuditRecord = serde_json::from_str(first_line).unwrap();
        assert_eq!(parsed.policy_tier, "L2");
        assert!(!parsed.timestamp_utc.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
