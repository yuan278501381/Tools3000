//! 原地无痕 OCR / 截图翻译结果浮层 (`studio_ocr/transient_overlay/mod.rs` — `Tools3000_TransientResultOverlay`)。
//!
//! 1:1 复刻正式版 `main:src/capture/TransientResultOverlay.cpp` 全部视觉与交互：
//! - 100% 游离于常驻贴图池之外，绝不干扰贴图隐藏/分组/全部关闭；
//! - 原图/译图 1:1 比例渲染 + 柔和投影 + 微晶细边 + 自适应顶/底翻转微晶操作条；
//! - 翻译模式：`译文·Tab`/`原文·Tab` 瞬切、`按住看原图`（按钮或 Space 长按透视）、`语种` 原生下拉菜单、
//!   `复制译文`、`复制译图`、`保存译图`；OCR 模式：`复制/复制选区`、`翻译`（原地触发翻译）；
//! - 原位实景划字（悬停高亮 + `IDC_IBEAM` + 单击/Ctrl 多选 + 蓝色拖拽框选矩形 + 双击复制行 + 二维码点击复制）；
//! - 滚轮 0.5x~3.0x 缩放、四周 6 DIP 外沿边框与胶囊/空白区流畅拖窗 (`IDC_SIZEALL`)、按钮悬停微晶 Tooltip；
//! - 0ms 无缝升格为常驻贴图（零二次 OCR / 零二次翻译）或一键转入 `OcrResultWindow` 工作台。

pub(crate) mod input;
pub(crate) mod render;

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;
use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use t3k_ocr::policy::geometry::{
    TransientCloseConfig, TransientClosePolicy, TransientShortcutBinding, VK_MBUTTON_CODE,
    VK_XBUTTON1_CODE, VK_XBUTTON2_CODE,
};
use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrPixelFormat, OcrResult, PixelRect};
use t3k_ocr::ui::transient_overlay::{
    CreateOverlayParams, OverlayInputAction, PromotionSnapshot, TransientOverlayCallbacks,
    TransientOverlayCoordinator, TransientOverlayMode, WINDOW_EDGE_DRAG_BAND_DIP, WindowDragQuery,
    should_start_window_drag_at,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, DestroyWindow, HWND_TOPMOST, IDC_ARROW, KillTimer,
    MF_CHECKED, MF_SEPARATOR, MF_STRING, PostMessageW, SWP_NOACTIVATE, SWP_NOOWNERZORDER,
    SetTimer, SetWindowPos, TPM_LEFTBUTTON, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu, WM_APP,
};
use windows::core::PCWSTR;

use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, OcrLineBox, TranslateSessionState, run_inplace_translate_with_boxes,
};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::capture::pin_windows::apply_restored_pins_from_ledger;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{
    capture_virtual_screen_bgra, compute_effective_ui_scale_for_point, ensure_layered_popup_window,
    load_sandbox_config, make_backdrop_query, now_epoch_ms, present_layered_d2d_window,
    query_primary_work_area, resolve_capture_save_dir, to_wide_null, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::studio_ocr::ocr_result::canvas_view::build_ocr_line_boxes;
use crate::studio_ocr::ocr_result::global_ocr_result_window;
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::OverlayThemeHub;

use self::input::transient_overlay_wnd_proc;
use self::render::{
    TransientBarButton, TransientRenderScene, build_transient_scene_layout,
    compute_transient_window_layout, draw_transient_overlay_scene_d2d, is_zh_ui,
};

pub const CLASS_TRANSIENT_OVERLAY: &str = "Tools3000_TransientResultOverlay";

pub(super) const TIMER_ID_SPIN: usize = 1;
pub(super) const TIMER_ID_NOTICE: usize = 2;
const SPIN_INTERVAL_MS: u32 = 33;
pub(super) const WM_APP_TRANSIENT_TRANSLATE_DONE: u32 = WM_APP + 0x291;

/// 显式目标语种清单（1:1 对齐 `PinTranslateTargetParam::kExplicitLanguages`）。
const EXPLICIT_TARGET_LANGS: &[(&str, &str, &str)] = &[
    ("zh-CN", "简体中文", "Simplified Chinese"),
    ("zh-TW", "繁体中文", "Traditional Chinese"),
    ("en", "英语 (English)", "English"),
    ("ja", "日语 (日本語)", "Japanese"),
    ("ko", "韩语 (한국어)", "Korean"),
    ("fr", "法语 (Français)", "French"),
    ("de", "德语 (Deutsch)", "German"),
    ("es", "西班牙语 (Español)", "Spanish"),
    ("ru", "俄语 (Русский)", "Russian"),
    ("pt", "葡萄牙语 (Português)", "Portuguese"),
    ("it", "意大利语 (Italiano)", "Italian"),
    ("ar", "阿拉伯语 (العربية)", "Arabic"),
    ("vi", "越南语 (Tiếng Việt)", "Vietnamese"),
];

#[derive(Debug, Clone)]
pub(super) struct TransientUiState {
    pub hwnd_raw: usize,
    pub dpi_scale: f32,
    pub zoom: f32,
    pub bar_on_top: bool,
    pub window_rect: RectI,
    pub image_rect: RectF,
    pub bar_rect: RectF,
    pub bar_buttons: Vec<TransientBarButton>,
    pub hover_bar_index: Option<usize>,
    pub pressed_bar_index: Option<usize>,
    pub hover_line: Option<usize>,
    pub hover_qr: Option<usize>,
    pub selected_lines: Vec<usize>,
    pub is_marquee_selecting: bool,
    pub marquee_start: (f32, f32),
    pub marquee_cur: (f32, f32),
    pub dragging_window: bool,
    pub drag_start_screen: (i32, i32),
    pub window_start_pos: (i32, i32),
    pub holding_peek_btn: bool,
    pub holding_space_peek: bool,
    pub tracking_mouse: bool,
    pub busy: bool,
    pub task_gen: u64,
    pub spin_angle: f32,
    pub stage_text: String,
    pub notice_text: String,
    pub notice_until_ms: u64,
    pub target_lang_pref: String,
    pub cached_source_buf: Option<ImageBuf>,
    pub cached_translated_buf: Option<ImageBuf>,
}

impl Default for TransientUiState {
    fn default() -> Self {
        Self {
            hwnd_raw: 0,
            dpi_scale: 1.0,
            zoom: 1.0,
            bar_on_top: false,
            window_rect: RectI::default(),
            image_rect: RectF::default(),
            bar_rect: RectF::default(),
            bar_buttons: Vec::new(),
            hover_bar_index: None,
            pressed_bar_index: None,
            hover_line: None,
            hover_qr: None,
            selected_lines: Vec::new(),
            is_marquee_selecting: false,
            marquee_start: (0.0, 0.0),
            marquee_cur: (0.0, 0.0),
            dragging_window: false,
            drag_start_screen: (0, 0),
            window_start_pos: (0, 0),
            holding_peek_btn: false,
            holding_space_peek: false,
            tracking_mouse: false,
            busy: false,
            task_gen: 0,
            spin_angle: 0.0,
            stage_text: String::new(),
            notice_text: String::new(),
            notice_until_ms: 0,
            target_lang_pref: "auto".to_string(),
            cached_source_buf: None,
            cached_translated_buf: None,
        }
    }
}

pub(super) fn transient_ui_states() -> &'static Mutex<HashMap<u64, TransientUiState>> {
    static MAP: OnceLock<Mutex<HashMap<u64, TransientUiState>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(super) fn hwnd_to_transient_id() -> &'static Mutex<HashMap<isize, u64>> {
    static MAP: OnceLock<Mutex<HashMap<isize, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn pending_translate_results()
-> &'static Mutex<HashMap<(u64, u64), Result<TranslateSessionState, String>>> {
    static MAP: OnceLock<Mutex<HashMap<(u64, u64), Result<TranslateSessionState, String>>>> =
        OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

static NEXT_TASK_GEN: AtomicU64 = AtomicU64::new(1);

fn ocr_image_to_image_buf(img: &OcrImage) -> Option<ImageBuf> {
    let bgra = img.to_bgra8();
    let w = bgra.width.max(1);
    let h = bgra.height.max(1);
    ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, bgra.data)
}

