// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/native_drag.rs — 同线程原生 COM OLE DoDragDrop + #561-B 三入口拖出贴图
//
// 核心工程设计：
//   1. 第一引擎（同线程原生 COM OLE DoDragDrop）：
//      - 在拥有 GPUI 剪贴板 HWND 的同一 UI 线程中同步执行 `OleInitialize` + `DoDragDrop`；
//      - 完整实现标准 COM `IDataObject` / `IEnumFORMATETC` / `IDropSource`，支持：
//        `CF_UNICODETEXT` / `CF_TEXT` / `HTML Format` / `CF_HDROP` / 懒加载 `CF_DIB` & `PNG`；
//      - 通过 `AttachThreadInput` 零失焦借用前景输入队列 + 16ms 看门狗定时器杜绝模态卡死；
//      - 若 OLE 未被外部消费且光标位于外部合法窗口松手，返回 `need_smart_paste = true`，
//        经 `nativeDragFinished` 事件交由 C++ 侧 `executeSmartDropPasteForItem` 执行第二引擎落点兜底；
//   2. #561-B 三入口「拖出贴图」同线程模态追踪：
//      - 支持入口 1（行内贴图按钮左键）、入口 2（卡片中键）、入口 3（卡片 Alt+左键）；
//      - 以 8ms 轮询 `GetAsyncKeyState` + `PeekMessageW` 追踪松手与 Esc/反键取消；
//      - 窗外松手上报 `pinDragCommitted { id, triggerKind, dropX, dropY }`，
//        窗内或取消上报 `pinDragCancelled { id, triggerKind, status }`。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::Cell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
use windows::Win32::System::Threading::{
    AttachThreadInput, GetCurrentThreadId, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, VK_ESCAPE, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetAncestor, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible, KillTimer,
    MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, PostQuitMessage, SetTimer,
    TranslateMessage, WindowFromPoint, GA_ROOT, MSG, PM_REMOVE, QS_ALLINPUT, SM_SWAPBUTTON,
    WM_KEYDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT, WM_RBUTTONDOWN,
};

const DATA_S_SAMEFORMATETC: HRESULT = HRESULT(0x00040130u32 as i32);
const STG_E_MEDIUMFULL: HRESULT = HRESULT(0x80030070u32 as i32);
const MAX_HTML_BYTES: usize = 512 * 1024;
const PIN_DRAG_POLL_MS: u32 = 8;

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

#[derive(Debug, Clone, Default)]
pub struct NativeDragPayload {
    pub unicode_text: String,
    pub html_bytes: Vec<u8>,
    pub file_paths: Vec<String>,
    pub lazy_image_path: Option<PathBuf>,
}

impl NativeDragPayload {
    pub fn has_any_format(&self) -> bool {
        !self.unicode_text.is_empty()
            || !self.html_bytes.is_empty()
            || !self.file_paths.is_empty()
            || self.lazy_image_path.is_some()
    }

