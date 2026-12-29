//! OCR 结果工作台键盘快捷键、内联改字、命中分类、光标与按钮动作分发 (`studio_ocr/ocr_result/input_keyboard.rs`)。
//!
//! 职责：
//! - 8 向缩放与标题栏命中分类 (`classify_nchittest`)；
//! - 客户区光标 5 处精准策略 (`classify_ocr_cursor`)；
//! - 顶栏 / 次级条 / 底栏动作分发与画布锚点缩放；
//! - 译图块内联改字全键隔离 (`handle_inline_edit_key_down` / `insert_into_inline_translated_edit`)；
//! - 完整键盘路由 (`handle_key_down` / `handle_wm_char`)：6 级 `Esc`、查找替换焦点隔离、`InPlace` `Ctrl+F/H` 自动切 `Split`、
//!   `Ctrl+A` 覆盖 `InPlace`、`Ctrl+X` 无选区保护、`Ctrl+Shift+K` 跨行删除、`Space` 窥视与无光标滚屏。

use std::ffi::c_void;

use t3k_ocr::types::FloatRect;
use t3k_ocr::ui::result_window::{
    OcrInPlaceStyle, OcrResultViewMath, OcrViewMode, OcrZoomBarButton,
};
use t3k_ocr::ui::workbench_doc::DocumentTextPos;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_ADD, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F3, VK_F11, VK_HOME, VK_LEFT, VK_MENU, VK_NEXT, VK_NUMPAD0, VK_OEM_MINUS, VK_OEM_PLUS,
    VK_PRIOR, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT,
    HTTOPRIGHT, IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, SW_RESTORE, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos, ShowWindow,
};

use super::{
    CanvasBarAction, FooterButton, HEADER_HEIGHT_BASE, HeaderAction, MIN_WINDOW_H_DIP,
    MIN_WINDOW_W_DIP, OcrResultWindow, SubBarAction, canvas_view, clipboard_export, extras,
    geometry, rpc_actions, workbench_pane,
};
use crate::capture::pin_window_native::write_unicode_text_to_clipboard;
use crate::native_win::query_primary_work_area;
use crate::overlay_i18n::OverlayI18n;
use crate::theme_sync::apply_overlay_rounded_corners;

#[inline]
pub(crate) fn is_vk_down(vk: VIRTUAL_KEY) -> bool {
    unsafe { (GetKeyState(vk.0 as i32) & 0x8000u16 as i16) != 0 }
}

