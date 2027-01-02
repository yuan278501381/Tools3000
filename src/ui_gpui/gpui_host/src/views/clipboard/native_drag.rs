// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/native_drag.rs — 同线程原生 COM OLE DoDragDrop + #561-B 三入口拖出贴图
//
// 核心工程设计（1:1 对标 main:ClipboardNativeDrag.cpp）：
//   1. 第一引擎（同线程原生 COM OLE DoDragDrop）：
//      - 在拥有 GPUI 剪贴板 HWND 的同一 UI 线程中同步执行 `OleInitialize` + `DoDragDrop`；
//      - 完整实现标准 COM `IDataObject` / `IEnumFORMATETC` / `IDropSource`，提供：
//        `CF_HDROP` / 24bpp 白底 Alpha 合成 `CF_DIB` / `PNG` / `CF_UNICODETEXT` /
//        `CP_ACP` 编码 `CF_TEXT` / 真实哈希 `HTML Format`；
//      - 完整恢复 `classifyCursorDropRelation` + `shouldRecordOleDataRetrieval` +
//        `forceBypassAtDrop` + 目标 PID 消费隔离（杜绝中转窗 / 自身预读污染 `any_data_retrieved`）；
//      - 补回 `GiveFeedback` 柔化光标（合法外部落点 `DROPEFFECT_NONE` 时切换 `IDC_ARROW`）；
//      - `AttachThreadInput` 零失焦借用 + 16ms 看门狗（`ScreenToClient` 坐标转换 +
//        `PostMessageW` / `PostThreadMessageW` 双投递），跨 UIPI 场景不误判 `CANCELLED`；
//      - 落地 4 重落点安全过滤 (`drop_target_safety.rs`)，经 `nativeDragFinished` 将
//        `terminalKind` / `preserveInlineEdit` / `isMultiProcessWebHost` / `targetIsHigherIl`
//        透传至高权限 P1 执行第二引擎五步确定性管线；
//   2. #561-B 三入口「拖出贴图」同线程模态追踪。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;

use serde_json::json;
use t3k_clipboard_ui_core::pin_drag_out::PinDragTrigger;
use t3k_clipboard_ui_core::protocol::ClipboardItemDto;
use windows::core::{implement, Error, InRef, BOOL, HRESULT};
use windows::Win32::Foundation::{
    GlobalFree, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    DV_E_DVASPECT, DV_E_FORMATETC, DV_E_LINDEX, DV_E_TYMED, E_INVALIDARG, E_NOTIMPL, E_POINTER,
    HGLOBAL, HWND, LPARAM, OLE_E_ADVISENOTSUPPORTED, POINT, RECT, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    IAdviseSink, IDataObject, IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA,
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE, GMEM_ZEROINIT,
};
use windows::Win32::System::Ole::{
    DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize, OleUninitialize, CF_DIB, CF_HDROP,
    CF_TEXT, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MK_RBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON,
    VK_RBUTTON,
};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetAncestor, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible, KillTimer,
    LoadCursorW, MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, PostQuitMessage,
    PostThreadMessageW, SetCursor, SetTimer, TranslateMessage, WindowFromPoint, GA_ROOT,
    IDC_ARROW, MSG, PM_REMOVE, QS_ALLINPUT, SM_SWAPBUTTON, WM_KEYDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP,
};

pub use super::drop_target_safety::{
    is_single_http_url_text, should_bypass_ole_text_drop_for_exe, should_record_ole_data_retrieval,
    CursorDropZoneRelation, NativeDragOutcomeInput, SafeDropTargetResolution, TerminalPasteKind,
};
use super::drop_target_safety::{
    is_point_near_inline_edit_rect, normalize_valid_drop_target_hwnd,
    query_active_inline_edit_in_window, query_process_exe_lower_for_hwnd, query_window_dpi_scale,
    resolve_native_drag_outcome, resolve_safe_external_drop_target,
};

const DATA_S_SAMEFORMATETC: HRESULT = HRESULT(0x00040130u32 as i32);
const STG_E_MEDIUMFULL: HRESULT = HRESULT(0x80030070u32 as i32);
const MAX_HTML_BYTES: usize = 512 * 1024;
const PIN_DRAG_POLL_MS: u32 = 8;
const CP_ACP: u32 = 0;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn WideCharToMultiByte(
        code_page: u32,
        dw_flags: u32,
        lp_wide_char_str: *const u16,
        cch_wide_char: i32,
        lp_multi_byte_str: *mut u8,
        cb_multi_byte: i32,
        lp_default_char: *const u8,
        lp_used_default_char: *mut i32,
    ) -> i32;
}

/// 与 C++ `NativeDragStatus` 数值对齐的拖拽结束状态码
#[allow(dead_code)]
pub const NATIVE_DRAG_STATUS_FAILED_OR_SKIPPED: i32 = 0;
pub const NATIVE_DRAG_STATUS_CANCELLED: i32 = 1;
pub const NATIVE_DRAG_STATUS_DROPPED_BY_OLE: i32 = 2;
pub const NATIVE_DRAG_STATUS_NEED_SMART_PASTE: i32 = 3;

/// 与 C++ `PinDragStatus` 数值对齐的拖贴状态码
pub const PIN_DRAG_STATUS_COMMITTED: i32 = 0;
pub const PIN_DRAG_STATUS_CANCELLED_INSIDE_POPUP: i32 = 1;
pub const PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE: i32 = 2;
pub const PIN_DRAG_STATUS_CANCELLED_BY_OPPOSITE_BTN: i32 = 3;
pub const PIN_DRAG_STATUS_CANCELLED_BY_EARLY_RELEASE: i32 = 4;
pub const PIN_DRAG_STATUS_CANCELLED_BY_WINDOW_LOST: i32 = 5;

/// 跨 UIPI 外部物理松手与取消原子槽（由高权限 P1 `WH_MOUSE_LL` / `WH_KEYBOARD_LL` 经
/// `WM_CLIP_EXTERNAL_POINTER_UP` / `WM_CLIP_EXTERNAL_DRAG_CANCEL` 写入，0ms 穿透 High-IL 阻塞）。
static EXTERNAL_DRAG_POINTER_UP_MSG: AtomicU32 = AtomicU32::new(0);
static EXTERNAL_DRAG_CANCELLED: AtomicBool = AtomicBool::new(false);

pub fn clear_external_drag_signals() {
    EXTERNAL_DRAG_POINTER_UP_MSG.store(0, Ordering::Release);
    EXTERNAL_DRAG_CANCELLED.store(false, Ordering::Release);
}

pub fn notify_external_pointer_up(raw_mouse_up_msg: u32) {
    if raw_mouse_up_msg != 0 {
        EXTERNAL_DRAG_POINTER_UP_MSG.store(raw_mouse_up_msg, Ordering::Release);
    }
}

pub fn notify_external_drag_cancel() {
    EXTERNAL_DRAG_CANCELLED.store(true, Ordering::Release);
}

#[inline]
fn external_primary_button_released(swapped: bool) -> bool {
    let msg = EXTERNAL_DRAG_POINTER_UP_MSG.load(Ordering::Acquire);
    if swapped {
        msg == WM_RBUTTONUP
    } else {
        msg == WM_LBUTTONUP
    }
}

#[inline]
fn external_middle_button_released() -> bool {
    EXTERNAL_DRAG_POINTER_UP_MSG.load(Ordering::Acquire) == WM_MBUTTONUP
}

#[derive(Debug, Clone, Default)]
pub struct NativeDragPayload {
    pub unicode_text: String,
    pub html_bytes: Vec<u8>,
    pub file_paths: Vec<String>,
    pub lazy_image_path: Option<PathBuf>,
    /// 多选混合类型（如图片 + 文本 + 文件保序混拖）必须绕过单格式 OLE 局部截断，
    /// 交由高权限 P1 第二引擎执行按勾选序号保序串行投递。
    pub bypass_ole_for_serial_batch: bool,
}

impl NativeDragPayload {
    pub fn has_any_format(&self) -> bool {
        !self.unicode_text.is_empty()
            || !self.html_bytes.is_empty()
            || !self.file_paths.is_empty()
            || self.lazy_image_path.is_some()
            || self.bypass_ole_for_serial_batch
    }

