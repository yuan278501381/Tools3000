//! OCR 独立结果窗扩展能力子模块 (`studio_ocr/ocr_result/extras.rs`)：
//! - 最近 20 条识别历史快照队列 (`OcrHistoryEntry`) 与原生 `TrackPopupMenuW` 切换菜单；
//! - `Text` 模式纯文本就地翻译（原/译双份可编辑文档切换）与桌面文字贴图卡片生成；
//! - 简繁互转 (`Simp/Trad`，可撤销事务) 与净化复制 (`Clean Copy`)；
//! - 30px 画布上下文工具条（ROI 局部重识接 `apply_roi_re_recognize` / VLM / TTS / 查词 / 复制译图 / 保存译图）；
//! - 译图块双击内联改字重绘、二维码绿框热区点击复制、`WM_DROPFILES` 拖入本地图片识图；
//! - 轻量正则查找引擎、窗口几何持久化与低精度引擎离线高精度引导胶囊。

use std::ffi::c_void;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectF, RectI, ThemePalette};
use t3k_logging::t3k_warn;
use t3k_ocr::types::{FloatRect, OcrImage, OcrPageExtraction, OcrResult, PixelRect};
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use t3k_system::fs_atomic::atomic_write_str;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, DestroyMenu, MF_CHECKED, MF_STRING, PostMessageW,
    TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_TOPALIGN, TrackPopupMenu,
};
use windows::core::PCWSTR;

use super::{
    FindMatchSpan, OcrResultWindow, WM_APP_OCR_ROI_DONE, WM_APP_OCR_TEXT_TRANSLATE_DONE,
    global_ocr_result_window, workbench_pane,
};
use crate::capture::collage_editor::decode_image_file_wic;
use crate::capture::inplace_translate_flow::OcrLineBox;
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::capture::pin_windows::apply_restored_pins_from_ledger;
use crate::ipc_client::OverlayIpcClient;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms,
    resolve_capture_save_dir, to_wide_null, with_overlay_gfx, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f};
use crate::theme_sync::OverlayThemeHub;
use crate::visual_snapshot::render_d2d_offscreen_premul;

/// 最大保留 OCR 历史快照条数（1:1 对齐 `main` 20 条上限）。
pub const MAX_OCR_HISTORY: usize = 20;

/// 二维码 / 条码热区项。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OcrQrCodeHit {
    pub text: String,
    pub box_rect: PixelRect,
}

/// 扩展 OCR 识别载荷（完整承载 `main` 的 7 项载荷字段防 IPC 丢弃）。
#[derive(Debug, Clone, Default)]
pub struct OcrExtractionExtras {
    pub qr_codes: Vec<OcrQrCodeHit>,
    pub engine_sources: Vec<String>,
    pub status_badge: String,
    pub status_detail: String,
    pub initial_translation: Vec<String>,
    pub auto_open_translated: bool,
}

/// 历史快照条目（支持一键回切查看最近 20 条图文识别记录）。
#[derive(Debug, Clone)]
pub struct OcrHistoryEntry {
    pub timestamp_ms: u64,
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

/// 底栏交互按钮枚举（用于悬停高亮与光标映射）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FooterButton {
    #[default]
    None,
    OfflineGuide,
    CopyAll,
    ExportMd,
    Close,
}

/// ROI 局部重识异步结果暂存槽。
static PENDING_ROI_RESULTS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<u64, (PixelRect, Vec<OcrResult>, String)>>,
> = std::sync::OnceLock::new();

/// 纯文本就地翻译异步结果暂存槽。
static PENDING_TEXT_TR_RESULTS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<(u64, u64), Result<(String, String), String>>>,
> = std::sync::OnceLock::new();

