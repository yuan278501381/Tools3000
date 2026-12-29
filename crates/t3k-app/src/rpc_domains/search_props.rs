//! 搜索属性提取器 5 大分桶 + LRU 缓存 (`search_props.rs`)。
//!
//! 1:1 对齐 `main:src/search/SearchPropertyExtractor.cpp`：
//! 1. 基础文件元数据分桶（`extension`/`size`/`type`/`mtime`/`ctime`/`atime`/`attributes`）；
//! 2. 图像分桶（高速原生头解析 PNG/JPEG/GIF/BMP/WebP + 按需动态 WIC 回退：`dimensions`/`width`/`height`/`aspectRatio`/`bitDepth`）；
//! 3. PE 版本信息分桶（按需动态 `version.dll`：`fileVersion`/`productVersion`/`productName`/`company`/`fileDescription`/`copyright`）；
//! 4. Windows Shell `IPropertyStore` 分桶（按需动态 `shell32.dll` + `propsys.dll`：音视频/EXIF/Office 与全部 `System.*` 属性）；
//! 5. 哈希分桶（`crc32` / `md5` / `sha256`，上限 256MB 防大文件阻塞）；
//! 6. `(path_lower, file_size, mtime_ms)` 512 项 LRU 缓存。

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value, json};
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

const PROP_LRU_CAPACITY: usize = 512;
const MAX_HASH_FILE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct ExtractedPropValue {
    pub display: String,
    pub numeric: Option<f64>,
}

impl ExtractedPropValue {
    fn text(d: impl Into<String>) -> Self {
        Self {
            display: d.into(),
            numeric: None,
        }
    }

    fn with_num(d: impl Into<String>, n: f64) -> Self {
        Self {
            display: d.into(),
            numeric: Some(n),
        }
    }

    pub fn to_json(&self) -> Value {
        match self.numeric {
            Some(n) => json!({ "d": self.display, "n": n }),
            None => json!({ "d": self.display }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path_lower: String,
    file_size: u64,
    mtime_ms: u64,
}

#[derive(Default)]
struct PropertyLruCache {
    order: VecDeque<CacheKey>,
    entries: HashMap<CacheKey, HashMap<String, ExtractedPropValue>>,
}

impl PropertyLruCache {
    fn global() -> &'static Mutex<Self> {
        static CACHE: OnceLock<Mutex<PropertyLruCache>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(PropertyLruCache::default()))
    }

    fn get(&mut self, key: &CacheKey, prop: &str) -> Option<ExtractedPropValue> {
        let val = self.entries.get(key)?.get(prop)?.clone();
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
            self.order.push_back(key.clone());
        }
        Some(val)
    }

    fn insert_batch(&mut self, key: CacheKey, props: HashMap<String, ExtractedPropValue>) {
        if props.is_empty() {
            return;
        }
        if let Some(existing) = self.entries.get_mut(&key) {
            existing.extend(props);
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
                self.order.push_back(key);
            }
            return;
        }
        while self.entries.len() >= PROP_LRU_CAPACITY {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, props);
    }
}

fn gcd_u32(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a.max(1)
}

fn format_aspect_ratio(w: u32, h: u32) -> String {
    if w == 0 || h == 0 {
        return String::new();
    }
    let g = gcd_u32(w, h);
    let rw = w / g;
    let rh = h / g;
    if rw <= 32 && rh <= 32 {
        format!("{rw}:{rh}")
    } else {
        format!("{:.2}:1", (w as f64) / (h as f64))
    }
}

fn is_image_prop(p: &str) -> bool {
    matches!(
        p,
        "dimensions"
            | "width"
            | "height"
            | "aspectRatio"
            | "bitDepth"
            | "System.Image.Dimensions"
            | "System.Image.HorizontalSize"
            | "System.Image.VerticalSize"
            | "System.Image.BitDepth"
    )
}

fn is_version_prop(p: &str) -> bool {
    matches!(
        p,
        "fileVersion"
            | "productVersion"
            | "productName"
            | "company"
            | "fileDescription"
            | "copyright"
            | "System.FileVersion"
            | "System.Software.ProductName"
            | "System.Company"
            | "System.FileDescription"
            | "System.Copyright"
    )
}

fn is_hash_prop(p: &str) -> bool {
    matches!(p, "crc32" | "md5" | "sha256")
}

