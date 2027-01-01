//! `app.*` / `config.*` / `general.*` / `perf.*` / `plugins.*` / `system.*` 补齐路由。

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, c_void};
use std::io::Read;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use t3k_config::rollback::write_rollback_snapshot;
use t3k_extension_sdk::RpcError;
use t3k_system::data_dir_migration::{
    DataDirInspectInput, DataDirMigrationJob, inspect_target, write_job_file,
};
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::{
    sample_process_cpu_percent, sample_process_memory_counters, trim_working_set_guarded,
};

use crate::composition::HostCompositionRoot;
use crate::input_exec::encode_base64_bytes;
use crate::managed_registry::ResidentRole;
use crate::settings_compat_rpc::patch_domain_object;

use super::{
    check_airgap, check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    notify_resident, open_folder_or_select, open_folder_or_select_with_config,
    open_whitelisted_url, probe_local_path_nonblocking,
};

/// 保持外部 `runtime_wiring.rs` 定时评估入口不变，实现已收口至 `auto_theme_ops.rs`（含四元快照无损还原与直接 Win32 注册表 API）。
pub(crate) use super::auto_theme_ops::poll_auto_theme_schedule_tick;

/// 保持 `settings_compat_rpc.rs` 接线入口不变，实现已收口至 `shell_menu_ops.rs`（7 域单源聚合同步 + `showShellContextMenu`/`showFileProperties`）。
pub(crate) use super::shell_menu_ops::register as register_shell_menu_routes;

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

const EXPORT_LOG_MAX_PER_FILE_BYTES: usize = 4 * 1024 * 1024;
const EXPORT_LOG_MAX_TOTAL_BYTES: usize = 24 * 1024 * 1024;

