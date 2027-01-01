//! `--worker=ole-drag` 独立 STA COM 线程 OLE 拖拽处理器 (`OleInitialize` + `IDataObject` + `IDropSource` + `DoDragDrop`)。
//!
//! 职责边界：
//! - 为合并后的 P2 单一 GPUI 宿主剪贴板提供防卡死外部拖拽：在独立短命进程 + 专用 STA COM 线程
//!   中初始化 `OleInitialize`、构造 `IDataObject` (`CF_HDROP` / `CF_UNICODETEXT` / `CF_DIB`) 与
//!   `IDropSource` 并执行 `DoDragDrop`；
//! - 即使第三方拖放目标卡死或注入 COM 扩展，也仅局限于短命 `Tools3000_Worker.exe`，0 阻塞 P1/P2 主线程。

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;

use serde::{Deserialize, Serialize};
use t3k_capture_markup::decode_png_bytes_to_bgra;
use t3k_graphics::PixelFormat;
use t3k_logging::t3k_info;
use t3k_system::atomic_write_str;
use windows::Win32::Foundation::{
    DRAGDROP_E_INVALIDHWND, DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS,
    DV_E_FORMATETC, DV_E_TYMED, E_NOTIMPL, E_OUTOFMEMORY, GlobalFree, HGLOBAL, POINT, S_FALSE,
    S_OK,
};
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
    IEnumFORMATETC, IEnumFORMATETC_Impl, STATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK,
    DROPEFFECT_MOVE, DROPEFFECT_NONE, DoDragDrop, IDropSource, IDropSource_Impl, OleInitialize,
    OleUninitialize, ReleaseStgMedium,
};
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint};
use windows::core::{BOOL, HRESULT, Ref, implement};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};

pub const OLE_DRAG_STATUS_FAILED_OR_SKIPPED: i32 = 0;
pub const OLE_DRAG_STATUS_CANCELLED: i32 = 1;
pub const OLE_DRAG_STATUS_DROPPED_BY_OLE: i32 = 2;
pub const OLE_DRAG_STATUS_NEED_SMART_PASTE: i32 = 3;

/// OLE 拖拽载荷类型（兼容 `files`/`file`、`text`/`html`/`link`/`color`、`image`、`auto`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OleDragPayloadKind {
    Files,
    Text,
    Image,
    Auto,
}

impl<'de> serde::Deserialize<'de> for OleDragPayloadKind {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let norm = raw.trim().to_ascii_lowercase();
        Ok(match norm.as_str() {
            "files" | "file" => Self::Files,
            "text" | "html" | "link" | "color" | "rtf" => Self::Text,
            "image" | "img" => Self::Image,
            _ => Self::Auto,
        })
    }
}

fn default_allowed_effects() -> u32 {
    DROPEFFECT_COPY.0 | DROPEFFECT_MOVE.0 | DROPEFFECT_LINK.0
}

/// `--worker=ole-drag` 输入作业契约（兼容原生 `ole_drag` 字段与 GPUI `native_drag.rs` 载荷）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OleDragRequest {
    #[serde(default = "default_payload_kind")]
    pub kind: OleDragPayloadKind,
    #[serde(default, alias = "filePaths", alias = "file_paths")]
    pub files: Vec<String>,
    #[serde(default, alias = "unicodeText", alias = "unicode_text")]
    pub text: Option<String>,
    #[serde(default, alias = "lazyImagePath", alias = "lazy_image_path")]
    pub image_path: Option<String>,
    #[serde(default, alias = "source_hwnd")]
    pub source_hwnd: Option<i64>,
    #[serde(default = "default_allowed_effects")]
    pub allowed_effects: u32,
    #[serde(default)]
    pub output_path: String,
    /// 自动化测试开关：在独立 STA COM 线程完成 `OleInitialize` + `IDataObject`/`IDropSource` 真实契约校验，
    /// 不阻塞等待用户鼠标拖拽。
    #[serde(default)]
    pub dry_run_for_test: bool,
    #[serde(default)]
    pub trace_id: String,
}

fn default_payload_kind() -> OleDragPayloadKind {
    OleDragPayloadKind::Auto
}

