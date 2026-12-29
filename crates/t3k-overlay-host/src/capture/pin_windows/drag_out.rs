//! 贴图原生 OLE 文件与文本双轨拖出引擎 (`pin_windows/drag_out.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinOleDragDrop.h` 与 `PinWindow.cpp:3921-3978` 并补齐跨 IL 兜底：
//! - 支持右键拖拽 (`MK_RBUTTON`) 与 `Ctrl+左键` / 悬浮栏拖出手柄 (`MK_LBUTTON`) 双键发起原生 OLE `DoDragDrop`；
//! - 文本贴图（无标注、非译图态）自动走 `PinTextDataObject` 双轨动态格式协商（资源管理器/桌面暴露 `.txt` `CF_HDROP`，
//!   微信/AGY/浏览器仅暴露文本，防止微信误发 `.txt` 附件）；
//! - 图片贴图 `PinFileDataObject` 补齐三格式：`CF_HDROP` + 24bpp 白底 Alpha 合成 `CF_DIB` + `PNG`；
//! - GIF 动图贴图直接复用原 GIF 文件路径（或原始 GIF 字节流落盘 `.gif`），绝不强转静态 PNG；
//! - 补齐 `AttachThreadInput` 零失焦输入附着 + 16ms 看门狗定时器 (`ScreenToClient` + `PostMessageW`/`PostThreadMessageW`)
//!   与 `GiveFeedback` 柔化光标 (`IDC_ARROW`)；
//! - 跨 IL / 浏览器 / AGY 拒收 OLE 时，经 `pin.smartDropPasteFallback` 委派高权限 P1 执行无损备份/恢复剪贴板的智能落点粘贴。

use std::cell::Cell;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use serde_json::json;
use t3k_capture_markup::encode_image_png_bytes;
use t3k_capture_pin::PinFileNamingPolicy;
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{
    DATA_S_SAMEFORMATETC, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    DV_E_DVASPECT, DV_E_FORMATETC, DV_E_LINDEX, DV_E_TYMED, E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL,
    E_OUTOFMEMORY, E_POINTER, GlobalFree, HGLOBAL, HWND, LPARAM, OLE_E_ADVISENOTSUPPORTED, POINT,
    RPC_E_CHANGED_MODE, S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
    IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_DIB, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, DoDragDrop,
    IDropSource, OleInitialize, OleUninitialize,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, VK_ESCAPE, VK_LBUTTON, VK_RBUTTON,
};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetSystemMetrics,
    GetWindowThreadProcessId, IDC_ARROW, IsChild, IsWindow, KillTimer, LoadCursorW, PostMessageW,
    PostThreadMessageW, SM_SWAPBUTTON, SetCursor, SetTimer, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONDOWN, WM_RBUTTONUP, WindowFromPoint,
};
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, implement};

use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::native_win::now_epoch_ms;

use super::pin_text_drag::{
    PinFallbackPayload, PinTextDataObject, PinTextDataTracker,
    dispatch_pin_smart_drop_paste_fallback, is_point_over_file_container_window,
    resolve_safe_external_pin_drop_target, should_engage_pin_drop_paste_fallback,
    should_use_text_dual_track_drag,
};
use super::save_and_sidecar::{
    PinRuntimePreferences, apply_pin_export_watermark_if_enabled, build_pin_default_save_filename,
};
use super::{PinHideBatch, pin_registry};

const MK_LBUTTON_MASK: u32 = 0x0001;
const MK_RBUTTON_MASK: u32 = 0x0002;

static DRAG_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_drag_temp_seq_pub() -> u64 {
    DRAG_TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
}

pub(crate) fn resolve_drag_out_root_dir_pub() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Tools3000").join("DragOut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create DragOut dir failed: {e}"))?;
    Ok(dir)
}

pub(crate) fn cleanup_stale_drag_out_entries_pub(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    let stale_cutoff = Duration::from_secs(2 * 60 * 60);
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if let Ok(modified) = meta.modified()
            && let Ok(age) = now.duration_since(modified)
            && age > stale_cutoff
        {
            let path = entry.path();
            if path.is_dir() {
                let _ = std::fs::remove_dir_all(&path);
            } else {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

fn png_clipboard_format_id() -> u16 {
    static FMT: OnceLock<u16> = OnceLock::new();
    *FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) as u16 })
}