fn read_log_file_untruncated(path: &Path, is_gzip: bool) -> Option<String> {
    let raw = if is_gzip {
        let f = std::fs::File::open(path).ok()?;
        let decoder = flate2::read::GzDecoder::new(f);
        let mut buf = Vec::new();
        let mut limited = decoder.take((EXPORT_LOG_MAX_PER_FILE_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).ok()?;
        buf
    } else {
        let f = std::fs::File::open(path).ok()?;
        let mut buf = Vec::new();
        let mut limited = f.take((EXPORT_LOG_MAX_PER_FILE_BYTES + 1) as u64);
        limited.read_to_end(&mut buf).ok()?;
        buf
    };
    let truncated = raw.len() > EXPORT_LOG_MAX_PER_FILE_BYTES;
    let slice = if truncated {
        &raw[..EXPORT_LOG_MAX_PER_FILE_BYTES]
    } else {
        &raw[..]
    };
    let mut text = String::from_utf8_lossy(slice).into_owned();
    if truncated {
        text.push_str("\n[... truncated at 4MB single-file safety cap ...]\n");
    }
    Some(text)
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // ── 1. app.*（downloadUpdate / installUpdate 已由 update_ops::register 完整注册） ──
    let dir_exp = data_dir.clone();
    let comp_exp = root.compliance();
    let reg_exp = root.registry();
    root.register_host_fn("app.exportLogs", move |req| {
        let logs_dir = dir_exp.join("logs");
        let audit_file = dir_exp.join("audit").join("audit.jsonl");
        let explicit_target = req
            .payload
            .get("targetPath")
            .or_else(|| req.payload.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let target_path = if let Some(p) = explicit_target {
            p
        } else {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let default_name = format!("Tools3000_Logs_{ts}.txt");
            let mut job = json!({
                "mode": "save_file",
                "title": "Export Tools3000 Logs",
                "defaultFileName": default_name,
                "filters": [
                    { "label": "Log Text (*.txt)", "pattern": "*.txt" },
                    { "label": "Log Files (*.log)", "pattern": "*.log" }
                ],
            });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            let dlg = dispatch_p4_worker_job(
                &reg_exp,
                &dir_exp,
                crate::managed_registry::WorkerMode::ShellDialog,
                job,
            );
            let cancelled = dlg
                .get("cancelled")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let picked = dlg
                .get("path")
                .and_then(Value::as_str)
                .or_else(|| {
                    dlg.get("paths")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                })
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            if cancelled || picked.is_none() {
                return Ok(json!({
                    "success": true,
                    "cancelled": true,
                    "path": "",
                    "bytes": 0,
                }));
            }
            picked.unwrap_or_else(|| dir_exp.join("exports").join(default_name))
        };

        if let Some(p) = target_path.parent() {
            let _ = std::fs::create_dir_all(p);
        }

        // 完整收集 logs/*.log、logs/*.log.gz、Tools3000_Service.log 及 audit.jsonl（绝不截断 32KB）
        let mut candidates: Vec<(String, PathBuf, bool)> = Vec::new();
        let mut seen_paths: HashSet<PathBuf> = HashSet::new();
        if logs_dir.is_dir()
            && let Ok(rd) = std::fs::read_dir(&logs_dir)
        {
            let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
            entries.sort();
            for p in entries {
                let fname = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let low = fname.to_ascii_lowercase();
                let is_gz = low.ends_with(".log.gz") || low.ends_with(".txt.gz");
                let is_plain = low.ends_with(".log") || low.ends_with(".txt") || low.ends_with(".jsonl");
                if (is_gz || is_plain) && seen_paths.insert(p.clone()) {
                    candidates.push((fname, p, is_gz));
                }
            }
        }
        for svc_candidate in [
            logs_dir.join("Tools3000_Service.log"),
            dir_exp.join("Tools3000_Service.log"),
        ] {
            if svc_candidate.is_file() && seen_paths.insert(svc_candidate.clone()) {
                candidates.push(("Tools3000_Service.log".to_string(), svc_candidate, false));
            }
        }
        if audit_file.is_file() && seen_paths.insert(audit_file.clone()) {
            candidates.push(("audit.jsonl".to_string(), audit_file, false));
        }

        let mut report = String::new();
        report.push_str("=== Tools3000 Diagnostic Log Export ===\n");
        let mut included_files = 0usize;
        for (label, path, is_gz) in candidates {
            if report.len() >= EXPORT_LOG_MAX_TOTAL_BYTES {
                report.push_str("\n[... total export safety cap 24MB reached ...]\n");
                break;
            }
            if let Some(content) = read_log_file_untruncated(&path, is_gz) {
                report.push_str(&format!("\n--- {label} ---\n"));
                let remain = EXPORT_LOG_MAX_TOTAL_BYTES.saturating_sub(report.len());
                if content.len() <= remain {
                    report.push_str(&content);
                } else {
                    let mut cut = remain;
                    while cut > 0 && !content.is_char_boundary(cut) {
                        cut -= 1;
                    }
                    report.push_str(&content[..cut]);
                    report.push_str("\n[... truncated at 24MB total safety cap ...]\n");
                }
                included_files += 1;
            }
        }
        atomic_write_str(&target_path, &report)
            .map_err(|e| RpcError::new("EXPORT_LOGS_FAILED", e.to_string()))?;
        comp_exp.record_audit("app.exportLogs", target_path.display().to_string(), "ok", "L0");
        Ok(json!({
            "success": true,
            "cancelled": false,
            "path": target_path.display().to_string(),
            "bytes": report.len(),
            "fileCount": included_files,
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
    let ns_dem = root.namespace().prefix.clone();
    root.register_host_fn("app.restartDemoted", move |_req| {
        let _ = cfg_dem.set_value("/general/runAsAdmin", json!(false));
        // 降权重启前正持有高权限：若已开启自启，0 UAC 原地将 HighestAvailable 计划任务切换为普通权限 HKCU Run
        if cfg_dem
            .get_value("/general/autoStart")
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
            && let Ok(exe_path) = std::env::current_exe()
        {
            let _ = crate::autostart_manager::apply_autostart(
                true,
                &exe_path,
                &ns_dem,
                false,
                false,
                false,
                None,
            );
        }
        sync_dem.on_config_key_changed("/general/runAsAdmin");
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
                sync_elv.on_config_key_changed("/general/runAsAdmin");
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
    let ns_cimp = root.namespace().prefix.clone();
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
        } else if let Some(obj) = req
            .payload
            .get("config")
            .or_else(|| req.payload.get("patch"))
            .or_else(|| req.payload.get("data"))
        {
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
            .merge_patch(&patch_val, t3k_config::constants::WILDCARD_NOTIFICATION_KEY)
            .map_err(|e| RpcError::new("CONFIG_IMPORT_FAILED", e))?;
        if patch_val.pointer("/general/autoStart").is_some()
            && let Ok(exe_path) = std::env::current_exe()
        {
            let desired = cfg_cimp
                .get_value("/general/autoStart")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let want_admin = cfg_cimp
                .get_value("/general/runAsAdmin")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if crate::autostart_manager::apply_autostart(
                desired,
                &exe_path,
                &ns_cimp,
                false,
                want_admin,
                false,
                None,
            )
            .is_err()
            {
                let real = crate::autostart_manager::query_autostart_status(
                    &exe_path,
                    &ns_cimp,
                    false,
                    false,
                    want_admin,
                    true,
                );
                let _ = cfg_cimp.set_value("/general/autoStart", json!(real.enabled));
            }
        }
        if changed {
            sync_cimp.on_config_key_changed(t3k_config::constants::WILDCARD_NOTIFICATION_KEY);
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
    let ns_crst = root.namespace().prefix.clone();
    root.register_host_fn("config.reset", move |req| {
        let domain = req
            .payload
            .get("domain")
            .and_then(Value::as_str)
            .unwrap_or("");
        let trimmed = domain.trim().trim_matches('/');
        let ptr = if trimmed.is_empty() {
            "/".to_string()
        } else {
            format!("/{trimmed}")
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
            let _ = cfg_crst.reset();
        } else if ptr == "/search" {
            let preserved_token = cfg_crst
                .get_value("/search/pipeToken")
                .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
            let next_search = match preserved_token {
                Some(tok) => json!({ "pipeToken": tok }),
                None => json!({}),
            };
            let _ = cfg_crst.set_value(&ptr, next_search);
        } else if ptr == "/search/pipeToken" {
            let preserved_token = cfg_crst
                .get_value("/search/pipeToken")
                .and_then(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string));
            if preserved_token.is_none() {
                let _ = cfg_crst.set_value(&ptr, json!(""));
            }
        } else {
            let _ = cfg_crst.set_value(&ptr, json!({}));
        }
        // 重置全局或常规设置时同步清除 OS 开机自启项，杜绝 UI 显示关闭但系统仍自启的假状态
        if (ptr == "/" || ptr == "/general")
            && let Ok(exe_path) = std::env::current_exe()
        {
            let _ = crate::autostart_manager::apply_autostart(
                false,
                &exe_path,
                &ns_crst,
                false,
                false,
                false,
                None,
            );
        }
        sync_crst.on_config_key_changed(t3k_config::constants::WILDCARD_NOTIFICATION_KEY);
        sync_crst.flush_pending();
        comp_crst.record_audit("config.reset", &ptr, "ok", "L2");
        Ok(json!({
            "success": true,
            "pointer": ptr,
            "rollbackSeq": rb.map(|r| r.seq),
        }))
    })?;

    // ── 3. general.*（AutoTheme 3 条已由 auto_theme_ops::register 完整注册） ──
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
    let ns_plug = root.namespace().prefix.clone();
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
                sync_plug.on_config_key_changed("/general/shellMenuLocksmithEnabled");
                sync_plug.on_config_key_changed("/fileLocksmith/enabled");
                let _ = super::shell_menu_ops::sync_shell_integration_from_config(
                    &cfg_plug, &ns_plug, false,
                );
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
        if let Some(init_path) = req
            .payload
            .get("initialPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            job["initialPath"] = json!(init_path);
        }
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
        let pick_folder = req
            .payload
            .get("folder")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut job = json!({
            "mode": if pick_folder { "pick_folder" } else { "open_file" },
            "title": if pick_folder {
                "Select Folder for Locksmith"
            } else {
                "Select File for Locksmith"
            },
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
    let coord_mig = root.coordinator();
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
            // 冷迁移启动前务必先把当前配置落盘刷净，且绝不在 spawn 后继续写旧源目录配置
            coord_mig.flush_persisted_config_now();
            let host_exe = std::env::current_exe()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            let mut cmd = std::process::Command::new(host_exe);
            cmd.args([
                "--migrate-data-dir",
                &job_path.display().to_string(),
                "--namespace",
                &ns_mig.prefix,
            ]);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                const DETACHED_PROCESS: u32 = 0x0000_0008;
                const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
                cmd.creation_flags(DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB);
            }
            cmd.spawn()
                .map_err(|e| RpcError::new("MIGRATE_SPAWN_FAILED", e.to_string()))?;
            // 略延迟 150ms 退出宿主，确保 RPC 响应完整回传给前端
            let sd_delayed = shutdown_mig.clone();
            let _ = std::thread::Builder::new()
                .name("t3k-migrate-quit".into())
                .spawn(move || {
                    std::thread::sleep(Duration::from_millis(150));
                    sd_delayed.request_manual_quit();
                });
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

    let cfg_of = root.config();
    root.register_host_fn("system.openFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        open_folder_or_select_with_config(Some(&cfg_of), &p, false)
            .map_err(|e| RpcError::new("OPEN_FOLDER_FAILED", e))?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_extension_sdk::RpcRequest;
    use t3k_isolation::RuntimeNamespace;

    fn make_sys_test_root(tag: &str) -> HostCompositionRoot {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SYS_TEST_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = SYS_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSysOps_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let _ = std::fs::remove_dir_all(&data_dir);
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

    #[test]
    fn config_import_accepts_pre_parsed_config_object_without_path_reread() {
        let root = make_sys_test_root("CfgImportObj");
        let resp = root.dispatch_rpc(RpcRequest {
            method: "config.import".to_string(),
            trace_id: "ci-obj-1".to_string(),
            payload: json!({
                "config": {
                    "general": {
                        "language": "ja-JP"
                    }
                }
            }),
        });
        assert!(resp.ok, "config.import failed: {:?}", resp);
        assert_eq!(resp.data.unwrap()["success"], json!(true));
        assert_eq!(root.config().get_value("/general/language"), Some(json!("ja-JP")));
    }

    #[test]
    fn config_reset_preserves_search_pipe_token_and_notifies_wildcard() {
        let root = make_sys_test_root("CfgResetToken");
        root.config()
            .set_value("/search/pipeToken", json!("t3k-secret-pipe-token"))
            .unwrap();
        root.config()
            .set_value("/search/maxResults", json!(42))
            .unwrap();
        root.config()
            .set_value("/general/language", json!("fr-FR"))
            .unwrap();

        let observed = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let obs_ref = std::sync::Arc::clone(&observed);
        let _sub = root.config().on_change(move |key| {
            obs_ref.lock().unwrap().push(key.to_string());
        });

        // 1. Reset /search preserves /search/pipeToken while clearing other /search keys
        let rst_search = root.dispatch_rpc(RpcRequest {
            method: "config.reset".to_string(),
            trace_id: "cr-s-1".to_string(),
            payload: json!({ "domain": "search" }),
        });
        assert!(rst_search.ok, "{rst_search:?}");
        assert_eq!(
            root.config().get_value("/search/pipeToken"),
            Some(json!("t3k-secret-pipe-token"))
        );
        assert_eq!(root.config().get_value("/search/maxResults"), None);

        // 1b. Reset "/search/" (trailing slash) normalizes to "/search", avoids creating "" key, and preserves pipeToken
        root.config()
            .set_value("/search/maxResults", json!(88))
            .unwrap();
        let rst_search_slash = root.dispatch_rpc(RpcRequest {
            method: "config.reset".to_string(),
            trace_id: "cr-s-slash".to_string(),
            payload: json!({ "domain": "/search/" }),
        });
        assert!(rst_search_slash.ok, "{rst_search_slash:?}");
        assert_eq!(rst_search_slash.data.unwrap()["pointer"], json!("/search"));
        assert_eq!(
            root.config().get_value("/search/pipeToken"),
            Some(json!("t3k-secret-pipe-token"))
        );
        assert_eq!(root.config().get_value("/search/maxResults"), None);
        assert_eq!(
            root.config()
                .get_value("/search")
                .and_then(|v| v.as_object().and_then(|m| m.get("")).cloned()),
            None
        );

        // 1c. Direct reset on "/search/pipeToken" or "search/pipeToken/" never erases non-empty pipeToken
        for direct in ["/search/pipeToken", "search/pipeToken/"] {
            let rst_tok = root.dispatch_rpc(RpcRequest {
                method: "config.reset".to_string(),
                trace_id: "cr-tok-direct".to_string(),
                payload: json!({ "domain": direct }),
            });
            assert!(rst_tok.ok, "{rst_tok:?}");
            assert_eq!(
                root.config().get_value("/search/pipeToken"),
                Some(json!("t3k-secret-pipe-token"))
            );
        }

        // 2. Reset "/" preserves /search/pipeToken and notifies "*"
        let rst_root = root.dispatch_rpc(RpcRequest {
            method: "config.reset".to_string(),
            trace_id: "cr-r-1".to_string(),
            payload: json!({ "domain": "/" }),
        });
        assert!(rst_root.ok, "{rst_root:?}");
        assert_eq!(
            root.config().get_value("/search/pipeToken"),
            Some(json!("t3k-secret-pipe-token"))
        );
        assert!(
            observed
                .lock()
                .unwrap()
                .iter()
                .any(|k| k == t3k_config::constants::WILDCARD_NOTIFICATION_KEY)
        );
    }

    #[test]
    fn plugins_set_enabled_file_locksmith_syncs_plugin_and_shell_menu_keys() {
        let root = make_sys_test_root("PluginLocksmithSync");
        let off = root.dispatch_rpc(RpcRequest {
            method: "plugins.setEnabled".to_string(),
            trace_id: "fl-1".to_string(),
            payload: json!({ "id": "file_locksmith", "enabled": false }),
        });
        assert!(off.ok, "{off:?}");
        assert_eq!(root.config().get_value("/plugins/file_locksmith/enabled"), Some(json!(false)));
        assert_eq!(root.config().get_value("/general/shellMenuLocksmithEnabled"), Some(json!(false)));
        assert_eq!(root.config().get_value("/fileLocksmith/enabled"), Some(json!(false)));
    }

    #[test]
    fn config_reset_root_and_search_persist_pipe_token_across_reopen() {
        let dir = std::env::temp_dir().join(format!("t3k_sys_reset_reopen_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();

        let mut ns = t3k_isolation::RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSysResetReopen_{}", std::process::id());
        ns.allow_scm_service = false;

        {
            let root = crate::composition::HostCompositionRoot::bootstrap(
                crate::composition::HostBootConfig {
                    namespace: ns,
                    data_dir: dir.clone(),
                    bin_dir: dir.clone(),
                    probe_mode: false,
                },
            )
            .expect("bootstrap non-probe root");
            root.config()
                .set_value("/search/pipeToken", json!("persist-tok-987654"))
                .unwrap();
            root.config()
                .set_value("/search/maxResults", json!(88))
                .unwrap();
            root.config()
                .set_value("/general/theme", json!("dark"))
                .unwrap();
            root.coordinator().flush_persisted_config_now();

            // 1. 重置 /search 后 /search/pipeToken 保留、/search/maxResults 清除并持久落盘
            let r_search = root.dispatch_rpc(RpcRequest {
                method: "config.reset".to_string(),
                trace_id: "cr-reopen-s".to_string(),
                payload: json!({ "domain": "/search" }),
            });
            assert!(r_search.ok, "{r_search:?}");
            assert_eq!(
                root.config().get_value("/search/pipeToken"),
                Some(json!("persist-tok-987654"))
            );
            assert_eq!(root.config().get_value("/search/maxResults"), None);

            // 2. 重置 "/" 后 /search/pipeToken 保留、/general/theme 清除并持久落盘
            let r_root = root.dispatch_rpc(RpcRequest {
                method: "config.reset".to_string(),
                trace_id: "cr-reopen-r".to_string(),
                payload: json!({ "domain": "/" }),
            });
            assert!(r_root.ok, "{r_root:?}");
            root.coordinator().flush_persisted_config_now();
            root.coordinator().shutdown_and_flush(false);
        }

        let (reopened, _) = t3k_config::PersistedConfigManager::open(&dir.join("config")).unwrap();
        assert_eq!(
            reopened.store().get_value("/search/pipeToken"),
            Some(json!("persist-tok-987654"))
        );
        assert_eq!(reopened.store().get_value("/search/maxResults"), None);
        assert_eq!(reopened.store().get_value("/general/theme"), None);
        reopened.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
