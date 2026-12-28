//! 原地无痕 OCR / 截图翻译结果浮层 (`studio_ocr/transient_overlay.rs` — `Tools3000_TransientResultOverlay`)。
//!
//! 严守 `#555` 架构契约：
//! - 100% 游离于常驻贴图池之外，绝不干扰贴图隐藏/分组/全部关闭；
//! - 真实 Win32 HWND + D2D 渲染、四周 6 DIP 外沿边框拖窗 + 严格继承贴图双击/中键关闭策略；
//! - 支持 0ms 无缝升格为常驻贴图（零二次 OCR / 零二次翻译）或一键转入 `OcrResultWindow` 工作台。

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use t3k_ocr::policy::geometry::{TransientCloseConfig, TransientClosePolicy, TransientShortcutBinding};
use t3k_ocr::types::{OcrImage, OcrPageExtraction, PixelRect};
use t3k_ocr::ui::transient_overlay::{
    CreateOverlayParams, OverlayInputAction, PromotionSnapshot, TransientOverlayCallbacks,
    TransientOverlayCoordinator, TransientOverlayMode, WINDOW_EDGE_DRAG_BAND_DIP,
    WindowDragQuery, should_start_window_drag_at,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_ESCAPE, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetClientRect, GetCursorPos, HTCAPTION, HTCLIENT, IDC_ARROW,
    IDC_SIZEALL, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SetCursor, WM_CLOSE,
    WM_HELP, WM_KEYDOWN, WM_LBUTTONDBLCLK, WM_MBUTTONUP, WM_MENUCHAR, WM_NCHITTEST, WM_RBUTTONUP,
    WM_SETCURSOR, WM_SYSCOMMAND, WM_SYSKEYDOWN,
};

use crate::capture::inplace_translate_flow::{InPlaceTranslateMode, TranslateSessionState};
use crate::capture::pin_windows::apply_restored_pins_from_ledger;
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::{
    draw_themed_card_d2d, draw_themed_text_d2d, ensure_layered_popup_window, make_backdrop_query,
    present_layered_d2d_window,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::studio_ocr::ocr_result::global_ocr_result_window;
use crate::surface_host::mark_window_hidden;
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_TRANSIENT_OVERLAY: &str = "Tools3000_TransientResultOverlay";

fn transient_hwnds() -> &'static Mutex<HashMap<u64, usize>> {
    static MAP: OnceLock<Mutex<HashMap<u64, usize>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn hwnd_to_transient_id() -> &'static Mutex<HashMap<isize, u64>> {
    static MAP: OnceLock<Mutex<HashMap<isize, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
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
            let rendered_translated = snap.translated_image.as_ref().and_then(|img| {
                let bgra = img.to_bgra8();
                let w = bgra.width.max(1);
                let h = bgra.height.max(1);
                ImageBuf::from_vec(w, h, (w as usize) * 4, PixelFormat::Bgra8Straight, bgra.data)
            });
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
    coordinator: Arc<TransientOverlayCoordinator>,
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
        let default_pin_shortcut = TransientShortcutBinding {
            ctrl: true,
            alt: false,
            shift: false,
            win: false,
            vk: b'T' as u16,
            display_label: "Ctrl+T".to_string(),
        };
        let summary_text = page
            .lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let id = self.coordinator.create_with_page(CreateOverlayParams {
            source_image,
            screen_rect,
            mode,
            page,
            close_config,
            pin_shortcut: default_pin_shortcut,
            callbacks: TransientOverlayCallbacks {
                on_pin_to_desktop: Some(Box::new(promote_snapshot_to_pin)),
                on_open_in_workbench: Some(Box::new(open_snapshot_in_workbench)),
            },
        });
        let rect = RectI::new(
            screen_rect.x,
            screen_rect.y,
            screen_rect.x + screen_rect.width.max(120),
            screen_rect.y + screen_rect.height.max(48),
        );
        let mut raw = 0usize;
        if let Ok(hwnd) = ensure_layered_popup_window(
            &mut raw,
            CLASS_TRANSIENT_OVERLAY,
            "Tools3000 Transient Result",
            Some(transient_overlay_wnd_proc),
            IDC_ARROW,
            rect,
            false,
            true,
            false,
            id as isize,
        ) {
            if let Ok(mut m) = transient_hwnds().lock() {
                m.insert(id, raw);
            }
            if let Ok(mut rev) = hwnd_to_transient_id().lock() {
                rev.insert(hwnd.0 as isize, id);
            }
            let snap = OverlayThemeHub::global().snapshot();
            let bq = make_backdrop_query(rect, &snap);
            let display = if summary_text.is_empty() {
                format!("{mode:?} Ready")
            } else {
                summary_text
            };
            let _ = present_layered_d2d_window(
                &format!("transient_overlay_{id}"),
                hwnd,
                rect,
                8,
                248,
                true,
                Some(&bq),
                |gfx, rt, palette, style| {
                    let w = rect.width().max(1) as f32;
                    let h = rect.height().max(1) as f32;
                    draw_themed_card_d2d(rt, w, h, 8.0, palette, style);
                    draw_themed_text_d2d(
                        gfx,
                        rt,
                        &display,
                        RectF::new(10.0, 6.0, w - 10.0, h - 6.0),
                        palette.primary_text,
                        12.0,
                        TextWeight::Medium,
                        TextAlign::Leading,
                        TextParaAlign::Center,
                    );
                },
            );
        }
        id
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

    pub fn on_double_click(&self, id: u64, hit_bar: bool, hit_img: bool, hit_line: bool) -> OverlayInputAction {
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
        let raw_opt = transient_hwnds().lock().ok().and_then(|mut m| m.remove(&id));
        if let Some(raw) = raw_opt && raw != 0 {
            let hw = HWND(raw as *mut _);
            if let Ok(mut rev) = hwnd_to_transient_id().lock() {
                rev.remove(&(raw as isize));
            }
            mark_window_hidden(&format!("transient_overlay_{id}"), hw, crate::native_win::now_epoch_ms());
            unsafe {
                let _ = DestroyWindow(hw);
            }
        }
        self.coordinator.close(id)
    }

    pub fn close_all(&self) {
        let count = self.active_count();
        if count == 0 {
            return;
        }
        let ids: Vec<u64> = transient_hwnds()
            .lock()
            .map(|m| m.keys().copied().collect())
            .unwrap_or_default();
        for id in ids {
            let _ = self.close(id);
        }
    }
}