/// 将 `ImageBuf` 编码为 24bpp Bottom-Up 白底 Alpha 合成 `CF_DIB`（彻底修复透明贴图拖出变黑底）
pub fn encode_image_buf_to_dib_24bpp_white_bg(img: &ImageBuf) -> Option<Vec<u8>> {
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let row_bytes = (w as usize).checked_mul(3)?;
    let stride = (row_bytes + 3) & !3;
    let img_size = stride.checked_mul(h as usize)?;
    let mut out = Vec::with_capacity(40 + img_size);

    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight (bottom-up)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&24u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
    out.extend_from_slice(&(img_size as u32).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0i32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = stride - row_bytes;
    let is_premul = matches!(img.format(), PixelFormat::Bgra8Premul);
    for y in (0..h).rev() {
        let row = img.row(y);
        for x in 0..w as usize {
            let o = x * 4;
            if o + 3 >= row.len() {
                out.extend_from_slice(&[255, 255, 255]);
                continue;
            }
            let b_raw = row[o];
            let g_raw = row[o + 1];
            let r_raw = row[o + 2];
            let a = u16::from(row[o + 3]);
            let (b, g, r) = if a == 255 {
                (b_raw, g_raw, r_raw)
            } else if a == 0 {
                (255, 255, 255)
            } else if is_premul {
                let inv = 255 - a;
                (
                    (u16::from(b_raw) + inv).min(255) as u8,
                    (u16::from(g_raw) + inv).min(255) as u8,
                    (u16::from(r_raw) + inv).min(255) as u8,
                )
            } else {
                let inv = 255 - a;
                (
                    ((u16::from(b_raw) * a + 255 * inv + 127) / 255) as u8,
                    ((u16::from(g_raw) * a + 255 * inv + 127) / 255) as u8,
                    ((u16::from(r_raw) * a + 255 * inv + 127) / 255) as u8,
                )
            };
            out.extend_from_slice(&[b, g, r]);
        }
        out.resize(out.len() + pad, 0);
    }
    Some(out)
}

/// 准备动图 GIF 拖出路径：优先零拷贝复用磁盘原 GIF 文件，否则将内存 GIF 原始字节流原样落盘为 `.gif`
pub fn resolve_temp_pin_gif_drag_file(
    gif_source_path: Option<&Path>,
    gif_source_bytes: Option<&[u8]>,
    note: &str,
) -> Option<PathBuf> {
    if let Some(p) = gif_source_path
        && p.is_file()
    {
        return Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    }
    let raw = gif_source_bytes.filter(|b| !b.is_empty())?;
    let root = resolve_drag_out_root_dir_pub().ok()?;
    cleanup_stale_drag_out_entries_pub(&root);
    let seq = next_drag_temp_seq_pub();
    let subdir = root.join(format!("g_{}_{}", now_epoch_ms(), seq));
    std::fs::create_dir_all(&subdir).ok()?;
    let safe_note = PinFileNamingPolicy::sanitize_note_for_filename(note);
    let stem = if safe_note.is_empty() {
        format!("Tools3000_Pin_{seq}")
    } else {
        safe_note
    };
    let out_path = subdir.join(format!("{stem}.gif"));
    t3k_system::fs_atomic::atomic_write_bytes(&out_path, raw, false).ok()?;
    Some(out_path)
}

/// 将贴图图像写入 `%TEMP%\Tools3000\DragOut\p_<ts>_<seq>\<安全文件名>.png` 供 OLE `CF_HDROP` 拖出。
pub fn write_temp_pin_drag_file(
    img: &ImageBuf,
    note: &str,
    format: &str,
) -> Result<PathBuf, String> {
    let root = resolve_drag_out_root_dir_pub()?;
    cleanup_stale_drag_out_entries_pub(&root);
    let seq = next_drag_temp_seq_pub();
    let subdir = root.join(format!("p_{}_{}", now_epoch_ms(), seq));
    std::fs::create_dir_all(&subdir).map_err(|e| format!("create drag subdir failed: {e}"))?;

    let mut prefs = PinRuntimePreferences::load();
    if !format.trim().is_empty() {
        prefs.format = super::save_and_sidecar::normalize_image_format_ext(format);
    } else {
        prefs.format = "png".to_string();
    }
    let filename = build_pin_default_save_filename(
        note,
        &prefs,
        img.width() as i32,
        img.height() as i32,
    );
    let clean_stem = Path::new(&filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(PinFileNamingPolicy::sanitize_note_for_filename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("Tools3000_Pin_{seq}"));
    let out_path = subdir.join(format!("{clean_stem}.{}", prefs.format));

    let exported = apply_pin_export_watermark_if_enabled(img, &prefs);
    let bytes = if prefs.format == "png" {
        encode_image_png_bytes(&exported, png::Compression::Fast)?
    } else {
        super::save_and_sidecar::encode_pin_image_for_format(&exported, &prefs.format, prefs.quality)?
    };
    t3k_system::fs_atomic::atomic_write_bytes(&out_path, &bytes, false)
        .map_err(|e| format!("write temp drag image failed: {e}"))?;
    Ok(out_path)
}

fn build_hdrop_bytes(file_path: &Path) -> Vec<u8> {
    let header_size = core::mem::size_of::<DROPFILES>();
    let mut wide_units: Vec<u16> = OsStr::new(file_path).encode_wide().collect();
    wide_units.push(0);
    wide_units.push(0);

    let mut out = vec![0u8; header_size + wide_units.len() * 2];
    let drop_files = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&drop_files as *const DROPFILES).cast::<u8>(),
            out.as_mut_ptr(),
            header_size,
        );
        core::ptr::copy_nonoverlapping(
            wide_units.as_ptr().cast::<u8>(),
            out[header_size..].as_mut_ptr(),
            wide_units.len() * 2,
        );
    }
    out
}

fn alloc_hglobal_copy(bytes: &[u8]) -> Result<HGLOBAL, HRESULT> {
    let h = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len().max(1)) }
        .map_err(|_| E_OUTOFMEMORY)?;
    let ptr = unsafe { GlobalLock(h) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(h));
        }
        return Err(E_OUTOFMEMORY);
    }
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(h);
    }
    Ok(h)
}

#[implement(IEnumFORMATETC)]
struct PinFormatEtcEnumerator {
    formats: Vec<u16>,
    index: AtomicUsize,
}