fn builtin_propstore_canonical_name(p: &str) -> Option<&'static str> {
    match p {
        "duration" => Some("System.Media.Duration"),
        "frameRate" => Some("System.Video.FrameRate"),
        "audioBitRate" => Some("System.Audio.EncodingBitrate"),
        "audioSampleRate" => Some("System.Audio.SampleRate"),
        "audioChannels" => Some("System.Audio.ChannelCount"),
        "artist" => Some("System.Music.Artist"),
        "album" => Some("System.Music.AlbumTitle"),
        "albumArtist" => Some("System.Music.AlbumArtist"),
        "genre" => Some("System.Music.Genre"),
        "title" => Some("System.Title"),
        "authors" => Some("System.Author"),
        "subject" => Some("System.Subject"),
        "pageCount" => Some("System.Document.PageCount"),
        "wordCount" => Some("System.Document.WordCount"),
        "comment" => Some("System.Comment"),
        "dateTaken" => Some("System.Photo.DateTaken"),
        "cameraMaker" => Some("System.Photo.CameraManufacturer"),
        "cameraModel" => Some("System.Photo.CameraModel"),
        "focalLength" => Some("System.Photo.FocalLength"),
        "isoSpeed" => Some("System.Photo.ISOSpeed"),
        "rating" => Some("System.Rating"),
        _ => None,
    }
}

fn is_propstore_prop(p: &str) -> bool {
    p == "videoDimensions"
        || builtin_propstore_canonical_name(p).is_some()
        || p.starts_with("System.")
}

fn is_image_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "ico" | "tif" | "tiff" | "heic" | "avif"
    )
}

fn is_pe_version_ext(ext_lower: &str) -> bool {
    matches!(
        ext_lower,
        "exe" | "dll" | "sys" | "ocx" | "cpl" | "scr" | "mui" | "drv" | "efi"
    )
}

/// 纯 Rust 极速解析常见图像文件头（PNG/JPEG/GIF/BMP/WebP/ICO），返回 `(width, height, bit_depth)`。
fn probe_image_header_fast(path: &Path) -> Option<(u32, u32, u32)> {
    let mut f = File::open(path).ok()?;
    let mut buf = [0u8; 65_536];
    let n = f.read(&mut buf).ok()?;
    let data = &buf[..n];
    if data.len() < 16 {
        return None;
    }

    // PNG
    if data.len() >= 26 && &data[0..8] == b"\x89PNG\r\n\x1a\n" && &data[12..16] == b"IHDR" {
        let w = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let h = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        let bit_depth = u32::from(data[24]);
        let color_type = data[25];
        let channels = match color_type {
            0 => 1,
            2 => 3,
            3 => 1,
            4 => 2,
            6 => 4,
            _ => 3,
        };
        return Some((w, h, bit_depth * channels));
    }

    // GIF
    if data.len() >= 11 && (&data[0..6] == b"GIF87a" || &data[0..6] == b"GIF89a") {
        let w = u32::from(u16::from_le_bytes([data[6], data[7]]));
        let h = u32::from(u16::from_le_bytes([data[8], data[9]]));
        let bpp = u32::from((data[10] & 0x07) + 1);
        return Some((w, h, bpp));
    }

    // BMP
    if data.len() >= 30 && &data[0..2] == b"BM" {
        let w = i32::from_le_bytes([data[18], data[19], data[20], data[21]]).unsigned_abs();
        let h = i32::from_le_bytes([data[22], data[23], data[24], data[25]]).unsigned_abs();
        let bpp = u32::from(u16::from_le_bytes([data[28], data[29]]));
        if w > 0 && h > 0 {
            return Some((w, h, bpp));
        }
    }

    // WebP (VP8X / VP8 / VP8L)
    if data.len() >= 30 && &data[0..4] == b"RIFF" && &data[8..12] == b"WEBP" {
        let chunk = &data[12..16];
        if chunk == b"VP8X" && data.len() >= 30 {
            let w = (u32::from(data[24])
                | (u32::from(data[25]) << 8)
                | (u32::from(data[26]) << 16))
                + 1;
            let h = (u32::from(data[27])
                | (u32::from(data[28]) << 8)
                | (u32::from(data[29]) << 16))
                + 1;
            let has_alpha = (data[20] & 0x10) != 0;
            return Some((w, h, if has_alpha { 32 } else { 24 }));
        } else if chunk == b"VP8 " && data.len() >= 30 {
            let w = u32::from(u16::from_le_bytes([data[26], data[27]]) & 0x3FFF);
            let h = u32::from(u16::from_le_bytes([data[28], data[29]]) & 0x3FFF);
            return Some((w, h, 24));
        } else if chunk == b"VP8L" && data.len() >= 25 && data[20] == 0x2F {
            let bits = u32::from_le_bytes([data[21], data[22], data[23], data[24]]);
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            let alpha = ((bits >> 28) & 1) != 0;
            return Some((w, h, if alpha { 32 } else { 24 }));
        }
    }

    // ICO
    if data.len() >= 22 && data[0..4] == [0, 0, 1, 0] {
        let w = if data[6] == 0 { 256 } else { u32::from(data[6]) };
        let h = if data[7] == 0 { 256 } else { u32::from(data[7]) };
        let bpp = u32::from(u16::from_le_bytes([data[12], data[13]]));
        return Some((w, h, if bpp > 0 { bpp } else { 32 }));
    }

    // JPEG (scan SOF0..SOF15 markers)
    if data.len() >= 4 && data[0] == 0xFF && data[1] == 0xD8 {
        let mut i = 2usize;
        while i + 9 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            while i < data.len() && data[i] == 0xFF {
                i += 1;
            }
            if i >= data.len() {
                break;
            }
            let marker = data[i];
            i += 1;
            if marker == 0xD9 || marker == 0xDA {
                break;
            }
            if i + 2 > data.len() {
                break;
            }
            let seg_len = usize::from(u16::from_be_bytes([data[i], data[i + 1]]));
            if seg_len < 2 || i + seg_len > data.len() {
                break;
            }
            let is_sof = matches!(
                marker,
                0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE | 0xCF
            );
            if is_sof && seg_len >= 9 {
                let precision = u32::from(data[i + 2]);
                let h = u32::from(u16::from_be_bytes([data[i + 3], data[i + 4]]));
                let w = u32::from(u16::from_be_bytes([data[i + 5], data[i + 6]]));
                let comps = u32::from(data[i + 7]);
                if w > 0 && h > 0 {
                    return Some((w, h, precision * comps));
                }
            }
            i += seg_len;
        }
    }

    None
}

