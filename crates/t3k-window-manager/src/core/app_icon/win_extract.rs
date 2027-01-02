use super::*;
use crate::core::win_utils::{
    encode_base64, find_uwp_core_window, from_wide_nul, get_exe_shell_icon, get_window_class_name,
    hicon_to_rgba8, is_hung_window, is_system_dark_mode, is_uwp_frame_class, to_wide, SafeIcon,
};
use crate::core::constants::WM_GETICON_FAST_TIMEOUT_MS;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GENERIC_READ, HANDLE, HWND, LPARAM, LRESULT, PROPERTYKEY, TRUE, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateBitmap, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits,
    GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA,
    GUID_WICPixelFormat32bppRGBA, IWICBitmapDecoder, IWICBitmapEncoder, IWICBitmapScaler,
    IWICBitmapSource, IWICFormatConverter, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapEncoderNoCache, WICBitmapInterpolationModeFant,
    WICBitmapInterpolationModeHighQualityCubic, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STATFLAG_NONAME, STATSTG,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::PropertiesSystem::{
    IPropertyStore, PSGetPropertyKeyFromName, SHGetPropertyStoreForWindow,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, GetClassLongPtrW, GetWindowThreadProcessId, LoadIconW,
    PrivateExtractIconsW, SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM, HICON, ICONINFO,
    ICON_BIG, ICON_SMALL, ICON_SMALL2, IDI_APPLICATION, SMTO_ABORTIFHUNG, SMTO_NORMAL, WM_GETICON,
};

const ERROR_SUCCESS_CODE: i32 = 0;
const ERROR_INSUFFICIENT_BUFFER_CODE: i32 = 122;

struct ComScope(bool);
impl ComScope {
    fn ensure() -> Self {
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        Self(ok)
    }
}
impl Drop for ComScope {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct OwnedBitmap(HBITMAP);
impl Drop for OwnedBitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = DeleteObject(self.0.into());
            }
        }
    }
}

type GetApplicationUserModelIdFn =
    unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> i32;
type GetPackageFullNameFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u16) -> i32;
type GetPackagePathByFullNameFn =
    unsafe extern "system" fn(PCWSTR, *mut u32, *mut u16) -> i32;

unsafe fn resolve_kernel32_proc(name: windows::core::PCSTR) -> Option<*const c_void> {
    let k32 = to_wide("kernel32.dll");
    let module = unsafe { GetModuleHandleW(PCWSTR(k32.as_ptr())).ok()? };
    unsafe { GetProcAddress(module, name).map(|p| p as *const c_void) }
}

/// 查询指定进程句柄的官方 AUMID（对 UWP、MSIX、WinUI 3 100% 精准）
pub fn query_process_aumid(pid: u32) -> Option<String> {
    if pid <= 4 {
        return None;
    }
    unsafe {
        let proc_ptr = resolve_kernel32_proc(windows::core::s!("GetApplicationUserModelId"))?;
        let get_aumid: GetApplicationUserModelIdFn = std::mem::transmute(proc_ptr);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len: u32 = 0;
        let rc = get_aumid(handle, &mut len, std::ptr::null_mut());
        let out = if rc == ERROR_INSUFFICIENT_BUFFER_CODE && len > 1 && len <= 1024 {
            let mut buf = vec![0u16; len as usize];
            if get_aumid(handle, &mut len, buf.as_mut_ptr()) == ERROR_SUCCESS_CODE {
                let s = from_wide_nul(&buf).trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            } else {
                None
            }
        } else {
            None
        };
        let _ = CloseHandle(handle);
        out
    }
}

