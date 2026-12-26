// ─────────────────────────────────────────────────────────────────────────────
// core/app_icon.rs — 世界级 Windows 10/11 全形态应用图标提取引擎 (SSOT)
//
// 覆盖 Windows 桌面全部应用形态（零应用名硬编码）：
//   1. UWP / AppContainer (ApplicationFrameWindow + CoreWindow：时钟、计算器、设置、照片、商店等)
//   2. MSIX / WinUI 3 / Packaged Win32 (新版记事本、画图、Windows 终端、截图工具、Store 应用等)
//   3. PWA / Edge-Chrome Web App / 间接资源应用 (ms-resource: / shell:AppsFolder)
//   4. 传统 Win32 / Electron / Qt / WPF 桌面应用（含多 Profile 动态窗口图标）
//
// 多级提取优先级：
//   Tier 1: 非 UWP 外框的窗口级实时 HICON (WM_GETICON / GCLP_HICON，过滤默认 IDI_APPLICATION)
//   Tier 2: Packaged App 的 AppxManifest.xml + MRT 透明未镀底 (altform-lightunplated /
//           altform-unplated) 主题/DPI 自适应资产优选 + WIC 硬件级高清解码缩放
//   Tier 3: Windows Shell 官方权威通道 IShellItemImageFactory(shell:AppsFolder\{AUMID})
//           (SIIGBF_ICONONLY 优先 + PARGB 反预乘 Alpha，兼容 ms-resource: 与 PWA)
//           及传统 IExtractIconW 兜底
//   Tier 4: 传统 Win32 EXE 高清图标 PrivateExtractIconsW(target_px) -> SHGetFileInfoW
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::win_utils::{
    encode_base64, find_uwp_core_window, from_wide_nul, get_exe_shell_icon, get_window_class_name,
    hicon_to_rgba8, is_hung_window, is_system_dark_mode, is_uwp_frame_class, to_wide, SafeIcon,
};
use crate::core::constants::FOREIGN_SEND_TIMEOUT_MS;
use std::ffi::c_void;
use std::mem::size_of;
use std::path::{Path, PathBuf};
use windows::core::{Interface, BSTR, PCWSTR};
use windows::Win32::Foundation::{
    CloseHandle, GENERIC_READ, HANDLE, HWND, LPARAM, LRESULT, PROPERTYKEY, SIZE, TRUE, WPARAM,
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
use windows::Win32::UI::Shell::{
    BHID_SFUIObject, IExtractIconW, IShellItem, IShellItemImageFactory,
    SHCreateItemFromParsingName, SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateIconIndirect, DestroyIcon, GetClassLongPtrW, GetWindowThreadProcessId, LoadIconW,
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

/// 窗口归属的 Packaged / UWP 身份元数据
#[derive(Debug, Clone, Default)]
pub struct PackageAppIdentity {
    pub is_uwp_frame: bool,
    pub aumid: String,
    pub app_id: String,
    pub package_full_name: String,
    pub package_root: Option<PathBuf>,
}

impl PackageAppIdentity {
    pub fn is_packaged(&self) -> bool {
        self.is_uwp_frame
            || !self.aumid.is_empty()
            || !self.package_full_name.is_empty()
            || self.package_root.is_some()
    }
}

/// 根据显示器 DPI 计算 QuickSwitch 列表 28dp 槽位对应的物理像素尺寸（清晰对齐常见 MRT targetsize）
pub fn compute_icon_target_px_for_dpi(dpi: u32) -> u32 {
    let scale = (dpi.max(96) as f32) / 96.0;
    let raw = (28.0 * scale).round() as u32;
    if raw <= 32 {
        32
    } else if raw <= 40 {
        40
    } else if raw <= 48 {
        48
    } else if raw <= 64 {
        64
    } else {
        80
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 1. 内核级 AUMID / PackageFullName / PackagePath 动态探测（x64 & ARM64 通用）
// ─────────────────────────────────────────────────────────────────────────────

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
pub fn find_package_root_from_exe_path(exe_path: &str) -> Option<PathBuf> {
    let trimmed = exe_path.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut dir = Path::new(trimmed).parent()?;
    for _ in 0..3 {
        if dir.join("AppxManifest.xml").is_file() {
            return Some(dir.to_path_buf());
        }
        dir = dir.parent()?;
    }
    None
}

/// 解析窗口最权威的 `System.AppUserModel.ID`（窗口 PropertyStore + UWP CoreWindow/本进程内核 Token 双通道）
pub fn resolve_window_aumid(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    if let Some(aumid) = query_window_property_store_aumid(hwnd) {
        return Some(aumid);
    }
    let class_name = get_window_class_name(hwnd);
    if is_uwp_frame_class(&class_name) {
        if let Some((core_hwnd, core_pid, _)) = find_uwp_core_window(hwnd) {
            if let Some(aumid) = query_process_aumid(core_pid) {
                return Some(aumid);
            }
            if let Some(aumid) = query_window_property_store_aumid(core_hwnd) {
                return Some(aumid);
            }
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
    if aumid.is_empty() && app_pid > 4 {
        if let Some(proc_aumid) = query_process_aumid(app_pid) {
            aumid = proc_aumid;
        }
    }
    if aumid.is_empty() && !hwnd.0.is_null() {
        if let Some(prop_aumid) = query_window_property_store_aumid(hwnd) {
            aumid = prop_aumid;
        }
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

pub fn extract_app_id_from_aumid(aumid: &str) -> Option<String> {
    let (_, app_id) = aumid.trim().split_once('!')?;
    let clean = app_id.trim();
    if clean.is_empty() {
        None
    } else {
        Some(clean.to_string())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. AppxManifest.xml 零依赖解析与 MRT 未镀底图标智能优选引擎（纯逻辑可单测）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ManifestAppEntry {
    pub id: String,
    pub executable: String,
    pub square44_logo: String,
    pub square150_logo: String,
    pub legacy_logo: String,
}

/// 剥离 XML 注释，防止注释中的示例标签干扰解析
fn strip_xml_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// 从单个 XML 开始标签片段（不含 `<` 与 `>`）解析所有属性键值对（支持单/双引号与常见实体转义）
fn parse_xml_tag_attributes(tag_body: &str) -> Vec<(String, String)> {
    let bytes = tag_body.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    // 跳过标签名
    while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
        i += 1;
    }

    let mut attrs = Vec::new();
    while i < len {
        while i < len && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let raw_name = &tag_body[name_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1; // skip '='
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        i += 1;
        let val_start = i;
        while i < len && bytes[i] != quote {
            i += 1;
        }
        let raw_val = &tag_body[val_start..i];
        if i < len {
            i += 1;
        }

        // 取去除命名空间前缀后的本地属性名
        let local_name = raw_name.rsplit(':').next().unwrap_or(raw_name).trim();
        let unescaped = raw_val
            .replace("&amp;", "&")
            .replace("&quot;", "\"")
            .replace("&apos;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">");
        attrs.push((local_name.to_string(), unescaped));
    }
    attrs
}

fn find_attr_ci(attrs: &[(String, String)], key: &str) -> String {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default()
}

/// 迭代解析全部 XML 标签，提取 `<Application>` 条目及其 `<*:VisualElements>` 与包级 `<Properties><Logo>`
pub fn parse_appx_manifest_logos(xml_raw: &str) -> (Vec<ManifestAppEntry>, Option<String>) {
    let cleaned = strip_xml_comments(xml_raw);
    let bytes = cleaned.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    let mut entries: Vec<ManifestAppEntry> = Vec::new();
    let mut current_app: Option<ManifestAppEntry> = None;
    let mut in_properties = false;
    let mut in_properties_logo = false;
    let mut properties_logo: Option<String> = None;
    let mut text_start = 0usize;

    while i < len {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }

        if in_properties_logo && i > text_start {
            let txt = cleaned[text_start..i].trim();
            if !txt.is_empty() && properties_logo.is_none() {
                properties_logo = Some(txt.to_string());
            }
        }

        // 找到闭合 '>'（跳过引号内部的 '>'）
        let tag_start = i + 1;
        let mut j = tag_start;
        let mut quote: Option<u8> = None;
        while j < len {
            let b = bytes[j];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'>' {
                break;
            }
            j += 1;
        }
        if j >= len {
            break;
        }
        let tag_body = cleaned[tag_start..j].trim();
        i = j + 1;
        text_start = i;

        if tag_body.is_empty() || tag_body.starts_with('?') || tag_body.starts_with('!') {
            continue;
        }

        let is_closing = tag_body.starts_with('/');
        let is_self_closing = !is_closing && tag_body.ends_with('/');
        let name_slice = tag_body
            .trim_start_matches('/')
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("");
        let local_tag = name_slice.rsplit(':').next().unwrap_or(name_slice);

        if is_closing {
            if local_tag.eq_ignore_ascii_case("Application") {
                if let Some(app) = current_app.take() {
                    entries.push(app);
                }
            } else if local_tag.eq_ignore_ascii_case("Properties") {
                in_properties = false;
                in_properties_logo = false;
            } else if local_tag.eq_ignore_ascii_case("Logo") {
                in_properties_logo = false;
            }
            continue;
        }

        if local_tag.eq_ignore_ascii_case("Properties") {
            in_properties = !is_self_closing;
        } else if in_properties && local_tag.eq_ignore_ascii_case("Logo") && !is_self_closing {
            in_properties_logo = true;
        } else if local_tag.eq_ignore_ascii_case("Application") {
            let attrs = parse_xml_tag_attributes(tag_body);
            let app = ManifestAppEntry {
                id: find_attr_ci(&attrs, "Id"),
                executable: find_attr_ci(&attrs, "Executable"),
                ..Default::default()
            };
            if is_self_closing {
                entries.push(app);
            } else {
                current_app = Some(app);
            }
        } else if local_tag.eq_ignore_ascii_case("VisualElements") {
            if let Some(app) = current_app.as_mut() {
                let attrs = parse_xml_tag_attributes(tag_body);
                let sq44 = find_attr_ci(&attrs, "Square44x44Logo");
                let sq150 = find_attr_ci(&attrs, "Square150x150Logo");
                let logo = find_attr_ci(&attrs, "Logo");
                let sq30 = find_attr_ci(&attrs, "Square30x30Logo");
                if !sq44.is_empty() {
                    app.square44_logo = sq44;
                }
                if !sq150.is_empty() {
                    app.square150_logo = sq150;
                }
                if !logo.is_empty() {
                    app.legacy_logo = logo;
                } else if app.legacy_logo.is_empty() && !sq30.is_empty() {
                    app.legacy_logo = sq30;
                }
            }
        }
    }

    if let Some(app) = current_app.take() {
        entries.push(app);
    }
    (entries, properties_logo)
}

/// 按 `app_id` -> `exe_path` 文件名 -> 首项 的优先级从 `AppxManifest.xml` 提取有序 Logo 相对路径候选
pub fn select_manifest_logo_candidates(
    xml_raw: &str,
    app_id: &str,
    exe_path: &str,
) -> Vec<String> {
    let (entries, prop_logo) = parse_appx_manifest_logos(xml_raw);
    let clean_app_id = app_id.trim();
    let exe_file_name = Path::new(exe_path.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");

    let matched = if !clean_app_id.is_empty() {
        entries
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(clean_app_id))
    } else {
        None
    }
    .or_else(|| {
        if !exe_file_name.is_empty() {
            entries.iter().find(|e| {
                Path::new(&e.executable)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|f| f.eq_ignore_ascii_case(exe_file_name))
                    .unwrap_or(false)
            })
        } else {
            None
        }
    })
    .or_else(|| {
        entries.iter().find(|e| {
            !e.square44_logo.is_empty() || !e.square150_logo.is_empty() || !e.legacy_logo.is_empty()
        })
    });

    let mut out = Vec::new();
    let mut push_unique = |val: &str| {
        let trimmed = val.trim();
        if trimmed.is_empty() {
            return;
        }
        // `ms-resource:` 为间接 PRI 资源引用，需交由 Tier 3 Shell MRT 解析
        if trimmed.to_ascii_lowercase().starts_with("ms-resource:") {
            return;
        }
        if !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    };

    if let Some(app) = matched {
        push_unique(&app.square44_logo);
        push_unique(&app.legacy_logo);
        push_unique(&app.square150_logo);
    }
    if let Some(logo) = prop_logo {
        push_unique(&logo);
    }
    out
}

#[derive(Debug, Default)]
struct MrtQualifiers {
    target_size: Option<u32>,
    scale: Option<u32>,
    is_light_unplated: bool,
    is_unplated: bool,
    is_colorful: bool,
    theme_light: bool,
    theme_dark: bool,
    is_high_contrast: bool,
}

fn parse_mrt_qualifiers(qualifier_part: &str) -> MrtQualifiers {
    let mut q = MrtQualifiers::default();
    let lower = qualifier_part.to_ascii_lowercase();
    for token in lower.split(|c: char| c == '.' || c == '_' || c == '/' || c == '\\') {
        if token.is_empty() {
            continue;
        }
        if let Some(n) = token.strip_prefix("targetsize-") {
            if let Ok(v) = n.parse::<u32>() {
                q.target_size = Some(v);
            }
        } else if let Some(n) = token.strip_prefix("scale-") {
            if let Ok(v) = n.parse::<u32>() {
                q.scale = Some(v);
            }
        } else if token == "altform-lightunplated" {
            q.is_light_unplated = true;
            q.is_unplated = true;
        } else if token == "altform-unplated" || token == "unplated" {
            q.is_unplated = true;
        } else if token == "altform-colorful" {
            q.is_colorful = true;
        } else if token == "theme-light" {
            q.theme_light = true;
        } else if token == "theme-dark" {
            q.theme_dark = true;
        } else if token == "contrast-black"
            || token == "contrast-white"
            || token == "contrast-high"
        {
            q.is_high_contrast = true;
        }
    }
    q
}

/// 对同一基础 Logo 名下的 MRT 候选文件名进行严格打分，返回最优文件名（纯函数，100% 可单测）
///
/// 排序权重优先级：
///   1. 排除高对比度黑白线框（`contrast-black` / `contrast-white`），杜绝正常主题误出黑白图
///   2. 强优先透明未镀底（浅色背景：`altform-lightunplated` > `altform-unplated`；
///      深色背景：`altform-unplated` > `altform-lightunplated`），1:1 复刻 Windows 11 任务栏
///   3. 主题匹配（`theme-light` / `theme-dark`）
///   4. 像素尺寸精准贴近 `target_px`（优先 `>= target_px` 最小者，次之 `< target_px` 最大者）
pub fn select_best_mrt_candidate_name<'a>(
    base_stem: &str,
    candidates: &'a [String],
    target_px: u32,
    dark_theme: bool,
) -> Option<&'a str> {
    let base_lower = base_stem.to_ascii_lowercase();
    let target = target_px.clamp(16, 256) as i32;

    let mut best: Option<(i64, &'a str)> = None;

    for cand in candidates {
        let p = Path::new(cand);
        let Some(ext) = p.extension().and_then(|s| s.to_str()) else {
            continue;
        };
        if !matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "ico" | "jpg" | "jpeg" | "bmp"
        ) {
            continue;
        }
        let Some(file_stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let stem_lower = file_stem.to_ascii_lowercase();

        // 严格匹配 `base` 或 `base.<qualifiers>` / `base_<qualifiers>`，杜绝 `Logo` 误配 `LogoWide`
        let qualifier_str = if stem_lower == base_lower {
            ""
        } else if let Some(rest) = stem_lower.strip_prefix(&base_lower) {
            if rest.starts_with('.') || rest.starts_with('_') {
                &rest[1..]
            } else {
                continue;
            }
        } else {
            continue;
        };

        let q = parse_mrt_qualifiers(qualifier_str);
        let mut score: i64 = 0;

        // 1. 强力过滤高对比度黑白图标（仅在完全没有正常彩色图标时才会兜底选中）
        if q.is_high_contrast {
            score -= 10_000_000;
        }

        // 2. 透明未镀底（Unplated）最高优先级，避免 Win10 磁贴纯色背景块
        if dark_theme {
            if q.is_unplated && !q.is_light_unplated {
                score += 500_000;
            } else if q.is_light_unplated {
                score += 360_000;
            } else if q.is_colorful {
                score += 240_000;
            }
        } else if q.is_light_unplated {
            score += 500_000;
        } else if q.is_unplated {
            score += 420_000;
        } else if q.is_colorful {
            score += 260_000;
        }

        // 3. 显式主题限定符加分
        if dark_theme {
            if q.theme_dark {
                score += 80_000;
            } else if q.theme_light {
                score -= 20_000;
            }
        } else if q.theme_light {
            score += 80_000;
        } else if q.theme_dark {
            score -= 20_000;
        }

        // 4. 分辨率贴近度打分（targetsize 优先于 scale，优先 >= target 且差值最小）
        if let Some(ts) = q.target_size {
            score += 50_000;
            let diff = ts as i32 - target;
            if diff == 0 {
                score += 40_000;
            } else if diff > 0 {
                // 向下高质量缩小极其清晰；偏好离目标最近的大图（如 48->48, 40->48, 56->60/64）
                score += 35_000 - (diff.min(256) as i64) * 60;
            } else {
                // 低于目标分辨率会有轻微放大惩罚
                score += 18_000 + (diff.max(-256) as i64) * 350;
            }
        } else if let Some(sc) = q.scale {
            let approx_px = ((44 * sc) / 100) as i32;
            let diff = approx_px - target;
            if diff >= 0 {
                score += 22_000 - (diff.min(256) as i64) * 50;
            } else {
                score += 10_000 + (diff.max(-256) as i64) * 300;
            }
        } else {
            // 无限定符基础文件（如 Square44x44Logo.png）作为中立兜底
            score += 5_000;
        }

        // PNG 优先于 JPG/BMP（保证真 Alpha 透明通道）
        if ext.eq_ignore_ascii_case("png") {
            score += 1_000;
        }

        match best {
            Some((best_score, _)) if score <= best_score => {}
            _ => best = Some((score, cand.as_str())),
        }
    }

    best.map(|(_, name)| name)
}

/// 从指定包根目录和 `AppxManifest.xml` 解析出最匹配的未镀底高清 PNG 资产路径
pub fn resolve_package_best_icon_file(
    package_root: &Path,
    app_id: &str,
    exe_path: &str,
    target_px: u32,
    dark_theme: bool,
) -> Option<PathBuf> {
    let manifest_path = package_root.join("AppxManifest.xml");
    let xml = std::fs::read_to_string(&manifest_path).ok()?;
    let logo_rel_candidates = select_manifest_logo_candidates(&xml, app_id, exe_path);

    for rel in logo_rel_candidates {
        let normalized = rel.replace('/', "\\");
        let rel_path = Path::new(&normalized);
        let parent_rel = rel_path.parent().unwrap_or_else(|| Path::new(""));
        let Some(base_stem) = rel_path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };

        let search_dir = if parent_rel.as_os_str().is_empty() {
            package_root.to_path_buf()
        } else {
            package_root.join(parent_rel)
        };

        if let Ok(read_dir) = std::fs::read_dir(&search_dir) {
            let mut file_names = Vec::new();
            for entry in read_dir.flatten() {
                if let Ok(ft) = entry.file_type() {
                    if ft.is_file() {
                        if let Some(name) = entry.file_name().to_str() {
                            file_names.push(name.to_string());
                        }
                    }
                }
            }
            if let Some(best_name) =
                select_best_mrt_candidate_name(base_stem, &file_names, target_px, dark_theme)
            {
                let full = search_dir.join(best_name);
                if full.is_file() {
                    return Some(full);
                }
            }
        }

        // 若目录枚举未命中，尝试直连原始声明路径（如部分包直接放精准文件）
        let exact = package_root.join(rel_path);
        if exact.is_file() {
            return Some(exact);
        }
    }
    None
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. WIC 原生高清解码缩放 + IShellItemImageFactory 权威位图提取（零第三方依赖）
// ─────────────────────────────────────────────────────────────────────────────

/// 通过 Windows 原生 WIC 将 PNG/ICO/BMP 高质量解码并缩放到 `target_px × target_px` 非预乘 RGBA8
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

        if !decoded.chunks_exact(4).any(|px| px[3] > 0) {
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
fn normalize_bgra_bitmap_to_rgba8(mut pixels: Vec<u8>, maybe_premultiplied: bool) -> Option<Vec<u8>> {
    let any_alpha = pixels.chunks_exact(4).any(|px| px[3] != 0);
    if !any_alpha {
        let mut any_rgb = false;
        for px in pixels.chunks_exact_mut(4) {
            if px[0] != 0 || px[1] != 0 || px[2] != 0 {
                px[3] = 255;
                any_rgb = true;
            }
        }
        if !any_rgb {
            return None;
        }
    }

    // IShellItemImageFactory 对 32bpp 透明位图通常输出 premultiplied alpha (PARGB)：
    // 校验所有半透明像素均满足 R,G,B <= A 后安全反预乘，彻底杜绝浅色背景边缘发灰黑边。
    let is_premul = maybe_premultiplied
        && any_alpha
        && pixels
            .chunks_exact(4)
            .filter(|px| px[3] > 0 && px[3] < 255)
            .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3]);

    for px in pixels.chunks_exact_mut(4) {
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
fn hbitmap_to_rgba8(hbmp: HBITMAP, maybe_premultiplied: bool) -> Option<(u32, u32, Vec<u8>)> {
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

/// Tier 3：通过 Windows Shell 官方 `IShellItemImageFactory` 从 `shell:AppsFolder\{AUMID}` 提取原生图标
pub fn extract_shell_apps_folder_image_rgba8(
    aumid: &str,
    target_px: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let clean = aumid.trim();
    if clean.is_empty() || clean.contains('\0') {
        return None;
    }
    let sz = target_px.clamp(16, 128) as i32;
    let wide = to_wide(&format!("shell:AppsFolder\\{clean}"));

    unsafe {
        let _com = ComScope::ensure();
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
        let factory: IShellItemImageFactory = item.cast().ok()?;

        let size = SIZE { cx: sz, cy: sz };
        let hbmp = factory
            .GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK)
            .or_else(|_| factory.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK))
            .ok()?;
        let owned = OwnedBitmap(hbmp);
        hbitmap_to_rgba8(owned.0, true)
    }
}

/// Tier 3b 兜底：通过传统 `IExtractIconW` 从 `shell:AppsFolder\{AUMID}` 提取 HICON
pub fn extract_uwp_shell_hicon_legacy(aumid: &str, target_px: u32) -> Option<SafeIcon> {
    let clean = aumid.trim();
    if clean.is_empty() || clean.contains('\0') {
        return None;
    }
    let sz = target_px.clamp(16, 64);
    let path = to_wide(&format!("shell:AppsFolder\\{clean}"));
    unsafe {
        let _com = ComScope::ensure();
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(path.as_ptr()), None).ok()?;
        let extractor: IExtractIconW = item.BindToHandler(None, &BHID_SFUIObject).ok()?;
        let mut location = vec![0u16; 1024];
        let mut index = 0i32;
        let mut flags = 0u32;
        extractor
            .GetIconLocation(0, &mut location, &mut index, &mut flags)
            .ok()?;
        let mut icon = HICON::default();
        let res = extractor.Extract(
            PCWSTR(location.as_ptr()),
            index as u32,
            Some(&mut icon),
            None,
            sz,
        );
        if res.is_ok() && !icon.is_invalid() {
            Some(SafeIcon::owned(icon))
        } else {
            if !icon.is_invalid() {
                let _ = DestroyIcon(icon);
            }
            None
        }
    }
}

/// 仅查询目标窗口自身显式提供的 HICON（WM_GETICON / GCLP_HICON），绝不调用 SHGetFileInfoW 兜底
/// 对于 Packaged 应用，自动忽略系统默认的通用白框 `IDI_APPLICATION`，交由后续包资产通道渲染真实图标
fn get_direct_window_hicon_only(
    hwnd: HWND,
    large: bool,
    ignore_generic_class_icon: bool,
) -> Option<SafeIcon> {
    if hwnd.0.is_null() || is_hung_window(hwnd) {
        return None;
    }

    let try_msg = |icon_type: usize| -> Option<HICON> {
        let mut res: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETICON,
                WPARAM(icon_type),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                FOREIGN_SEND_TIMEOUT_MS,
                Some(&mut res),
            )
        };
        if ok != LRESULT(0) && res != 0 {
            Some(HICON(res as *mut c_void))
        } else {
            None
        }
    };

    let order = if large {
        [ICON_BIG as usize, ICON_SMALL2 as usize, ICON_SMALL as usize]
    } else {
        [ICON_SMALL2 as usize, ICON_SMALL as usize, ICON_BIG as usize]
    };

    for kind in order {
        if let Some(h) = try_msg(kind) {
            return Some(SafeIcon::borrowed(h));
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
    if !identity.is_uwp_frame {
        if let Some(ico) = get_direct_window_hicon_only(hwnd, true, identity.is_packaged()) {
            if let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        }
    }

    // Tier 2：Packaged / UWP / MSIX 应用优先解析 AppxManifest.xml + 透明未镀底高清 PNG
    if let Some(pkg_root) = identity.package_root.as_deref() {
        if let Some(asset_path) =
            resolve_package_best_icon_file(pkg_root, &identity.app_id, exe_path, sz, dark_theme)
        {
            if let Some(rgba) = load_image_file_to_rgba8(&asset_path, sz) {
                return Some(rgba);
            }
        }
    }

    // Tier 3：Windows Shell 官方 AppsFolder IShellItemImageFactory（自动解析 ms-resource: 与 PWA）
    if !identity.aumid.is_empty() {
        if let Some(rgba) = extract_shell_apps_folder_image_rgba8(&identity.aumid, sz) {
            return Some(rgba);
        }
        if let Some(ico) = extract_uwp_shell_hicon_legacy(&identity.aumid, sz) {
            if let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        }
    }

    // Tier 4：传统 Win32 EXE PE 内嵌高清图标 -> SHGetFileInfoW 终极兜底
    if !exe_path.trim().is_empty() {
        if let Some(ico) = extract_exe_private_hicon(exe_path, sz) {
            if let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        }
        if let Some(ico) = get_exe_shell_icon(exe_path, true) {
            if let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        }
    }

    // 极端回退：若 UWP 外框上述全未命中，最后再尝试外框自身 HICON
    if identity.is_uwp_frame {
        if let Some(ico) = get_direct_window_hicon_only(hwnd, true, false) {
            if let Some(rgba) = hicon_to_rgba8(ico.hicon, sz) {
                return Some(rgba);
            }
        }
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
        for (src_px, dst_px) in rgba.chunks_exact(4).zip(dst.chunks_exact_mut(4)) {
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

    if !identity.is_uwp_frame {
        if let Some(ico) = get_direct_window_hicon_only(hwnd, large, identity.is_packaged()) {
            return Some(ico);
        }
    }

    if identity.is_packaged() {
        let dark_taskbar = is_system_dark_mode();
        if let Some((w, h, rgba)) =
            extract_window_icon_rgba8_themed(hwnd, exe_path, &identity.aumid, target_px, dark_taskbar)
        {
            if let Some(ico) = rgba8_to_owned_hicon(w, h, &rgba) {
                return Some(ico);
            }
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
    for px in rgba.chunks_exact(4) {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_parser_selects_matching_application_and_ignores_comments_and_ms_resource() {
        let xml = r#"<?xml version="1.0" encoding="utf-8"?>
        <Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"
                 xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10">
          <!-- <Application Id="App" Executable="Fake.exe"><uap:VisualElements Square44x44Logo="Assets\Fake.png"/></Application> -->
          <Properties>
            <Logo>Assets\StoreLogo.png</Logo>
          </Properties>
          <Applications>
            <Application Id="ClockWidgets" Executable="ClockWidgets\ClockWidgets.exe">
              <uap:VisualElements Square44x44Logo="Assets\WidgetLogo.png" />
            </Application>
            <Application Id="App" Executable="Time.exe">
              <uap:VisualElements Square44x44Logo="Assets\AlarmsAppList.png" Square150x150Logo="Assets\AlarmsMedTile.png" />
            </Application>
            <Application Id="Indirect" Executable="Indirect.exe">
              <uap:VisualElements Square44x44Logo="ms-resource:Files/Assets/Logo.png" Square150x150Logo="Assets\Fallback150.png" />
            </Application>
          </Applications>
        </Package>"#;

        let by_id = select_manifest_logo_candidates(xml, "App", "C:\\WindowsApps\\Time.exe");
        assert_eq!(
            by_id,
            vec![
                "Assets\\AlarmsAppList.png",
                "Assets\\AlarmsMedTile.png",
                "Assets\\StoreLogo.png"
            ]
        );

        let by_exe = select_manifest_logo_candidates(xml, "", "C:\\Pkg\\ClockWidgets\\ClockWidgets.exe");
        assert_eq!(
            by_exe,
            vec!["Assets\\WidgetLogo.png", "Assets\\StoreLogo.png"]
        );

        let indirect = select_manifest_logo_candidates(xml, "Indirect", "");
        assert_eq!(
            indirect,
            vec!["Assets\\Fallback150.png", "Assets\\StoreLogo.png"]
        );
    }

    #[test]
    fn mrt_selector_prefers_theme_matched_unplated_exact_size_and_rejects_high_contrast() {
        let files: Vec<String> = [
            "AlarmsAppList.scale-200.png",
            "AlarmsAppList.targetsize-48.png",
            "AlarmsAppList.targetsize-48_contrast-black.png",
            "AlarmsAppList.targetsize-48_altform-unplated_contrast-black.png",
            "AlarmsAppList.targetsize-48_altform-lightunplated_contrast-white.png",
            "AlarmsAppList.targetsize-32_altform-lightunplated.png",
            "AlarmsAppList.targetsize-48_altform-lightunplated.png",
            "AlarmsAppList.targetsize-48_altform-unplated.png",
            "AlarmsAppList.targetsize-64_altform-lightunplated.png",
            "AlarmsAppListWide.targetsize-48_altform-lightunplated.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // 浅色主题 + 48px -> 精准命中 targetsize-48_altform-lightunplated.png（跳过 contrast-black/white）
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 48, false),
            Some("AlarmsAppList.targetsize-48_altform-lightunplated.png")
        );
        // 深色主题 + 48px -> 精准命中 targetsize-48_altform-unplated.png
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 48, true),
            Some("AlarmsAppList.targetsize-48_altform-unplated.png")
        );
        // 浅色主题 + 40px（无精确 40px 时优先向下缩小的 48px 而非放大 32px）
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &files, 40, false),
            Some("AlarmsAppList.targetsize-48_altform-lightunplated.png")
        );
        // 严禁把前缀撞车的 AlarmsAppListWide 误判为 AlarmsAppList
        let prefix_trap = vec![
            "AlarmsAppListWide.targetsize-48_altform-lightunplated.png".to_string(),
            "AlarmsAppList.scale-200.png".to_string(),
        ];
        assert_eq!(
            select_best_mrt_candidate_name("AlarmsAppList", &prefix_trap, 48, false),
            Some("AlarmsAppList.scale-200.png")
        );
    }

    #[test]
    fn mrt_selector_falls_back_cleanly_when_only_unplated_exists() {
        let terminal_files: Vec<String> = [
            "Square44x44Logo.scale-100.png",
            "Square44x44Logo.scale-200.png",
            "Square44x44Logo.targetsize-24_altform-unplated.png",
            "Square44x44Logo.targetsize-48_altform-unplated.png",
            "Square44x44Logo.targetsize-48_altform-unplated_contrast-black.png",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();

        // 浅色主题下若包仅提供 altform-unplated，应平滑回退至 altform-unplated 而非退回 plated scale-200
        assert_eq!(
            select_best_mrt_candidate_name("Square44x44Logo", &terminal_files, 48, false),
            Some("Square44x44Logo.targetsize-48_altform-unplated.png")
        );
    }

    #[test]
    fn dpi_icon_size_scales_sharply_for_high_dpi_displays() {
        assert_eq!(compute_icon_target_px_for_dpi(96), 32);
        assert_eq!(compute_icon_target_px_for_dpi(120), 40);
        assert_eq!(compute_icon_target_px_for_dpi(144), 48);
        assert_eq!(compute_icon_target_px_for_dpi(192), 64);
        assert_eq!(compute_icon_target_px_for_dpi(240), 80);
    }

    #[test]
    fn rgba8_roundtrips_to_hicon_and_png_data_url_without_leaks() {
        let mut rgba = vec![0u8; 32 * 32 * 4];
        for y in 4..28 {
            for x in 4..28 {
                let off = (y * 32 + x) * 4;
                rgba[off] = 42;
                rgba[off + 1] = 160;
                rgba[off + 2] = 240;
                rgba[off + 3] = 255;
            }
        }
        let icon = rgba8_to_owned_hicon(32, 32, &rgba).expect("rgba8_to_owned_hicon must succeed");
        assert!(!icon.hicon.is_invalid());
        let data_url =
            rgba8_to_png_data_url(32, 32, &rgba).expect("rgba8_to_png_data_url must succeed");
        assert!(data_url.starts_with("data:image/png;base64,iVBORw0KGgo"));
    }

    #[test]
    fn real_windows_clock_uwp_extracts_transparent_colorful_icon_via_manifest_and_shell() {
        // 实机防回退验收：若本机安装了 Windows 自带「时钟」(Microsoft.WindowsAlarms)，
        // 必须能同时经由 Package Manifest + WIC 与 Shell AppsFolder 提取出高分辨率透明彩色图标，
        // 彻底杜绝白底蓝窗默认通用 EXE 图标回退！
        let windows_apps = Path::new(r"C:\Program Files\WindowsApps");
        let aumid = "Microsoft.WindowsAlarms_8wekyb3d8bbwe!App";

        // 1. 验证 Tier 3 Shell AppsFolder 权威通道
        if let Some((w, h, rgba)) = extract_shell_apps_folder_image_rgba8(aumid, 48) {
            assert!(w >= 32 && h >= 32);
            assert_eq!(rgba.len(), (w * h * 4) as usize);
            assert!(
                rgba.chunks_exact(4).any(|px| px[3] > 200),
                "Shell AppsFolder Clock icon must have opaque foreground pixels"
            );
        }

        // 2. 若能定位到实际时钟包目录，验证 Tier 2 Manifest + 未镀底 PNG 透明背景与彩色内容
        if let Ok(output) = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                "(Get-AppxPackage -Name Microsoft.WindowsAlarms | Select-Object -First 1).InstallLocation",
            ])
            .output()
        {
            let loc = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !loc.is_empty() && Path::new(&loc).starts_with(windows_apps) {
                let pkg_root = PathBuf::from(&loc);
                let exe = pkg_root.join("Time.exe");
                let asset = resolve_package_best_icon_file(
                    &pkg_root,
                    "App",
                    exe.to_str().unwrap_or(""),
                    48,
                    false,
                )
                .expect("Windows Clock AppxManifest must resolve an unplated targetsize PNG");
                let fname = asset
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                assert!(
                    fname.contains("unplated") && !fname.contains("contrast-"),
                    "Clock asset must be normal colorful unplated icon, got: {fname}"
                );
                let (w, h, rgba) =
                    load_image_file_to_rgba8(&asset, 48).expect("WIC must decode Clock PNG");
                assert_eq!((w, h), (48, 48));
                // 透明无镀底校验：顶角全透明且包含显著透明边缘（绝非全不透明实心磁贴方块；
                // Fluent 时钟底座投影可能触及底角半透明 alpha，故校验顶角全透明 + 总透明像素数）
                let top_left_a = rgba[3];
                let top_right_a = rgba[(47 * 4) + 3];
                let transparent_count = rgba.chunks_exact(4).filter(|px| px[3] < 16).count();
                assert!(
                    top_left_a < 16 && top_right_a < 16 && transparent_count > 150,
                    "Unplated Clock icon must have transparent background, got top_alphas=({top_left_a},{top_right_a}), transparent_px={transparent_count}"
                );
                // 彩色表盘内容校验：中心区域存在显著可见像素
                let visible_count = rgba.chunks_exact(4).filter(|px| px[3] > 180).count();
                assert!(
                    visible_count > 300,
                    "Clock icon must contain rich visible pixels, got {visible_count}"
                );
            }
        }
    }
}