fn image_buf_to_ocr_image(buf: &ImageBuf) -> OcrImage {
    OcrImage {
        width: buf.width().max(1),
        height: buf.height().max(1),
        format: OcrPixelFormat::Bgra8,
        data: buf.as_bytes().to_vec(),
    }
}

fn query_work_area_for_rect(rect: PixelRect) -> (RectI, f32) {
    let cx = rect.x + rect.width.max(1) / 2;
    let cy = rect.y + rect.height.max(1) / 2;
    let mon = unsafe { MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let work = if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        RectI::new(mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
    } else {
        query_primary_work_area()
    };
    let scale = compute_effective_ui_scale_for_point((cx, cy)).clamp(1.0, 4.0);
    (work, scale)
}

fn load_close_config_from_sandbox() -> TransientCloseConfig {
    let cfg = load_sandbox_config();
    let cap = cfg.get("capture");
    let dbl_str = cap
        .and_then(|c| c.get("pinDoubleClickAction"))
        .and_then(Value::as_str)
        .unwrap_or("edit");
    let mid_str = cap
        .and_then(|c| c.get("pinMiddleClickAction"))
        .and_then(Value::as_str)
        .unwrap_or("reset_scale");
    let legacy_mid = cap
        .and_then(|c| c.get("pinMiddleClickClose"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    TransientCloseConfig {
        double_click_action: TransientClosePolicy::parse_pin_double_click_action(dbl_str),
        middle_click_action: TransientClosePolicy::parse_pin_middle_click_action(
            mid_str,
            legacy_mid,
        ),
    }
}

fn load_pin_shortcut_from_sandbox() -> TransientShortcutBinding {
    let cfg = load_sandbox_config();
    let raw = cfg
        .get("capture")
        .and_then(|c| c.get("shortcutPin"))
        .and_then(Value::as_str)
        .unwrap_or("Ctrl+T");
    parse_shortcut_binding(raw)
}

fn parse_shortcut_binding(raw: &str) -> TransientShortcutBinding {
    let mut out = TransientShortcutBinding {
        ctrl: false,
        alt: false,
        shift: false,
        win: false,
        vk: 0,
        display_label: raw.trim().to_string(),
    };
    for part in raw.split('+').map(str::trim).filter(|s| !s.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => out.ctrl = true,
            "alt" | "menu" => out.alt = true,
            "shift" => out.shift = true,
            "win" | "super" => out.win = true,
            "mbutton" | "middle" => out.vk = VK_MBUTTON_CODE,
            "xbutton1" | "mouse4" => out.vk = VK_XBUTTON1_CODE,
            "xbutton2" | "mouse5" => out.vk = VK_XBUTTON2_CODE,
            s if s.len() == 1 => {
                let b = s.as_bytes()[0].to_ascii_uppercase();
                if b.is_ascii_alphanumeric() {
                    out.vk = b as u16;
                }
            }
            s if s.starts_with('f') && s.len() <= 3 => {
                if let Ok(n) = s[1..].parse::<u16>()
                    && (1..=12).contains(&n)
                {
                    out.vk = 0x70 + (n - 1);
                }
            }
            _ => {}
        }
    }
    if out.vk == 0 {
        out.ctrl = true;
        out.vk = b'T' as u16;
        out.display_label = "Ctrl+T".to_string();
    }
    out
}

/// 将 `PromotionSnapshot` 0ms 原地升格为常驻贴图的统一 DIP 回调实现。
fn promote_snapshot_to_pin(snap: &PromotionSnapshot) -> bool {
    let target_img = if snap.showing_translation {
        snap.translated_image.as_ref().unwrap_or(&snap.source_image)
    } else {
        &snap.source_image
    }
    .to_bgra8();

    let w = target_img.width.max(1);
    let h = target_img.height.max(1);
    let Some(mut buf) = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight) else {
        return false;
    };
    let copy_len = buf.as_bytes().len().min(target_img.data.len());
    buf.as_bytes_mut()[..copy_len].copy_from_slice(&target_img.data[..copy_len]);

    let pin_id = (snap.screen_rect.x as u64 & 0xFFFF)
        .wrapping_mul(1_000_003)
        .wrapping_add(snap.ocr_elapsed_ms as u64)
        .max(1);

    let entry = RestoredPinEntry {
        record: LedgerPinRecord {
            pin_id,
            rect: LedgerRectDto {
                x: snap.screen_rect.x,
                y: snap.screen_rect.y,
                width: snap.screen_rect.width,
                height: snap.screen_rect.height,
            },
            dpi: 96,
            opacity: 1.0,
            zoom_scale: 1.0,
            collapsed: false,
            locked: false,
            click_through: false,
            group_id: String::new(),
            note_text: snap.translated_text.clone(),
            shm_mapping_name: String::new(),
            sidecar_key: String::new(),
            width: w,
            height: h,
            stride: w * 4,
            color_profile_crc: 0,
            ..Default::default()
        },
        image: buf,
        no_activate: true,
    };
    apply_restored_pins_from_ledger(&[entry]);
    true
}

/// 将 `PromotionSnapshot` 0ms 转入独立 OCR 对照工作台的 DIP 回调实现。
fn open_snapshot_in_workbench(snap: &PromotionSnapshot) -> bool {
    let page = OcrPageExtraction {
        lines: snap.ocr_lines.clone(),
        qr_codes: snap.qr_codes.clone(),
        active_engine: "transient_promoted".to_string(),
        engine_sources: snap.engine_sources.clone(),
        elapsed_ms: snap.ocr_elapsed_ms,
        used_custom_vlm: false,
        custom_vlm_attempted: false,
        custom_vlm_has_bboxes: false,
        fallback_reason: String::new(),
    };
    if let Ok(mut guard) = global_ocr_result_window().lock() {
        let _ = guard.open_with_extraction(snap.source_image.clone(), page);
        let has_translation = snap.showing_translation
            || snap.translated_image.is_some()
            || !snap.translated_text.trim().is_empty();
        if has_translation {
            let rendered_translated = snap.translated_image.as_ref().and_then(ocr_image_to_image_buf);
            let mut tr_lines: Vec<String> = snap
                .translated_text
                .lines()
                .map(|s| s.to_string())
                .collect();
            if tr_lines.is_empty() && !snap.ocr_lines.is_empty() {
                tr_lines = vec![snap.translated_text.clone()];
            }
            guard.translate_state = TranslateSessionState {
                mode: if snap.showing_translation {
                    InPlaceTranslateMode::Translated
                } else {
                    InPlaceTranslateMode::Source
                },
                source_lang: guard.source_lang_label.clone(),
                target_lang: snap.target_lang.clone(),
                line_boxes: guard.ocr_line_boxes.clone(),
                translated_lines: tr_lines,
                rendered_translated,
                rendered_bilingual: None,
                pending: false,
                last_error: None,
            };
            guard.showing_translated = snap.showing_translation;
            guard.peeking_original = false;
            if !snap.target_lang.trim().is_empty() {
                guard.target_lang_label = snap.target_lang.clone();
            }
            if guard.visible {
                let _ = guard.render_workbench_window();
            }
        }
        return true;
    }
    false
}

/// 无痕结果浮层全局宿主包装。
pub struct TransientResultOverlay {
    pub(super) coordinator: Arc<TransientOverlayCoordinator>,
}

impl TransientResultOverlay {
    pub fn global() -> &'static Self {
        static HOST: OnceLock<TransientResultOverlay> = OnceLock::new();
        HOST.get_or_init(|| Self {
            coordinator: Arc::new(TransientOverlayCoordinator::new()),
        })
    }

    pub fn spawn_overlay(
        &self,
        source_image: OcrImage,
        screen_rect: PixelRect,
        mode: TransientOverlayMode,
        page: OcrPageExtraction,
        close_config: TransientCloseConfig,
    ) -> u64 {
        let pin_shortcut = load_pin_shortcut_from_sandbox();
        let src_buf = ocr_image_to_image_buf(&source_image);
        let src_w = source_image.width.max(1);
        let src_h = source_image.height.max(1);

        let id = self.coordinator.create_with_page(CreateOverlayParams {
            source_image,
            screen_rect,
            mode,
            page,
            close_config,
            pin_shortcut,
            callbacks: TransientOverlayCallbacks {
                on_pin_to_desktop: Some(Box::new(promote_snapshot_to_pin)),
                on_open_in_workbench: Some(Box::new(open_snapshot_in_workbench)),
            },
        });

        let (work, dpi_scale) = query_work_area_for_rect(screen_rect);
        let (win_rect, bar_on_top) = compute_transient_window_layout(
            src_w,
            src_h,
            screen_rect,
            work,
            dpi_scale,
            1.0,
            mode,
            false,
        );

        let mut raw = 0usize;
        if let Ok(hwnd) = ensure_layered_popup_window(
            &mut raw,
            CLASS_TRANSIENT_OVERLAY,
            "Tools3000 Transient Result",
            Some(transient_overlay_wnd_proc),
            IDC_ARROW,
            win_rect,
            false,
            false,
            false,
            id as isize,
        ) {
            if let Ok(mut rev) = hwnd_to_transient_id().lock() {
                rev.insert(hwnd.0 as isize, id);
            }
            if let Ok(mut map) = transient_ui_states().lock() {
                map.insert(
                    id,
                    TransientUiState {
                        hwnd_raw: raw,
                        dpi_scale,
                        zoom: 1.0,
                        bar_on_top,
                        window_rect: win_rect,
                        cached_source_buf: src_buf,
                        ..Default::default()
                    },
                );
            }
            self.render_instance(id);
        }
        id
    }

    /// 供 `ipc_dispatch.rs` 调用：从 IPC JSON 载荷还原真实原图/译图/OCR行/模式（告别假白图）。
    pub fn spawn_overlay_from_ipc_payload(&self, payload: &Value) -> u64 {
        let rect = if let Some(rv) = payload.get("rect") {
            let x = rv.get("x").or_else(|| rv.get("left")).and_then(Value::as_i64).unwrap_or(200) as i32;
            let y = rv.get("y").or_else(|| rv.get("top")).and_then(Value::as_i64).unwrap_or(200) as i32;
            let w = rv
                .get("width")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .or_else(|| rv.get("right").and_then(Value::as_i64).map(|r| r as i32 - x))
                .unwrap_or(320)
                .max(48);
            let h = rv
                .get("height")
                .and_then(Value::as_i64)
                .map(|v| v as i32)
                .or_else(|| rv.get("bottom").and_then(Value::as_i64).map(|b| b as i32 - y))
                .unwrap_or(140)
                .max(36);
            PixelRect::new(x, y, w, h)
        } else {
            PixelRect::new(200, 200, 320, 140)
        };

        let mode = match payload.get("mode").and_then(Value::as_str).unwrap_or("ocr") {
            "translate" | "Translate" => TransientOverlayMode::Translate,
            _ => TransientOverlayMode::Ocr,
        };
        let text = payload.get("text").and_then(Value::as_str).unwrap_or("").to_string();

        let mut src_img: Option<OcrImage> = None;
        if let Some(p) = payload
            .get("imagePath")
            .or_else(|| payload.get("path"))
            .and_then(Value::as_str)
            && !p.trim().is_empty()
            && let Some((w, h, bgra)) =
                crate::studio_ocr::studio_preview::video_decoder::load_image_bgra_wic(p.trim())
        {
            src_img = Some(OcrImage {
                width: w,
                height: h,
                format: OcrPixelFormat::Bgra8,
                data: bgra,
            });
        }
        if src_img.is_none() && !cfg!(test) {
            let cap_rc = RectI::from_xywh(rect.x, rect.y, rect.width, rect.height);
            if let Some(buf) = capture_virtual_screen_bgra(cap_rc) {
                src_img = Some(image_buf_to_ocr_image(&buf));
            }
        }
        let source_image = src_img.unwrap_or_else(|| OcrImage {
            width: rect.width.max(48) as u32,
            height: rect.height.max(36) as u32,
            format: OcrPixelFormat::Bgra8,
            data: vec![235; (rect.width.max(48) * rect.height.max(36) * 4) as usize],
        });

        let mut lines = Vec::<OcrResult>::new();
        if let Some(arr) = payload.get("lines").and_then(Value::as_array) {
            for item in arr {
                let lt = item.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                if lt.is_empty() {
                    continue;
                }
                let bx = item.get("x").and_then(Value::as_i64).unwrap_or(8) as i32;
                let by = item.get("y").and_then(Value::as_i64).unwrap_or(8) as i32;
                let bw = item.get("width").and_then(Value::as_i64).unwrap_or(120) as i32;
                let bh = item.get("height").and_then(Value::as_i64).unwrap_or(20) as i32;
                lines.push(OcrResult::new(lt, 0.98, PixelRect::new(bx, by, bw, bh)));
            }
        }
        if lines.is_empty() && !text.is_empty() {
            let line_h = 22i32;
            for (idx, ln) in text.lines().enumerate() {
                if !ln.trim().is_empty() {
                    lines.push(OcrResult::new(
                        ln.to_string(),
                        0.95,
                        PixelRect::new(
                            10,
                            10 + (idx as i32) * (line_h + 4),
                            (rect.width - 20).max(40),
                            line_h,
                        ),
                    ));
                }
            }
        }

        let page = OcrPageExtraction {
            lines,
            qr_codes: Vec::new(),
            active_engine: payload
                .get("activeEngine")
                .and_then(Value::as_str)
                .unwrap_or("windows_ocr")
                .to_string(),
            ..Default::default()
        };
        let id = self.spawn_overlay(
            source_image,
            rect,
            mode,
            page,
            load_close_config_from_sandbox(),
        );
        if let Some(tr_text) = payload.get("translatedText").and_then(Value::as_str)
            && !tr_text.trim().is_empty()
        {
            self.inject_translation_text(id, tr_text.to_string(), "auto");
        } else if mode == TransientOverlayMode::Translate && !cfg!(test) {
            self.trigger_translate(id, None);
        }
        id
    }

    /// 注入预计算译图与译文（供直接翻译回调或测试使用）。
    pub fn inject_translation(
        &self,
        id: u64,
        translated_image: OcrImage,
        translated_text: impl Into<String>,
        target_lang: impl Into<String>,
        provider_used: impl Into<String>,
    ) {
        let tr_buf = ocr_image_to_image_buf(&translated_image);
        if let Some(arc) = self.coordinator.get(id)
            && let Ok(mut inst) = arc.lock()
        {
            inst.inject_translation(translated_image, translated_text, target_lang, provider_used);
            inst.mode = TransientOverlayMode::Translate;
        }
        if let Ok(mut map) = transient_ui_states().lock()
            && let Some(ui) = map.get_mut(&id)
        {
            ui.cached_translated_buf = tr_buf;
            ui.busy = false;
            ui.stage_text.clear();
        }
        self.relayout_instance(id);
        self.render_instance(id);
    }

    fn inject_translation_text(&self, id: u64, translated_text: String, target_lang: &str) {
        if let Some(arc) = self.coordinator.get(id)
            && let Ok(mut inst) = arc.lock()
        {
            let src = inst.source_image.clone();
            inst.inject_translation(src, translated_text, target_lang, "ipc");
        }
        self.relayout_instance(id);
        self.render_instance(id);
    }

    pub fn active_count(&self) -> usize {
        self.coordinator.active_count()
    }

    pub fn edge_drag_hit(&self, client_x: f32, client_y: f32, w: f32, h: f32, scale: f32) -> bool {
        should_start_window_drag_at(&WindowDragQuery {
            client_x,
            client_y,
            bar_rect: Default::default(),
            hit_any_bar_button: false,
            hit_any_text_box: false,
            client_w: w,
            client_h: h,
            edge_band_px: WINDOW_EDGE_DRAG_BAND_DIP * scale.max(1.0),
            image_rect: None,
        })
    }

    pub fn toggle_translation_view(&self, id: u64) {
        let has_tr = self
            .coordinator
            .get(id)
            .and_then(|a| a.lock().ok().map(|g| g.translated_image.is_some()))
            .unwrap_or(false);
        if !has_tr {
            self.trigger_translate(id, None);
            return;
        }
        if let Some(arc) = self.coordinator.get(id)
            && let Ok(mut inst) = arc.lock()
        {
            inst.toggle_translation_view();
        }
        if let Ok(mut map) = transient_ui_states().lock()
            && let Some(ui) = map.get_mut(&id)
        {
            ui.holding_peek_btn = false;
            ui.holding_space_peek = false;
        }
        self.render_instance(id);
    }

    pub fn set_peek_original(&self, id: u64, peeking: bool) {
        let changed = if let Some(arc) = self.coordinator.get(id)
            && let Ok(mut inst) = arc.lock()
        {
            if !inst.showing_translation || inst.translated_image.is_none() {
                let was = inst.peeking_original;
                inst.peeking_original = false;
                was
            } else if inst.peeking_original != peeking {
                inst.set_peek_original(peeking);
                true
            } else {
                false
            }
        } else {
            false
        };
        if changed {
            self.render_instance(id);
        }
    }

    pub fn trigger_translate(&self, id: u64, target_lang_override: Option<String>) {
        let Some(arc) = self.coordinator.get(id) else {
            return;
        };
        let (src_img, ocr_lines) = {
            let Ok(inst) = arc.lock() else {
                return;
            };
            (inst.source_image.clone(), inst.ocr_lines.clone())
        };
        let Some(img_buf) = ocr_image_to_image_buf(&src_img) else {
            return;
        };
        let i18n = OverlayI18n::global();
        let task_gen = NEXT_TASK_GEN.fetch_add(1, Ordering::AcqRel);
        let (hwnd_raw, target_lang) = {
            let Ok(mut map) = transient_ui_states().lock() else {
                return;
            };
            let Some(ui) = map.get_mut(&id) else {
                return;
            };
            if let Some(ref ov) = target_lang_override {
                ui.target_lang_pref = ov.clone();
            }
            ui.busy = true;
            ui.task_gen = task_gen;
            ui.stage_text = i18n.tr("正在原位翻译...", "Translating...");
            (ui.hwnd_raw, ui.target_lang_pref.clone())
        };
        if hwnd_raw != 0 {
            unsafe {
                let _ = SetTimer(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    TIMER_ID_SPIN,
                    SPIN_INTERVAL_MS,
                    None,
                );
            }
        }
        self.render_instance(id);

        let boxes: Vec<OcrLineBox> = build_ocr_line_boxes(&ocr_lines);
        if cfg!(test) {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("t3k-transient-tr".to_string())
            .spawn(move || {
                let res = run_inplace_translate_with_boxes(&img_buf, boxes, &target_lang, None);
                if let Ok(mut p) = pending_translate_results().lock() {
                    p.insert((id, task_gen), res);
                }
                if hwnd_raw != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut c_void)),
                            WM_APP_TRANSIENT_TRANSLATE_DONE,
                            WPARAM(task_gen as usize),
                            LPARAM(id as isize),
                        );
                    }
                }
            });
    }

    pub(super) fn apply_pending_translation(&self, id: u64, task_gen: u64) {
        let Some(res) = pending_translate_results()
            .lock()
            .ok()
            .and_then(|mut m| m.remove(&(id, task_gen)))
        else {
            return;
        };
        let hwnd_raw = {
            let Ok(mut map) = transient_ui_states().lock() else {
                return;
            };
            let Some(ui) = map.get_mut(&id) else {
                return;
            };
            if ui.task_gen != task_gen {
                return;
            }
            ui.busy = false;
            ui.stage_text.clear();
            ui.hwnd_raw
        };
        if hwnd_raw != 0 {
            unsafe {
                let _ = KillTimer(Some(HWND(hwnd_raw as *mut c_void)), TIMER_ID_SPIN);
            }
        }
        match res {
            Ok(tr_state) => {
                let joined = tr_state
                    .translated_lines
                    .iter()
                    .filter(|s| !s.trim().is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("\n");
                if let Some(tr_buf) = tr_state.rendered_translated {
                    let tr_ocr = image_buf_to_ocr_image(&tr_buf);
                    self.inject_translation(id, tr_ocr, joined, tr_state.target_lang, "overlay_rpc");
                } else {
                    self.show_notice(
                        id,
                        OverlayI18n::global().tr("未发现可翻译正文", "No translatable text found"),
                        2400,
                    );
                }
            }
            Err(err) => {
                let msg = if err.trim().is_empty() {
                    OverlayI18n::global().tr("原位翻译失败，请稍后重试", "In-place translation failed")
                } else {
                    err
                };
                self.show_notice(id, msg, 2800);
            }
        }
    }

    pub fn copy_active_text(&self, id: u64) -> bool {
        let Some(arc) = self.coordinator.get(id) else {
            return false;
        };
        let selected = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).map(|u| u.selected_lines.clone()))
            .unwrap_or_default();
        let (text, showing_tr) = {
            let Ok(inst) = arc.lock() else {
                return false;
            };
            let showing = inst.is_showing_translation() && !inst.translated_text.trim().is_empty();
            let payload = if showing {
                inst.translated_text.clone()
            } else if !selected.is_empty() {
                selected
                    .iter()
                    .filter_map(|&idx| inst.ocr_lines.get(idx).map(|l| l.text.as_str()))
                    .collect::<Vec<_>>()
                    .join("\r\n")
            } else if !inst.ocr_lines.is_empty() {
                inst.ocr_lines
                    .iter()
                    .map(|l| l.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n")
            } else {
                inst.qr_codes
                    .iter()
                    .map(|q| q.text.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n")
            };
            (payload, showing)
        };
        if text.is_empty() {
            return false;
        }
        let ok = write_unicode_text_to_clipboard(&text);
        let i18n = OverlayI18n::global();
        let notice = if ok {
            if showing_tr {
                i18n.tr("已复制译文", "Translated text copied")
            } else if !selected.is_empty() {
                i18n.tr("已复制选中文字", "Selection copied")
            } else {
                i18n.tr("已复制全部文字", "All text copied")
            }
        } else {
            i18n.tr("复制失败", "Copy failed")
        };
        self.show_notice(id, notice, 1800);
        ok
    }

    pub fn copy_translated_image(&self, id: u64) -> bool {
        let buf = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).and_then(|u| u.cached_translated_buf.clone()));
        let Some(img) = buf else {
            return false;
        };
        let ok = write_image_to_clipboard_dib(&img);
        let i18n = OverlayI18n::global();
        self.show_notice(
            id,
            if ok {
                i18n.tr("已复制译图", "Translated image copied")
            } else {
                i18n.tr("复制失败", "Copy failed")
            },
            1800,
        );
        ok
    }

    pub fn save_translated_image(&self, id: u64) -> Option<PathBuf> {
        let buf = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).and_then(|u| u.cached_translated_buf.clone()))?;
        let dir = resolve_capture_save_dir();
        let i18n = OverlayI18n::global();
        let saved = write_image_png_to_dir(&buf, &dir, "Tools3000_Translated").ok();
        self.show_notice(
            id,
            if saved.is_some() {
                i18n.tr("译图已保存", "Translated image saved")
            } else {
                i18n.tr("保存失败", "Save failed")
            },
            2000,
        );
        saved
    }

    pub(super) fn show_notice(&self, id: u64, msg: String, duration_ms: u64) {
        let hwnd_raw = {
            let Ok(mut map) = transient_ui_states().lock() else {
                return;
            };
            let Some(ui) = map.get_mut(&id) else {
                return;
            };
            ui.notice_text = msg;
            ui.notice_until_ms = now_epoch_ms().saturating_add(duration_ms);
            ui.hwnd_raw
        };
        if hwnd_raw != 0 {
            unsafe {
                let _ = SetTimer(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    TIMER_ID_NOTICE,
                    (duration_ms + 50) as u32,
                    None,
                );
            }
        }
        self.render_instance(id);
    }

    pub(super) fn show_language_menu(&self, id: u64, hwnd: HWND, client_pt: (f32, f32)) {
        let mut sp = POINT {
            x: client_pt.0.round() as i32,
            y: client_pt.1.round() as i32,
        };
        unsafe {
            let _ = ClientToScreen(hwnd, &mut sp);
        }
        let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
            return;
        };
        let i18n = OverlayI18n::global();
        let is_zh = is_zh_ui(i18n);
        let cur_pref = transient_ui_states()
            .lock()
            .ok()
            .and_then(|m| m.get(&id).map(|u| u.target_lang_pref.clone()))
            .unwrap_or_else(|| "auto".to_string());

        const CMD_AUTO: usize = 5099;
        const CMD_BASE: usize = 5100;
        let auto_lbl = to_wide_null(&i18n.tr("智能自动（双向互译）", "Smart Auto (Bidirectional)"));
        let auto_flags = if cur_pref == "auto" {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        unsafe {
            let _ = AppendMenuW(hmenu, auto_flags, CMD_AUTO, PCWSTR(auto_lbl.as_ptr()));
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, PCWSTR::null());
            for (idx, (code, zh_lbl, en_lbl)) in EXPLICIT_TARGET_LANGS.iter().enumerate() {
                let lbl = to_wide_null(if is_zh { zh_lbl } else { en_lbl });
                let flags = if cur_pref.eq_ignore_ascii_case(code) {
                    MF_STRING | MF_CHECKED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(hmenu, flags, CMD_BASE + idx, PCWSTR(lbl.as_ptr()));
            }
        }
        let cmd = unsafe {
            TrackPopupMenu(
                hmenu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_LEFTBUTTON,
                sp.x,
                sp.y,
                Some(0),
                hwnd,
                None,
            )
        };
        unsafe {
            let _ = DestroyMenu(hmenu);
        }
        let chosen_id = cmd.0 as usize;
        if chosen_id == CMD_AUTO {
            self.trigger_translate(id, Some("auto".to_string()));
        } else if chosen_id >= CMD_BASE && chosen_id < CMD_BASE + EXPLICIT_TARGET_LANGS.len() {
            let code = EXPLICIT_TARGET_LANGS[chosen_id - CMD_BASE].0.to_string();
            self.trigger_translate(id, Some(code));
        }
    }

    pub fn set_zoom(&self, id: u64, factor: f32) {
        let updated = if let Ok(mut map) = transient_ui_states().lock()
            && let Some(ui) = map.get_mut(&id)
        {
            ui.zoom = (ui.zoom * factor).clamp(0.5, 3.0);
            true
        } else {
            false
        };
        if updated {
            self.relayout_instance(id);
            self.render_instance(id);
        }
    }

    pub fn reset_zoom(&self, id: u64) {
        if let Ok(mut map) = transient_ui_states().lock()
            && let Some(ui) = map.get_mut(&id)
        {
            ui.zoom = 1.0;
        }
        self.relayout_instance(id);
        self.render_instance(id);
    }

    fn relayout_instance(&self, id: u64) {
        let Some(arc) = self.coordinator.get(id) else {
            return;
        };
        let (src_w, src_h, screen_rect, mode, has_tr) = {
            let Ok(inst) = arc.lock() else {
                return;
            };
            (
                inst.source_image.width.max(1),
                inst.source_image.height.max(1),
                inst.screen_rect,
                inst.mode,
                inst.translated_image.is_some(),
            )
        };
        let (work, dpi_scale) = query_work_area_for_rect(screen_rect);
        let (hwnd_raw, new_rect) = {
            let Ok(mut map) = transient_ui_states().lock() else {
                return;
            };
            let Some(ui) = map.get_mut(&id) else {
                return;
            };
            ui.dpi_scale = dpi_scale;
            let (wr, bar_top) = compute_transient_window_layout(
                src_w,
                src_h,
                screen_rect,
                work,
                dpi_scale,
                ui.zoom,
                mode,
                has_tr,
            );
            ui.bar_on_top = bar_top;
            ui.window_rect = wr;
            (ui.hwnd_raw, wr)
        };
        if hwnd_raw != 0 {
            unsafe {
                let _ = SetWindowPos(
                    HWND(hwnd_raw as *mut c_void),
                    Some(HWND_TOPMOST),
                    new_rect.left,
                    new_rect.top,
                    new_rect.width(),
                    new_rect.height(),
                    SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                );
            }
        }
    }

    pub(super) fn render_instance(&self, id: u64) {
        let Some(arc) = self.coordinator.get(id) else {
            return;
        };
        let (src_w, src_h, mode, has_tr, showing_tr, peeking, ocr_lines, qr_codes, pin_label) = {
            let Ok(inst) = arc.lock() else {
                return;
            };
            (
                inst.source_image.width.max(1),
                inst.source_image.height.max(1),
                inst.mode,
                inst.translated_image.is_some(),
                inst.showing_translation,
                inst.peeking_original,
                inst.ocr_lines.clone(),
                inst.qr_codes.clone(),
                inst.pin_shortcut.display_label.clone(),
            )
        };

        let i18n = OverlayI18n::global();
        let now = now_epoch_ms();
        let ui_snap = {
            let Ok(mut map) = transient_ui_states().lock() else {
                return;
            };
            let Some(ui) = map.get_mut(&id) else {
                return;
            };
            if !ui.notice_text.is_empty() && now > ui.notice_until_ms {
                ui.notice_text.clear();
            }
            let w = ui.window_rect.width().max(1) as f32;
            let h = ui.window_rect.height().max(1) as f32;
            let (img_rc, bar_rc, buttons) = build_transient_scene_layout(
                w,
                h,
                src_w,
                src_h,
                ui.dpi_scale,
                ui.bar_on_top,
                mode,
                has_tr,
                showing_tr,
                peeking,
                !ui.selected_lines.is_empty(),
                &pin_label,
                i18n,
            );
            ui.image_rect = img_rc;
            ui.bar_rect = bar_rc;
            ui.bar_buttons = buttons;
            ui.clone()
        };

        if ui_snap.hwnd_raw == 0 {
            return;
        }
        let hwnd = HWND(ui_snap.hwnd_raw as *mut c_void);
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(ui_snap.window_rect, &snap);
        let active_img = if showing_tr && !peeking {
            ui_snap
                .cached_translated_buf
                .as_ref()
                .or(ui_snap.cached_source_buf.as_ref())
        } else {
            ui_snap.cached_source_buf.as_ref()
        };

        let _ = present_layered_d2d_window(
            &format!("transient_overlay_{id}"),
            hwnd,
            ui_snap.window_rect,
            8,
            255,
            true,
            Some(&bq),
            |gfx, rt, palette, _| {
                let scene = TransientRenderScene {
                    width: ui_snap.window_rect.width().max(1) as f32,
                    dpi_scale: ui_snap.dpi_scale,
                    bar_on_top: ui_snap.bar_on_top,
                    image_rect: ui_snap.image_rect,
                    bar_rect: ui_snap.bar_rect,
                    bar_buttons: &ui_snap.bar_buttons,
                    active_image: active_img,
                    src_w,
                    src_h,
                    ocr_lines: &ocr_lines,
                    qr_codes: &qr_codes,
                    showing_translation: showing_tr && !peeking && has_tr,
                    peeking_original: peeking,
                    busy: ui_snap.busy,
                    spin_angle: ui_snap.spin_angle,
                    stage_text: &ui_snap.stage_text,
                    notice_text: &ui_snap.notice_text,
                    hover_bar_index: ui_snap.hover_bar_index,
                    hover_line: ui_snap.hover_line,
                    hover_qr: ui_snap.hover_qr,
                    selected_lines: &ui_snap.selected_lines,
                    is_marquee_selecting: ui_snap.is_marquee_selecting,
                    marquee_start: ui_snap.marquee_start,
                    marquee_cur: ui_snap.marquee_cur,
                };
                draw_transient_overlay_scene_d2d(gfx, rt, palette, &scene, i18n);
            },
        );
    }

    pub fn on_double_click(
        &self,
        id: u64,
        hit_bar: bool,
        hit_img: bool,
        hit_line: bool,
    ) -> OverlayInputAction {
        self.coordinator
            .handle_double_click(id, hit_bar, hit_img, hit_line)
    }

    pub fn on_middle_click(&self, id: u64, hit_bar: bool) -> OverlayInputAction {
        self.coordinator.handle_middle_click(id, hit_bar)
    }

    pub fn on_right_click(&self, id: u64, hit_bar: bool) -> OverlayInputAction {
        self.coordinator.handle_right_click(id, hit_bar)
    }

    pub fn matches_pin_shortcut(
        &self,
        id: u64,
        vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
        is_auto_repeat: bool,
    ) -> bool {
        let Some(arc) = self.coordinator.get(id) else {
            return false;
        };
        if let Ok(inst) = arc.lock() {
            return TransientClosePolicy::matches_promote_to_pin_key(
                &inst.pin_shortcut,
                vk,
                ctrl,
                shift,
                alt,
                false,
                is_auto_repeat,
                true,
            );
        }
        false
    }

    pub(super) fn matches_pin_mouse(
        &self,
        id: u64,
        btn_vk: u16,
        ctrl: bool,
        shift: bool,
        alt: bool,
    ) -> bool {
        let Some(arc) = self.coordinator.get(id) else {
            return false;
        };
        if let Ok(inst) = arc.lock() {
            return inst
                .pin_shortcut
                .matches_mouse_button(btn_vk, ctrl, shift, alt, false);
        }
        false
    }

    pub fn promote_to_pin(&self, id: u64) -> bool {
        let ok = self.coordinator.promote_to_pin(id);
        if ok {
            let _ = self.close(id);
        }
        ok
    }

    pub fn open_in_workbench(&self, id: u64) -> bool {
        let ok = self.coordinator.open_in_workbench(id);
        if ok {
            let _ = self.close(id);
        }
        ok
    }

    pub fn close(&self, id: u64) -> bool {
        let ui_opt = transient_ui_states().lock().ok().and_then(|mut m| m.remove(&id));
        if let Some(ui) = ui_opt
            && ui.hwnd_raw != 0
        {
            let hw = HWND(ui.hwnd_raw as *mut c_void);
            if let Ok(mut rev) = hwnd_to_transient_id().lock() {
                rev.remove(&(ui.hwnd_raw as isize));
            }
            unsafe {
                let _ = KillTimer(Some(hw), TIMER_ID_SPIN);
                let _ = KillTimer(Some(hw), TIMER_ID_NOTICE);
            }
            mark_window_hidden(&format!("transient_overlay_{id}"), hw, now_epoch_ms());
            unsafe {
                let _ = DestroyWindow(hw);
            }
        }
        self.coordinator.close(id)
    }

    pub fn close_all(&self) {
        let ids: Vec<u64> = transient_ui_states()
            .lock()
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default();
        for id in ids {
            let _ = self.close(id);
        }
        self.coordinator.close_all();
    }
}