/// 查询指定进程的 PackageFullName（如 `Microsoft.WindowsAlarms_11.2607.20.0_x64__8wekyb3d8bbwe`）
pub fn query_process_package_full_name(pid: u32) -> Option<String> {
    if pid <= 4 {
        return None;
    }
    unsafe {
        let proc_ptr = resolve_kernel32_proc(windows::core::s!("GetPackageFullName"))?;
        let get_pkg: GetPackageFullNameFn = std::mem::transmute(proc_ptr);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut len: u32 = 0;
        let rc = get_pkg(handle, &mut len, std::ptr::null_mut());
        let out = if rc == ERROR_INSUFFICIENT_BUFFER_CODE && len > 1 && len <= 1024 {
            let mut buf = vec![0u16; len as usize];
            if get_pkg(handle, &mut len, buf.as_mut_ptr()) == ERROR_SUCCESS_CODE {
                let s = from_wide_nul(&buf).trim().to_string();
                if s.is_empty() { None } else { Some(s) }
            } else {
                None
            }
        } else {
            None
        };
        let _ = CloseHandle(handle);
        out
    }
}

/// 根据 PackageFullName 查询安装根目录路径
pub fn query_package_path_by_full_name(package_full_name: &str) -> Option<PathBuf> {
    let clean = package_full_name.trim();
    if clean.is_empty() || clean.contains('\0') {
        return None;
    }
    unsafe {
        let proc_ptr = resolve_kernel32_proc(windows::core::s!("GetPackagePathByFullName"))?;
        let get_path: GetPackagePathByFullNameFn = std::mem::transmute(proc_ptr);
        let wide_name = to_wide(clean);
        let mut len: u32 = 0;
        let rc = get_path(PCWSTR(wide_name.as_ptr()), &mut len, std::ptr::null_mut());
        if rc == ERROR_INSUFFICIENT_BUFFER_CODE && len > 1 && len <= 4096 {
            let mut buf = vec![0u16; len as usize];
            if get_path(PCWSTR(wide_name.as_ptr()), &mut len, buf.as_mut_ptr())
                == ERROR_SUCCESS_CODE
            {
                let path = from_wide_nul(&buf).trim().to_string();
                if !path.is_empty() {
                    return Some(PathBuf::from(path));
                }
            }
        }
        None
    }
}

/// 通过窗口 PropertyStore 查询 `System.AppUserModel.ID`
pub fn query_window_property_store_aumid(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    unsafe {
        let _com = ComScope::ensure();
        let store: IPropertyStore = SHGetPropertyStoreForWindow(hwnd).ok()?;
        let mut key = PROPERTYKEY::default();
        let name = to_wide("System.AppUserModel.ID");
        PSGetPropertyKeyFromName(PCWSTR(name.as_ptr()), &mut key).ok()?;
        let val = store.GetValue(&key).ok()?;
        let s = BSTR::try_from(&val).ok()?.display().to_string();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    }
}

/// 沿 `exe_path` 向上查找最多 3 级父目录中是否存在 `AppxManifest.xml`（兜底某些无包查询权限场景）
pub fn resolve_window_aumid(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    if let Some(aumid) = query_window_property_store_aumid(hwnd) {
        return Some(aumid);
    }
    let class_name = get_window_class_name(hwnd);
    if is_uwp_frame_class(&class_name)
        && let Some((core_hwnd, core_pid, _)) = find_uwp_core_window(hwnd) {
            if let Some(aumid) = query_process_aumid(core_pid) {
                return Some(aumid);
            }
            if let Some(aumid) = query_window_property_store_aumid(core_hwnd) {
                return Some(aumid);
            }
        }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    query_process_aumid(pid)
}