/// 将当前快照压入历史队列（最多保留 20 条，跳过重复空白快照）。
pub fn push_history_snapshot(win: &mut OcrResultWindow) {
    let preview_title = win
        .ocr_lines
        .first()
        .map(|l| l.text.trim().chars().take(28).collect::<String>())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            win.document
                .text_utf8()
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .chars()
                .take(28)
                .collect()
        });
    let entry = OcrHistoryEntry {
        timestamp_ms: now_epoch_ms(),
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

/// 弹出顶栏 `[历史 (N)]` 原生 `TrackPopupMenu` 菜单并切换至选中历史快照。
pub fn show_history_popup_menu(hwnd: HWND, win: &mut OcrResultWindow, client_x: i32, client_y: i32) {
    if win.history_entries.is_empty() || cfg!(test) {
        return;
    }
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
        let label = format!("#{}  {}  [{}]", idx + 1, title, item.active_engine);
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

/// 净化复制（过滤控制空白、修剪行尾空白、折叠连续多余空行）后写入剪贴板。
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
    let msg = if ok {
        win.copied_feedback_until_ms = now_epoch_ms().saturating_add(1600);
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

/// 常用高频简繁对照表（用于离线/无管道本地即时简繁互转，线上可由 P1 OpenCC 增强）。
const SIMP_TRAD_PAIRS: &[(char, char)] = &[
    ('国', '國'), ('体', '體'), ('发', '發'), ('电', '電'), ('脑', '腦'), ('软', '軟'),
    ('件', '件'), ('网', '網'), ('页', '頁'), ('面', '面'), ('图', '圖'), ('书', '書'),
    ('写', '寫'), ('读', '讀'), ('说', '說'), ('话', '話'), ('语', '語'), ('言', '言'),
    ('学', '學'), ('习', '習'), ('问', '問'), ('题', '題'), ('答', '答'), ('关', '關'),
    ('闭', '閉'), ('开', '開'), ('启', '啟'), ('动', '動'), ('态', '態'), ('机', '機'),
    ('器', '器'), ('设', '設'), ('置', '置'), ('选', '選'), ('择', '擇'), ('项', '項'),
    ('目', '目'), ('录', '錄'), ('文', '文'), ('档', '檔'), ('夹', '夾'), ('编', '編'),
    ('辑', '輯'), ('复', '複'), ('制', '製'), ('粘', '粘'), ('贴', '貼'), ('删', '刪'),
    ('除', '除'), ('撤', '撤'), ('销', '銷'), ('还', '還'), ('原', '原'), ('导', '導'),
    ('出', '出'), ('入', '入'), ('译', '譯'), ('翻', '翻'), ('简', '簡'), ('繁', '繁'),
    ('转', '轉'), ('换', '換'), ('识', '識'), ('别', '別'), ('历', '歷'), ('史', '史'),
    ('记', '記'), ('屏', '屏'), ('幕', '幕'), ('截', '截'), ('窗', '窗'), ('标', '標'),
    ('注', '註'), ('画', '畫'), ('笔', '筆'), ('线', '線'), ('条', '條'), ('点', '點'),
    ('击', '擊'), ('键', '鍵'), ('盘', '盤'), ('鼠', '鼠'), ('数', '數'), ('据', '據'),
    ('库', '庫'), ('表', '表'), ('格', '格'), ('区', '區'), ('域', '域'), ('块', '塊'),
    ('对', '對'), ('照', '照'), ('显', '顯'), ('示', '示'), ('隐', '隱'), ('藏', '藏'),
    ('锁', '鎖'), ('定', '定'), ('解', '解'), ('进', '進'), ('程', '程'), ('服', '服'),
    ('务', '務'), ('系', '系'), ('统', '統'), ('应', '應'), ('用', '用'), ('户', '戶'),
    ('权', '權'), ('限', '限'), ('时', '時'), ('间', '間'), ('长', '長'), ('宽', '寬'),
    ('高', '高'), ('实', '實'), ('现', '現'), ('验', '驗'), ('证', '證'), ('测', '測'),
    ('试', '試'), ('错', '錯'), ('误', '誤'), ('警', '警'), ('告', '告'), ('确', '確'),
    ('认', '認'), ('会', '會'), ('议', '議'), ('员', '員'), ('业', '業'), ('产', '產'),
    ('品', '品'), ('质', '質'), ('量', '量'), ('风', '風'), ('险', '險'), ('经', '經'),
    ('济', '濟'), ('银', '銀'), ('行', '行'), ('账', '賬'), ('号', '號'), ('码', '碼'),
    ('密', '密'), ('钥', '鑰'), ('签', '簽'), ('名', '名'), ('联', '聯'), ('系', '係'),
    ('电', '電'), ('邮', '郵'), ('箱', '箱'), ('车', '車'), ('站', '站'), ('飞', '飛'),
    ('场', '場'), ('医', '醫'), ('院', '院'), ('药', '藥'), ('师', '師'), ('欢', '歡'),
    ('迎', '迎'), ('谢', '謝'), ('请', '請'), ('让', '讓'), ('给', '給'), ('这', '這'),
    ('个', '個'), ('们', '們'), ('为', '為'), ('与', '與'), ('从', '從'), ('来', '來'),
    ('过', '過'), ('进', '進'), ('还', '還'), ('没', '沒'), ('无', '無'), ('万', '萬'),
    ('亿', '億'), ('双', '雙'), ('单', '單'), ('总', '總'), ('结', '結'), ('构', '構'),
    ('层', '層'), ('级', '級'), ('类', '類'), ('型', '型'), ('规', '規'), ('则', '則'),
    ('范', '範'), ('围', '圍'), ('处', '處'), ('理', '理'), ('执', '執'), ('调', '調'),
    ('优', '優'), ('化', '化'), ('稳', '穩'), ('灵', '靈'), ('敏', '敏'), ('度', '度'),
    ('极', '極'), ('速', '速'), ('轻', '輕'), ('纯', '純'), ('净', '淨'), ('华', '華'),
    ('东', '東'), ('广', '廣'), ('苏', '蘇'), ('汉', '漢'), ('龙', '龍'), ('马', '馬'),
    ('鸟', '鳥'), ('鱼', '魚'), ('虫', '蟲'), ('门', '門'), ('专', '專'), ('传', '傳'),
    ('备', '備'), ('储', '儲'), ('存', '存'), ('变', '變'), ('声', '聲'), ('听', '聽'),
    ('视', '視'), ('频', '頻'), ('音', '音'), ('乐', '樂'), ('艺', '藝'), ('术', '術'),
    ('环', '環'), ('境', '境'), ('节', '節'), ('约', '約'), ('资', '資'), ('源', '源'),
];

/// 自动检测当前文本以简/繁为主并双向转换（支持离线与测试环境零外部依赖）。
pub fn toggle_simp_trad_local(input: &str) -> (String, bool) {
    let mut simp_hits = 0usize;
    let mut trad_hits = 0usize;
    for ch in input.chars() {
        for &(s, t) in SIMP_TRAD_PAIRS {
            if s != t {
                if ch == s {
                    simp_hits += 1;
                } else if ch == t {
                    trad_hits += 1;
                }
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

/// 在文档上执行「简繁互转」（优先走 P1 OpenCC 同步接口，回退本地对照表；全部入 Undo 撤销栈）。
pub fn run_convert_chinese_script(win: &mut OcrResultWindow) -> bool {
    let current = win.document.text_utf8().to_string();
    if current.trim().is_empty() {
        return false;
    }
    let i18n = OverlayI18n::global();
    let mut converted: Option<String> = None;
    let mut to_trad = true;

    if OverlayIpcClient::global().has_pipe_session() {
        let (_, guess_trad) = toggle_simp_trad_local(&current);
        to_trad = guess_trad;
        let profile = if guess_trad { "s2twp" } else { "t2s" };
        if let Ok(resp) = OverlayIpcClient::global().call_host_rpc_sync(
            "translate",
            "zhConvert",
            json!({ "text": current, "profile": profile }),
            800,
        ) && let Some(t) = resp
            .get("result")
            .or_else(|| resp.get("text"))
            .or_else(|| resp.get("converted"))
            .and_then(Value::as_str)
            && !t.is_empty()
        {
            converted = Some(t.to_string());
        }
    }

    let final_text = match converted {
        Some(t) => t,
        None => {
            let (t, dir) = toggle_simp_trad_local(&current);
            to_trad = dir;
            t
        }
    };
    if final_text == current {
        win.set_transient_notice(i18n.tr("无可转换汉字", "No convertible Chinese text"), 1600);
        return false;
    }

    let rows = win.document.rows();
    if rows.is_empty() {
        return false;
    }
    let last_r = rows.len() - 1;
    let end_pos = DocumentTextPos::new(last_r as i32, rows[last_r].text.chars().count());
    let out = win
        .document
        .insert_text(DocumentTextPos::new(0, 0), end_pos, &final_text);
    if out.changed {
        workbench_pane::recompute_find_matches(win);
        let msg = if to_trad {
            i18n.tr("已转为繁体 (Ctrl+Z 撤销)", "Converted to Traditional")
        } else {
            i18n.tr("已转为简体 (Ctrl+Z 撤销)", "Converted to Simplified")
        };
        win.set_transient_notice(msg, 1800);
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
    out.changed
}

/// 纯文本就地翻译切换（`Text` 视图顶栏翻译 / `Split` 次级条独立译文胶囊共用，维护原/译双份可编辑文档）。
pub fn toggle_text_pane_translation(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();

    // 若正在显示译文文档 -> 切回原文文档并保留用户对译文的编辑
    if win.document.translation_pane.showing_translated {
        let edited_trans = win.document.text_utf8().to_string();
        win.document.translation_pane.translated_text = edited_trans;
        let orig = win.document.translation_pane.original_snapshot.clone();
        replace_whole_document_text(win, &orig);
        win.document.translation_pane.showing_translated = false;
        win.set_transient_notice(i18n.tr("已切回原文文本", "Switched to Original Text"), 1600);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let cur_orig = win.document.text_utf8().to_string();
    if cur_orig.trim().is_empty() {
        win.set_transient_notice(i18n.tr("无可翻译文字", "No text to translate"), 1600);
        return;
    }

    // 命中新鲜缓存直接秒切
    if win.document.translation_pane.has_fresh_cache_for(&cur_orig) {
        let cached_tr = win.document.translation_pane.translated_text.clone();
        replace_whole_document_text(win, &cached_tr);
        win.document.translation_pane.showing_translated = true;
        win.set_transient_notice(i18n.tr("已切至译文文本", "Switched to Translated Text"), 1600);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if win.document.translation_pane.in_flight {
        return;
    }
    if !OverlayIpcClient::global().has_pipe_session() {
        win.set_transient_notice(i18n.tr("翻译失败，请稍后重试", "Translation failed"), 2000);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let req_id = win.document.translation_pane.begin_request(cur_orig.clone());
    let target_lang = i18n.dwrite_locale().to_string();
    let lines: Vec<String> = cur_orig.lines().map(str::to_string).collect();
    win.set_transient_notice(i18n.tr("正在翻译文本...", "Translating text..."), 10_000);
    if win.visible {
        let _ = win.render_workbench_window();
    }

    let _ = std::thread::Builder::new()
        .name("t3k-ocr-text-tr".to_string())
        .spawn(move || {
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "overlay",
                "translateBatch",
                json!({
                    "texts": lines,
                    "sourceLang": "auto",
                    "targetLang": target_lang,
                }),
                15_000,
            );
            let result = match resp {
                Ok(val) => {
                    let translated = val
                        .get("translations")
                        .or_else(|| val.get("results"))
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .map(|v| v.as_str().unwrap_or("").to_string())
                                .collect::<Vec<_>>()
                                .join("\n")
                        })
                        .or_else(|| val.get("text").and_then(Value::as_str).map(str::to_string))
                        .unwrap_or_default();
                    if translated.trim().is_empty() {
                        Err("empty translation".to_string())
                    } else {
                        Ok((translated, target_lang))
                    }
                }
                Err(e) => Err(e),
            };
            if let Ok(mut map) = PENDING_TEXT_TR_RESULTS
                .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
                .lock()
            {
                map.insert((token, req_id), result);
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_OCR_TEXT_TRANSLATE_DONE,
                        WPARAM(req_id as usize),
                        LPARAM(token as isize),
                    );
                }
            }
        });
}

/// 主线程消费纯文本就地翻译异步回调。
pub fn consume_pending_text_translate_result(
    win: &mut OcrResultWindow,
    req_id: u64,
    posted_token: u64,
) {
    if posted_token != win.generation_token {
        return;
    }
    let Some(res) = PENDING_TEXT_TR_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&(posted_token, req_id)))
    else {
        return;
    };
    if !win.visible || !win.document.translation_pane.is_current_request(req_id) {
        return;
    }
    let i18n = OverlayI18n::global();
    match res {
        Ok((translated, target_lang)) => {
            let _ = win
                .document
                .translation_pane
                .complete_request(req_id, translated.clone(), target_lang);
            replace_whole_document_text(win, &translated);
            win.document.translation_pane.showing_translated = true;
            win.set_transient_notice(i18n.tr("文本翻译完成", "Text translated"), 1800);
        }
        Err(err) => {
            let _ = win.document.translation_pane.fail_request(req_id);
            t3k_warn!("OCR 纯文本翻译失败: {err}");
            win.set_transient_notice(i18n.tr("翻译失败，请稍后重试", "Translation failed"), 2200);
        }
    }
    let _ = win.render_workbench_window();
}

fn replace_whole_document_text(win: &mut OcrResultWindow, next_text: &str) {
    let rows = win.document.rows();
    if rows.is_empty() {
        let _ = win
            .document
            .insert_text(DocumentTextPos::new(0, 0), DocumentTextPos::new(0, 0), next_text);
    } else {
        let last = rows.len() - 1;
        let end = DocumentTextPos::new(last as i32, rows[last].text.chars().count());
        let _ = win
            .document
            .insert_text(DocumentTextPos::new(0, 0), end, next_text);
    }
    win.text_scroll_y = 0.0;
    win.has_caret = false;
    workbench_pane::recompute_find_matches(win);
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
                RectF::new(18.0 * s, 16.0 * s, card_w as f32 - 18.0 * s, card_h as f32 - 16.0 * s),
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

/// 执行画布 30px 上下文工具条操作（ROI 重识 / AI VLM / TTS 朗读 / 查词 / 复制译图 / 保存译图）。
pub fn dispatch_canvas_bar_action(win: &mut OcrResultWindow, action: CanvasBarAction) {
    let i18n = OverlayI18n::global();
    match action {
        CanvasBarAction::RoiReOcr => {
            win.roi_selecting = !win.roi_selecting;
            win.set_transient_notice(
                if win.roi_selecting {
                    i18n.tr("请在原图拖拽框选局部区域重识", "Drag on image to re-OCR region")
                } else {
                    i18n.tr("已取消局部重识", "ROI re-OCR cancelled")
                },
                2400,
            );
        }
        CanvasBarAction::VlmOcr => {
            win.loading_busy = true;
            win.set_transient_notice(i18n.tr("正在调用 AI 识图...", "Running AI Vision OCR..."), 8000);
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "ocr.recognizeVlm",
                    json!({ "generationToken": win.generation_token }),
                );
            }
        }
        CanvasBarAction::SpeakTts => {
            let text = win.resolve_effective_copy_text();
            if !text.trim().is_empty() && OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "translate.speak",
                    json!({ "text": text, "lang": win.source_lang_label }),
                );
                win.set_transient_notice(i18n.tr("正在朗读...", "Speaking..."), 1800);
            }
        }
        CanvasBarAction::LookupSearch => {
            let text = win.resolve_effective_copy_text();
            let word = text.split_whitespace().next().unwrap_or("").trim();
            if !word.is_empty() && OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "translate.lookup",
                    json!({ "text": word }),
                );
                win.set_transient_notice(i18n.tr("正在查词...", "Looking up..."), 1800);
            }
        }
        CanvasBarAction::CopyTranslatedImg => {
            if let Some(buf) = win.active_canvas_image_buf().cloned() {
                let ok = write_image_to_clipboard_dib(&buf);
                win.set_transient_notice(
                    if ok {
                        i18n.tr("译图已复制到剪贴板", "Translated image copied")
                    } else {
                        i18n.tr("复制译图失败", "Copy translated image failed")
                    },
                    1800,
                );
            }
        }
        CanvasBarAction::SaveTranslatedImg => {
            save_translated_image_via_worker(win);
            return;
        }
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

/// 经 P4 `shell-dialog` 另存译图为 PNG/JPG。
pub fn save_translated_image_via_worker(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let Some(img) = win.active_canvas_image_buf().cloned() else {
        return;
    };
    let dir = resolve_capture_save_dir();
    if !OverlayIpcClient::global().has_pipe_session() {
        let ok = write_image_png_to_dir(&img, &dir, "OCR_Translated").is_ok();
        win.set_transient_notice(
            if ok {
                i18n.tr("译图已保存", "Translated image saved")
            } else {
                i18n.tr("保存译图失败", "Save translated image failed")
            },
            2000,
        );
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let default_name = format!("Tools3000_OCR_Translated_{}.png", now_epoch_ms());
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("保存译图", "Save Translated Image"),
        "ownerHwnd": hwnd_raw as u64,
        "initialDirectory": dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": "png",
        "filters": [
            { "label": "PNG (*.png)", "pattern": "*.png" },
            { "label": "JPEG (*.jpg)", "pattern": "*.jpg" }
        ]
    });
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                return;
            }
            let out_path = PathBuf::from(selected);
            let parent = out_path.parent().unwrap_or_else(|| Path::new("."));
            let stem = out_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("OCR_Translated");
            let ok = write_image_png_to_dir(&img, parent, stem).is_ok();
            if let Ok(mut g) = global_ocr_result_window().try_lock()
                && g.generation_token == token
            {
                g.set_transient_notice(
                    if ok {
                        OverlayI18n::global().tr("译图已保存", "Translated image saved")
                    } else {
                        OverlayI18n::global().tr("保存译图失败", "Save translated image failed")
                    },
                    2200,
                );
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        windows::Win32::UI::WindowsAndMessaging::WM_PAINT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        },
    );
}

