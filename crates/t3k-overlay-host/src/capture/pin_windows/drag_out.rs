//! 贴图原生 OLE 文件拖出引擎 (`pin_windows/drag_out.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinOleDragDrop.h` 与 `PinWindow.cpp:3921-3978`：
//! - 支持右键拖拽 (`MK_RBUTTON`) 与 `Ctrl+左键` / 悬浮栏拖出手柄 (`MK_LBUTTON`) 双键发起原生 OLE `DoDragDrop`；
//! - `PinDropSource` 支持 Esc 或反键取消，松开对应拖出按键即完成拖放；
//! - `PinFileDataObject` 暴露标准 `CF_HDROP` (`DROPFILES` + UTF-16LE 双 NUL)，可无损拖入微信、QQ、桌面、资源管理器与浏览器；
//! - 按 `PinFileNamingPolicy` 落盘临时 PNG 至 `%TEMP%\Tools3000\DragOut\p_<ts>_<seq>\<name>.png`，并自动清理超过 60 分钟的陈旧目录；
//! - 同步修复 `start_pin_ole_drag_via_worker` 载荷字段缺失与 UI 线程 2 秒同步阻塞问题。

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

use serde_json::json;
use t3k_capture_markup::encode_image_png_bytes;
use t3k_capture_pin::PinFileNamingPolicy;
use t3k_graphics::ImageBuf;
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{
    DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, DV_E_FORMATETC, DV_E_TYMED,
    E_INVALIDARG, E_NOINTERFACE, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, GlobalFree, HGLOBAL, POINT,
    RPC_E_CHANGED_MODE, S_FALSE, S_OK,
};
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
    IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock,
};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_NONE, DoDragDrop,
    IDropSource, OleInitialize, OleUninitialize,
};
use windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
use windows::Win32::UI::Shell::DROPFILES;
use windows::core::{BOOL, GUID, HRESULT, IUnknown, Interface, Ref, implement};

const MK_LBUTTON_MASK: u32 = 0x0001;
const MK_RBUTTON_MASK: u32 = 0x0002;

use super::save_and_sidecar::{
    PinRuntimePreferences, apply_pin_export_watermark_if_enabled, build_pin_default_save_filename,
};
use super::{PinHideBatch, pin_registry};
use crate::native_win::now_epoch_ms;

static DRAG_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn resolve_drag_out_root_dir() -> Result<PathBuf, String> {
    let dir = std::env::temp_dir().join("Tools3000").join("DragOut");
    std::fs::create_dir_all(&dir).map_err(|e| format!("create DragOut dir failed: {e}"))?;
    Ok(dir)
}