impl IEnumFORMATETC_Impl for PinFormatEtcEnumerator_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        if rgelt.is_null() {
            return E_POINTER;
        }
        let mut fetched = 0u32;
        while fetched < celt {
            let cur = self.index.load(Ordering::Acquire);
            if cur >= self.formats.len() {
                break;
            }
            self.index.store(cur + 1, Ordering::Release);
            let fmt = FORMATETC {
                cfFormat: self.formats[cur],
                ptd: core::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            unsafe {
                rgelt.add(fetched as usize).write(fmt);
            }
            fetched += 1;
        }
        if !pceltfetched.is_null() {
            unsafe {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt { S_OK } else { S_FALSE }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let cur = self.index.load(Ordering::Acquire);
        let next = cur.saturating_add(celt as usize);
        if next <= self.formats.len() {
            self.index.store(next, Ordering::Release);
            Ok(())
        } else {
            self.index.store(self.formats.len(), Ordering::Release);
            Err(windows::core::Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.index.store(0, Ordering::Release);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        Ok(PinFormatEtcEnumerator {
            formats: self.formats.clone(),
            index: AtomicUsize::new(self.index.load(Ordering::Acquire)),
        }
        .into())
    }
}

struct PinFileReadTracker {
    any_read: AtomicBool,
    last_pid: AtomicU32,
}

impl PinFileReadTracker {
    fn new() -> Self {
        Self {
            any_read: AtomicBool::new(false),
            last_pid: AtomicU32::new(0),
        }
    }

    fn record_external(&self, pid: u32) {
        self.any_read.store(true, Ordering::Release);
        if pid != 0 {
            self.last_pid.store(pid, Ordering::Release);
        }
    }

    fn consumed_by_pid(&self, target_pid: u32) -> bool {
        if !self.any_read.load(Ordering::Acquire) {
            return false;
        }
        let last = self.last_pid.load(Ordering::Acquire);
        target_pid == 0 || last == 0 || last == target_pid
    }
}

/// 贴图图片/动图三格式 OLE `IDataObject`：`CF_HDROP` + 24bpp 白底 `CF_DIB` + `PNG`
#[implement(IDataObject)]
struct PinFileDataObject {
    hdrop_bytes: Vec<u8>,
    file_path: PathBuf,
    image_for_dib: Option<ImageBuf>,
    source_pin_hwnd_raw: isize,
    lazy_dib: OnceLock<Option<Vec<u8>>>,
    lazy_png: OnceLock<Option<Vec<u8>>>,
    tracker: Arc<PinFileReadTracker>,
}

impl PinFileDataObject {
    fn supported_formats(&self) -> Vec<u16> {
        let mut fmts = vec![CF_HDROP.0];
        if self.image_for_dib.is_some() {
            fmts.push(CF_DIB.0);
            let png_cf = png_clipboard_format_id();
            if png_cf != 0 {
                fmts.push(png_cf);
            }
        }
        fmts
    }

    fn validate(&self, pformatetc: *const FORMATETC) -> Result<(), HRESULT> {
        if pformatetc.is_null() {
            return Err(DV_E_FORMATETC);
        }
        let fmt = unsafe { &*pformatetc };
        if fmt.dwAspect != DVASPECT_CONTENT.0 && fmt.dwAspect != 0 {
            return Err(DV_E_DVASPECT);
        }
        if fmt.lindex != -1 && fmt.lindex != 0 {
            return Err(DV_E_LINDEX);
        }
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return Err(DV_E_TYMED);
        }
        let png_cf = png_clipboard_format_id();
        let ok = fmt.cfFormat == CF_HDROP.0
            || (self.image_for_dib.is_some()
                && (fmt.cfFormat == CF_DIB.0 || (png_cf != 0 && fmt.cfFormat == png_cf)));
        if ok { Ok(()) } else { Err(DV_E_FORMATETC) }
    }

    fn ensure_dib(&self) -> Option<&[u8]> {
        self.lazy_dib
            .get_or_init(|| {
                let img = self.image_for_dib.as_ref()?;
                encode_image_buf_to_dib_24bpp_white_bg(img)
            })
            .as_deref()
    }

    fn ensure_png(&self) -> Option<&[u8]> {
        self.lazy_png
            .get_or_init(|| {
                if self
                    .file_path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    && let Ok(bytes) = std::fs::read(&self.file_path)
                    && !bytes.is_empty()
                {
                    return Some(bytes);
                }
                let img = self.image_for_dib.as_ref()?;
                encode_image_png_bytes(img, png::Compression::Fast).ok()
            })
            .as_deref()
    }

    fn record_if_external(&self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return;
        }
        let hit = unsafe { WindowFromPoint(pt) };
        if hit.0.is_null() || !unsafe { IsWindow(Some(hit)).as_bool() } {
            return;
        }
        let mut root = unsafe { GetAncestor(hit, GA_ROOT) };
        if root.0.is_null() {
            root = hit;
        }
        let src = HWND(self.source_pin_hwnd_raw as *mut c_void);
        if !src.0.is_null() && (hit == src || root == src || unsafe { IsChild(src, hit).as_bool() })
        {
            return;
        }
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
        }
        if pid != std::process::id() {
            self.tracker.record_external(pid);
        }
    }
}

impl IDataObject_Impl for PinFileDataObject_Impl {
    fn GetData(&self, pformatetc: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        self.validate(pformatetc)
            .map_err(windows::core::Error::from)?;
        let cf = unsafe { (*pformatetc).cfFormat };
        let png_cf = png_clipboard_format_id();
        let hglobal = if cf == CF_HDROP.0 {
            alloc_hglobal_copy(&self.hdrop_bytes).map_err(windows::core::Error::from)?
        } else if cf == CF_DIB.0 {
            let dib = self
                .ensure_dib()
                .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
            alloc_hglobal_copy(dib).map_err(windows::core::Error::from)?
        } else if png_cf != 0 && cf == png_cf {
            let png = self
                .ensure_png()
                .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
            alloc_hglobal_copy(png).map_err(windows::core::Error::from)?
        } else {
            return Err(windows::core::Error::from(DV_E_FORMATETC));
        };
        self.record_if_external();
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: core::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        match self.validate(pformatetc) {
            Ok(()) => S_OK,
            Err(hr) => hr,
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if pformatectin.is_null() || pformatetcout.is_null() {
            return E_INVALIDARG;
        }
        unsafe {
            *pformatetcout = *pformatectin;
            (*pformatetcout).ptd = core::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        Ok(PinFormatEtcEnumerator {
            formats: self.supported_formats(),
            index: AtomicUsize::new(0),
        }
        .into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }
}

// ── PinDropSource + AttachThreadInput + 16ms 看门狗 + GiveFeedback 柔化光标 ──────────

struct PinDropShared {
    cancelled: AtomicBool,
    released_btn: AtomicBool,
    watchdog_finish: AtomicBool,
    watchdog_cancel: AtomicBool,
    watchdog_released_btn: AtomicBool,
    last_cb_ms: AtomicU64,
}

impl PinDropShared {
    fn new() -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            released_btn: AtomicBool::new(false),
            watchdog_finish: AtomicBool::new(false),
            watchdog_cancel: AtomicBool::new(false),
            watchdog_released_btn: AtomicBool::new(false),
            last_cb_ms: AtomicU64::new(now_epoch_ms()),
        }
    }
}

#[repr(C)]
struct PinDropSourceVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    query_continue_drag: unsafe extern "system" fn(*mut c_void, BOOL, u32) -> HRESULT,
    give_feedback: unsafe extern "system" fn(*mut c_void, DROPEFFECT) -> HRESULT,
}