    pub fn is_pure_text(&self) -> bool {
        !self.bypass_ole_for_serial_batch
            && self.file_paths.is_empty()
            && self.lazy_image_path.is_none()
            && !self.unicode_text.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct NativeDragResult {
    pub status: i32,
    pub target_root_hwnd: isize,
    pub drop_x: i32,
    pub drop_y: i32,
    pub need_smart_paste: bool,
    pub terminal_kind: TerminalPasteKind,
    pub is_multiprocess_web_host: bool,
    pub preserve_inline_edit: bool,
    pub target_is_higher_il: bool,
    pub target_exe_lower: String,
}

impl NativeDragResult {
    #[inline]
    pub fn delivered(&self) -> bool {
        self.status == NATIVE_DRAG_STATUS_DROPPED_BY_OLE
            || self.status == NATIVE_DRAG_STATUS_NEED_SMART_PASTE
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PinDragResult {
    pub status: i32,
    pub drop_x: i32,
    pub drop_y: i32,
}

impl PinDragResult {
    pub fn committed(&self) -> bool {
        self.status == PIN_DRAG_STATUS_COMMITTED
    }
}

fn is_safe_relative_blob_name(name: &str) -> bool {
    !name.is_empty() && !name.contains("..") && !name.contains('\\') && !name.contains('/')
}

/// 根据剪贴板条目与 blobs 目录构建原生 OLE 拖拽载荷：
/// - 优先消费完整未截断 `item.text`；
/// - 图片与富文本 `html_file` 统一经 SSOT `resolve_media_blob_path` 寻址（优先 256 桶分片 `blobs/<xx>/<name>`，自动兼容旧平铺目录）；
/// - 严禁拼造不存在的 `item_<id>.html`；4K 图片采用按需懒加载，起拖 0ms 零阻塞。
pub fn build_drag_payload_for_item(item: &ClipboardItemDto, blobs_dir: &Path) -> NativeDragPayload {
    let mut out = NativeDragPayload::default();
    match item.kind.as_str() {
        "image" => {
            if is_safe_relative_blob_name(&item.image_file) {
                let p = t3k_clipboard_ui_core::media::resolve_media_blob_path(
                    blobs_dir,
                    &item.image_file,
                );
                if p.is_file() {
                    out.file_paths.push(p.to_string_lossy().to_string());
                    out.lazy_image_path = Some(p);
                }
            }
        }
        "files" => {
            let raw = item
                .text
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(item.preview.as_str());
            let mut joined = String::new();
            for line in raw.lines() {
                let t = line.trim();
                if t.is_empty() {
                    continue;
                }
                out.file_paths.push(t.to_string());
                if !joined.is_empty() {
                    joined.push('\n');
                }
                joined.push_str(t);
            }
            out.unicode_text = joined;
        }
        _ => {
            let text = item
                .text
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(item.preview.as_str());
            out.unicode_text = text.to_string();
            // 仅读取真实哈希 htmlFile 富文本伴随文件（走 256 桶分片 + 旧平铺 SSOT 寻址），杜绝落入不存在的 item_<id>.html
            if item.has_rich_text && is_safe_relative_blob_name(&item.html_file) {
                let html_path = t3k_clipboard_ui_core::media::resolve_media_blob_path(
                    blobs_dir,
                    &item.html_file,
                );
                if let Ok(meta) = std::fs::metadata(&html_path)
                    && meta.is_file()
                    && (meta.len() as usize) <= MAX_HTML_BYTES
                    && let Ok(bytes) = std::fs::read(&html_path)
                {
                    out.html_bytes = bytes;
                }
            }
        }
    }
    out
}

/// 纯函数：根据保序勾选条目列表构建原生拖拽载荷（支持单条、全文本保序合并、全图/全文件保序多文件 `CF_HDROP` 与混合保序串行批次）。
pub fn build_drag_payload_for_items(
    items: &[ClipboardItemDto],
    separator: &str,
    blobs_dir: &Path,
) -> NativeDragPayload {
    if items.is_empty() {
        return NativeDragPayload::default();
    }
    if items.len() == 1 {
        return build_drag_payload_for_item(&items[0], blobs_dir);
    }

    let mut has_text = false;
    let mut has_media_or_files = false;
    let mut text_parts: Vec<String> = Vec::new();
    let mut ordered_paths: Vec<String> = Vec::new();
    let mut first_image_path: Option<PathBuf> = None;

    for item in items {
        match item.kind.as_str() {
            "image" => {
                if is_safe_relative_blob_name(&item.image_file) {
                    let p = t3k_clipboard_ui_core::media::resolve_media_blob_path(
                        blobs_dir,
                        &item.image_file,
                    );
                    if p.is_file() {
                        has_media_or_files = true;
                        ordered_paths.push(p.to_string_lossy().to_string());
                        if first_image_path.is_none() {
                            first_image_path = Some(p);
                        }
                    }
                }
            }
            "files" => {
                let raw = item
                    .text
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(item.preview.as_str());
                for line in raw.lines() {
                    let t = line.trim();
                    if !t.is_empty() {
                        has_media_or_files = true;
                        ordered_paths.push(t.to_string());
                    }
                }
            }
            _ => {
                let text = item
                    .text
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(item.preview.as_str());
                if !text.is_empty() {
                    has_text = true;
                    text_parts.push(text.to_string());
                }
            }
        }
    }

    // 1. 纯文本/色值批量：严格按勾选顺序用当前分隔符拼接
    if has_text && !has_media_or_files {
        return NativeDragPayload {
            unicode_text: text_parts.join(separator),
            ..Default::default()
        };
    }

    // 2. 纯图片/纯文件批量：保序组装多文件 CF_HDROP（Explorer/微信原生直收；跨 UIPI/网页自动跌落 P1 保序串行投递）
    if has_media_or_files && !has_text {
        return NativeDragPayload {
            file_paths: ordered_paths,
            // 多图时避免仅暴露首图 CF_DIB 导致目标只接收第一张而丢弃其余选中项
            lazy_image_path: if items.len() == 1 {
                first_image_path
            } else {
                None
            },
            ..Default::default()
        };
    }

    // 3. 混合批量（例如：①图片 -> ②文本 -> ③文本 -> ④文件）：
    //    主动绕过单格式 OLE 局部截断，交由 P1 高权限第二引擎严格按勾选顺序分步投递！
    if has_text && has_media_or_files {
        return NativeDragPayload {
            bypass_ole_for_serial_batch: true,
            ..Default::default()
        };
    }

    NativeDragPayload::default()
}

fn html_format_id() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!("HTML Format")) as u16
    })
}

fn png_format_id() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) as u16 })
}

/// 使用 Win32 `WideCharToMultiByte(CP_ACP, ...)` 将 UTF-8 文本编码为系统本地 ANSI 代码页字节（含 NUL 终止符），
/// 彻底修复中文/CJK 字符在旧版仅消费 `CF_TEXT` 宿主的乱码 `'?'` 问题。
pub fn encode_text_to_system_acp_nul(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() {
        return None;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return None;
    }
    let needed = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if needed <= 0 {
        return None;
    }
    let mut ansi = vec![0u8; needed as usize + 1];
    let written = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            ansi.as_mut_ptr(),
            needed,
            std::ptr::null(),
            std::ptr::null_mut(),
        )
    };
    if written <= 0 {
        return None;
    }
    ansi.truncate(written as usize);
    ansi.push(0);
    Some(ansi)
}

unsafe fn alloc_hglobal_bytes(bytes: &[u8]) -> Option<HGLOBAL> {
    if bytes.is_empty() {
        return None;
    }
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len()).ok()?;
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            let _ = GlobalFree(Some(h));
            return None;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(h);
        Some(h)
    }
}

unsafe fn alloc_unicode_text_hglobal(text: &str) -> Option<HGLOBAL> {
    if text.is_empty() {
        return None;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let byte_slice = std::slice::from_raw_parts(
            wide.as_ptr() as *const u8,
            wide.len() * std::mem::size_of::<u16>(),
        );
        alloc_hglobal_bytes(byte_slice)
    }
}

unsafe fn alloc_ansi_text_hglobal(text: &str) -> Option<HGLOBAL> {
    let bytes = encode_text_to_system_acp_nul(text)?;
    unsafe { alloc_hglobal_bytes(&bytes) }
}

unsafe fn alloc_hdrop_hglobal(paths: &[String]) -> Option<HGLOBAL> {
    if paths.is_empty() {
        return None;
    }
    let mut wide_chars: Vec<u16> = Vec::new();
    for p in paths {
        if p.is_empty() {
            continue;
        }
        wide_chars.extend(p.encode_utf16());
        wide_chars.push(0);
    }
    if wide_chars.is_empty() {
        return None;
    }
    wide_chars.push(0);

    let header_len = std::mem::size_of::<DROPFILES>();
    let total_bytes = header_len + wide_chars.len() * std::mem::size_of::<u16>();
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes).ok()?;
        let ptr = GlobalLock(h) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(h));
            return None;
        }
        let df = ptr as *mut DROPFILES;
        (*df).pFiles = header_len as u32;
        (*df).fWide = BOOL(1);
        std::ptr::copy_nonoverlapping(
            wide_chars.as_ptr() as *const u8,
            ptr.add(header_len),
            wide_chars.len() * std::mem::size_of::<u16>(),
        );
        let _ = GlobalUnlock(h);
        Some(h)
    }
}