/// 解析窗口完整的 Packaged / UWP 身份信息
pub fn inspect_package_identity(
    hwnd: HWND,
    exe_path: &str,
    aumid_hint: &str,
) -> PackageAppIdentity {
    let class_name = if !hwnd.0.is_null() {
        get_window_class_name(hwnd)
    } else {
        String::new()
    };
    let is_uwp_frame = is_uwp_frame_class(&class_name);

    let app_pid = if is_uwp_frame {
        find_uwp_core_window(hwnd)
            .map(|(_, core_pid, _)| core_pid)
            .unwrap_or(0)
    } else if !hwnd.0.is_null() {
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        pid
    } else {
        0
    };

    let mut aumid = aumid_hint.trim().to_string();
    if aumid.is_empty() && app_pid > 4
        && let Some(proc_aumid) = query_process_aumid(app_pid) {
            aumid = proc_aumid;
        }
    if aumid.is_empty() && !hwnd.0.is_null()
        && let Some(prop_aumid) = query_window_property_store_aumid(hwnd) {
            aumid = prop_aumid;
        }

    let app_id = extract_app_id_from_aumid(&aumid).unwrap_or_default();
    let package_full_name = if app_pid > 4 {
        query_process_package_full_name(app_pid).unwrap_or_default()
    } else {
        String::new()
    };

    let package_root = if !package_full_name.is_empty() {
        query_package_path_by_full_name(&package_full_name)
    } else {
        None
    }
    .or_else(|| find_package_root_from_exe_path(exe_path));

    PackageAppIdentity {
        is_uwp_frame,
        aumid,
        app_id,
        package_full_name,
        package_root,
    }
}

pub fn load_image_file_to_rgba8(path: &Path, target_px: u32) -> Option<(u32, u32, Vec<u8>)> {
    let path_str = path.to_str()?;
    let wide = to_wide(path_str);
    let sz = target_px.clamp(16, 128);

    unsafe {
        let _com = ComScope::ensure();
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder: IWICBitmapDecoder = wic
            .CreateDecoderFromFilename(
                PCWSTR(wide.as_ptr()),
                None,
                GENERIC_READ,
                WICDecodeMetadataCacheOnDemand,
            )
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let mut src_w = 0u32;
        let mut src_h = 0u32;
        frame.GetSize(&mut src_w, &mut src_h).ok()?;
        if src_w == 0 || src_h == 0 || src_w > 4096 || src_h > 4096 {
            return None;
        }

        // 按等比缩放到不超过 sz × sz（保留宽高比，绝不拉伸变形）
        let (dst_w, dst_h) = if src_w == sz && src_h == sz {
            (sz, sz)
        } else if src_w >= src_h {
            let h = ((src_h as u64 * sz as u64 + (src_w as u64 / 2)) / src_w as u64)
                .clamp(1, (sz as u64).max(1)) as u32;
            (sz, h)
        } else {
            let w = ((src_w as u64 * sz as u64 + (src_h as u64 / 2)) / src_h as u64)
                .clamp(1, (sz as u64).max(1)) as u32;
            (w, sz)
        };

        let source: IWICBitmapSource = if dst_w != src_w || dst_h != src_h {
            let scaler: IWICBitmapScaler = wic.CreateBitmapScaler().ok()?;
            let interp = if dst_w < src_w || dst_h < src_h {
                WICBitmapInterpolationModeFant
            } else {
                WICBitmapInterpolationModeHighQualityCubic
            };
            scaler.Initialize(&frame, dst_w, dst_h, interp).ok()?;
            scaler.cast().ok()?
        } else {
            frame.cast().ok()?
        };

        let converter: IWICFormatConverter = wic.CreateFormatConverter().ok()?;
        converter
            .Initialize(
                &source,
                &GUID_WICPixelFormat32bppRGBA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;

        let stride = dst_w * 4;
        let mut decoded = vec![0u8; (stride * dst_h) as usize];
        converter
            .CopyPixels(std::ptr::null(), stride, &mut decoded)
            .ok()?;

        if !decoded.as_chunks::<4>().0.iter().any(|px| px[3] > 0) {
            return None;
        }

        // 若源图非正方形，居中嵌入 sz × sz 透明画布以保证所有图标方框一致
        if dst_w == sz && dst_h == sz {
            return Some((sz, sz, decoded));
        }
        let mut canvas = vec![0u8; (sz * sz * 4) as usize];
        let ox = (sz - dst_w) / 2;
        let oy = (sz - dst_h) / 2;
        for row in 0..dst_h {
            let src_off = (row * dst_w * 4) as usize;
            let dst_off = (((oy + row) * sz + ox) * 4) as usize;
            canvas[dst_off..dst_off + (dst_w * 4) as usize]
                .copy_from_slice(&decoded[src_off..src_off + (dst_w * 4) as usize]);
        }
        Some((sz, sz, canvas))
    }
}

/// 将 32bpp Top-Down BGRA（可能为 PARGB 预乘 Alpha）规范化为直通非预乘 RGBA8
pub fn normalize_bgra_bitmap_to_rgba8(
    mut pixels: Vec<u8>,
    maybe_premultiplied: bool,
) -> Option<Vec<u8>> {
    let any_alpha = pixels.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    if !any_alpha {
        let mut any_rgb = false;
        for px in pixels.as_chunks_mut::<4>().0 {
            if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                px[3] = 255;
                any_rgb = true;
            }
        }
        if !any_rgb {
            return None;
        }
    }

    // Shell 图标工厂对 32bpp 透明位图通常输出 premultiplied alpha (PARGB)：
    // 校验所有半透明像素均满足 R,G,B <= A 后安全反预乘，彻底杜绝浅色背景边缘发灰黑边。
    let is_premul = maybe_premultiplied
        && any_alpha
        && pixels
            .as_chunks::<4>().0.iter()
            .filter(|px| px[3] > 0 && px[3] < 255)
            .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);

    for px in pixels.as_chunks_mut::<4>().0 {
        let b = px[0];
        let g = px[1];
        let r = px[2];
        let a = px[3];
        if is_premul && a > 0 && a < 255 {
            let af = a as u32;
            let half = af / 2;
            px[0] = (((r as u32) * 255 + half) / af).min(255) as u8;
            px[1] = (((g as u32) * 255 + half) / af).min(255) as u8;
            px[2] = (((b as u32) * 255 + half) / af).min(255) as u8;
        } else {
            px[0] = r;
            px[1] = g;
            px[2] = b;
        }
    }
    Some(pixels)
}

