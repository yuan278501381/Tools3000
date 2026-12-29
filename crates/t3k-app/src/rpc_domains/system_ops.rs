//! `app.*` / `config.*` / `general.*` / `perf.*` / `plugins.*` / `system.*` 补齐路由。

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use t3k_config::rollback::write_rollback_snapshot;
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_system::auto_theme::{
    AutoThemeConfig, AutoThemeLocalDateTime, AutoThemeMode, AutoThemeScope,
    evaluate_auto_theme_schedule, format_auto_theme_hh_mm,
};
use t3k_system::data_dir_migration::{
    DataDirInspectInput, DataDirMigrationJob, inspect_target, write_job_file,
};
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::{
    ShellContextConfig, ShellIntegrationManager, sample_process_cpu_percent,
    sample_process_memory_counters, trim_working_set_guarded,
};

use crate::composition::HostCompositionRoot;
use crate::input_exec::encode_base64_bytes;
use crate::managed_registry::ResidentRole;
use crate::settings_compat_rpc::{get_domain_object, patch_domain_object};

use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, open_folder_or_select, open_whitelisted_url, probe_local_path_nonblocking,
};

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct RawIconInfoSys {
    f_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: *mut c_void,
    hbm_color: *mut c_void,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct RawBitmapSys {
    bm_type: i32,
    bm_width: i32,
    bm_height: i32,
    bm_width_bytes: i32,
    bm_planes: u16,
    bm_bits_pixel: u16,
    bm_bits: *mut c_void,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct RawBitmapInfoHeaderSys {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

#[cfg(windows)]
#[repr(C)]
struct RawProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[cfg(windows)]
impl Default for RawProcessEntry32W {
    fn default() -> Self {
        Self {
            dw_size: std::mem::size_of::<Self>() as u32,
            cnt_usage: 0,
            th32_process_id: 0,
            th32_default_heap_id: 0,
            th32_module_id: 0,
            cnt_threads: 0,
            th32_parent_process_id: 0,
            pc_pri_class_base: 0,
            dw_flags: 0,
            sz_exe_file: [0; 260],
        }
    }
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn DestroyIcon(hIcon: *mut c_void) -> i32;
    fn GetIconInfo(hIcon: *mut c_void, piconinfo: *mut RawIconInfoSys) -> i32;
    fn GetDC(hWnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hWnd: *mut c_void, hDC: *mut c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "gdi32")]
unsafe extern "system" {
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn GetObjectW(h: *mut c_void, c: i32, pv: *mut c_void) -> i32;
    fn GetDIBits(
        hdc: *mut c_void,
        hbm: *mut c_void,
        start: u32,
        cLines: u32,
        lpvBits: *mut c_void,
        lpbmi: *mut RawBitmapInfoHeaderSys,
        usage: u32,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn ExtractIconExW(
        lpszFile: *const u16,
        nIconIndex: i32,
        phiconLarge: *mut *mut c_void,
        phiconSmall: *mut *mut c_void,
        nIcons: u32,
    ) -> u32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
    fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut RawProcessEntry32W) -> i32;
    fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut RawProcessEntry32W) -> i32;
    fn SearchPathW(
        lpPath: *const u16,
        lpFileName: *const u16,
        lpExtension: *const u16,
        nBufferLength: u32,
        lpBuffer: *mut u16,
        lpFilePart: *mut *mut u16,
    ) -> u32;
    fn ExpandEnvironmentStringsW(lpSrc: *const u16, lpDst: *mut u16, nSize: u32) -> u32;
}

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        hKey: *mut c_void,
        lpSubKey: *const u16,
        ulOptions: u32,
        samDesired: u32,
        phkResult: *mut *mut c_void,
    ) -> i32;
    fn RegQueryValueExW(
        hKey: *mut c_void,
        lpValueName: *const u16,
        lpReserved: *mut u32,
        lpType: *mut u32,
        lpData: *mut u8,
        lpcbData: *mut u32,
    ) -> i32;
    fn RegCloseKey(hKey: *mut c_void) -> i32;
}

fn to_wide_null_sys(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn extract_exe_small_icon_png_data_url(exe_path: &str) -> String {
    #[cfg(windows)]
    {
        if exe_path.trim().is_empty() || !Path::new(exe_path).is_file() {
            return String::new();
        }
        static EXE_ICON_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let _serial = EXE_ICON_LOCK
            .get_or_init(|| Mutex::new(()))
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let wide = to_wide_null_sys(exe_path);
        let mut small_icon: *mut c_void = std::ptr::null_mut();
        let count = unsafe {
            ExtractIconExW(
                wide.as_ptr(),
                0,
                std::ptr::null_mut(),
                &mut small_icon,
                1,
            )
        };
        if count == 0 || small_icon.is_null() {
            return String::new();
        }
        let res = hicon_to_png_data_url(small_icon);
        unsafe {
            let _ = DestroyIcon(small_icon);
        }
        res.unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let _ = exe_path;
        String::new()
    }
}

#[cfg(windows)]
pub(crate) fn hicon_to_png_data_url(hicon: *mut c_void) -> Option<String> {
    let mut info = RawIconInfoSys::default();
    if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
        return None;
    }
    struct IconBmpGuard(*mut c_void, *mut c_void);
    impl Drop for IconBmpGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    let _ = DeleteObject(self.0);
                }
                if !self.1.is_null() {
                    let _ = DeleteObject(self.1);
                }
            }
        }
    }
    let _guard = IconBmpGuard(info.hbm_color, info.hbm_mask);
    if info.hbm_color.is_null() {
        return None;
    }
    let mut bm = RawBitmapSys::default();
    let got = unsafe {
        GetObjectW(
            info.hbm_color,
            std::mem::size_of::<RawBitmapSys>() as i32,
            (&mut bm as *mut RawBitmapSys).cast::<c_void>(),
        )
    };
    if got == 0 || bm.bm_width <= 0 || bm.bm_height <= 0 || bm.bm_width > 256 || bm.bm_height > 256
    {
        return None;
    }
    let w = bm.bm_width as u32;
    let h = bm.bm_height as u32;
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut bmi = RawBitmapInfoHeaderSys {
        bi_size: std::mem::size_of::<RawBitmapInfoHeaderSys>() as u32,
        bi_width: bm.bm_width,
        bi_height: -bm.bm_height,
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0,
        ..Default::default()
    };
    let hdc = unsafe { GetDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let scan_lines = unsafe {
        GetDIBits(
            hdc,
            info.hbm_color,
            0,
            h,
            bgra.as_mut_ptr().cast::<c_void>(),
            &mut bmi,
            0,
        )
    };
    unsafe {
        let _ = ReleaseDC(std::ptr::null_mut(), hdc);
    }
    if scan_lines <= 0 {
        return None;
    }
    let has_any_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = if has_any_alpha { src[3] } else { 255 };
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }
    Some(format!(
        "data:image/png;base64,{}",
        encode_base64_bytes(&png_bytes)
    ))
}

