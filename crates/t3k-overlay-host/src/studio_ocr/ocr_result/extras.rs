//! OCR 独立结果窗扩展能力子模块 (`studio_ocr/ocr_result/extras.rs`)：
//! - 最近 20 条识别历史快照队列 (`OcrHistoryEntry`) 与支持暗色主题 + `[HH:MM]` 时间戳的 `TrackPopupMenu`；
//! - 净化复制 (`Clean Copy`)、本地简繁对照表兜底、桌面文字贴图卡片生成；
//! - 译图块双击内联改字自动折行重绘（同步 `translated_text` 与活动历史快照）；
//! - 完整 `ocr.showResult` / `ocr.openResultWindow` IPC 载荷解析（含 `translatedImage` 支持）；
//! - 统一委托 P1 RPC (`rpc_actions.rs`)、剪贴板/导出 (`clipboard_export.rs`) 与几何记忆 (`geometry.rs`)。

use std::sync::OnceLock;

use serde_json::Value;
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectF};
use t3k_ocr::types::{FloatRect, OcrImage, OcrPageExtraction, OcrResult, PixelRect};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_CHECKED, MF_STRING, TPM_LEFTALIGN, TPM_NONOTIFY,
    TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenu,
};
use windows::core::{PCSTR, PCWSTR};

pub use super::clipboard_export::{export_document_via_worker, save_translated_image_via_worker};
pub use super::rpc_actions::{
    consume_pending_roi_result, consume_pending_text_translate_result, handle_drop_files,
    run_convert_chinese_script, toggle_text_pane_translation, trigger_roi_re_recognize,
};

use super::{FindMatchSpan, OcrResultWindow, geometry};
use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::capture::pin_windows::apply_restored_pins_from_ledger;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, to_wide_null,
    with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;
use crate::visual_snapshot::{composite_premul_onto, render_d2d_offscreen_premul};

/// 最大保留 OCR 历史快照条数（1:1 对齐 `main` 20 条上限）。
pub const MAX_OCR_HISTORY: usize = 20;

/// 二维码 / 条码热区项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrQrCodeHit {
    pub text: String,
    pub box_rect: PixelRect,
}

/// 扩展 OCR 识别载荷（完整承载 `main` 的全部扩展字段，含 `translatedImage` 预渲染译图）。
#[derive(Debug, Clone, Default)]
pub struct OcrExtractionExtras {
    pub qr_codes: Vec<OcrQrCodeHit>,
    pub engine_sources: Vec<String>,
    pub status_badge: String,
    pub status_detail: String,
    pub initial_translation: Vec<String>,
    pub auto_open_translated: bool,
    pub translated_image_path: String,
    pub translated_image_base64: String,
}

/// 历史快照条目（支持一键回切查看最近 20 条图文识别记录，含 `[HH:MM]` 时间标签）。
#[derive(Debug, Clone)]
pub struct OcrHistoryEntry {
    pub timestamp_ms: u64,
    pub timestamp_label: String,
    pub preview_title: String,
    pub active_engine: String,
    pub elapsed_ms: i64,
    pub image: Option<OcrImage>,
    pub lines: Vec<OcrResult>,
    pub qr_codes: Vec<OcrQrCodeHit>,
    pub status_badge: String,
    pub status_detail: String,
    pub translated_lines: Vec<String>,
}

/// 30px 画布上下文工具条动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasBarAction {
    RoiReOcr,
    VlmOcr,
    SpeakTts,
    LookupSearch,
    CopyTranslatedImg,
    SaveTranslatedImg,
}

#[derive(Debug, Clone)]
pub struct CanvasBarHitItem {
    pub action: CanvasBarAction,
    pub rect: FloatRect,
    pub label: String,
    pub active: bool,
    pub enabled: bool,
}

/// 底栏交互按钮枚举（覆盖升级胶囊/关闭/表格三按钮/复制/导出/关闭窗）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FooterButton {
    #[default]
    None,
    OfflineGuide,
    OfflineGuideDismiss,
    CopyTableTsv,
    CopyTableMd,
    ExportCsv,
    CopyAll,
    ExportMd,
    Close,
}

fn format_local_hh_mm() -> String {
    let st = unsafe { GetLocalTime() };
    format!("{:02}:{:02}", st.wHour, st.wMinute)
}

/// 动态调用 `uxtheme.dll` 私有序号 135 (`SetPreferredAppMode`) / 136 (`FlushMenuThemes`)
/// 同步 Win32 原生弹出菜单深浅主题（1:1 对齐 `main:WinUtils::applyNativeMenuTheme`）。
fn apply_native_menu_theme(is_dark: bool) {
    if cfg!(test) {
        return;
    }
    type FnSetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FnFlushMenuThemes = unsafe extern "system" fn();
    static UX_FUNCS: OnceLock<Option<(FnSetPreferredAppMode, FnFlushMenuThemes)>> = OnceLock::new();
    let funcs = *UX_FUNCS.get_or_init(|| unsafe {
        let dll = to_wide_null("uxtheme.dll");
        let hmod = GetModuleHandleW(PCWSTR(dll.as_ptr()))
            .or_else(|_| LoadLibraryW(PCWSTR(dll.as_ptr())))
            .ok()?;
        let p_mode = GetProcAddress(hmod, PCSTR(135usize as *const u8))?;
        let p_flush = GetProcAddress(hmod, PCSTR(136usize as *const u8))?;
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, FnSetPreferredAppMode>(
                p_mode,
            ),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, FnFlushMenuThemes>(p_flush),
        ))
    });
    if let Some((set_mode, flush)) = funcs {
        // 2 = ForceDark, 3 = ForceLight
        unsafe {
            let _ = set_mode(if is_dark { 2 } else { 3 });
            flush();
        }
    }
}