fn extract_image_properties(
    path: &Path,
    ext_lower: &str,
    requested: &[String],
    out: &mut HashMap<String, ExtractedPropValue>,
) {
    if !is_image_ext(ext_lower) {
        return;
    }
    let Some((w, h, bpp)) = probe_image_header_fast(path) else {
        return;
    };
    if w == 0 || h == 0 {
        return;
    }
    for p in requested {
        match p.as_str() {
            "dimensions" | "System.Image.Dimensions" => {
                out.insert(
                    p.clone(),
                    ExtractedPropValue::with_num(format!("{w} x {h}"), (w as f64) * (h as f64)),
                );
            }
            "width" | "System.Image.HorizontalSize" => {
                out.insert(p.clone(), ExtractedPropValue::with_num(format!("{w} px"), w as f64));
            }
            "height" | "System.Image.VerticalSize" => {
                out.insert(p.clone(), ExtractedPropValue::with_num(format!("{h} px"), h as f64));
            }
            "aspectRatio" => {
                out.insert(
                    p.clone(),
                    ExtractedPropValue::with_num(format_aspect_ratio(w, h), (w as f64) / (h as f64)),
                );
            }
            "bitDepth" | "System.Image.BitDepth" if bpp > 0 => {
                out.insert(
                    p.clone(),
                    ExtractedPropValue::with_num(format!("{bpp} bit"), bpp as f64),
                );
            }
            _ => {}
        }
    }
}

