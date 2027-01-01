//! 反馈联网提交（PoW + 中继 POST + 脱敏 ZIP + 截图附件）、历史状态双保险联网刷新与多模态附件/CF_HDROP 路由 (`feedback_ops.rs`)。
//!
//! 1:1 对齐 `main:src/core/diagnostics/FeedbackMediaRpc.h`、`FeedbackDiagnosticService.cpp` 与 `FeedbackHistoryStore.cpp`。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_diagnostics::{
    DEFAULT_FEEDBACK_RELAY_ENDPOINT, DEFAULT_POW_LEADING_ZERO_HEX, FeedbackHistoryStore,
    FeedbackSubmissionInput, RemoteFeedbackStatusUpdate, ZipEntry, build_diagnostic_preview,
    build_gateway_status_url, extract_issue_number, is_gateway_snapshot_stale_for_forced_refresh,
    normalize_feedback_type, redact_sensitive_text, solve_pow_challenge, write_zip_file,
};
use t3k_extension_sdk::RpcError;
use t3k_logging::{t3k_info, t3k_warn};

use crate::compliance_guard::ComplianceGuard;
use crate::composition::HostCompositionRoot;
use crate::http_client::{HttpRequestOptions, http_request_with_options};
use crate::input_exec::encode_base64_bytes;
use crate::managed_registry::WorkerMode;

use super::{check_airgap, dispatch_p4_worker_job, open_folder_or_select, open_whitelisted_url};

const DEFAULT_STATUS_ENDPOINT: &str = "https://api.tools3000.org/v1/feedback/status";
const MAX_MEDIA_ATTACHMENTS: usize = 5;
const MAX_ATTACHMENT_BYTES: usize = 5 * 1024 * 1024;
const MAX_RELAY_SHOTS_CHARS: usize = 11 * 1024 * 1024 + 512 * 1024;
const ALLOWED_EXTERNAL_PREFIXES: &[&str] = &[
    "https://github.com/yuan278501381/tools3000/",
    "https://api.tools3000.org/v1/feedback/",
];

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_utc_iso8601(unix_secs: i64) -> String {
    let days = unix_secs.div_euclid(86_400);
    let rem = unix_secs.rem_euclid(86_400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    format!("{year:04}-{m:02}-{d:02}T{hh:02}:{mm:02}:{ss:02}Z")
}

/// 通过文件头魔数严格识别受支持的图片/媒体 MIME 与类别（防止伪装扩展名）。
pub(crate) fn sniff_media_magic(bytes: &[u8]) -> Option<(&'static str, &'static str, &'static str)> {
    if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(("image/png", "image", "png"));
    }
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("image/jpeg", "image", "jpg"));
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("image/webp", "image", "webp"));
    }
    if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        return Some(("image/gif", "image", "gif"));
    }
    if bytes.len() >= 2 && &bytes[0..2] == b"BM" {
        return Some(("image/bmp", "image", "bmp"));
    }
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        return Some(("video/mp4", "video", "mp4"));
    }
    if bytes.len() >= 4 && bytes[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        return Some(("video/webm", "video", "webm"));
    }
    None
}

fn read_tail_utf8_lines(path: &Path, max_lines: usize, max_bytes: usize) -> String {
    let Ok(bytes) = fs::read(path) else {
        return String::new();
    };
    let slice = if bytes.len() > max_bytes {
        &bytes[bytes.len() - max_bytes..]
    } else {
        &bytes[..]
    };
    let text = String::from_utf8_lossy(slice);
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max_lines {
        text.into_owned()
    } else {
        lines[lines.len() - max_lines..].join("\n")
    }
}

fn read_latest_crash_excerpt(data_dir: &Path) -> String {
    let crash_dir = data_dir.join("crashes");
    let Ok(rd) = fs::read_dir(&crash_dir) else {
        return String::new();
    };
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for ent in rd.flatten() {
        let p = ent.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "txt" | "log" | "json") {
            continue;
        }
        let mtime = ent
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .unwrap_or(UNIX_EPOCH);
        if best.as_ref().is_none_or(|(bt, _)| mtime > *bt) {
            best = Some((mtime, p));
        }
    }
    best.map(|(_, p)| read_tail_utf8_lines(&p, 120, 48 * 1024))
        .unwrap_or_default()
}