#[repr(C)]
struct PinDropSourceCom {
    vtbl: *const PinDropSourceVtbl,
    ref_count: AtomicU32,
    drag_button_mask: u32,
    source_pin_hwnd_raw: isize,
    exclude_file_containers_on_feedback: bool,
    shared: Arc<PinDropShared>,
}

static PIN_DROP_SOURCE_VTBL: PinDropSourceVtbl = PinDropSourceVtbl {
    query_interface: pin_drop_source_qi,
    add_ref: pin_drop_source_add_ref,
    release: pin_drop_source_release,
    query_continue_drag: pin_drop_source_query_continue,
    give_feedback: pin_drop_source_give_feedback,
};

unsafe extern "system" fn pin_drop_source_qi(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return E_POINTER;
    }
    unsafe {
        *ppv = core::ptr::null_mut();
    }
    if this.is_null() || riid.is_null() {
        return E_INVALIDARG;
    }
    let iid = unsafe { *riid };
    if iid == IUnknown::IID || iid == IDropSource::IID {
        unsafe {
            pin_drop_source_add_ref(this);
            *ppv = this;
        }
        S_OK
    } else {
        E_NOINTERFACE
    }
}

unsafe extern "system" fn pin_drop_source_add_ref(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const PinDropSourceCom) };
    obj.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn pin_drop_source_release(this: *mut c_void) -> u32 {
    let obj = unsafe { &*(this as *const PinDropSourceCom) };
    let prev = obj.ref_count.fetch_sub(1, Ordering::AcqRel);
    if prev == 1 {
        unsafe {
            drop(Box::from_raw(this as *mut PinDropSourceCom));
        }
        0
    } else {
        prev.saturating_sub(1)
    }
}

unsafe extern "system" fn pin_drop_source_query_continue(
    this: *mut c_void,
    fescapepressed: BOOL,
    grfkeystate: u32,
) -> HRESULT {
    let obj = unsafe { &*(this as *const PinDropSourceCom) };
    obj.shared.last_cb_ms.store(now_epoch_ms(), Ordering::Release);
    if fescapepressed.as_bool() {
        obj.shared.cancelled.store(true, Ordering::Release);
        return DRAGDROP_S_CANCEL;
    }
    let other_button_mask = if obj.drag_button_mask == MK_RBUTTON_MASK {
        MK_LBUTTON_MASK
    } else {
        MK_RBUTTON_MASK
    };
    if (grfkeystate & other_button_mask) != 0 {
        obj.shared.cancelled.store(true, Ordering::Release);
        return DRAGDROP_S_CANCEL;
    }
    if (grfkeystate & obj.drag_button_mask) == 0 {
        obj.shared.released_btn.store(true, Ordering::Release);
        return DRAGDROP_S_DROP;
    }
    if obj.shared.watchdog_finish.load(Ordering::Acquire) {
        if obj.shared.watchdog_cancel.load(Ordering::Acquire) {
            obj.shared.cancelled.store(true, Ordering::Release);
            return DRAGDROP_S_CANCEL;
        }
        obj.shared.released_btn.store(true, Ordering::Release);
        return DRAGDROP_S_DROP;
    }
    S_OK
}

unsafe extern "system" fn pin_drop_source_give_feedback(
    this: *mut c_void,
    dweffect: DROPEFFECT,
) -> HRESULT {
    let obj = unsafe { &*(this as *const PinDropSourceCom) };
    obj.shared.last_cb_ms.store(now_epoch_ms(), Ordering::Release);
    // 落点在合法外部安全客户区但 OLE 返回 DROPEFFECT_NONE（跨 UIPI / 浏览器绕过 / AGY）时柔化为 IDC_ARROW
    if dweffect == DROPEFFECT_NONE && obj.source_pin_hwnd_raw != 0 {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            let src = HWND(obj.source_pin_hwnd_raw as *mut c_void);
            if !obj.exclude_file_containers_on_feedback
                || !is_point_over_file_container_window(pt, src)
            {
                let target = resolve_safe_external_pin_drop_target(
                    pt,
                    src,
                    obj.exclude_file_containers_on_feedback,
                );
                if target.root_hwnd_raw != 0
                    && target.in_client_area
                    && let Ok(arrow) = unsafe { LoadCursorW(None, IDC_ARROW) }
                    && !arrow.0.is_null()
                {
                    unsafe {
                        SetCursor(Some(arrow));
                    }
                    return S_OK;
                }
            }
        }
    }
    DRAGDROP_S_USEDEFAULTCURSORS
}

fn create_pin_drop_source(
    drag_button_mask: u32,
    source_pin_hwnd: HWND,
    exclude_file_containers_on_feedback: bool,
    shared: Arc<PinDropShared>,
) -> IDropSource {
    let boxed = Box::new(PinDropSourceCom {
        vtbl: &PIN_DROP_SOURCE_VTBL,
        ref_count: AtomicU32::new(1),
        drag_button_mask,
        source_pin_hwnd_raw: source_pin_hwnd.0 as isize,
        exclude_file_containers_on_feedback,
        shared,
    });
    let raw = Box::into_raw(boxed).cast::<c_void>();
    unsafe { IDropSource::from_raw(raw) }
}

struct PinWatchdogCtx {
    shared: Arc<PinDropShared>,
    source_hwnd: HWND,
    owner_tid: u32,
    drag_button_mask: u32,
    up_ticks: i32,
    last_pt: POINT,
    has_last_pt: bool,
}