/// 将当前快照压入历史队列（最多保留 20 条，跳过重复空白快照）。
pub fn push_history_snapshot(win: &mut OcrResultWindow) {
    let raw_preview = win
        .ocr_lines
        .first()
        .map(|l| l.text.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| win.document.text_utf8().lines().next().unwrap_or(""));
    let normalized: String = raw_preview
        .chars()
        .map(|c| if matches!(c, '\r' | '\n' | '\t') { ' ' } else { c })
        .collect();
    let trimmed = normalized.trim();
    let preview_title = if trimmed.chars().count() > 26 {
        let head: String = trimmed.chars().take(26).collect();
        format!("{head}...")
    } else {
        trimmed.to_string()
    };

    let entry = OcrHistoryEntry {
        timestamp_ms: now_epoch_ms(),
        timestamp_label: format_local_hh_mm(),
        preview_title,
        active_engine: win.active_engine.clone(),
        elapsed_ms: win.elapsed_ms,
        image: win.image.clone(),
        lines: win.ocr_lines.clone(),
        qr_codes: win.qr_codes.clone(),
        status_badge: win.status_badge.clone(),
        status_detail: win.status_detail.clone(),
        translated_lines: win.translate_state.translated_lines.clone(),
    };
    win.history_entries.push_front(entry);
    while win.history_entries.len() > MAX_OCR_HISTORY {
        win.history_entries.pop_back();
    }
    win.active_history_index = 0;
}

/// 弹出顶栏 `[历史 (N)]` 原生菜单（同步暗色主题 + `[HH:MM]` 时间戳前缀，1:1 对齐 `main:1818-1836`）。
pub fn show_history_popup_menu(hwnd: HWND, win: &mut OcrResultWindow, client_x: i32, client_y: i32) {
    if win.history_entries.is_empty() || cfg!(test) {
        return;
    }
    let is_dark = OverlayThemeHub::global().snapshot().effective_dark;
    apply_native_menu_theme(is_dark);

    let Ok(hmenu) = (unsafe { CreatePopupMenu() }) else {
        return;
    };
    let i18n = OverlayI18n::global();
    for (idx, item) in win.history_entries.iter().enumerate() {
        let title = if item.preview_title.is_empty() {
            i18n.tr("(空白识别)", "(Empty)")
        } else {
            item.preview_title.clone()
        };
        let ts = if item.timestamp_label.is_empty() {
            "--:--"
        } else {
            item.timestamp_label.as_str()
        };
        let label = format!("[{ts}] {title}");
        let wide = to_wide_null(&label);
        let flags = if idx == win.active_history_index {
            MF_STRING | MF_CHECKED
        } else {
            MF_STRING
        };
        unsafe {
            let _ = AppendMenuW(hmenu, flags, idx + 1, PCWSTR(wide.as_ptr()));
        }
    }
    let mut pt = POINT {
        x: client_x,
        y: client_y,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }
    let cmd = unsafe {
        TrackPopupMenu(
            hmenu,
            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            Some(0),
            hwnd,
            None,
        )
    };
    unsafe {
        let _ = DestroyMenu(hmenu);
    }
    if cmd.0 > 0 {
        let idx = (cmd.0 as usize).saturating_sub(1);
        restore_history_snapshot(win, idx);
    }
}

/// 回切历史快照索引（不重复压入新历史项）。
pub fn restore_history_snapshot(win: &mut OcrResultWindow, idx: usize) -> bool {
    let Some(entry) = win.history_entries.get(idx).cloned() else {
        return false;
    };
    let Some(img) = entry.image else {
        return false;
    };
    win.active_history_index = idx;
    let page = OcrPageExtraction {
        lines: entry.lines,
        active_engine: entry.active_engine,
        elapsed_ms: entry.elapsed_ms,
        ..Default::default()
    };
    let extras = OcrExtractionExtras {
        qr_codes: entry.qr_codes,
        status_badge: entry.status_badge,
        status_detail: entry.status_detail,
        initial_translation: entry.translated_lines,
        auto_open_translated: false,
        ..Default::default()
    };
    win.load_extraction_internal(img, page, extras, false);
    true
}