/// 触发 ROI 局部区域重识（裁切图像 -> 异步调用 P1 OCR -> 回调 `document.apply_roi_re_recognize`）。
pub fn trigger_roi_re_recognize(win: &mut OcrResultWindow, roi_img_rect: PixelRect) {
    win.roi_selecting = false;
    if roi_img_rect.width < 6 || roi_img_rect.height < 6 {
        return;
    }
    let i18n = OverlayI18n::global();
    win.loading_busy = true;
    win.set_transient_notice(i18n.tr("正在局部重识...", "Re-recognizing region..."), 8000);
    if win.visible {
        let _ = win.render_workbench_window();
    }
    if !OverlayIpcClient::global().has_pipe_session() {
        win.loading_busy = false;
        return;
    }
    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let _ = std::thread::Builder::new()
        .name("t3k-ocr-roi".to_string())
        .spawn(move || {
            let resp = OverlayIpcClient::global().call_host_rpc_sync(
                "ocr",
                "recognizeRegion",
                json!({
                    "generationToken": token,
                    "rect": {
                        "x": roi_img_rect.x,
                        "y": roi_img_rect.y,
                        "width": roi_img_rect.width,
                        "height": roi_img_rect.height,
                    }
                }),
                12_000,
            );
            let mut roi_lines = Vec::new();
            let mut roi_text = String::new();
            if let Ok(val) = resp {
                if let Some(arr) = val.get("lines").and_then(Value::as_array) {
                    for item in arr {
                        let t = item.get("text").and_then(Value::as_str).unwrap_or("").to_string();
                        if !t.trim().is_empty() {
                            roi_lines.push(OcrResult::new(t, 0.95, roi_img_rect));
                        }
                    }
                }
                roi_text = val.get("text").and_then(Value::as_str).unwrap_or("").to_string();
            }
            if let Ok(mut map) = PENDING_ROI_RESULTS
                .get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
                .lock()
            {
                map.insert(token, (roi_img_rect, roi_lines, roi_text));
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        WM_APP_OCR_ROI_DONE,
                        WPARAM(0),
                        LPARAM(token as isize),
                    );
                }
            }
        });
}