/// 纯策略：计算 `WM_NCHITTEST` 返回值（8 向缩放边角、顶栏交互控件 `HTCLIENT`、顶栏空白 `HTCAPTION`）。
pub fn classify_nchittest(
    win: &OcrResultWindow,
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    zoomed: bool,
) -> u32 {
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    if !zoomed {
        let edge = (6.0 * s).max(5.0);
        let left = cx < edge;
        let right = cx >= (w - edge);
        let top = cy < edge;
        let bottom = cy >= (h - edge);
        match (left, top, right, bottom) {
            (true, true, _, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, _, true, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, _, true, _) => return HTRIGHT,
            (_, true, _, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }

    let header_h = HEADER_HEIGHT_BASE * s;
    if cy >= 0.0 && cy < header_h {
        for item in &win.cached_header_items {
            if item.rect.contains_point(cx, cy) {
                return HTCLIENT;
            }
        }
        if win.cached_status_badge_rect.is_valid()
            && win.cached_status_badge_rect.contains_point(cx, cy)
        {
            return HTCLIENT;
        }
        return HTCAPTION;
    }
    HTCLIENT
}

/// 纯策略：求解客户区光标形态（5 处偏差全面修正，1:1 对齐 `main:OcrResultWindow.cpp:1303-1338`）：
/// 1) 禁用按钮绝不显手型；
/// 2) 行号空白区（无对应行）绝不显手型；
/// 3) 小图未溢出时检查 `metrics.pan_bounds.can_pan()` 绝不仅判 `zoom > 1.01`；
/// 4) 按住 `Space` 悬停画布文字优先显抓手 (`IDC_SIZEALL`) 而非 `IDC_IBEAM`；
/// 5) 译图放大态悬停非编辑区按 `can_pan` 显抓手、悬停译文块显 `IDC_IBEAM`。
pub fn classify_ocr_cursor(win: &OcrResultWindow, cx: f32, cy: f32) -> windows::core::PCWSTR {
    if win.is_panning_canvas {
        return IDC_SIZEALL;
    }
    if win.is_marquee_selecting {
        return IDC_CROSS;
    }

    let hover_enabled_header = win.hover_header_action.is_some_and(|act| {
        win.cached_header_items
            .iter()
            .any(|i| i.action == act && i.enabled)
    });
    let hover_enabled_canvas_bar = win.hover_canvas_bar.is_some_and(|act| {
        win.cached_canvas_bar_items
            .iter()
            .any(|i| i.action == act && i.enabled)
    });
    let hover_enabled_sub = win.hover_sub_action.is_some_and(|act| {
        win.cached_sub_items
            .iter()
            .any(|i| i.action == act && i.enabled)
    });
    let clamped_zoom = OcrResultViewMath::clamp_zoom(win.zoom);
    let hover_enabled_zoom = match win.hover_zoom_btn {
        OcrZoomBarButton::None => false,
        OcrZoomBarButton::Reset | OcrZoomBarButton::Fit => true,
        OcrZoomBarButton::ZoomOut => clamped_zoom > OcrResultViewMath::MIN_CANVAS_ZOOM + 0.005,
        OcrZoomBarButton::ZoomIn => clamped_zoom < OcrResultViewMath::MAX_CANVAS_ZOOM - 0.005,
    };

    if hover_enabled_header
        || hover_enabled_canvas_bar
        || hover_enabled_sub
        || hover_enabled_zoom
        || win.hover_line_copy_btn.is_some()
        || win.hover_qr_index.is_some()
        || win.hover_footer_btn != FooterButton::None
        || win.hover_gutter_row.is_some()
        || (win.cached_scrollbar_track.is_valid()
            && win.cached_scrollbar_track.contains_point(cx, cy))
    {
        return IDC_HAND;
    }

    if win.hover_header_action.is_some()
        || win.hover_canvas_bar.is_some()
        || win.hover_sub_action.is_some()
        || win.hover_zoom_btn != OcrZoomBarButton::None
    {
        return IDC_ARROW;
    }

    if (win.cached_inline_edit_rect.is_valid()
        && win.cached_inline_edit_rect.contains_point(cx, cy))
        || (win.show_find_bar
            && (win.cached_find_rect.contains_point(cx, cy)
                || win.cached_replace_rect.contains_point(cx, cy)))
    {
        return IDC_IBEAM;
    }

    let cp = canvas_view::canvas_pane_rect(win);
    let img_vp = canvas_view::canvas_image_viewport_for_pane(win, cp);
    if img_vp.is_valid() && img_vp.contains_point(cx, cy) {
        let zbar = canvas_view::zoom_bar_layout_for_pane(win, cp);
        if zbar.visible && zbar.bar_rect.contains_point(cx, cy) {
            return IDC_ARROW;
        }
        if win.roi_selecting {
            return IDC_CROSS;
        }
        let metrics = canvas_view::current_canvas_metrics_for_pane(win, cp);
        let can_pan = metrics.valid && metrics.pan_bounds.can_pan();
        if (win.space_pan_key_held || is_vk_down(VK_SPACE)) && can_pan {
            return IDC_SIZEALL;
        }
        if win.showing_translated && !win.peeking_original {
            if can_pan && win.hover_translated_block.is_none() {
                return IDC_SIZEALL;
            }
            if win.hover_translated_block.is_some() {
                return IDC_IBEAM;
            }
            return if can_pan { IDC_SIZEALL } else { IDC_ARROW };
        }
        if win.hover_canvas_line.is_some() {
            return IDC_IBEAM;
        }
        if can_pan {
            return IDC_SIZEALL;
        }
        return IDC_ARROW;
    }

    let wp = workbench_pane::workbench_pane_rect(win);
    if wp.is_valid() && wp.contains_point(cx, cy) {
        let gutter = workbench_pane::gutter_rect_for_pane(win, wp);
        if gutter.is_valid() && gutter.contains_point(cx, cy) {
            return IDC_ARROW;
        }
        let vp = workbench_pane::text_content_viewport_rect(win, wp);
        if vp.contains_point(cx, cy) && !win.document.rows().is_empty() && !win.table_preview_mode {
            return IDC_IBEAM;
        }
    }

    IDC_ARROW
}

pub(crate) fn monitor_work_area_for_hwnd(hwnd: HWND) -> t3k_ocr::types::PixelRect {
    unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            let r = mi.rcWork;
            return t3k_ocr::types::PixelRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
    }
    let r = query_primary_work_area();
    t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
}

pub(crate) fn reset_window_to_centered_default(hwnd: HWND, win: &mut OcrResultWindow) {
    let work = monitor_work_area_for_hwnd(hwnd);
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let def_w = ((1040.0 * s).round() as i32).min(work.width.max(MIN_WINDOW_W_DIP));
    let def_h = ((680.0 * s).round() as i32).min(work.height.max(MIN_WINDOW_H_DIP));
    let nx = work.x + (work.width - def_w) / 2;
    let ny = work.y + (work.height - def_h) / 2;
    win.maximized = false;
    let prev = win.window_rect;
    win.window_rect = t3k_ocr::types::PixelRect::new(nx, ny, def_w, def_h);
    win.restore_rect = win.window_rect;
    win.resize_move_start_rect = prev;
    if !cfg!(test) && !hwnd.is_invalid() && !hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetWindowPos(hwnd, None, nx, ny, def_w, def_h, SWP_NOZORDER | SWP_NOACTIVATE);
        }
        let radius = (10.0 * s).round() as i32;
        let _ = apply_overlay_rounded_corners(hwnd, def_w, def_h, radius);
    }
    geometry::persist_window_geometry_delta(win, prev);
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