#[cfg(windows)]
fn resolve_exe_path_from_app_paths(proc_name: &str) -> String {
    let base = proc_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(proc_name)
        .trim();
    if base.is_empty() {
        return String::new();
    }
    let with_exe = if base.to_ascii_lowercase().ends_with(".exe") {
        base.to_string()
    } else {
        format!("{base}.exe")
    };

    let clean_and_verify = |raw_in: &str| -> String {
        let mut s = raw_in.trim().trim_end_matches('\0').trim().to_string();
        if s.starts_with('"') && s.ends_with('"') && s.len() >= 2 {
            s = s[1..s.len() - 1].to_string();
        }
        if s.is_empty() {
            return String::new();
        }
        if s.contains('%') {
            let src_w = to_wide_null_sys(&s);
            let mut dst = vec![0u16; 4096];
            let n = unsafe { ExpandEnvironmentStringsW(src_w.as_ptr(), dst.as_mut_ptr(), dst.len() as u32) };
            if n > 0 && (n as usize) <= dst.len() {
                let end = dst.iter().position(|&c| c == 0).unwrap_or(n as usize - 1);
                s = String::from_utf16_lossy(&dst[..end]);
            }
        }
        if Path::new(&s).is_file() {
            s
        } else {
            String::new()
        }
    };

    const HKEY_CURRENT_USER_RAW: isize = -2147483647;
    const HKEY_LOCAL_MACHINE_RAW: isize = -2147483646;
    const KEY_READ_RAW: u32 = 0x20019;
    const REG_SZ_RAW: u32 = 1;
    const REG_EXPAND_SZ_RAW: u32 = 2;

    let query_reg = |root_hkey: isize, sub_name: &str| -> String {
        let sub_key = format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{sub_name}");
        let sub_w = to_wide_null_sys(&sub_key);
        let mut hkey: *mut c_void = std::ptr::null_mut();
        if unsafe {
            RegOpenKeyExW(
                root_hkey as *mut c_void,
                sub_w.as_ptr(),
                0,
                KEY_READ_RAW,
                &mut hkey,
            )
        } != 0
            || hkey.is_null()
        {
            return String::new();
        }
        let mut buf = vec![0u16; 2048];
        let mut bytes = (buf.len() * 2) as u32;
        let mut ty: u32 = 0;
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut ty,
                buf.as_mut_ptr().cast::<u8>(),
                &mut bytes,
            )
        };
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        if rc == 0 && (ty == REG_SZ_RAW || ty == REG_EXPAND_SZ_RAW) && bytes >= 2 {
            let u16_len = (bytes as usize / 2).min(buf.len());
            let end = buf[..u16_len].iter().position(|&c| c == 0).unwrap_or(u16_len);
            let raw = String::from_utf16_lossy(&buf[..end]);
            return clean_and_verify(&raw);
        }
        String::new()
    };

    for cand in [base, with_exe.as_str()] {
        let p = query_reg(HKEY_CURRENT_USER_RAW, cand);
        if !p.is_empty() {
            return p;
        }
        let p2 = query_reg(HKEY_LOCAL_MACHINE_RAW, cand);
        if !p2.is_empty() {
            return p2;
        }
    }

    let search_w = to_wide_null_sys(&with_exe);
    let mut found = vec![0u16; 4096];
    let len = unsafe {
        SearchPathW(
            std::ptr::null(),
            search_w.as_ptr(),
            std::ptr::null(),
            found.len() as u32,
            found.as_mut_ptr(),
            std::ptr::null_mut(),
        )
    };
    if len > 0 && (len as usize) < found.len() {
        let s = String::from_utf16_lossy(&found[..len as usize]);
        return clean_and_verify(&s);
    }
    String::new()
}

#[cfg(windows)]
fn query_process_path_by_pid(pid: u32) -> String {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    struct HandleGuard(HANDLE);
    impl Drop for HandleGuard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _g = HandleGuard(h);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    if ok && len > 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    }
}

#[derive(Default)]
struct ProcessIconCacheState {
    icons: HashMap<String, String>,
    paths: HashMap<String, String>,
    misses: HashMap<String, Instant>,
}

fn resolve_process_icons_batch(process_names: &[Value]) -> (Map<String, Value>, Map<String, Value>) {
    const MAX_BATCH_COUNT: usize = 64;
    const MAX_CACHE_ENTRIES: usize = 256;
    const MISS_TTL: Duration = Duration::from_secs(60);

    static CACHE: OnceLock<Mutex<ProcessIconCacheState>> = OnceLock::new();
    let cache_lock = CACHE.get_or_init(|| Mutex::new(ProcessIconCacheState::default()));

    struct QueryItem {
        raw: String,
        lower: String,
        lower_exe: String,
        resolved_path: String,
        icon_data_url: String,
    }

    let mut items: Vec<QueryItem> = Vec::with_capacity(process_names.len().min(MAX_BATCH_COUNT));
    let mut need_snapshot: HashSet<String> = HashSet::new();

    {
        let mut cache = cache_lock.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        cache
            .misses
            .retain(|_, ts| now.saturating_duration_since(*ts) < MISS_TTL);

        for el in process_names {
            if items.len() >= MAX_BATCH_COUNT {
                break;
            }
            let Some(raw_str) = el.as_str() else {
                continue;
            };
            let trimmed = raw_str.trim();
            if trimmed.is_empty() {
                continue;
            }
            let file_part = trimmed
                .rsplit(['\\', '/'])
                .next()
                .unwrap_or(trimmed)
                .trim();
            if file_part.is_empty() {
                continue;
            }
            let lower = file_part.to_ascii_lowercase();
            let lower_exe = if lower.ends_with(".exe") {
                lower.clone()
            } else {
                format!("{lower}.exe")
            };

            let mut q = QueryItem {
                raw: trimmed.to_string(),
                lower: lower.clone(),
                lower_exe: lower_exe.clone(),
                resolved_path: String::new(),
                icon_data_url: String::new(),
            };
            if let Some(cached_icon) = cache.icons.get(&lower_exe) {
                q.icon_data_url = cached_icon.clone();
                if let Some(cached_path) = cache.paths.get(&lower_exe) {
                    q.resolved_path = cached_path.clone();
                }
            } else if !cache.misses.contains_key(&lower_exe) {
                need_snapshot.insert(lower);
                need_snapshot.insert(lower_exe);
            }
            items.push(q);
        }
    }

    let mut snapshot_paths: HashMap<String, String> = HashMap::new();
    #[cfg(windows)]
    if !need_snapshot.is_empty() {
        use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
        const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
        let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
        if !snap.is_null() && snap != INVALID_HANDLE_VALUE.0 {
            let mut pe = RawProcessEntry32W::default();
            if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
                loop {
                    let end = pe
                        .sz_exe_file
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(pe.sz_exe_file.len());
                    let exe_lower = String::from_utf16_lossy(&pe.sz_exe_file[..end]).to_ascii_lowercase();
                    if need_snapshot.contains(&exe_lower) && !snapshot_paths.contains_key(&exe_lower) {
                        let full = query_process_path_by_pid(pe.th32_process_id);
                        if !full.is_empty() {
                            snapshot_paths.insert(exe_lower, full);
                        }
                    }
                    pe.dw_size = std::mem::size_of::<RawProcessEntry32W>() as u32;
                    if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                        break;
                    }
                }
            }
            unsafe {
                let _ = CloseHandle(HANDLE(snap));
            }
        }
    }

    let mut icons_obj = Map::new();
    let mut paths_obj = Map::new();

    for q in &mut items {
        if q.icon_data_url.is_empty() {
            let recently_missed = cache_lock
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .misses
                .contains_key(&q.lower_exe);
            if !recently_missed {
                if let Some(p) = snapshot_paths.get(&q.lower_exe) {
                    q.resolved_path = p.clone();
                } else if let Some(p) = snapshot_paths.get(&q.lower) {
                    q.resolved_path = p.clone();
                }
                #[cfg(windows)]
                if q.resolved_path.is_empty() {
                    q.resolved_path = resolve_exe_path_from_app_paths(&q.lower);
                }
                if !q.resolved_path.is_empty() {
                    q.icon_data_url = extract_exe_small_icon_png_data_url(&q.resolved_path);
                }
                let mut cache = cache_lock.lock().unwrap_or_else(|p| p.into_inner());
                if !q.icon_data_url.is_empty() {
                    if cache.icons.len() >= MAX_CACHE_ENTRIES {
                        cache.icons.clear();
                        cache.paths.clear();
                    }
                    cache
                        .icons
                        .insert(q.lower_exe.clone(), q.icon_data_url.clone());
                    cache
                        .paths
                        .insert(q.lower_exe.clone(), q.resolved_path.clone());
                } else {
                    cache.misses.insert(q.lower_exe.clone(), Instant::now());
                }
            }
        }
        if !q.icon_data_url.is_empty() {
            icons_obj.insert(q.raw.clone(), json!(q.icon_data_url));
        }
        if !q.resolved_path.is_empty() {
            paths_obj.insert(q.raw.clone(), json!(q.resolved_path));
        }
    }

    (icons_obj, paths_obj)
}

