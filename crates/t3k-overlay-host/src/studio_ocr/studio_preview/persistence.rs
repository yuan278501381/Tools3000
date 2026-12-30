//! 演播室偏好持久化、49 款官方壁纸寻址与 `#556` 崩溃安全防抖恢复 (`studio_preview/persistence.rs`)。
//!
//! 职责：
//! 1. 读写 `/recording/studioExport/*`（「记住导出参数」持久化）；
//! 2. 写入 `/recording/studioMode`（「下次跳过演播室」持久化）；
//! 3. 解析 `resources/wallpapers/<filename>` 21 张官方壁纸绝对路径；
//! 4. `#556` 500ms 防抖异步原子落盘 `StudioSessionStore::save_session_to_dir` 与 P3 启动毒丸熔断自动恢复。

use std::path::{Path, PathBuf};

use serde_json::json;
use t3k_capture_record::{
    StudioExportFormat, StudioExportQuality, StudioExportResolution, StudioRecoveryGateDecision,
    StudioRecoverySession, StudioSessionStore,
};
use t3k_logging::{t3k_info, t3k_warn};

use crate::capture::live_window::prefs_io::persist_recording_config_patch;
use crate::native_win::{load_sandbox_config, query_primary_work_area};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_overlay::query_active_monitor_work_area;
use crate::overlays::toast_and_queue::global_toast_overlay;

use super::StudioPreviewWindow;

/// 解析当前命名空间沙箱的演播室崩溃恢复目录 (`<app_data>/studio_recovery`)。
pub fn resolve_default_studio_recovery_dir() -> PathBuf {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    app_dir.join("studio_recovery")
}

/// 查找 21 款官方壁纸资源路径（依次探测 exe 同级、父级、当前目录与数据目录下的 `resources/wallpapers/<file>`）。
pub fn resolve_wallpaper_file_path(filename: &str) -> Option<PathBuf> {
    let clean = filename.trim();
    if clean.is_empty() || clean.contains("..") || clean.contains('/') || clean.contains('\\') {
        return None;
    }
    let mut candidates: Vec<PathBuf> = Vec::with_capacity(6);
    if let Ok(exe) = std::env::current_exe()
        && let Some(exe_dir) = exe.parent()
    {
        candidates.push(exe_dir.join("resources").join("wallpapers").join(clean));
        if let Some(p1) = exe_dir.parent() {
            candidates.push(p1.join("resources").join("wallpapers").join(clean));
            if let Some(p2) = p1.parent() {
                candidates.push(p2.join("resources").join("wallpapers").join(clean));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("resources").join("wallpapers").join(clean));
    }
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    candidates.push(app_dir.join("resources").join("wallpapers").join(clean));

    candidates.into_iter().find(|p| p.is_file())
}

fn export_format_to_str(fmt: StudioExportFormat) -> &'static str {
    match fmt {
        StudioExportFormat::Mp4H264 => "mp4_h264",
        StudioExportFormat::Mp4Hevc => "mp4_hevc",
        StudioExportFormat::WebmVp9 => "webm_vp9",
        StudioExportFormat::GifWeChat => "gif_wechat",
        StudioExportFormat::GifHd => "gif_hd",
        StudioExportFormat::WebpAnimated => "webp_animated",
    }
}

fn export_format_from_str(raw: &str) -> Option<StudioExportFormat> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mp4_h264" | "mp4" | "h264" => Some(StudioExportFormat::Mp4H264),
        "mp4_hevc" | "hevc" | "h265" => Some(StudioExportFormat::Mp4Hevc),
        "webm_vp9" | "webm" | "vp9" => Some(StudioExportFormat::WebmVp9),
        "gif_wechat" | "gif_lite" | "wechat_gif" => Some(StudioExportFormat::GifWeChat),
        "gif_hd" | "gif" => Some(StudioExportFormat::GifHd),
        "webp_animated" | "webp" => Some(StudioExportFormat::WebpAnimated),
        _ => None,
    }
}

fn export_res_to_str(res: StudioExportResolution) -> &'static str {
    match res {
        StudioExportResolution::Original => "original",
        StudioExportResolution::Res480p => "480p",
        StudioExportResolution::Res640p => "640p",
        StudioExportResolution::Res720p => "720p",
        StudioExportResolution::Res1080p => "1080p",
        StudioExportResolution::Res1440p => "1440p",
        StudioExportResolution::Res2160p => "2160p",
    }
}