/// 将任意 GDI `HBITMAP` 安全提取为直通 RGBA8（严格不泄漏 DC / HBITMAP）
pub fn hbitmap_to_rgba8(hbmp: HBITMAP, maybe_premultiplied: bool) -> Option<(u32, u32, Vec<u8>)> {
    if hbmp.is_invalid() {
        return None;
    }
    unsafe {
        let mut bm = BITMAP::default();
        if GetObjectW(
            hbmp.into(),
            size_of::<BITMAP>() as i32,
            Some(&mut bm as *mut BITMAP as *mut c_void),
        ) == 0
        {
            return None;
        }
        let w = bm.bmWidth.unsigned_abs();
        let h = bm.bmHeight.unsigned_abs();
        if w == 0 || h == 0 || w > 512 || h > 512 {
            return None;
        }

        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            hdc,
            hbmp,
            0,
            h,
            Some(pixels.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(hdc);
        if lines != h as i32 {
            return None;
        }

        let rgba = normalize_bgra_bitmap_to_rgba8(pixels, maybe_premultiplied)?;
        Some((w, h, rgba))
    }
}

/// 仅查询目标窗口自身显式提供的 HICON（WM_GETICON / GCLP_HICON），不调用普通 Shell 路径解析兜底
/// 对于 Packaged 应用，自动忽略系统默认的通用白框 `IDI_APPLICATION`，交由后续包资产通道渲染真实图标
fn get_direct_window_hicon_only(
    hwnd: HWND,
    large: bool,
    ignore_generic_class_icon: bool,
) -> Option<SafeIcon> {
    if hwnd.0.is_null() || is_hung_window(hwnd) {
        return None;
    }

    let try_msg = |icon_type: usize| -> Result<Option<HICON>, ()> {
        let mut res: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(icon_type),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                WM_GETICON_FAST_TIMEOUT_MS,
                Some(&mut res),
            )
        };
        if ok == LRESULT(0) {
            // 超时或拒绝访问时立即短路，绝不连续卡满 3 次 SendMessageTimeoutW
            Err(())
        } else if res != 0 {
            Ok(Some(HICON(res as *mut c_void)))
        } else {
            Ok(None)
        }
    };

    let order = if large {
        [ICON_BIG as usize, ICON_SMALL2 as usize, ICON_SMALL as usize]
    } else {
        [ICON_SMALL2 as usize, ICON_SMALL as usize, ICON_BIG as usize]
    };

    for kind in order {
        match try_msg(kind) {
            Ok(Some(h)) => return Some(SafeIcon::borrowed(h)),
            Ok(None) => continue,
            Err(()) => break,
        }
    }

    unsafe {
        let default_app_icon = if ignore_generic_class_icon {
            LoadIconW(None, IDI_APPLICATION).ok()
        } else {
            None
        };
        let is_generic = |h: HICON| default_app_icon.map(|d| d == h).unwrap_or(false);

        let primary_cls = if large { GCLP_HICON } else { GCLP_HICONSM };
        let secondary_cls = if large { GCLP_HICONSM } else { GCLP_HICON };
        let h1 = GetClassLongPtrW(hwnd, primary_cls);
        if h1 != 0 {
            let ico = HICON(h1 as *mut c_void);
            if !is_generic(ico) {
                return Some(SafeIcon::borrowed(ico));
            }
        }
        let h2 = GetClassLongPtrW(hwnd, secondary_cls);
        if h2 != 0 {
            let ico = HICON(h2 as *mut c_void);
            if !is_generic(ico) {
                return Some(SafeIcon::borrowed(ico));
            }
        }
    }
    None
}