fn current_local_hms_and_date() -> AutoThemeLocalDateTime {
    let local = crate::input_exec::current_local_datetime();
    let tz_offset_minutes = query_local_tz_offset_minutes();
    AutoThemeLocalDateTime {
        year: local.year.max(1970),
        month: local.month.clamp(1, 12),
        day: local.day.clamp(1, 31),
        hour: local.hour.min(23),
        minute: local.minute.min(59),
        tz_offset_minutes,
    }
}

fn query_local_tz_offset_minutes() -> i32 {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct SystemTimeBias {
            _fields: [u16; 8],
        }
        #[repr(C)]
        struct TimeZoneInformation {
            bias: i32,
            standard_name: [u16; 32],
            standard_date: SystemTimeBias,
            standard_bias: i32,
            daylight_name: [u16; 32],
            daylight_date: SystemTimeBias,
            daylight_bias: i32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetTimeZoneInformation(lpTimeZoneInformation: *mut TimeZoneInformation) -> u32;
        }
        let mut tzi = TimeZoneInformation {
            bias: 0,
            standard_name: [0; 32],
            standard_date: SystemTimeBias { _fields: [0; 8] },
            standard_bias: 0,
            daylight_name: [0; 32],
            daylight_date: SystemTimeBias { _fields: [0; 8] },
            daylight_bias: 0,
        };
        let state = unsafe { GetTimeZoneInformation(&mut tzi) };
        let effective_bias = match state {
            2 => tzi.bias.saturating_add(tzi.daylight_bias),
            1 => tzi.bias.saturating_add(tzi.standard_bias),
            _ => tzi.bias,
        };
        // Win32 Bias 满足 UTC = Local + Bias，因此东区偏移 = -Bias
        (-effective_bias).clamp(-720, 840)
    }
    #[cfg(not(windows))]
    {
        0
    }
}

fn build_auto_theme_cfg_from_store(cfg: &t3k_config::ConfigStore) -> AutoThemeConfig {
    let read_val = |flat: &str, nested: &str| {
        cfg.get_value(flat).or_else(|| cfg.get_value(nested))
    };
    let mut c = AutoThemeConfig::default();
    if let Some(v) = read_val("/general/autoThemeEnabled", "/general/autoTheme/enabled").and_then(|v| v.as_bool()) {
        c.enabled = v;
    }
    if let Some(s) = read_val("/general/autoThemeMode", "/general/autoTheme/mode").and_then(|v| v.as_str().map(str::to_string))
        && let Some(m) = AutoThemeMode::parse(&s)
    {
        c.mode = m;
    }
    if let Some(s) = read_val("/general/autoThemeScope", "/general/autoTheme/scope").and_then(|v| v.as_str().map(str::to_string))
        && let Some(sc) = AutoThemeScope::parse(&s)
    {
        c.scope = sc;
    }
    if let Some(s) = read_val("/general/autoThemeLightTime", "/general/autoTheme/lightTime").and_then(|v| v.as_str().map(str::to_string)) {
        c.light_time = s;
    }
    if let Some(s) = read_val("/general/autoThemeDarkTime", "/general/autoTheme/darkTime").and_then(|v| v.as_str().map(str::to_string)) {
        c.dark_time = s;
    }
    if let Some(s) = read_val("/general/autoThemeCityId", "/general/autoTheme/cityId").and_then(|v| v.as_str().map(str::to_string)) {
        c.city_id = s;
    }
    if let Some(v) = read_val("/general/autoThemeLatitude", "/general/autoTheme/latitude").and_then(|v| v.as_f64()) {
        c.latitude = v;
    }
    if let Some(v) = read_val("/general/autoThemeLongitude", "/general/autoTheme/longitude").and_then(|v| v.as_f64()) {
        c.longitude = v;
    }
    if let Some(v) = read_val("/general/autoThemeSunriseOffsetMin", "/general/autoTheme/sunriseOffsetMin").and_then(|v| v.as_i64()) {
        c.sunrise_offset_min = v as i32;
    }
    if let Some(v) = read_val("/general/autoThemeSunsetOffsetMin", "/general/autoTheme/sunsetOffsetMin").and_then(|v| v.as_i64()) {
        c.sunset_offset_min = v as i32;
    }
    if let Some(b) = read_val(
        "/general/autoThemeSystemRegistryConfirmed",
        "/general/autoTheme/systemRegistryConfirmed",
    )
    .and_then(|v| v.as_bool())
    {
        c.system_registry_confirmed = b;
    }
    c
}

/// 按 `AutoThemeScope` 向 Windows `HKCU\...\Themes\Personalize` 写入深浅主题注册表并广播 `WM_SETTINGCHANGE("ImmersiveColorSet")`。
fn apply_system_personalize_theme_registry(dark: bool, scope: AutoThemeScope, confirmed: bool) -> bool {
    if !confirmed || matches!(scope, AutoThemeScope::Tools3000Only) {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;
        let light_val = if dark { "0" } else { "1" };
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
        let mut changed = false;
        let targets: &[&str] = match scope {
            AutoThemeScope::AppsOnly => &["AppsUseLightTheme"],
            AutoThemeScope::SystemAndApps => &["AppsUseLightTheme", "SystemUsesLightTheme"],
            AutoThemeScope::Tools3000Only => &[],
        };
        for name in targets {
            if std::process::Command::new("reg.exe")
                .creation_flags(CREATE_NO_WINDOW_FLAG)
                .args(["ADD", key, "/v", name, "/t", "REG_DWORD", "/d", light_val, "/f"])
                .output()
                .is_ok_and(|o| o.status.success())
            {
                changed = true;
            }
        }
        if changed {
            #[link(name = "user32")]
            unsafe extern "system" {
                fn SendMessageTimeoutW(
                    hwnd: isize,
                    msg: u32,
                    wparam: usize,
                    lparam: isize,
                    flags: u32,
                    timeout: u32,
                    res: *mut usize,
                ) -> isize;
            }
            const HWND_BROADCAST: isize = 0xFFFF;
            const WM_SETTINGCHANGE_CODE: u32 = 0x001A;
            const SMTO_ABORTIFHUNG_CODE: u32 = 0x0002;
            let wide: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
            let mut out = 0usize;
            unsafe {
                let _ = SendMessageTimeoutW(
                    HWND_BROADCAST,
                    WM_SETTINGCHANGE_CODE,
                    0,
                    wide.as_ptr() as isize,
                    SMTO_ABORTIFHUNG_CODE,
                    1500,
                    &mut out,
                );
            }
        }
        changed
    }
    #[cfg(not(windows))]
    {
        let _ = (dark, scope, confirmed);
        false
    }
}