/// 将原始图片字节按需解码为 24bpp Bottom-Up 白底 Alpha 合成 `CF_DIB`（彻底修复透明 PNG 变黑底）
pub fn decode_image_bytes_to_dib_24bpp(raw: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let row_bytes = (w as usize).checked_mul(3)?;
    let stride = (row_bytes + 3) & !3;
    let img_size = stride.checked_mul(h as usize)?;
    let mut out = Vec::with_capacity(40 + img_size);

    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight (positive = bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    out.extend_from_slice(&(img_size as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    let pad = stride - row_bytes;
    let rgba_stride = (w as usize).checked_mul(4)?;
    let raw_rgba = img.as_raw();
    for y in (0..h as usize).rev() {
        let row_start = y * rgba_stride;
        for px in raw_rgba[row_start..row_start + rgba_stride]
            .as_chunks::<4>()
            .0
        {
            let a = u16::from(px[3]);
            let (r, g, b) = if a == 255 {
                (px[0], px[1], px[2])
            } else if a == 0 {
                (255, 255, 255)
            } else {
                let inv = 255 - a;
                (
                    ((u16::from(px[0]) * a + 255 * inv + 127) / 255) as u8,
                    ((u16::from(px[1]) * a + 255 * inv + 127) / 255) as u8,
                    ((u16::from(px[2]) * a + 255 * inv + 127) / 255) as u8,
                )
            };
            out.extend_from_slice(&[b, g, r]);
        }
        out.resize(out.len() + pad, 0);
    }
    Some(out)
}

#[derive(Clone, Copy)]
struct SendFormatEtc(FORMATETC);

unsafe impl Send for SendFormatEtc {}
unsafe impl Sync for SendFormatEtc {}

#[implement(IEnumFORMATETC)]
struct FormatEtcEnum {
    formats: Vec<SendFormatEtc>,
    index: AtomicUsize,
}

impl IEnumFORMATETC_Impl for FormatEtcEnum_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        if rgelt.is_null() {
            return E_INVALIDARG;
        }
        if celt > 1 && pceltfetched.is_null() {
            return E_INVALIDARG;
        }
        let mut fetched = 0u32;
        let mut idx = self.index.load(Ordering::Relaxed);
        while fetched < celt && idx < self.formats.len() {
            unsafe {
                *rgelt.add(fetched as usize) = self.formats[idx].0;
            }
            fetched += 1;
            idx += 1;
        }
        self.index.store(idx, Ordering::Relaxed);
        if !pceltfetched.is_null() {
            unsafe {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let next = self
            .index
            .load(Ordering::Relaxed)
            .saturating_add(celt as usize);
        if next > self.formats.len() {
            self.index.store(self.formats.len(), Ordering::Relaxed);
            return Err(Error::from(S_FALSE));
        }
        self.index.store(next, Ordering::Relaxed);
        Ok(())
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.index.store(0, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        let cloned = FormatEtcEnum {
            formats: self.formats.clone(),
            index: AtomicUsize::new(self.index.load(Ordering::Relaxed)),
        };
        Ok(cloned.into())
    }
}

struct RetrievalTracker {
    any_data_retrieved: AtomicBool,
    last_retrieved_pid: AtomicU32,
}

impl RetrievalTracker {
    fn new() -> Self {
        Self {
            any_data_retrieved: AtomicBool::new(false),
            last_retrieved_pid: AtomicU32::new(0),
        }
    }

    fn record_external(&self, pid: u32) {
        self.any_data_retrieved.store(true, Ordering::Release);
        if pid != 0 {
            self.last_retrieved_pid.store(pid, Ordering::Release);
        }
    }

    fn retrieved_for_target(&self, target_pid: u32) -> bool {
        if !self.any_data_retrieved.load(Ordering::Acquire) {
            return false;
        }
        let last_pid = self.last_retrieved_pid.load(Ordering::Acquire);
        // 仅当未采样到 PID 或最后消费数据的进程与最终落点进程一致时认定 OLE 已消费，
        // 彻底杜绝拖拽途中掠过其他 Chromium/Electron 窗口 DragEnter 预读污染最终目标！
        target_pid == 0 || last_pid == 0 || last_pid == target_pid
    }
}

#[implement(IDataObject)]
struct ClipDataObject {
    payload: NativeDragPayload,
    formats: Vec<SendFormatEtc>,
    source_hwnd: isize,
    is_pure_text: bool,
    is_single_url: bool,
    tracker: std::sync::Arc<RetrievalTracker>,
    lazy_png: OnceLock<Option<Vec<u8>>>,
    lazy_dib: OnceLock<Option<Vec<u8>>>,
}

impl ClipDataObject {
    fn new(
        payload: NativeDragPayload,
        source_hwnd: HWND,
        tracker: std::sync::Arc<RetrievalTracker>,
    ) -> Self {
        let mut formats = Vec::new();
        let mut add = |cf: u16| {
            if cf == 0 {
                return;
            }
            formats.push(SendFormatEtc(FORMATETC {
                cfFormat: cf,
                ptd: std::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            }));
        };
        if !payload.file_paths.is_empty() {
            add(CF_HDROP.0);
        }
        if payload.lazy_image_path.is_some() {
            add(CF_DIB.0);
            add(png_format_id());
        }
        if !payload.unicode_text.is_empty() {
            add(CF_UNICODETEXT.0);
            add(CF_TEXT.0);
        }
        if !payload.html_bytes.is_empty() {
            add(html_format_id());
        }
        let is_pure_text = payload.is_pure_text();
        let is_single_url = is_pure_text && is_single_http_url_text(&payload.unicode_text);
        Self {
            payload,
            formats,
            source_hwnd: source_hwnd.0 as isize,
            is_pure_text,
            is_single_url,
            tracker,
            lazy_png: OnceLock::new(),
            lazy_dib: OnceLock::new(),
        }
    }

    /// 1:1 复刻 `main:classifyCursorDropRelation`：返回 `(落点关系, 目标进程 PID)`
    fn classify_cursor_drop_relation(&self) -> (CursorDropZoneRelation, u32) {
        if self.source_hwnd == 0 {
            return (CursorDropZoneRelation::NormalExternal, 0);
        }
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return (CursorDropZoneRelation::NormalExternal, 0);
            }
            let hit = WindowFromPoint(pt);
            if hit.0.is_null() || !IsWindow(Some(hit)).as_bool() {
                return (CursorDropZoneRelation::NormalExternal, 0);
            }
            let mut raw_root = GetAncestor(hit, GA_ROOT);
            if raw_root.0.is_null() {
                raw_root = hit;
            }
            let src = HWND(self.source_hwnd as *mut c_void);
            if raw_root == src || IsChild(src, raw_root).as_bool() {
                return (CursorDropZoneRelation::OverSourceSelf, 0);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(raw_root, Some(&mut pid));

            if !self.is_pure_text {
                return (CursorDropZoneRelation::NormalExternal, pid);
            }
            let Some(root) = normalize_valid_drop_target_hwnd(hit, src) else {
                return (CursorDropZoneRelation::NormalExternal, pid);
            };
            // 纯文本拖至原生非 OLE 重命名 Edit 框时主动绕过外层容器，走第二引擎免单击原地替换
            if let Some(edit_info) = query_active_inline_edit_in_window(root)
                && edit_info.is_native_non_ole_edit
            {
                let dpi = query_window_dpi_scale(root);
                let pad = (18.0 * dpi).round() as i32;
                let eh = HWND(edit_info.edit_hwnd_raw as *mut c_void);
                if hit == eh
                    || IsChild(eh, hit).as_bool()
                    || is_point_near_inline_edit_rect(pt.x, pt.y, edit_info.screen_rect, pad)
                {
                    return (CursorDropZoneRelation::OverTextBypassHost, pid);
                }
            }
            let exe = query_process_exe_lower_for_hwnd(root);
            if !exe.is_empty()
                && !should_record_ole_data_retrieval(false, true, &exe, self.is_single_url)
            {
                return (CursorDropZoneRelation::OverTextBypassHost, pid);
            }
            (CursorDropZoneRelation::NormalExternal, pid)
        }
    }

    fn validate_format(&self, fe: *const FORMATETC) -> HRESULT {
        if fe.is_null() {
            return E_INVALIDARG;
        }
        let f = unsafe { &*fe };
        if f.dwAspect != DVASPECT_CONTENT.0 && f.dwAspect != 0 {
            return DV_E_DVASPECT;
        }
        if f.lindex != -1 && f.lindex != 0 {
            return DV_E_LINDEX;
        }
        if (f.tymed & (TYMED_HGLOBAL.0 as u32)) == 0 {
            return DV_E_TYMED;
        }
        if self.payload.bypass_ole_for_serial_batch {
            return DV_E_FORMATETC;
        }
        if self.is_pure_text
            && self.classify_cursor_drop_relation().0 != CursorDropZoneRelation::NormalExternal
        {
            return DV_E_FORMATETC;
        }
        if self.formats.iter().any(|s| s.0.cfFormat == f.cfFormat) {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }

    fn ensure_png_bytes(&self) -> Option<&[u8]> {
        self.lazy_png
            .get_or_init(|| {
                let p = self.payload.lazy_image_path.as_ref()?;
                std::fs::read(p).ok()
            })
            .as_deref()
    }

    fn ensure_dib_bytes(&self) -> Option<&[u8]> {
        self.lazy_dib
            .get_or_init(|| {
                let png = self.ensure_png_bytes()?;
                decode_image_bytes_to_dib_24bpp(png)
            })
            .as_deref()
    }
}

impl IDataObject_Impl for ClipDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let hr = self.validate_format(pformatetcin);
        if hr.is_err() {
            return Err(Error::from(hr));
        }
        let cf = unsafe { (*pformatetcin).cfFormat };
        let html_cf = html_format_id();
        let png_cf = png_format_id();

        let hmem: Option<HGLOBAL> = unsafe {
            if cf == CF_UNICODETEXT.0 {
                alloc_unicode_text_hglobal(&self.payload.unicode_text)
            } else if cf == CF_TEXT.0 {
                alloc_ansi_text_hglobal(&self.payload.unicode_text)
            } else if cf == CF_HDROP.0 {
                alloc_hdrop_hglobal(&self.payload.file_paths)
            } else if cf == CF_DIB.0 {
                self.ensure_dib_bytes().and_then(|b| alloc_hglobal_bytes(b))
            } else if html_cf != 0 && cf == html_cf {
                let mut nul = self.payload.html_bytes.clone();
                if nul.last() != Some(&0) {
                    nul.push(0);
                }
                alloc_hglobal_bytes(&nul)
            } else if png_cf != 0 && cf == png_cf {
                self.ensure_png_bytes().and_then(|b| alloc_hglobal_bytes(b))
            } else {
                None
            }
        };

        let Some(hglobal) = hmem else {
            return Err(Error::from(STG_E_MEDIUMFULL));
        };
        let (rel, pid) = self.classify_cursor_drop_relation();
        if rel == CursorDropZoneRelation::NormalExternal {
            self.tracker.record_external(pid);
        }
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: std::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(Error::from(DV_E_FORMATETC))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        self.validate_format(pformatetc)
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if pformatectin.is_null() || pformatetcout.is_null() {
            return E_POINTER;
        }
        unsafe {
            *pformatetcout = *pformatectin;
            (*pformatetcout).ptd = std::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> windows::core::Result<()> {
        Err(Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(Error::from(E_NOTIMPL));
        }
        let fmts = if self.payload.bypass_ole_for_serial_batch
            || (self.is_pure_text
                && self.classify_cursor_drop_relation().0 != CursorDropZoneRelation::NormalExternal)
        {
            Vec::new()
        } else {
            self.formats.clone()
        };
        let en = FormatEtcEnum {
            formats: fmts,
            index: AtomicUsize::new(0),
        };
        Ok(en.into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: InRef<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(Error::from(OLE_E_ADVISENOTSUPPORTED))
    }
}

struct DropSourceShared {
    cancelled: AtomicBool,
    released_left: AtomicBool,
    watchdog_finish: AtomicBool,
    watchdog_cancel: AtomicBool,
    watchdog_released_left: AtomicBool,
    last_cb_ms: AtomicU64,
}

impl DropSourceShared {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            released_left: AtomicBool::new(false),
            watchdog_finish: AtomicBool::new(false),
            watchdog_cancel: AtomicBool::new(false),
            watchdog_released_left: AtomicBool::new(false),
            last_cb_ms: AtomicU64::new(monotonic_ms()),
        }
    }
}

fn monotonic_ms() -> u64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

#[implement(IDropSource)]
struct ClipDropSource {
    shared: std::sync::Arc<DropSourceShared>,
    source_hwnd: isize,
}

impl IDropSource_Impl for ClipDropSource_Impl {
    fn QueryContinueDrag(
        &self,
        fescapepressed: BOOL,
        grfkeystate: MODIFIERKEYS_FLAGS,
    ) -> HRESULT {
        self.shared.last_cb_ms.store(monotonic_ms(), Ordering::Release);
        if fescapepressed.as_bool() || (grfkeystate.0 & MK_RBUTTON.0) != 0 {
            self.shared.cancelled.store(true, Ordering::Release);
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            self.shared.released_left.store(true, Ordering::Release);
            return DRAGDROP_S_DROP;
        }
        if self.shared.watchdog_finish.load(Ordering::Acquire) {
            if self.shared.watchdog_cancel.load(Ordering::Acquire) {
                self.shared.cancelled.store(true, Ordering::Release);
                return DRAGDROP_S_CANCEL;
            }
            self.shared.released_left.store(true, Ordering::Release);
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, dweffect: DROPEFFECT) -> HRESULT {
        self.shared.last_cb_ms.store(monotonic_ms(), Ordering::Release);
        // 1:1 复刻 main:GiveFeedback 柔化光标：
        // 跨 UIPI（Medium-IL P2 -> High-IL AGY）或主动绕过 Chrome/AI IDE 附件层时，
        // 只要光标位于合法外部安全客户区，展示直观箭头光标而非红圈禁止符。
        if dweffect == DROPEFFECT_NONE && self.source_hwnd != 0 {
            unsafe {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    let src = HWND(self.source_hwnd as *mut c_void);
                    let res = resolve_safe_external_drop_target(pt, src);
                    if res.target_root_hwnd != 0
                        && res.in_client_area
                        && let Ok(arrow) = LoadCursorW(None, IDC_ARROW)
                        && !arrow.0.is_null()
                    {
                        SetCursor(Some(arrow));
                        return S_OK;
                    }
                }
            }
        }
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

struct WatchdogCtx {
    shared: std::sync::Arc<DropSourceShared>,
    source_hwnd: HWND,
    owner_thread_id: u32,
    up_ticks: i32,
    last_pt: POINT,
    has_last_pt: bool,
    async_key_trustworthy: bool,
}

thread_local! {
    static ACTIVE_WATCHDOG: Cell<*mut WatchdogCtx> = const { Cell::new(std::ptr::null_mut()) };
}

#[inline]
fn pack_client_point_lparam(pt: POINT) -> LPARAM {
    let x = (pt.x.clamp(-32768, 32767) as i16) as u16 as isize;
    let y = (pt.y.clamp(-32768, 32767) as i16) as u16 as isize;
    LPARAM((y << 16) | x)
}

unsafe extern "system" fn drag_watchdog_timer_proc(_: HWND, _: u32, _: usize, _: u32) {
    let ptr = ACTIVE_WATCHDOG.with(Cell::get);
    if ptr.is_null() {
        return;
    }
    let ctx = unsafe { &mut *ptr };
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let primary_vk = if swapped { VK_RBUTTON.0 as i32 } else { VK_LBUTTON.0 as i32 };
    let secondary_vk = if swapped { VK_LBUTTON.0 as i32 } else { VK_RBUTTON.0 as i32 };
    let async_lbtn_down = (unsafe { GetAsyncKeyState(primary_vk) } as u16 & 0x8000) != 0;
    if !ctx.async_key_trustworthy && async_lbtn_down {
        ctx.async_key_trustworthy = true;
    }
    let esc_down = EXTERNAL_DRAG_CANCELLED.load(Ordering::Acquire)
        || (ctx.async_key_trustworthy
            && (unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000) != 0);
    let rbtn_down = ctx.async_key_trustworthy
        && (unsafe { GetAsyncKeyState(secondary_vk) } as u16 & 0x8000) != 0;
    let external_up = external_primary_button_released(swapped);
    let lbtn_down = if external_up {
        false
    } else if ctx.async_key_trustworthy {
        async_lbtn_down
    } else {
        true
    };
    let mut pt = POINT::default();
    let got_pt = unsafe { GetCursorPos(&mut pt) }.is_ok();

    // 1:1 复刻 main:ScreenToClient 坐标转换 + PostMessageW / PostThreadMessageW 双投递兜底
    let post_to_target = |msg: u32, wp: WPARAM, also_post_thread: bool| {
        let cap = unsafe { GetCapture() };
        let mut posted_wnd = false;
        if !cap.0.is_null() && unsafe { IsWindow(Some(cap)) }.as_bool() {
            let mut cpt = pt;
            let _ = unsafe { ScreenToClient(cap, &mut cpt) };
            let _ = unsafe { PostMessageW(Some(cap), msg, wp, pack_client_point_lparam(cpt)) };
            posted_wnd = true;
        } else if !ctx.source_hwnd.0.is_null()
            && unsafe { IsWindow(Some(ctx.source_hwnd)) }.as_bool()
        {
            let mut cpt = pt;
            let _ = unsafe { ScreenToClient(ctx.source_hwnd, &mut cpt) };
            let _ = unsafe {
                PostMessageW(Some(ctx.source_hwnd), msg, wp, pack_client_point_lparam(cpt))
            };
            posted_wnd = true;
        }
        if (!posted_wnd || also_post_thread) && ctx.owner_thread_id != 0 {
            let _ = unsafe {
                PostThreadMessageW(ctx.owner_thread_id, msg, wp, pack_client_point_lparam(pt))
            };
        }
    };

    if esc_down || rbtn_down {
        ctx.shared.watchdog_cancel.store(true, Ordering::Release);
        ctx.shared.watchdog_finish.store(true, Ordering::Release);
        if esc_down {
            post_to_target(WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize), true);
        } else {
            post_to_target(WM_RBUTTONDOWN, WPARAM(MK_RBUTTON.0 as usize), true);
        }
        return;
    }
    if !lbtn_down {
        ctx.up_ticks += 1;
        // 外部高权限 WH_MOUSE_LL 已明确报松手时 0ms 立即唤醒；否则物理左键抬起 2 拍 (~32ms) 唤醒
        if external_up || ctx.up_ticks >= 2 {
            ctx.shared.watchdog_cancel.store(false, Ordering::Release);
            ctx.shared
                .watchdog_released_left
                .store(true, Ordering::Release);
            ctx.shared.watchdog_finish.store(true, Ordering::Release);
            post_to_target(WM_LBUTTONUP, WPARAM(0), external_up || ctx.up_ticks >= 3);
        }
        return;
    }
    ctx.up_ticks = 0;
    if got_pt {
        let moved = !ctx.has_last_pt || pt.x != ctx.last_pt.x || pt.y != ctx.last_pt.y;
        ctx.last_pt = pt;
        ctx.has_last_pt = true;
        let now = monotonic_ms();
        let last_cb = ctx.shared.last_cb_ms.load(Ordering::Acquire);
        if moved && now.saturating_sub(last_cb) >= 32 {
            post_to_target(WM_MOUSEMOVE, WPARAM(MK_LBUTTON.0 as usize), false);
        }
    }
}

/// 构造异步 `clipboard.startOleDrag` RPC 请求载荷（兼容保留）
#[allow(dead_code)]
pub fn build_start_ole_drag_rpc_payload(
    item: &ClipboardItemDto,
    blobs_dir: &Path,
    source_hwnd: HWND,
) -> serde_json::Value {
    let payload = build_drag_payload_for_item(item, blobs_dir);
    let html_utf8 = String::from_utf8_lossy(&payload.html_bytes).into_owned();
    json!({
        "id": item.id,
        "kind": item.kind,
        "sourceHwnd": source_hwnd.0 as isize as i64,
        "unicodeText": payload.unicode_text,
        "htmlFragment": html_utf8,
        "filePaths": payload.file_paths,
        "imagePath": payload
            .lazy_image_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        "hasAnyFormat": payload.has_any_format(),
        "isPureText": payload.is_pure_text(),
    })
}

/// 解析 P1->P4 `clipboard.startOleDrag` 返回结果为 `NativeDragResult`（兼容保留）
#[allow(dead_code)]
pub fn parse_start_ole_drag_rpc_result(res: &serde_json::Value) -> NativeDragResult {
    let target_root_hwnd = res
        .get("targetRootHwnd")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as isize;
    let status = res
        .get("status")
        .and_then(serde_json::Value::as_i64)
        .map(|s| s as i32)
        .unwrap_or(NATIVE_DRAG_STATUS_CANCELLED);
    let drop_x = res
        .get("dropX")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let drop_y = res
        .get("dropY")
        .and_then(serde_json::Value::as_i64)
        .unwrap_or(0) as i32;
    let need_smart_paste = res
        .get("needSmartPaste")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(status == NATIVE_DRAG_STATUS_NEED_SMART_PASTE);
    NativeDragResult {
        status,
        target_root_hwnd,
        drop_x,
        drop_y,
        need_smart_paste,
        ..Default::default()
    }
}

/// 跨 UIPI 安全模态拖放循环：
/// 当 High-IL 窗口（如 `antigravity.exe`）位于前景导致 Medium-IL 进程 `GetAsyncKeyState == 0`
/// 或 `ole32!DoDragDrop` 因 UIPI 瞬时跳出，或处于混合批量保序拖放态时，
/// 在不抢占前景的前提下以 125Hz 追踪光标并提供直观箭头反馈，等待真实松手（`WM_LBUTTONUP` /
/// `WM_MOUSEMOVE(MK_LBUTTON==0)` / 高权限 P1 `WM_CLIP_EXTERNAL_POINTER_UP`）后交由 P1 第二引擎精准投递。
fn run_uipi_safe_drag_modal(source_hwnd: HWND) -> NativeDragResult {
    let mut result = NativeDragResult {
        status: NATIVE_DRAG_STATUS_CANCELLED,
        ..Default::default()
    };
    if source_hwnd.0.is_null() || !unsafe { IsWindow(Some(source_hwnd)).as_bool() } {
        return result;
    }
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let primary_up_msg = if swapped { WM_RBUTTONUP } else { WM_LBUTTONUP };
    let primary_mk_flag = if swapped {
        MK_RBUTTON.0
    } else {
        MK_LBUTTON.0
    };
    let secondary_mk_flag = if swapped {
        MK_LBUTTON.0
    } else {
        MK_RBUTTON.0
    };
    let mut async_trustworthy = super::win32_bridge::is_primary_mouse_button_down();
    let mut released = false;
    let mut cancelled = false;
    let mut saw_primary_down_async = async_trustworthy;

    unsafe {
        let _ = SetCapture(source_hwnd);
    }

    loop {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    cancelled = true;
                    break;
                }
                if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
                    cancelled = true;
                    break;
                }
                if msg.message == WM_RBUTTONDOWN && !swapped {
                    cancelled = true;
                    break;
                }
                if msg.message == primary_up_msg {
                    released = true;
                    break;
                }
                if msg.message == WM_MOUSEMOVE {
                    let flags = (msg.wParam.0 & 0xFFFF) as u32;
                    if (flags & secondary_mk_flag) != 0 {
                        cancelled = true;
                        break;
                    }
                    if (flags & primary_mk_flag) == 0 {
                        released = true;
                        break;
                    }
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            if EXTERNAL_DRAG_CANCELLED.load(Ordering::Acquire) {
                cancelled = true;
            }
            if external_primary_button_released(swapped) {
                released = true;
            }
            if !cancelled && !released {
                let live_down = super::win32_bridge::is_primary_mouse_button_down();
                if live_down {
                    async_trustworthy = true;
                    saw_primary_down_async = true;
                } else if async_trustworthy && saw_primary_down_async {
                    released = true;
                }
                if async_trustworthy
                    && ((GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0)
                {
                    cancelled = true;
                }
            }

            if cancelled || released {
                break;
            }

            if !IsWindow(Some(source_hwnd)).as_bool() || !IsWindowVisible(source_hwnd).as_bool() {
                cancelled = true;
                break;
            }

            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok()
                && let Ok(arrow) = LoadCursorW(None, IDC_ARROW)
                && !arrow.0.is_null()
            {
                SetCursor(Some(arrow));
            }
            let _ = MsgWaitForMultipleObjects(None, false, PIN_DRAG_POLL_MS, QS_ALLINPUT);
        }
    }

    unsafe {
        if GetCapture() == source_hwnd {
            let _ = ReleaseCapture();
        }
    }

    let mut drop_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut drop_pt);
    }
    result.drop_x = drop_pt.x;
    result.drop_y = drop_pt.y;
    if cancelled || !released {
        result.status = NATIVE_DRAG_STATUS_CANCELLED;
        return result;
    }

    let resolved = unsafe { resolve_safe_external_drop_target(drop_pt, source_hwnd) };
    result.target_root_hwnd = resolved.target_root_hwnd;
    result.terminal_kind = resolved.terminal_kind;
    result.is_multiprocess_web_host = resolved.is_multiprocess_web_host;
    result.preserve_inline_edit = resolved.preserve_active_inline_edit;
    result.target_is_higher_il = resolved.target_is_higher_il;
    result.target_exe_lower = resolved.target_exe_lower;

    if resolved.target_root_hwnd != 0 && resolved.in_client_area {
        result.status = NATIVE_DRAG_STATUS_NEED_SMART_PASTE;
        result.need_smart_paste = true;
    } else {
        result.status = NATIVE_DRAG_STATUS_CANCELLED;
        result.need_smart_paste = false;
    }
    result
}

/// 方案 A：GPUI 同线程原生 COM OLE `DoDragDrop` + 4 重落点安全过滤 + 跨 UIPI 无缝接力高权限 P1 第二引擎（支持单条与保序多选批量）
pub fn run_same_thread_ole_drag_items(
    items: &[ClipboardItemDto],
    separator: &str,
    blobs_dir: &Path,
    source_hwnd: HWND,
) -> NativeDragResult {
    let mut result = NativeDragResult::default();
    if items.is_empty() {
        return result;
    }
    let payload = build_drag_payload_for_items(items, separator, blobs_dir);
    if !payload.has_any_format() {
        return result;
    }
    clear_external_drag_signals();

    let async_key_trustworthy = super::win32_bridge::is_primary_mouse_button_down();
    // 跨 UIPI 高完整性前景窗（如 Antigravity）或混合保序批量拖放：
    // 直接走 UIPI 安全模态拖放环，0ms 响应且由高权限 P1 第二引擎保序精准落点！
    if !async_key_trustworthy || payload.bypass_ole_for_serial_batch {
        return run_uipi_safe_drag_modal(source_hwnd);
    }

    let is_pure_text = payload.is_pure_text();
    let is_single_url = is_pure_text && is_single_http_url_text(&payload.unicode_text);

    unsafe {
        if OleInitialize(None).is_err() {
            return run_uipi_safe_drag_modal(source_hwnd);
        }
        struct OleGuard;
        impl Drop for OleGuard {
            fn drop(&mut self) {
                unsafe {
                    OleUninitialize();
                }
            }
        }
        let _ole = OleGuard;

        let tracker = std::sync::Arc::new(RetrievalTracker::new());
        let data_obj: IDataObject =
            ClipDataObject::new(payload, source_hwnd, std::sync::Arc::clone(&tracker)).into();
        let drop_shared = std::sync::Arc::new(DropSourceShared::new());
        let drop_src: IDropSource = ClipDropSource {
            shared: std::sync::Arc::clone(&drop_shared),
            source_hwnd: source_hwnd.0 as isize,
        }
        .into();

        let _ = ReleaseCapture();

        let cur_tid = GetCurrentThreadId();
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() && IsWindow(Some(fg)).as_bool() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached =
            fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        let mut wd_ctx = WatchdogCtx {
            shared: std::sync::Arc::clone(&drop_shared),
            source_hwnd,
            owner_thread_id: cur_tid,
            up_ticks: 0,
            last_pt: POINT::default(),
            has_last_pt: false,
            async_key_trustworthy,
        };
        let prev_wd = ACTIVE_WATCHDOG.with(|c| c.replace(&mut wd_ctx as *mut WatchdogCtx));
        let timer_id = SetTimer(None, 0, 16, Some(drag_watchdog_timer_proc));

        let mut effect = DROPEFFECT_NONE;
        let drag_hr = DoDragDrop(
            &data_obj,
            &drop_src,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        );

        if timer_id != 0 {
            let _ = KillTimer(None, timer_id);
        }
        ACTIVE_WATCHDOG.with(|c| c.set(prev_wd));
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }

        let mut drop_pt = POINT::default();
        let _ = GetCursorPos(&mut drop_pt);
        result.drop_x = drop_pt.x;
        result.drop_y = drop_pt.y;

        let resolved: SafeDropTargetResolution =
            resolve_safe_external_drop_target(drop_pt, source_hwnd);
        result.target_root_hwnd = resolved.target_root_hwnd;
        result.terminal_kind = resolved.terminal_kind;
        result.is_multiprocess_web_host = resolved.is_multiprocess_web_host;
        result.preserve_inline_edit = resolved.preserve_active_inline_edit;
        result.target_is_higher_il = resolved.target_is_higher_il;
        result.target_exe_lower = resolved.target_exe_lower.clone();

        let force_bypass_at_drop = is_pure_text
            && ((!resolved.target_exe_lower.is_empty()
                && should_bypass_ole_text_drop_for_exe(
                    &resolved.target_exe_lower,
                    is_single_url,
                ))
                || resolved.hit_native_non_ole_edit);
        let ole_retrieved = tracker.retrieved_for_target(resolved.target_pid);
        let effective_ole_retrieved = if force_bypass_at_drop {
            false
        } else {
            ole_retrieved
        };

        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let (status, need_smart_paste) = resolve_native_drag_outcome(NativeDragOutcomeInput {
            drag_hr: drag_hr.0,
            effect_nonzero: effect != DROPEFFECT_NONE,
            cancelled_by_user: drop_shared.cancelled.load(Ordering::Acquire)
                || EXTERNAL_DRAG_CANCELLED.load(Ordering::Acquire),
            released_left_in_callback: drop_shared.released_left.load(Ordering::Acquire),
            watchdog_released_left: drop_shared.watchdog_released_left.load(Ordering::Acquire)
                || external_primary_button_released(swapped),
            primary_btn_down_after_drag: super::win32_bridge::is_primary_mouse_button_down(),
            has_safe_external_client_target: resolved.target_root_hwnd != 0
                && resolved.in_client_area,
            effective_ole_retrieved,
            target_is_higher_il: resolved.target_is_higher_il,
        });
        result.status = status;
        result.need_smart_paste = need_smart_paste;
    }

    result
}