fn decode_data_uri_bytes(uri: &str) -> Option<Vec<u8>> {
    let (_, b64) = uri.trim().split_once(";base64,")?;
    let mut out = Vec::with_capacity(b64.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in b64.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b' ' | b'\r' | b'\n' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// 构造注入 `DiagnosticsService::set_relay_submitter` 的真实 WinHTTP 反馈中继提交回调。
pub(crate) fn build_feedback_relay_submitter(
    cfg: Arc<ConfigStore>,
    comp: Arc<ComplianceGuard>,
) -> t3k_diagnostics::module::FeedbackRelaySubmitter {
    Arc::new(move |req: &t3k_diagnostics::module::FeedbackRelayRequest| {
        if comp.is_airgap_mode_enabled(&cfg) {
            return Ok(t3k_diagnostics::module::FeedbackRelayResponse {
                ok: false,
                status_code: 0,
                error_message: "E_AIRGAP_BLOCKED".to_string(),
                ..Default::default()
            });
        }
        let endpoint = req.endpoint.trim();
        let low = endpoint.to_ascii_lowercase();
        let is_loopback_http = low.starts_with("http://127.0.0.1:")
            || low.starts_with("http://localhost:")
            || low.starts_with("http://[::1]:");
        if !(low.starts_with("https://") || is_loopback_http) {
            return Ok(t3k_diagnostics::module::FeedbackRelayResponse {
                ok: false,
                status_code: 0,
                error_message: "invalid_relay_endpoint".to_string(),
                ..Default::default()
            });
        }

        let opts = HttpRequestOptions {
            timeout_ms: 20_000,
            user_agent: Some("Tools3000/1.7 (FeedbackRelay)".to_string()),
            proxy_url: cfg
                .get_value("/network/proxyUrl")
                .and_then(|v| {
                    v.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                }),
            ..Default::default()
        };
        let resp = http_request_with_options(
            "POST",
            endpoint,
            &[
                ("Content-Type", "application/json; charset=utf-8"),
                ("X-Tools3000-Pow-Challenge", req.pow_challenge.as_str()),
                ("X-Tools3000-Pow-Nonce", req.pow_nonce.as_str()),
            ],
            Some(req.payload_json.as_bytes()),
            &opts,
        )
        .map_err(|e| format!("relay_network_error: {e}"))?;

        if !(200..300).contains(&resp.status_code) {
            let err_body = String::from_utf8_lossy(&resp.body);
            t3k_warn!(
                "[WARN] 反馈中继提交返回 HTTP {}: {}",
                resp.status_code,
                err_body.chars().take(160).collect::<String>()
            );
            return Ok(t3k_diagnostics::module::FeedbackRelayResponse {
                ok: false,
                status_code: resp.status_code,
                error_message: format!("relay_http_{}", resp.status_code),
                ..Default::default()
            });
        }

        let mut tracking_id = String::new();
        let mut issue_url = String::new();
        let mut issue_number = 0i32;
        if let Ok(parsed) = serde_json::from_slice::<Value>(&resp.body) {
            tracking_id = parsed
                .get("trackingId")
                .or_else(|| parsed.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if let Some(u) = parsed.get("issueUrl").and_then(Value::as_str) {
                issue_url = u.trim().to_string();
            }
            let explicit_num = parsed
                .get("issueNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            issue_number = extract_issue_number(explicit_num, &tracking_id, &issue_url);
            if issue_number > 0 && tracking_id.is_empty() {
                tracking_id = format!("#{issue_number}");
            }
        }
        // Bug 类反馈成功提交后记录 `/feedback/lastBugSubmitUnix`（供 StarPrompt 抑制窗口读取）
        if let Ok(req_doc) = serde_json::from_str::<Value>(&req.payload_json)
            && req_doc
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("bug"))
        {
            let _ = cfg.set_value("/feedback/lastBugSubmitUnix", json!(unix_now_secs()));
        }
        t3k_info!(
            "[OK] 反馈中继提交成功: status={}, issue={}, tracking={}",
            resp.status_code,
            issue_number,
            tracking_id
        );
        Ok(t3k_diagnostics::module::FeedbackRelayResponse {
            ok: true,
            status_code: resp.status_code,
            issue_number,
            tracking_id,
            issue_url,
            error_message: String::new(),
        })
    })
}

/// 执行真实反馈提交（中继 POST + PoW + 脱敏 ZIP + 截图附件 + 写 `FeedbackHistoryStore` 与 `/feedback/lastBugSubmitUnix`）。
#[allow(dead_code)]
pub(crate) fn execute_feedback_submit_online(
    cfg: &ConfigStore,
    comp: &ComplianceGuard,
    data_dir: &Path,
    payload: &Value,
) -> Result<Value, RpcError> {
    let feedback_type = normalize_feedback_type(
        payload
            .get("feedbackType")
            .or_else(|| payload.get("type"))
            .and_then(Value::as_str)
            .unwrap_or("bug"),
    );
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let description = payload
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let steps = payload
        .get("stepsToReproduce")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let contact = payload
        .get("contact")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let include_logs = payload
        .get("includeLogs")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let submit_channel = payload
        .get("submitChannel")
        .and_then(Value::as_str)
        .unwrap_or("relay")
        .trim()
        .to_ascii_lowercase();

    let logs_dir = data_dir.join("logs");
    let main_log = if include_logs {
        let mut s = read_tail_utf8_lines(&logs_dir.join("tools3000.log"), 300, 96 * 1024);
        if s.is_empty() {
            s = read_tail_utf8_lines(&logs_dir.join("Tools3000.log"), 300, 96 * 1024);
        }
        s
    } else {
        String::new()
    };
    let service_log = if include_logs {
        read_tail_utf8_lines(&logs_dir.join("Tools3000_Service.log"), 200, 64 * 1024)
    } else {
        String::new()
    };
    let wk_log = if include_logs {
        let raw = read_tail_utf8_lines(&logs_dir.join("window_kit.log"), 120, 48 * 1024);
        redact_sensitive_text(&raw).redacted_text
    } else {
        String::new()
    };
    let latest_crash = if include_logs {
        let raw = read_latest_crash_excerpt(data_dir);
        redact_sensitive_text(&raw).redacted_text
    } else {
        String::new()
    };

    let input = FeedbackSubmissionInput {
        feedback_type: feedback_type.to_string(),
        title: title.clone(),
        description: description.clone(),
        steps_to_reproduce: steps.clone(),
        contact: contact.clone(),
        include_logs,
        submit_channel: submit_channel.clone(),
        main_log_excerpt: main_log,
        service_log_excerpt: service_log,
        window_kit_log_excerpt: wk_log.clone(),
        latest_crash_excerpt: latest_crash.clone(),
        data_dir: Some(data_dir.to_path_buf()),
        ..Default::default()
    };

    let configured_relay: String = cfg.get_or("/feedback/relayEndpoint", String::new());
    let preview = build_diagnostic_preview(&input, Some(&configured_relay));

    // 收集前端传入的多模态附件 (`attachments` / `screenshots` / `screenshotDataUri`)
    let mut relay_shots: Vec<Value> = Vec::new();
    let mut zip_shot_entries: Vec<(String, Vec<u8>)> = Vec::new();
    let mut relay_chars = 0usize;
    let att_arr = payload
        .get("attachments")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .or_else(|| payload.get("screenshots").and_then(Value::as_array));
    if let Some(arr) = att_arr {
        for (idx, item) in arr.iter().take(MAX_MEDIA_ATTACHMENTS).enumerate() {
            let Some(uri) = item.get("dataUri").and_then(Value::as_str) else {
                continue;
            };
            let Some(raw) = decode_data_uri_bytes(uri) else {
                continue;
            };
            if raw.len() > MAX_ATTACHMENT_BYTES {
                continue;
            }
            let Some((_, kind_default, ext)) = sniff_media_magic(&raw) else {
                continue;
            };
            let zip_name = format!("attachment_{}.{ext}", idx + 1);
            let orig_name = item
                .get("name")
                .or_else(|| item.get("fileName"))
                .and_then(Value::as_str)
                .unwrap_or(&zip_name);
            let kind = item
                .get("kind")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(kind_default);
            if relay_chars + uri.len() <= MAX_RELAY_SHOTS_CHARS {
                relay_chars += uri.len();
                relay_shots.push(json!({
                    "name": zip_name,
                    "originalName": redact_sensitive_text(orig_name).redacted_text,
                    "kind": kind,
                    "size": raw.len(),
                    "dataUri": uri,
                }));
            }
            zip_shot_entries.push((zip_name, raw));
        }
    }
    let legacy_single_uri = payload
        .get("screenshotDataUri")
        .and_then(Value::as_str)
        .filter(|s| relay_shots.is_empty() && !s.is_empty() && s.len() <= 4 * 1024 * 1024)
        .unwrap_or("")
        .to_string();

    // 生成本地脱敏诊断 ZIP（含日志 + 附件）
    let diag_dir = data_dir.join("diagnostics");
    let _ = fs::create_dir_all(&diag_dir);
    let now_sec = unix_now_secs();
    let exported_zip_path = payload
        .get("outputZipPath")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| diag_dir.join(format!("tools3000_feedback_{now_sec}.zip")));
    let mut zip_entries = vec![
        ZipEntry::deflate_utf8("report.md", &preview.markdown_report),
        ZipEntry::deflate_utf8(
            "environment.json",
            serde_json::to_string_pretty(&preview.environment).unwrap_or_else(|_| "{}".to_string()),
        ),
    ];
    if !preview.redacted_main_log.is_empty() {
        zip_entries.push(ZipEntry::deflate_utf8(
            "tools3000_redacted.log",
            &preview.redacted_main_log,
        ));
    }
    if !preview.redacted_service_log.is_empty() {
        zip_entries.push(ZipEntry::deflate_utf8(
            "service_redacted.log",
            &preview.redacted_service_log,
        ));
    }
    if !wk_log.is_empty() {
        zip_entries.push(ZipEntry::deflate_utf8("window_kit_redacted.log", &wk_log));
    }
    if !latest_crash.is_empty() {
        zip_entries.push(ZipEntry::deflate_utf8("latest_crash_redacted.log", &latest_crash));
    }
    for (name, bytes) in zip_shot_entries {
        zip_entries.push(ZipEntry::store_bytes(name, bytes));
    }
    let bytes_written = write_zip_file(&exported_zip_path, &zip_entries).unwrap_or(0);

    let mut mode = "github_direct".to_string();
    let mut relay_fallback_reason = String::new();
    let mut tracking_id = String::new();
    let mut issue_number = 0i32;
    let mut issue_url = preview.github_issue_url.clone();
    let mut ok = true;
    let mut error_message = String::new();

    if submit_channel == "relay" {
        if comp.is_airgap_mode_enabled(cfg) {
            relay_fallback_reason = "airgap_blocked".to_string();
            error_message = "E_AIRGAP_BLOCKED".to_string();
        } else if !preview.relay_configured {
            relay_fallback_reason = "relay_not_configured".to_string();
        } else {
            let endpoint = if preview.relay_endpoint.is_empty() {
                DEFAULT_FEEDBACK_RELAY_ENDPOINT.to_string()
            } else {
                preview.relay_endpoint.clone()
            };
            let challenge = format!("t3k-{now_sec}");
            let pow_sol = solve_pow_challenge(&challenge, DEFAULT_POW_LEADING_ZERO_HEX);
            if let Some(sol) = pow_sol {
                let relay_body = json!({
                    "type": feedback_type,
                    "title": title,
                    "description": redact_sensitive_text(&description).redacted_text,
                    "stepsToReproduce": redact_sensitive_text(&steps).redacted_text,
                    "contact": contact,
                    "environment": preview.environment,
                    "redactedMainLog": if include_logs { &preview.redacted_main_log } else { "" },
                    "redactedServiceLog": if include_logs { &preview.redacted_service_log } else { "" },
                    "redactedWindowKitLog": if include_logs { &wk_log } else { "" },
                    "redactedLatestCrash": if include_logs { &latest_crash } else { "" },
                    "screenshotDataUri": legacy_single_uri,
                    "screenshots": relay_shots,
                })
                .to_string();

                let opts = HttpRequestOptions {
                    timeout_ms: 20_000,
                    user_agent: Some("Tools3000/1.7 (FeedbackRelay)".to_string()),
                    proxy_url: cfg
                        .get_value("/network/proxyUrl")
                        .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)),
                    ..Default::default()
                };
                match http_request_with_options(
                    "POST",
                    &endpoint,
                    &[
                        ("Content-Type", "application/json; charset=utf-8"),
                        ("X-Tools3000-Pow-Challenge", &challenge),
                        ("X-Tools3000-Pow-Nonce", &sol.nonce),
                    ],
                    Some(relay_body.as_bytes()),
                    &opts,
                ) {
                    Ok(resp) if (200..300).contains(&resp.status_code) => {
                        mode = "relay_submitted".to_string();
                        if let Ok(parsed) = serde_json::from_slice::<Value>(&resp.body) {
                            tracking_id = parsed
                                .get("trackingId")
                                .or_else(|| parsed.get("id"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let explicit_num = parsed
                                .get("issueNumber")
                                .and_then(Value::as_i64)
                                .unwrap_or(0) as i32;
                            if let Some(u) = parsed.get("issueUrl").and_then(Value::as_str)
                                && !u.trim().is_empty()
                            {
                                issue_url = u.trim().to_string();
                            }
                            issue_number =
                                extract_issue_number(explicit_num, &tracking_id, &issue_url);
                            if issue_number > 0 && tracking_id.is_empty() {
                                tracking_id = format!("#{issue_number}");
                            }
                        }
                        t3k_info!(
                            "[OK] 反馈已通过中继提交成功: issue={}, tracking={}",
                            issue_number,
                            tracking_id
                        );
                    }
                    Ok(resp) => {
                        relay_fallback_reason = format!("relay_http_{}", resp.status_code);
                        error_message = relay_fallback_reason.clone();
                        t3k_warn!("[WARN] 反馈中继返回 HTTP {}，自动回退 GitHub 直连", resp.status_code);
                    }
                    Err(err) => {
                        relay_fallback_reason = format!("relay_network_error: {err}");
                        error_message = relay_fallback_reason.clone();
                        t3k_warn!("[WARN] 反馈中继网络失败 ({err})，自动回退 GitHub 直连");
                    }
                }
            } else {
                relay_fallback_reason = "pow_exhausted".to_string();
                error_message = "pow_exhausted".to_string();
            }
        }
    }

    // 写入本地 FeedbackHistoryStore 与 /feedback/lastBugSubmitUnix
    if issue_number > 0 {
        let history = FeedbackHistoryStore::with_file(data_dir.join("feedback_history.json"));
        let _ = history.record_submitted(
            issue_number,
            &tracking_id,
            &issue_url,
            &title,
            feedback_type,
            &format_utc_iso8601(now_sec),
        );
    }
    if ok && feedback_type == "bug" {
        let _ = cfg.set_value("/feedback/lastBugSubmitUnix", json!(now_sec));
    }
    if mode != "relay_submitted" && submit_channel == "relay" && !relay_fallback_reason.is_empty() {
        // 保留回退模式供前端引导 GitHub 直提并复制诊断包
        ok = true;
    }

    Ok(json!({
        "ok": ok,
        "mode": mode,
        "requestedChannel": submit_channel,
        "relayFallbackReason": relay_fallback_reason,
        "bundleRequired": mode != "relay_submitted" && include_logs,
        "trackingId": tracking_id,
        "issueNumber": issue_number,
        "issueUrl": issue_url,
        "exportedBundlePath": exported_zip_path.display().to_string(),
        "bytesWritten": bytes_written,
        "copiedToClipboard": false,
        "markdownReport": preview.markdown_report,
        "errorMessage": error_message,
        "totalRedactions": preview.total_redactions,
    }))
}

fn resolve_status_endpoint(cfg: &ConfigStore) -> Option<String> {
    let raw: String = cfg.get_or("/feedback/relayEndpoint", String::new());
    let trimmed = raw.trim();
    let low = trimmed.to_ascii_lowercase();
    if low == "disabled" || low == "none" {
        return None;
    }
    if trimmed.is_empty() {
        return Some(DEFAULT_STATUS_ENDPOINT.to_string());
    }
    if !low.starts_with("https://") {
        return None;
    }
    if trimmed.ends_with("/v1/feedback") {
        Some(format!("{trimmed}/status"))
    } else {
        Some(DEFAULT_STATUS_ENDPOINT.to_string())
    }
}

fn parse_gateway_status_updates(
    body: &str,
    force: bool,
    now_sec: i64,
) -> Option<(HashMap<i32, RemoteFeedbackStatusUpdate>, String)> {
    let doc = serde_json::from_str::<Value>(body).ok()?;
    let checked_at = doc
        .get("checkedAt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if force && !checked_at.is_empty() && is_gateway_snapshot_stale_for_forced_refresh(&checked_at, now_sec) {
        return None;
    }
    let items_arr = doc
        .get("items")
        .or_else(|| doc.get("issues"))
        .and_then(Value::as_array)?;
    let mut updates = HashMap::new();
    for item in items_arr {
        let num = item
            .get("issueNumber")
            .or_else(|| item.get("number"))
            .and_then(Value::as_i64)
            .unwrap_or(0) as i32;
        if num <= 0 {
            continue;
        }
        updates.insert(
            num,
            RemoteFeedbackStatusUpdate {
                issue_number: num,
                state: item
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("open")
                    .to_string(),
                state_reason: item
                    .get("stateReason")
                    .or_else(|| item.get("state_reason"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                title: item
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                issue_url: item
                    .get("issueUrl")
                    .or_else(|| item.get("html_url"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                comments_count: item
                    .get("commentsCount")
                    .or_else(|| item.get("comments"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0) as i32,
                updated_at: item
                    .get("updatedAt")
                    .or_else(|| item.get("updated_at"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_author: item
                    .get("latestReplyAuthor")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_is_maintainer: item
                    .get("latestReplyIsMaintainer")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                latest_reply_body: item
                    .get("latestReplyBody")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_at: item
                    .get("latestReplyAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            },
        );
    }
    Some((
        updates,
        if checked_at.is_empty() {
            format_utc_iso8601(now_sec)
        } else {
            checked_at
        },
    ))
}

fn fetch_status_via_github_api(
    issue_numbers: &[i32],
    opts: &HttpRequestOptions,
) -> Option<HashMap<i32, RemoteFeedbackStatusUpdate>> {
    let mut updates = HashMap::new();
    for &num in issue_numbers.iter().take(6) {
        let url = format!("https://api.github.com/repos/yuan278501381/Tools3000/issues/{num}");
        let Ok(resp) = http_request_with_options(
            "GET",
            &url,
            &[
                ("Accept", "application/vnd.github+json"),
                ("X-GitHub-Api-Version", "2022-11-28"),
            ],
            None,
            opts,
        ) else {
            continue;
        };
        if !(200..300).contains(&resp.status_code) {
            if resp.status_code == 403 || resp.status_code == 429 {
                break;
            }
            continue;
        }
        let Ok(issue) = serde_json::from_slice::<Value>(&resp.body) else {
            continue;
        };
        if issue.get("pull_request").is_some() {
            continue;
        }
        let comments_count = issue.get("comments").and_then(Value::as_i64).unwrap_or(0) as i32;
        let mut latest_author = String::new();
        let mut latest_is_maint = false;
        let mut latest_body = String::new();
        let mut latest_at = String::new();

        if comments_count > 0 {
            let last_page = ((comments_count + 29) / 30).max(1);
            let c_url = format!("{url}/comments?per_page=30&page={last_page}");
            if let Ok(cr) = http_request_with_options(
                "GET",
                &c_url,
                &[
                    ("Accept", "application/vnd.github+json"),
                    ("X-GitHub-Api-Version", "2022-11-28"),
                ],
                None,
                opts,
            ) && (200..300).contains(&cr.status_code)
                && let Ok(Value::Array(comments)) = serde_json::from_slice::<Value>(&cr.body)
            {
                for c in comments.iter().rev() {
                    let user_login = c
                        .pointer("/user/login")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let user_type = c
                        .pointer("/user/type")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if user_type.eq_ignore_ascii_case("bot") || user_login.ends_with("[bot]") {
                        continue;
                    }
                    let body_txt = c
                        .get("body")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim();
                    if body_txt.is_empty() {
                        continue;
                    }
                    let assoc = c
                        .get("author_association")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let is_maint = matches!(assoc, "OWNER" | "MEMBER" | "COLLABORATOR")
                        || user_login.eq_ignore_ascii_case("yuan278501381");
                    let ts = c
                        .get("updated_at")
                        .or_else(|| c.get("created_at"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    if latest_body.is_empty() || is_maint {
                        latest_author = user_login.to_string();
                        latest_is_maint = is_maint;
                        latest_body = body_txt.chars().take(240).collect();
                        latest_at = ts;
                        if is_maint {
                            break;
                        }
                    }
                }
            }
        }

        updates.insert(
            num,
            RemoteFeedbackStatusUpdate {
                issue_number: num,
                state: issue
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("open")
                    .to_string(),
                state_reason: issue
                    .get("state_reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                title: issue
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                issue_url: issue
                    .get("html_url")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                comments_count,
                updated_at: issue
                    .get("updated_at")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_author: latest_author,
                latest_reply_is_maintainer: latest_is_maint,
                latest_reply_body: latest_body,
                latest_reply_at: latest_at,
            },
        );
    }
    if updates.is_empty() {
        None
    } else {
        Some(updates)
    }
}

/// 注册全部 `feedback.*` 宿主增强路由（`copyBundleFiles`/`openExternalUrl`/`pickImageFiles`/`pickMediaFiles`/`readClipboardImage`/`refreshHistory`/`revealBundle`）。
pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // 1. feedback.copyBundleFiles -> 写 Windows CF_HDROP 文件列表（同时支持 bundlePath / screenshotPath / path）
    let comp_fc = root.compliance();
    let coord_fc = root.coordinator();
    root.register_host_fn("feedback.copyBundleFiles", move |req| {
        let mut files: Vec<String> = Vec::new();
        for key in ["bundlePath", "screenshotPath", "path"] {
            if let Some(s) = req
                .payload
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                && Path::new(s).exists()
            {
                files.push(s.to_string());
            }
        }
        if let Some(arr) = req.payload.get("screenshotPaths").and_then(Value::as_array) {
            for v in arr.iter().take(MAX_MEDIA_ATTACHMENTS) {
                if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty())
                    && Path::new(s).exists()
                {
                    files.push(s.to_string());
                }
            }
        }
        if files.is_empty() {
            return Ok(json!({ "success": false }));
        }
        let ok = crate::clipboard_win32::write_files_to_os_clipboard(
            coord_fc.clipboard_mgr(),
            &files,
        );
        comp_fc.record_audit("feedback.copyBundleFiles", files.join(";"), if ok { "ok" } else { "failed" }, "L0");
        Ok(json!({ "success": ok, "count": files.len(), "format": "CF_HDROP" }))
    })?;

    // 2. feedback.openExternalUrl -> 严格限制官方域名白名单 + 附带 bundlePath 时自动 CF_HDROP 复制
    let comp_fu = root.compliance();
    let cfg_fu = root.config();
    let coord_fu = root.coordinator();
    root.register_host_fn("feedback.openExternalUrl", move |req| {
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'url'"))?;
        let low = url.to_ascii_lowercase();
        if !ALLOWED_EXTERNAL_PREFIXES.iter().any(|p| low.starts_with(p)) {
            comp_fu.record_audit("feedback.openExternalUrl", url, "UNTRUSTED_URL", "L2");
            return Ok(json!({ "success": false, "error": "untrusted_url" }));
        }
        check_airgap(&comp_fu, &cfg_fu, "feedback.openExternalUrl", url)?;
        if let Some(bundle_path) = req
            .payload
            .get("bundlePath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && Path::new(bundle_path).exists()
        {
            let _ = crate::clipboard_win32::write_files_to_os_clipboard(
                coord_fu.clipboard_mgr(),
                &[bundle_path.to_string()],
            );
        }
        open_whitelisted_url(url)?;
        Ok(json!({ "success": true }))
    })?;

    // 3. feedback.pickImageFiles / feedback.pickMediaFiles -> 魔数校验 + 5MB 上限 + base64 dataUri
    for (method, title, pat, allow_video) in [
        (
            "feedback.pickImageFiles",
            "Select Feedback Images",
            "*.png;*.jpg;*.jpeg;*.webp;*.gif;*.bmp",
            false,
        ),
        (
            "feedback.pickMediaFiles",
            "Select Feedback Media",
            "*.png;*.jpg;*.jpeg;*.webp;*.gif;*.mp4;*.webm",
            true,
        ),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        root.register_host_fn(method, move |req| {
            let max_count = req
                .payload
                .get("maxCount")
                .and_then(Value::as_u64)
                .unwrap_or(MAX_MEDIA_ATTACHMENTS as u64)
                .clamp(1, MAX_MEDIA_ATTACHMENTS as u64) as usize;
            let max_bytes = req
                .payload
                .get("maxBytes")
                .and_then(Value::as_u64)
                .unwrap_or(MAX_ATTACHMENT_BYTES as u64)
                .clamp(64 * 1024, MAX_ATTACHMENT_BYTES as u64) as usize;

            let mut picked_paths: Vec<PathBuf> = Vec::new();
            if let Some(arr) = req.payload.get("pathsForTest").and_then(Value::as_array) {
                for v in arr {
                    if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        picked_paths.push(PathBuf::from(s));
                    }
                }
            } else {
                let mut job = json!({
                    "mode": "open_files",
                    "title": title,
                    "filters": [{ "label": "Attachments", "pattern": pat }],
                });
                if let Some(p) = req.payload.get("autoSelectPathForTest") {
                    job["autoSelectPathForTest"] = p.clone();
                }
                let dlg = dispatch_p4_worker_job(&reg, &dir, WorkerMode::ShellDialog, job);
                let cancelled = dlg.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
                if let Some(arr) = dlg.get("paths").and_then(Value::as_array) {
                    for v in arr {
                        if let Some(s) = v.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                            picked_paths.push(PathBuf::from(s));
                        }
                    }
                }
                if picked_paths.is_empty()
                    && let Some(p) = dlg.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
                {
                    picked_paths.push(PathBuf::from(p));
                }
                if cancelled || picked_paths.is_empty() {
                    return Ok(json!({
                        "ok": true,
                        "cancelled": true,
                        "files": [],
                        "skippedOversized": 0,
                        "skippedUnsupported": 0,
                    }));
                }
            }

            let mut files_out: Vec<Value> = Vec::new();
            let mut skipped_oversized = 0usize;
            let mut skipped_unsupported = 0usize;
            for p in picked_paths {
                if files_out.len() >= max_count {
                    break;
                }
                let Ok(meta) = fs::metadata(&p) else {
                    skipped_unsupported += 1;
                    continue;
                };
                if !meta.is_file() || meta.len() == 0 {
                    skipped_unsupported += 1;
                    continue;
                }
                if (meta.len() as usize) > max_bytes {
                    skipped_oversized += 1;
                    continue;
                }
                let Ok(raw) = fs::read(&p) else {
                    skipped_unsupported += 1;
                    continue;
                };
                let Some((mime, kind, _)) = sniff_media_magic(&raw) else {
                    skipped_unsupported += 1;
                    continue;
                };
                if kind == "video" && !allow_video {
                    skipped_unsupported += 1;
                    continue;
                }
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("attachment")
                    .to_string();
                let data_uri = format!("data:{mime};base64,{}", encode_base64_bytes(&raw));
                files_out.push(json!({
                    "name": name,
                    "size": raw.len(),
                    "kind": kind,
                    "mimeType": mime,
                    "dataUri": data_uri,
                }));
            }
            Ok(json!({
                "ok": true,
                "cancelled": false,
                "files": files_out,
                "skippedOversized": skipped_oversized,
                "skippedUnsupported": skipped_unsupported,
            }))
        })?;
    }

    // 4. feedback.readClipboardImage -> 校验 5MB 上限 + 对齐 main:FeedbackMediaRpc.h 完整字段
    root.register_host_fn("feedback.readClipboardImage", move |_req| {
        if let Some(img) = crate::input_exec::read_clipboard_image_png() {
            let byte_size = img.png_bytes.len();
            if byte_size > MAX_ATTACHMENT_BYTES {
                return Ok(json!({
                    "ok": false,
                    "hasImage": true,
                    "tooLarge": true,
                    "dataUri": "",
                    "fileName": "clipboard.png",
                    "byteSize": byte_size,
                    "kind": "image",
                    "mimeType": "image/png",
                }));
            }
            let b64 = encode_base64_bytes(&img.png_bytes);
            let data_uri = format!("data:image/png;base64,{b64}");
            Ok(json!({
                "ok": true,
                "hasImage": true,
                "tooLarge": false,
                "width": img.width,
                "height": img.height,
                "fileName": "clipboard.png",
                "byteSize": byte_size,
                "kind": "image",
                "mimeType": "image/png",
                "dataUri": data_uri,
                "dataUrl": data_uri,
            }))
        } else {
            Ok(json!({
                "ok": false,
                "hasImage": false,
                "tooLarge": false,
                "dataUri": "",
                "fileName": "",
                "byteSize": 0,
                "kind": "image",
                "mimeType": "",
            }))
        }
    })?;

    // 5. feedback.refreshHistory -> 真实双保险联网同步（Gateway Status API + GitHub Issues API 回退）
    let cfg_fh = root.config();
    let comp_fh = root.compliance();
    let dir_fh = data_dir.clone();
    root.register_host_fn("feedback.refreshHistory", move |req| {
        let force = req
            .payload
            .get("force")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let history = FeedbackHistoryStore::with_file(dir_fh.join("feedback_history.json"));
        let local_snap = history.get_history();
        let issue_numbers: Vec<i32> = local_snap
            .items
            .iter()
            .map(|i| i.issue_number)
            .filter(|&n| n > 0)
            .collect();
        if issue_numbers.is_empty() || comp_fh.is_airgap_mode_enabled(&cfg_fh) {
            return serde_json::to_value(local_snap)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()));
        }

        let now_sec = unix_now_secs();
        let opts = HttpRequestOptions {
            timeout_ms: 8_000,
            user_agent: Some("Tools3000/1.7 (FeedbackHistorySync)".to_string()),
            proxy_url: cfg_fh
                .get_value("/network/proxyUrl")
                .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)),
            ..Default::default()
        };

        let mut synced: Option<(HashMap<i32, RemoteFeedbackStatusUpdate>, String, String)> = None;
        if let Some(status_ep) = resolve_status_endpoint(&cfg_fh) {
            let url = build_gateway_status_url(&status_ep, &issue_numbers, force);
            if !url.is_empty()
                && let Ok(resp) = http_request_with_options(
                    "GET",
                    &url,
                    &[("Accept", "application/json")],
                    None,
                    &opts,
                )
                && (200..300).contains(&resp.status_code)
                && let Ok(body_str) = String::from_utf8(resp.body)
                && let Some((updates, checked_at)) =
                    parse_gateway_status_updates(&body_str, force, now_sec)
            {
                synced = Some((updates, "gateway".to_string(), checked_at));
            }
        }

        if synced.is_none()
            && let Some(gh_updates) = fetch_status_via_github_api(&issue_numbers, &opts)
        {
            synced = Some((gh_updates, "github".to_string(), format_utc_iso8601(now_sec)));
        }

        let final_snap = match synced {
            Some((updates, source, checked_at)) => history
                .apply_remote_updates(&updates, &source, &checked_at, now_sec, force)
                .unwrap_or(local_snap),
            None => local_snap,
        };
        serde_json::to_value(final_snap)
            .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
    })?;

    // 6. feedback.revealBundle
    let dir_fb = data_dir;
    root.register_host_fn("feedback.revealBundle", move |req| {
        let target = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_fb.join("diagnostics"));
        if target.is_dir() {
            let _ = fs::create_dir_all(&target);
        }
        let _ = open_folder_or_select(&target, target.is_file());
        Ok(json!({ "success": true, "path": target.display().to_string() }))
    })?;

    Ok(())
}