/// 低频自动日夜主题定时评估器（每 30 秒检查一次；录屏中自动静默避让防画面突变）。
pub(crate) fn poll_auto_theme_schedule_tick(coord: &crate::runtime_wiring::P1RuntimeCoordinator) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST_AUTO_THEME_POLL_MS: AtomicU64 = AtomicU64::new(0);
    let now = crate::runtime_wiring::monotonic_ms();
    let prev = LAST_AUTO_THEME_POLL_MS.load(Ordering::Relaxed);
    if prev != 0 && now.saturating_sub(prev) < 30_000 {
        return;
    }
    LAST_AUTO_THEME_POLL_MS.store(now, Ordering::Relaxed);
    if coord
        .arbitrator()
        .is_silenced(t3k_hooks::input_context_bits::RECORDING)
    {
        return;
    }
    let at_cfg = build_auto_theme_cfg_from_store(coord.config_store());
    if !at_cfg.enabled {
        return;
    }
    let dt = current_local_hms_and_date();
    let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
    let desired_theme = if eval.effective_desired_dark { "dark" } else { "light" };
    let cur_theme = coord
        .config_store()
        .get_value("/general/theme")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "system".to_string());
    if cur_theme != desired_theme {
        let _ = coord
            .config_store()
            .set_value("/general/theme", json!(desired_theme));
        let _ = apply_system_personalize_theme_registry(
            eval.effective_desired_dark,
            at_cfg.scope,
            at_cfg.system_registry_confirmed,
        );
        coord.publish_visual_snapshot_and_broadcast();
    }
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. app.* (8 条) ──────────────────────────────────────────────────────
    let comp = root.compliance();
    let cfg = root.config();
    let upd_dl = root.update_service();
    let dir_dl = data_dir.clone();
    root.register_host_fn("app.downloadUpdate", move |req| {
        let snap = upd_dl.state_snapshot();
        let url = req
            .payload
            .get("downloadUrl")
            .or_else(|| req.payload.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| (!snap.download_url.is_empty()).then_some(snap.download_url.clone()))
            .or_else(|| {
                cfg.get_value("/update/downloadUrl")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .filter(|s| !s.trim().is_empty())
            });
        check_airgap(
            &comp,
            &cfg,
            "app.downloadUpdate",
            url.as_deref().unwrap_or("update.download"),
        )?;
        let Some(dl_url) = url else {
            return Ok(json!({
                "success": false,
                "status": snap.status,
                "error": "no update downloadUrl available; check for updates first",
            }));
        };
        let raw_name = req
            .payload
            .get("assetName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['/', '\\', ':']))
            .map(str::to_string)
            .or_else(|| (!snap.asset_name.is_empty()).then_some(snap.asset_name.clone()))
            .unwrap_or_else(|| {
                dl_url
                    .rsplit('/')
                    .next()
                    .and_then(|seg| seg.split('?').next())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Tools3000-Update.exe")
                    .to_string()
            });
        let updates_dir = dir_dl.join("updates");
        let _ = std::fs::create_dir_all(&updates_dir);
        let dest = updates_dir.join(&raw_name);
        if req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "downloadUrl": dl_url,
                "dest": dest.display().to_string(),
            }));
        }

        let (bytes_written, _) = crate::http_client::download_to_file(&dl_url, &dest, 180_000, 512 * 1024 * 1024)
            .map_err(|e| RpcError::new("UPDATE_DOWNLOAD_FAILED", e))?;
        let actual_sha = t3k_update::compute_file_sha256_hex(&dest)
            .map_err(|e| RpcError::new("UPDATE_HASH_FAILED", e.to_string()))?;

        let mut verified_manifest = false;
        if let (Some(manifest_txt), Some(manifest_sig)) = (
            req.payload.get("manifestText").and_then(Value::as_str),
            req.payload.get("manifestSignature").and_then(Value::as_str),
        ) {
            t3k_update::verify_official_release_manifest(manifest_txt.as_bytes(), manifest_sig)
                .map_err(|e| RpcError::new("UPDATE_SIGNATURE_INVALID", e))?;
            if let Some(exp_sha) =
                t3k_update::extract_expected_sha256_for_asset(manifest_txt, &raw_name)
                && !exp_sha.eq_ignore_ascii_case(&actual_sha)
            {
                let _ = std::fs::remove_file(&dest);
                return Err(RpcError::new(
                    "UPDATE_SHA256_MISMATCH",
                    format!("expected {exp_sha}, got {actual_sha}"),
                ));
            }
            verified_manifest = true;
        } else if let Some(exp_sha) = req.payload.get("expectedSha256").and_then(Value::as_str)
            && !exp_sha.trim().is_empty()
            && !exp_sha.trim().eq_ignore_ascii_case(&actual_sha)
        {
            let _ = std::fs::remove_file(&dest);
            return Err(RpcError::new(
                "UPDATE_SHA256_MISMATCH",
                format!("expected {}, got {actual_sha}", exp_sha.trim()),
            ));
        }

        let _ = cfg.set_value("/update/stagedInstallerPath", json!(dest.display().to_string()));
        let mut next_snap = snap;
        next_snap.status = "downloaded".to_string();
        next_snap.progress = 100;
        upd_dl.set_state(next_snap);
        comp.record_audit("app.downloadUpdate", dest.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "status": "downloaded",
            "stagedInstaller": dest.display().to_string(),
            "bytes": bytes_written,
            "sha256": actual_sha,
            "verifiedManifest": verified_manifest,
        }))
    })?;

    let dir_exp = data_dir.clone();
    let comp_exp = root.compliance();
    root.register_host_fn("app.exportLogs", move |req| {
        let logs_dir = dir_exp.join("logs");
        let audit_file = dir_exp.join("audit").join("audit.jsonl");
        let target_path = req
            .payload
            .get("targetPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_exp.join("exports").join("tools3000_logs_export.txt"));
        if let Some(p) = target_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }
        let mut report = String::new();
        report.push_str("=== Tools3000 Diagnostic Log Export ===\n");
        if logs_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&logs_dir)
        {
            for entry in rd.flatten().take(16) {
                if let Ok(content) = std::fs::read_to_string(entry.path()) {
                    report.push_str(&format!("\n--- {} ---\n", entry.file_name().to_string_lossy()));
                    let start = content.len().saturating_sub(32 * 1024);
                    report.push_str(&content[start..]);
                }
            }
        }
        if audit_file.is_file()
            && let Ok(audit_txt) = std::fs::read_to_string(&audit_file)
        {
            report.push_str("\n--- audit.jsonl ---\n");
            let start = audit_txt.len().saturating_sub(16 * 1024);
            report.push_str(&audit_txt[start..]);
        }
        atomic_write_str(&target_path, &report)
            .map_err(|e| RpcError::new("EXPORT_LOGS_FAILED", e.to_string()))?;
        comp_exp.record_audit("app.exportLogs", target_path.display().to_string(), "ok", "L0");
        Ok(json!({
            "success": true,
            "path": target_path.display().to_string(),
            "bytes": report.len(),
        }))
    })?;

    let comp_inst = root.compliance();
    let cfg_inst = root.config();
    let sd_inst = root.shutdown();
    root.register_host_fn("app.installUpdate", move |req| {
        let installer_path = req
            .payload
            .get("installerPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let staged = if installer_path.is_empty() {
            cfg_inst
                .get_value("/update/stagedInstallerPath")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default()
        } else {
            installer_path.to_string()
        };
        if staged.is_empty() || !std::path::Path::new(&staged).is_file() {
            return Ok(json!({
                "success": false,
                "error": "no verified update installer staged",
            }));
        }
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        comp_inst.record_audit("app.installUpdate", &staged, if dry_run { "dry_run" } else { "launched" }, "L2");
        if dry_run {
            return Ok(json!({
                "success": true,
                "dryRun": true,
                "stagedInstaller": staged,
                "readyToApply": true,
            }));
        }
        let child = std::process::Command::new(&staged)
            .spawn()
            .map_err(|e| RpcError::new("INSTALLER_SPAWN_FAILED", e.to_string()))?;
        let pid = child.id();
        sd_inst.request_manual_quit();
        Ok(json!({
            "success": true,
            "stagedInstaller": staged,
            "installerPid": pid,
            "readyToApply": true,
        }))
    })?;

    let dir_log = data_dir.clone();
    root.register_host_fn("app.openLogDir", move |_req| {
        let p = dir_log.join("logs");
        let _ = std::fs::create_dir_all(&p);
        let _ = open_folder_or_select(&p, false);
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let dir_bak = data_dir.clone();
    root.register_host_fn("app.openPreUpgradeBackupDir", move |_req| {
        let p = dir_bak.join("backups").join("pre_upgrade");
        let _ = std::fs::create_dir_all(&p);
        let _ = open_folder_or_select(&p, false);
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let reg_rst = root.registry();
    let sd_rst = root.shutdown();
    root.register_host_fn("app.restart", move |_req| {
        let pid = reg_rst.spawn_elevated_successor(&[]).ok();
        sd_rst.request_manual_quit();
        Ok(json!({ "accepted": true, "successorPid": pid, "mode": "standard" }))
    })?;

    let cfg_dem = root.config();
    let sync_dem = root.domain_sync();
    let sd_dem = root.shutdown();
    root.register_host_fn("app.restartDemoted", move |_req| {
        let _ = cfg_dem.set_value("/general/runAsAdmin", json!(false));
        sync_dem.flush_pending();
        match crate::elevation::launch_unelevated_successor(&[]) {
            Ok(pid) => {
                sd_dem.request_manual_quit();
                Ok(json!({
                    "ok": true,
                    "success": true,
                    "accepted": true,
                    "successorPid": pid,
                    "mode": "demoted",
                }))
            }
            Err(err) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": false,
                "error": err.to_string(),
                "mode": "demoted",
            })),
        }
    })?;

    let cfg_elv = root.config();
    let sync_elv = root.domain_sync();
    let sd_elv = root.shutdown();
    root.register_host_fn("app.restartElevated", move |_req| {
        match crate::elevation::launch_elevated_successor(&[], false) {
            Ok(()) => {
                let _ = cfg_elv.set_value("/general/runAsAdmin", json!(true));
                sync_elv.flush_pending();
                sd_elv.request_manual_quit();
                Ok(json!({
                    "ok": true,
                    "success": true,
                    "accepted": true,
                    "mode": "elevated",
                }))
            }
            Err(crate::elevation::ElevationLaunchError::Cancelled) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": true,
                "error": "user_cancelled_uac",
                "mode": "elevated",
            })),
            Err(err) => Ok(json!({
                "ok": false,
                "success": false,
                "cancelled": false,
                "error": err.to_string(),
                "mode": "elevated",
            })),
        }
    })?;

    // ── 2. config.* (3 条) ───────────────────────────────────────────────────
    let cfg_cexp = root.config();
    let comp_cexp = root.compliance();
    root.register_host_fn("config.export", move |req| {
        let snap = cfg_cexp.snapshot();
        let pretty = serde_json::to_string_pretty(&snap)
            .map_err(|e| RpcError::new("CONFIG_EXPORT_FAILED", e.to_string()))?;
        if let Some(path) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            atomic_write_str(Path::new(path), &pretty)
                .map_err(|e| RpcError::new("CONFIG_EXPORT_WRITE_FAILED", e.to_string()))?;
            comp_cexp.record_audit("config.export", path, "ok", "L0");
            return Ok(json!({ "success": true, "path": path, "bytes": pretty.len() }));
        }
        Ok(json!({ "success": true, "config": snap, "json": pretty }))
    })?;

    let cfg_cimp = root.config();
    let sync_cimp = root.domain_sync();
    let comp_cimp = root.compliance();
    let dir_cimp = data_dir.clone();
    root.register_host_fn("config.import", move |req| {
        let patch_val = if let Some(path) = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let raw = std::fs::read_to_string(path)
                .map_err(|e| RpcError::new("CONFIG_IMPORT_READ_FAILED", e.to_string()))?;
            serde_json::from_str::<Value>(&raw)
                .map_err(|e| RpcError::new("CONFIG_IMPORT_INVALID_JSON", e.to_string()))?
        } else if let Some(obj) = req.payload.get("config").or_else(|| req.payload.get("patch")) {
            obj.clone()
        } else {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'path' or 'config'"));
        };

        if let Err(err) = comp_cimp.check_merge_patch(&patch_val) {
            comp_cimp.record_audit("config.import", "*", err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }

        let before = cfg_cimp.snapshot();
        let rb = write_rollback_snapshot(&dir_cimp, &before).ok();
        let changed = cfg_cimp
            .merge_patch(&patch_val, "config.import")
            .map_err(|e| RpcError::new("CONFIG_IMPORT_FAILED", e))?;
        if changed {
            sync_cimp.flush_pending();
        }
        comp_cimp.record_audit("config.import", "root", "ok", "L2");
        Ok(json!({
            "success": true,
            "changed": changed,
            "rollbackSeq": rb.map(|r| r.seq),
            "version": cfg_cimp.version(),
        }))
    })?;

    let cfg_crst = root.config();
    let sync_crst = root.domain_sync();
    let comp_crst = root.compliance();
    let dir_crst = data_dir.clone();
    root.register_host_fn("config.reset", move |req| {
        let domain = req
            .payload
            .get("domain")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let ptr = if domain.is_empty() || domain == "/" {
            "/".to_string()
        } else if domain.starts_with('/') {
            domain.to_string()
        } else {
            format!("/{domain}")
        };
        if let Err(err) = comp_crst.check_write_pointer(&ptr) {
            comp_crst.record_audit("config.reset", &ptr, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let before = cfg_crst.snapshot();
        let rb = write_rollback_snapshot(&dir_crst, &before).ok();
        if ptr == "/" {
            let locked = comp_crst.locked_pointers();
            if !locked.is_empty() {
                comp_crst.record_audit("config.reset", "/", "E_POLICY_LOCKED", "L2");
                return Err(RpcError::new(
                    "E_POLICY_LOCKED",
                    "cannot reset root config while GPO policies are locked",
                ));
            }
            let _ = cfg_crst.replace_root(json!({}), "config.reset");
        } else {
            let _ = cfg_crst.set_value(&ptr, json!({}));
        }
        sync_crst.flush_pending();
        comp_crst.record_audit("config.reset", &ptr, "ok", "L2");
        Ok(json!({
            "success": true,
            "pointer": ptr,
            "rollbackSeq": rb.map(|r| r.seq),
        }))
    })?;

    // ── 3. general.* (6 条 + R3 general.getPolicyStatus) ────────────────────
    let cfg_at_apply = root.config();
    let coord_at_apply = root.coordinator();
    let comp_at_apply = root.compliance();
    root.register_host_fn("general.applyAutoThemeNow", move |_req| {
        let at_cfg = build_auto_theme_cfg_from_store(&cfg_at_apply);
        let dt = current_local_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
        let desired_theme = if eval.effective_desired_dark { "dark" } else { "light" };
        if let Err(err) = comp_at_apply.check_write_pointer("/general/theme") {
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let _ = cfg_at_apply.set_value("/general/theme", json!(desired_theme));
        let sys_reg_written = apply_system_personalize_theme_registry(
            eval.effective_desired_dark,
            at_cfg.scope,
            at_cfg.system_registry_confirmed,
        );
        coord_at_apply.publish_visual_snapshot_and_broadcast();
        Ok(json!({
            "success": true,
            "desiredDark": eval.effective_desired_dark,
            "theme": desired_theme,
            "systemRegistryApplied": sys_reg_written,
            "lightMinute": eval.effective_light_minute,
            "darkMinute": eval.effective_dark_minute,
            "polarState": eval.polar_state.as_str(),
        }))
    })?;

    let reg_bfm = root.registry();
    let dir_bfm = data_dir.clone();
    root.register_host_fn("general.browseFileManagerExe", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select File Manager Executable",
            "filters": [{ "label": "Executables (*.exe)", "pattern": "*.exe" }],
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bfm, &dir_bfm, crate::managed_registry::WorkerMode::ShellDialog, job))
    })?;

    let cfg_at_state = root.config();
    root.register_host_fn("general.getAutoThemeState", move |_req| {
        let at_cfg = build_auto_theme_cfg_from_store(&cfg_at_state);
        let dt = current_local_hms_and_date();
        let eval = evaluate_auto_theme_schedule(&at_cfg, &dt);
        Ok(json!({
            "enabled": at_cfg.enabled,
            "mode": at_cfg.mode.as_str(),
            "scope": at_cfg.scope.as_str(),
            "cityId": at_cfg.city_id,
            "desiredDark": eval.effective_desired_dark,
            "lightTime": format_auto_theme_hh_mm(eval.effective_light_minute),
            "darkTime": format_auto_theme_hh_mm(eval.effective_dark_minute),
            "polarState": eval.polar_state.as_str(),
            "systemRegistryConfirmed": at_cfg.system_registry_confirmed,
        }))
    })?;

    let cfg_tfm = root.config();
    let dir_tfm = data_dir.clone();
    root.register_host_fn("general.testFileManager", move |req| {
        let fm_val = cfg_tfm.get_value("/general/fileManager");
        let mut fm_cfg = t3k_dialog::FileManagerLauncher::config_from_json(fm_val.as_ref());
        if let Some(m) = req.payload.get("mode").and_then(Value::as_str) {
            fm_cfg.mode = m.to_string();
        }
        if let Some(p) = req.payload.get("presetId").and_then(Value::as_str) {
            fm_cfg.preset_id = p.to_string();
        }
        if let Some(e) = req
            .payload
            .get("customExePath")
            .or_else(|| req.payload.get("exePath"))
            .and_then(Value::as_str)
        {
            fm_cfg.custom_exe_path = e.to_string();
        }
        if let Some(a) = req.payload.get("customOpenFolderArgs").and_then(Value::as_str) {
            fm_cfg.custom_open_folder_args = a.to_string();
        }
        if let Some(a) = req.payload.get("customSelectFileArgs").and_then(Value::as_str) {
            fm_cfg.custom_select_file_args = a.to_string();
        }
        let test_dir = req
            .payload
            .get("testDir")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| dir_tfm.display().to_string());
        let res = t3k_dialog::FileManagerLauncher::test_configured_manager(&fm_cfg, &test_dir);
        serde_json::to_value(&res).map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let cfg_at_upd = root.config();
    let sync_at_upd = root.domain_sync();
    let comp_at_upd = root.compliance();
    let coord_at_upd = root.coordinator();
    root.register_host_fn("general.updateAutoThemeSettings", move |req| {
        if let Some(obj) = req.payload.as_object() {
            for (k, v) in obj {
                let ptr = format!("/general/{k}");
                check_and_set_pointer(&comp_at_upd, &cfg_at_upd, &sync_at_upd, "general.updateAutoThemeSettings", &ptr, v.clone())?;
            }
        }
        coord_at_upd.publish_visual_snapshot_and_broadcast();
        Ok(json!({ "success": true }))
    })?;

    let cfg_fm_upd = root.config();
    let sync_fm_upd = root.domain_sync();
    let comp_fm_upd = root.compliance();
    root.register_host_fn("general.updateFileManagerConfig", move |req| {
        patch_domain_object(&comp_fm_upd, &cfg_fm_upd, &sync_fm_upd, "/general/fileManager", &req.payload)
    })?;

    let comp_pol = root.compliance();
    let cfg_pol = root.config();
    let dir_pol = data_dir.clone();
    root.register_host_fn("general.getPolicyStatus", move |_req| {
        let dlp = comp_pol.effective_clipboard_dlp_policy(&cfg_pol);
        Ok(json!({
            "airgapMode": comp_pol.is_airgap_mode_enabled(&cfg_pol),
            "lockedPointers": comp_pol.locked_pointers(),
            "clipboardDlp": {
                "disablePersistence": dlp.disable_persistence,
                "ttlSeconds": dlp.ttl_seconds,
                "disableRemoteSync": dlp.disable_remote_sync,
            },
            "auditLogPath": dir_pol.join("audit").join("audit.jsonl").display().to_string(),
        }))
    })?;

    // ── 4. perf.trimMemory & plugins.setEnabled ──────────────────────────────
    let comp_trim = root.compliance();
    let reg_trim = root.registry();
    let sup_trim = root.supervisor();
    root.register_host_fn("perf.trimMemory", move |_req| {
        let before = sample_process_memory_counters();
        // 用户在设置页显式点击「立即释放闲置内存」：绕过节流且允许在 HDD 上完整收缩，
        // 同时向活跃 P2 GpuiHost 与 P3 OverlayHost 广播冷清理请求。
        let trimmed = trim_working_set_guarded(true, true);
        if reg_trim.resident_pid(ResidentRole::GpuiHost).is_some() {
            let _ = reg_trim.send_resident_envelope(
                ResidentRole::GpuiHost,
                &t3k_ipc::HostEnvelope::event("*", "perf:trimMemoryRequested", json!({ "force": true })),
                t3k_ipc::OutboundPriority::Normal,
            );
        }
        if reg_trim.resident_pid(ResidentRole::OverlayHost).is_some() {
            let _ = reg_trim.send_resident_envelope(
                ResidentRole::OverlayHost,
                &t3k_ipc::HostEnvelope::event("overlay", "perf:trimMemoryRequested", json!({ "force": true })),
                t3k_ipc::OutboundPriority::Normal,
            );
        }
        let after = sample_process_memory_counters();
        let cpu_pct = sample_process_cpu_percent();
        comp_trim.record_audit("perf.trimMemory", "self", "ok", "L0");
        Ok(json!({
            "success": true,
            "trimmed": trimmed,
            "beforePrivateMemoryMB": before.private_mb,
            "afterPrivateMemoryMB": after.private_mb,
            "beforeMemoryMB": before.working_set_mb,
            "afterMemoryMB": after.working_set_mb,
            "metrics": {
                "activeDomains": sup_trim.active_domain_count(),
                "pid": std::process::id(),
                "privateMemoryMB": after.private_mb,
                "memoryMB": after.working_set_mb,
                "workingSetBytes": after.working_set_bytes,
                "privateBytes": after.private_bytes,
                "cpuUsage": cpu_pct,
                "cpuPercent": cpu_pct,
            },
        }))
    })?;

    let cfg_plug = root.config();
    let sync_plug = root.domain_sync();
    let comp_plug = root.compliance();
    let coord_plug = root.coordinator();
    let reg_plug = root.registry();
    root.register_host_fn("plugins.setEnabled", move |req| {
        let raw_id = req
            .payload
            .get("id")
            .or_else(|| req.payload.get("pluginId"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing plugin 'id'"))?;
        let enabled = req
            .payload
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let canonical_id = match raw_id.trim().to_ascii_lowercase().as_str() {
            "dialogenhancer" | "dialog_enhancer" => "dialog_enhancer",
            "quicklook" | "quick_look" => "quick_look",
            "remote" | "remote_boost" => "remote_boost",
            "textexpander" | "text_expander" => "text_expander",
            "windowmanager" | "window_manager" => "window_manager",
            "keyboardremapper" | "keyboard_remapper" => "keyboard_remapper",
            "filelocksmith" | "file_locksmith" => "file_locksmith",
            "picasaviewer" | "picasa_viewer" => "picasa_viewer",
            "keycast" => "keycast",
            "clipboard" => "clipboard",
            "spotlight" => "spotlight",
            _ => raw_id.trim(),
        };
        let ptr = format!("/plugins/{canonical_id}/enabled");
        check_and_set_pointer(&comp_plug, &cfg_plug, &sync_plug, "plugins.setEnabled", &ptr, json!(enabled))?;
        // 同步兼容历史别名键（dialogenhancer / remote）及对应域总开关，防止新旧键位脑裂
        match canonical_id {
            "dialog_enhancer" => {
                let _ = cfg_plug.set_value("/plugins/dialogenhancer/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/dialog/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/dialog/enabled");
            }
            "remote_boost" => {
                let _ = cfg_plug.set_value("/plugins/remote/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/remote_boost/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/remote_boost/enabled");
            }
            "spotlight" => {
                let _ = cfg_plug.set_value("/spotlight/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/spotlight/enabled");
            }
            "keycast" => {
                let _ = cfg_plug.set_value("/keycast/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/general/keycastEnabled", json!(enabled));
                sync_plug.on_config_key_changed("/keycast/enabled");
                coord_plug.flush_persisted_config_now();
            }
            "clipboard" => {
                let _ = cfg_plug.set_value("/clipboard/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/clipboard/enabled");
            }
            "quick_look" => {
                let _ = cfg_plug.set_value("/quicklook/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/quickLook/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/quickLook/enabled");
            }
            "text_expander" => {
                let _ = cfg_plug.set_value("/textExpander/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/textExpander/enabled");
            }
            "window_manager" => {
                let _ = cfg_plug.set_value("/windowManager/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/windowManager/enabled");
            }
            "keyboard_remapper" => {
                let _ = cfg_plug.set_value("/keyboardRemapper/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/keyboardRemapper/enabled");
            }
            "picasa_viewer" => {
                let _ = cfg_plug.set_value("/picasa_viewer/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/picasa_viewer/enabled");
            }
            "todo" => {
                let _ = cfg_plug.set_value("/todo/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/todo/enabled");
            }
            "file_locksmith" => {
                let _ = cfg_plug.set_value("/general/shellMenuLocksmithEnabled", json!(enabled));
                let _ = cfg_plug.set_value("/fileLocksmith/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/fileLocksmith/enabled");
            }
            "gesture" => {
                let _ = cfg_plug.set_value("/gesture/enabled", json!(enabled));
                let _ = cfg_plug.set_value("/gesture/paused", json!(false));
                sync_plug.on_config_key_changed("/gesture/enabled");
                for role in [
                    crate::managed_registry::ResidentRole::OverlayHost,
                    crate::managed_registry::ResidentRole::GpuiHost,
                ] {
                    let _ = reg_plug.send_resident_envelope(
                        role,
                        &t3k_ipc::HostEnvelope::event(
                            "gesture",
                            "gesture:stateChanged",
                            json!({ "enabled": enabled, "paused": false }),
                        ),
                        t3k_ipc::OutboundPriority::Normal,
                    );
                }
            }
            "search" => {
                let _ = cfg_plug.set_value("/search/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/search/enabled");
            }
            "capture" => {
                // 严守白名单 #2（录屏与截图解耦）：仅同步 /capture/enabled，不覆写 /features/{screenshot,recording}/enabled
                let _ = cfg_plug.set_value("/capture/enabled", json!(enabled));
                sync_plug.on_config_key_changed("/capture/enabled");
            }
            _ => {}
        }
        coord_plug.sync_hotkeys_from_config();
        let _ = reg_plug.send_resident_envelope(
            crate::managed_registry::ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event(
                "settings",
                "plugins:changed",
                json!({ "id": canonical_id, "enabled": enabled }),
            ),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(json!({ "success": true, "ok": true, "id": canonical_id, "enabled": enabled, "restartRequired": false }))
    })?;

    // ── 5. system.* (11 条) ──────────────────────────────────────────────────
    let reg_bdata = root.registry();
    let dir_bdata = data_dir.clone();
    let ns_bdata = root.namespace().clone();
    root.register_host_fn("system.browseDataDirTarget", move |req| {
        let mut job = json!({
            "mode": "pick_folder",
            "title": "Select Data Directory",
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        let res = dispatch_p4_worker_job(
            &reg_bdata,
            &dir_bdata,
            crate::managed_registry::WorkerMode::ShellDialog,
            job,
        );
        let cancelled = res
            .get("cancelled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let picked = res
            .get("paths")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(Value::as_str)
            .or_else(|| res.get("path").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if cancelled || picked.is_none() {
            return Ok(json!({
                "success": true,
                "cancelled": true,
            }));
        }
        let picked_path = picked.unwrap_or_default();
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_bdata.clone())
            .join(&ns_bdata.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_bdata.clone(),
            raw_target_dir: PathBuf::from(&picked_path),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default: false,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let insp = inspect_target(&input);
        Ok(json!({
            "success": true,
            "cancelled": false,
            "path": picked_path,
            "inspection": insp,
        }))
    })?;

    let reg_bfl = root.registry();
    let dir_bfl = data_dir.clone();
    root.register_host_fn("system.browseFileLocksmithTarget", move |req| {
        let mut job = json!({
            "mode": "open_file",
            "title": "Select File for Locksmith",
        });
        if let Some(p) = req.payload.get("autoSelectPathForTest") {
            job["autoSelectPathForTest"] = p.clone();
        }
        Ok(dispatch_p4_worker_job(&reg_bfl, &dir_bfl, crate::managed_registry::WorkerMode::ShellDialog, job))
    })?;

    root.register_host_fn("system.copyText", move |req| {
        let text = req
            .payload
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'text'"))?;
        copy_unicode_text_safely(text).map_err(|e| RpcError::new("CLIPBOARD_COPY_FAILED", e))?;
        Ok(json!({ "success": true, "chars": text.chars().count() }))
    })?;

    root.register_host_fn("system.getProcessIcons", move |req| {
        let Some(arr) = req.payload.get("processNames").and_then(Value::as_array) else {
            return Ok(json!({
                "success": true,
                "icons": {},
                "paths": {},
            }));
        };
        let (icons_obj, paths_obj) = resolve_process_icons_batch(arr);
        Ok(json!({
            "success": true,
            "icons": Value::Object(icons_obj),
            "paths": Value::Object(paths_obj),
        }))
    })?;

    let caps_rt = root.capabilities();
    root.register_host_fn("system.getRuntimeCapabilities", move |_req| {
        Ok(caps_rt.snapshot().to_json())
    })?;

    let dir_ins = data_dir.clone();
    let ns_ins = root.namespace().clone();
    root.register_host_fn("system.inspectDataDirTarget", move |req| {
        let reset_to_default = req
            .payload
            .get("resetToDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let raw_target = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("targetPath"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !reset_to_default && raw_target.trim().is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'path'"));
        }
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_ins.clone())
            .join(&ns_ins.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_ins.clone(),
            raw_target_dir: PathBuf::from(raw_target),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let res = inspect_target(&input);
        serde_json::to_value(&res).map_err(|e| RpcError::new("SERIALIZE_FAILED", e.to_string()))
    })?;

    let comp_mig = root.compliance();
    let cfg_mig = root.config();
    let sync_mig = root.domain_sync();
    let dir_mig = data_dir.clone();
    let ns_mig = root.namespace().clone();
    let shutdown_mig = root.shutdown();
    root.register_host_fn("system.migrateDataDir", move |req| {
        let requested_mode = req
            .payload
            .get("mode")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase());
        let reset_to_default = requested_mode.as_deref() == Some("reset_default")
            || req
                .payload
                .get("resetToDefault")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let adopt_explicit = requested_mode.as_deref() == Some("adopt")
            || req
                .payload
                .get("adoptExisting")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        let target = req
            .payload
            .get("targetPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !reset_to_default && target.trim().is_empty() {
            return Err(RpcError::new("INVALID_PARAMS", "missing 'targetPath'"));
        }
        let default_dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| dir_mig.clone())
            .join(&ns_mig.prefix);
        let exe_dir = crate::supervisor::resolve_host_bin_dir();
        let detected_portable =
            exe_dir.join("portable.flag").is_file() && !exe_dir.join("unins000.exe").is_file();
        let input = DataDirInspectInput {
            current_dir: dir_mig.clone(),
            raw_target_dir: PathBuf::from(target),
            is_portable: detected_portable
                || req
                    .payload
                    .get("isPortable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            default_dir,
            exe_dir,
            reset_to_default,
            windows_dir: std::env::var_os("SystemRoot").map(PathBuf::from),
            protected_dirs: Vec::new(),
            simulated_target_free_bytes_for_test: req
                .payload
                .get("simulatedTargetFreeBytesForTest")
                .and_then(Value::as_u64),
        };
        let insp = inspect_target(&input);
        let mode = if reset_to_default {
            "reset_default".to_string()
        } else if adopt_explicit || (!insp.ok && insp.can_adopt) || (insp.can_adopt && !insp.can_migrate) {
            "adopt".to_string()
        } else {
            "migrate".to_string()
        };
        let allowed_adopt = mode == "adopt" && insp.can_adopt;
        if !insp.ok && !allowed_adopt {
            let msg = if insp.reason_message.is_empty() {
                insp.reason.clone()
            } else {
                insp.reason_message.clone()
            };
            return Err(RpcError::new("INVALID_DATA_DIR", msg));
        }

        let resolved_target = if mode == "adopt" && !insp.adopt_dir.is_empty() {
            PathBuf::from(&insp.adopt_dir)
        } else {
            PathBuf::from(&insp.effective_target_dir)
        };
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let cleanup_source = if mode == "adopt" {
            false
        } else {
            req.payload
                .get("cleanupSource")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        };
        let job_path =
            std::env::temp_dir().join(format!("Tools3000_migrate_{}.json", std::process::id()));
        let job = DataDirMigrationJob {
            mode: mode.clone(),
            source_dir: dir_mig.clone(),
            target_dir: resolved_target.clone(),
            parent_pid: std::process::id(),
            relaunch_exe: std::env::current_exe().ok(),
            cleanup_source,
            wait_for_parent: !dry_run,
            result_file_path: None,
        };
        write_job_file(&job_path, &job)
            .map_err(|e| RpcError::new("MIGRATE_JOB_WRITE_FAILED", e))?;

        if !dry_run {
            let host_exe = std::env::current_exe()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            let mut cmd = std::process::Command::new(host_exe);
            cmd.args([
                "--migrate-data-dir",
                &job_path.display().to_string(),
                "--namespace",
                &ns_mig.prefix,
            ]);
            cmd.spawn()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            let _ = cfg_mig.set_value(
                "/general/customDataDir",
                json!(resolved_target.display().to_string()),
            );
            sync_mig.on_config_key_changed("/general/customDataDir");
            shutdown_mig.request_manual_quit();
        }

        comp_mig.record_audit(
            "system.migrateDataDir",
            resolved_target.display().to_string(),
            if dry_run { "dry_run" } else { "cold_job_spawned" },
            "L2",
        );
        Ok(json!({
            "success": true,
            "mode": mode,
            "targetDir": resolved_target.display().to_string(),
            "targetPath": resolved_target.display().to_string(),
            "jobFilePath": job_path.display().to_string(),
            "dryRun": dry_run,
            "restartRequired": true,
            "inspect": insp,
        }))
    })?;

    let comp_oext = root.compliance();
    let cfg_oext = root.config();
    root.register_host_fn("system.openExternal", move |req| {
        let target = req
            .payload
            .get("target")
            .or_else(|| req.payload.get("url"))
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'target'"))?;
        let lower = target.trim().to_ascii_lowercase();
        if lower.starts_with("http://") || lower.starts_with("https://") {
            check_airgap(&comp_oext, &cfg_oext, "system.openExternal", target)?;
            open_whitelisted_url(target)?;
            return Ok(json!({ "success": true, "kind": "url" }));
        }
        let p = probe_local_path_nonblocking(target)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_EXTERNAL_FAILED", e))?;
        Ok(json!({ "success": true, "kind": "path" }))
    })?;

    let reg_fl = root.registry();
    let br_fl = root.bridge();
    root.register_host_fn("system.openFileLocksmith", move |req| {
        let target = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let _ = br_fl.dispatch_sync(RpcRequest {
            method: "fileLocksmith.inspect".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": target }),
        });
        Ok(notify_resident(
            &reg_fl,
            &br_fl,
            ResidentRole::OverlayHost,
            "fileLocksmith",
            "show",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    root.register_host_fn("system.openFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select(&p, false).map_err(|e| RpcError::new("OPEN_FOLDER_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let comp_url = root.compliance();
    let cfg_url = root.config();
    root.register_host_fn("system.openUrl", move |req| {
        let url = req
            .payload
            .get("url")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'url'"))?;
        if !url.trim().to_ascii_lowercase().starts_with("ms-settings:") {
            check_airgap(&comp_url, &cfg_url, "system.openUrl", url)?;
        }
        open_whitelisted_url(url)?;
        comp_url.record_audit("system.openUrl", url, "ok", "L0");
        Ok(json!({ "success": true, "url": url }))
    })?;

    Ok(())
}

/// 注册 `system.{getShellMenuConfig, updateShellMenuConfig}` 并与 `ShellIntegrationManager` 联动。
pub(crate) fn register_shell_menu_routes(root: &HostCompositionRoot) -> Result<(), String> {
    let cfg_get = root.config();
    root.register_host_fn("system.getShellMenuConfig", move |_req| {
        Ok(get_domain_object(&cfg_get, "/general/shellMenu"))
    })?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    let ns_upd = root.namespace().clone();
    root.register_host_fn("system.updateShellMenuConfig", move |req| {
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_upd.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let mut resp = patch_domain_object(
            &comp_upd,
            &cfg_upd,
            &sync_upd,
            "/general/shellMenu",
            &req.payload,
        )?;
        let merged = get_domain_object(&cfg_upd, "/general/shellMenu");
        let shell_cfg: ShellContextConfig = serde_json::from_value(merged).unwrap_or_default();
        let exe_path =
            crate::supervisor::resolve_host_bin_dir().join(crate::managed_registry::EXE_HOST_CORE);
        if let Ok(report) =
            ShellIntegrationManager::sync_all_for_config(&shell_cfg, &exe_path, None, dry_run)
            && let Some(obj) = resp.as_object_mut()
        {
            obj.insert("shellSync".to_string(), json!(report));
        }
        Ok(resp)
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_isolation::RuntimeNamespace;

    fn make_sys_test_root(tag: &str) -> HostCompositionRoot {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSysOps_{tag}_{}", std::process::id());
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        HostCompositionRoot::bootstrap(crate::composition::HostBootConfig::for_probe(ns, data_dir))
            .expect("bootstrap")
    }

    #[test]
    fn perf_trim_memory_and_process_icons_return_real_contracts() {
        let root = make_sys_test_root("PerfIcons");

        let trim_resp = root.dispatch_rpc(RpcRequest {
            method: "perf.trimMemory".to_string(),
            trace_id: "t-trim".to_string(),
            payload: json!({}),
        });
        assert!(trim_resp.ok);
        let td = trim_resp.data.unwrap();
        assert_eq!(td["success"], json!(true));
        assert!(td["beforePrivateMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(td["afterPrivateMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(td["beforeMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(td["afterMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(td["metrics"]["workingSetBytes"].as_u64().unwrap_or(0) > 0);

        let icons_resp = root.dispatch_rpc(RpcRequest {
            method: "system.getProcessIcons".to_string(),
            trace_id: "t-icons".to_string(),
            payload: json!({ "processNames": ["explorer.exe", "notepad.exe"] }),
        });
        assert!(icons_resp.ok);
        let id = icons_resp.data.unwrap();
        assert_eq!(id["success"], json!(true));
        assert!(id["icons"].is_object());
        assert!(id["paths"].is_object());
        let explorer_icon = id["icons"]["explorer.exe"].as_str().unwrap_or("");
        assert!(
            explorer_icon.starts_with("data:image/png;base64,iVBORw0KGgo"),
            "explorer.exe must resolve a real PNG DataURL, got: {explorer_icon}"
        );
    }

    #[test]
    fn plugins_set_enabled_syncs_gesture_search_capture_and_hotkey_feature_flags() {
        let root = make_sys_test_root("PlugSync");

        for (id, expected_ptr) in [
            ("gesture", "/gesture/enabled"),
            ("search", "/search/enabled"),
            ("capture", "/capture/enabled"),
        ] {
            let off = root.dispatch_rpc(RpcRequest {
                method: "plugins.setEnabled".to_string(),
                trace_id: format!("ps-{id}-off"),
                payload: json!({ "id": id, "enabled": false }),
            });
            assert!(off.ok);
            assert_eq!(root.config().get_value(expected_ptr), Some(json!(false)));
        }
        assert_eq!(root.config().get_value("/gesture/paused"), Some(json!(false)));
        assert_eq!(
            root.hotkeys()
                .snapshot_entry("Pause Gestures")
                .map(|s| s.feature_enabled),
            Some(false)
        );
        assert_eq!(
            root.hotkeys()
                .snapshot_entry("Toggle Search")
                .map(|s| s.feature_enabled),
            Some(false)
        );
        assert_eq!(
            root.hotkeys()
                .snapshot_entry("Search In Current Folder")
                .map(|s| s.feature_enabled),
            Some(false)
        );
        assert_eq!(
            root.hotkeys()
                .snapshot_entry("Takeover Win+S Search")
                .map(|s| s.feature_enabled),
            Some(false)
        );
        // 严守 DEMAND_START：plugins.setEnabled("search") 绝不唤醒 SearchService
        assert!(
            root.registry()
                .resident_pid(crate::managed_registry::ResidentRole::SearchService)
                .is_none()
        );
    }
}