/// 净化复制（过滤控制空白、修剪行尾空白、折叠连续多余空行）。
pub fn clean_text_for_copy(raw: &str) -> String {
    let mut out_lines: Vec<String> = Vec::new();
    let mut prev_blank = false;
    for raw_line in raw.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
        let cleaned: String = raw_line
            .chars()
            .filter(|&c| !c.is_control() || c == '\t')
            .collect();
        let mut collapsed = String::with_capacity(cleaned.len());
        let mut prev_ws = false;
        for ch in cleaned.trim().chars() {
            if ch == ' ' || ch == '\t' || ch == '\u{3000}' {
                if !prev_ws {
                    collapsed.push(' ');
                    prev_ws = true;
                }
            } else {
                collapsed.push(ch);
                prev_ws = false;
            }
        }
        if collapsed.is_empty() {
            if !prev_blank && !out_lines.is_empty() {
                prev_blank = true;
            }
        } else {
            if prev_blank {
                out_lines.push(String::new());
                prev_blank = false;
            }
            out_lines.push(collapsed);
        }
    }
    out_lines.join("\n")
}

/// 执行「净化复制」并提示状态。
pub fn run_clean_copy(win: &mut OcrResultWindow) -> bool {
    let i18n = OverlayI18n::global();
    let raw = win.resolve_effective_copy_text();
    let cleaned = clean_text_for_copy(&raw);
    if cleaned.is_empty() {
        win.set_transient_notice(i18n.tr("未识别到文字", "No text recognized"), 1600);
        return false;
    }
    let ok = write_unicode_text_to_clipboard(&cleaned);
    win.copied_succeeded = ok;
    if ok {
        win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1600);
        win.arm_feedback_timer(1650);
    }
    let msg = if ok {
        i18n.tr("已净化并复制", "Cleaned & copied")
    } else {
        i18n.tr("复制失败", "Copy failed")
    };
    win.set_transient_notice(msg, 1800);
    if win.visible {
        let _ = win.render_workbench_window();
    }
    ok
}

/// 离线无管道时的轻量高频简繁回退表（在线态一律优先走 P1 `translate.convertChineseScript` OpenCC 完整词库）。
const SIMP_TRAD_PAIRS: &[(char, char)] = &[
    ('国', '國'), ('体', '體'), ('发', '發'), ('电', '電'), ('脑', '腦'), ('软', '軟'),
    ('网', '網'), ('页', '頁'), ('图', '圖'), ('书', '書'), ('写', '寫'), ('读', '讀'),
    ('说', '說'), ('话', '話'), ('语', '語'), ('学', '學'), ('习', '習'), ('问', '問'),
    ('题', '題'), ('关', '關'), ('闭', '閉'), ('开', '開'), ('启', '啟'), ('动', '動'),
    ('态', '態'), ('机', '機'), ('设', '設'), ('选', '選'), ('择', '擇'), ('项', '項'),
    ('录', '錄'), ('档', '檔'), ('夹', '夾'), ('编', '編'), ('辑', '輯'), ('复', '複'),
    ('制', '製'), ('贴', '貼'), ('删', '刪'), ('销', '銷'), ('还', '還'), ('导', '導'),
    ('译', '譯'), ('简', '簡'), ('转', '轉'), ('换', '換'), ('识', '識'), ('别', '別'),
    ('历', '歷'), ('记', '記'), ('标', '標'), ('注', '註'), ('画', '畫'), ('笔', '筆'),
    ('线', '線'), ('条', '條'), ('点', '點'), ('击', '擊'), ('键', '鍵'), ('盘', '盤'),
    ('数', '數'), ('据', '據'), ('库', '庫'), ('区', '區'), ('块', '塊'), ('对', '對'),
    ('显', '顯'), ('隐', '隱'), ('锁', '鎖'), ('进', '進'), ('务', '務'), ('统', '統'),
    ('应', '應'), ('户', '戶'), ('权', '權'), ('时', '時'), ('间', '間'), ('长', '長'),
    ('宽', '寬'), ('实', '實'), ('现', '現'), ('验', '驗'), ('证', '證'), ('测', '測'),
    ('试', '試'), ('错', '錯'), ('误', '誤'), ('确', '確'), ('认', '認'), ('会', '會'),
    ('议', '議'), ('员', '員'), ('业', '業'), ('产', '產'), ('质', '質'), ('风', '風'),
    ('险', '險'), ('经', '經'), ('济', '濟'), ('银', '銀'), ('账', '賬'), ('号', '號'),
    ('码', '碼'), ('钥', '鑰'), ('签', '簽'), ('联', '聯'), ('邮', '郵'), ('车', '車'),
    ('飞', '飛'), ('场', '場'), ('医', '醫'), ('药', '藥'), ('师', '師'), ('欢', '歡'),
    ('谢', '謝'), ('请', '請'), ('让', '讓'), ('给', '給'), ('这', '這'), ('个', '個'),
    ('们', '們'), ('为', '為'), ('与', '與'), ('从', '從'), ('来', '來'), ('过', '過'),
    ('没', '沒'), ('无', '無'), ('万', '萬'), ('亿', '億'), ('双', '雙'), ('单', '單'),
    ('总', '總'), ('结', '結'), ('构', '構'), ('层', '層'), ('级', '級'), ('类', '類'),
    ('规', '規'), ('则', '則'), ('范', '範'), ('围', '圍'), ('处', '處'), ('执', '執'),
    ('调', '調'), ('优', '優'), ('稳', '穩'), ('灵', '靈'), ('极', '極'), ('轻', '輕'),
    ('纯', '純'), ('净', '淨'), ('华', '華'), ('东', '東'), ('广', '廣'), ('苏', '蘇'),
    ('汉', '漢'), ('龙', '龍'), ('马', '馬'), ('鸟', '鳥'), ('鱼', '魚'), ('虫', '蟲'),
    ('门', '門'), ('专', '專'), ('传', '傳'), ('备', '備'), ('储', '儲'), ('变', '變'),
    ('声', '聲'), ('听', '聽'), ('视', '視'), ('频', '頻'), ('乐', '樂'), ('艺', '藝'),
    ('术', '術'), ('环', '環'), ('节', '節'), ('约', '約'), ('资', '資'),
];