thread_local! {
    static ACTIVE_PIN_WATCHDOG: Cell<*mut PinWatchdogCtx> = const { Cell::new(core::ptr::null_mut()) };
}

#[inline]
fn pack_pt_lparam(pt: POINT) -> LPARAM {
    let x = (pt.x.clamp(-32768, 32767) as i16) as u16 as isize;
    let y = (pt.y.clamp(-32768, 32767) as i16) as u16 as isize;
    LPARAM((y << 16) | x)
}

fn is_drag_button_physically_down(drag_button_mask: u32) -> bool {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let vk = if drag_button_mask == MK_RBUTTON_MASK {
        if swapped { VK_LBUTTON } else { VK_RBUTTON }
    } else if swapped {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0
}

unsafe extern "system" fn pin_drag_watchdog_proc(_: HWND, _: u32, _: usize, _: u32) {
    let ptr = ACTIVE_PIN_WATCHDOG.with(Cell::get);
    if ptr.is_null() {
        return;
    }
    let ctx = unsafe { &mut *ptr };
    let is_right = ctx.drag_button_mask == MK_RBUTTON_MASK;
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
    let active_vk = if is_right {
        if swapped { VK_LBUTTON } else { VK_RBUTTON }
    } else if swapped {
        VK_RBUTTON
    } else {
        VK_LBUTTON
    };
    let opposite_vk = if is_right {
        if swapped { VK_RBUTTON } else { VK_LBUTTON }
    } else if swapped {
        VK_LBUTTON
    } else {
        VK_RBUTTON
    };
    let active_down = (unsafe { GetAsyncKeyState(i32::from(active_vk.0)) } as u16 & 0x8000) != 0;
    let opposite_down = (unsafe { GetAsyncKeyState(i32::from(opposite_vk.0)) } as u16 & 0x8000) != 0;
    let esc_down = (unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) } as u16 & 0x8000) != 0;
    let mut pt = POINT::default();
    let got_pt = unsafe { GetCursorPos(&mut pt) }.is_ok();

    let post_to_target = |msg: u32, wp: WPARAM, also_thread: bool| {
        let cap = unsafe { GetCapture() };
        let mut posted_wnd = false;
        if !cap.0.is_null() && unsafe { IsWindow(Some(cap)) }.as_bool() {
            let mut cpt = pt;
            let _ = unsafe { ScreenToClient(cap, &mut cpt) };
            let _ = unsafe { PostMessageW(Some(cap), msg, wp, pack_pt_lparam(cpt)) };
            posted_wnd = true;
        } else if !ctx.source_hwnd.0.is_null()
            && unsafe { IsWindow(Some(ctx.source_hwnd)) }.as_bool()
        {
            let mut cpt = pt;
            let _ = unsafe { ScreenToClient(ctx.source_hwnd, &mut cpt) };
            let _ = unsafe { PostMessageW(Some(ctx.source_hwnd), msg, wp, pack_pt_lparam(cpt)) };
            posted_wnd = true;
        }
        if (!posted_wnd || also_thread) && ctx.owner_tid != 0 {
            let _ = unsafe { PostThreadMessageW(ctx.owner_tid, msg, wp, pack_pt_lparam(pt)) };
        }
    };

    if esc_down || opposite_down {
        ctx.shared.watchdog_cancel.store(true, Ordering::Release);
        ctx.shared.watchdog_finish.store(true, Ordering::Release);
        if esc_down {
            post_to_target(WM_KEYDOWN, WPARAM(usize::from(VK_ESCAPE.0)), true);
        } else if is_right {
            post_to_target(WM_LBUTTONDOWN, WPARAM(MK_LBUTTON_MASK as usize), true);
        } else {
            post_to_target(WM_RBUTTONDOWN, WPARAM(MK_RBUTTON_MASK as usize), true);
        }
        return;
    }

    if !active_down {
        ctx.up_ticks += 1;
        if ctx.up_ticks >= 2 {
            ctx.shared.watchdog_cancel.store(false, Ordering::Release);
            ctx.shared
                .watchdog_released_btn
                .store(true, Ordering::Release);
            ctx.shared.watchdog_finish.store(true, Ordering::Release);
            let up_msg = if is_right { WM_RBUTTONUP } else { WM_LBUTTONUP };
            post_to_target(up_msg, WPARAM(0), ctx.up_ticks >= 3);
        }
        return;
    }

    ctx.up_ticks = 0;
    if got_pt {
        let moved = !ctx.has_last_pt || pt.x != ctx.last_pt.x || pt.y != ctx.last_pt.y;
        ctx.last_pt = pt;
        ctx.has_last_pt = true;
        let now = now_epoch_ms();
        let last_cb = ctx.shared.last_cb_ms.load(Ordering::Acquire);
        if moved && now.saturating_sub(last_cb) >= 32 {
            post_to_target(WM_MOUSEMOVE, WPARAM(ctx.drag_button_mask as usize), false);
        }
    }
}

struct OleScopeGuard {
    should_uninit: bool,
}

impl OleScopeGuard {
    fn enter() -> Result<Self, HRESULT> {
        match unsafe { OleInitialize(None) } {
            Ok(()) => Ok(Self { should_uninit: true }),
            Err(e) => Err(e.code()),
        }
    }
}

impl Drop for OleScopeGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                OleUninitialize();
            }
        }
    }
}