#[cfg(test)]
mod tests {
    use super::render::TransientActionId;
    use super::*;
    use crate::capture::pin_windows::{close_pin_window, live_pin_count};
    use t3k_ocr::policy::geometry::{TransientDoubleClickMode, TransientMiddleClickMode};
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SC_CONTEXTHELP, SC_KEYMENU, WM_HELP, WM_SYSCOMMAND,
    };

    #[test]
    fn transient_overlay_promotes_to_pin_zero_ms_and_closes_self() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let host = TransientResultOverlay::global();
        let img = OcrImage {
            width: 120,
            height: 80,
            format: OcrPixelFormat::Bgra8,
            data: vec![128; 120 * 80 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![OcrResult::new("Line A", 0.98, PixelRect::new(10, 10, 80, 20))],
            qr_codes: vec![],
            active_engine: "test".to_string(),
            engine_sources: vec![],
            elapsed_ms: 0,
            used_custom_vlm: false,
            custom_vlm_attempted: false,
            custom_vlm_has_bboxes: false,
            fallback_reason: String::new(),
        };
        let id = host.spawn_overlay(
            img.clone(),
            PixelRect::new(220, 140, 120, 80),
            TransientOverlayMode::Translate,
            page.clone(),
            TransientCloseConfig::default(),
        );
        assert!(host.edge_drag_hit(3.0, 12.0, 120.0, 80.0, 1.0));
        assert!(host.matches_pin_shortcut(id, b'T' as u16, true, false, false, false));

        host.inject_translation(id, img.clone(), "译文 A", "zh-CN", "mock");
        assert!(host.coordinator.get(id).unwrap().lock().unwrap().is_showing_translation());
        host.set_peek_original(id, true);
        assert!(!host.coordinator.get(id).unwrap().lock().unwrap().is_showing_translation());
        host.set_peek_original(id, false);
        assert!(host.coordinator.get(id).unwrap().lock().unwrap().is_showing_translation());
        host.toggle_translation_view(id);
        assert!(!host.coordinator.get(id).unwrap().lock().unwrap().is_showing_translation());
        host.set_zoom(id, 1.25);
        assert!((transient_ui_states().lock().unwrap().get(&id).unwrap().zoom - 1.25).abs() < 1e-3);
        host.reset_zoom(id);
        assert!((transient_ui_states().lock().unwrap().get(&id).unwrap().zoom - 1.0).abs() < 1e-3);

        assert!(host.promote_to_pin(id));
        assert!(live_pin_count() >= 1);

        let id_r = host.spawn_overlay(
            img,
            PixelRect::new(260, 180, 120, 80),
            TransientOverlayMode::Ocr,
            page,
            TransientCloseConfig {
                double_click_action: TransientDoubleClickMode::Edit,
                middle_click_action: TransientMiddleClickMode::ResetScale,
            },
        );
        assert_eq!(host.on_right_click(id_r, false), OverlayInputAction::CloseOverlay);
        let _ = host.close(id_r);

        let expected_id = (220u64 & 0xFFFF).wrapping_mul(1_000_003);
        let _ = close_pin_window(expected_id);

        let ctx_help = unsafe {
            transient_overlay_wnd_proc(
                HWND::default(),
                WM_SYSCOMMAND,
                WPARAM(SC_CONTEXTHELP as usize),
                LPARAM(0),
            )
        };
        assert_eq!(ctx_help, LRESULT(0));
        let key_menu = unsafe {
            transient_overlay_wnd_proc(
                HWND::default(),
                WM_SYSCOMMAND,
                WPARAM(SC_KEYMENU as usize),
                LPARAM(0),
            )
        };
        assert_eq!(key_menu, LRESULT(0));
        let help_res =
            unsafe { transient_overlay_wnd_proc(HWND::default(), WM_HELP, WPARAM(0), LPARAM(0)) };
        assert_eq!(help_res, LRESULT(1));
    }

    #[test]
    fn transient_bar_layout_flips_top_and_exposes_all_main_actions() {
        let work = RectI::new(0, 0, 1920, 1080);
        let (_, bar_on_top) = compute_transient_window_layout(
            400,
            240,
            PixelRect::new(600, 860, 400, 240),
            work,
            1.0,
            1.0,
            TransientOverlayMode::Translate,
            true,
        );
        assert!(bar_on_top);

        let i18n = OverlayI18n::global();
        let (img_rc, bar_rc, btns) = build_transient_scene_layout(
            620.0,
            320.0,
            400,
            240,
            1.0,
            true,
            TransientOverlayMode::Translate,
            true,
            true,
            false,
            false,
            "Ctrl+T",
            i18n,
        );
        assert!(bar_rc.bottom < img_rc.top);
        let ids: Vec<TransientActionId> = btns.iter().map(|b| b.id).collect();
        assert!(ids.contains(&TransientActionId::ToggleOrigTrans));
        assert!(ids.contains(&TransientActionId::PeekOriginal));
        assert!(ids.contains(&TransientActionId::TargetLang));
        assert!(ids.contains(&TransientActionId::Copy));
        assert!(ids.contains(&TransientActionId::CopyTranslatedImg));
        assert!(ids.contains(&TransientActionId::SaveTranslatedImg));
        assert!(ids.contains(&TransientActionId::OpenWorkbench));
        assert!(ids.contains(&TransientActionId::PinToDesktop));
        assert!(ids.contains(&TransientActionId::Close));
    }

    #[test]
    fn open_snapshot_in_workbench_preserves_image_boxes_and_translation() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let src_img = OcrImage {
            width: 64,
            height: 48,
            format: OcrPixelFormat::Bgra8,
            data: vec![210; 64 * 48 * 4],
        };
        let tr_img = OcrImage {
            width: 64,
            height: 48,
            format: OcrPixelFormat::Bgra8,
            data: vec![140; 64 * 48 * 4],
        };
        let snap = PromotionSnapshot {
            source_image: src_img,
            screen_rect: PixelRect::new(100, 100, 64, 48),
            ocr_lines: vec![OcrResult::new("Hello World", 0.99, PixelRect::new(4, 6, 50, 16))],
            qr_codes: vec![],
            engine_sources: vec![],
            ocr_elapsed_ms: 19,
            translated_image: Some(tr_img),
            translated_text: "你好世界".to_string(),
            target_lang: "zh-CN".to_string(),
            provider_used: "mock".to_string(),
            showing_translation: true,
        };
        assert!(open_snapshot_in_workbench(&snap));
        if let Ok(mut g) = global_ocr_result_window().lock() {
            assert_eq!(g.image.as_ref().map(|i| (i.width, i.height)), Some((64, 48)));
            assert_eq!(g.ocr_line_boxes.len(), 1);
            assert_eq!(g.ocr_line_boxes[0].text, "Hello World");
            assert!(g.showing_translated);
            assert_eq!(g.target_lang_label, "zh-CN");
            assert_eq!(g.translate_state.translated_lines, vec!["你好世界".to_string()]);
            assert!(g.translate_state.rendered_translated.is_some());
            g.close();
            crate::native_win::destroy_native_window("ocr_result_window", &mut g.hwnd_raw);
        }
    }
}