/// 单条原生拖拽兼容入口
#[allow(dead_code)]
pub fn run_same_thread_ole_drag(
    item: &ClipboardItemDto,
    blobs_dir: &Path,
    source_hwnd: HWND,
) -> NativeDragResult {
    run_same_thread_ole_drag_items(std::slice::from_ref(item), "\n", blobs_dir, source_hwnd)
}

/// 纯函数：判定屏幕坐标是否落在窗口矩形外部（半开区间与 Win32 `PtInRect` 一致）
#[inline]
pub fn is_point_outside_rect(x: i32, y: i32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    if right <= left || bottom <= top {
        return true;
    }
    x < left || x >= right || y < top || y >= bottom
}

/// #561-B 三入口「拖出贴图」同线程模态追踪循环（支持跨 UIPI High-IL 前景零早退）
pub fn run_same_thread_pin_drag_modal(source_hwnd: HWND, trigger: PinDragTrigger) -> PinDragResult {
    let mut out = PinDragResult {
        status: PIN_DRAG_STATUS_CANCELLED_BY_EARLY_RELEASE,
        drop_x: 0,
        drop_y: 0,
    };
    if source_hwnd.0.is_null() || !unsafe { IsWindow(Some(source_hwnd)).as_bool() } {
        out.status = PIN_DRAG_STATUS_CANCELLED_BY_WINDOW_LOST;
        return out;
    }
    clear_external_drag_signals();

    let is_down = |vk: i32| -> bool { unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 } };
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let primary_vk = if swapped { VK_RBUTTON.0 as i32 } else { VK_LBUTTON.0 as i32 };
    let secondary_vk = if swapped { VK_LBUTTON.0 as i32 } else { VK_RBUTTON.0 as i32 };
    let release_msg = if trigger.uses_middle_button() {
        WM_MBUTTONUP
    } else if swapped {
        WM_RBUTTONUP
    } else {
        WM_LBUTTONUP
    };

    let active_down = || -> bool {
        if trigger.uses_middle_button() {
            is_down(VK_MBUTTON.0 as i32)
        } else {
            is_down(primary_vk)
        }
    };
    let opposite_down = || -> bool {
        if trigger.uses_middle_button() {
            is_down(VK_LBUTTON.0 as i32) || is_down(VK_RBUTTON.0 as i32)
        } else {
            is_down(secondary_vk)
        }
    };
    let external_released = || -> bool {
        if trigger.uses_middle_button() {
            external_middle_button_released()
        } else {
            external_primary_button_released(swapped)
        }
    };

    let mut cur_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur_pt);
    }
    out.drop_x = cur_pt.x;
    out.drop_y = cur_pt.y;

    let mut async_trustworthy = active_down();
    let mut prev_opp = if async_trustworthy {
        opposite_down()
    } else {
        false
    };
    loop {
        unsafe {
            let mut msg = MSG::default();
            let mut msg_released = false;
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wParam.0 as i32);
                    out.status = PIN_DRAG_STATUS_CANCELLED_BY_WINDOW_LOST;
                    return out;
                }
                if msg.message == WM_KEYDOWN && msg.wParam.0 == VK_ESCAPE.0 as usize {
                    out.status = PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE;
                    return out;
                }
                if msg.message == release_msg {
                    msg_released = true;
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }

            let _ = GetCursorPos(&mut cur_pt);
            out.drop_x = cur_pt.x;
            out.drop_y = cur_pt.y;

            let popup_valid =
                IsWindow(Some(source_hwnd)).as_bool() && IsWindowVisible(source_hwnd).as_bool();
            if !popup_valid {
                out.status = PIN_DRAG_STATUS_CANCELLED_BY_WINDOW_LOST;
                return out;
            }
            if EXTERNAL_DRAG_CANCELLED.load(Ordering::Acquire)
                || (async_trustworthy && is_down(VK_ESCAPE.0 as i32))
            {
                out.status = PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE;
                return out;
            }
            let live_active = active_down();
            if !async_trustworthy && live_active {
                async_trustworthy = true;
            }
            if async_trustworthy {
                let cur_opp = opposite_down();
                let opp_edge = cur_opp && !prev_opp;
                prev_opp = cur_opp;
                if opp_edge {
                    out.status = PIN_DRAG_STATUS_CANCELLED_BY_OPPOSITE_BTN;
                    return out;
                }
            }
            let released_now =
                msg_released || external_released() || (async_trustworthy && !live_active);
            if released_now {
                let mut rc = RECT::default();
                let outside = if GetWindowRect(source_hwnd, &mut rc).is_ok() {
                    is_point_outside_rect(cur_pt.x, cur_pt.y, rc.left, rc.top, rc.right, rc.bottom)
                } else {
                    true
                };
                out.status = if outside {
                    PIN_DRAG_STATUS_COMMITTED
                } else {
                    PIN_DRAG_STATUS_CANCELLED_INSIDE_POPUP
                };
                return out;
            }

            let _ = MsgWaitForMultipleObjects(None, false, PIN_DRAG_POLL_MS, QS_ALLINPUT);
        }
    }
}