fn cleanup_stale_drag_out_entries(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let now = SystemTime::now();
    let stale_cutoff = Duration::from_secs(60 * 60);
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

/// 将贴图图像写入 `%TEMP%\Tools3000\DragOut\p_<ts>_<seq>\<安全文件名>.png` 供 OLE `CF_HDROP` 拖出。
pub fn write_temp_pin_drag_file(
    img: &ImageBuf,
    note: &str,
    format: &str,
) -> Result<PathBuf, String> {
    let root = resolve_drag_out_root_dir()?;
    cleanup_stale_drag_out_entries(&root);
    let seq = DRAG_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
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

#[implement(IDataObject)]
struct PinFileDataObject {
    hdrop_bytes: Vec<u8>,
}

impl PinFileDataObject {
    fn validate(&self, pformatetc: *const FORMATETC) -> Result<(), HRESULT> {
        if pformatetc.is_null() {
            return Err(DV_E_FORMATETC);
        }
        let fmt = unsafe { &*pformatetc };
        if fmt.cfFormat != CF_HDROP.0 || fmt.dwAspect != DVASPECT_CONTENT.0 {
            return Err(DV_E_FORMATETC);
        }
        if (fmt.tymed & TYMED_HGLOBAL.0 as u32) == 0 {
            return Err(DV_E_TYMED);
        }
        Ok(())
    }
}

impl IDataObject_Impl for PinFileDataObject_Impl {
    fn GetData(&self, pformatetc: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        self.validate(pformatetc)
            .map_err(windows::core::Error::from)?;
        let hglobal = alloc_hglobal_copy(&self.hdrop_bytes).map_err(windows::core::Error::from)?;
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
        Ok(PinFormatEtcEnumerator {
            formats: vec![CF_HDROP.0],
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
        Err(windows::core::Error::from(
            windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED,
        ))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(
            windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED,
        ))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(windows::core::Error::from(
            windows::Win32::Foundation::OLE_E_ADVISENOTSUPPORTED,
        ))
    }
}

/// 1:1 复刻 `main:PinDropSource`：手写标准 COM vtable 实现 `IDropSource`，
/// 零额外 Crate Feature 依赖，同时支持左键 (`MK_LBUTTON`) 与右键 (`MK_RBUTTON`) 拖拽发起，
/// 按 Esc 或同时按下另一只鼠标键立刻取消拖放，松开发起键即落盘交由目标应用消费。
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
    if fescapepressed.as_bool() {
        return DRAGDROP_S_CANCEL;
    }
    let obj = unsafe { &*(this as *const PinDropSourceCom) };
    let other_button_mask = if obj.drag_button_mask == MK_RBUTTON_MASK {
        MK_LBUTTON_MASK
    } else {
        MK_RBUTTON_MASK
    };
    if (grfkeystate & other_button_mask) != 0 {
        return DRAGDROP_S_CANCEL;
    }
    if (grfkeystate & obj.drag_button_mask) == 0 {
        return DRAGDROP_S_DROP;
    }
    S_OK
}

unsafe extern "system" fn pin_drop_source_give_feedback(
    _this: *mut c_void,
    _dweffect: DROPEFFECT,
) -> HRESULT {
    DRAGDROP_S_USEDEFAULTCURSORS
}

fn create_pin_drop_source(drag_button_mask: u32) -> IDropSource {
    let boxed = Box::new(PinDropSourceCom {
        vtbl: &PIN_DROP_SOURCE_VTBL,
        ref_count: AtomicU32::new(1),
        drag_button_mask,
    });
    let raw = Box::into_raw(boxed).cast::<c_void>();
    unsafe { IDropSource::from_raw(raw) }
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

fn execute_native_ole_hdrop_drag(
    file_path: &Path,
    drag_button_mask: u32,
    dry_run: bool,
) -> Result<bool, String> {
    let hdrop_bytes = build_hdrop_bytes(file_path);
    let run_sta = move || -> Result<bool, String> {
        let _guard = OleScopeGuard::enter().map_err(|hr| format!("OleInitialize failed: {hr:?}"))?;
        let data_obj: IDataObject = PinFileDataObject { hdrop_bytes }.into();
        let drop_src: IDropSource = create_pin_drop_source(drag_button_mask);

        if dry_run {
            let fmt = FORMATETC {
                cfFormat: CF_HDROP.0,
                ptd: core::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            if unsafe { data_obj.QueryGetData(&fmt) } != S_OK {
                return Err("PinFileDataObject::QueryGetData(CF_HDROP) failed".to_string());
            }
            let mut stg = unsafe { data_obj.GetData(&fmt) }
                .map_err(|e| format!("PinFileDataObject::GetData failed: {e}"))?;
            unsafe {
                windows::Win32::System::Ole::ReleaseStgMedium(&mut stg);
            }
            let raw_src = drop_src.as_raw();
            let hold_hr = unsafe { pin_drop_source_query_continue(raw_src, BOOL(0), drag_button_mask) };
            if hold_hr != S_OK {
                return Err(format!("QueryContinueDrag(hold) expected S_OK got {hold_hr:?}"));
            }
            let drop_hr = unsafe { pin_drop_source_query_continue(raw_src, BOOL(0), 0) };
            if drop_hr != DRAGDROP_S_DROP {
                return Err(format!("QueryContinueDrag(release) expected DROP got {drop_hr:?}"));
            }
            let esc_hr = unsafe { pin_drop_source_query_continue(raw_src, BOOL(1), drag_button_mask) };
            if esc_hr != DRAGDROP_S_CANCEL {
                return Err(format!("QueryContinueDrag(esc) expected CANCEL got {esc_hr:?}"));
            }
            let fb_hr = unsafe { drop_src.GiveFeedback(DROPEFFECT_COPY) };
            if fb_hr != DRAGDROP_S_USEDEFAULTCURSORS {
                return Err(format!("GiveFeedback unexpected HRESULT: {fb_hr:?}"));
            }
            return Ok(true);
        }

        let mut effect = DROPEFFECT_NONE;
        let hr = unsafe {
            DoDragDrop(
                &data_obj,
                &drop_src,
                DROPEFFECT_COPY | DROPEFFECT_LINK,
                &mut effect,
            )
        };
        Ok(hr == DRAGDROP_S_DROP && effect != DROPEFFECT_NONE)
    };

    // 优先直接在当前 STA UI 线程执行（与 Win32 鼠标消息同步 0 延迟）；若当前线程处于 MTA 则退回专用 STA 线程
    match OleScopeGuard::enter() {
        Ok(guard) => {
            drop(guard);
            run_sta()
        }
        Err(hr) if hr == RPC_E_CHANGED_MODE => std::thread::Builder::new()
            .name("t3k-pin-ole-drag-sta".to_string())
            .spawn(run_sta)
            .map_err(|e| format!("spawn STA pin drag thread failed: {e}"))?
            .join()
            .map_err(|_| "STA pin drag thread panicked".to_string())?,
        Err(hr) => Err(format!("OleInitialize failed: {hr:?}")),
    }
}

/// 启动贴图原生 OLE 文件拖出（1:1 复刻 `main:PinWindow::startDragOutFile`，支持右键 / Ctrl+左键 / 悬浮栏拖出）。
pub fn start_pin_ole_file_drag(pin_id: u64, triggered_by_right_button: bool) -> Result<bool, String> {
    let mut hide_batch = PinHideBatch::default();
    let (img, note) = {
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
        (inst.active_render_image(), inst.note_caption.caption.clone())
    };
    hide_batch.execute_unlocked();
    unsafe {
        let _ = ReleaseCapture();
    }
    let temp_path = write_temp_pin_drag_file(&img, &note, "png")?;
    let mask = if triggered_by_right_button {
        MK_RBUTTON_MASK
    } else {
        MK_LBUTTON_MASK
    };
    let dropped = execute_native_ole_hdrop_drag(&temp_path, mask, cfg!(test))?;
    t3k_info!(
        "PinWindow OLE drag completed: pin={} right_btn={} dropped={} file={}",
        pin_id,
        triggered_by_right_button,
        dropped,
        temp_path.display()
    );
    Ok(dropped)
}

/// 兼容外部 IPC `PinOleDrag` 命令入口：先真实落盘临时文件并构造合法载荷，优先执行零卡顿原生 OLE 拖出。
pub fn start_pin_ole_drag_via_worker(pin_id: u64, format: &str) -> Result<serde_json::Value, String> {
    let (img, note, hwnd_raw) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg
            .instances
            .get_mut(&pin_id)
            .ok_or_else(|| format!("pin {pin_id} not found"))?;
        inst.ensure_hot_image_materialized();
        (
            inst.active_render_image(),
            inst.note_caption.caption.clone(),
            inst.hwnd_raw,
        )
    };
    let temp_path = write_temp_pin_drag_file(&img, &note, format)?;
    let dropped = match execute_native_ole_hdrop_drag(&temp_path, MK_LBUTTON_MASK, cfg!(test)) {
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
        "formatsOffered": ["CF_HDROP"],
    }))
}