/// Tier 4a：从可执行文件内嵌 PE 资源按精确物理分辨率抽取高清图标（避免高 DPI 下 SHGFI_LARGEICON 固定 32px 发虚）
fn extract_exe_private_hicon(exe_path: &str, target_px: u32) -> Option<SafeIcon> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let wide = to_wide(trimmed);
    if wide.len() > 260 {
        return None;
    }
    let mut path_buf = [0u16; 260];
    path_buf[..wide.len()].copy_from_slice(&wide);
    let sz = target_px.clamp(16, 128) as i32;
    let mut icons = [HICON::default(); 1];
    let mut ids = [0u32; 1];
    let count = unsafe {
        PrivateExtractIconsW(
            &path_buf,
            0,
            sz,
            sz,
            Some(&mut icons),
            Some(ids.as_mut_ptr()),
            0,
        )
    };
    if count > 0 && count != u32::MAX && !icons[0].is_invalid() {
        Some(SafeIcon::owned(icons[0]))
    } else {
        None
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 统一对外入口：RGBA8 / HICON / PNG Data URL 三形态单一事实源
// ─────────────────────────────────────────────────────────────────────────────

/// 纯内核零阻塞首帧图标快路径：仅读取窗口类缓存 `GCLP_HICON/HICONSM` 并光栅化，
/// 0 次 `SendMessageTimeoutW`、0 次 COM、0 次磁盘 I/O、0 次外部进程拉起，专供 Alt+Tab 首帧瞬出。
pub fn extract_window_icon_fast_nonblocking_rgba8(
    hwnd: HWND,
    target_px: u32,
    ignore_generic_class_icon: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    if hwnd.0.is_null() {
        return None;
    }
    let sz = target_px.clamp(16, 128);
    unsafe {
        let default_app_icon = if ignore_generic_class_icon {
            LoadIconW(None, IDI_APPLICATION).ok()
        } else {
            None
        };
        let is_generic = |h: HICON| default_app_icon.map(|d| d == h).unwrap_or(false);
        for idx in [GCLP_HICON, GCLP_HICONSM] {
            let h = GetClassLongPtrW(hwnd, idx);
            if h != 0 {
                let ico = HICON(h as *mut c_void);
                if !is_generic(ico)
                    && let Some(rgba) = hicon_to_rgba8(ico, sz)
                {
                    return Some(rgba);
                }
            }
        }
    }
    None
}

/// 统一全形态应用图标提取引擎（输出直通 RGBA8）
///
/// * `dark_theme`: 宿主 UI 当前深浅主题（浅色 UI 优先 `altform-lightunplated`，深色 UI 优先 `altform-unplated`）
pub fn extract_window_icon_rgba8_themed(
    hwnd: HWND,
    exe_path: &str,
    aumid_hint: &str,
    target_px: u32,
    dark_theme: bool,
) -> Option<(u32, u32, Vec<u8>)> {
    let sz = target_px.clamp(16, 128);
    let identity = inspect_package_identity(hwnd, exe_path, aumid_hint);

    // Tier 1：非 UWP 外框窗优先采用窗口自身显式提供的动态图标（如 Chrome 多用户角标、VS Code 等）
    if !identity.is_uwp_frame
        && let Some(ico) = get_direct_window_hicon_only(hwnd, true, identity.is_packaged())
            && let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }

    // Tier 2：Packaged / UWP / MSIX 应用优先解析 AppxManifest.xml + 透明未镀底高清 PNG
    if let Some(pkg_root) = identity.package_root.as_deref()
        && let Some(asset_path) =
            resolve_package_best_icon_file(pkg_root, &identity.app_id, exe_path, sz, dark_theme)
            && let Some(rgba) = load_image_file_to_rgba8(&asset_path, sz) {
                return Some(rgba);
            }

    // Tier 3：委托外置 Worker 进程提取 AppsFolder 原生图标（自动解析 ms-resource: 与 PWA）
    if !identity.aumid.is_empty()
        && let Some(rgba) = extract_shell_apps_folder_image_rgba8(&identity.aumid, sz) {
            return Some(rgba);
        }

    // Tier 4：传统 Win32 EXE PE 内嵌高清图标 -> 文件属性级 Shell 图标兜底
    if !exe_path.trim().is_empty() {
        if let Some(ico) = extract_exe_private_hicon(exe_path, sz)
            && let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        if let Some(ico) = get_exe_shell_icon(exe_path, true)
            && let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
    }

    // 极端回退：若 UWP 外框上述全未命中，最后再尝试外框自身 HICON
    if identity.is_uwp_frame
        && let Some(ico) = get_direct_window_hicon_only(hwnd, true, false)
            && let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }

    None
}