fn export_res_from_str(raw: &str) -> Option<StudioExportResolution> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "original" | "auto" => Some(StudioExportResolution::Original),
        "480p" => Some(StudioExportResolution::Res480p),
        "640p" => Some(StudioExportResolution::Res640p),
        "720p" => Some(StudioExportResolution::Res720p),
        "1080p" => Some(StudioExportResolution::Res1080p),
        "1440p" | "2k" => Some(StudioExportResolution::Res1440p),
        "2160p" | "4k" => Some(StudioExportResolution::Res2160p),
        _ => None,
    }
}

fn export_quality_to_str(q: StudioExportQuality) -> &'static str {
    match q {
        StudioExportQuality::Compact => "compact",
        StudioExportQuality::Recommended => "recommended",
        StudioExportQuality::High => "high",
    }
}

fn export_quality_from_str(raw: &str) -> Option<StudioExportQuality> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "compact" | "low" => Some(StudioExportQuality::Compact),
        "recommended" | "medium" | "balanced" => Some(StudioExportQuality::Recommended),
        "high" | "best" => Some(StudioExportQuality::High),
        _ => None,
    }
}

/// 从沙箱配置 `/recording/studioExport/*` 水合记住的演播室导出参数。
pub(crate) fn hydrate_studio_export_prefs_from_config(win: &mut StudioPreviewWindow) {
    let cfg = load_sandbox_config();
    let Some(se) = cfg.get("recording").and_then(|r| r.get("studioExport")) else {
        return;
    };
    if let Some(dir) = se.get("directory").and_then(|v| v.as_str())
        && !dir.trim().is_empty()
    {
        win.export_dir = dir.trim().to_string();
    }
    if let Some(fmt) = se
        .get("format")
        .and_then(|v| v.as_str())
        .and_then(export_format_from_str)
    {
        win.export_opts.format = fmt;
    }
    if let Some(res) = se
        .get("resolution")
        .and_then(|v| v.as_str())
        .and_then(export_res_from_str)
    {
        win.export_opts.resolution = res;
    }
    if let Some(fps) = se.get("fps").and_then(|v| v.as_u64()) {
        win.export_opts.fps = (fps as u32).clamp(15, 60);
    }
    if let Some(q) = se
        .get("quality")
        .and_then(|v| v.as_str())
        .and_then(export_quality_from_str)
    {
        win.export_opts.quality = q;
    }
    if let Some(pb) = se.get("gifShowProgressBar").and_then(|v| v.as_bool()) {
        win.export_opts.gif_show_progress_bar = pb;
    }
    if let Some(lc) = se.get("gifLoopCount").and_then(|v| v.as_i64()) {
        win.export_opts.gif_loop_count = lc.max(0) as i32;
    }
    if let Some(sp) = se.get("savePrefs").and_then(|v| v.as_bool()) {
        win.export_save_prefs = sp;
    }
    if let Some(ac) = se.get("autoClose").and_then(|v| v.as_bool()) {
        win.export_auto_close = ac;
    }
}

/// 将演播室导出参数持久化写入 `/recording/studioExport/*`。
pub(crate) fn persist_studio_export_prefs(win: &StudioPreviewWindow) {
    if !win.export_save_prefs {
        return;
    }
    let dir = win.resolve_effective_export_dir().display().to_string();
    persist_recording_config_patch(&[
        ("/recording/studioExport/directory", json!(dir)),
        (
            "/recording/studioExport/format",
            json!(export_format_to_str(win.export_opts.format)),
        ),
        (
            "/recording/studioExport/resolution",
            json!(export_res_to_str(win.export_opts.resolution)),
        ),
        ("/recording/studioExport/fps", json!(win.export_opts.fps)),
        (
            "/recording/studioExport/quality",
            json!(export_quality_to_str(win.export_opts.quality)),
        ),
        (
            "/recording/studioExport/gifShowProgressBar",
            json!(win.export_opts.gif_show_progress_bar),
        ),
        (
            "/recording/studioExport/gifLoopCount",
            json!(win.export_opts.gif_loop_count),
        ),
        ("/recording/studioExport/savePrefs", json!(win.export_save_prefs)),
        ("/recording/studioExport/autoClose", json!(win.export_auto_close)),
    ]);
}