pub fn toggle_simp_trad_local(input: &str) -> (String, bool) {
    let mut simp_hits = 0usize;
    let mut trad_hits = 0usize;
    for ch in input.chars() {
        for &(s, t) in SIMP_TRAD_PAIRS {
            if ch == s {
                simp_hits += 1;
            } else if ch == t {
                trad_hits += 1;
            }
        }
    }
    let to_trad = simp_hits >= trad_hits;
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        let mapped = SIMP_TRAD_PAIRS
            .iter()
            .find_map(|&(s, t)| {
                if to_trad && ch == s {
                    Some(t)
                } else if !to_trad && ch == t {
                    Some(s)
                } else {
                    None
                }
            })
            .unwrap_or(ch);
        out.push(mapped);
    }
    (out, to_trad)
}

/// 将当前文本渲染为高保真主题玻璃文字贴图卡片并 0ms 升格为常驻桌面贴图（`Text` 模式或无原图）。
pub fn promote_text_card_to_pin(win: &mut OcrResultWindow) -> bool {
    let text = win.resolve_effective_copy_text();
    if text.trim().is_empty() {
        return false;
    }
    let s = win.dpi_scale.clamp(1.0, 3.0);
    let card_w = (460.0 * s).round() as u32;
    let line_est = text.lines().count().clamp(2, 26) as f32;
    let card_h = ((line_est * 24.0 + 48.0) * s).clamp(140.0 * s, 720.0 * s).round() as u32;

    let pal = OverlayThemeHub::global().current_palette();
    let img_opt = with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, card_w, card_h, |rt| {
            unsafe {
                rt.Clear(Some(&color_to_d2d(pal.panel_bg)));
                if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(pal.accent_border), None) {
                    rt.DrawRectangle(
                        &rect_f(1.0, 1.0, card_w as f32 - 1.0, card_h as f32 - 1.0),
                        &br,
                        2.0,
                        None,
                    );
                }
            }
            let opts = TextDrawOptions {
                wrap: true,
                ellipsis: true,
                allow_rtl: true,
                respect_text_scale: false,
                ..Default::default()
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &text,
                RectF::new(
                    18.0 * s,
                    16.0 * s,
                    card_w as f32 - 18.0 * s,
                    card_h as f32 - 16.0 * s,
                ),
                pal.primary_text,
                (14.0 * s).max(12.0),
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                &opts,
            );
        })
        .ok()
    })
    .flatten();

    let buf = img_opt.unwrap_or_else(|| {
        ImageBuf::new_zeroed(card_w, card_h, PixelFormat::Bgra8Premul)
            .expect("alloc fallback text pin card")
    });
    let pin_id = (win.window_rect.x as u64 & 0xFFFF)
        .wrapping_mul(1_000_003)
        .wrapping_add(win.generation_token)
        .wrapping_add(7)
        .max(1);
    let entry = RestoredPinEntry {
        record: LedgerPinRecord {
            pin_id,
            rect: LedgerRectDto {
                x: win.window_rect.x + 28,
                y: win.window_rect.y + 52,
                width: card_w as i32,
                height: card_h as i32,
            },
            dpi: (96.0 * s).round() as u32,
            opacity: 1.0,
            zoom_scale: 1.0,
            collapsed: false,
            locked: false,
            click_through: false,
            group_id: String::new(),
            note_text: text,
            shm_mapping_name: String::new(),
            sidecar_key: String::new(),
            width: card_w,
            height: card_h,
            stride: card_w * 4,
            color_profile_crc: 0,
            ..Default::default()
        },
        image: buf,
        no_activate: true,
    };
    apply_restored_pins_from_ledger(&[entry]);
    win.close();
    true
}