/// 构造上报 P1 宿主的 `nativeDragFinished` 事件载荷（完整透传保序多选 `ids`、分隔符、4 重安全过滤与跨 IL 元数据）
pub fn build_native_drag_finished_payload_for_items(
    item_ids: &[u64],
    separator: &str,
    res: &NativeDragResult,
) -> serde_json::Value {
    let primary_id = item_ids.first().copied().unwrap_or(0);
    json!({
        "id": primary_id,
        "ids": item_ids,
        "separator": separator,
        "status": res.status,
        "targetRootHwnd": res.target_root_hwnd as i64,
        "dropX": res.drop_x,
        "dropY": res.drop_y,
        "needSmartPaste": res.need_smart_paste,
        "terminalKind": res.terminal_kind.as_u8(),
        "isMultiProcessWebHost": res.is_multiprocess_web_host,
        "preserveInlineEdit": res.preserve_inline_edit,
        "targetIsHigherIl": res.target_is_higher_il,
        "targetExeLower": res.target_exe_lower,
    })
}

/// 单条 `nativeDragFinished` 载荷兼容封装
#[allow(dead_code)]
pub fn build_native_drag_finished_payload(
    item_id: u64,
    res: &NativeDragResult,
) -> serde_json::Value {
    build_native_drag_finished_payload_for_items(&[item_id], "\n", res)
}