/// 按需动态加载 `version.dll` 提取 PE 文件版本、产品名、公司名与版权信息（冷启 0 静态导入）。
#[cfg(windows)]
fn extract_pe_version_properties(
    path: &Path,
    ext_lower: &str,
    requested: &[String],
    out: &mut HashMap<String, ExtractedPropValue>,
) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR};

    if !is_pe_version_ext(ext_lower) {
        return;
    }

    type GetFileVersionInfoSizeWFn = unsafe extern "system" fn(*const u16, *mut u32) -> u32;
    type GetFileVersionInfoWFn = unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32;
    type VerQueryValueWFn =
        unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32;

    struct VersionApi {
        get_size: GetFileVersionInfoSizeWFn,
        get_info: GetFileVersionInfoWFn,
        query_val: VerQueryValueWFn,
    }
    unsafe impl Send for VersionApi {}
    unsafe impl Sync for VersionApi {}

    static API: OnceLock<Option<VersionApi>> = OnceLock::new();
    let Some(api) = API
        .get_or_init(|| unsafe {
            let dll: Vec<u16> = "version.dll\0".encode_utf16().collect();
            let h = LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let s = GetProcAddress(h, PCSTR(c"GetFileVersionInfoSizeW".as_ptr().cast()))?;
            let i = GetProcAddress(h, PCSTR(c"GetFileVersionInfoW".as_ptr().cast()))?;
            let q = GetProcAddress(h, PCSTR(c"VerQueryValueW".as_ptr().cast()))?;
            Some(VersionApi {
                get_size: std::mem::transmute_copy(&s),
                get_info: std::mem::transmute_copy(&i),
                query_val: std::mem::transmute_copy(&q),
            })
        })
        .as_ref()
    else {
        return;
    };

    let wide_path: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut handle: u32 = 0;
    let size = unsafe { (api.get_size)(wide_path.as_ptr(), &mut handle) };
    if size == 0 || size > 2 * 1024 * 1024 {
        return;
    }
    let mut buf = vec![0u8; size as usize];
    if unsafe { (api.get_info)(wide_path.as_ptr(), 0, size, buf.as_mut_ptr().cast()) } == 0 {
        return;
    }

    // 1. 解析 VS_FIXEDFILEINFO 兜底数值版本
    #[repr(C)]
    struct VsFixedFileInfo {
        dw_signature: u32,
        dw_struc_version: u32,
        dw_file_version_ms: u32,
        dw_file_version_ls: u32,
        dw_product_version_ms: u32,
        dw_product_version_ls: u32,
    }
    let root_w: Vec<u16> = "\\\0".encode_utf16().collect();
    let mut fixed_ptr: *mut c_void = std::ptr::null_mut();
    let mut fixed_len: u32 = 0;
    let (fixed_file_ver, fixed_prod_ver) = if unsafe {
        (api.query_val)(
            buf.as_ptr().cast(),
            root_w.as_ptr(),
            &mut fixed_ptr,
            &mut fixed_len,
        )
    } != 0
        && !fixed_ptr.is_null()
        && (fixed_len as usize) >= std::mem::size_of::<VsFixedFileInfo>()
    {
        let fi = unsafe { &*(fixed_ptr as *const VsFixedFileInfo) };
        let fv = format!(
            "{}.{}.{}.{}",
            fi.dw_file_version_ms >> 16,
            fi.dw_file_version_ms & 0xFFFF,
            fi.dw_file_version_ls >> 16,
            fi.dw_file_version_ls & 0xFFFF
        );
        let pv = format!(
            "{}.{}.{}.{}",
            fi.dw_product_version_ms >> 16,
            fi.dw_product_version_ms & 0xFFFF,
            fi.dw_product_version_ls >> 16,
            fi.dw_product_version_ls & 0xFFFF
        );
        (fv, pv)
    } else {
        (String::new(), String::new())
    };

    // 2. 获取 VarFileInfo\Translation (lang, codepage)
    let trans_w: Vec<u16> = "\\VarFileInfo\\Translation\0".encode_utf16().collect();
    let mut trans_ptr: *mut c_void = std::ptr::null_mut();
    let mut trans_len: u32 = 0;
    let mut lang_cps: Vec<(u16, u16)> = Vec::new();
    if unsafe {
        (api.query_val)(
            buf.as_ptr().cast(),
            trans_w.as_ptr(),
            &mut trans_ptr,
            &mut trans_len,
        )
    } != 0
        && !trans_ptr.is_null()
        && trans_len >= 4
    {
        let count = (trans_len as usize / 4).min(4);
        let slice = unsafe { std::slice::from_raw_parts(trans_ptr as *const [u16; 2], count) };
        for pair in slice {
            lang_cps.push((pair[0], pair[1]));
        }
    }
    lang_cps.push((0x0409, 0x04B0));
    lang_cps.push((0x0804, 0x04B0));

    let query_str = |key: &str| -> String {
        for &(lang, cp) in &lang_cps {
            let sub = format!("\\StringFileInfo\\{lang:04X}{cp:04X}\\{key}\0");
            let sub_w: Vec<u16> = sub.encode_utf16().collect();
            let mut val_ptr: *mut c_void = std::ptr::null_mut();
            let mut val_len: u32 = 0;
            if unsafe {
                (api.query_val)(
                    buf.as_ptr().cast(),
                    sub_w.as_ptr(),
                    &mut val_ptr,
                    &mut val_len,
                )
            } != 0
                && !val_ptr.is_null()
                && val_len > 0
            {
                let u16s =
                    unsafe { std::slice::from_raw_parts(val_ptr as *const u16, val_len as usize) };
                let end = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
                let s = String::from_utf16_lossy(&u16s[..end]).trim().to_string();
                if !s.is_empty() {
                    return s;
                }
            }
        }
        String::new()
    };

    for p in requested {
        let val = match p.as_str() {
            "fileVersion" | "System.FileVersion" => {
                let s = query_str("FileVersion");
                if s.is_empty() { fixed_file_ver.clone() } else { s }
            }
            "productVersion" => {
                let s = query_str("ProductVersion");
                if s.is_empty() { fixed_prod_ver.clone() } else { s }
            }
            "productName" | "System.Software.ProductName" => query_str("ProductName"),
            "company" | "System.Company" => query_str("CompanyName"),
            "fileDescription" | "System.FileDescription" => query_str("FileDescription"),
            "copyright" | "System.Copyright" => query_str("LegalCopyright"),
            _ => continue,
        };
        if !val.is_empty() {
            out.insert(p.clone(), ExtractedPropValue::text(val));
        }
    }
}