/// 将直通 RGBA8 缓冲区转换为原生 32bpp 透明 Win32 `HICON`（供最小化到系统托盘使用，零 GDI 泄漏）
pub fn rgba8_to_owned_hicon(width: u32, height: u32, rgba: &[u8]) -> Option<SafeIcon> {
    if width == 0
        || height == 0
        || width > 256
        || height > 256
        || rgba.len() != (width as usize) * (height as usize) * 4
    {
        return None;
    }

    unsafe {
        let hdc = CreateCompatibleDC(None);
        if hdc.is_invalid() {
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits_ptr: *mut c_void = std::ptr::null_mut();
        let color_bmp = match CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0) {
            Ok(b) if !b.is_invalid() && !bits_ptr.is_null() => b,
            _ => {
                let _ = DeleteDC(hdc);
                return None;
            }
        };
        let _color_guard = OwnedBitmap(color_bmp);

        // 将 RGBA 写入 32bpp BGRA DIB 缓冲
        let dst = std::slice::from_raw_parts_mut(bits_ptr.cast::<u8>(), rgba.len());
        for (src_px, dst_px) in rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            dst_px[0] = src_px[2]; // B
            dst_px[1] = src_px[1]; // G
            dst_px[2] = src_px[0]; // R
            dst_px[3] = src_px[3]; // A
        }

        let _ = DeleteDC(hdc);

        // 配合全 0 单色 mask 位图创建标准透明 HICON
        let mask_bmp = CreateBitmap(width as i32, height as i32, 1, 1, None);
        if mask_bmp.is_invalid() {
            return None;
        }
        let _mask_guard = OwnedBitmap(mask_bmp);

        let info = ICONINFO {
            fIcon: TRUE,
            xHotspot: 0,
            yHotspot: 0,
            hbmMask: mask_bmp,
            hbmColor: color_bmp,
        };
        let hicon = CreateIconIndirect(&info).ok()?;
        if hicon.is_invalid() {
            None
        } else {
            Some(SafeIcon::owned(hicon))
        }
    }
}