/// 主线程消费 ROI 重识回调并调用 `document.apply_roi_re_recognize`（自动入撤销栈）。
pub fn consume_pending_roi_result(win: &mut OcrResultWindow, posted_token: u64) {
    if posted_token != win.generation_token {
        return;
    }
    win.loading_busy = false;
    let Some((roi_rect, roi_lines, roi_text)) = PENDING_ROI_RESULTS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|mut map| map.remove(&posted_token))
    else {
        return;
    };
    let i18n = OverlayI18n::global();
    let out = win
        .document
        .apply_roi_re_recognize(roi_rect, &roi_lines, &roi_text);
    if out.changed {
        workbench_pane::recompute_find_matches(win);
        win.set_transient_notice(i18n.tr("局部重识已原位替换 (Ctrl+Z 撤销)", "ROI updated"), 2000);
    } else {
        win.set_transient_notice(i18n.tr("选区未识别到新文字", "No new text in ROI"), 1800);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

/// 译图块双击内联改字提交：更新 `translated_lines[idx]` 并即刻重绘该块到 `rendered_translated`。
pub fn commit_inline_translated_block_edit(win: &mut OcrResultWindow, commit: bool) {
    let Some(idx) = win.editing_translated_block.take() else {
        return;
    };
    let new_text = std::mem::take(&mut win.editing_translated_text);
    if !commit {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if idx < win.translate_state.translated_lines.len() {
        win.translate_state.translated_lines[idx] = new_text.clone();
        // 重新在对应行框上绘制改后的译文块覆盖进 rendered_translated
        if let (Some(lb), Some(base_img)) = (
            win.ocr_line_boxes.get(idx).cloned(),
            win.translate_state
                .rendered_translated
                .clone()
                .or_else(|| win.cached_source_bgra.clone()),
        ) {
            if let Some(updated) = repaint_translated_block_on_image(&base_img, &lb, &new_text) {
                win.translate_state.rendered_translated = Some(updated);
            }
        }
        let i18n = OverlayI18n::global();
        win.set_transient_notice(i18n.tr("译文块已更新", "Translated block updated"), 1600);
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

fn repaint_translated_block_on_image(
    base: &ImageBuf,
    lb: &OcrLineBox,
    text: &str,
) -> Option<ImageBuf> {
    let w = base.width().max(1);
    let h = base.height().max(1);
    let mut out = base.convert_to(PixelFormat::Bgra8Premul);
    let rx = lb.rect.left.clamp(0, w as i32 - 1);
    let ry = lb.rect.top.clamp(0, h as i32 - 1);
    let rw = lb.rect.width().clamp(8, w as i32 - rx) as u32;
    let rh = lb.rect.height().clamp(8, h as i32 - ry) as u32;
    let sample_idx = ((ry as usize) * out.stride() + (rx as usize) * 4).min(out.as_bytes().len().saturating_sub(4));
    let px = &out.as_bytes()[sample_idx..sample_idx + 4];
    let bg_col = ColorF::rgb_u8(px[2], px[1], px[0], 0.96);
    let luma = 0.299 * (px[2] as f32) + 0.587 * (px[1] as f32) + 0.114 * (px[0] as f32);
    let fg_col = if luma > 135.0 {
        ColorF::from_hex(0x111827, 1.0)
    } else {
        ColorF::from_hex(0xF8FAFC, 1.0)
    };
    let patch = with_overlay_gfx(|gfx| {
        render_d2d_offscreen_premul(gfx, rw, rh, |rt| {
            unsafe {
                rt.Clear(Some(&color_to_d2d(bg_col)));
            }
            let opts = TextDrawOptions {
                wrap: false,
                ellipsis: true,
                allow_rtl: true,
                respect_text_scale: false,
                ..Default::default()
            };
            let font_px = ((rh as f32) * 0.72).clamp(11.8, 42.0);
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                text,
                RectF::new(2.0, 0.0, rw as f32 - 2.0, rh as f32),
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
    crate::visual_snapshot::composite_premul_onto(&mut out, &patch, rx, ry);
    Some(out)
}

/// 处理 `WM_DROPFILES`：读取首张受支持格式本地图片并通知 P1 执行 OCR 识别。
pub fn handle_drop_files(win: &mut OcrResultWindow, hdrop_raw: usize) {
    let hdrop = HDROP(hdrop_raw as *mut c_void);
    let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
    let mut picked: Option<String> = None;
    for i in 0..count {
        let need = unsafe { DragQueryFileW(hdrop, i, None) } as usize;
        if need == 0 {
            continue;
        }
        let mut buf = vec![0u16; need + 1];
        let got = unsafe { DragQueryFileW(hdrop, i, Some(&mut buf)) } as usize;
        let path_str = String::from_utf16_lossy(&buf[..got]);
        let ext = Path::new(&path_str)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "tif" | "tiff"
        ) {
            picked = Some(path_str);
            break;
        }
    }
    unsafe {
        DragFinish(hdrop);
    }
    if let Some(path) = picked {
        let i18n = OverlayI18n::global();
        win.loading_busy = true;
        win.set_transient_notice(i18n.tr("正在识别拖入图片...", "Recognizing dropped image..."), 8000);
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host(
                "ocr.recognizeImageFile",
                json!({ "path": path }),
            );
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
    }
}

/// 通知 P1 持久化窗口几何增量（`WM_EXITSIZEMOVE` 调用）。
pub fn persist_window_geometry(win: &OcrResultWindow) {
    if !OverlayIpcClient::global().has_pipe_session() || win.maximized {
        return;
    }
    let _ = OverlayIpcClient::global().notify_host(
        "ocr.windowGeometryChanged",
        json!({
            "x": win.window_rect.x,
            "y": win.window_rect.y,
            "width": win.window_rect.width,
            "height": win.window_rect.height,
        }),
    );
}

/// 导出文档（同时支持 `.md` / `.txt` / `.csv` 过滤器并按最终路径扩展名写出对应内容）。
pub fn export_document_via_worker(win: &mut OcrResultWindow) {
    let i18n = OverlayI18n::global();
    let md_content = win.build_markdown_export_string();
    let txt_content = win.document.text_utf8().to_string();
    let csv_content = if win.document.has_table() {
        win.document.effective_table().to_csv(true)
    } else {
        txt_content.clone()
    };
    if md_content.trim().is_empty() && txt_content.trim().is_empty() {
        win.set_transient_notice(i18n.tr("未识别到文字", "No text recognized"), 1600);
        return;
    }
    let default_name = format!("Tools3000_OCR_{}.md", now_epoch_ms());
    let init_dir = resolve_capture_save_dir();
    if !OverlayIpcClient::global().has_pipe_session() {
        let out_path = init_dir.join(&default_name);
        let ok = atomic_write_str(&out_path, &md_content).is_ok();
        let msg = if ok {
            i18n.tr("已导出 Markdown", "Markdown exported")
        } else {
            i18n.tr("导出 Markdown 失败", "Markdown export failed")
        };
        win.set_transient_notice(msg, 2200);
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    let token = win.generation_token;
    let hwnd_raw = win.hwnd_raw;
    let params = json!({
        "mode": "saveFile",
        "title": i18n.tr("导出结果", "Export Result"),
        "ownerHwnd": hwnd_raw as u64,
        "initialDirectory": init_dir.display().to_string(),
        "defaultFileName": default_name,
        "defaultExtension": "md",
        "filters": [
            { "label": "Markdown (*.md)", "pattern": "*.md" },
            { "label": "Text (*.txt)", "pattern": "*.txt" },
            { "label": "CSV (*.csv)", "pattern": "*.csv" }
        ]
    });
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "shell-dialog",
        "saveFile",
        params,
        move |resp| {
            let accepted = resp.get("accepted").and_then(Value::as_bool) == Some(true);
            let selected = resp
                .get("selectedPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if !accepted || selected.is_empty() {
                return;
            }
            let mut out_path = PathBuf::from(selected);
            if out_path.extension().is_none() {
                out_path.set_extension("md");
            }
            let ext = out_path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_else(|| "md".to_string());
            let body = match ext.as_str() {
                "txt" => &txt_content,
                "csv" => &csv_content,
                _ => &md_content,
            };
            let ok = atomic_write_str(&out_path, body).is_ok();
            if let Ok(mut g) = global_ocr_result_window().try_lock()
                && g.generation_token == token
            {
                let msg = if ok {
                    OverlayI18n::global().tr("导出成功", "Exported")
                } else {
                    OverlayI18n::global().tr("导出失败", "Export failed")
                };
                g.set_transient_notice(msg, 2200);
            }
            if hwnd_raw != 0 {
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut c_void)),
                        windows::Win32::UI::WindowsAndMessaging::WM_PAINT,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        },
    );
}

/// 轻量内置正则查找引擎（支持 `\d`/`\D`/`\w`/`\W`/`\s`/`\S`/`.`/`^`/`$`/`*`/`+`/`?`/`[...]`/`|`，
/// 非法语法时返回 `Err` 供调用方无缝回退字面量匹配）。
pub fn find_regex_matches_in_rows(
    win: &OcrResultWindow,
    pattern: &str,
) -> Result<Vec<FindMatchSpan>, ()> {
    // 借用 OcrWorkbenchDocument 内置 regex 校验：若语法非法直接 Err 回退字面量
    let mut probe = t3k_ocr::ui::workbench_doc::OcrWorkbenchDocument::new();
    probe.load(
        vec![OcrResult::new("probe", 1.0, PixelRect::default())],
        "probe".to_string(),
        t3k_ocr::policy::paragraph_merge::OcrTextSource::Body,
        t3k_ocr::policy::paragraph_merge::OcrLineBreakMode::Preserve,
        false,
    );
    let (_, regex_valid) = probe.regex_replace(pattern, "");
    if !regex_valid {
        return Err(());
    }

    // 逐行按分支 `|` + 回溯原子匹配，返回原串 UTF-8 字节区间（大小写不敏感）
    let mut out = Vec::new();
    let branches = split_top_level_alternation(pattern);
    for (row_idx, row) in win.document.rows().iter().enumerate() {
        let chars: Vec<(usize, char)> = row.text.char_indices().collect();
        let mut i = 0usize;
        while i < chars.len() {
            let mut best_end: Option<usize> = None;
            for br in &branches {
                if let Some(tokens) = compile_simple_tokens(br)
                    && let Some(end_idx) = match_tokens_at(&chars, i, &tokens)
                    && end_idx > i
                {
                    best_end = Some(best_end.map_or(end_idx, |b| b.max(end_idx)));
                }
            }
            if let Some(end_idx) = best_end {
                let byte_start = chars[i].0;
                let byte_end = chars.get(end_idx).map_or(row.text.len(), |&(b, _)| b);
                out.push(FindMatchSpan {
                    row_idx,
                    byte_start,
                    byte_end,
                });
                i = end_idx;
            } else {
                i += 1;
            }
        }
    }
    Ok(out)
}

#[derive(Clone)]
enum Atom {
    Any,
    Literal(char),
    Digit(bool),
    Word(bool),
    Space(bool),
    Class { negate: bool, ranges: Vec<(char, char)> },
    AnchorStart,
    AnchorEnd,
}

#[derive(Clone)]
struct Token {
    atom: Atom,
    min: usize,
    max: Option<usize>,
}

fn split_top_level_alternation(pat: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_cls = false;
    let mut esc = false;
    for ch in pat.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if ch == '\\' {
            cur.push(ch);
            esc = true;
            continue;
        }
        if ch == '[' && !in_cls {
            in_cls = true;
            cur.push(ch);
            continue;
        }
        if ch == ']' && in_cls {
            in_cls = false;
            cur.push(ch);
            continue;
        }
        if ch == '|' && !in_cls {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    parts
}

fn compile_simple_tokens(pat: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < chars.len() {
        let atom = match chars[i] {
            '(' | ')' => {
                i += 1;
                continue;
            }
            '^' => {
                i += 1;
                Atom::AnchorStart
            }
            '$' => {
                i += 1;
                Atom::AnchorEnd
            }
            '.' => {
                i += 1;
                Atom::Any
            }
            '\\' => {
                i += 1;
                let next = *chars.get(i)?;
                i += 1;
                match next {
                    'd' => Atom::Digit(false),
                    'D' => Atom::Digit(true),
                    'w' => Atom::Word(false),
                    'W' => Atom::Word(true),
                    's' => Atom::Space(false),
                    'S' => Atom::Space(true),
                    other => Atom::Literal(other),
                }
            }
            '[' => {
                i += 1;
                let mut negate = false;
                if chars.get(i) == Some(&'^') {
                    negate = true;
                    i += 1;
                }
                let mut ranges = Vec::new();
                while i < chars.len() && chars[i] != ']' {
                    let c0 = chars[i];
                    if i + 2 < chars.len() && chars[i + 1] == '-' && chars[i + 2] != ']' {
                        ranges.push((c0, chars[i + 2]));
                        i += 3;
                    } else {
                        ranges.push((c0, c0));
                        i += 1;
                    }
                }
                if chars.get(i) != Some(&']') {
                    return None;
                }
                i += 1;
                Atom::Class { negate, ranges }
            }
            c => {
                i += 1;
                Atom::Literal(c)
            }
        };
        let (min, max) = match chars.get(i) {
            Some('*') => {
                i += 1;
                (0, None)
            }
            Some('+') => {
                i += 1;
                (1, None)
            }
            Some('?') => {
                i += 1;
                (0, Some(1))
            }
            _ => (1, Some(1)),
        };
        if chars.get(i) == Some(&'?') && (min == 0 || max.is_none()) {
            i += 1;
        }
        out.push(Token { atom, min, max });
    }
    Some(out)
}

fn atom_matches(atom: &Atom, ch: char) -> bool {
    let lc = ch.to_ascii_lowercase();
    match atom {
        Atom::Any => ch != '\n',
        Atom::Literal(c) => lc == c.to_ascii_lowercase(),
        Atom::Digit(neg) => ch.is_ascii_digit() ^ neg,
        Atom::Word(neg) => (ch.is_alphanumeric() || ch == '_') ^ neg,
        Atom::Space(neg) => ch.is_whitespace() ^ neg,
        Atom::Class { negate, ranges } => {
            let hit = ranges
                .iter()
                .any(|&(a, b)| lc >= a.to_ascii_lowercase() && lc <= b.to_ascii_lowercase());
            hit ^ negate
        }
        Atom::AnchorStart | Atom::AnchorEnd => false,
    }
}

fn match_tokens_at(chars: &[(usize, char)], pos: usize, tokens: &[Token]) -> Option<usize> {
    if tokens.is_empty() {
        return Some(pos);
    }
    let first = &tokens[0];
    let rest = &tokens[1..];
    match first.atom {
        Atom::AnchorStart => {
            if pos == 0 {
                match_tokens_at(chars, pos, rest)
            } else {
                None
            }
        }
        Atom::AnchorEnd => {
            if pos == chars.len() {
                match_tokens_at(chars, pos, rest)
            } else {
                None
            }
        }
        _ => {
            let mut max_cnt = 0usize;
            let limit = first.max.unwrap_or(chars.len() - pos);
            while max_cnt < limit
                && pos + max_cnt < chars.len()
                && atom_matches(&first.atom, chars[pos + max_cnt].1)
            {
                max_cnt += 1;
            }
            for cnt in (first.min..=max_cnt).rev() {
                if let Some(end) = match_tokens_at(chars, pos + cnt, rest) {
                    return Some(end);
                }
            }
            None
        }
    }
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
                    Some(OcrQrCodeHit { text: qt, box_rect: br })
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

        // 1. 连续写入 23 条快照 -> 严格保留最近 20 条并支持回切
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
        assert!(restore_history_snapshot(&mut win, 1));
        assert!(win.document.text_utf8().contains("21"));

        // 2. 简繁互转 + Undo 还原
        assert!(run_convert_chinese_script(&mut win));
        assert!(win.document.text_utf8().contains("簡體測試"));
        assert!(win.document.undo());
        assert!(win.document.text_utf8().contains("简体测试"));

        // 3. 净化复制去控制符、行尾空白与多余空行
        let cleaned = clean_text_for_copy("  Hello   world \r\n\r\n\r\n\tNext   line  \x07\n");
        assert_eq!(cleaned, "Hello world\n\nNext line");

        // 4. 开启正则模式支持 \d+ 匹配与替换，非法正则自动回退字面匹配不崩
        win.regex_mode = true;
        win.search_query = r"\d+".to_string();
        workbench_pane::recompute_find_matches(&mut win);
        assert_eq!(win.find_matches.len(), 1);
        assert_eq!(win.apply_search_replace(r"\d+", "99"), 1);
        assert!(win.document.text_utf8().contains("99"));

        win.search_query = "[unclosed".to_string();
        workbench_pane::recompute_find_matches(&mut win);
        assert!(win.find_matches.is_empty());

        // 5. Split 分栏严格遵守 0.52 / 0.48
        win.view_mode = t3k_ocr::ui::result_window::OcrViewMode::Split;
        let cp = super::super::canvas_view::canvas_pane_rect_for_size(&win, 1000.0, 600.0);
        let wp = workbench_pane::workbench_pane_rect_for_size(&win, 1000.0, 600.0);
        assert!(cp.width() > wp.width());

        // 6. 扩展载荷（qrCodes + initialTranslation + autoOpenTranslated）与译块内联编辑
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

        win.close();
        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}
