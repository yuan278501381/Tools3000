//! 贴图多格式另存为（P4 `shell-dialog` 隔离协议）、命名模板、水印与 `MarkupSidecar` 落盘引擎 (`pin_windows/save_and_sidecar.rs`)。
//!
//! 1:1 对齐 `main:src/capture/PinWindow.cpp:2240-2335` 与 `MarkupSidecarStore` 契约：
//! - 统一读取 `/capture/filenameTemplate`、`/capture/format`、`/capture/quality`、`/capture/watermarkEnabled`、
//!   `/capture/keepEditableLayers`、`/capture/reannotateClipboardPolicy`、`/ocr/liveTextOnPin`、
//!   `/capture/pinAutoFitOversized`、`/capture/pinInteractionMode`、`/hotkeys/Pin Hide All`；
//! - 另存为严格委托 P4 `"shell-dialog"` `"saveFile"`（支持 PNG / JPG / WebP / BMP 四格式），绝不在 P3 进程内直调 `comdlg32`；
//! - 贴图复制与保存出口统一触发 `MarkupSidecarStore::save_sidecar`（受 `keepEditableLayers` 开关守卫）
//!   并在 `replace_base` 策略下执行 `prune_other_sidecars_for_base_hash`。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_capture_markup::{
    ExportWatermarkArtifact, MarkupElement, MarkupSidecarStore, ReannotateClipboardPolicy,
    SidecarSaveResult, WatermarkConfig, WatermarkContext, WatermarkRenderer,
    constants::SIDECAR_SUBDIR_NAME, encode_image_png_bytes,
};
use t3k_capture_pin::PinFileNamingPolicy;
use t3k_config::ConfigStore;
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::{t3k_info, t3k_warn};

use super::actions::show_pin_toast;
use super::pin_registry;
use crate::capture::collage_editor::export::{
    encode_image_vp8l_fallback, encode_image_wic_jpeg_with_quality,
    encode_image_wic_webp_with_quality,
};
use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{load_sandbox_config, resolve_capture_save_dir};
use crate::overlay_i18n::OverlayI18n;

/// 贴图导出与交互配置快照（单一读取入口，避免散落硬编码）。
#[derive(Debug, Clone)]
pub struct PinRuntimePreferences {
    pub filename_template: String,
    pub format: String,
    pub quality: u8,
    pub watermark_enabled: bool,
    pub watermark_text: String,
    pub keep_editable_layers: bool,
    pub reannotate_policy: ReannotateClipboardPolicy,
    pub live_text_enabled: bool,
    pub auto_fit_oversized: bool,
    pub drag_first_mode: bool,
    pub hide_all_shortcut_text: String,
}

impl Default for PinRuntimePreferences {
    fn default() -> Self {
        Self {
            filename_template: "{prefix}_{yyyy}{MM}{dd}_{HH}{mm}{ss}".to_string(),
            format: "png".to_string(),
            quality: 95,
            watermark_enabled: false,
            watermark_text: "Tools3000".to_string(),
            keep_editable_layers: true,
            reannotate_policy: ReannotateClipboardPolicy::Append,
            live_text_enabled: true,
            auto_fit_oversized: true,
            drag_first_mode: false,
            hide_all_shortcut_text: "Ctrl+Alt+Shift+H".to_string(),
        }
    }
}

