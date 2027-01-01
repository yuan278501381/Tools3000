//! 统一全球双栈自适应韧性模型与更新包下载引擎 (`resilient_downloader.rs`)。
//!
//! 1:1 对齐 `main:src/core/network/ResilientModelDownloader.{h,cpp}`：
//! 1. Happy Eyeballs 3s 双区域并发轻探针 (China vs Global) 实测选路 + 进程会话区域缓存；
//! 2. HTTP Range 断点续传（兼容 `206 Partial Content` / `200` 回退 / `416` 自愈 / Chunked 响应）；
//! 3. 8s 停滞 / 12s `<30KB/s` 龟速看门狗自动断开切源（尾部 `<=512KB` 豁免收尾误判）；
//! 4. `DownloadCancelToken` 逆序 `WinHttpCloseHandle` `<50ms` 句柄级瞬时取消；
//! 5. 严禁 HTTPS->HTTP 降级重定向、拒收 `Content-Type: text/html` 劫持页、严校验 `written == Content-Length` 截断流。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use t3k_logging::{t3k_info, t3k_warn};

use crate::http_client::{
    DownloadCancelToken, ResilientAttemptConfig, execute_resilient_get_stream,
    is_html_content_type, probe_range_zero,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum MirrorRegion {
    #[default]
    Auto = 0,
    China = 1,
    Global = 2,
}

impl MirrorRegion {
    pub fn from_tag(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "china" | "cn" => Self::China,
            "global" | "intl" | "overseas" => Self::Global,
            _ => Self::Auto,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::China,
            2 => Self::Global,
            _ => Self::Auto,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MirrorEndpoint {
    pub url: String,
    pub region: MirrorRegion,
    pub label: String,
}

impl MirrorEndpoint {
    pub fn new(url: impl Into<String>, region: MirrorRegion, label: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            region,
            label: label.into(),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadProgress {
    pub file_bytes_downloaded: u64,
    pub file_total_bytes: u64,
    pub delta_bytes: u64,
    pub speed_bytes_per_sec: f64,
    pub active_mirror_host: String,
    pub mirror_index: i64,
    pub mirror_total: i64,
    /// `"probing"` | `"downloading"` | `"switching"` | `"verifying"`
    pub phase: String,
}

#[derive(Debug, Clone)]
pub struct ResilientDownloadOptions {
    pub user_agent: String,
    pub proxy_url: Option<String>,
    pub max_file_bytes: u64,
    pub expected_file_bytes: u64,
    pub resolve_timeout_ms: u32,
    pub connect_timeout_ms: u32,
    pub send_timeout_ms: u32,
    pub receive_timeout_ms: u32,
    pub stall_timeout_ms: u32,
    pub low_speed_window_ms: u32,
    pub low_speed_min_bytes_per_sec: f64,
    pub probe_timeout_ms: u32,
    pub max_resume_rounds: usize,
    pub enable_range_resume: bool,
    pub enable_region_race: bool,
    pub allow_loopback_http: bool,
}

impl Default for ResilientDownloadOptions {
    fn default() -> Self {
        Self {
            user_agent: "Tools3000/1.7 (ResilientModelDownloader)".to_string(),
            proxy_url: None,
            max_file_bytes: 192 * 1024 * 1024,
            expected_file_bytes: 0,
            resolve_timeout_ms: 5_000,
            connect_timeout_ms: 6_000,
            send_timeout_ms: 8_000,
            receive_timeout_ms: 6_000,
            stall_timeout_ms: 8_000,
            low_speed_window_ms: 12_000,
            low_speed_min_bytes_per_sec: 30.0 * 1024.0,
            probe_timeout_ms: 3_000,
            max_resume_rounds: 2,
            enable_range_resume: true,
            enable_region_race: true,
            allow_loopback_http: true,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct DownloadOutcome {
    pub success: bool,
    pub cancelled: bool,
    pub bytes_written: u64,
    pub active_mirror_host: String,
    pub error: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatchdogDecision {
    Continue,
    StallTimeout,
    LowSpeedTimeout,
}

static SESSION_PREFERRED_REGION: AtomicU8 = AtomicU8::new(MirrorRegion::Auto as u8);

pub fn session_preferred_region() -> MirrorRegion {
    MirrorRegion::from_u8(SESSION_PREFERRED_REGION.load(Ordering::Acquire))
}

pub fn set_session_preferred_region(region: MirrorRegion) {
    SESSION_PREFERRED_REGION.store(region as u8, Ordering::Release);
}

#[allow(dead_code)]
pub fn reset_session_preferred_region_for_test() {
    SESSION_PREFERRED_REGION.store(MirrorRegion::Auto as u8, Ordering::Release);
}

/// 提取 HTTPS/HTTP URL 中的主机名（UTF-8 小写）。
pub fn extract_url_host(url: &str) -> String {
    let trimmed = url.trim();
    let after_scheme = trimmed
        .find("://")
        .map(|i| &trimmed[i + 3..])
        .unwrap_or(trimmed);
    let end = after_scheme
        .find(['/', '?', '#'])
        .unwrap_or(after_scheme.len());
    let authority = &after_scheme[..end];
    if authority.starts_with('[') {
        if let Some(close) = authority.find(']') {
            return authority[1..close].to_ascii_lowercase();
        }
        return authority.to_ascii_lowercase();
    }
    authority
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

pub fn is_loopback_http_target(url: &str) -> bool {
    let low = url.trim().to_ascii_lowercase();
    if !low.starts_with("http://") {
        return false;
    }
    let host = extract_url_host(&low);
    matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1")
}

/// 解析 HTTP `Content-Range` 头（如 `"bytes 4194304-13488747/13488748"` 或 `"bytes 4194304-13488747/*"`），
/// 严格校验起始偏移等于 `expected_start`。
/// 返回 `Some(Some(total_len))`、`Some(None)` (`*`) 或 `None`（格式非法或偏移不匹配）。
pub fn parse_content_range_header(header: &str, expected_start: u64) -> Option<Option<u64>> {
    let trimmed = header.trim();
    if trimmed.len() < 7 {
        return None;
    }
    let (prefix, rest) = trimmed.split_at(6);
    if !prefix.eq_ignore_ascii_case("bytes ") {
        return None;
    }
    let body = rest.trim_start();
    let (range_part, total_part) = body.split_once('/')?;
    let (start_str, end_str) = range_part.split_once('-')?;
    let range_start = start_str.trim().parse::<u64>().ok()?;
    let range_end = end_str.trim().parse::<u64>().ok()?;
    if range_start != expected_start || range_end < range_start {
        return None;
    }
    let total_clean = total_part.trim();
    if total_clean == "*" {
        return Some(None);
    }
    let total_len = total_clean.parse::<u64>().ok()?;
    if total_len <= range_end {
        return None;
    }
    Some(Some(total_len))
}

/// 评估停滞与低速看门狗决策（`remaining_bytes <= 512KB` 时豁免收尾低速误判）。
pub fn evaluate_watchdog(
    elapsed_no_data_ms: u64,
    low_speed_elapsed_ms: u64,
    window_bytes_per_sec: f64,
    remaining_bytes: u64,
    options: &ResilientDownloadOptions,
) -> WatchdogDecision {
    if options.stall_timeout_ms > 0 && elapsed_no_data_ms >= u64::from(options.stall_timeout_ms) {
        return WatchdogDecision::StallTimeout;
    }
    const TAIL_EXEMPT_BYTES: u64 = 512 * 1024;
    if options.low_speed_window_ms > 0
        && options.low_speed_min_bytes_per_sec > 0.0
        && remaining_bytes > TAIL_EXEMPT_BYTES
        && low_speed_elapsed_ms >= u64::from(options.low_speed_window_ms)
        && window_bytes_per_sec < options.low_speed_min_bytes_per_sec
    {
        return WatchdogDecision::LowSpeedTimeout;
    }
    WatchdogDecision::Continue
}

/// 按区域偏好重排镜像列表（胜出区域靠前，备选区域紧随其后，保证全量兜底无遗漏）。
pub fn order_mirrors_by_region_preference(
    mirrors: &[MirrorEndpoint],
    preferred_region: MirrorRegion,
) -> Vec<MirrorEndpoint> {
    if preferred_region == MirrorRegion::Auto || mirrors.len() <= 1 {
        return mirrors.to_vec();
    }
    let mut primary = Vec::with_capacity(mirrors.len());
    let mut fallback = Vec::with_capacity(mirrors.len());
    for m in mirrors {
        if m.region == preferred_region {
            primary.push(m.clone());
        } else {
            fallback.push(m.clone());
        }
    }
    primary.extend(fallback);
    primary
}

fn race_mirror_regions(
    mirrors: &[MirrorEndpoint],
    options: &ResilientDownloadOptions,
    parent_cancel: Option<&Arc<DownloadCancelToken>>,
) -> MirrorRegion {
    let cn_ep = mirrors
        .iter()
        .find(|m| m.region == MirrorRegion::China)
        .cloned();
    let gl_ep = mirrors
        .iter()
        .find(|m| m.region == MirrorRegion::Global)
        .cloned();
    let (Some(cn), Some(gl)) = (cn_ep, gl_ep) else {
        return MirrorRegion::Auto;
    };

    let race_cancel = DownloadCancelToken::new();
    let winner = Arc::new(AtomicU8::new(MirrorRegion::Auto as u8));
    let finished_count = Arc::new(AtomicUsize::new(0));
    let signal = Arc::new((Mutex::new(()), Condvar::new()));

    let spawn_probe = |ep: MirrorEndpoint, region: MirrorRegion| {
        let opts = options.clone();
        let rc = Arc::clone(&race_cancel);
        let pc = parent_cancel.cloned();
        let win = Arc::clone(&winner);
        let fin = Arc::clone(&finished_count);
        let sig = Arc::clone(&signal);
        std::thread::Builder::new()
            .name(format!("t3k-dl-probe-{}", region as u8))
            .spawn(move || {
                let require_https = !(opts.allow_loopback_http && is_loopback_http_target(&ep.url));
                if pc.as_ref().is_some_and(|p| p.is_cancelled())
                    || (probe_range_zero(
                        &ep.url,
                        &opts.user_agent,
                        opts.probe_timeout_ms,
                        opts.proxy_url.as_deref(),
                        require_https,
                        Some(&rc),
                    ) && win
                        .compare_exchange(
                            MirrorRegion::Auto as u8,
                            region as u8,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok())
                {
                    rc.cancel();
                }
                fin.fetch_add(1, Ordering::AcqRel);
                let _g = sig.0.lock().unwrap_or_else(|p| p.into_inner());
                sig.1.notify_all();
            })
            .ok()
    };

    let started = Instant::now();
    let t_cn = spawn_probe(cn, MirrorRegion::China);
    let t_gl = spawn_probe(gl, MirrorRegion::Global);

    let deadline = started + Duration::from_millis(u64::from(options.probe_timeout_ms.max(800)));
    {
        let mut guard = signal.0.lock().unwrap_or_else(|p| p.into_inner());
        while winner.load(Ordering::Acquire) == MirrorRegion::Auto as u8
            && finished_count.load(Ordering::Acquire) < 2
        {
            if parent_cancel.is_some_and(|p| p.is_cancelled()) || Instant::now() >= deadline {
                race_cancel.cancel();
                break;
            }
            let (next_g, _) = signal
                .1
                .wait_timeout(guard, Duration::from_millis(50))
                .unwrap_or_else(|p| p.into_inner());
            guard = next_g;
        }
    }

    race_cancel.cancel();
    if let Some(h) = t_cn {
        let _ = h.join();
    }
    if let Some(h) = t_gl {
        let _ = h.join();
    }

    let resolved = MirrorRegion::from_u8(winner.load(Ordering::Acquire));
    if resolved != MirrorRegion::Auto {
        set_session_preferred_region(resolved);
        t3k_info!(
            "[INFO] ResilientModelDownloader 区域竞速胜出: region={}, elapsed={}ms",
            if resolved == MirrorRegion::China {
                "China"
            } else {
                "Global"
            },
            started.elapsed().as_millis()
        );
    }
    resolved
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SingleAttemptStatus {
    Completed,
    Cancelled,
    RetryNextMirror,
    RangeResetNeeded,
}

struct SingleAttemptResult {
    status: SingleAttemptStatus,
    final_part_bytes: u64,
    made_progress: bool,
    error: String,
}

#[allow(clippy::too_many_arguments)]
fn attempt_download_from_mirror<F>(
    ep: &MirrorEndpoint,
    mirror_index: i64,
    mirror_total: i64,
    part_file_path: &Path,
    options: &ResilientDownloadOptions,
    cancel_token: Option<&Arc<DownloadCancelToken>>,
    on_progress: &mut F,
) -> SingleAttemptResult
where
    F: FnMut(&DownloadProgress),
{
    let host_utf8 = extract_url_host(&ep.url);
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        return SingleAttemptResult {
            status: SingleAttemptStatus::Cancelled,
            final_part_bytes: 0,
            made_progress: false,
            error: "cancelled".to_string(),
        };
    }

    let mut existing_part_size = 0u64;
    if options.enable_range_resume
        && let Ok(meta) = fs::metadata(part_file_path)
        && meta.is_file()
        && meta.len() > 0
        && meta.len() < options.max_file_bytes
    {
        existing_part_size = meta.len();
    }

    let require_https = !(options.allow_loopback_http && is_loopback_http_target(&ep.url));
    let attempt_cfg = ResilientAttemptConfig {
        url: &ep.url,
        user_agent: &options.user_agent,
        proxy_url: options.proxy_url.as_deref(),
        range_start: (existing_part_size > 0).then_some(existing_part_size),
        resolve_timeout_ms: options.resolve_timeout_ms as i32,
        connect_timeout_ms: options.connect_timeout_ms as i32,
        send_timeout_ms: options.send_timeout_ms as i32,
        receive_timeout_ms: options.receive_timeout_ms as i32,
        require_https,
    };

    struct AttemptShared<'a, F> {
        existing_part_size: u64,
        range_reset_needed: bool,
        expected_total_file_bytes: u64,
        expected_transfer_bytes: u64,
        display_total_bytes: u64,
        file_handle: Option<File>,
        transfer_bytes: u64,
        file_written_total: u64,
        last_data_tp: Instant,
        speed_sample_start_tp: Instant,
        speed_sample_bytes: u64,
        smoothed_speed_bps: f64,
        low_speed_since_tp: Option<Instant>,
        last_progress_emit_tp: Instant,
        on_progress: &'a mut F,
    }

    let now0 = Instant::now();
    let shared = std::cell::RefCell::new(AttemptShared {
        existing_part_size,
        range_reset_needed: false,
        expected_total_file_bytes: 0,
        expected_transfer_bytes: 0,
        display_total_bytes: options.expected_file_bytes,
        file_handle: None,
        transfer_bytes: 0,
        file_written_total: existing_part_size,
        last_data_tp: now0,
        speed_sample_start_tp: now0,
        speed_sample_bytes: 0,
        smoothed_speed_bps: 0.0,
        low_speed_since_tp: None,
        last_progress_emit_tp: now0.checked_sub(Duration::from_millis(300)).unwrap_or(now0),
        on_progress,
    });

    let stream_res = execute_resilient_get_stream(
        &attempt_cfg,
        cancel_token,
        |hdr| {
            let mut st = shared.borrow_mut();
            if hdr.status_code == 416 && st.existing_part_size > 0 {
                st.range_reset_needed = true;
                return Err("HTTP 416 range not satisfiable".to_string());
            }
            if (hdr.status_code != 200 && hdr.status_code != 206)
                || is_html_content_type(&hdr.content_type)
            {
                return Err(format!(
                    "HTTP {} (ct={}) from {}",
                    hdr.status_code, hdr.content_type, host_utf8
                ));
            }
            st.expected_transfer_bytes = hdr.content_length.unwrap_or(0);
            let append_mode = if hdr.status_code == 206 && st.existing_part_size > 0 {
                match parse_content_range_header(&hdr.content_range, st.existing_part_size) {
                    Some(cr_total_opt) => {
                        st.expected_total_file_bytes = cr_total_opt.unwrap_or_else(|| {
                            if st.expected_transfer_bytes > 0 {
                                st.existing_part_size
                                    .saturating_add(st.expected_transfer_bytes)
                            } else {
                                0
                            }
                        });
                        t3k_info!(
                            "[INFO] ResilientModelDownloader 断点续传: offset={}, mirror={}",
                            st.existing_part_size,
                            host_utf8
                        );
                        true
                    }
                    None => {
                        st.range_reset_needed = true;
                        return Err(format!("invalid Content-Range from {host_utf8}"));
                    }
                }
            } else {
                st.existing_part_size = 0;
                st.file_written_total = 0;
                st.expected_total_file_bytes = st.expected_transfer_bytes;
                false
            };

            st.display_total_bytes = if st.expected_total_file_bytes > 0 {
                st.expected_total_file_bytes
            } else {
                options.expected_file_bytes
            };

            if let Some(parent) = part_file_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let opened = if append_mode {
                OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(part_file_path)
            } else {
                OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(part_file_path)
            }
            .map_err(|e| format!("failed to open part file: {e}"))?;
            st.file_handle = Some(opened);

            let prog = DownloadProgress {
                file_bytes_downloaded: st.existing_part_size,
                file_total_bytes: st.display_total_bytes,
                delta_bytes: 0,
                speed_bytes_per_sec: 0.0,
                active_mirror_host: host_utf8.clone(),
                mirror_index,
                mirror_total,
                phase: "downloading".to_string(),
            };
            (st.on_progress)(&prog);
            Ok(true)
        },
        |chunk| {
            let mut st = shared.borrow_mut();
            let chunk_len = chunk.len() as u64;
            let next_written = st.file_written_total.saturating_add(chunk_len);
            if next_written > options.max_file_bytes {
                return Err("file exceeds maximum allowed size".to_string());
            }
            {
                let Some(ref mut f) = st.file_handle else {
                    return Err("part file not opened".to_string());
                };
                f.write_all(chunk)
                    .map_err(|e| format!("disk write failed: {e}"))?;
            }
            st.file_written_total = next_written;
            st.transfer_bytes = st.transfer_bytes.saturating_add(chunk_len);

            let now_tp = Instant::now();
            st.last_data_tp = now_tp;
            st.speed_sample_bytes = st.speed_sample_bytes.saturating_add(chunk_len);
            let sample_ms = now_tp
                .saturating_duration_since(st.speed_sample_start_tp)
                .as_millis() as u64;
            if sample_ms >= 500 {
                let inst_bps = (st.speed_sample_bytes as f64 * 1000.0) / (sample_ms as f64);
                st.smoothed_speed_bps = if st.smoothed_speed_bps <= 1.0 {
                    inst_bps
                } else {
                    st.smoothed_speed_bps * 0.55 + inst_bps * 0.45
                };
                st.speed_sample_start_tp = now_tp;
                st.speed_sample_bytes = 0;

                let remaining = if st.display_total_bytes > st.file_written_total {
                    st.display_total_bytes - st.file_written_total
                } else {
                    options.expected_file_bytes
                };
                if st.smoothed_speed_bps < options.low_speed_min_bytes_per_sec {
                    if st.low_speed_since_tp.is_none() {
                        st.low_speed_since_tp = Some(now_tp);
                    }
                } else {
                    st.low_speed_since_tp = None;
                }
                let low_speed_ms = st
                    .low_speed_since_tp
                    .map(|t| now_tp.saturating_duration_since(t).as_millis() as u64)
                    .unwrap_or(0);
                if evaluate_watchdog(0, low_speed_ms, st.smoothed_speed_bps, remaining, options)
                    == WatchdogDecision::LowSpeedTimeout
                {
                    t3k_warn!(
                        "[WARN] ResilientModelDownloader 低速看门狗触发切源: host={}, speed={:.1}KB/s, low_ms={}",
                        host_utf8,
                        st.smoothed_speed_bps / 1024.0,
                        low_speed_ms
                    );
                    return Err(format!("low speed timeout on {host_utf8}"));
                }
            }

            let emit_ms = now_tp
                .saturating_duration_since(st.last_progress_emit_tp)
                .as_millis() as u64;
            if emit_ms >= 160 || st.file_written_total == st.display_total_bytes {
                st.last_progress_emit_tp = now_tp;
                let prog = DownloadProgress {
                    file_bytes_downloaded: st.file_written_total,
                    file_total_bytes: st.display_total_bytes.max(st.file_written_total),
                    delta_bytes: chunk_len,
                    speed_bytes_per_sec: st.smoothed_speed_bps,
                    active_mirror_host: host_utf8.clone(),
                    mirror_index,
                    mirror_total,
                    phase: "downloading".to_string(),
                };
                (st.on_progress)(&prog);
            }

            let no_data_ms = Instant::now()
                .saturating_duration_since(st.last_data_tp)
                .as_millis() as u64;
            if evaluate_watchdog(no_data_ms, 0, st.smoothed_speed_bps, u64::MAX, options)
                == WatchdogDecision::StallTimeout
            {
                return Err(format!("stall timeout on {host_utf8}"));
            }
            Ok(())
        },
    );

    let AttemptShared {
        range_reset_needed,
        expected_total_file_bytes,
        expected_transfer_bytes,
        mut file_handle,
        transfer_bytes,
        file_written_total,
        smoothed_speed_bps,
        ..
    } = shared.into_inner();

    if let Some(mut f) = file_handle.take() {
        let _ = f.flush();
    }

    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        return SingleAttemptResult {
            status: SingleAttemptStatus::Cancelled,
            final_part_bytes: file_written_total,
            made_progress: transfer_bytes > 0,
            error: "cancelled".to_string(),
        };
    }

    if range_reset_needed {
        return SingleAttemptResult {
            status: SingleAttemptStatus::RangeResetNeeded,
            final_part_bytes: file_written_total,
            made_progress: false,
            error: "range reset needed".to_string(),
        };
    }

    if let Err(err) = stream_res {
        if err == "cancelled" {
            return SingleAttemptResult {
                status: SingleAttemptStatus::Cancelled,
                final_part_bytes: file_written_total,
                made_progress: transfer_bytes > 0,
                error: err,
            };
        }
        return SingleAttemptResult {
            status: SingleAttemptStatus::RetryNextMirror,
            final_part_bytes: file_written_total,
            made_progress: transfer_bytes > 0,
            error: err,
        };
    }

    if file_written_total == 0 {
        return SingleAttemptResult {
            status: SingleAttemptStatus::RetryNextMirror,
            final_part_bytes: 0,
            made_progress: false,
            error: format!("empty response from {host_utf8}"),
        };
    }

    if expected_total_file_bytes > 0 && file_written_total != expected_total_file_bytes {
        t3k_warn!(
            "[WARN] ResilientModelDownloader 检测到截断流: got={}, expected={}, mirror={}",
            file_written_total,
            expected_total_file_bytes,
            host_utf8
        );
        return SingleAttemptResult {
            status: SingleAttemptStatus::RetryNextMirror,
            final_part_bytes: file_written_total,
            made_progress: transfer_bytes > 0,
            error: format!("truncated download from {host_utf8}"),
        };
    }

    if expected_transfer_bytes > 0 && transfer_bytes != expected_transfer_bytes {
        t3k_warn!(
            "[WARN] ResilientModelDownloader 检测到传输截断: got={}, expected={}, mirror={}",
            transfer_bytes,
            expected_transfer_bytes,
            host_utf8
        );
        return SingleAttemptResult {
            status: SingleAttemptStatus::RetryNextMirror,
            final_part_bytes: file_written_total,
            made_progress: transfer_bytes > 0,
            error: format!("truncated transfer from {host_utf8}"),
        };
    }

    on_progress(&DownloadProgress {
        file_bytes_downloaded: file_written_total,
        file_total_bytes: file_written_total,
        delta_bytes: 0,
        speed_bytes_per_sec: smoothed_speed_bps,
        active_mirror_host: host_utf8,
        mirror_index,
        mirror_total,
        phase: "downloading".to_string(),
    });

    SingleAttemptResult {
        status: SingleAttemptStatus::Completed,
        final_part_bytes: file_written_total,
        made_progress: transfer_bytes > 0,
        error: String::new(),
    }
}

/// 下载目标文件到 `part_file_path`（双区域 3s 竞速选路 + HTTP Range 断点续传 + 8s/12s 看门狗 + 句柄级取消）。
pub fn download_to_part_file<F>(
    mirrors: &[MirrorEndpoint],
    part_file_path: &Path,
    options: &ResilientDownloadOptions,
    cancel_token: Option<&Arc<DownloadCancelToken>>,
    mut on_progress: F,
) -> DownloadOutcome
where
    F: FnMut(&DownloadProgress),
{
    let mut outcome = DownloadOutcome::default();
    if mirrors.is_empty() {
        outcome.error = "no mirror endpoints configured".to_string();
        return outcome;
    }
    if cancel_token.is_some_and(|t| t.is_cancelled()) {
        outcome.cancelled = true;
        outcome.error = "cancelled".to_string();
        return outcome;
    }

    let mut preferred = session_preferred_region();
    if options.enable_region_race && preferred == MirrorRegion::Auto {
        let has_china = mirrors.iter().any(|m| m.region == MirrorRegion::China);
        let has_global = mirrors.iter().any(|m| m.region == MirrorRegion::Global);
        if has_china && has_global {
            on_progress(&DownloadProgress {
                file_total_bytes: options.expected_file_bytes,
                mirror_total: mirrors.len() as i64,
                phase: "probing".to_string(),
                ..Default::default()
            });
            preferred = race_mirror_regions(mirrors, options, cancel_token);
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                outcome.cancelled = true;
                outcome.error = "cancelled".to_string();
                return outcome;
            }
        }
    }

    let ordered = order_mirrors_by_region_preference(mirrors, preferred);
    let mirror_total = ordered.len() as i64;
    let max_rounds = options.max_resume_rounds.max(1);

    let mut last_error = String::new();
    for round in 0..max_rounds {
        let mut round_made_progress = false;

        for (i, ep) in ordered.iter().enumerate() {
            if cancel_token.is_some_and(|t| t.is_cancelled()) {
                outcome.cancelled = true;
                outcome.error = "cancelled".to_string();
                return outcome;
            }

            let host_utf8 = extract_url_host(&ep.url);
            if i > 0 || round > 0 {
                let cur_part = fs::metadata(part_file_path)
                    .ok()
                    .filter(|m| m.is_file())
                    .map(|m| m.len())
                    .unwrap_or(0);
                on_progress(&DownloadProgress {
                    file_bytes_downloaded: cur_part,
                    file_total_bytes: options.expected_file_bytes.max(cur_part),
                    active_mirror_host: host_utf8.clone(),
                    mirror_index: (i + 1) as i64,
                    mirror_total,
                    phase: "switching".to_string(),
                    ..Default::default()
                });
            }

            let mut attempt = attempt_download_from_mirror(
                ep,
                (i + 1) as i64,
                mirror_total,
                part_file_path,
                options,
                cancel_token,
                &mut on_progress,
            );

            if attempt.status == SingleAttemptStatus::RangeResetNeeded {
                let _ = fs::remove_file(part_file_path);
                attempt = attempt_download_from_mirror(
                    ep,
                    (i + 1) as i64,
                    mirror_total,
                    part_file_path,
                    options,
                    cancel_token,
                    &mut on_progress,
                );
            }

            match attempt.status {
                SingleAttemptStatus::Completed => {
                    if ep.region != MirrorRegion::Auto {
                        set_session_preferred_region(ep.region);
                    }
                    outcome.success = true;
                    outcome.bytes_written = attempt.final_part_bytes;
                    outcome.active_mirror_host = host_utf8;
                    return outcome;
                }
                SingleAttemptStatus::Cancelled => {
                    outcome.cancelled = true;
                    outcome.error = "cancelled".to_string();
                    return outcome;
                }
                SingleAttemptStatus::RetryNextMirror | SingleAttemptStatus::RangeResetNeeded => {
                    if attempt.made_progress {
                        round_made_progress = true;
                    }
                    last_error = attempt.error;
                    t3k_warn!(
                        "[WARN] ResilientModelDownloader 镜像 {}/{} ({}) 失败: {}",
                        i + 1,
                        ordered.len(),
                        host_utf8,
                        last_error
                    );
                }
            }
        }

        if !round_made_progress {
            break;
        }
    }

    outcome.success = false;
    outcome.error = if last_error.is_empty() {
        "all download mirrors failed".to_string()
    } else {
        last_error
    };
    outcome
}

/// 原子将校验完成的 `.part` 文件替换为最终目标路径。
pub fn atomic_move_part_to_dest(part_path: &Path, dest_path: &Path) -> Result<(), String> {
    if let Some(parent) = dest_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn MoveFileExW(
                lp_existing_file_name: *const u16,
                lp_new_file_name: *const u16,
                dw_flags: u32,
            ) -> i32;
        }
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        let to_w = |p: &Path| -> Vec<u16> {
            OsStr::new(p)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let src_w = to_w(part_path);
        let dst_w = to_w(dest_path);
        if unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } != 0
        {
            return Ok(());
        }
    }
    let _ = fs::remove_file(dest_path);
    fs::rename(part_path, dest_path).map_err(|e| format!("atomic move failed: {e}"))
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use super::*;

    #[test]
    fn parse_content_range_validates_offset_and_total() {
        assert_eq!(
            parse_content_range_header("bytes 4194304-13488747/13488748", 4194304),
            Some(Some(13488748))
        );
        assert_eq!(
            parse_content_range_header("BYTES 100-199/*", 100),
            Some(None)
        );
        assert_eq!(
            parse_content_range_header("bytes 0-99/100", 50),
            None
        );
        assert_eq!(
            parse_content_range_header("bytes 50-100/100", 50),
            None
        );
    }

    #[test]
    fn watchdog_respects_stall_low_speed_and_tail_exemption() {
        let opts = ResilientDownloadOptions::default();
        assert_eq!(
            evaluate_watchdog(8_000, 0, 100_000.0, 2_000_000, &opts),
            WatchdogDecision::StallTimeout
        );
        assert_eq!(
            evaluate_watchdog(0, 12_000, 10_000.0, 2_000_000, &opts),
            WatchdogDecision::LowSpeedTimeout
        );
        // 剩余 <= 512KB 时豁免收尾低速误判
        assert_eq!(
            evaluate_watchdog(0, 15_000, 1_000.0, 256 * 1024, &opts),
            WatchdogDecision::Continue
        );
    }

    #[test]
    fn order_mirrors_prioritizes_preferred_region_without_dropping_fallback() {
        let mirrors = vec![
            MirrorEndpoint::new("https://cn1.example/a", MirrorRegion::China, "cn1"),
            MirrorEndpoint::new("https://gl1.example/a", MirrorRegion::Global, "gl1"),
            MirrorEndpoint::new("https://cn2.example/a", MirrorRegion::China, "cn2"),
        ];
        let ordered = order_mirrors_by_region_preference(&mirrors, MirrorRegion::Global);
        assert_eq!(ordered.len(), 3);
        assert_eq!(ordered[0].label, "gl1");
        assert_eq!(ordered[1].label, "cn1");
        assert_eq!(ordered[2].label, "cn2");
    }

    #[test]
    fn resilient_downloader_resumes_via_http_range_and_rejects_html_hijack() {
        let full_payload: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
        let payload_srv = full_payload.clone();
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();

        let srv = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req_buf = [0u8; 2048];
                let n = stream.read(&mut req_buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                if req.contains("GET /hijack") {
                    let body = b"<html><body>Captive Portal</body></html>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.write_all(body).unwrap();
                } else if req.contains("Range: bytes=1024-") {
                    let tail = &payload_srv[1024..];
                    let resp = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nContent-Range: bytes 1024-{}/{}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        payload_srv.len() - 1,
                        payload_srv.len(),
                        tail.len()
                    );
                    stream.write_all(resp.as_bytes()).unwrap();
                    stream.write_all(tail).unwrap();
                }
            }
        });

        let part = std::env::temp_dir().join(format!("t3k_resilient_resume_{}.part", std::process::id()));
        fs::write(&part, &full_payload[..1024]).unwrap();

        let mirrors = vec![
            MirrorEndpoint::new(format!("http://{addr}/hijack"), MirrorRegion::Auto, "hijack"),
            MirrorEndpoint::new(format!("http://{addr}/model.onnx"), MirrorRegion::Auto, "good"),
        ];
        let opts = ResilientDownloadOptions {
            enable_region_race: false,
            enable_range_resume: true,
            allow_loopback_http: true,
            ..Default::default()
        };
        let cancel = DownloadCancelToken::new();
        let outcome = download_to_part_file(&mirrors, &part, &opts, Some(&cancel), |_| {});
        assert!(outcome.success, "outcome failed: {}", outcome.error);
        assert_eq!(outcome.bytes_written, full_payload.len() as u64);
        assert_eq!(fs::read(&part).unwrap(), full_payload);
        let _ = fs::remove_file(&part);
        srv.join().unwrap();
    }
}
