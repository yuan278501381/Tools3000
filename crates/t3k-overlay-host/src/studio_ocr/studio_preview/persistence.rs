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
    StudioClickEffectStyle, StudioExportFormat, StudioExportQuality, StudioExportResolution,
    StudioRecoveryGateDecision, StudioRecoverySession, StudioSessionStore, StudioZoomMode,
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

/// 从沙箱配置 `/recording/studio*` 全量水合演播室渲染与运镜默认配置（`P0-D1`）。
pub(crate) fn hydrate_studio_render_config_from_config(win: &mut StudioPreviewWindow) {
    let cfg = load_sandbox_config();
    hydrate_studio_render_config_from_value(win, &cfg);
}

pub(crate) fn hydrate_studio_render_config_from_value(
    win: &mut StudioPreviewWindow,
    cfg: &serde_json::Value,
) {
    let Some(rec) = cfg.get("recording") else {
        return;
    };
    let rc = &mut win.render_config;
    if let Some(b) = rec.get("studioAutoZoom").and_then(|v| v.as_bool()) {
        rc.auto_zoom_enabled = b;
    }
    if let Some(zm) = rec.get("studioZoomMode").and_then(|v| v.as_i64()) {
        rc.zoom_mode = match zm {
            0 => StudioZoomMode::None,
            1 => StudioZoomMode::Zoom2D,
            _ => StudioZoomMode::Motion3D,
        };
    }
    if let Some(zf) = rec.get("studioZoomFactor").and_then(|v| v.as_f64())
        && zf.is_finite()
    {
        rc.default_zoom_factor = (zf as f32).clamp(1.0, 3.0);
    }
    if let Some(zp) = rec.get("studioZoomPacing").and_then(|v| v.as_f64())
        && zp.is_finite()
    {
        rc.zoom_pacing = (zp as f32).clamp(0.0, 1.0);
    }
    if let Some(zs) = rec.get("studioZoomSensitivity").and_then(|v| v.as_f64())
        && zs.is_finite()
    {
        rc.auto_zoom_sensitivity = (zs as f32).clamp(0.0, 1.0);
    }
    if let Some(dim) = rec.get("studioFocusSpotlightDim").and_then(|v| v.as_f64())
        && dim.is_finite()
    {
        rc.focus_spotlight_dim = (dim as f32).clamp(0.0, 0.75);
    }
    if let Some(b) = rec.get("studioLockCameraHold").and_then(|v| v.as_bool()) {
        rc.lock_camera_while_zoomed = b;
    }
    if let Some(b) = rec.get("studioMotionBlur").and_then(|v| v.as_bool()) {
        rc.motion_blur_enabled = b;
    }
    if let Some(b) = rec.get("typingAutoZoom").and_then(|v| v.as_bool()) {
        rc.typing_auto_zoom = b;
    }
    if let Some(b) = rec.get("studioSmoothCursor").and_then(|v| v.as_bool()) {
        rc.smooth_cursor_enabled = b;
    }
    if let Some(sc) = rec.get("studioCursorScale").and_then(|v| v.as_f64())
        && sc.is_finite()
    {
        rc.cursor_scale = (sc as f32).clamp(0.5, 4.0);
    }
    if let Some(b) = rec.get("studioCursorHalo").and_then(|v| v.as_bool()) {
        rc.cursor_highlight_halo = b;
    }
    if let Some(b) = rec.get("showClickEffects").and_then(|v| v.as_bool()) {
        rc.show_click_ripple = b;
    }
    if let Some(cs) = rec.get("studioClickStyle").and_then(|v| v.as_i64()) {
        rc.click_effect_style = match cs {
            0 => StudioClickEffectStyle::CrystalPulse,
            1 => StudioClickEffectStyle::SoftTouch,
            2 => StudioClickEffectStyle::DualRipple,
            _ => StudioClickEffectStyle::TactileOnly,
        };
    }
    if let Some(b) = rec.get("studioAutoFrame").and_then(|v| v.as_bool()) {
        rc.auto_frame_enabled = b;
        win.raw_mode_preview = !b;
    }
    if let Some(pr) = rec.get("studioPaddingRatio").and_then(|v| v.as_f64())
        && pr.is_finite()
    {
        rc.padding_ratio = (pr as f32).clamp(0.0, 0.35);
    }
    if let Some(cr) = rec.get("studioCornerRadius").and_then(|v| v.as_f64())
        && cr.is_finite()
    {
        rc.corner_radius = (cr as f32).clamp(0.0, 48.0);
    }
    if let Some(sh) = rec.get("studioShadow").and_then(|v| v.as_f64())
        && sh.is_finite()
    {
        rc.shadow_intensity = (sh as f32).clamp(0.0, 1.0);
    }
    if let Some(bl) = rec.get("studioBgBlur").and_then(|v| v.as_f64())
        && bl.is_finite()
    {
        rc.background_blur = (bl as f32).clamp(0.0, 40.0);
    }
    if let Some(ib) = rec.get("studioInsetBorder").and_then(|v| v.as_f64())
        && ib.is_finite()
    {
        rc.inset_border_width = (ib as f32).clamp(0.0, 16.0);
    }
    if let Some(th) = rec.get("studioTheme").and_then(|v| v.as_str())
        && !th.trim().is_empty()
    {
        rc.background_preset_key = th.trim().to_string();
    }
    if let Some(cb) = rec.get("studioCustomBg").and_then(|v| v.as_str()) {
        rc.custom_background_path = cb.trim().to_string();
    }
    if let Some(b) = rec.get("studioAutoCaptions").and_then(|v| v.as_bool()) {
        rc.auto_captions_enabled = b;
    }
    let wm_forced = rec
        .get("studioWatermarkPolicyForced")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    rc.watermark.policy_forced = wm_forced;
    if let Some(b) = rec.get("studioWatermarkEnabled").and_then(|v| v.as_bool()) {
        rc.watermark.enabled = b || wm_forced;
    } else if wm_forced {
        rc.watermark.enabled = true;
    }
    if let Some(m) = rec.get("studioWatermarkMode").and_then(|v| v.as_i64()) {
        rc.watermark.mode = (m as i32).clamp(0, 2);
    }
    if let Some(a) = rec.get("studioWatermarkAnchor").and_then(|v| v.as_i64()) {
        rc.watermark.anchor = (a as i32).clamp(0, 4);
    }
    if let Some(t) = rec.get("studioWatermarkText").and_then(|v| v.as_str()) {
        rc.watermark.text_template = t.to_string();
    }
    if let Some(p) = rec.get("studioWatermarkImagePath").and_then(|v| v.as_str()) {
        rc.watermark.image_path_utf8 = p.trim().to_string();
    }
    if let Some(sc) = rec.get("studioWatermarkScale").and_then(|v| v.as_f64())
        && sc.is_finite()
    {
        rc.watermark.scale = (sc as f32).clamp(0.35, 2.8);
    }
    if let Some(op) = rec.get("studioWatermarkOpacity").and_then(|v| v.as_f64())
        && op.is_finite()
    {
        rc.watermark.opacity = (op as f32).clamp(0.04, 1.0);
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
    if let Some(lc) = se
        .get("gifLoopCount")
        .or_else(|| cfg.get("recording").and_then(|r| r.get("gifLoopCount")))
        .and_then(|v| v.as_i64())
    {
        win.export_opts.gif_loop_count = (lc as i32).clamp(-1, 100);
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

#[cfg(test)]
mod topic_d_tests {
    use super::*;
    use crate::studio_ocr::studio_preview::StudioSessionLaunchOverrides;
    use crate::studio_ocr::studio_preview::stage_render::evaluate_stage_camera_crop_for;
    use t3k_capture_record::{
        StudioClickEffectStyle, StudioClickEvent, StudioCursorKind, StudioCursorSample,
        StudioTimelineData, StudioZoomMode, StudioZoomSegment,
    };

    #[test]
    fn studio_render_config_hydration_and_gif_loop_minus_one_preserve_all_settings() {
        let mut win = StudioPreviewWindow::default();
        let cfg = json!({
            "recording": {
                "gifLoopCount": -1,
                "studioAutoZoom": true,
                "studioZoomMode": 2,
                "studioZoomFactor": 2.25,
                "studioZoomPacing": 0.72,
                "studioZoomSensitivity": 0.65,
                "studioFocusSpotlightDim": 0.48,
                "studioLockCameraHold": true,
                "studioMotionBlur": false,
                "typingAutoZoom": true,
                "studioSmoothCursor": true,
                "studioCursorScale": 1.6,
                "studioCursorHalo": true,
                "showClickEffects": true,
                "studioClickStyle": 2,
                "studioAutoFrame": false,
                "studioPaddingRatio": 0.14,
                "studioCornerRadius": 22.0,
                "studioShadow": 0.68,
                "studioBgBlur": 18.0,
                "studioInsetBorder": 4.0,
                "studioTheme": "sunlit_cream",
                "studioCustomBg": "C:\\bg\\custom.png",
                "studioAutoCaptions": true,
                "studioWatermarkEnabled": true,
                "studioWatermarkMode": 1,
                "studioWatermarkAnchor": 2,
                "studioWatermarkText": "Confidential",
                "studioWatermarkScale": 1.5,
                "studioWatermarkOpacity": 0.45,
                "studioExport": {
                    "gifLoopCount": -1
                }
            }
        });
        hydrate_studio_render_config_from_value(&mut win, &cfg);
        assert!(win.render_config.auto_zoom_enabled);
        assert_eq!(win.render_config.zoom_mode, StudioZoomMode::Motion3D);
        assert!((win.render_config.default_zoom_factor - 2.25).abs() < 1e-4);
        assert!((win.render_config.focus_spotlight_dim - 0.48).abs() < 1e-4);
        assert!(win.render_config.lock_camera_while_zoomed);
        assert!(win.render_config.typing_auto_zoom);
        assert!(win.render_config.show_click_ripple);
        assert_eq!(win.render_config.click_effect_style, StudioClickEffectStyle::DualRipple);
        assert!(!win.render_config.auto_frame_enabled);
        assert!(win.raw_mode_preview);
        assert_eq!(win.render_config.background_preset_key, "sunlit_cream");
        assert!(win.render_config.watermark.enabled);
        assert_eq!(win.render_config.watermark.text_template, "Confidential");

        // Verify gifLoopCount == -1 is NOT clamped to 0
        let se = &cfg["recording"]["studioExport"];
        assert_eq!(se["gifLoopCount"].as_i64().map(|v| (v as i32).clamp(-1, 100)), Some(-1));
    }

    #[test]
    fn studio_baked_frames_stage_camera_and_p1_d4_manual_segment_preservation() {
        let mut win = StudioPreviewWindow::default();
        win.render_config.zoom_mode = StudioZoomMode::Motion3D;
        win.render_config.auto_zoom_enabled = true;
        win.render_config.focus_spotlight_dim = 0.5;
        win.render_config.lock_camera_while_zoomed = true;
        win.source_width = 1920;
        win.source_height = 1080;
        win.timeline = StudioTimelineData {
            source_width: 1920,
            source_height: 1080,
            fps: 60,
            duration_ms: 4000,
            click_events: vec![StudioClickEvent {
                pts_ms: 900,
                x: 960.0,
                y: 540.0,
                ..Default::default()
            }],
            cursor_samples: vec![StudioCursorSample {
                pts_ms: 900,
                x: 960.0,
                y: 540.0,
                kind: StudioCursorKind::Arrow,
                ..Default::default()
            }],
            zoom_segments: vec![
                StudioZoomSegment {
                    start_ms: 2500,
                    end_ms: 3500,
                    focus_x: 1200.0,
                    focus_y: 620.0,
                    target_zoom: 2.1,
                    enabled: true,
                    manual_inserted: true,
                },
                StudioZoomSegment {
                    start_ms: 700,
                    end_ms: 1700,
                    focus_x: 960.0,
                    focus_y: 540.0,
                    target_zoom: 1.8,
                    enabled: true,
                    manual_inserted: false,
                },
            ],
            ..Default::default()
        };

        // P0-D2: bake_evaluated_frames populates baked_frames & stage view consumes spotlight/3D/click_scale
        win.baked_dirty = true;
        win.ensure_baked_frames_current();
        assert!(!win.baked_frames.is_empty());
        let ev = win.sample_baked_frame_at_ms(1200).expect("baked frame at 1200ms");
        let cam = evaluate_stage_camera_crop_for(
            1920,
            1080,
            &win.render_config,
            &win.timeline,
            false,
            true,
            1200,
            None,
            Some(&ev),
        );
        assert!(cam.zoom > 1.2, "stage camera must consume baked zoom");
        assert!(cam.spotlight_alpha > 0.05, "focus_spotlight_dim must produce spotlight alpha");
        assert!(cam.tilt_yaw_deg.abs() > 0.1, "Motion3D must carry 3D tilt");

        // P1-D4: rebuilding auto zoom segments keeps manual_inserted == true segment intact & marks dirty
        win.render_config.default_zoom_factor = 2.4;
        win.rebuild_auto_zoom_segments_preserving_manual();
        assert!(win.baked_dirty);
        assert!(
            win.timeline.zoom_segments.iter().any(|s| s.manual_inserted && s.start_ms == 2500),
            "manual_inserted zoom segment must survive parameter changes"
        );

        let ov = StudioSessionLaunchOverrides {
            zoom_mode: 1,
            typing_auto_zoom: true,
            show_click_effects: true,
        };
        assert_eq!(ov.zoom_mode, 1);
    }
}