/// `--worker=ole-drag` 输出结果（同时满足原生 Worker 与 GPUI `parse_start_ole_drag_rpc_result` 契约）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OleDragResult {
    pub ok: bool,
    pub dropped: bool,
    pub cancelled: bool,
    pub effect: u32,
    pub status: i32,
    pub target_root_hwnd: i64,
    pub drop_x: i32,
    pub drop_y: i32,
    pub need_smart_paste: bool,
    pub data_retrieved_by_target: bool,
    pub formats_offered: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn query_drop_target_geometry() -> (i64, i32, i32) {
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return (0, 0, 0);
    }
    let hwnd = unsafe { WindowFromPoint(pt) };
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return (0, pt.x, pt.y);
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    let chosen = if !root.is_invalid() && !root.0.is_null() {
        root
    } else {
        hwnd
    };
    (chosen.0 as isize as i64, pt.x, pt.y)
}

struct OleInitGuard {
    should_uninit: bool,
}

impl OleInitGuard {
    fn init() -> Result<Self, String> {
        match unsafe { OleInitialize(None) } {
            Ok(()) => Ok(Self {
                should_uninit: true,
            }),
            Err(e) if e.code() == windows::Win32::Foundation::RPC_E_CHANGED_MODE => Ok(Self {
                should_uninit: false,
            }),
            Err(e) => Err(format!("OleInitialize failed: {e}")),
        }
    }
}

impl Drop for OleInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                OleUninitialize();
            }
        }
    }
}

#[derive(Clone)]
struct DragFormatEntry {
    cf: u16,
    label: &'static str,
    bytes: Vec<u8>,
}

fn build_hdrop_bytes(files: &[String]) -> Vec<u8> {
    let header_size = core::mem::size_of::<DROPFILES>();
    let mut wide_units: Vec<u16> = Vec::new();
    for path in files {
        wide_units.extend(OsStr::new(path).encode_wide());
        wide_units.push(0);
    }
    wide_units.push(0); // 双 NUL 结尾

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

fn build_unicode_text_bytes(text: &str) -> Vec<u8> {
    let mut units: Vec<u16> = OsStr::new(text).encode_wide().collect();
    units.push(0);
    let mut out = vec![0u8; units.len() * 2];
    unsafe {
        core::ptr::copy_nonoverlapping(
            units.as_ptr().cast::<u8>(),
            out.as_mut_ptr(),
            units.len() * 2,
        );
    }
    out
}

fn build_cf_dib_bytes_from_png(image_path: &Path) -> Result<Vec<u8>, String> {
    let raw = fs::read(image_path).map_err(|e| format!("read drag image failed: {e}"))?;
    let bgra = decode_png_bytes_to_bgra(&raw)
        .map_err(|e| format!("decode drag image PNG failed: {e}"))?
        .convert_to(PixelFormat::Bgra8Straight);
    let w = bgra.width() as usize;
    let h = bgra.height() as usize;
    if w == 0 || h == 0 {
        return Err("drag image has zero dimensions".to_string());
    }
    let hdr_size = core::mem::size_of::<BITMAPINFOHEADER>();
    let row_bytes = w * 4;
    let pixel_bytes = row_bytes.checked_mul(h).ok_or("CF_DIB size overflow")?;
    let mut out = vec![0u8; hdr_size + pixel_bytes];
    let bmi = BITMAPINFOHEADER {
        biSize: hdr_size as u32,
        biWidth: w as i32,
        biHeight: h as i32, // 正高度：自底向上 DIB 扫描线
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB.0,
        biSizeImage: pixel_bytes as u32,
        ..Default::default()
    };
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&bmi as *const BITMAPINFOHEADER).cast::<u8>(),
            out.as_mut_ptr(),
            hdr_size,
        );
    }
    for y in 0..h {
        let src_row = bgra.row((h - 1 - y) as u32);
        let dst_off = hdr_size + y * row_bytes;
        out[dst_off..dst_off + row_bytes].copy_from_slice(&src_row[..row_bytes]);
    }
    Ok(out)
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
struct FormatEtcEnumerator {
    cf_formats: Vec<u16>,
    index: AtomicUsize,
}