pub(crate) fn insert_into_inline_translated_edit(win: &mut OcrResultWindow, text: &str) {
    let cleaned: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
    if cleaned.is_empty() {
        return;
    }
    if win.inline_edit_select_all {
        win.editing_translated_text.clear();
        win.inline_edit_caret = 0;
        win.inline_edit_select_all = false;
    }
    let safe_c = win
        .inline_edit_caret
        .min(win.editing_translated_text.chars().count());
    let b = workbench_pane::char_to_byte_idx(&win.editing_translated_text, safe_c);
    win.editing_translated_text.insert_str(b, &cleaned);
    win.inline_edit_caret = safe_c + cleaned.chars().count();
}

pub(crate) fn hit_test_footer_button(win: &OcrResultWindow, x: f32, y: f32) -> FooterButton {
    if win.cached_footer_guide_dismiss_rect.is_valid()
        && win.cached_footer_guide_dismiss_rect.contains_point(x, y)
    {
        FooterButton::OfflineGuideDismiss
    } else if win.cached_footer_guide_rect.is_valid()
        && win.cached_footer_guide_rect.contains_point(x, y)
    {
        FooterButton::OfflineGuide
    } else if win.cached_footer_table_tsv_rect.is_valid()
        && win.cached_footer_table_tsv_rect.contains_point(x, y)
    {
        FooterButton::CopyTableTsv
    } else if win.cached_footer_table_md_rect.is_valid()
        && win.cached_footer_table_md_rect.contains_point(x, y)
    {
        FooterButton::CopyTableMd
    } else if win.cached_footer_table_csv_rect.is_valid()
        && win.cached_footer_table_csv_rect.contains_point(x, y)
    {
        FooterButton::ExportCsv
    } else if win.cached_footer_copy_rect.contains_point(x, y) {
        FooterButton::CopyAll
    } else if win.cached_footer_md_rect.contains_point(x, y) {
        FooterButton::ExportMd
    } else if win.cached_footer_close_rect.contains_point(x, y) {
        FooterButton::Close
    } else {
        FooterButton::None
    }
}

pub(crate) fn open_find_replace_bar(win: &mut OcrResultWindow, focus_field: u8) {
    // P0-9 修复：InPlace 视图按 Ctrl+F/H 或点查找替换按钮时自动切至 Split 视图！
    if win.view_mode == OcrViewMode::InPlace {
        win.set_view_mode(OcrViewMode::Split);
    }
    win.show_find_bar = true;
    win.find_focus_field = focus_field;
    if focus_field == 0 {
        let sel = workbench_pane::selected_text_or_rows_utf8(win);
        if !sel.is_empty() && !sel.contains('\n') {
            win.search_query = sel;
        }
        win.find_cursor_char = win.search_query.chars().count();
        win.find_select_all = !win.search_query.is_empty();
        win.replace_select_all = false;
    } else {
        win.replace_cursor_char = win.replace_pattern.chars().count();
        win.replace_select_all = !win.replace_pattern.is_empty();
        win.find_select_all = false;
    }
    win.has_caret = false;
    workbench_pane::recompute_find_matches(win);
}