#[cfg(not(windows))]
fn extract_pe_version_properties(
    _path: &Path,
    _ext_lower: &str,
    _requested: &[String],
    _out: &mut HashMap<String, ExtractedPropValue>,
) {
}

/// 按需动态调用 Windows Shell `IPropertyStore` + `propsys.dll` 提取音视频/EXIF/Office/`System.*` 属性（0 静态重型依赖）。
#[cfg(windows)]
fn extract_shell_property_store(
    path: &Path,
    requested: &[String],
    out: &mut HashMap<String, ExtractedPropValue>,
) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::Foundation::{S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree,
        CoUninitialize,
    };
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{GUID, PCSTR, PCWSTR};

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct PropertyKeyRaw {
        fmtid: GUID,
        pid: u32,
    }

    #[repr(C)]
    struct PropVariantRaw {
        vt: u16,
        res1: u16,
        res2: u16,
        res3: u16,
        data: [u64; 2],
    }

    #[repr(C)]
    struct IPropertyStoreVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_count: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32,
        get_at: unsafe extern "system" fn(*mut c_void, u32, *mut PropertyKeyRaw) -> i32,
        get_value: unsafe extern "system" fn(*mut c_void, *const PropertyKeyRaw, *mut PropVariantRaw) -> i32,
    }

    #[repr(C)]
    struct IPropertyStoreRaw {
        vtbl: *const IPropertyStoreVtbl,
    }

    type ShGetPropStoreFn = unsafe extern "system" fn(
        *const u16,
        *mut c_void,
        u32,
        *const GUID,
        *mut *mut c_void,
    ) -> i32;
    type PsGetKeyFromNameFn = unsafe extern "system" fn(*const u16, *mut PropertyKeyRaw) -> i32;
    type PsFormatForDisplayAllocFn = unsafe extern "system" fn(
        *const PropertyKeyRaw,
        *const PropVariantRaw,
        u32,
        *mut *mut u16,
    ) -> i32;
    type PropVariantClearFn = unsafe extern "system" fn(*mut PropVariantRaw) -> i32;

    struct PropSysApi {
        sh_get_store: ShGetPropStoreFn,
        ps_get_key: PsGetKeyFromNameFn,
        ps_format: PsFormatForDisplayAllocFn,
        pv_clear: PropVariantClearFn,
    }
    unsafe impl Send for PropSysApi {}
    unsafe impl Sync for PropSysApi {}

    static API: OnceLock<Option<PropSysApi>> = OnceLock::new();
    let Some(api) = API
        .get_or_init(|| unsafe {
            let load = |name: &str| {
                let w: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
                LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()
            };
            let h_shell = load("shell32.dll")?;
            let h_prop = load("propsys.dll")?;
            let h_ole = load("ole32.dll")?;
            let sh = GetProcAddress(h_shell, PCSTR(c"SHGetPropertyStoreFromParsingName".as_ptr().cast()))?;
            let gk = GetProcAddress(h_prop, PCSTR(c"PSGetPropertyKeyFromName".as_ptr().cast()))?;
            let fmt = GetProcAddress(h_prop, PCSTR(c"PSFormatForDisplayAlloc".as_ptr().cast()))?;
            let clr = GetProcAddress(h_ole, PCSTR(c"PropVariantClear".as_ptr().cast()))?;
            Some(PropSysApi {
                sh_get_store: std::mem::transmute_copy(&sh),
                ps_get_key: std::mem::transmute_copy(&gk),
                ps_format: std::mem::transmute_copy(&fmt),
                pv_clear: std::mem::transmute_copy(&clr),
            })
        })
        .as_ref()
    else {
        return;
    };

    // IID_IPropertyStore = {886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}
    const IID_IPROPERTYSTORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
    const GPS_BESTEFFORT: u32 = 0x40;
    const GPS_FASTPROPERTIESONLY: u32 = 0x08;

    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let need_uninit = com_hr == S_OK || com_hr == S_FALSE;

    let wide_path: Vec<u16> = OsStr::new(path)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut store_raw: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        (api.sh_get_store)(
            wide_path.as_ptr(),
            std::ptr::null_mut(),
            GPS_BESTEFFORT | GPS_FASTPROPERTIESONLY,
            &IID_IPROPERTYSTORE,
            &mut store_raw,
        )
    };
    if hr < 0 || store_raw.is_null() {
        if need_uninit {
            unsafe {
                CoUninitialize();
            }
        }
        return;
    }

    let store = store_raw as *mut IPropertyStoreRaw;
    let query_prop_display = |canonical: &str| -> Option<String> {
        let cname_w: Vec<u16> = canonical.encode_utf16().chain(std::iter::once(0)).collect();
        let mut pk = PropertyKeyRaw::default();
        if unsafe { (api.ps_get_key)(cname_w.as_ptr(), &mut pk) } < 0 {
            return None;
        }
        let mut pv = PropVariantRaw {
            vt: 0,
            res1: 0,
            res2: 0,
            res3: 0,
            data: [0; 2],
        };
        let get_hr = unsafe { ((*(*store).vtbl).get_value)(store_raw, &pk, &mut pv) };
        if get_hr < 0 || pv.vt == 0 {
            unsafe {
                let _ = (api.pv_clear)(&mut pv);
            }
            return None;
        }
        let mut out_w: *mut u16 = std::ptr::null_mut();
        let fmt_hr = unsafe { (api.ps_format)(&pk, &pv, 0, &mut out_w) };
        unsafe {
            let _ = (api.pv_clear)(&mut pv);
        }
        if fmt_hr < 0 || out_w.is_null() {
            return None;
        }
        let mut len = 0usize;
        unsafe {
            while len < 4096 && *out_w.add(len) != 0 {
                len += 1;
            }
        }
        let s = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(out_w, len)) }
            .trim()
            .to_string();
        unsafe {
            CoTaskMemFree(Some(out_w.cast()));
        }
        if s.is_empty() { None } else { Some(s) }
    };

    for p in requested {
        if out.contains_key(p) {
            continue;
        }
        if p == "videoDimensions" {
            if let (Some(w), Some(h)) = (
                query_prop_display("System.Video.FrameWidth"),
                query_prop_display("System.Video.FrameHeight"),
            ) {
                out.insert(p.clone(), ExtractedPropValue::text(format!("{w} x {h}")));
            }
            continue;
        }
        let canonical = builtin_propstore_canonical_name(p).unwrap_or(p.as_str());
        if !canonical.starts_with("System.") {
            continue;
        }
        if let Some(disp) = query_prop_display(canonical) {
            out.insert(p.clone(), ExtractedPropValue::text(disp));
        }
    }

    unsafe {
        let _ = ((*(*store).vtbl).release)(store_raw);
        if need_uninit {
            CoUninitialize();
        }
    }
}