/// 持久化「下次录屏跳过演播室」开关至 `/recording/studioMode`。
pub(crate) fn persist_skip_studio_next_time(skip_next: bool) {
    persist_recording_config_patch(&[("/recording/studioMode", json!(!skip_next))]);
}

/// 查询 `/recording/copyToClipboard` 配置（供导出完成自动复制使用）。
pub(crate) fn resolve_auto_copy_on_export_enabled() -> bool {
    let cfg = load_sandbox_config();
    cfg.get("recording")
        .and_then(|r| {
            r.get("copyToClipboard")
                .or_else(|| r.get("autoCopyToClipboard"))
        })
        .and_then(|v| v.as_bool())
        .unwrap_or(true)
}

/// 在后台线程执行防抖异步原子落盘 `session.t3kstudio.json`（零阻塞 UI 线程）。
pub(crate) fn spawn_async_recovery_save(dir: PathBuf, session: StudioRecoverySession) {
    if cfg!(test) {
        let _ = StudioSessionStore::save_session_to_dir(&dir, &session);
        return;
    }
    let _ = std::thread::Builder::new()
        .name("t3k-studio-autosave".to_string())
        .spawn(move || {
            let _ = StudioSessionStore::save_session_to_dir(&dir, &session);
        });
}

/// 规范化路径小写键用于保护已导出成品不被原片清理误删。
pub(crate) fn normalize_path_key(path: &str) -> String {
    path.trim().replace('/', "\\").to_ascii_lowercase()
}

/// P3 正常启动时自动检查 `#556` 未完成演播室恢复会话（带毒丸熔断器：连续 >=2 次未稳态隔离进 `quarantine/` 且 100% 保留原片 MP4）。
pub fn try_recover_studio_session_on_startup() -> StudioRecoveryGateDecision {
    let dir = resolve_default_studio_recovery_dir();
    try_recover_studio_session_from_dir(&dir)
}

/// 从指定恢复目录评估 `#556` 毒丸熔断并在锁外恢复演播室窗口（可被单元测试直接隔离调用）。
pub fn try_recover_studio_session_from_dir(recovery_dir: &Path) -> StudioRecoveryGateDecision {
    let (decision, warning_msg, hwnd_to_show) = {
        let Ok(mut win) = super::global_studio_preview().lock() else {
            return StudioRecoveryGateDecision::NoSession;
        };
        let dec = win.evaluate_startup_recovery(recovery_dir);
        if dec == StudioRecoveryGateDecision::ProceedRecovery {
            let path = win.raw_video_path.clone();
            let sw = win.timeline.source_width.max(320);
            let sh = win.timeline.source_height.max(240);
            let tl = win.timeline.clone();
            let cfg = win.render_config.clone();
            let clips = win.video_clips.clone();
            let exp_opts = win.export_opts;
            let playhead = win.playhead_sec;
            win.open_session_with_timeline(path, sw, sh, true, Some(tl));
            win.render_config = cfg;
            if !clips.is_empty() {
                win.video_clips = clips;
                win.sync_cut_segments_from_video_clips();
            }
            win.export_opts = exp_opts;
            win.playhead_sec = playhead.clamp(0.0, win.kept_duration_sec());
            win.last_recovery_dir = Some(recovery_dir.to_path_buf());
            (dec, String::new(), win.hwnd_raw)
        } else {
            (dec, win.recovery_poison_warning.clone(), 0usize)
        }
    };

    if decision == StudioRecoveryGateDecision::ProceedRecovery && hwnd_to_show != 0 {
        super::activate_studio_hwnd_unlocked(hwnd_to_show);
        t3k_info!(
            "StudioSessionStore: 启动自动恢复上次未完成演播室会话 ({})",
            recovery_dir.display()
        );
    } else if decision == StudioRecoveryGateDecision::Quarantined {
        t3k_warn!(
            "StudioSessionStore: 毒丸草稿已隔离 ({})，原始 MP4 完好保留",
            recovery_dir.display()
        );
        if !cfg!(test) && let Ok(mut toast) = global_toast_overlay().try_lock() {
            let work = query_active_monitor_work_area(query_primary_work_area());
            let msg = if warning_msg.is_empty() {
                OverlayI18n::global().tr(
                    "检测到上次演播室恢复异常，已自动隔离损坏草稿（原始录屏文件完好保留）",
                    "Quarantined unstable Studio draft (raw recording preserved)",
                )
            } else {
                warning_msg
            };
            let _ = toast.show(&msg, work);
        }
    }

    decision
}