/// 构造上报 P1 宿主的 `pinDragCommitted` / `pinDragCancelled` 事件载荷
pub fn build_pin_drag_outcome_event(
    item_id: u64,
    trigger: PinDragTrigger,
    res: PinDragResult,
) -> (&'static str, serde_json::Value) {
    if res.committed() {
        (
            "pinDragCommitted",
            json!({
                "id": item_id,
                "triggerKind": trigger.as_u32(),
                "dropX": res.drop_x,
                "dropY": res.drop_y,
            }),
        )
    } else {
        (
            "pinDragCancelled",
            json!({
                "id": item_id,
                "triggerKind": trigger.as_u32(),
                "status": res.status,
            }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_and_browser_bypass_policy_matches_cpp_contract() {
        assert!(is_single_http_url_text("https://github.com/yuan278501381/tools3000"));
        assert!(is_single_http_url_text("  http://example.com/a?b=1  "));
        assert!(!is_single_http_url_text("hello world https://example.com"));
        assert!(!is_single_http_url_text("ftp://example.com/a"));

        assert!(should_bypass_ole_text_drop_for_exe("chrome.exe", true));
        assert!(should_bypass_ole_text_drop_for_exe("msedge.exe", false));
        assert!(!should_bypass_ole_text_drop_for_exe("antigravity.exe", true));
        assert!(should_bypass_ole_text_drop_for_exe("antigravity.exe", false));
        assert!(!should_bypass_ole_text_drop_for_exe("notepad.exe", false));
    }

    #[test]
    fn dib_encoder_composites_alpha_over_white_in_24bpp_bottom_up() {
        let mut png_bytes = Vec::new();
        let mut img = image::RgbaImage::new(2, 2);
        // 顶行 (y=0): 红不透明 + 半透蓝(a=128)
        img.put_pixel(0, 0, image::Rgba([0xFF, 0x00, 0x00, 0xFF]));
        img.put_pixel(1, 0, image::Rgba([0x00, 0x00, 0xFF, 0x80]));
        // 底行 (y=1): 全透明(a=0 -> 必须合成纯白 255,255,255) + 黑不透明
        img.put_pixel(0, 1, image::Rgba([0x00, 0xFF, 0x00, 0x00]));
        img.put_pixel(1, 1, image::Rgba([0x00, 0x00, 0x00, 0xFF]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(
                &mut std::io::Cursor::new(&mut png_bytes),
                image::ImageFormat::Png,
            )
            .expect("encode png");
        let dib = decode_image_bytes_to_dib_24bpp(&png_bytes).expect("decode dib");
        // 2px * 3B = 6B -> 4B 对齐 8B/行 * 2 行 = 16B + 40B 头 = 56B
        assert_eq!(dib.len(), 56);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 24);
        // DIB 第 0 行为原图底行 (y=1)：透明像素白底合成 (255,255,255)，黑色保持 (0,0,0)
        assert_eq!(&dib[40..43], &[255, 255, 255]);
        assert_eq!(&dib[43..46], &[0, 0, 0]);
        // DIB 第 1 行为原图顶行 (y=0)：红 BGR=(0,0,255)，半透蓝叠加白底 (B~255, G~127, R~127)
        assert_eq!(&dib[48..51], &[0, 0, 255]);
        assert!(dib[51] >= 250 && dib[52] >= 120 && dib[53] >= 120);
    }

    #[test]
    fn acp_ansi_encoder_preserves_ascii_and_does_not_force_question_marks_via_naive_ascii() {
        let ascii = encode_text_to_system_acp_nul("hello-3000").expect("encode ascii");
        assert_eq!(ascii, b"hello-3000\0");
        // 系统 CP_ACP 编码非空且 NUL 结尾（中文代码页下返回多字节编码而非退化 ASCII）
        let cjk = encode_text_to_system_acp_nul("剪贴板拖放").expect("encode cjk");
        assert_eq!(cjk.last(), Some(&0u8));
        assert!(cjk.len() > 1);
    }

    #[test]
    fn build_drag_payload_preserves_long_text_multifile_and_real_hashed_html() {
        let dir = std::env::temp_dir().join(format!("t3k_drag_full_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let html_bytes =
            b"Version:0.9\r\nStartFragment:00000032\r\nEndFragment:00000045\r\n<b>hello</b>";
        std::fs::write(dir.join("abcdef123456.html"), html_bytes).unwrap();
        // 故意写入一个假的 item_99.html，验证绝不误读旧命名
        std::fs::write(dir.join("item_99.html"), b"stale").unwrap();

        let long_text = "A".repeat(1200);
        let item = ClipboardItemDto {
            id: 99,
            kind: "text".into(),
            preview: format!("{}...", "A".repeat(320)),
            text: Some(long_text.clone()),
            html_file: "abcdef123456.html".into(),
            has_rich_text: true,
            ..Default::default()
        };
        let payload = build_drag_payload_for_item(&item, &dir);
        assert_eq!(payload.unicode_text.len(), 1200);
        assert_eq!(payload.unicode_text, long_text);
        assert_eq!(payload.html_bytes, html_bytes);

        // html_file 为空时绝不回退读 item_99.html
        let item_no_hash = ClipboardItemDto {
            id: 99,
            kind: "text".into(),
            text: Some("plain".into()),
            html_file: String::new(),
            has_rich_text: true,
            ..Default::default()
        };
        assert!(build_drag_payload_for_item(&item_no_hash, &dir).html_bytes.is_empty());

        // 多文件超过 320 字符时绝不截断
        let many_files: Vec<String> = (1..=15)
            .map(|i| format!(r"C:\Users\Demo\Documents\Project_{i:02}\very_long_filename_{i:02}.txt"))
            .collect();
        let full_files_text = many_files.join("\n");
        assert!(full_files_text.len() > 320);
        let files_item = ClipboardItemDto {
            id: 100,
            kind: "files".into(),
            preview: format!("{}...", &full_files_text[..320]),
            text: Some(full_files_text),
            ..Default::default()
        };
        let files_payload = build_drag_payload_for_item(&files_item, &dir);
        assert_eq!(files_payload.file_paths, many_files);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_drag_payload_resolves_256_bucket_sharded_image_and_html_blobs() {
        let dir = std::env::temp_dir().join(format!("t3k_drag_sharded_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let img_name = "5738991eca9854d135bc7e5c847d3117.png";
        let html_name = "a88c93c771d9f4b164a727b685bd8d24.html";
        let expected_img =
            t3k_clipboard_ui_core::media::resolve_media_blob_path(&dir, img_name);
        // 首次尚无文件时 resolve_media_blob_path 回退平铺路径；按 256 桶规则写入分桶目录后必须精准命中分桶路径
        let mut h_img: u32 = 0x811c_9dc5;
        for b in img_name.bytes() {
            h_img ^= b.to_ascii_lowercase() as u32;
            h_img = h_img.wrapping_mul(0x0100_0193);
        }
        let img_bucket = format!("{:02x}", ((h_img >> 24) ^ (h_img & 0xFF)) as u8);
        let sharded_img = dir.join(&img_bucket).join(img_name);
        std::fs::create_dir_all(sharded_img.parent().unwrap()).unwrap();
        std::fs::write(&sharded_img, b"\x89PNG\r\n\x1a\nFAKE").unwrap();
        assert_ne!(expected_img, sharded_img);

        let mut h_html: u32 = 0x811c_9dc5;
        for b in html_name.bytes() {
            h_html ^= b.to_ascii_lowercase() as u32;
            h_html = h_html.wrapping_mul(0x0100_0193);
        }
        let html_bucket = format!("{:02x}", ((h_html >> 24) ^ (h_html & 0xFF)) as u8);
        let sharded_html = dir.join(&html_bucket).join(html_name);
        std::fs::create_dir_all(sharded_html.parent().unwrap()).unwrap();
        let html_bytes = b"Version:0.9\r\n<b>sharded</b>";
        std::fs::write(&sharded_html, html_bytes).unwrap();

        let img_item = ClipboardItemDto {
            id: 1352,
            kind: "image".into(),
            image_file: img_name.into(),
            ..Default::default()
        };
        let img_payload = build_drag_payload_for_item(&img_item, &dir);
        assert!(img_payload.has_any_format());
        assert_eq!(img_payload.lazy_image_path.as_deref(), Some(sharded_img.as_path()));
        assert_eq!(img_payload.file_paths, vec![sharded_img.to_string_lossy().to_string()]);

        let rich_item = ClipboardItemDto {
            id: 1353,
            kind: "text".into(),
            text: Some("sharded".into()),
            html_file: html_name.into(),
            has_rich_text: true,
            ..Default::default()
        };
        let rich_payload = build_drag_payload_for_item(&rich_item, &dir);
        assert_eq!(rich_payload.html_bytes, html_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retrieval_tracker_isolates_intermediate_window_dragenter_preread() {
        let tracker = RetrievalTracker::new();
        // 拖拽途中掠过其他进程 (PID 1111) 的 DragEnter 预读
        tracker.record_external(1111);
        // 最终松手在另一进程 (PID 2222) 上：绝不误判为 2222 已消费 OLE
        assert!(!tracker.retrieved_for_target(2222));
        // 若确实是 1111 消费了，则返回 true
        assert!(tracker.retrieved_for_target(1111));
    }

    #[test]
    fn pin_drag_outcome_and_rect_bounds_map_accurately() {
        assert!(is_point_outside_rect(99, 100, 100, 100, 500, 500));
        assert!(!is_point_outside_rect(100, 100, 100, 100, 500, 500));
        assert!(is_point_outside_rect(500, 100, 100, 100, 500, 500));

        let (m1, p1) = build_pin_drag_outcome_event(
            77,
            PinDragTrigger::CardMiddleButton,
            PinDragResult {
                status: PIN_DRAG_STATUS_COMMITTED,
                drop_x: 1200,
                drop_y: 640,
            },
        );
        assert_eq!(m1, "pinDragCommitted");
        assert_eq!(p1["id"], 77);
        assert_eq!(p1["triggerKind"], 2);
        assert_eq!(p1["dropX"], 1200);

        let (m2, p2) = build_pin_drag_outcome_event(
            77,
            PinDragTrigger::CardAltLeft,
            PinDragResult {
                status: PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE,
                drop_x: 0,
                drop_y: 0,
            },
        );
        assert_eq!(m2, "pinDragCancelled");
        assert_eq!(p2["status"], PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE);
    }

    #[test]
    fn native_drag_finished_payload_forwards_safety_and_terminal_metadata() {
        let res = NativeDragResult {
            status: NATIVE_DRAG_STATUS_NEED_SMART_PASTE,
            target_root_hwnd: 0x1234,
            drop_x: 800,
            drop_y: 500,
            need_smart_paste: true,
            terminal_kind: TerminalPasteKind::ModernCtrlShiftV,
            is_multiprocess_web_host: true,
            preserve_inline_edit: false,
            target_is_higher_il: true,
            target_exe_lower: "antigravity.exe".into(),
        };
        let payload = build_native_drag_finished_payload(42, &res);
        assert_eq!(payload["id"], 42);
        assert_eq!(payload["status"], NATIVE_DRAG_STATUS_NEED_SMART_PASTE);
        assert_eq!(payload["needSmartPaste"], true);
        assert_eq!(payload["terminalKind"], 1);
        assert_eq!(payload["isMultiProcessWebHost"], true);
        assert_eq!(payload["preserveInlineEdit"], false);
        assert_eq!(payload["targetIsHigherIl"], true);
        assert_eq!(payload["targetExeLower"], "antigravity.exe");
    }

    #[test]
    fn batch_drag_payload_preserves_order_for_text_files_and_bypasses_ole_for_mixed() {
        let dir = std::env::temp_dir().join(format!("t3k_batch_drag_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let img1 = dir.join("img1.png");
        std::fs::write(&img1, b"\x89PNG\r\n\x1a\nFAKE").unwrap();

        let t1 = ClipboardItemDto {
            id: 2,
            kind: "text".into(),
            text: Some("cw1234".into()),
            ..Default::default()
        };
        let t2 = ClipboardItemDto {
            id: 3,
            kind: "text".into(),
            text: Some("8804".into()),
            ..Default::default()
        };
        let img_item = ClipboardItemDto {
            id: 1,
            kind: "image".into(),
            image_file: "img1.png".into(),
            ..Default::default()
        };
        let file_item = ClipboardItemDto {
            id: 4,
            kind: "files".into(),
            text: Some(r"C:\tmp\00342d85.png".into()),
            ..Default::default()
        };

        // 1. 纯文本保序合并（② -> ③）
        let text_batch = build_drag_payload_for_items(&[t1.clone(), t2.clone()], "\n", &dir);
        assert!(text_batch.is_pure_text());
        assert!(!text_batch.bypass_ole_for_serial_batch);
        assert_eq!(text_batch.unicode_text, "cw1234\n8804");

        // 2. 纯图片+文件保序多文件 CF_HDROP（① -> ④）
        let media_batch =
            build_drag_payload_for_items(&[img_item.clone(), file_item.clone()], "\n", &dir);
        assert!(!media_batch.is_pure_text());
        assert!(!media_batch.bypass_ole_for_serial_batch);
        assert_eq!(
            media_batch.file_paths,
            vec![
                img1.to_string_lossy().to_string(),
                r"C:\tmp\00342d85.png".to_string()
            ]
        );

        // 3. 混合批量（①图 -> ②文本 -> ③文本 -> ④文件）必须标记绕过 OLE 单格式截断
        let mixed_batch =
            build_drag_payload_for_items(&[img_item, t1, t2, file_item], "\n", &dir);
        assert!(mixed_batch.bypass_ole_for_serial_batch);
        assert!(mixed_batch.has_any_format());
        assert!(!mixed_batch.is_pure_text());

        // 4. nativeDragFinished 载荷必须携带保序 ids 数组与分隔符
        let payload = build_native_drag_finished_payload_for_items(
            &[1, 2, 3, 4],
            "\n",
            &NativeDragResult {
                status: NATIVE_DRAG_STATUS_NEED_SMART_PASTE,
                need_smart_paste: true,
                ..Default::default()
            },
        );
        assert_eq!(payload["id"], 1);
        assert_eq!(payload["ids"], json!([1, 2, 3, 4]));
        assert_eq!(payload["separator"], "\n");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