/// 获取任意窗口（含 UWP / MSIX / Win32）的原生 `SafeIcon`（供系统托盘最小化等 Win32 场景使用）
pub fn get_window_safe_icon_unified(hwnd: HWND, exe_path: &str, large: bool) -> Option<SafeIcon> {
    let target_px = if large { 48 } else { 32 };
    let identity = inspect_package_identity(hwnd, exe_path, "");

    if !identity.is_uwp_frame
        && let Some(ico) = get_direct_window_hicon_only(hwnd, large, identity.is_packaged()) {
            return Some(ico);
        }

    if identity.is_packaged() {
        let dark_taskbar = is_system_dark_mode();
        if let Some((w, h, rgba)) =
            extract_window_icon_rgba8_themed(hwnd, exe_path, &identity.aumid, target_px, dark_taskbar)
            && let Some(ico) = rgba8_to_owned_hicon(w, h, &rgba) {
                return Some(ico);
            }
    }

    extract_exe_private_hicon(exe_path, target_px).or_else(|| get_exe_shell_icon(exe_path, large))
}

/// 将直通 RGBA8 像素无损编码为 `data:image/png;base64,...`（供工作区微缩舞台使用）
pub fn rgba8_to_png_data_url(width: u32, height: u32, rgba: &[u8]) -> Option<String> {
    if width == 0
        || height == 0
        || width > 256
        || height > 256
        || rgba.len() != (width as usize) * (height as usize) * 4
    {
        return None;
    }

    let mut bgra = Vec::with_capacity(rgba.len());
    for px in rgba.as_chunks::<4>().0 {
        bgra.push(px[2]);
        bgra.push(px[1]);
        bgra.push(px[0]);
        bgra.push(px[3]);
    }
    let stride = width * 4;

    unsafe {
        let _com = ComScope::ensure();
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = CreateStreamOnHGlobal(
            windows::Win32::Foundation::HGLOBAL(std::ptr::null_mut()),
            true,
        )
        .ok()?;
        let encoder: IWICBitmapEncoder = wic
            .CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())
            .ok()?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache).ok()?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut()).ok()?;
        let frame = frame?;
        frame.Initialize(None).ok()?;
        frame.SetSize(width, height).ok()?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut fmt).ok()?;
        frame.WritePixels(height, stride, &bgra).ok()?;
        frame.Commit().ok()?;
        encoder.Commit().ok()?;

        let mut stat = STATSTG::default();
        stream.Stat(&mut stat, STATFLAG_NONAME).ok()?;
        let len = (stat.cbSize as usize).min(64 * 1024);
        if len == 0 {
            return None;
        }
        let hglobal = GetHGlobalFromStream(&stream).ok()?;
        let non_null = std::ptr::NonNull::new(GlobalLock(hglobal).cast::<u8>())?;
        let bytes = std::slice::from_raw_parts(non_null.as_ptr(), len).to_vec();
        let _ = GlobalUnlock(hglobal);

        Some(format!("data:image/png;base64,{}", encode_base64(&bytes)))
    }
}

/// 抽取指定窗口的高清 PNG Data URL（统一走全形态 UWP/MSIX/Win32 引擎）
pub fn extract_window_icon_png_data_url_themed(
    hwnd: HWND,
    exe_path: &str,
    aumid_hint: &str,
    target_px: u32,
    dark_theme: bool,
) -> Option<String> {
    let (w, h, rgba) =
        extract_window_icon_rgba8_themed(hwnd, exe_path, aumid_hint, target_px, dark_theme)?;
    rgba8_to_png_data_url(w, h, &rgba)
}