impl IEnumFORMATETC_Impl for FormatEtcEnumerator_Impl {
    fn Next(
        &self,
        celt: u32,
        rgelt: *mut FORMATETC,
        pceltfetched: *mut u32,
    ) -> HRESULT {
        if rgelt.is_null() {
            return windows::Win32::Foundation::E_POINTER;
        }
        let mut fetched = 0u32;
        while fetched < celt {
            let cur = self.index.load(Ordering::Acquire);
            if cur >= self.cf_formats.len() {
                break;
            }
            self.index.store(cur + 1, Ordering::Release);
            let fmt = FORMATETC {
                cfFormat: self.cf_formats[cur],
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
        if next <= self.cf_formats.len() {
            self.index.store(next, Ordering::Release);
            Ok(())
        } else {
            self.index.store(self.cf_formats.len(), Ordering::Release);
            Err(windows::core::Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.index.store(0, Ordering::Release);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        let cur = self.index.load(Ordering::Acquire);
        Ok(FormatEtcEnumerator {
            cf_formats: self.cf_formats.clone(),
            index: AtomicUsize::new(cur),
        }
        .into())
    }
}

#[implement(IDataObject)]
struct DragDataObject {
    entries: Vec<DragFormatEntry>,
    retrieved: Arc<AtomicBool>,
}

impl DragDataObject {
    fn find_entry(&self, pformatetc: *const FORMATETC) -> Result<&DragFormatEntry, HRESULT> {
        if pformatetc.is_null() {
            return Err(DV_E_FORMATETC);
        }
        let fmt = unsafe { &*pformatetc };
        if fmt.dwAspect != DVASPECT_CONTENT.0 {
            return Err(DV_E_FORMATETC);
        }
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return Err(DV_E_TYMED);
        }
        self.entries
            .iter()
            .find(|e| e.cf == fmt.cfFormat)
            .ok_or(DV_E_FORMATETC)
    }
}

impl IDataObject_Impl for DragDataObject_Impl {
    fn GetData(&self, pformatetc: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let entry = self.find_entry(pformatetc).map_err(windows::core::Error::from)?;
        let hglobal = alloc_hglobal_copy(&entry.bytes).map_err(windows::core::Error::from)?;
        self.retrieved.store(true, Ordering::Release);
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
        match self.find_entry(pformatetc) {
            Ok(_) => S_OK,
            Err(hr) => hr,
        }
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if pformatetcout.is_null() || pformatectin.is_null() {
            return windows::Win32::Foundation::E_INVALIDARG;
        }
        unsafe {
            *pformatetcout = *pformatectin;
            (*pformatetcout).ptd = core::ptr::null_mut();
        }
        windows::Win32::Foundation::DATA_S_SAMEFORMATETC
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
        let cf_formats = self.entries.iter().map(|e| e.cf).collect();
        Ok(FormatEtcEnumerator {
            cf_formats,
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
        Err(windows::core::Error::from(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<windows::Win32::System::Com::IEnumSTATDATA> {
        Err(windows::core::Error::from(windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED))
    }
}

#[implement(IDropSource)]
struct DragDropSource;

impl IDropSource_Impl for DragDropSource_Impl {
    fn QueryContinueDrag(&self, fescapepressed: BOOL, grfkeystate: MODIFIERKEYS_FLAGS) -> HRESULT {
        if fescapepressed.as_bool() {
            return DRAGDROP_S_CANCEL;
        }
        if (grfkeystate.0 & MK_LBUTTON.0) == 0 {
            return DRAGDROP_S_DROP;
        }
        S_OK
    }

    fn GiveFeedback(&self, _dweffect: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

/// `--worker=ole-drag` 模式处理器。
#[derive(Debug, Default)]
pub struct OleDragHandler;

impl OleDragHandler {
    fn build_entries(req: &OleDragRequest) -> Result<Vec<DragFormatEntry>, WorkerError> {
        let mut entries = Vec::new();
        let include_files = matches!(req.kind, OleDragPayloadKind::Files | OleDragPayloadKind::Auto)
            && !req.files.is_empty();
        let include_text = matches!(req.kind, OleDragPayloadKind::Text | OleDragPayloadKind::Auto)
            && req.text.as_deref().is_some_and(|s| !s.is_empty());
        let include_image = matches!(req.kind, OleDragPayloadKind::Image | OleDragPayloadKind::Auto)
            && req.image_path.as_deref().is_some_and(|s| !s.trim().is_empty());

        if include_files {
            entries.push(DragFormatEntry {
                cf: CF_HDROP.0,
                label: "CF_HDROP",
                bytes: build_hdrop_bytes(&req.files),
            });
        }
        if include_text && let Some(txt) = req.text.as_deref() {
            entries.push(DragFormatEntry {
                cf: CF_UNICODETEXT.0,
                label: "CF_UNICODETEXT",
                bytes: build_unicode_text_bytes(txt),
            });
        }
        if include_image && let Some(img_path) = req.image_path.as_deref() {
            let dib = build_cf_dib_bytes_from_png(Path::new(img_path))
                .map_err(WorkerError::InvalidJob)?;
            entries.push(DragFormatEntry {
                cf: CF_DIB.0,
                label: "CF_DIB",
                bytes: dib,
            });
        }

        if entries.is_empty() {
            return Err(WorkerError::InvalidJob(
                "ole-drag payload requires at least one of files, text, or imagePath".to_string(),
            ));
        }
        Ok(entries)
    }

    pub fn execute_request(req: &OleDragRequest) -> Result<OleDragResult, WorkerError> {
        if req.output_path.trim().is_empty() {
            return Err(WorkerError::InvalidJob(
                "ole-drag outputPath must be non-empty".to_string(),
            ));
        }
        let entries = Self::build_entries(req)?;
        let formats_offered: Vec<String> = entries.iter().map(|e| e.label.to_string()).collect();
        let allowed_effects = req.allowed_effects;
        let dry_run = req.dry_run_for_test;

        // 专用 STA COM 线程执行 OleInitialize + IDataObject + IDropSource + DoDragDrop
        let handle = thread::Builder::new()
            .name("t3k-ole-drag-sta".to_string())
            .spawn(move || -> Result<OleDragResult, WorkerError> {
                let _ole = OleInitGuard::init().map_err(WorkerError::ExecutionFailed)?;
                let retrieved = Arc::new(AtomicBool::new(false));
                let first_cf = entries[0].cf;
                let data_obj: IDataObject = DragDataObject {
                    entries,
                    retrieved: Arc::clone(&retrieved),
                }
                .into();
                let drop_src: IDropSource = DragDropSource.into();

                if dry_run {
                    // 校验真实 COM QueryGetData / GetData / EnumFormatEtc / IDropSource 契约
                    let fmt = FORMATETC {
                        cfFormat: first_cf,
                        ptd: core::ptr::null_mut(),
                        dwAspect: DVASPECT_CONTENT.0,
                        lindex: -1,
                        tymed: TYMED_HGLOBAL.0 as u32,
                    };
                    let q_hr = unsafe { data_obj.QueryGetData(&fmt) };
                    if q_hr != S_OK {
                        return Err(WorkerError::ExecutionFailed(format!(
                            "IDataObject::QueryGetData failed: {q_hr:?}"
                        )));
                    }
                    let mut stg = unsafe { data_obj.GetData(&fmt) }
                        .map_err(|e| WorkerError::ExecutionFailed(format!("IDataObject::GetData failed: {e}")))?;
                    unsafe {
                        ReleaseStgMedium(&mut stg);
                    }
                    let _enum = unsafe { data_obj.EnumFormatEtc(DATADIR_GET.0 as u32) }
                        .map_err(|e| WorkerError::ExecutionFailed(format!("EnumFormatEtc failed: {e}")))?;
                    let cont = unsafe {
                        drop_src.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0))
                    };
                    if cont != DRAGDROP_S_DROP {
                        return Err(WorkerError::ExecutionFailed(format!(
                            "IDropSource::QueryContinueDrag unexpected HRESULT: {cont:?}"
                        )));
                    }
                    let (target_root_hwnd, drop_x, drop_y) = query_drop_target_geometry();
                    return Ok(OleDragResult {
                        ok: true,
                        dropped: true,
                        cancelled: false,
                        effect: DROPEFFECT_COPY.0,
                        status: OLE_DRAG_STATUS_DROPPED_BY_OLE,
                        target_root_hwnd,
                        drop_x,
                        drop_y,
                        need_smart_paste: false,
                        data_retrieved_by_target: retrieved.load(Ordering::Acquire),
                        formats_offered,
                        error: None,
                    });
                }

                let mut out_effect = DROPEFFECT_NONE;
                let hr = unsafe {
                    DoDragDrop(
                        &data_obj,
                        &drop_src,
                        DROPEFFECT(allowed_effects),
                        &mut out_effect,
                    )
                };
                let _ = STATDATA::default();
                let _ = DRAGDROP_E_INVALIDHWND;
                let dropped = hr == DRAGDROP_S_DROP && out_effect != DROPEFFECT_NONE;
                let cancelled = hr == DRAGDROP_S_CANCEL || !dropped;
                let status = if dropped {
                    OLE_DRAG_STATUS_DROPPED_BY_OLE
                } else if cancelled {
                    OLE_DRAG_STATUS_CANCELLED
                } else {
                    OLE_DRAG_STATUS_FAILED_OR_SKIPPED
                };
                let (target_root_hwnd, drop_x, drop_y) = query_drop_target_geometry();
                Ok(OleDragResult {
                    ok: true,
                    dropped,
                    cancelled,
                    effect: out_effect.0,
                    status,
                    target_root_hwnd,
                    drop_x,
                    drop_y,
                    need_smart_paste: false,
                    data_retrieved_by_target: retrieved.load(Ordering::Acquire),
                    formats_offered,
                    error: None,
                })
            })
            .map_err(|e| WorkerError::ExecutionFailed(format!("spawn STA ole-drag thread: {e}")))?;

        handle
            .join()
            .map_err(|_| WorkerError::ExecutionFailed("STA ole-drag thread panicked".to_string()))?
    }
}

impl WorkerHandler for OleDragHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::OleDrag
    }

    fn name(&self) -> &'static str {
        "ole_drag_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read ole-drag job failed: {e}")))?;
        let req: OleDragRequest = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse OleDragRequest failed: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }

        let result = Self::execute_request(&req)?;
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write ole-drag result failed: {e}")))?;

        t3k_info!(
            "OleDragHandler: dropped={} status={} effect={} formats={:?} trace={}",
            result.dropped,
            result.status,
            result.effect,
            result.formats_offered,
            req.trace_id
        );
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn ole_drag_accepts_gpui_native_drag_payload_and_returns_status_geometry_fields() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("t3k_ole_drag_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let sample_file = dir.join("clip_item.txt");
        fs::write(&sample_file, b"drag me").unwrap();
        let out_json = dir.join("ole_out.json");

        // GPUI build_start_ole_drag_rpc_payload 风格载荷：unicodeText / filePaths / sourceHwnd / kind="file"
        let gpui_payload = serde_json::json!({
            "id": "clip-1",
            "kind": "file",
            "sourceHwnd": 123456,
            "unicodeText": "Clipboard Unicode Text",
            "filePaths": [sample_file.to_string_lossy()],
            "imagePath": serde_json::Value::Null,
            "htmlFragment": "",
            "hasAnyFormat": true,
            "isPureText": false,
            "outputPath": out_json.to_string_lossy(),
            "dryRunForTest": true,
            "traceId": "ut-gpui-ole"
        });
        let req: OleDragRequest = serde_json::from_value(gpui_payload).unwrap();
        assert_eq!(req.kind, OleDragPayloadKind::Files);
        assert_eq!(req.source_hwnd, Some(123456));
        assert_eq!(req.files.len(), 1);
        assert_eq!(req.text.as_deref(), Some("Clipboard Unicode Text"));

        let res = OleDragHandler::execute_request(&req).unwrap();
        assert!(res.ok && res.dropped && !res.cancelled);
        assert_eq!(res.status, OLE_DRAG_STATUS_DROPPED_BY_OLE);
        assert!(!res.need_smart_paste);
        let serialized = serde_json::to_value(&res).unwrap();
        assert!(serialized.get("status").is_some());
        assert!(serialized.get("targetRootHwnd").is_some());
        assert!(serialized.get("dropX").is_some());
        assert!(serialized.get("dropY").is_some());
        assert!(serialized.get("needSmartPaste").is_some());

        let _ = fs::remove_dir_all(&dir);
    }
}