    pub fn is_pure_text(&self) -> bool {
        self.file_paths.is_empty()
            && self.lazy_image_path.is_none()
            && !self.unicode_text.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct NativeDragResult {
    pub status: i32,
    pub target_root_hwnd: isize,
    pub drop_x: i32,
    pub drop_y: i32,
    pub need_smart_paste: bool,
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

/// 根据剪贴板条目与 blobs 目录构建原生 OLE 拖拽载荷（懒加载 4K 图片避免起拖前同步解码）
pub fn build_drag_payload_for_item(item: &ClipboardItemDto, blobs_dir: &Path) -> NativeDragPayload {
    let mut out = NativeDragPayload::default();
    match item.kind.as_str() {
        "image" => {
            if !item.image_file.is_empty()
                && !item.image_file.contains("..")
                && !item.image_file.contains('\\')
                && !item.image_file.contains('/')
            {
                let p = blobs_dir.join(&item.image_file);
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
            // 可选富文本 HTML Format 伴随文件（优先消费 item.html_file 真实哈希文件名，兼容回退 item_<id>.html）
            if item.has_rich_text && out.html_bytes.len() <= MAX_HTML_BYTES {
                let html_cand = if !item.html_file.is_empty()
                    && !item.html_file.contains("..")
                    && !item.html_file.contains('\\')
                    && !item.html_file.contains('/')
                {
                    blobs_dir.join(&item.html_file)
                } else {
                    blobs_dir.join(format!("item_{}.html", item.id))
                };
                if let Ok(meta) = std::fs::metadata(&html_cand)
                    && meta.is_file() && (meta.len() as usize) <= MAX_HTML_BYTES
                        && let Ok(bytes) = std::fs::read(&html_cand) {
                            out.html_bytes = bytes;
                        }
            }
        }
    }
    out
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

pub fn is_single_http_url_text(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 10 || s.len() > 2048 {
        return false;
    }
    if s.bytes()
        .any(|b| b <= 0x20 || b == b'"' || b == b'<' || b == b'>')
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// 纯函数：与 C++ `shouldBypassOleTextDropForHost` 完全一致的浏览器/AI IDE 外层附件 DropZone 防空吞判断
pub fn should_bypass_ole_text_drop_for_exe(exe_lower: &str, single_http_url: bool) -> bool {
    if matches!(
        exe_lower,
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "arc.exe"
            | "opera.exe"
            | "firefox.exe"
            | "zen.exe"
            | "waterfox.exe"
    ) {
        return true;
    }
    if single_http_url {
        return false;
    }
    matches!(
        exe_lower,
        "antigravity.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "trae.exe"
            | "zed.exe"
            | "claude.exe"
            | "chatgpt.exe"
            | "doubao.exe"
            | "kimi.exe"
            | "yuanbao.exe"
            | "cherry-studio.exe"
            | "chatbox.exe"
            | "clash party.exe"
            | "clash-verge.exe"
            | "flclash.exe"
            | "mihomo-party.exe"
    )
}

unsafe fn query_process_exe_lower_for_hwnd(hwnd: HWND) -> String {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return String::new();
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(hproc);
        if !ok || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default()
    }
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
    if text.is_empty() {
        return None;
    }
    let mut bytes: Vec<u8> = text
        .chars()
        .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
        .collect();
    bytes.push(0);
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
    wide_chars.push(0); // 双 null 结尾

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

/// 将原始 PNG 字节按需解码为 24bpp Bottom-Up CF_DIB（BITMPAINFOHEADER + BGR 扫描行）
pub fn decode_image_bytes_to_dib_24bpp(raw: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(raw).ok()?.to_rgb8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let row_bytes = (w as usize).checked_mul(3)?;
    let stride = (row_bytes + 3) & !3;
    let img_size = stride.checked_mul(h as usize)?;
    let mut out = Vec::with_capacity(40 + img_size);

    // BITMAPINFOHEADER (40 bytes)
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
    let raw_rgb = img.as_raw();
    for y in (0..h as usize).rev() {
        let row_start = y * row_bytes;
        for px in raw_rgb[row_start..row_start + row_bytes].as_chunks::<3>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0]]);
        }
        out.resize(out.len() + pad, 0);
    }
    Some(out)
}

/// `FORMATETC` 线程安全包装：`ptd` 恒为 `null_mut()`，不含任何线程亲和指针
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

#[implement(IDataObject)]
struct ClipDataObject {
    payload: NativeDragPayload,
    formats: Vec<SendFormatEtc>,
    source_hwnd: isize,
    is_pure_text: bool,
    is_single_url: bool,
    any_data_retrieved: std::sync::Arc<AtomicBool>,
    lazy_png: OnceLock<Option<Vec<u8>>>,
    lazy_dib: OnceLock<Option<Vec<u8>>>,
}

impl ClipDataObject {
    fn new(
        payload: NativeDragPayload,
        source_hwnd: HWND,
        any_data_retrieved: std::sync::Arc<AtomicBool>,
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
            any_data_retrieved,
            lazy_png: OnceLock::new(),
            lazy_dib: OnceLock::new(),
        }
    }

    fn cursor_is_bypass_or_self(&self) -> bool {
        if self.source_hwnd == 0 {
            return false;
        }
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_err() {
                return false;
            }
            let hit = WindowFromPoint(pt);
            if hit.0.is_null() || !IsWindow(Some(hit)).as_bool() {
                return false;
            }
            let mut root = GetAncestor(hit, GA_ROOT);
            if root.0.is_null() {
                root = hit;
            }
            let src = HWND(self.source_hwnd as *mut c_void);
            if root == src || IsChild(src, root).as_bool() {
                return true;
            }
            if !self.is_pure_text {
                return false;
            }
            let exe = query_process_exe_lower_for_hwnd(root);
            !exe.is_empty() && should_bypass_ole_text_drop_for_exe(&exe, self.is_single_url)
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
        if self.is_pure_text && self.cursor_is_bypass_or_self() {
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
        if !self.cursor_is_bypass_or_self() {
            self.any_data_retrieved.store(true, Ordering::Release);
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
        let fmts = if self.is_pure_text && self.cursor_is_bypass_or_self() {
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
    last_cb_ms: AtomicU64,
}

impl DropSourceShared {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            released_left: AtomicBool::new(false),
            watchdog_finish: AtomicBool::new(false),
            watchdog_cancel: AtomicBool::new(false),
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

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        self.shared.last_cb_ms.store(monotonic_ms(), Ordering::Release);
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

struct WatchdogCtx {
    shared: std::sync::Arc<DropSourceShared>,
    source_hwnd: HWND,
    up_ticks: i32,
    last_pt: POINT,
    has_last_pt: bool,
}

thread_local! {
    static ACTIVE_WATCHDOG: Cell<*mut WatchdogCtx> = const { Cell::new(std::ptr::null_mut()) };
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
    let lbtn_down = (unsafe { GetAsyncKeyState(primary_vk) } as u16 & 0x8000) != 0;
    let esc_down = (unsafe { GetAsyncKeyState(VK_ESCAPE.0 as i32) } as u16 & 0x8000) != 0;
    let rbtn_down = (unsafe { GetAsyncKeyState(secondary_vk) } as u16 & 0x8000) != 0;
    let mut pt = POINT::default();
    let got_pt = unsafe { GetCursorPos(&mut pt) }.is_ok();

    let post_to_target = |msg: u32, wp: WPARAM| {
        let cap = unsafe { GetCapture() };
        let target = if !cap.0.is_null() && unsafe { IsWindow(Some(cap)) }.as_bool() {
            cap
        } else if !ctx.source_hwnd.0.is_null()
            && unsafe { IsWindow(Some(ctx.source_hwnd)) }.as_bool()
        {
            ctx.source_hwnd
        } else {
            return;
        };
        let lp = LPARAM((((pt.y as i16) as u16 as isize) << 16) | ((pt.x as i16) as u16 as isize));
        let _ = unsafe { PostMessageW(Some(target), msg, wp, lp) };
    };

    if esc_down || rbtn_down {
        ctx.shared.watchdog_cancel.store(true, Ordering::Release);
        ctx.shared.watchdog_finish.store(true, Ordering::Release);
        if esc_down {
            post_to_target(WM_KEYDOWN, WPARAM(VK_ESCAPE.0 as usize));
        } else {
            post_to_target(WM_RBUTTONDOWN, WPARAM(MK_RBUTTON.0 as usize));
        }
        return;
    }
    if !lbtn_down {
        ctx.up_ticks += 1;
        if ctx.up_ticks >= 2 {
            ctx.shared.watchdog_cancel.store(false, Ordering::Release);
            ctx.shared.watchdog_finish.store(true, Ordering::Release);
            post_to_target(WM_LBUTTONUP, WPARAM(0));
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
            post_to_target(WM_MOUSEMOVE, WPARAM(MK_LBUTTON.0 as usize));
        }
    }
}

/// 构造异步 `clipboard.startOleDrag` RPC 请求载荷（委派 P1 拉起 P4 `Tools3000_Worker.exe --worker=ole-drag` STA 通道执行，绝不在 GPUI UI 线程同步阻塞调用 `DoDragDrop`）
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

/// 解析 P1->P4 `clipboard.startOleDrag` 返回结果为 `NativeDragResult`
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
    }
}

/// 方案 A：GPUI 同线程原生 COM OLE `DoDragDrop`（含 `AttachThreadInput` 零失焦、16ms 看门狗右键取消、
/// `HTML`/`PNG`/`CF_UNICODETEXT`/`CF_TEXT`/`CF_HDROP` 全格式与 25+ Web/Electron 宿主智能落点粘贴判定）
pub fn run_same_thread_ole_drag(
    item: &ClipboardItemDto,
    blobs_dir: &Path,
    source_hwnd: HWND,
) -> NativeDragResult {
    let mut result = NativeDragResult::default();
    if item.id == 0 {
        return result;
    }
    let primary_down = super::win32_bridge::is_primary_mouse_button_down();
    if !primary_down {
        return result;
    }
    let payload = build_drag_payload_for_item(item, blobs_dir);
    if !payload.has_any_format() {
        return result;
    }
    let is_pure_text = payload.is_pure_text();
    let is_single_url = is_pure_text && is_single_http_url_text(&payload.unicode_text);

    unsafe {
        if OleInitialize(None).is_err() {
            return result;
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

        let retrieved = std::sync::Arc::new(AtomicBool::new(false));
        let data_obj: IDataObject =
            ClipDataObject::new(payload, source_hwnd, std::sync::Arc::clone(&retrieved)).into();
        let drop_shared = std::sync::Arc::new(DropSourceShared::new());
        let drop_src: IDropSource = ClipDropSource {
            shared: std::sync::Arc::clone(&drop_shared),
        }
        .into();

        let _ = ReleaseCapture();

        // 零失焦借用前景输入队列 + 16ms 看门狗保护
        let cur_tid = GetCurrentThreadId();
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.0.is_null() && IsWindow(Some(fg)).as_bool() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, true).as_bool();

        let mut wd_ctx = WatchdogCtx {
            shared: std::sync::Arc::clone(&drop_shared),
            source_hwnd,
            up_ticks: 0,
            last_pt: POINT::default(),
            has_last_pt: false,
        };
        let prev_wd = ACTIVE_WATCHDOG.with(|c| c.replace(&mut wd_ctx as *mut WatchdogCtx));
        let timer_id = SetTimer(None, 0, 16, Some(drag_watchdog_timer_proc));

        let mut effect = DROPEFFECT_NONE;
        let drag_hr = DoDragDrop(&data_obj, &drop_src, DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect);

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

        let hit = WindowFromPoint(drop_pt);
        let mut target_root = if !hit.0.is_null() && IsWindow(Some(hit)).as_bool() {
            let r = GetAncestor(hit, GA_ROOT);
            if r.0.is_null() { hit } else { r }
        } else {
            HWND(std::ptr::null_mut())
        };
        let over_self = !source_hwnd.0.is_null()
            && !target_root.0.is_null()
            && (target_root == source_hwnd || IsChild(source_hwnd, target_root).as_bool());
        if over_self {
            target_root = HWND(std::ptr::null_mut());
        }
        result.target_root_hwnd = target_root.0 as isize;

        let exe_lower = if !target_root.0.is_null() {
            query_process_exe_lower_for_hwnd(target_root)
        } else {
            String::new()
        };
        let force_bypass = is_pure_text
            && !exe_lower.is_empty()
            && should_bypass_ole_text_drop_for_exe(&exe_lower, is_single_url);
        let ole_consumed = if force_bypass {
            false
        } else {
            retrieved.load(Ordering::Acquire)
        };
        let cancelled = drop_shared.cancelled.load(Ordering::Acquire);
        let released = drop_shared.released_left.load(Ordering::Acquire);

        if drag_hr == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE && ole_consumed && !cancelled {
            result.status = NATIVE_DRAG_STATUS_DROPPED_BY_OLE;
            result.need_smart_paste = false;
        } else if !cancelled && released && !target_root.0.is_null() && !over_self {
            result.status = NATIVE_DRAG_STATUS_NEED_SMART_PASTE;
            result.need_smart_paste = true;
        } else {
            result.status = NATIVE_DRAG_STATUS_CANCELLED;
            result.need_smart_paste = false;
        }
    }

    result
}

/// 纯函数：判定屏幕坐标是否落在窗口矩形外部（半开区间与 Win32 `PtInRect` 一致）
#[inline]
pub fn is_point_outside_rect(x: i32, y: i32, left: i32, top: i32, right: i32, bottom: i32) -> bool {
    if right <= left || bottom <= top {
        return true;
    }
    x < left || x >= right || y < top || y >= bottom
}

/// #561-B 三入口「拖出贴图」同线程模态追踪循环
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

    let is_down = |vk: i32| -> bool { unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 } };
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let primary_vk = if swapped { VK_RBUTTON.0 as i32 } else { VK_LBUTTON.0 as i32 };
    let secondary_vk = if swapped { VK_LBUTTON.0 as i32 } else { VK_RBUTTON.0 as i32 };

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

    let mut cur_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cur_pt);
    }
    out.drop_x = cur_pt.x;
    out.drop_y = cur_pt.y;

