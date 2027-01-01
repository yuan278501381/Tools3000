//! `capture/scroll_overlay/ocr_dispatch.rs` — 长截图独立 OCR 异步请求序号、UI 线程安全派发窗与安全直通标注入口。
//!
//! 关键工程契约：
//! 1. 使用独立单调递增序号 `SCROLL_OCR_REQUEST_SEQ`，绝不与 `ScrollCaptureOverlay::close()` 递增的
//!    `generation_token` 耦合，彻底杜绝点击 OCR 后因关闭覆盖层导致后台识别结果被静默丢弃。
//! 2. 后台工作线程仅执行纯像素 OCR 提取并写入结果槽位，随后通过 `PostMessageW(WM_APP_SCROLL_OCR_READY)`
//!    回到 UI 主线程的 `HWND_MESSAGE` 派发窗打开 `OcrResultWindow`，严禁跨线程建 Win32 窗口。

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use t3k_ocr::types::{OcrImage, OcrPageExtraction, OcrPixelFormat, OcrResult, PixelRect};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GetWindowThreadProcessId, HWND_MESSAGE, IsWindow,
    MNC_CLOSE, PostMessageW, RegisterClassExW, SC_CONTEXTHELP, SC_KEYMENU, WM_APP, WM_HELP,
    WM_MENUCHAR, WM_SYSCOMMAND, WNDCLASSEXW,
};
use windows::core::PCWSTR;

use crate::capture::collage_editor::export::CaptureExportConfig;
use crate::native_win::to_wide_null;

use super::auto_scroll::query_work_area_for_rect;
use super::standalone_edit::{
    StandaloneEditSourceKind, build_standalone_edit_request, launch_standalone_edit,
};

pub const CLASS_SCROLL_OCR_DISPATCHER: &str = "Tools3000_ScrollOcrDispatcher";
pub const WM_APP_SCROLL_OCR_READY: u32 = WM_APP + 0x73;

static SCROLL_OCR_REQUEST_SEQ: AtomicU64 = AtomicU64::new(0);
static SCROLL_OCR_DISPATCH_HWND: AtomicUsize = AtomicUsize::new(0);

struct PendingScrollOcrResult {
    seq: u64,
    image: OcrImage,
    page: OcrPageExtraction,
}

fn pending_scroll_ocr_slot() -> &'static Mutex<Option<PendingScrollOcrResult>> {
    static SLOT: OnceLock<Mutex<Option<PendingScrollOcrResult>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// 分配单调递增的长截图 OCR 独立请求序号（不受 `ScrollCaptureOverlay::close()` 影响）。
pub fn allocate_scroll_ocr_request_seq() -> u64 {
    SCROLL_OCR_REQUEST_SEQ.fetch_add(1, Ordering::AcqRel) + 1
}

/// 读取当前最新的长截图 OCR 请求序号。
pub fn current_scroll_ocr_request_seq() -> u64 {
    SCROLL_OCR_REQUEST_SEQ.load(Ordering::Acquire)
}

/// 纯函数：判断后台 OCR 线程返回的结果序号是否仍为最新有效请求。
pub const fn should_accept_scroll_ocr_result(active_seq: u64, result_seq: u64) -> bool {
    result_seq != 0 && result_seq == active_seq
}

/// 在 UI 主线程确保创建极轻量 message-only 隐藏派发窗 (`HWND_MESSAGE`)。
fn ensure_scroll_ocr_dispatcher_hwnd() -> Option<HWND> {
    if cfg!(test) {
        return None;
    }
    let existing = SCROLL_OCR_DISPATCH_HWND.load(Ordering::Acquire);
    if existing != 0 {
        let h = HWND(existing as *mut c_void);
        if unsafe { IsWindow(Some(h)).as_bool() } {
            let cur_tid = unsafe { GetCurrentThreadId() };
            if unsafe { GetWindowThreadProcessId(h, None) } == cur_tid {
                return Some(h);
            }
        }
    }
    let hmod = unsafe { GetModuleHandleW(PCWSTR::null()) }.ok()?;
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    let cls_w = to_wide_null(CLASS_SCROLL_OCR_DISPATCHER);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(scroll_ocr_dispatcher_wnd_proc),
        hInstance: hinst,
        lpszClassName: PCWSTR(cls_w.as_ptr()),
        ..Default::default()
    };
    let atom = unsafe { RegisterClassExW(&wc) };
    if atom == 0 {
        let err = unsafe { windows::Win32::Foundation::GetLastError() };
        if err.0 != 1410 {
            return None;
        }
    }
    let hwnd = unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(cls_w.as_ptr()),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinst),
            None,
        )
    }
    .ok()?;
    SCROLL_OCR_DISPATCH_HWND.store(hwnd.0 as usize, Ordering::Release);
    Some(hwnd)
}