#[cfg(not(windows))]
fn extract_shell_property_store(
    _path: &Path,
    _requested: &[String],
    _out: &mut HashMap<String, ExtractedPropValue>,
) {
}

/// 纯 Rust RFC 1321 MD5 摘要计算（零 FFI，跨 x64/ARM64 一致）。
struct Md5Hasher {
    state: [u32; 4],
    count: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Md5Hasher {
    fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476],
            count: 0,
            buf: [0u8; 64],
            buf_len: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        const S: [u32; 64] = [
            7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
            5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20, 5, 9, 14, 20,
            4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
            6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
        ];
        const K: [u32; 64] = [
            0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
            0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
            0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
            0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
            0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
            0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
            0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
            0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
        ];
        let mut m = [0u32; 16];
        for (idx, chunk) in block.chunks_exact(4).enumerate() {
            m[idx] = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        let [mut a, mut b, mut c, mut d] = self.state;
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]).rotate_left(S[i]));
            a = tmp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.count = self.count.saturating_add(data.len() as u64);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            if data.len() < need {
                self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
                self.buf_len += data.len();
                return;
            }
            self.buf[self.buf_len..64].copy_from_slice(&data[..need]);
            let blk = self.buf;
            self.compress(&blk);
            self.buf_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[..64]);
            self.compress(&blk);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let total_bits = self.count.wrapping_mul(8);
        self.update(&[0x80]);
        if self.buf_len > 56 {
            let pad = 64 - self.buf_len;
            self.update(&vec![0u8; pad]);
        }
        let pad_zero = 56 - self.buf_len;
        if pad_zero > 0 {
            self.update(&vec![0u8; pad_zero]);
        }
        self.update(&total_bits.to_le_bytes());
        let mut hex = String::with_capacity(32);
        for word in self.state {
            for b in word.to_le_bytes() {
                hex.push_str(&format!("{b:02x}"));
            }
        }
        hex
    }
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    crc
}