fn run_do_drag_drop_with_watchdog(
    data_obj: &IDataObject,
    drop_src: &IDropSource,
    source_hwnd: HWND,
    drag_button_mask: u32,
    shared: &Arc<PinDropShared>,
) -> (HRESULT, DROPEFFECT) {
    let cur_tid = unsafe { GetCurrentThreadId() };
    let fg = unsafe { GetForegroundWindow() };
    let fg_tid = if !fg.0.is_null() && unsafe { IsWindow(Some(fg)) }.as_bool() {
        unsafe { GetWindowThreadProcessId(fg, None) }
    } else {
        0
    };
    let attached = fg_tid != 0
        && fg_tid != cur_tid
        && unsafe { AttachThreadInput(cur_tid, fg_tid, true) }.as_bool();

    let mut wd_ctx = PinWatchdogCtx {
        shared: Arc::clone(shared),
        source_hwnd,
        owner_tid: cur_tid,
        drag_button_mask,
        up_ticks: 0,
        last_pt: POINT::default(),
        has_last_pt: false,
    };
    let prev_wd = ACTIVE_PIN_WATCHDOG.with(|c| c.replace(&mut wd_ctx as *mut PinWatchdogCtx));
    let timer_id = unsafe { SetTimer(None, 0, 16, Some(pin_drag_watchdog_proc)) };

    let mut effect = DROPEFFECT_NONE;
    let hr = unsafe {
        DoDragDrop(
            data_obj,
            drop_src,
            DROPEFFECT_COPY | DROPEFFECT_LINK,
            &mut effect,
        )
    };

    if timer_id != 0 {
        let _ = unsafe { KillTimer(None, timer_id) };
    }
    ACTIVE_PIN_WATCHDOG.with(|c| c.set(prev_wd));
    if attached {
        let _ = unsafe { AttachThreadInput(cur_tid, fg_tid, false) };
    }
    (hr, effect)
}

fn run_on_sta<F, R>(f: F) -> Result<R, String>
where
    F: FnOnce() -> Result<R, String> + Send + 'static,
    R: Send + 'static,
{
    match OleScopeGuard::enter() {
        Ok(guard) => {
            drop(guard);
            f()
        }
        Err(hr) if hr == RPC_E_CHANGED_MODE => std::thread::Builder::new()
            .name("t3k-pin-ole-drag-sta".to_string())
            .spawn(f)
            .map_err(|e| format!("spawn STA pin drag thread failed: {e}"))?
            .join()
            .map_err(|_| "STA pin drag thread panicked".to_string())?,
        Err(hr) => Err(format!("OleInitialize failed: {hr:?}")),
    }
}

fn execute_native_ole_image_drag(
    file_path: PathBuf,
    image_for_dib: ImageBuf,
    source_pin_hwnd_raw: usize,
    drag_button_mask: u32,
    dry_run: bool,
) -> Result<bool, String> {
    let hdrop_bytes = build_hdrop_bytes(&file_path);
    run_on_sta(move || -> Result<bool, String> {
        let _guard =
            OleScopeGuard::enter().map_err(|hr| format!("OleInitialize failed: {hr:?}"))?;
        let tracker = Arc::new(PinFileReadTracker::new());
        let data_obj: IDataObject = PinFileDataObject {
            hdrop_bytes,
            file_path: file_path.clone(),
            image_for_dib: Some(image_for_dib),
            source_pin_hwnd_raw: source_pin_hwnd_raw as isize,
            lazy_dib: OnceLock::new(),
            lazy_png: OnceLock::new(),
            tracker: Arc::clone(&tracker),
        }
        .into();
        let src_hwnd = HWND(source_pin_hwnd_raw as *mut c_void);
        let shared = Arc::new(PinDropShared::new());
        let drop_src: IDropSource =
            create_pin_drop_source(drag_button_mask, src_hwnd, false, Arc::clone(&shared));

        if dry_run {
            let png_cf = png_clipboard_format_id();
            for cf in [CF_HDROP.0, CF_DIB.0, png_cf] {
                if cf == 0 {
                    continue;
                }
                let fmt = FORMATETC {
                    cfFormat: cf,
                    ptd: core::ptr::null_mut(),
                    dwAspect: DVASPECT_CONTENT.0,
                    lindex: -1,
                    tymed: TYMED_HGLOBAL.0 as u32,
                };
                if unsafe { data_obj.QueryGetData(&fmt) } != S_OK {
                    return Err(format!("PinFileDataObject::QueryGetData(cf={cf}) failed"));
                }
                let mut stg = unsafe { data_obj.GetData(&fmt) }
                    .map_err(|e| format!("PinFileDataObject::GetData(cf={cf}) failed: {e}"))?;
                unsafe {
                    windows::Win32::System::Ole::ReleaseStgMedium(&mut stg);
                }
            }
            let raw_src = drop_src.as_raw();
            if unsafe { pin_drop_source_query_continue(raw_src, BOOL(0), drag_button_mask) } != S_OK
            {
                return Err("QueryContinueDrag(hold) expected S_OK".to_string());
            }
            if unsafe { pin_drop_source_query_continue(raw_src, BOOL(0), 0) } != DRAGDROP_S_DROP {
                return Err("QueryContinueDrag(release) expected DROP".to_string());
            }
            if unsafe { pin_drop_source_query_continue(raw_src, BOOL(1), drag_button_mask) }
                != DRAGDROP_S_CANCEL
            {
                return Err("QueryContinueDrag(esc) expected CANCEL".to_string());
            }
            return Ok(true);
        }

        let (hr, effect) =
            run_do_drag_drop_with_watchdog(&data_obj, &drop_src, src_hwnd, drag_button_mask, &shared);

        let mut drop_pt = POINT::default();
        let got_pt = unsafe { GetCursorPos(&mut drop_pt) }.is_ok();
        let over_fc = got_pt && is_point_over_file_container_window(drop_pt, src_hwnd);
        let safe_target = if got_pt {
            resolve_safe_external_pin_drop_target(drop_pt, src_hwnd, true)
        } else {
            Default::default()
        };
        let cancelled = shared.cancelled.load(Ordering::Acquire);
        let effective_released = shared.released_btn.load(Ordering::Acquire)
            || shared.watchdog_released_btn.load(Ordering::Acquire)
            || (!cancelled && !is_drag_button_physically_down(drag_button_mask));
        let ole_consumed = tracker.consumed_by_pid(safe_target.target_pid);

        if hr == DRAGDROP_S_DROP
            && effect != DROPEFFECT_NONE
            && !cancelled
            && !safe_target.target_is_higher_il
        {
            return Ok(true);
        }

        if should_engage_pin_drop_paste_fallback(
            hr.0,
            effect != DROPEFFECT_NONE,
            cancelled,
            effective_released,
            ole_consumed,
            over_fc,
            safe_target.root_hwnd_raw != 0 && safe_target.in_client_area,
            safe_target.target_is_higher_il,
        ) {
            dispatch_pin_smart_drop_paste_fallback(
                PinFallbackPayload::ImagePath(file_path),
                safe_target,
                drop_pt,
                src_hwnd,
                drag_button_mask == MK_RBUTTON_MASK,
            );
            return Ok(true);
        }
        Ok(false)
    })
}