/// UI 线程安全消费后台 OCR 线程投递的结果槽位并打开 `OcrResultWindow`。
pub fn consume_pending_scroll_ocr_on_ui_thread(expected_seq: u64) -> bool {
    let pending = {
        let Ok(mut slot) = pending_scroll_ocr_slot().lock() else {
            return false;
        };
        let Some(ref cur) = *slot else {
            return false;
        };
        if !should_accept_scroll_ocr_result(current_scroll_ocr_request_seq(), cur.seq)
            || (expected_seq != 0 && cur.seq != expected_seq)
        {
            return false;
        }
        slot.take()
    };
    let Some(item) = pending else {
        return false;
    };
    if let Ok(mut ow) = crate::studio_ocr::ocr_result::global_ocr_result_window().lock() {
        let _ = ow.open_with_extraction(item.image, item.page);
        return true;
    }
    false
}

unsafe extern "system" fn scroll_ocr_dispatcher_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT((MNC_CLOSE as isize) << 16),
        WM_HELP => LRESULT(1),
        WM_APP_SCROLL_OCR_READY => {
            let _ = consume_pending_scroll_ocr_on_ui_thread(wparam.0 as u64);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 异步执行长截图 OCR 识别并通过 `PostMessageW` 安全派发回 UI 主线程打开 `OcrResultWindow`。
pub fn dispatch_scroll_ocr_async(img: ImageBuf) -> u64 {
    let req_seq = allocate_scroll_ocr_request_seq();
    let dispatcher_raw = ensure_scroll_ocr_dispatcher_hwnd()
        .map(|h| h.0 as usize)
        .unwrap_or(0);
    if cfg!(test) {
        return req_seq;
    }

    let bgra = img.convert_to(PixelFormat::Bgra8Straight).to_tight();
    let ocr_img = OcrImage {
        width: bgra.width(),
        height: bgra.height(),
        format: OcrPixelFormat::Bgra8,
        data: bgra.as_bytes().to_vec(),
    };
    let _ = std::thread::Builder::new()
        .name("scroll-ocr".to_string())
        .spawn(move || {
            let lines: Vec<OcrResult> =
                crate::capture::inplace_translate_flow::run_ocr_line_boxes(&bgra, "auto")
                    .unwrap_or_default()
                    .into_iter()
                    .map(|b| OcrResult {
                        text: b.text,
                        confidence: 0.95,
                        box_rect: PixelRect::from_ltrb(
                            b.rect.left,
                            b.rect.top,
                            b.rect.right,
                            b.rect.bottom,
                        ),
                        char_boxes: b
                            .char_boxes
                            .into_iter()
                            .map(|cb| PixelRect::from_ltrb(cb.left, cb.top, cb.right, cb.bottom))
                            .collect(),
                        ..Default::default()
                    })
                    .collect();

            if !should_accept_scroll_ocr_result(current_scroll_ocr_request_seq(), req_seq) {
                return;
            }
            let page = OcrPageExtraction {
                lines,
                ..Default::default()
            };
            if let Ok(mut slot) = pending_scroll_ocr_slot().lock() {
                *slot = Some(PendingScrollOcrResult {
                    seq: req_seq,
                    image: ocr_img,
                    page,
                });
            }
            if dispatcher_raw != 0 {
                let h = HWND(dispatcher_raw as *mut c_void);
                unsafe {
                    if IsWindow(Some(h)).as_bool() {
                        let _ = PostMessageW(
                            Some(h),
                            WM_APP_SCROLL_OCR_READY,
                            WPARAM(req_seq as usize),
                            LPARAM(0),
                        );
                    }
                }
            }
        });
    req_seq
}

/// 供外部安全进入 1:1 长画布独立标注（彻底告别 `pin_id = 0` 破损路径）。
#[allow(dead_code)]
pub fn open_direct_annotate_from_scroll(img: ImageBuf, anchor_rect: RectI) {
    let work = query_work_area_for_rect(anchor_rect);
    let cfg = CaptureExportConfig::load_current();
    let req = build_standalone_edit_request(
        img,
        None,
        work,
        1,
        StandaloneEditSourceKind::ScrollCapture,
        cfg.format,
        cfg.quality,
        cfg.filename_template,
        Some(cfg.save_dir),
    );
    let _ = launch_standalone_edit(req);
}