impl PinRuntimePreferences {
    pub fn from_config_value(cfg: &Value) -> Self {
        let mut out = Self::default();
        let cap = cfg.get("capture");

        if let Some(tpl) = cap
            .and_then(|c| c.get("saveAsFilenameTemplate"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                cap.and_then(|c| c.get("filenameTemplate"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
        {
            out.filename_template = tpl.to_string();
        }

        if let Some(fmt) = cap
            .and_then(|c| c.get("format"))
            .and_then(Value::as_str)
            .map(normalize_image_format_ext)
        {
            out.format = fmt;
        }

        if let Some(q) = cap.and_then(|c| c.get("quality")).and_then(Value::as_u64) {
            out.quality = q.clamp(1, 100) as u8;
        }

        if let Some(wm) = cap
            .and_then(|c| c.get("watermarkEnabled"))
            .and_then(Value::as_bool)
            .or_else(|| {
                cap.and_then(|c| c.get("watermark"))
                    .and_then(|w| w.get("enabled"))
                    .and_then(Value::as_bool)
            })
        {
            out.watermark_enabled = wm;
        }

        if let Some(wm_txt) = cap
            .and_then(|c| c.get("watermarkText"))
            .and_then(Value::as_str)
            .or_else(|| {
                cap.and_then(|c| c.get("watermark"))
                    .and_then(|w| w.get("text"))
                    .and_then(Value::as_str)
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.watermark_text = wm_txt.to_string();
        }

        if let Some(keep) = cap
            .and_then(|c| c.get("keepEditableLayers"))
            .and_then(Value::as_bool)
        {
            out.keep_editable_layers = keep;
        }

        if let Some(pol) = cap
            .and_then(|c| c.get("reannotateClipboardPolicy"))
            .and_then(Value::as_str)
        {
            out.reannotate_policy = ReannotateClipboardPolicy::parse(pol);
        }

        if let Some(live) = cfg
            .get("ocr")
            .and_then(|o| o.get("liveTextOnPin"))
            .and_then(Value::as_bool)
            .or_else(|| {
                cap.and_then(|c| c.get("pinLiveTextEnabled"))
                    .and_then(Value::as_bool)
            })
        {
            out.live_text_enabled = live;
        }

        if let Some(auto_fit) = cap
            .and_then(|c| c.get("pinAutoFitOversized"))
            .and_then(Value::as_bool)
        {
            out.auto_fit_oversized = auto_fit;
        }

        if let Some(mode) = cap
            .and_then(|c| c.get("pinInteractionMode"))
            .and_then(Value::as_str)
        {
            out.drag_first_mode = mode.trim().eq_ignore_ascii_case("drag_first");
        }

        if let Some(hk) = cfg
            .get("hotkeys")
            .and_then(|h| {
                h.get("Pin Hide All")
                    .or_else(|| h.get("hideAllPins"))
                    .or_else(|| h.get("pinHideAll"))
                    .or_else(|| h.get("togglePinsVisibility"))
            })
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.hide_all_shortcut_text = hk.to_string();
        }

        out
    }

    pub fn load() -> Self {
        let cfg = load_sandbox_config();
        Self::from_config_value(&cfg)
    }
}

/// 将用户配置或路径后缀规范化为支持的 4 种导出格式（`png` / `jpg` / `webp` / `bmp`）。
pub fn normalize_image_format_ext(raw: &str) -> String {
    match raw.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "jpg".to_string(),
        "webp" => "webp".to_string(),
        "bmp" => "bmp".to_string(),
        _ => "png".to_string(),
    }
}

/// 构造当前运行时隔离数据目录对应的 `MarkupSidecarStore`（自动加载 `/capture/keepEditableLayers` 与 `reannotateClipboardPolicy`）。
pub fn create_pin_sidecar_store() -> MarkupSidecarStore {
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg_val = crate::native_win::load_sandbox_config_from_dir(&app_dir);
    let cfg_store = Arc::new(ConfigStore::from_value(cfg_val));
    MarkupSidecarStore::new(app_dir.join(SIDECAR_SUBDIR_NAME), cfg_store)
}

/// 使用指定 `MarkupSidecarStore` 落盘矢量侧车，并在 `replace_base` 策略下修剪同底图旧侧车。
pub fn save_pin_sidecar_with_store(
    store: &MarkupSidecarStore,
    rendered_image: &ImageBuf,
    clean_base_image: &ImageBuf,
    markup_elements: &[MarkupElement],
) -> Option<SidecarSaveResult> {
    if markup_elements.is_empty() || !store.is_enabled() {
        return None;
    }
    if clean_base_image.width() != rendered_image.width()
        || clean_base_image.height() != rendered_image.height()
    {
        return None;
    }
    match store.save_sidecar(rendered_image, clean_base_image, markup_elements) {
        Ok(res) => {
            if res.saved
                && store.configured_reannotate_policy() == ReannotateClipboardPolicy::ReplaceBase
            {
                let _ = store.prune_other_sidecars_for_base_hash(&res.base_hash, &res.rendered_hash);
            }
            Some(res)
        }
        Err(err) => {
            t3k_warn!("save_pin_sidecar_with_store failed: {err}");
            None
        }
    }
}

/// 生产出口便捷侧车保存：受 `/capture/keepEditableLayers` 开关与 `replace_base` 策略共同治理。
pub fn save_pin_sidecar_if_enabled(
    rendered_image: &ImageBuf,
    clean_base_image: &ImageBuf,
    markup_elements: &[MarkupElement],
) -> Option<SidecarSaveResult> {
    if markup_elements.is_empty() {
        return None;
    }
    let store = create_pin_sidecar_store();
    save_pin_sidecar_with_store(&store, rendered_image, clean_base_image, markup_elements)
}

/// 按全局配置决定是否为导出贴图一次性加盖截图水印（单次防重）。
pub fn apply_pin_export_watermark_if_enabled(img: &ImageBuf, prefs: &PinRuntimePreferences) -> ImageBuf {
    if !prefs.watermark_enabled {
        return img.clone();
    }
    let mut wm_cfg = WatermarkConfig {
        enabled: true,
        ..Default::default()
    };
    if !prefs.watermark_text.trim().is_empty() {
        wm_cfg.text_template = prefs.watermark_text.clone();
    }
    let ctx = WatermarkContext::default();
    let mut artifact = ExportWatermarkArtifact::unwatermarked(img.clone());
    WatermarkRenderer::apply_once_for_export(&mut artifact, &wm_cfg, &ctx, None);
    artifact.image
}

/// 纯 Rust 24bpp Windows BMP 编码器（白底 Alpha 合成、4 字节行对齐、标准自底向上扫描行）。
pub fn encode_image_bmp_24(img: &ImageBuf) -> Result<Vec<u8>, String> {
    let bgra = img.convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width();
    let h = bgra.height();
    if w == 0 || h == 0 {
        return Err("cannot encode empty image as BMP".to_string());
    }
    let raw_row = (w as usize)
        .checked_mul(3)
        .ok_or_else(|| "BMP row size overflow".to_string())?;
    let padded_row = (raw_row + 3) & !3;
    let pixel_bytes = padded_row
        .checked_mul(h as usize)
        .ok_or_else(|| "BMP pixel buffer overflow".to_string())?;
    let file_size = 54usize
        .checked_add(pixel_bytes)
        .ok_or_else(|| "BMP file size overflow".to_string())?;
    let file_size_u32 =
        u32::try_from(file_size).map_err(|_| "BMP exceeds 4GiB limit".to_string())?;

    let mut out = vec![0u8; file_size];
    // BITMAPFILEHEADER (14 bytes)
    out[0] = b'B';
    out[1] = b'M';
    out[2..6].copy_from_slice(&file_size_u32.to_le_bytes());
    out[10..14].copy_from_slice(&54u32.to_le_bytes());
    // BITMAPINFOHEADER (40 bytes)
    out[14..18].copy_from_slice(&40u32.to_le_bytes());
    out[18..22].copy_from_slice(&(w as i32).to_le_bytes());
    out[22..26].copy_from_slice(&(h as i32).to_le_bytes());
    out[26..28].copy_from_slice(&1u16.to_le_bytes());
    out[28..30].copy_from_slice(&24u16.to_le_bytes());
    out[34..38].copy_from_slice(&(pixel_bytes as u32).to_le_bytes());

    for y in 0..h {
        let src_row = bgra.row(h - 1 - y);
        let dst_off = 54 + (y as usize) * padded_row;
        let dst_row = &mut out[dst_off..dst_off + raw_row];
        for x in 0..(w as usize) {
            let b = u16::from(src_row[x * 4]);
            let g = u16::from(src_row[x * 4 + 1]);
            let r = u16::from(src_row[x * 4 + 2]);
            let a = u16::from(src_row[x * 4 + 3]);
            let inv = 255 - a;
            dst_row[x * 3] = ((b * a + 255 * inv + 127) / 255) as u8;
            dst_row[x * 3 + 1] = ((g * a + 255 * inv + 127) / 255) as u8;
            dst_row[x * 3 + 2] = ((r * a + 255 * inv + 127) / 255) as u8;
        }
    }
    Ok(out)
}

/// 按格式与质量编码贴图字节流（支持 PNG / JPG / WebP / BMP）。
pub fn encode_pin_image_for_format(
    img: &ImageBuf,
    ext: &str,
    quality: u8,
) -> Result<Vec<u8>, String> {
    let safe_quality = quality.clamp(1, 100);
    match normalize_image_format_ext(ext).as_str() {
        "jpg" => encode_image_wic_jpeg_with_quality(img, safe_quality),
        "webp" => encode_image_wic_webp_with_quality(img, safe_quality)
            .or_else(|_| encode_image_vp8l_fallback(img)),
        "bmp" => encode_image_bmp_24(img),
        _ => encode_image_png_bytes(img, png::Compression::Fast),
    }
}

/// 生成贴图另存为默认文件名（优先备注，否则按 `/capture/filenameTemplate` 模板渲染）。
pub fn build_pin_default_save_filename(
    note: &str,
    prefs: &PinRuntimePreferences,
    width: i32,
    height: i32,
) -> String {
    PinFileNamingPolicy::build_pin_export_filename(
        note,
        &prefs.filename_template,
        "Tools3000",
        &prefs.format,
        width,
        height,
    )
}

/// 将指定贴图编码并原子落盘至精确路径，同步落盘 Sidecar 并弹出完成 Toast。
pub fn save_pin_snapshot_to_exact_path(
    img: &ImageBuf,
    clean_base: Option<&ImageBuf>,
    markup_elements: &[MarkupElement],
    can_sidecar: bool,
    out_path: &Path,
    prefs: &PinRuntimePreferences,
) -> Result<PathBuf, String> {
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = std::fs::create_dir_all(parent);
    }
    let ext = out_path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(&prefs.format);
    let exported = apply_pin_export_watermark_if_enabled(img, prefs);
    let bytes = encode_pin_image_for_format(&exported, ext, prefs.quality)?;
    t3k_system::fs_atomic::atomic_write_bytes(out_path, &bytes, false)
        .map_err(|e| format!("atomic write pin image failed: {e}"))?;

    if can_sidecar
        && let Some(clean) = clean_base
        && !markup_elements.is_empty()
    {
        let _ = save_pin_sidecar_if_enabled(&exported, clean, markup_elements);
    }

    let i18n = OverlayI18n::global();
    show_pin_toast(&i18n.tr("贴图已保存", "Pin image saved"));
    t3k_info!("Pin image saved: {}", out_path.display());
    Ok(out_path.to_path_buf())
}

struct PinExportSnapshot {
    image: ImageBuf,
    clean_base: Option<ImageBuf>,
    markup_elements: Vec<MarkupElement>,
    can_sidecar: bool,
    note: String,
    hwnd_raw: usize,
}

fn capture_pin_export_snapshot(pin_id: u64) -> Result<PinExportSnapshot, String> {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let inst = reg
        .instances
        .get_mut(&pin_id)
        .ok_or_else(|| format!("pin {pin_id} not found"))?;
    inst.ensure_hot_image_materialized();
    let display = inst.active_render_image();
    let can_sidecar = !inst.grayscale
        && !inst.inverted
        && inst.rotation_deg.rem_euclid(360) == 0
        && !inst.flip_h
        && !inst.flip_v
        && !inst.translate_bar.showing_translation
        && inst.clean_base_image.is_some()
        && !inst.markup_elements.is_empty();
    Ok(PinExportSnapshot {
        image: display,
        clean_base: inst.clean_base_image.clone(),
        markup_elements: inst.markup_elements.clone(),
        can_sidecar,
        note: inst.note_caption.caption.clone(),
        hwnd_raw: inst.hwnd_raw,
    })
}

/// 贴图直接按配置模板与格式落盘至截图目录（兼容既有签名，同时接入命名模板、格式、水印、Sidecar 与完成 Toast）。
pub fn save_pin_image_to_disk(pin_id: u64) -> Result<PathBuf, String> {
    let snap = capture_pin_export_snapshot(pin_id)?;
    let prefs = PinRuntimePreferences::load();
    let dir = resolve_capture_save_dir();
    let _ = std::fs::create_dir_all(&dir);
    let default_name = build_pin_default_save_filename(
        &snap.note,
        &prefs,
        snap.image.width() as i32,
        snap.image.height() as i32,
    );
    let stem = Path::new(&default_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Tools3000_Pin");
    let ext = Path::new(&default_name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or(&prefs.format);
    let path = PinFileNamingPolicy::build_unique_path_in_dir(&dir, stem, ext);
    save_pin_snapshot_to_exact_path(
        &snap.image,
        snap.clean_base.as_ref(),
        &snap.markup_elements,
        snap.can_sidecar,
        &path,
        &prefs,
    )
}

/// 1:1 复刻 `main:PinWindow::savePinnedImage`：
/// 正式运行态经 P4 `"shell-dialog"` (`saveFile`) 隔离另存为对话框（PNG/JPG/WebP/BMP + 模板默认文件名），
/// 确认后编码落盘、同步写入 `MarkupSidecar` 并弹出完成 Toast；无 IPC 管道会话时平滑回退模板直存。
pub fn save_pin_image_with_dialog(pin_id: u64) {
    let Ok(snap) = capture_pin_export_snapshot(pin_id) else {
        return;
    };
    let prefs = PinRuntimePreferences::load();
    if !OverlayIpcClient::global().has_pipe_session() {
        let _ = save_pin_image_to_disk(pin_id);
        return;
    }

    let i18n = OverlayI18n::global();
    let init_dir = resolve_capture_save_dir();
    let default_name = build_pin_default_save_filename(
        &snap.note,
        &prefs,
        snap.image.width() as i32,
        snap.image.height() as i32,
    );
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("保存贴图", "Save Pin Image"),
        "ownerHwnd": snap.hwnd_raw as u64,
        "initialDirectory": init_dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": prefs.format,
        "filters": [
            { "label": i18n.tr("PNG 图片 (*.png)", "PNG Image (*.png)"), "pattern": "*.png" },
            { "label": i18n.tr("JPEG 图片 (*.jpg;*.jpeg)", "JPEG Image (*.jpg;*.jpeg)"), "pattern": "*.jpg;*.jpeg" },
            { "label": i18n.tr("WebP 图片 (*.webp)", "WebP Image (*.webp)"), "pattern": "*.webp" },
            { "label": i18n.tr("BMP 图片 (*.bmp)", "BMP Image (*.bmp)"), "pattern": "*.bmp" }
        ]
    });

    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let cancelled = resp.get("cancelled").and_then(Value::as_bool) == Some(true);
            if cancelled {
                return;
            }
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .or_else(|| resp.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                show_pin_toast(&OverlayI18n::global().tr(
                    "无法打开保存对话框",
                    "Unable to open save dialog",
                ));
                return;
            }
            let mut out_path = PathBuf::from(selected);
            if out_path.extension().is_none() {
                let filter_idx = resp
                    .get("selectedFilterIndex")
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                let chosen_ext = match filter_idx {
                    2 => "jpg",
                    3 => "webp",
                    4 => "bmp",
                    _ => "png",
                };
                out_path.set_extension(chosen_ext);
            }
            if let Err(err) = save_pin_snapshot_to_exact_path(
                &snap.image,
                snap.clean_base.as_ref(),
                &snap.markup_elements,
                snap.can_sidecar,
                &out_path,
                &prefs,
            ) {
                t3k_warn!("save_pin_image_with_dialog write failed: {err}");
                show_pin_toast(&OverlayI18n::global().tr("保存贴图失败", "Failed to save pin image"));
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pin_runtime_preferences_reads_ocr_live_text_on_pin_and_auto_fit_oversized() {
        let def = PinRuntimePreferences::from_config_value(&json!({}));
        assert!(def.live_text_enabled);
        assert!(def.auto_fit_oversized);

        let cfg_off = PinRuntimePreferences::from_config_value(&json!({
            "ocr": { "liveTextOnPin": false },
            "capture": { "pinAutoFitOversized": false }
        }));
        assert!(!cfg_off.live_text_enabled);
        assert!(!cfg_off.auto_fit_oversized);

        // /ocr/liveTextOnPin 优先于旧版遗留字段
        let cfg_priority = PinRuntimePreferences::from_config_value(&json!({
            "ocr": { "liveTextOnPin": false },
            "capture": { "pinLiveTextEnabled": true, "pinAutoFitOversized": true }
        }));
        assert!(!cfg_priority.live_text_enabled);
        assert!(cfg_priority.auto_fit_oversized);
    }
}