fn execute_native_ole_text_dual_track_drag(
    source_text: String,
    note: String,
    source_pin_hwnd_raw: usize,
    drag_button_mask: u32,
    dry_run: bool,
) -> Result<bool, String> {
    if source_text.is_empty() {
        return Ok(false);
    }
    run_on_sta(move || -> Result<bool, String> {
        let _guard =
            OleScopeGuard::enter().map_err(|hr| format!("OleInitialize failed: {hr:?}"))?;
        let src_hwnd = HWND(source_pin_hwnd_raw as *mut c_void);
        let tracker = Arc::new(PinTextDataTracker::new());
        let data_obj: IDataObject = PinTextDataObject::new(
            source_text.clone(),
            note,
            src_hwnd,
            None,
            Arc::clone(&tracker),
        )
        .into();
        let shared = Arc::new(PinDropShared::new());
        let drop_src: IDropSource =
            create_pin_drop_source(drag_button_mask, src_hwnd, true, Arc::clone(&shared));

        if dry_run {
            let raw_src = drop_src.as_raw();
            if unsafe { pin_drop_source_query_continue(raw_src, BOOL(0), 0) } != DRAGDROP_S_DROP {
                return Err("PinTextDropSource(release) expected DROP".to_string());
            }
            return Ok(true);
        }

        let (hr, effect) =
            run_do_drag_drop_with_watchdog(&data_obj, &drop_src, src_hwnd, drag_button_mask, &shared);

        let mut drop_pt = POINT::default();
        let got_pt = unsafe { GetCursorPos(&mut drop_pt) }.is_ok();
        let over_fc = got_pt && is_point_over_file_container_window(drop_pt, src_hwnd);
        let safe_target = if got_pt {
            resolve_safe_external_pin_drop_target(drop_pt, src_hwnd, true)
        } else {
            Default::default()
        };
        let cancelled = shared.cancelled.load(Ordering::Acquire);
        let effective_released = shared.released_btn.load(Ordering::Acquire)
            || shared.watchdog_released_btn.load(Ordering::Acquire)
            || (!cancelled && !is_drag_button_physically_down(drag_button_mask));
        let ole_consumed = tracker.any_read_for_pid(safe_target.target_pid);

        if hr == DRAGDROP_S_DROP
            && effect != DROPEFFECT_NONE
            && !cancelled
            && !safe_target.target_is_higher_il
        {
            return Ok(true);
        }

        if should_engage_pin_drop_paste_fallback(
            hr.0,
            effect != DROPEFFECT_NONE,
            cancelled,
            effective_released,
            ole_consumed,
            over_fc,
            safe_target.root_hwnd_raw != 0 && safe_target.in_client_area,
            safe_target.target_is_higher_il,
        ) {
            dispatch_pin_smart_drop_paste_fallback(
                PinFallbackPayload::Text(source_text),
                safe_target,
                drop_pt,
                src_hwnd,
                drag_button_mask == MK_RBUTTON_MASK,
            );
            return Ok(true);
        }
        Ok(false)
    })
}

/// 启动贴图原生 OLE 拖出（1:1 复刻 `main:PinWindow::startDragOutFile`）：
/// - 文本卡片且无二次标注/非译图态 -> `PinTextDataObject` 双轨动态格式协商 + 高权限无损兜底；
/// - 动图 GIF（无标注/非译图/无旋转滤镜）-> 直接复用原 `.gif` 文件绝不转静态 PNG；
/// - 图片/已标注贴图 -> `CF_HDROP` + 24bpp 白底 `CF_DIB` + `PNG` 三格式 + 跨 IL 无损粘贴兜底。
pub fn start_pin_ole_file_drag(pin_id: u64, triggered_by_right_button: bool) -> Result<bool, String> {
    let mut hide_batch = PinHideBatch::default();
    let (
        img,
        note,
        hwnd_raw,
        source_text,
        use_text_dual_track,
        gif_source_path,
        gif_source_bytes,
        can_reuse_gif,
    ) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get_mut(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        inst.ensure_hot_image_materialized();
        inst.floating_bar.visible = false;
        hide_batch.push(format!("pin_bar_{pin_id}"), inst.floating_bar.hwnd_raw);
        hide_batch.push(format!("pin_tr_{pin_id}"), inst.translate_bar.hwnd_raw);
        hide_batch.push(format!("pin_caption_{pin_id}"), inst.note_caption.hwnd_raw);

        let showing_translation = inst.translate_state.mode != InPlaceTranslateMode::Source;
        let has_markup = !inst.markup_elements.is_empty();
        let use_text = should_use_text_dual_track_drag(
            !inst.pinned_source_text.is_empty(),
            has_markup,
            showing_translation,
        );
        let no_transforms = inst.rotation_deg.rem_euclid(360) == 0
            && !inst.flip_h
            && !inst.flip_v
            && !inst.grayscale
            && !inst.inverted;
        let can_gif = inst.is_animated_gif() && !has_markup && !showing_translation && no_transforms;

        (
            inst.active_render_image(),
            inst.note_caption.caption.clone(),
            inst.hwnd_raw,
            inst.pinned_source_text.clone(),
            use_text,
            inst.gif_source_path.clone(),
            inst.gif_source_bytes.clone(),
            can_gif,
        )
    };
    hide_batch.execute_unlocked();
    unsafe {
        let _ = ReleaseCapture();
    }

    let mask = if triggered_by_right_button {
        MK_RBUTTON_MASK
    } else {
        MK_LBUTTON_MASK
    };

    if use_text_dual_track {
        let dropped = execute_native_ole_text_dual_track_drag(
            source_text,
            note,
            hwnd_raw,
            mask,
            cfg!(test),
        )?;
        t3k_info!(
            "PinWindow OLE text dual-track drag completed: pin={} right_btn={} dropped={}",
            pin_id,
            triggered_by_right_button,
            dropped
        );
        return Ok(dropped);
    }

    let temp_path = if can_reuse_gif {
        resolve_temp_pin_gif_drag_file(
            gif_source_path.as_deref(),
            gif_source_bytes.as_deref(),
            &note,
        )
        .unwrap_or(write_temp_pin_drag_file(&img, &note, "png")?)
    } else {
        write_temp_pin_drag_file(&img, &note, "png")?
    };

    let dropped = execute_native_ole_image_drag(temp_path.clone(), img, hwnd_raw, mask, cfg!(test))?;
    t3k_info!(
        "PinWindow OLE image drag completed: pin={} right_btn={} dropped={} file={}",
        pin_id,
        triggered_by_right_button,
        dropped,
        temp_path.display()
    );
    Ok(dropped)
}