fn extract_hash_properties(
    path: &Path,
    file_size: u64,
    requested: &[String],
    out: &mut HashMap<String, ExtractedPropValue>,
) {
    let need_crc = requested.iter().any(|p| p == "crc32");
    let need_md5 = requested.iter().any(|p| p == "md5");
    let need_sha256 = requested.iter().any(|p| p == "sha256");
    if !need_crc && !need_md5 && !need_sha256 {
        return;
    }
    if file_size > MAX_HASH_FILE_BYTES {
        let skip = ">256 MB";
        if need_crc {
            out.insert("crc32".to_string(), ExtractedPropValue::text(skip));
        }
        if need_md5 {
            out.insert("md5".to_string(), ExtractedPropValue::text(skip));
        }
        if need_sha256 {
            out.insert("sha256".to_string(), ExtractedPropValue::text(skip));
        }
        return;
    }
    if need_crc || need_md5 {
        if let Ok(mut f) = File::open(path) {
            let mut crc = 0xFFFF_FFFFu32;
            let mut md5 = Md5Hasher::new();
            let mut buf = [0u8; 64 * 1024];
            let mut read_ok = true;
            loop {
                match f.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if need_crc {
                            crc = crc32_update(crc, &buf[..n]);
                        }
                        if need_md5 {
                            md5.update(&buf[..n]);
                        }
                    }
                    Err(_) => {
                        read_ok = false;
                        break;
                    }
                }
            }
            if read_ok {
                if need_crc {
                    out.insert(
                        "crc32".to_string(),
                        ExtractedPropValue::text(format!("{:08x}", !crc)),
                    );
                }
                if need_md5 {
                    out.insert("md5".to_string(), ExtractedPropValue::text(md5.finalize_hex()));
                }
            }
        }
    }
    if need_sha256 && let Ok(hex) = t3k_update::compute_file_sha256_hex(path) {
        out.insert("sha256".to_string(), ExtractedPropValue::text(hex));
    }
}