unsafe extern "system" fn transient_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let lookup = || {
        hwnd_to_transient_id()
            .lock()
            .ok()
            .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
    };
    match msg {
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let scale = OverlayThemeHub::global().capabilities().text_scale_factor.max(1.0);
            if TransientResultOverlay::global().edge_drag_hit(
                pt.x as f32,
                pt.y as f32,
                (rc.right - rc.left).max(1) as f32,
                (rc.bottom - rc.top).max(1) as f32,
                scale,
            ) {
                return LRESULT(HTCAPTION as isize);
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_SETCURSOR => {
            if (lparam.0 & 0xFFFF) as u16 as u32 == HTCLIENT {
                let mut cur_id = IDC_ARROW;
                let mut pt = POINT::default();
                let mut rc = RECT::default();
                if unsafe {
                    GetCursorPos(&mut pt).is_ok()
                        && ScreenToClient(hwnd, &mut pt).as_bool()
                        && GetClientRect(hwnd, &mut rc).is_ok()
                } {
                    let scale = OverlayThemeHub::global().capabilities().text_scale_factor.max(1.0);
                    if TransientResultOverlay::global().edge_drag_hit(
                        pt.x as f32,
                        pt.y as f32,
                        (rc.right - rc.left).max(1) as f32,
                        (rc.bottom - rc.top).max(1) as f32,
                        scale,
                    ) {
                        cur_id = IDC_SIZEALL;
                    }
                }
                if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                    unsafe {
                        let _ = SetCursor(Some(cur));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDBLCLK => {
            if let Some(id) = lookup()
                && matches!(
                    TransientResultOverlay::global().on_double_click(id, false, true, false),
                    OverlayInputAction::CloseOverlay
                )
            {
                let _ = TransientResultOverlay::global().close(id);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if let Some(id) = lookup()
                && matches!(
                    TransientResultOverlay::global().on_middle_click(id, false),
                    OverlayInputAction::CloseOverlay
                )
            {
                let _ = TransientResultOverlay::global().close(id);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(id) = lookup()
                && matches!(
                    TransientResultOverlay::global().on_right_click(id, false),
                    OverlayInputAction::CloseOverlay
                )
            {
                let _ = TransientResultOverlay::global().close(id);
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u16;
            let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
            let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
            let alt = msg == WM_SYSKEYDOWN
                || unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
            let is_repeat = (lparam.0 & 0x4000_0000) != 0;
            if let Some(id) = lookup() {
                if vk == VK_ESCAPE.0 {
                    let _ = TransientResultOverlay::global().close(id);
                } else if TransientResultOverlay::global()
                    .matches_pin_shortcut(id, vk, ctrl, shift, alt, is_repeat)
                    || (!ctrl && !shift && !alt && vk == b'P' as u16)
                {
                    let _ = TransientResultOverlay::global().promote_to_pin(id);
                } else if !ctrl && !shift && !alt && vk == b'W' as u16 {
                    let _ = TransientResultOverlay::global().open_in_workbench(id);
                }
            }
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            if let Some(id) = lookup() {
                let _ = TransientResultOverlay::global().close(id);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::{close_pin_window, live_pin_count};

    #[test]
    fn transient_overlay_promotes_to_pin_zero_ms_and_closes_self() {
        let _ui_guard = crate::native_win::lock_test_ui();
        use t3k_ocr::types::OcrPixelFormat;
        let host = TransientResultOverlay::global();
        let img = OcrImage {
            width: 32,
            height: 24,
            format: OcrPixelFormat::Bgra8,
            data: vec![128; 32 * 24 * 4],
        };
        let page = OcrPageExtraction {
            lines: vec![],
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
            PixelRect::new(220, 140, 32, 24),
            TransientOverlayMode::Translate,
            page.clone(),
            TransientCloseConfig::default(),
        );
        assert!(host.edge_drag_hit(3.0, 12.0, 32.0, 24.0, 1.0));
        assert!(host.matches_pin_shortcut(id, b'T' as u16, true, false, false, false));
        assert!(host.promote_to_pin(id));
        assert!(live_pin_count() >= 1);

        let id_r = host.spawn_overlay(
            img,
            PixelRect::new(260, 180, 32, 24),
            TransientOverlayMode::Ocr,
            page,
            TransientCloseConfig::default(),
        );
        assert_eq!(host.on_right_click(id_r, false), OverlayInputAction::CloseOverlay);
        let _ = host.close(id_r);

        let expected_id = (220u64 & 0xFFFF).wrapping_mul(1_000_003);
        let _ = close_pin_window(expected_id);

        // 验证 SC_KEYMENU / SC_CONTEXTHELP 与 WM_HELP 均被阻断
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
    fn open_snapshot_in_workbench_preserves_image_boxes_and_translation() {
        let _ui_guard = crate::native_win::lock_test_ui();
        use t3k_ocr::types::{OcrPixelFormat, OcrResult};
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