pub(crate) fn dispatch_footer_action(win: &mut OcrResultWindow, fb: FooterButton) {
    let i18n = OverlayI18n::global();
    match fb {
        FooterButton::OfflineGuide => rpc_actions::trigger_deep_ocr_upgrade(win),
        FooterButton::OfflineGuideDismiss => rpc_actions::dismiss_deep_ocr_guide(win),
        FooterButton::CopyTableTsv => {
            let table = win.document.effective_table();
            if clipboard_export::copy_table_with_cf_html_to_clipboard(&table) {
                win.set_transient_notice(
                    i18n.tr("表格已复制 (HTML + TSV)", "Table copied (HTML + TSV)"),
                    1800,
                );
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        FooterButton::CopyTableMd => {
            let md = win.document.effective_table().to_markdown();
            if !md.is_empty() && write_unicode_text_to_clipboard(&md) {
                win.set_transient_notice(
                    i18n.tr("Markdown 表格已复制", "Markdown table copied"),
                    1800,
                );
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        FooterButton::ExportCsv => win.export_csv_via_worker(),
        FooterButton::CopyAll => {
            let _ = win.copy_all_or_selection();
        }
        FooterButton::ExportMd => win.export_markdown_via_worker(),
        FooterButton::Close => win.close(),
        FooterButton::None => {}
    }
}

pub(crate) fn dispatch_header_action(hwnd: HWND, win: &mut OcrResultWindow, act: HeaderAction) {
    match act {
        HeaderAction::HistoryMenu => {
            if let Some(item) = win
                .cached_header_items
                .iter()
                .find(|i| i.action == HeaderAction::HistoryMenu)
                .cloned()
            {
                extras::show_history_popup_menu(
                    hwnd,
                    win,
                    item.rect.left.round() as i32,
                    item.rect.bottom.round() as i32,
                );
            }
        }
        HeaderAction::ViewInPlace => win.set_view_mode(OcrViewMode::InPlace),
        HeaderAction::ViewSplit => win.set_view_mode(OcrViewMode::Split),
        HeaderAction::ViewText => win.set_view_mode(OcrViewMode::Text),
        HeaderAction::ToggleInPlaceStyle => {
            let next = match win.inplace_style {
                OcrInPlaceStyle::Overlay => OcrInPlaceStyle::CleanLayout,
                OcrInPlaceStyle::CleanLayout => OcrInPlaceStyle::Overlay,
            };
            win.set_inplace_style(next);
        }
        HeaderAction::CopyAll => {
            let _ = win.copy_all_or_selection();
        }
        HeaderAction::ExportMd => win.export_markdown_via_worker(),
        HeaderAction::ToggleTable => win.toggle_table_preview(),
        HeaderAction::ExportCsv => win.export_csv_via_worker(),
        HeaderAction::Pin => {
            let _ = win.promote_to_pin();
        }
        HeaderAction::MergeLines => win.toggle_merge_paragraphs(),
        HeaderAction::Translate => win.trigger_top_bar_translate(),
        HeaderAction::ToggleFindReplace => {
            if win.show_find_bar {
                win.show_find_bar = false;
                win.find_focus_field = 255;
            } else {
                open_find_replace_bar(win, 0);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        HeaderAction::PinTop => win.toggle_always_on_top(),
        HeaderAction::Minimize => win.minimize_window(),
        HeaderAction::MaximizeRestore => {
            let work = monitor_work_area_for_hwnd(hwnd);
            win.toggle_maximize_restore(work);
        }
        HeaderAction::Close => win.close(),
    }
}

pub(crate) fn dispatch_sub_action(win: &mut OcrResultWindow, act: SubBarAction) {
    let i18n = OverlayI18n::global();
    match act {
        SubBarAction::Undo => {
            if win.document.undo() {
                workbench_pane::recompute_find_matches(win);
                win.set_transient_notice(i18n.tr("已撤销", "Undone"), 1400);
            }
        }
        SubBarAction::Redo => {
            if win.document.redo() {
                workbench_pane::recompute_find_matches(win);
                win.set_transient_notice(i18n.tr("已重做", "Redone"), 1400);
            }
        }
        SubBarAction::RestoreOriginal => {
            if win.document.restore_original() {
                win.text_scroll_y = 0.0;
                win.has_caret = false;
                win.selected_row_anchor = -1;
                win.selected_row_end = -1;
                workbench_pane::recompute_find_matches(win);
                win.set_transient_notice(i18n.tr("已还原原文", "Restored original"), 1600);
            }
        }
        SubBarAction::StripBlanks => {
            if win.document.strip_blank_lines() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::CollapseSpaces => {
            if win.document.collapse_extra_spaces() {
                workbench_pane::recompute_find_matches(win);
            }
        }
        SubBarAction::ConvertChineseScript => {
            let _ = extras::run_convert_chinese_script(win);
            return;
        }
        SubBarAction::CleanCopy => {
            let _ = extras::run_clean_copy(win);
            return;
        }
        SubBarAction::ToggleTextTranslation => {
            extras::toggle_text_pane_translation(win);
            return;
        }
        SubBarAction::SpeakTts => {
            extras::dispatch_canvas_bar_action(win, CanvasBarAction::SpeakTts);
            return;
        }
        SubBarAction::LookupSearch => {
            extras::dispatch_canvas_bar_action(win, CanvasBarAction::LookupSearch);
            return;
        }
        SubBarAction::ToggleRegexMode => {
            win.regex_mode = !win.regex_mode;
            workbench_pane::recompute_find_matches(win);
        }
        SubBarAction::ToggleTable => {
            win.toggle_table_preview();
            return;
        }
        SubBarAction::CopyTableTsv => {
            let table = win.document.effective_table();
            if clipboard_export::copy_table_with_cf_html_to_clipboard(&table) {
                win.set_transient_notice(
                    i18n.tr("表格已复制 (HTML + TSV)", "Copied table (HTML + TSV)"),
                    1800,
                );
            }
        }
        SubBarAction::CopyTableMd => {
            let md = win.document.effective_table().to_markdown();
            if !md.is_empty() && write_unicode_text_to_clipboard(&md) {
                win.set_transient_notice(
                    i18n.tr("Markdown 表格已复制", "Markdown table copied"),
                    1800,
                );
            }
        }
        SubBarAction::ExportCsv => {
            win.export_csv_via_worker();
            return;
        }
        SubBarAction::ToggleFindReplace => {
            if win.show_find_bar {
                win.show_find_bar = false;
                win.find_focus_field = 255;
            } else {
                open_find_replace_bar(win, 0);
            }
        }
        SubBarAction::FindPrev => workbench_pane::jump_find_match(win, false),
        SubBarAction::FindNext => workbench_pane::jump_find_match(win, true),
        SubBarAction::ReplaceOne => {
            let _ = workbench_pane::replace_current_match(win);
        }
        SubBarAction::ReplaceAll => {
            let n = workbench_pane::replace_all_matches(win);
            if n == 0 {
                win.set_transient_notice(i18n.tr("未找到匹配项", "No match found"), 1600);
            }
        }
        SubBarAction::CloseFind => {
            win.show_find_bar = false;
            win.find_focus_field = 255;
            win.find_select_all = false;
            win.replace_select_all = false;
        }
        SubBarAction::CopyBlock(_) => {}
    }
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

pub(crate) fn apply_zoom_centered(win: &mut OcrResultWindow, cp: FloatRect, target_zoom: f32) {
    let img_vp = canvas_view::canvas_image_viewport_for_pane(win, cp);
    let cx = (img_vp.left + img_vp.right) * 0.5;
    let cy = (img_vp.top + img_vp.bottom) * 0.5;
    apply_zoom_at(win, cp, cx, cy, target_zoom);
}

pub(crate) fn apply_zoom_at(
    win: &mut OcrResultWindow,
    cp: FloatRect,
    ax: f32,
    ay: f32,
    target_zoom: f32,
) {
    let Some(ref img) = win.image else {
        return;
    };
    let s = OcrResultViewMath::safe_scale(win.dpi_scale);
    let img_vp = canvas_view::canvas_image_viewport_for_pane(win, cp);
    let bottom_clear = canvas_view::canvas_bottom_clearance(s);
    let new_pan = OcrResultViewMath::compute_centered_zoom_pan(
        img_vp,
        img.width as i32,
        img.height as i32,
        win.zoom,
        target_zoom,
        win.pan_x,
        win.pan_y,
        ax,
        ay,
        s,
        bottom_clear,
    );
    win.zoom = OcrResultViewMath::clamp_zoom(target_zoom);
    win.pan_x = new_pan.x;
    win.pan_y = new_pan.y;
    if win.visible {
        let _ = win.render_workbench_window();
    }
}

fn handle_inline_edit_key_down(win: &mut OcrResultWindow, vk: VIRTUAL_KEY, ctrl: bool) {
    if ctrl {
        match vk.0 {
            0x41 => {
                win.inline_edit_select_all = true;
                win.inline_edit_caret = win.editing_translated_text.chars().count();
            }
            0x43 => {
                if !win.editing_translated_text.is_empty() {
                    let _ = write_unicode_text_to_clipboard(&win.editing_translated_text);
                }
            }
            0x58 => {
                if !win.editing_translated_text.is_empty() {
                    let _ = write_unicode_text_to_clipboard(&win.editing_translated_text);
                    win.editing_translated_text.clear();
                    win.inline_edit_caret = 0;
                    win.inline_edit_select_all = false;
                }
            }
            0x56 => {
                if let Some(clip) = workbench_pane::read_unicode_clipboard_text() {
                    insert_into_inline_translated_edit(win, &clip);
                }
            }
            _ => {}
        }
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    match vk {
        VK_RETURN => extras::commit_inline_translated_block_edit(win, true),
        VK_ESCAPE => extras::commit_inline_translated_block_edit(win, false),
        VK_BACK => {
            if win.inline_edit_select_all {
                win.editing_translated_text.clear();
                win.inline_edit_caret = 0;
                win.inline_edit_select_all = false;
            } else if win.inline_edit_caret > 0 {
                let b1 = workbench_pane::char_to_byte_idx(
                    &win.editing_translated_text,
                    win.inline_edit_caret,
                );
                let b0 = workbench_pane::char_to_byte_idx(
                    &win.editing_translated_text,
                    win.inline_edit_caret - 1,
                );
                win.editing_translated_text.replace_range(b0..b1, "");
                win.inline_edit_caret -= 1;
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_DELETE => {
            if win.inline_edit_select_all {
                win.editing_translated_text.clear();
                win.inline_edit_caret = 0;
                win.inline_edit_select_all = false;
            } else {
                let len = win.editing_translated_text.chars().count();
                if win.inline_edit_caret < len {
                    let b0 = workbench_pane::char_to_byte_idx(
                        &win.editing_translated_text,
                        win.inline_edit_caret,
                    );
                    let b1 = workbench_pane::char_to_byte_idx(
                        &win.editing_translated_text,
                        win.inline_edit_caret + 1,
                    );
                    win.editing_translated_text.replace_range(b0..b1, "");
                }
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_LEFT => {
            win.inline_edit_select_all = false;
            win.inline_edit_caret = win.inline_edit_caret.saturating_sub(1);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_RIGHT => {
            win.inline_edit_select_all = false;
            let len = win.editing_translated_text.chars().count();
            win.inline_edit_caret = (win.inline_edit_caret + 1).min(len);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_HOME => {
            win.inline_edit_select_all = false;
            win.inline_edit_caret = 0;
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_END => {
            win.inline_edit_select_all = false;
            win.inline_edit_caret = win.editing_translated_text.chars().count();
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        _ => {}
    }
}

pub(crate) fn handle_key_down(win: &mut OcrResultWindow, vk: VIRTUAL_KEY) {
    let ctrl = is_vk_down(VK_CONTROL);
    let shift = is_vk_down(VK_SHIFT);
    let alt = is_vk_down(VK_MENU);

    if win.editing_translated_block.is_some() {
        handle_inline_edit_key_down(win, vk, ctrl);
        return;
    }

    if win.show_find_bar
        && win.find_focus_field <= 1
        && workbench_pane::handle_find_field_key_down(win, vk, ctrl, shift)
    {
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }

    if alt && vk == VK_RETURN {
        let hw = HWND(win.hwnd_raw as *mut c_void);
        let work = if !hw.is_invalid() && !hw.0.is_null() {
            monitor_work_area_for_hwnd(hw)
        } else {
            let r = query_primary_work_area();
            t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
        };
        win.toggle_maximize_restore(work);
        return;
    }

    if ctrl {
        match vk.0 {
            0x4D => {
                win.toggle_merge_paragraphs();
                return;
            }
            0x4B if shift => {
                let rows_len = win.document.rows().len();
                if rows_len == 0 {
                    return;
                }
                let max_line = (rows_len - 1) as i32;
                let (lo, hi) = if win.has_row_selection() {
                    (win.selected_row_anchor, win.selected_row_end)
                } else if win.has_char_selection() {
                    let s = win.text_anchor.min(win.text_caret);
                    let e = win.text_anchor.max(win.text_caret);
                    let sr = s.line.clamp(0, max_line);
                    let mut er = e.line.clamp(0, max_line);
                    if er > sr && e.offset == 0 {
                        er -= 1;
                    }
                    (sr, er)
                } else if win.has_caret && win.text_caret.line >= 0 {
                    let r = win.text_caret.line.clamp(0, max_line);
                    (r, r)
                } else {
                    (-1, -1)
                };
                if lo >= 0 {
                    let prev_col = win.text_caret.offset;
                    let out = win.document.delete_row_range(lo, hi);
                    if out.changed {
                        let new_len = win.document.rows().len();
                        if new_len > 0 && out.first_affected_row >= 0 {
                            let nr = (out.first_affected_row as usize).min(new_len - 1);
                            let nc = prev_col.min(win.document.rows()[nr].text.chars().count());
                            let pos = DocumentTextPos::new(nr as i32, nc);
                            win.text_anchor = pos;
                            win.text_caret = pos;
                            win.has_caret = !win.has_row_selection();
                        } else {
                            win.has_caret = false;
                        }
                        win.selected_row_anchor = -1;
                        win.selected_row_end = -1;
                        workbench_pane::recompute_find_matches(win);
                        if win.visible {
                            let _ = win.render_workbench_window();
                        }
                    }
                }
                return;
            }
            0x46 => {
                open_find_replace_bar(win, 0);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x48 => {
                open_find_replace_bar(win, 1);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x43 => {
                let _ = win.copy_all_or_selection();
                return;
            }
            0x58 => {
                if win.has_row_selection() || win.has_char_selection() {
                    let _ = win.copy_all_or_selection();
                    let _ = workbench_pane::handle_text_backspace(win);
                }
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x57 => {
                win.close();
                return;
            }
            0x41 => {
                if win.view_mode == OcrViewMode::InPlace && !win.ocr_line_boxes.is_empty() {
                    win.canvas_sel_anchor = None;
                    win.canvas_sel_caret = None;
                    win.selected_canvas_lines = (0..win.ocr_line_boxes.len()).collect();
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                } else {
                    let rows = win.document.rows();
                    if !rows.is_empty() {
                        let last = rows.len() - 1;
                        win.text_anchor = DocumentTextPos::new(0, 0);
                        win.text_caret =
                            DocumentTextPos::new(last as i32, rows[last].text.chars().count());
                        win.has_caret = true;
                        win.selected_row_anchor = -1;
                        win.selected_row_end = -1;
                        if win.visible {
                            let _ = win.render_workbench_window();
                        }
                    }
                }
                return;
            }
            0x56 => {
                if win.view_mode != OcrViewMode::InPlace
                    && workbench_pane::paste_clipboard_into_workbench(win)
                    && win.visible
                {
                    let _ = win.render_workbench_window();
                }
                return;
            }
            0x5A => {
                let changed = if shift {
                    win.document.redo()
                } else {
                    win.document.undo()
                };
                if changed {
                    workbench_pane::recompute_find_matches(win);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return;
            }
            0x59 => {
                if win.document.redo() {
                    workbench_pane::recompute_find_matches(win);
                    if win.visible {
                        let _ = win.render_workbench_window();
                    }
                }
                return;
            }
            _ => {}
        }
        if win.image.is_some() && !matches!(win.view_mode, OcrViewMode::Text) {
            if vk == VK_OEM_PLUS || vk == VK_ADD {
                let cp = canvas_view::canvas_pane_rect(win);
                let target = OcrResultViewMath::step_zoom_in(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            if vk == VK_OEM_MINUS || vk == VK_SUBTRACT {
                let cp = canvas_view::canvas_pane_rect(win);
                let target = OcrResultViewMath::step_zoom_out(win.zoom);
                apply_zoom_centered(win, cp, target);
                return;
            }
            if vk.0 == 0x30 || vk == VK_NUMPAD0 {
                win.zoom = OcrResultViewMath::DEFAULT_CANVAS_ZOOM;
                win.pan_x = 0.0;
                win.pan_y = 0.0;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
                return;
            }
        }
    }

    match vk {
        VK_F11 => {
            let hw = HWND(win.hwnd_raw as *mut c_void);
            let work = if !hw.is_invalid() && !hw.0.is_null() {
                monitor_work_area_for_hwnd(hw)
            } else {
                let r = query_primary_work_area();
                t3k_ocr::types::PixelRect::new(r.left, r.top, r.width(), r.height())
            };
            win.toggle_maximize_restore(work);
        }
        VK_PRIOR => {
            let wp = workbench_pane::workbench_pane_rect(win);
            let page_h = workbench_pane::text_content_viewport_rect(win, wp)
                .height()
                .max(120.0)
                * 0.85;
            win.text_scroll_y = (win.text_scroll_y - page_h).clamp(0.0, win.text_max_scroll);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_NEXT => {
            let wp = workbench_pane::workbench_pane_rect(win);
            let page_h = workbench_pane::text_content_viewport_rect(win, wp)
                .height()
                .max(120.0)
                * 0.85;
            win.text_scroll_y = (win.text_scroll_y + page_h).clamp(0.0, win.text_max_scroll);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_ESCAPE => {
            if win.roi_selecting {
                win.roi_selecting = false;
                win.is_marquee_selecting = false;
            } else if win.has_canvas_char_selection() {
                win.canvas_sel_anchor = None;
                win.canvas_sel_caret = None;
            } else if !win.selected_canvas_lines.is_empty() {
                win.selected_canvas_lines.clear();
            } else if win.has_row_selection() {
                win.selected_row_anchor = -1;
                win.selected_row_end = -1;
            } else if win.has_char_selection() {
                win.text_anchor = win.text_caret;
            } else if win.show_find_bar {
                win.show_find_bar = false;
                win.find_focus_field = 255;
            } else if win.is_marquee_selecting {
                win.is_marquee_selecting = false;
            } else {
                win.close();
                return;
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_F3 => {
            workbench_pane::jump_find_match(win, !shift);
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_TAB => {
            if win.show_find_bar {
                win.find_focus_field = if win.find_focus_field == 0 { 1 } else { 0 };
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            } else if !win.translate_state.translated_lines.is_empty()
                || win.translate_state.rendered_translated.is_some()
            {
                win.trigger_translate();
            }
        }
        VK_SPACE if !win.is_text_input_active() => {
            if win.showing_translated && !win.peeking_original {
                win.peeking_original = true;
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
            if win.image.is_some() && win.view_mode != OcrViewMode::Text {
                win.space_pan_key_held = true;
            }
        }
        VK_LEFT => {
            if win.has_caret {
                workbench_pane::move_caret_h(win, -1, shift);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        VK_RIGHT => {
            if win.has_caret {
                workbench_pane::move_caret_h(win, 1, shift);
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        VK_UP => {
            if win.has_row_selection() {
                let max_r = (win.document.rows().len().saturating_sub(1)) as i32;
                let next_r = (win.selected_row_end - 1).clamp(0, max_r);
                win.selected_row_end = next_r;
                if !shift {
                    win.selected_row_anchor = next_r;
                }
                workbench_pane::scroll_row_into_view(win, next_r as usize);
            } else if win.has_caret {
                workbench_pane::move_caret_v(win, -1, shift);
            } else {
                let step = 42.0 * OcrResultViewMath::safe_scale(win.dpi_scale);
                win.text_scroll_y = (win.text_scroll_y - step).clamp(0.0, win.text_max_scroll);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_DOWN => {
            if win.has_row_selection() {
                let max_r = (win.document.rows().len().saturating_sub(1)) as i32;
                let next_r = (win.selected_row_end + 1).clamp(0, max_r);
                win.selected_row_end = next_r;
                if !shift {
                    win.selected_row_anchor = next_r;
                }
                workbench_pane::scroll_row_into_view(win, next_r as usize);
            } else if win.has_caret {
                workbench_pane::move_caret_v(win, 1, shift);
            } else {
                let step = 42.0 * OcrResultViewMath::safe_scale(win.dpi_scale);
                win.text_scroll_y = (win.text_scroll_y + step).clamp(0.0, win.text_max_scroll);
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_HOME => {
            if win.has_caret {
                workbench_pane::move_caret_home_end(win, false, shift);
            } else {
                win.text_scroll_y = 0.0;
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_END => {
            if win.has_caret {
                workbench_pane::move_caret_home_end(win, true, shift);
            } else {
                win.text_scroll_y = win.text_max_scroll;
            }
            if win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_BACK => {
            if workbench_pane::handle_text_backspace(win) && win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_DELETE => {
            if workbench_pane::handle_text_delete(win) && win.visible {
                let _ = win.render_workbench_window();
            }
        }
        VK_RETURN => {
            if win.has_caret {
                let _ = workbench_pane::handle_text_char(win, "\n");
                if win.visible {
                    let _ = win.render_workbench_window();
                }
            }
        }
        _ => {}
    }
}

pub(crate) fn handle_wm_char(win: &mut OcrResultWindow, code_unit: u16) {
    if (0xD800..=0xDBFF).contains(&code_unit) {
        win.pending_high_surrogate = Some(code_unit);
        return;
    }
    let ch = if (0xDC00..=0xDFFF).contains(&code_unit) {
        let Some(hi) = win.pending_high_surrogate.take() else {
            return;
        };
        let mut iter = std::char::decode_utf16([hi, code_unit]);
        match iter.next() {
            Some(Ok(c)) => c,
            _ => return,
        }
    } else {
        win.pending_high_surrogate = None;
        match char::from_u32(code_unit as u32) {
            Some(c) => c,
            None => return,
        }
    };

    if ch.is_control() {
        return;
    }
    if win.editing_translated_block.is_some() {
        let mut buf = [0u8; 4];
        insert_into_inline_translated_edit(win, ch.encode_utf8(&mut buf));
        if win.visible {
            let _ = win.render_workbench_window();
        }
        return;
    }
    if win.view_mode == OcrViewMode::InPlace {
        return;
    }
    if ch == ' ' && !win.is_text_input_active() {
        return;
    }
    let mut buf = [0u8; 4];
    let s = ch.encode_utf8(&mut buf);
    if workbench_pane::handle_text_char(win, s) && win.visible {
        let _ = win.render_workbench_window();
    }
}

#[cfg(test)]
mod tests {
    use super::super::HeaderHitItem;
    use super::*;
    use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrPixelFormat, OcrResult, PixelRect};

    #[test]
    fn nchittest_separates_resize_borders_header_buttons_and_caption() {
        let mut win = OcrResultWindow::default();
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::Close,
            rect: FloatRect::new(990.0, 4.0, 1036.0, 40.0),
            label: String::new(),
            active: false,
            enabled: true,
        });

        assert_eq!(
            classify_nchittest(&win, 2.0, 2.0, 1040.0, 680.0, false),
            HTTOPLEFT
        );
        assert_eq!(
            classify_nchittest(&win, 1038.0, 678.0, 1040.0, 680.0, false),
            HTBOTTOMRIGHT
        );
        assert_eq!(
            classify_nchittest(&win, 500.0, 20.0, 1040.0, 680.0, false),
            HTCAPTION
        );
        assert_eq!(
            classify_nchittest(&win, 1010.0, 20.0, 1040.0, 680.0, false),
            HTCLIENT
        );
        assert_eq!(
            classify_nchittest(&win, 2.0, 2.0, 1040.0, 680.0, true),
            HTCAPTION
        );
    }

    #[test]
    fn ocr_cursor_policy_respects_disabled_buttons_and_pan_bounds() {
        let mut win = OcrResultWindow::default();
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::Close,
            rect: FloatRect::new(0.0, 0.0, 30.0, 30.0),
            label: String::new(),
            active: false,
            enabled: true,
        });
        win.cached_header_items.push(HeaderHitItem {
            action: HeaderAction::Pin,
            rect: FloatRect::new(40.0, 0.0, 80.0, 30.0),
            label: String::new(),
            active: false,
            enabled: false,
        });
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_ARROW);
        win.hover_header_action = Some(HeaderAction::Close);
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_HAND);
        win.hover_header_action = Some(HeaderAction::Pin);
        assert_eq!(classify_ocr_cursor(&win, 50.0, 10.0), IDC_ARROW);
        win.is_panning_canvas = true;
        assert_eq!(classify_ocr_cursor(&win, 10.0, 10.0), IDC_SIZEALL);
    }

    #[test]
    fn esc_6_level_cascade_find_focus_isolation_and_inplace_ctrl_f_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = OcrResultWindow::default();
        let img = OcrImage {
            width: 400,
            height: 240,
            format: OcrPixelFormat::Bgra8,
            data: vec![240; 400 * 240 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![
                OcrResult::new("Line One", 0.99, PixelRect::new(10, 10, 120, 24)),
                OcrResult::new("Line Two", 0.99, PixelRect::new(10, 50, 120, 24)),
            ],
            ..Default::default()
        };
        win.open_with_extraction(img, page);
        win.view_mode = OcrViewMode::InPlace;

        open_find_replace_bar(&mut win, 0);
        assert_eq!(win.view_mode, OcrViewMode::Split);
        assert!(win.show_find_bar);

        win.search_query = "Line".to_string();
        win.find_cursor_char = 4;
        win.find_select_all = false;
        handle_key_down(&mut win, VK_LEFT);
        assert_eq!(win.find_cursor_char, 3);
        assert!(!win.has_caret);

        win.roi_selecting = true;
        win.canvas_sel_anchor = Some((0, 0));
        win.canvas_sel_caret = Some((0, 4));
        win.selected_canvas_lines = vec![0];
        win.selected_row_anchor = 0;
        win.selected_row_end = 0;
        win.find_focus_field = 255;

        handle_key_down(&mut win, VK_ESCAPE);
        assert!(!win.roi_selecting && win.visible);
        handle_key_down(&mut win, VK_ESCAPE);
        assert!(!win.has_canvas_char_selection() && win.visible);
        handle_key_down(&mut win, VK_ESCAPE);
        assert!(win.selected_canvas_lines.is_empty() && win.visible);
        handle_key_down(&mut win, VK_ESCAPE);
        assert!(!win.has_row_selection() && win.visible);
        handle_key_down(&mut win, VK_ESCAPE);
        assert!(!win.show_find_bar && win.visible);
        handle_key_down(&mut win, VK_ESCAPE);
        assert!(!win.visible);

        crate::native_win::destroy_native_window("ocr_result_window", &mut win.hwnd_raw);
    }
}