    if !active_down() {
        return out;
    }

    let mut prev_opp = opposite_down();
    loop {
        unsafe {
            let mut msg = MSG::default();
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
            if is_down(VK_ESCAPE.0 as i32) {
                out.status = PIN_DRAG_STATUS_CANCELLED_BY_ESCAPE;
                return out;
            }
            let cur_opp = opposite_down();
            let opp_edge = cur_opp && !prev_opp;
            prev_opp = cur_opp;
            if opp_edge {
                out.status = PIN_DRAG_STATUS_CANCELLED_BY_OPPOSITE_BTN;
                return out;
            }
            if !active_down() {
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

/// 构造上报 C++ 宿主的 `nativeDragFinished` 事件载荷
pub fn build_native_drag_finished_payload(item_id: u64, res: NativeDragResult) -> serde_json::Value {
    json!({
        "id": item_id,
        "status": res.status,
        "targetRootHwnd": res.target_root_hwnd as i64,
        "dropX": res.drop_x,
        "dropY": res.drop_y,
        "needSmartPaste": res.need_smart_paste,
    })
}

/// 构造上报 C++ 宿主的 `pinDragCommitted` / `pinDragCancelled` 事件载荷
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
    fn dib_encoder_produces_valid_24bpp_bottom_up_header() {
        let mut png_bytes = Vec::new();
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([0xAA, 0xBB, 0xCC, 0xFF]));
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png_bytes), image::ImageFormat::Png)
            .expect("encode png");
        let dib = decode_image_bytes_to_dib_24bpp(&png_bytes).expect("decode dib");
        // 3px * 3B = 9B -> aligned 12B/row * 2 rows = 24B + 40B header = 64B
        assert_eq!(dib.len(), 64);
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 3);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 24);
        // BGR pixel check
        assert_eq!(&dib[40..43], &[0xCC, 0xBB, 0xAA]);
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
    fn start_ole_drag_rpc_payload_serializes_item_and_parses_worker_result() {
        let item = ClipboardItemDto {
            id: 42,
            kind: "text".into(),
            text: Some("hello gpui host".into()),
            ..Default::default()
        };
        let tmp = std::env::temp_dir();
        let req = build_start_ole_drag_rpc_payload(&item, &tmp, HWND(std::ptr::null_mut()));
        assert_eq!(req["id"], 42);
        assert_eq!(req["unicodeText"], "hello gpui host");
        assert_eq!(req["hasAnyFormat"], true);
        assert_eq!(req["isPureText"], true);

        let parsed = parse_start_ole_drag_rpc_result(&json!({
            "status": NATIVE_DRAG_STATUS_DROPPED_BY_OLE,
            "targetRootHwnd": 123456,
            "dropX": 400,
            "dropY": 320,
            "needSmartPaste": false,
        }));
        assert_eq!(parsed.status, NATIVE_DRAG_STATUS_DROPPED_BY_OLE);
        assert_eq!(parsed.target_root_hwnd, 123456);
        assert_eq!(parsed.drop_x, 400);
        assert_eq!(parsed.drop_y, 320);
        assert!(!parsed.need_smart_paste);
    }

    #[test]
    fn build_drag_payload_reads_real_hashed_html_file_when_present() {
        let dir = std::env::temp_dir().join(format!("t3k_drag_html_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let html_bytes = b"Version:0.9\r\nStartFragment:00000032\r\nEndFragment:00000045\r\n<b>hello</b>";
        std::fs::write(dir.join("abcdef123456.html"), html_bytes).unwrap();

        let item = ClipboardItemDto {
            id: 99,
            kind: "text".into(),
            text: Some("hello".into()),
            html_file: "abcdef123456.html".into(),
            has_rich_text: true,
            ..Default::default()
        };
        let payload = build_drag_payload_for_item(&item, &dir);
        assert_eq!(payload.html_bytes, html_bytes);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