/// 执行画布 30px 上下文工具条操作（ROI 重识 / AI VLM / TTS 朗读 / 查词 / 复制译图 PNG+DIB / 保存译图 PNG+JPG）。
pub fn dispatch_canvas_bar_action(win: &mut OcrResultWindow, action: CanvasBarAction) {
    let i18n = OverlayI18n::global();
    match action {
        CanvasBarAction::RoiReOcr => {
            win.roi_selecting = !win.roi_selecting;
            win.set_transient_notice(
                if win.roi_selecting {
                    i18n.tr("请在原图拖拽框选局部区域重识 · Esc 退出", "Drag ROI to re-recognize (Esc to cancel)")
                } else {
                    i18n.tr("已取消局部重识", "ROI re-OCR cancelled")
                },
                2400,
            );
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        CanvasBarAction::VlmOcr => {
            super::rpc_actions::trigger_vlm_ocr(win);
        }
        CanvasBarAction::SpeakTts => {
            super::rpc_actions::trigger_speak_tts(win);
        }
        CanvasBarAction::LookupSearch => {
            super::rpc_actions::trigger_lookup_search(win);
        }
        CanvasBarAction::CopyTranslatedImg => {
            if let Some(buf) = win.active_canvas_image_buf().cloned() {
                let ok = super::clipboard_export::write_image_png_and_dib24_to_clipboard(&buf);
                win.set_transient_notice(
                    if ok {
                        i18n.tr("已复制译图", "Translated image copied")
                    } else {
                        i18n.tr("复制译图失败", "Copy translated image failed")
                    },
                    1800,
                );
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        CanvasBarAction::SaveTranslatedImg => {
            save_translated_image_via_worker(win);
        }
    }
}

/// 译图块双击内联改字提交：自动换行重绘译文块，并同步 `translated_lines`、`translated_text` 与活动历史快照！
pub fn commit_inline_translated_block_edit(win: &mut OcrResultWindow, commit: bool) {
    let Some(idx) = win.editing_translated_block.take() else {
        return;
    };
    let new_text = std::mem::take(&mut win.editing_translated_text);
    win.inline_edit_caret = 0;
    win.inline_edit_select_all = false;
    win.cached_inline_edit_rect = FloatRect::default();
    if !commit {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if idx >= win.translate_state.translated_lines.len() && idx < win.ocr_line_boxes.len() {
        win.translate_state
            .translated_lines
            .resize(win.ocr_line_boxes.len(), String::new());
    }
    if idx < win.translate_state.translated_lines.len() {
        win.translate_state.translated_lines[idx] = new_text.clone();
        // 同步重建 translated_text 与活动历史快照（1:1 对齐 main:1895-1906）
        let rebuilt = win
            .translate_state
            .translated_lines
            .iter()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        win.document.translation_pane.translated_text = rebuilt;
        if let Some(entry) = win.history_entries.get_mut(win.active_history_index) {
            entry.translated_lines = win.translate_state.translated_lines.clone();
        }
        if let (Some(lb), Some(base_img)) = (
            win.ocr_line_boxes.get(idx).cloned(),
            win.translate_state
                .rendered_translated
                .clone()
                .or_else(|| win.cached_source_bgra.clone()),
        ) && let Some(updated) = repaint_translated_block_on_image(&base_img, &lb, &new_text)
        {
            win.translate_state.rendered_translated = Some(updated);
        }
        let i18n = OverlayI18n::global();
        win.set_transient_notice(i18n.tr("译文块已更新", "Block updated"), 1800);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

/// 在译图上按自动换行与自适应缩字重绘单个译文块（杜绝截断省略号）。
pub(crate) fn repaint_translated_block_on_image(
    base: &ImageBuf,
    lb: &OcrLineBox,
    text: &str,
) -> Option<ImageBuf> {
    let w = base.width().max(1);
    let h = base.height().max(1);
    let mut out = base.convert_to(PixelFormat::Bgra8Premul);
    let rx = lb.rect.left.clamp(0, w as i32 - 1);
    let ry = lb.rect.top.clamp(0, h as i32 - 1);
    let rw = lb.rect.width().clamp(12, w as i32 - rx) as u32;
    let rh = lb.rect.height().clamp(12, h as i32 - ry) as u32;
    let sample_idx = ((ry as usize) * out.stride() + (rx as usize) * 4)
        .min(out.as_bytes().len().saturating_sub(4));
    let px = &out.as_bytes()[sample_idx..sample_idx + 4];
    let bg_col = ColorF::rgb_u8(px[2], px[1], px[0], 0.97);
    let luma = 0.299 * (px[2] as f32) + 0.587 * (px[1] as f32) + 0.114 * (px[0] as f32);
    let fg_col = if luma > 135.0 {
        ColorF::from_hex(0x111827, 1.0)
    } else {
        ColorF::from_hex(0xF8FAFC, 1.0)
    };
    let patch = with_overlay_gfx(|gfx| {
        // 动态拟合字号：按块宽高自动折行测算，装不下时逐步缩字直至完整容纳
        let max_w = (rw as f32 - 4.0).max(8.0);
        let max_h = (rh as f32 - 2.0).max(8.0);
        let i18n = OverlayI18n::global();
        let mut font_px = ((rh as f32) * 0.68).clamp(11.8, 40.0);
        if !text.is_empty() {
            let wide: Vec<u16> = text.encode_utf16().collect();
            for _ in 0..8 {
                if let Ok(fmt) = gfx.create_text_format_styled_raw(
                    i18n.preferred_font_family(),
                    i18n.dwrite_locale(),
                    font_px,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    i18n.is_rtl(),
                    true,
                    false,
                ) && let Ok(layout) =
                    unsafe { gfx.dwrite_factory.CreateTextLayout(&wide, &fmt, max_w, 4096.0) }
                {
                    let mut tm = Default::default();
                    if unsafe { layout.GetMetrics(&mut tm) }.is_ok()
                        && (tm.height <= max_h + 1.5 || font_px <= 12.0)
                    {
                        break;
                    }
                }
                font_px = (font_px * 0.86).max(11.8);
            }
        }
        render_d2d_offscreen_premul(gfx, rw, rh, |rt| {
            unsafe {
                rt.Clear(Some(&color_to_d2d(bg_col)));
            }
            let opts = TextDrawOptions {
                wrap: true,
                ellipsis: false,
                allow_rtl: true,
                respect_text_scale: false,
                ..Default::default()
            };
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                text,
                RectF::new(2.0, 1.0, rw as f32 - 2.0, rh as f32 - 1.0),
                fg_col,
                font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &opts,
            );
        })
        .ok()
    })
    .flatten()?;
    composite_premul_onto(&mut out, &patch, rx, ry);
    Some(out)
}

/// 当 `autoOpenTranslated` 仅携带 `initialTranslation` 未附预渲染图时，合成可即刻展示的译图。
pub(crate) fn synthesize_translated_image_from_lines(
    source: &ImageBuf,
    boxes: &[OcrLineBox],
    translated_lines: &[String],
) -> Option<ImageBuf> {
    if boxes.is_empty() || translated_lines.is_empty() {
        return None;
    }
    let mut img = source.convert_to(PixelFormat::Bgra8Premul);
    for (idx, lb) in boxes.iter().enumerate() {
        if let Some(tr) = translated_lines.get(idx)
            && !tr.trim().is_empty()
            && let Some(next) = repaint_translated_block_on_image(&img, lb, tr)
        {
            img = next;
        }
    }
    Some(img)
}

pub(crate) fn decode_translated_image_from_extras(path: &str, b64: &str) -> Option<ImageBuf> {
    if !path.trim().is_empty()
        && let Some(buf) = decode_image_file_wic(path.trim())
    {
        return Some(buf);
    }
    let raw_b64 = b64
        .trim()
        .split_once(";base64,")
        .map(|(_, s)| s)
        .unwrap_or_else(|| b64.trim());
    if raw_b64.is_empty() {
        return None;
    }
    let bytes = decode_base64_bytes(raw_b64)?;
    // 若为 PNG/JPG 编码流，先落临时文件交 WIC 解码后立即清理
    if bytes.starts_with(b"\x89PNG") || bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        let ext = if bytes.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let tmp = std::env::temp_dir().join(format!(
            "t3k_ocr_tr_img_{}_{}.{ext}",
            std::process::id(),
            now_epoch_ms()
        ));
        if std::fs::write(&tmp, &bytes).is_ok() {
            let decoded = decode_image_file_wic(tmp.to_string_lossy().as_ref());
            let _ = std::fs::remove_file(&tmp);
            return decoded;
        }
    }
    None
}

/// 窗口几何持久化兼容入口（委托 `geometry::persist_window_geometry_delta`）。
pub fn persist_window_geometry(win: &OcrResultWindow) {
    geometry::persist_window_geometry_delta(win, win.resize_move_start_rect);
}

/// 统一 `regex::Regex` 查找接口（彻底消灭查找与替换双引擎分裂）。
pub fn find_regex_matches_in_rows(
    win: &OcrResultWindow,
    pattern: &str,
) -> Result<Vec<FindMatchSpan>, ()> {
    win.document.find_regex_matches(pattern, true).map(|spans| {
        spans
            .into_iter()
            .map(|(row_idx, byte_start, byte_end)| FindMatchSpan {
                row_idx,
                byte_start,
                byte_end,
            })
            .collect()
    })
}

/// 完整解析后的 `ocr.showResult` / `ocr.openResultWindow` IPC 载荷。
#[derive(Debug, Clone)]
pub struct OcrShowResultPayload {
    pub text: String,
    pub width: u32,
    pub height: u32,
    pub image_path: String,
    pub image_base64: String,
    pub lines: Vec<OcrResult>,
    pub active_engine: String,
    pub elapsed_ms: i64,
    pub extras: OcrExtractionExtras,
}

pub fn decode_base64_bytes(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

pub fn parse_pixel_rect_value(v: &Value) -> PixelRect {
    if let (Some(x), Some(y), Some(w), Some(h)) = (
        v.get("x").and_then(Value::as_i64),
        v.get("y").and_then(Value::as_i64),
        v.get("width").and_then(Value::as_i64),
        v.get("height").and_then(Value::as_i64),
    ) {
        return PixelRect::new(x as i32, y as i32, w.max(0) as i32, h.max(0) as i32);
    }
    if let (Some(l), Some(t), Some(r), Some(b)) = (
        v.get("left").and_then(Value::as_i64),
        v.get("top").and_then(Value::as_i64),
        v.get("right").and_then(Value::as_i64),
        v.get("bottom").and_then(Value::as_i64),
    ) {
        return PixelRect::new(l as i32, t as i32, (r - l).max(0) as i32, (b - t).max(0) as i32);
    }
    PixelRect::default()
}

pub fn parse_ocr_lines_payload(payload: &Value, fallback_text: &str) -> Vec<OcrResult> {
    if let Some(arr) = payload.get("lines").and_then(Value::as_array) {
        let mut out = Vec::with_capacity(arr.len());
        for item in arr {
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let conf = item
                .get("confidence")
                .and_then(Value::as_f64)
                .unwrap_or(0.95) as f32;
            let rect = item
                .get("boxRect")
                .or_else(|| item.get("rect"))
                .or_else(|| item.get("box"))
                .map(parse_pixel_rect_value)
                .unwrap_or_default();
            let mut row = OcrResult::new(text, conf, rect);
            if let Some(cboxes) = item.get("charBoxes").and_then(Value::as_array) {
                row.char_boxes = cboxes.iter().map(parse_pixel_rect_value).collect();
            }
            if let Some(rid) = item.get("layoutRegionId").and_then(Value::as_i64) {
                row.layout_region_id = rid as i32;
            }
            if let Some(aid) = item.get("alignedRowId").and_then(Value::as_i64) {
                row.aligned_row_id = aid as i32;
            }
            out.push(row);
        }
        return out;
    }
    if !fallback_text.is_empty() {
        return fallback_text
            .lines()
            .enumerate()
            .map(|(idx, line)| {
                OcrResult::new(
                    line.to_string(),
                    0.95,
                    PixelRect::new(24, 24 + (idx as i32) * 32, 320, 24),
                )
            })
            .collect();
    }
    Vec::new()
}

pub fn parse_ocr_show_result_payload(payload: &Value) -> OcrShowResultPayload {
    let text = payload
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let width = payload.get("width").and_then(Value::as_u64).unwrap_or(640) as u32;
    let height = payload.get("height").and_then(Value::as_u64).unwrap_or(480) as u32;
    let image_path = payload
        .get("imagePath")
        .or_else(|| payload.get("path"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let image_base64 = payload
        .get("bgraBase64")
        .or_else(|| payload.get("imageBase64"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let lines = parse_ocr_lines_payload(payload, &text);
    let active_engine = payload
        .get("activeEngine")
        .or_else(|| payload.get("engine"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let elapsed_ms = payload
        .get("elapsedMs")
        .and_then(Value::as_i64)
        .unwrap_or(0);

    let qr_codes = payload
        .get("qrCodes")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|q| {
                    let qt = q.get("text").and_then(Value::as_str)?.trim().to_string();
                    if qt.is_empty() {
                        return None;
                    }
                    let br = q
                        .get("boundingBox")
                        .or_else(|| q.get("boxRect"))
                        .or_else(|| q.get("rect"))
                        .map(parse_pixel_rect_value)
                        .unwrap_or_default();
                    Some(OcrQrCodeHit {
                        text: qt,
                        box_rect: br,
                    })
                })
                .collect()
        })
        .unwrap_or_default();

    let engine_sources = payload
        .get("engineSources")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.get("id").and_then(Value::as_str).map(str::to_string))
                })
                .filter(|s| !s.trim().is_empty())
                .collect()
        })
        .unwrap_or_default();

    let status_badge = payload
        .get("statusBadge")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let status_detail = payload
        .get("statusDetail")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let initial_translation = payload
        .get("initialTranslation")
        .or_else(|| payload.get("translatedLines"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_str().unwrap_or("").to_string())
                .collect()
        })
        .or_else(|| {
            payload
                .get("initialTranslation")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.lines().map(str::to_string).collect())
        })
        .unwrap_or_default();
    let auto_open_translated = payload
        .get("autoOpenTranslated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut translated_image_path = payload
        .get("translatedImagePath")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut translated_image_base64 = payload
        .get("translatedImageBase64")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if translated_image_path.is_empty()
        && translated_image_base64.is_empty()
        && let Some(ti) = payload.get("translatedImage").and_then(Value::as_str)
    {
        let t = ti.trim();
        if t.contains(";base64,") || t.len() > 260 {
            translated_image_base64 = t.to_string();
        } else if !t.is_empty() {
            translated_image_path = t.to_string();
        }
    }

    OcrShowResultPayload {
        text,
        width,
        height,
        image_path,
        image_base64,
        lines,
        active_engine,
        elapsed_ms,
        extras: OcrExtractionExtras {
            qr_codes,
            engine_sources,
            status_badge,
            status_detail,
            initial_translation,
            auto_open_translated,
            translated_image_path,
            translated_image_base64,
        },
    }
}

pub fn build_ocr_image_from_payload(
    width: u32,
    height: u32,
    image_path: &str,
    image_base64: &str,
) -> OcrImage {
    if !image_path.trim().is_empty()
        && let Some(buf) = decode_image_file_wic(image_path.trim())
    {
        let straight = buf.convert_to(PixelFormat::Bgra8Straight);
        return OcrImage {
            width: straight.width(),
            height: straight.height(),
            format: t3k_ocr::types::OcrPixelFormat::Bgra8,
            data: straight.as_bytes().to_vec(),
        };
    }
    let w = width.max(16);
    let h = height.max(16);
    let expected = (w as usize) * (h as usize) * 4;
    if !image_base64.trim().is_empty()
        && let Some(raw) = decode_base64_bytes(image_base64.trim())
        && raw.len() >= expected
    {
        return OcrImage {
            width: w,
            height: h,
            format: t3k_ocr::types::OcrPixelFormat::Bgra8,
            data: raw[..expected].to_vec(),
        };
    }
    OcrImage {
        width: w,
        height: h,
        format: t3k_ocr::types::OcrPixelFormat::Bgra8,
        data: vec![240; expected],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::workbench_pane;
    use t3k_ocr::types::OcrPixelFormat;

    #[test]
    fn ocr_history_20_cap_simp_trad_clean_copy_and_regex_mode_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 400,
            height: 240,
            format: OcrPixelFormat::Bgra8,
            data: vec![240; 400 * 240 * 4],
        };

        for i in 0..23 {
            let page = OcrPageExtraction {
                lines: vec![OcrResult::new(
                    format!("简体测试文档 {i} 号"),
                    0.98,
                    PixelRect::new(10, 10, 200, 26),
                )],
                active_engine: "windows_ocr".to_string(),
                elapsed_ms: 15,
                ..Default::default()
            };
            win.open_with_extraction(img.clone(), page);
        }
        assert_eq!(win.history_entries.len(), MAX_OCR_HISTORY);
        assert!(win.document.text_utf8().contains("22"));
        assert!(!win.history_entries[0].timestamp_label.is_empty());
        assert!(restore_history_snapshot(&mut win, 1));
        assert!(win.document.text_utf8().contains("21"));

        // 简繁互转保留行级溯源 + Undo 还原
        let prev_ids = win.document.ocr_lines_for_text_row(0);
        assert!(run_convert_chinese_script(&mut win));
        assert!(win.document.text_utf8().contains("簡體測試"));
        assert_eq!(win.document.ocr_lines_for_text_row(0), prev_ids);
        assert!(win.document.undo());
        assert!(win.document.text_utf8().contains("简体测试"));

        // 净化复制去控制符、行尾空白与多余空行
        let cleaned = clean_text_for_copy("  Hello   world \r\n\r\n\r\n\tNext   line  \x07\n");
        assert_eq!(cleaned, "Hello world\n\nNext line");

        // 开启正则模式支持 \d+ 匹配与替换，非法正则自动回退字面匹配不崩
        win.regex_mode = true;
        win.search_query = r"\d+".to_string();
        workbench_pane::recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(win.apply_search_replace(r"\d+", "99"), 1);
        assert!(win.document.text_utf8().contains("99"));

        win.search_query = "[unclosed".to_string();
        workbench_pane::recompute_find_matches(&mut win);
        assert!(win.find_matches.is_empty());

        // Split 分栏严格遵守 0.52 / 0.48
        win.view_mode = t3k_ocr::ui::result_window::OcrViewMode::Split;
        let cp = super::super::canvas_view::canvas_pane_rect_for_size(&win, 1000.0, 600.0);
        let wp = workbench_pane::workbench_pane_rect_for_size(&win, 1000.0, 600.0);
        assert!(cp.width() > wp.width());

        // 扩展载荷 + 译块内联编辑同步 translated_text 与历史快照
        let extras = OcrExtractionExtras {
            qr_codes: vec![OcrQrCodeHit {
                text: "https://tools3000.dev".to_string(),
                box_rect: PixelRect::new(20, 20, 80, 80),
            }],
            status_badge: "PP-OCR v6".to_string(),
            initial_translation: vec!["Initial Trans".to_string()],
            auto_open_translated: true,
            ..Default::default()
        };
        win.open_with_extraction_extras(
            img,
            OcrPageExtraction {
                lines: vec![OcrResult::new("Source", 0.99, PixelRect::new(10, 120, 120, 26))],
                ..Default::default()
            },
            extras,
        );
        assert!(win.showing_translated);
        assert_eq!(win.qr_codes.len(), 1);
        win.editing_translated_block = Some(0);
        win.editing_translated_text = "Edited Trans".to_string();
        commit_inline_translated_block_edit(&mut win, true);
        assert_eq!(win.translate_state.translated_lines[0], "Edited Trans");
        assert_eq!(win.document.translation_pane.translated_text, "Edited Trans");
        assert_eq!(win.history_entries[0].translated_lines[0], "Edited Trans");

        // 双文档隔离：译文模式复用译图缓存且撤销栈与原文隔离
        toggle_text_pane_translation(&mut win);
        assert!(win.document.translation_pane.showing_translated);
        assert_eq!(win.document.text_utf8(), "Edited Trans");
        assert!(!win.document.can_undo()); // 译文文档拥有独立撤销栈
        toggle_text_pane_translation(&mut win);
        assert!(!win.document.translation_pane.showing_translated);
        assert_eq!(win.document.text_utf8(), "Source");
        assert_eq!(win.document.ocr_lines_for_text_row(0), vec![0]); // 原文溯源完好无损

        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}