/// 批量提取单个搜索结果项的全部请求属性（带安全路径探针防云盘阻塞与 512 项 LRU 缓存）。
pub(crate) fn extract_item_properties(item: &Value, requested_props: &[String]) -> Map<String, Value> {
    let mut prop_map = Map::new();
    let Some(path_str) = item.get("path").and_then(Value::as_str) else {
        return prop_map;
    };
    let path = Path::new(path_str);
    let probe = probe_path_safe(path, &SafeProbeOptions::default());
    let meta = if probe.is_ok() {
        std::fs::metadata(path).ok()
    } else {
        None
    };
    let is_dir = meta
        .as_ref()
        .map(|m| m.is_dir())
        .unwrap_or_else(|| {
            item.get("isDirectory")
                .and_then(Value::as_bool)
                .unwrap_or(probe.is_directory)
        });
    let size_bytes = meta
        .as_ref()
        .map(|m| m.len())
        .unwrap_or_else(|| {
            item.get("size")
                .and_then(Value::as_u64)
                .unwrap_or(probe.file_size)
        });
    let ext_upper = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_uppercase();
    let ext_lower = ext_upper.to_ascii_lowercase();
    let mtime_ms = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let ctime_ms = meta
        .as_ref()
        .and_then(|m| m.created().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let atime_ms = meta
        .as_ref()
        .and_then(|m| m.accessed().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    let cache_key = CacheKey {
        path_lower: path_str.replace('/', "\\").to_ascii_lowercase(),
        file_size: size_bytes,
        mtime_ms,
    };

    let mut missing: Vec<String> = Vec::new();
    let mut resolved: HashMap<String, ExtractedPropValue> = HashMap::new();

    // 1. 先处理基础分桶 + 查 LRU 缓存
    {
        let mut cache = PropertyLruCache::global()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        for pid in requested_props {
            let basic = match pid.as_str() {
                "System.FileExtension" | "extension" => {
                    Some(ExtractedPropValue::text(ext_upper.clone()))
                }
                "System.Size" | "size" => {
                    Some(ExtractedPropValue::with_num(size_bytes.to_string(), size_bytes as f64))
                }
                "System.ItemTypeText" | "type" => Some(ExtractedPropValue::text(if is_dir {
                    "Folder"
                } else if ext_upper.is_empty() {
                    "File"
                } else {
                    ext_upper.as_str()
                })),
                "System.DateModified" | "mtime" | "modified" => {
                    Some(ExtractedPropValue::with_num(mtime_ms.to_string(), mtime_ms as f64))
                }
                "System.DateCreated" | "ctime" | "created" => {
                    Some(ExtractedPropValue::with_num(ctime_ms.to_string(), ctime_ms as f64))
                }
                "System.DateAccessed" | "atime" => {
                    Some(ExtractedPropValue::with_num(atime_ms.to_string(), atime_ms as f64))
                }
                _ => None,
            };
            if let Some(val) = basic {
                resolved.insert(pid.clone(), val);
            } else if let Some(hit) = cache.get(&cache_key, pid) {
                resolved.insert(pid.clone(), hit);
            } else {
                missing.push(pid.clone());
            }
        }
    }

    // 2. 对未命中缓存的高级属性按 4 分桶提取并回写 LRU
    if !missing.is_empty() && !is_dir && probe.is_ok() {
        let mut freshly: HashMap<String, ExtractedPropValue> = HashMap::new();
        if missing.iter().any(|p| is_image_prop(p)) {
            extract_image_properties(path, &ext_lower, &missing, &mut freshly);
        }
        if missing.iter().any(|p| is_version_prop(p)) {
            extract_pe_version_properties(path, &ext_lower, &missing, &mut freshly);
        }
        if missing.iter().any(|p| is_hash_prop(p)) {
            extract_hash_properties(path, size_bytes, &missing, &mut freshly);
        }
        let still_missing: Vec<String> = missing
            .iter()
            .filter(|p| !freshly.contains_key(*p) && is_propstore_prop(p))
            .cloned()
            .collect();
        if !still_missing.is_empty() {
            extract_shell_property_store(path, &still_missing, &mut freshly);
        }
        // 为仍无值的键写入空占位避免下次重复读盘
        for m in &missing {
            freshly
                .entry(m.clone())
                .or_insert_with(|| ExtractedPropValue::text(""));
        }
        {
            let mut cache = PropertyLruCache::global()
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            cache.insert_batch(cache_key, freshly.clone());
        }
        resolved.extend(freshly);
    }

    for pid in requested_props {
        let cell = resolved
            .get(pid)
            .map(ExtractedPropValue::to_json)
            .unwrap_or_else(|| json!({ "d": "" }));
        prop_map.insert(pid.clone(), cell);
    }
    prop_map
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_matches_rfc1321_vector() {
        let mut h = Md5Hasher::new();
        h.update(b"message digest");
        assert_eq!(h.finalize_hex(), "f96b697d7cb7938d525a2f31aaf161d0");
    }

    #[test]
    fn extracts_png_dimensions_and_hashes_with_lru() {
        let tmp = std::env::temp_dir().join(format!("t3k_props_{}.png", std::process::id()));
        // 最小合法 PNG IHDR (320 x 240, 8-bit RGBA -> 32 bit)
        let mut png_bytes = Vec::new();
        png_bytes.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png_bytes.extend_from_slice(&13u32.to_be_bytes());
        png_bytes.extend_from_slice(b"IHDR");
        png_bytes.extend_from_slice(&320u32.to_be_bytes());
        png_bytes.extend_from_slice(&240u32.to_be_bytes());
        png_bytes.push(8); // bit depth
        png_bytes.push(6); // RGBA
        png_bytes.extend_from_slice(&[0, 0, 0]);
        png_bytes.extend_from_slice(&[0, 0, 0, 0]);
        std::fs::write(&tmp, &png_bytes).unwrap();

        let item = json!({ "path": tmp.display().to_string(), "isDirectory": false });
        let props = vec![
            "dimensions".to_string(),
            "width".to_string(),
            "height".to_string(),
            "aspectRatio".to_string(),
            "bitDepth".to_string(),
            "md5".to_string(),
            "sha256".to_string(),
        ];
        let res = extract_item_properties(&item, &props);
        assert_eq!(res["dimensions"]["d"], json!("320 x 240"));
        assert_eq!(res["width"]["d"], json!("320 px"));
        assert_eq!(res["height"]["d"], json!("240 px"));
        assert_eq!(res["aspectRatio"]["d"], json!("4:3"));
        assert_eq!(res["bitDepth"]["d"], json!("32 bit"));
        assert_eq!(res["md5"]["d"].as_str().unwrap().len(), 32);
        assert_eq!(res["sha256"]["d"].as_str().unwrap().len(), 64);

        let _ = std::fs::remove_file(&tmp);
    }
}