/// 兼容外部 IPC `PinOleDrag` 命令入口：支持动图 GIF 保留与三格式 `CF_HDROP`/`CF_DIB`/`PNG`。
pub fn start_pin_ole_drag_via_worker(pin_id: u64, format: &str) -> Result<serde_json::Value, String> {
    let (img, note, hwnd_raw, gif_source_path, gif_source_bytes, can_reuse_gif) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get_mut(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        inst.ensure_hot_image_materialized();
        let showing_translation = inst.translate_state.mode != InPlaceTranslateMode::Source;
        let can_gif = inst.is_animated_gif()
            && inst.markup_elements.is_empty()
            && !showing_translation
            && inst.rotation_deg.rem_euclid(360) == 0
            && !inst.flip_h
            && !inst.flip_v
            && !inst.grayscale
            && !inst.inverted;
        (
            inst.active_render_image(),
            inst.note_caption.caption.clone(),
            inst.hwnd_raw,
            inst.gif_source_path.clone(),
            inst.gif_source_bytes.clone(),
            can_gif,
        )
    };
    let temp_path = if can_reuse_gif {
        resolve_temp_pin_gif_drag_file(
            gif_source_path.as_deref(),
            gif_source_bytes.as_deref(),
            &note,
        )
        .unwrap_or(write_temp_pin_drag_file(&img, &note, format)?)
    } else {
        write_temp_pin_drag_file(&img, &note, format)?
    };
    let dropped = match execute_native_ole_image_drag(
        temp_path.clone(),
        img,
        hwnd_raw,
        MK_LBUTTON_MASK,
        cfg!(test),
    ) {
        Ok(d) => d,
        Err(err) => {
            t3k_warn!("native OLE drag fallback error: {err}");
            false
        }
    };
    Ok(json!({
        "ok": true,
        "dropped": dropped,
        "kind": "files",
        "files": [temp_path.to_string_lossy()],
        "imagePath": temp_path.to_string_lossy(),
        "sourceHwnd": hwnd_raw as i64,
        "formatsOffered": ["CF_HDROP", "CF_DIB", "PNG"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_buf_dib_24bpp_composites_transparent_pixels_over_white() {
        let mut buf = ImageBuf::new_zeroed(2, 2, PixelFormat::Bgra8Straight).unwrap();
        // 顶行 (y=0): 红不透明 (B=0,G=0,R=255,A=255) + 半透蓝 (B=255,G=0,R=0,A=128)
        buf.row_mut(0)[0..8].copy_from_slice(&[0, 0, 255, 255, 255, 0, 0, 128]);
        // 底行 (y=1): 全透明 (A=0 -> 必须合成纯白 255,255,255) + 黑不透明
        buf.row_mut(1)[0..8].copy_from_slice(&[0, 255, 0, 0, 0, 0, 0, 255]);

        let dib = encode_image_buf_to_dib_24bpp_white_bg(&buf).expect("dib");
        assert_eq!(dib.len(), 56);
        // DIB 第 0 行 (底行 y=1)：全透明 -> 纯白；黑色 -> 纯黑
        assert_eq!(&dib[40..43], &[255, 255, 255]);
        assert_eq!(&dib[43..46], &[0, 0, 0]);
        // DIB 第 1 行 (顶行 y=0)：红 BGR=(0,0,255)；半透蓝叠白底
        assert_eq!(&dib[48..51], &[0, 0, 255]);
        assert!(dib[51] >= 250 && dib[52] >= 120 && dib[53] >= 120);
    }

    #[test]
    fn gif_drag_resolver_reuses_original_gif_path_without_png_reencode() {
        let tmp = std::env::temp_dir().join(format!("t3k_pin_gif_src_{}.gif", std::process::id()));
        let gif_magic = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xFF\xFF\xFF!\xF9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
        std::fs::write(&tmp, gif_magic).unwrap();

        let reused = resolve_temp_pin_gif_drag_file(Some(&tmp), None, "anim").expect("reuse gif");
        assert_eq!(
            reused.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()),
            Some("gif".to_string())
        );

        let from_bytes = resolve_temp_pin_gif_drag_file(None, Some(gif_magic), "demo_gif")
            .expect("write gif bytes");
        assert!(from_bytes.is_file());
        assert_eq!(
            from_bytes.extension().and_then(|s| s.to_str()).map(|s| s.to_ascii_lowercase()),
            Some("gif".to_string())
        );
        assert_eq!(std::fs::read(&from_bytes).unwrap(), gif_magic);

        let _ = std::fs::remove_file(&tmp);
        if let Some(par) = from_bytes.parent() {
            let _ = std::fs::remove_dir_all(par);
        }
    }
}
