//! 多屏硬件亮度双引擎异步合并控制器（1:1 对齐 `main:src/core/display/MonitorBrightnessController.{h,cpp}`）。
//!
//! 架构职责：
//! 1. **按光标点/目标点精准定位显示器**：经 `MonitorFromPoint(screenPt, MONITOR_DEFAULTTONEAREST)` 定位目标屏，
//!    彻底消灭旧版写死 `(0, 0)` 主屏的问题；
//! 2. **内建屏 vs 外接屏硬件识别**：经 `GetDisplayConfigBufferSizes` + `QueryDisplayConfig` +
//!    `DisplayConfigGetDeviceInfo(GET_SOURCE_NAME)` 识别 `INTERNAL`/`LVDS`/`DISPLAYPORT_EMBEDDED`/`UDI_EMBEDDED`；
//! 3. **纯原生双引擎（零 PowerShell 进程风暴）**：
//!    - 内建屏走原生 COM WMI (`ROOT\WMI` `WmiMonitorBrightness` / `WmiMonitorBrightnessMethods::WmiSetBrightness`)；
//!    - 外接屏走缓存 `dxva2.dll` (DDC/CI 高级 `GetMonitorBrightness`/`SetMonitorBrightness`，失败回退低级 VCP `0x10`)；
//! 4. **独立后台工作线程合并连续滚轮请求 + 1500ms 缓存 + 即时预测 OSD 回调**：
//!    滚轮连滚时先按缓存即时回调预测百分比，后台单次合并写入硬件，零卡顿、零进程风暴。

use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, OnceLock};

/// 默认单步亮度调节百分比（与 `main:MonitorBrightnessController.h` 保持 1:1）。
pub const DEFAULT_BRIGHTNESS_STEP_PERCENT: i32 = 5;

/// 硬件亮度状态缓存有效期（毫秒）。
pub const BRIGHTNESS_CACHE_TTL_MS: u64 = 1_500;

/// DDC/CI MCCS 标准 Luminance (亮度) VCP Code。
pub const VCP_CODE_LUMINANCE: u8 = 0x10;

/// 亮度调节完成后向宿主推送 OSD Toast 的回调类型（参数为 `0..=100` 百分比）。
pub type BrightnessFeedbackCallback = Arc<dyn Fn(i32) + Send + Sync>;

/// 硬件亮度调节结果快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BrightnessAdjustResult {
    pub success: bool,
    pub percent: i32,
    pub used_wmi: bool,
}

/// 将亮度百分比钳位至合法区间 `[0, 100]`（下限严格为 `0`）。
#[inline]
pub fn clamp_brightness_percent(value: i32) -> i32 {
    value.clamp(0, 100)
}

/// 按步进偏移计算下一个合法亮度百分比 `[0, 100]`。
#[inline]
pub fn step_brightness_percent(current_percent: i32, delta_percent: i32) -> i32 {
    clamp_brightness_percent(current_percent.saturating_add(delta_percent))
}

/// 将硬件 DDC/CI 原始亮度区间 `[min_raw, max_raw]` 四舍五入映射至 `0..=100` 百分比。
pub fn map_raw_range_to_percent(raw_value: u32, min_raw: u32, max_raw: u32) -> i32 {
    if max_raw <= min_raw {
        return clamp_brightness_percent(raw_value as i32);
    }
    let clamped = raw_value.clamp(min_raw, max_raw);
    let span = (max_raw - min_raw) as u64;
    let offset = (clamped - min_raw) as u64;
    let pct = (offset * 100 + span / 2) / span;
    clamp_brightness_percent(pct as i32)
}

/// 将目标百分比 `0..=100` 四舍五入反映射至硬件 DDC/CI 原始亮度值 `[min_raw, max_raw]`。
pub fn map_percent_to_raw_range(percent: i32, min_raw: u32, max_raw: u32) -> u32 {
    let pct = clamp_brightness_percent(percent) as u64;
    if max_raw <= min_raw {
        return pct as u32;
    }
    let span = (max_raw - min_raw) as u64;
    min_raw + ((pct * span + 50) / 100) as u32
}

/// 解析命令参数中的自定义亮度步长（为空或非法时回退 `DEFAULT_BRIGHTNESS_STEP_PERCENT`）。
pub fn parse_brightness_step_param(param: &str, default_step: i32) -> i32 {
    let trimmed = param.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() {
        return default_step.clamp(1, 100);
    }
    match trimmed.parse::<i32>() {
        Ok(v) if v != 0 => v.unsigned_abs().clamp(1, 100) as i32,
        _ => default_step.clamp(1, 100),
    }
}

/// 格式化亮度 OSD Toast 文案（简体中文 / 英文双语，0 Emoji）。
pub fn format_brightness_osd_label(percent: i32, is_zh: bool) -> String {
    let pct = clamp_brightness_percent(percent);
    if is_zh {
        format!("亮度 {pct}%")
    } else {
        format!("Brightness {pct}%")
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct CachedMonitorState {
    percent: i32,
    min_raw: u32,
    max_raw: u32,
    updated_at_ms: u64,
    has_range: bool,
    is_wmi: bool,
}

#[derive(Default)]
struct BrightnessSharedState {
    has_pending: bool,
    pending_monitor: isize,
    pending_delta: i32,
    pending_callback: Option<BrightnessFeedbackCallback>,
    worker_started: bool,
    stop_requested: bool,
    cache: HashMap<isize, CachedMonitorState>,
}

/// 全局多屏亮度异步合并控制器单例。
pub struct MonitorBrightnessController {
    state: Mutex<BrightnessSharedState>,
    cv: Condvar,
}

impl MonitorBrightnessController {
    /// 获取进程级全局唯一实例。
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<MonitorBrightnessController> = OnceLock::new();
        INSTANCE.get_or_init(|| Self {
            state: Mutex::new(BrightnessSharedState::default()),
            cv: Condvar::new(),
        })
    }

    /// 按屏幕物理坐标 `screen_pt` 异步调节目标显示器亮度。
    ///
    /// - 连续滚轮事件自动按 `HMONITOR` 合并 `pending_delta`；
    /// - 缓存命中（`<= 1500ms`）时立即回调预测百分比，后台工作线程再落盘硬件。
    pub fn adjust_at_point_async(
        &'static self,
        screen_pt: (i32, i32),
        delta_percent: i32,
        on_applied: Option<BrightnessFeedbackCallback>,
    ) -> bool {
        if delta_percent == 0 {
            return false;
        }
        let hmon = win_impl::monitor_from_point_or_primary(screen_pt);
        if hmon == 0 {
            return false;
        }

        let mut instant_preview: Option<(i32, BrightnessFeedbackCallback)> = None;
        let mut need_spawn_worker = false;
        {
            let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if !guard.worker_started {
                guard.worker_started = true;
                guard.stop_requested = false;
                need_spawn_worker = true;
            }
            if guard.has_pending && guard.pending_monitor == hmon {
                guard.pending_delta = guard.pending_delta.saturating_add(delta_percent);
            } else {
                guard.pending_monitor = hmon;
                guard.pending_delta = delta_percent;
                guard.has_pending = true;
            }
            guard.pending_callback = on_applied.clone();

            let now_ms = win_impl::monotonic_tick_ms();
            if let Some(cached) = guard.cache.get(&hmon)
                && now_ms.saturating_sub(cached.updated_at_ms) <= BRIGHTNESS_CACHE_TTL_MS
                && let Some(cb) = on_applied
            {
                let predicted = step_brightness_percent(cached.percent, guard.pending_delta);
                instant_preview = Some((predicted, cb));
            }
        }

        if need_spawn_worker {
            let _ = std::thread::Builder::new()
                .name("t3k-brightness-worker".to_string())
                .spawn(move || self.worker_loop());
        }

        if let Some((pct, cb)) = instant_preview {
            cb(pct);
        }
        self.cv.notify_one();
        true
    }

    fn worker_loop(&'static self) {
        loop {
            let (target_mon, delta, callback) = {
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                while !guard.has_pending && !guard.stop_requested {
                    guard = self.cv.wait(guard).unwrap_or_else(|p| p.into_inner());
                }
                if guard.stop_requested {
                    return;
                }
                let mon = guard.pending_monitor;
                let d = guard.pending_delta;
                let cb = guard.pending_callback.clone();
                guard.has_pending = false;
                guard.pending_delta = 0;
                (mon, d, cb)
            };

            if target_mon == 0 || delta == 0 {
                continue;
            }

            let res = self.adjust_monitor_sync(target_mon, delta);
            if res.success
                && res.percent >= 0
                && let Some(cb) = callback
            {
                let has_more_pending = {
                    let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                    guard.has_pending && guard.pending_monitor == target_mon
                };
                if !has_more_pending {
                    cb(res.percent);
                }
            }
        }
    }

    /// 同步调节指定 `HMONITOR` 亮度（含 1500ms 缓存快速路径与内建/外接双引擎调度）。
    pub fn adjust_monitor_sync(&self, hmon: isize, delta_percent: i32) -> BrightnessAdjustResult {
        let mut result = BrightnessAdjustResult {
            success: false,
            percent: -1,
            used_wmi: false,
        };
        if hmon == 0 || delta_percent == 0 {
            return result;
        }

        let now_ms = win_impl::monotonic_tick_ms();
        let cached_opt = {
            let guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
            guard.cache.get(&hmon).copied().filter(|st| {
                now_ms.saturating_sub(st.updated_at_ms) <= BRIGHTNESS_CACHE_TTL_MS
            })
        };

        if let Some(mut cached) = cached_opt {
            let next_percent = step_brightness_percent(cached.percent, delta_percent);
            let ok = if cached.is_wmi {
                win_impl::set_wmi_brightness(next_percent)
            } else {
                win_impl::set_ddc_brightness(
                    hmon,
                    next_percent,
                    cached.min_raw,
                    cached.max_raw,
                    cached.has_range,
                )
            };
            if ok {
                cached.percent = next_percent;
                cached.updated_at_ms = win_impl::monotonic_tick_ms();
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.cache.insert(hmon, cached);
                result.success = true;
                result.percent = next_percent;
                result.used_wmi = cached.is_wmi;
                return result;
            }
        }

        let prefer_wmi = win_impl::is_internal_display_monitor(hmon);

        let try_wmi = |res: &mut BrightnessAdjustResult| -> bool {
            let Some(cur_pct) = win_impl::query_wmi_brightness() else {
                return false;
            };
            let next_pct = step_brightness_percent(cur_pct, delta_percent);
            if !win_impl::set_wmi_brightness(next_pct) {
                return false;
            }
            let st = CachedMonitorState {
                percent: next_pct,
                min_raw: 0,
                max_raw: 100,
                updated_at_ms: win_impl::monotonic_tick_ms(),
                has_range: true,
                is_wmi: true,
            };
            {
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.cache.insert(hmon, st);
            }
            res.success = true;
            res.percent = next_pct;
            res.used_wmi = true;
            true
        };

        let try_ddc = |res: &mut BrightnessAdjustResult| -> bool {
            let Some((cur_raw, min_raw, max_raw)) = win_impl::query_ddc_brightness(hmon) else {
                return false;
            };
            let cur_pct = map_raw_range_to_percent(cur_raw, min_raw, max_raw);
            let next_pct = step_brightness_percent(cur_pct, delta_percent);
            let has_range = max_raw > min_raw;
            if !win_impl::set_ddc_brightness(hmon, next_pct, min_raw, max_raw, has_range) {
                return false;
            }
            let st = CachedMonitorState {
                percent: next_pct,
                min_raw,
                max_raw,
                updated_at_ms: win_impl::monotonic_tick_ms(),
                has_range,
                is_wmi: false,
            };
            {
                let mut guard = self.state.lock().unwrap_or_else(|p| p.into_inner());
                guard.cache.insert(hmon, st);
            }
            res.success = true;
            res.percent = next_pct;
            res.used_wmi = false;
            true
        };

        if prefer_wmi {
            if try_wmi(&mut result) || try_ddc(&mut result) {
                return result;
            }
        } else if try_ddc(&mut result)
            || (win_impl::monitor_count() <= 1 && try_wmi(&mut result))
        {
            return result;
        }

        t3k_logging::t3k_warn!(
            "[WARN] MonitorBrightnessController: 亮度调节失败 (prefer_wmi={}, delta={})",
            prefer_wmi,
            delta_percent
        );
        result
    }
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::OnceLock;

    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{BOOL, GUID, HRESULT, PCSTR, PCWSTR};

    use super::{
        VCP_CODE_LUMINANCE, clamp_brightness_percent, map_percent_to_raw_range,
    };

    const MONITOR_DEFAULTTOPRIMARY: u32 = 1;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const SM_CMONITORS: i32 = 80;
    const ERROR_SUCCESS: i32 = 0;

    const QDC_ONLY_ACTIVE_PATHS: u32 = 2;
    const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: i32 = 1;

    // DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY 内建屏枚举值
    const DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS: i32 = 6;
    const DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED: i32 = 11;
    const DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED: i32 = 13;
    const DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL: i32 = -2_147_483_648_i32; // 0x80000000

    // COM / WMI 常量
    const COINIT_MULTITHREADED: u32 = 0x0;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106_u32 as i32;
    const RPC_C_AUTHN_WINNT: u32 = 10;
    const RPC_C_AUTHZ_NONE: u32 = 0;
    const RPC_C_AUTHN_LEVEL_CALL: u32 = 3;
    const RPC_C_IMP_LEVEL_IMPERSONATE: u32 = 3;
    const EOAC_NONE: u32 = 0;
    const WBEM_FLAG_FORWARD_ONLY: i32 = 0x20;
    const WBEM_FLAG_RETURN_IMMEDIATELY: i32 = 0x10;

    const VT_I4: u16 = 3;
    const VT_BSTR: u16 = 8;
    const VT_UI1: u16 = 17;
    const VT_INT: u16 = 22;
    const VT_UI4: u16 = 19;

    const CLSID_WBEM_LOCATOR: GUID = GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24);
    const IID_IWBEM_LOCATOR: GUID = GUID::from_u128(0xdc12a687_737f_11cf_884d_00aa004b2e24);

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Luid {
        low_part: u32,
        high_part: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct MonitorInfoExW {
        cb_size: u32,
        rc_monitor: RECT,
        rc_work: RECT,
        dw_flags: u32,
        sz_device: [u16; 32],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathSourceInfo {
        adapter_id: Luid,
        id: u32,
        mode_info_idx: u32,
        status_flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathTargetInfo {
        adapter_id: Luid,
        id: u32,
        mode_info_idx: u32,
        output_technology: i32,
        rotation: i32,
        scaling: i32,
        refresh_rate_num: u32,
        refresh_rate_den: u32,
        scan_line_ordering: i32,
        target_available: i32,
        status_flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigPathInfo {
        source_info: DisplayConfigPathSourceInfo,
        target_info: DisplayConfigPathTargetInfo,
        flags: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigModeInfo {
        info_type: i32,
        id: u32,
        adapter_id: Luid,
        // 对齐 DISPLAYCONFIG_TARGET_MODE (48B, 8B 对齐，与 windows-0.101.0 ABI 严格一致)
        payload: [u64; 6],
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct DisplayConfigDeviceInfoHeader {
        r#type: i32,
        size: u32,
        adapter_id: Luid,
        id: u32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DisplayConfigSourceDeviceName {
        header: DisplayConfigDeviceInfoHeader,
        view_gdi_device_name: [u16; 32],
    }

    const _: () = {
        assert!(std::mem::size_of::<DisplayConfigPathInfo>() == 72);
        assert!(std::mem::size_of::<DisplayConfigModeInfo>() == 64);
        assert!(std::mem::size_of::<DisplayConfigSourceDeviceName>() == 84);
        assert!(std::mem::size_of::<MonitorInfoExW>() == 104);
    };

    #[repr(C)]
    struct PhysicalMonitor {
        handle: *mut c_void,
        desc: [u16; 128],
    }

    /// Win64 (x64 & ARM64) 精确 24 字节 ABI 的 `VARIANT` RAII 封装。
    #[repr(C)]
    struct ScopedVariant {
        vt: u16,
        w_reserved1: u16,
        w_reserved2: u16,
        w_reserved3: u16,
        data: [usize; 2],
    }

    impl ScopedVariant {
        fn new_empty() -> Self {
            let mut v = Self {
                vt: 0,
                w_reserved1: 0,
                w_reserved2: 0,
                w_reserved3: 0,
                data: [0; 2],
            };
            unsafe { VariantInit(&mut v) };
            v
        }

        fn from_i4(val: i32) -> Self {
            let mut v = Self::new_empty();
            v.vt = VT_I4;
            v.data[0] = (val as u32) as usize;
            v
        }

        fn from_ui1(val: u8) -> Self {
            let mut v = Self::new_empty();
            v.vt = VT_UI1;
            v.data[0] = val as usize;
            v
        }

        fn as_brightness_i32(&self) -> Option<i32> {
            match self.vt {
                VT_UI1 => Some((self.data[0] & 0xFF) as i32),
                VT_I4 | VT_UI4 | VT_INT => Some((self.data[0] as u32) as i32),
                _ => None,
            }
        }

        fn as_bstr_ptr(&self) -> Option<*mut u16> {
            if self.vt == VT_BSTR && self.data[0] != 0 {
                Some(self.data[0] as *mut u16)
            } else {
                None
            }
        }
    }

    impl Drop for ScopedVariant {
        fn drop(&mut self) {
            unsafe {
                let _ = VariantClear(self);
            }
        }
    }

    struct ScopedBstr(*mut u16);

    impl ScopedBstr {
        fn new(s: &str) -> Option<Self> {
            let utf16: Vec<u16> = s.encode_utf16().collect();
            let ptr = unsafe { SysAllocStringLen(utf16.as_ptr(), utf16.len() as u32) };
            if ptr.is_null() {
                None
            } else {
                Some(Self(ptr))
            }
        }

        fn as_ptr(&self) -> *mut c_void {
            self.0.cast()
        }
    }

    impl Drop for ScopedBstr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { SysFreeString(self.0) };
                self.0 = null_mut();
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        fn new(raw: *mut c_void) -> Option<Self> {
            if raw.is_null() { None } else { Some(Self(raw)) }
        }

        fn as_raw(&self) -> *mut c_void {
            self.0
        }

        unsafe fn vtable_entry(&self, slot: usize) -> *const c_void {
            unsafe {
                let vtbl = *(self.0 as *const *const *const c_void);
                *vtbl.add(slot)
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                    let release: ReleaseFn = std::mem::transmute(self.vtable_entry(2));
                    let _ = release(self.0);
                }
                self.0 = null_mut();
            }
        }
    }

    struct ScopedComInit {
        ok: bool,
        should_uninit: bool,
    }

    impl ScopedComInit {
        fn enter() -> Self {
            let hr = unsafe { CoInitializeEx(null_mut(), COINIT_MULTITHREADED) };
            if hr >= 0 {
                Self {
                    ok: true,
                    should_uninit: true,
                }
            } else if hr == RPC_E_CHANGED_MODE {
                Self {
                    ok: true,
                    should_uninit: false,
                }
            } else {
                Self {
                    ok: false,
                    should_uninit: false,
                }
            }
        }
    }

    impl Drop for ScopedComInit {
        fn drop(&mut self) {
            if self.should_uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetTickCount64() -> u64;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MonitorFromPoint(pt: POINT, dw_flags: u32) -> *mut c_void;
        fn GetMonitorInfoW(h_monitor: *mut c_void, lpmi: *mut c_void) -> BOOL;
        fn GetSystemMetrics(n_index: i32) -> i32;
        fn GetDisplayConfigBufferSizes(
            flags: u32,
            num_path_array_elements: *mut u32,
            num_mode_info_array_elements: *mut u32,
        ) -> i32;
        fn QueryDisplayConfig(
            flags: u32,
            num_path_array_elements: *mut u32,
            path_array: *mut DisplayConfigPathInfo,
            num_mode_info_array_elements: *mut u32,
            mode_info_array: *mut DisplayConfigModeInfo,
            current_topology_id: *mut u32,
        ) -> i32;
        fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const GUID,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const GUID,
            ppv: *mut *mut c_void,
        ) -> i32;
        fn CoSetProxyBlanket(
            p_proxy: *mut c_void,
            dw_authn_svc: u32,
            dw_authz_svc: u32,
            p_server_princ_name: *const u16,
            dw_authn_level: u32,
            dw_imp_level: u32,
            p_auth_info: *mut c_void,
            dw_capabilities: u32,
        ) -> i32;
    }

    #[link(name = "oleaut32")]
    unsafe extern "system" {
        fn SysAllocStringLen(str_in: *const u16, ui: u32) -> *mut u16;
        fn SysFreeString(bstr_string: *mut u16);
        fn VariantInit(pvarg: *mut ScopedVariant);
        fn VariantClear(pvarg: *mut ScopedVariant) -> i32;
    }

    type FnGetNum = unsafe extern "system" fn(isize, *mut u32) -> i32;
    type FnGetPhys = unsafe extern "system" fn(isize, u32, *mut PhysicalMonitor) -> i32;
    type FnDestroyPhys = unsafe extern "system" fn(u32, *mut PhysicalMonitor) -> i32;
    type FnGetBri = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32, *mut u32) -> i32;
    type FnSetBri = unsafe extern "system" fn(*mut c_void, u32) -> i32;
    type FnGetVcp = unsafe extern "system" fn(*mut c_void, u8, *mut i32, *mut u32, *mut u32) -> i32;
    type FnSetVcp = unsafe extern "system" fn(*mut c_void, u8, u32) -> i32;

    struct Dxva2Api {
        get_num: Option<FnGetNum>,
        get_phys: Option<FnGetPhys>,
        destroy_phys: Option<FnDestroyPhys>,
        get_bri: Option<FnGetBri>,
        set_bri: Option<FnSetBri>,
        get_vcp: Option<FnGetVcp>,
        set_vcp: Option<FnSetVcp>,
    }

    // 函数指针均为进程只读全局地址，可安全跨线程共享
    unsafe impl Send for Dxva2Api {}
    unsafe impl Sync for Dxva2Api {}

    impl Dxva2Api {
        fn get() -> &'static Self {
            static API: OnceLock<Dxva2Api> = OnceLock::new();
            API.get_or_init(|| unsafe {
                let dll: Vec<u16> = "dxva2.dll\0".encode_utf16().collect();
                let Ok(hmod) =
                    LoadLibraryExW(PCWSTR(dll.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                else {
                    return Dxva2Api {
                        get_num: None,
                        get_phys: None,
                        destroy_phys: None,
                        get_bri: None,
                        set_bri: None,
                        get_vcp: None,
                        set_vcp: None,
                    };
                };
                macro_rules! load_fn {
                    ($name:literal, $ty:ty) => {
                        GetProcAddress(hmod, PCSTR($name.as_ptr()))
                            .map(|f| std::mem::transmute::<_, $ty>(f))
                    };
                }
                Dxva2Api {
                    get_num: load_fn!(b"GetNumberOfPhysicalMonitorsFromHMONITOR\0", FnGetNum),
                    get_phys: load_fn!(b"GetPhysicalMonitorsFromHMONITOR\0", FnGetPhys),
                    destroy_phys: load_fn!(b"DestroyPhysicalMonitors\0", FnDestroyPhys),
                    get_bri: load_fn!(b"GetMonitorBrightness\0", FnGetBri),
                    set_bri: load_fn!(b"SetMonitorBrightness\0", FnSetBri),
                    get_vcp: load_fn!(b"GetVCPFeatureAndVCPFeatureReply\0", FnGetVcp),
                    set_vcp: load_fn!(b"SetVCPFeature\0", FnSetVcp),
                }
            })
        }

        fn valid(&self) -> bool {
            self.get_num.is_some()
                && self.get_phys.is_some()
                && self.destroy_phys.is_some()
                && ((self.get_bri.is_some() && self.set_bri.is_some())
                    || (self.get_vcp.is_some() && self.set_vcp.is_some()))
        }
    }

    struct PhysicalMonitorGuard<'a> {
        api: &'a Dxva2Api,
        monitors: Vec<PhysicalMonitor>,
    }

    impl Drop for PhysicalMonitorGuard<'_> {
        fn drop(&mut self) {
            if !self.monitors.is_empty()
                && let Some(destroy) = self.api.destroy_phys
            {
                unsafe {
                    let _ = destroy(self.monitors.len() as u32, self.monitors.as_mut_ptr());
                }
            }
        }
    }

    pub fn monotonic_tick_ms() -> u64 {
        unsafe { GetTickCount64() }
    }

    pub fn monitor_count() -> i32 {
        unsafe { GetSystemMetrics(SM_CMONITORS) }
    }

    pub fn monitor_from_point_or_primary(screen_pt: (i32, i32)) -> isize {
        unsafe {
            let h = MonitorFromPoint(
                POINT {
                    x: screen_pt.0,
                    y: screen_pt.1,
                },
                MONITOR_DEFAULTTONEAREST,
            ) as isize;
            if h != 0 {
                h
            } else {
                MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY) as isize
            }
        }
    }

    fn utf16_cstr_eq_ignore_ascii_case(a: &[u16], b: &[u16]) -> bool {
        let len_a = a.iter().position(|&c| c == 0).unwrap_or(a.len());
        let len_b = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        if len_a != len_b {
            return false;
        }
        a[..len_a]
            .iter()
            .zip(&b[..len_b])
            .all(|(&x, &y)| {
                let lx = if (b'A' as u16..=b'Z' as u16).contains(&x) {
                    x + 32
                } else {
                    x
                };
                let ly = if (b'A' as u16..=b'Z' as u16).contains(&y) {
                    y + 32
                } else {
                    y
                };
                lx == ly
            })
    }

    fn is_internal_output_technology(tech: i32) -> bool {
        matches!(
            tech,
            DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
                | DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
        )
    }

    pub fn is_internal_display_monitor(hmon: isize) -> bool {
        if hmon == 0 {
            return false;
        }
        unsafe {
            let mut mi = MonitorInfoExW {
                cb_size: std::mem::size_of::<MonitorInfoExW>() as u32,
                rc_monitor: RECT::default(),
                rc_work: RECT::default(),
                dw_flags: 0,
                sz_device: [0u16; 32],
            };
            if !GetMonitorInfoW(
                hmon as *mut c_void,
                (&mut mi as *mut MonitorInfoExW).cast::<c_void>(),
            )
            .as_bool()
            {
                return false;
            }

            let mut path_count = 0u32;
            let mut mode_count = 0u32;
            if GetDisplayConfigBufferSizes(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                &mut mode_count,
            ) != ERROR_SUCCESS
                || path_count == 0
            {
                return false;
            }

            let mut paths = vec![DisplayConfigPathInfo::default(); path_count as usize];
            let mut modes = vec![DisplayConfigModeInfo::default(); mode_count.max(1) as usize];
            if QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                null_mut(),
            ) != ERROR_SUCCESS
            {
                return false;
            }

            for path in paths.iter().take(path_count as usize) {
                let mut src_name = DisplayConfigSourceDeviceName {
                    header: DisplayConfigDeviceInfoHeader {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: std::mem::size_of::<DisplayConfigSourceDeviceName>() as u32,
                        adapter_id: path.source_info.adapter_id,
                        id: path.source_info.id,
                    },
                    view_gdi_device_name: [0u16; 32],
                };
                if DisplayConfigGetDeviceInfo(&mut src_name.header) != ERROR_SUCCESS {
                    continue;
                }
                if utf16_cstr_eq_ignore_ascii_case(&src_name.view_gdi_device_name, &mi.sz_device) {
                    return is_internal_output_technology(path.target_info.output_technology);
                }
            }
            false
        }
    }

    fn connect_wmi_namespace() -> Option<ComPtr> {
        unsafe {
            let mut raw_loc: *mut c_void = null_mut();
            let hr = CoCreateInstance(
                &CLSID_WBEM_LOCATOR,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IWBEM_LOCATOR,
                &mut raw_loc,
            );
            if hr < 0 {
                return None;
            }
            let locator = ComPtr::new(raw_loc)?;
            let ns = ScopedBstr::new("ROOT\\WMI")?;

            // IWbemLocator::ConnectServer (vtable 槽位 3)
            type ConnectServerFn = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut c_void,
                *mut c_void,
                *mut c_void,
                i32,
                *mut c_void,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT;
            let connect: ConnectServerFn = std::mem::transmute(locator.vtable_entry(3));
            let mut raw_svc: *mut c_void = null_mut();
            let hr = connect(
                locator.as_raw(),
                ns.as_ptr(),
                null_mut(),
                null_mut(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut raw_svc,
            );
            if hr.is_err() {
                return None;
            }
            let services = ComPtr::new(raw_svc)?;
            let _ = CoSetProxyBlanket(
                services.as_raw(),
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                null(),
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                null_mut(),
                EOAC_NONE,
            );
            Some(services)
        }
    }

    fn wmi_exec_query(services: &ComPtr, wql: &str) -> Option<ComPtr> {
        unsafe {
            let lang = ScopedBstr::new("WQL")?;
            let query = ScopedBstr::new(wql)?;
            // IWbemServices::ExecQuery (vtable 槽位 20)
            type ExecQueryFn = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut c_void,
                i32,
                *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT;
            let exec_query: ExecQueryFn = std::mem::transmute(services.vtable_entry(20));
            let mut raw_enum: *mut c_void = null_mut();
            let hr = exec_query(
                services.as_raw(),
                lang.as_ptr(),
                query.as_ptr(),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                null_mut(),
                &mut raw_enum,
            );
            if hr.is_err() {
                return None;
            }
            ComPtr::new(raw_enum)
        }
    }

    fn wmi_enum_next_one(enumerator: &ComPtr, timeout_ms: i32) -> Option<ComPtr> {
        unsafe {
            // IEnumWbemClassObject::Next (vtable 槽位 4)
            type NextFn = unsafe extern "system" fn(
                *mut c_void,
                i32,
                u32,
                *mut *mut c_void,
                *mut u32,
            ) -> HRESULT;
            let next_fn: NextFn = std::mem::transmute(enumerator.vtable_entry(4));
            let mut raw_obj: *mut c_void = null_mut();
            let mut returned = 0u32;
            let hr = next_fn(
                enumerator.as_raw(),
                timeout_ms,
                1,
                &mut raw_obj,
                &mut returned,
            );
            if hr.is_err() || returned == 0 {
                return None;
            }
            ComPtr::new(raw_obj)
        }
    }

    fn wmi_obj_get(obj: &ComPtr, prop_name: &str) -> Option<ScopedVariant> {
        unsafe {
            let prop_w: Vec<u16> = prop_name.encode_utf16().chain(std::iter::once(0)).collect();
            // IWbemClassObject::Get (vtable 槽位 4)
            type GetFn = unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                i32,
                *mut ScopedVariant,
                *mut i32,
                *mut i32,
            ) -> HRESULT;
            let get_fn: GetFn = std::mem::transmute(obj.vtable_entry(4));
            let mut vt = ScopedVariant::new_empty();
            let hr = get_fn(
                obj.as_raw(),
                prop_w.as_ptr(),
                0,
                &mut vt,
                null_mut(),
                null_mut(),
            );
            if hr.is_ok() { Some(vt) } else { None }
        }
    }

    fn wmi_obj_put(obj: &ComPtr, prop_name: &str, val: &ScopedVariant) -> bool {
        unsafe {
            let prop_w: Vec<u16> = prop_name.encode_utf16().chain(std::iter::once(0)).collect();
            // IWbemClassObject::Put (vtable 槽位 5)
            type PutFn = unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                i32,
                *const ScopedVariant,
                i32,
            ) -> HRESULT;
            let put_fn: PutFn = std::mem::transmute(obj.vtable_entry(5));
            put_fn(obj.as_raw(), prop_w.as_ptr(), 0, val, 0).is_ok()
        }
    }

    pub fn query_wmi_brightness() -> Option<i32> {
        let com = ScopedComInit::enter();
        if !com.ok {
            return None;
        }
        let services = connect_wmi_namespace()?;
        let enumerator = wmi_exec_query(
            &services,
            "SELECT CurrentBrightness FROM WmiMonitorBrightness WHERE Active=TRUE",
        )?;
        let obj = wmi_enum_next_one(&enumerator, 1_000)?;
        let vt = wmi_obj_get(&obj, "CurrentBrightness")?;
        vt.as_brightness_i32().map(clamp_brightness_percent)
    }

    pub fn set_wmi_brightness(target_percent: i32) -> bool {
        let com = ScopedComInit::enter();
        if !com.ok {
            return false;
        }
        let Some(services) = connect_wmi_namespace() else {
            return false;
        };

        unsafe {
            // 1. services->GetObject("WmiMonitorBrightnessMethods") (vtable 槽位 6)
            let Some(cls_name) = ScopedBstr::new("WmiMonitorBrightnessMethods") else {
                return false;
            };
            type GetObjectFn = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                i32,
                *mut c_void,
                *mut *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT;
            let get_obj: GetObjectFn = std::mem::transmute(services.vtable_entry(6));
            let mut raw_cls: *mut c_void = null_mut();
            if get_obj(
                services.as_raw(),
                cls_name.as_ptr(),
                0,
                null_mut(),
                &mut raw_cls,
                null_mut(),
            )
            .is_err()
            {
                return false;
            }
            let Some(cls) = ComPtr::new(raw_cls) else {
                return false;
            };

            // 2. cls->GetMethod("WmiSetBrightness") (vtable 槽位 19)
            let method_w: Vec<u16> = "WmiSetBrightness\0".encode_utf16().collect();
            type GetMethodFn = unsafe extern "system" fn(
                *mut c_void,
                *const u16,
                i32,
                *mut *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT;
            let get_method: GetMethodFn = std::mem::transmute(cls.vtable_entry(19));
            let mut raw_in_def: *mut c_void = null_mut();
            if get_method(
                cls.as_raw(),
                method_w.as_ptr(),
                0,
                &mut raw_in_def,
                null_mut(),
            )
            .is_err()
            {
                return false;
            }
            let Some(in_def) = ComPtr::new(raw_in_def) else {
                return false;
            };

            // 3. 查询活跃显示器实例并取 __RELPATH
            let Some(enumerator) = wmi_exec_query(
                &services,
                "SELECT InstanceName FROM WmiMonitorBrightnessMethods WHERE Active=TRUE",
            ) else {
                return false;
            };
            let Some(inst_obj) = wmi_enum_next_one(&enumerator, 1_000) else {
                return false;
            };
            let Some(vt_path) = wmi_obj_get(&inst_obj, "__RELPATH") else {
                return false;
            };
            let Some(rel_path_bstr) = vt_path.as_bstr_ptr() else {
                return false;
            };

            // 4. in_def->SpawnInstance (vtable 槽位 15)
            type SpawnInstanceFn =
                unsafe extern "system" fn(*mut c_void, i32, *mut *mut c_void) -> HRESULT;
            let spawn_inst: SpawnInstanceFn = std::mem::transmute(in_def.vtable_entry(15));
            let mut raw_in_params: *mut c_void = null_mut();
            if spawn_inst(in_def.as_raw(), 0, &mut raw_in_params).is_err() {
                return false;
            }
            let Some(in_params) = ComPtr::new(raw_in_params) else {
                return false;
            };

            let vt_timeout = ScopedVariant::from_i4(0);
            let _ = wmi_obj_put(&in_params, "Timeout", &vt_timeout);
            let vt_bright = ScopedVariant::from_ui1(clamp_brightness_percent(target_percent) as u8);
            let _ = wmi_obj_put(&in_params, "Brightness", &vt_bright);

            // 5. services->ExecMethod (vtable 槽位 24)
            let Some(method_bstr) = ScopedBstr::new("WmiSetBrightness") else {
                return false;
            };
            type ExecMethodFn = unsafe extern "system" fn(
                *mut c_void,
                *mut c_void,
                *mut c_void,
                i32,
                *mut c_void,
                *mut c_void,
                *mut *mut c_void,
                *mut *mut c_void,
            ) -> HRESULT;
            let exec_method: ExecMethodFn = std::mem::transmute(services.vtable_entry(24));
            let mut raw_out: *mut c_void = null_mut();
            let hr = exec_method(
                services.as_raw(),
                rel_path_bstr.cast(),
                method_bstr.as_ptr(),
                0,
                null_mut(),
                in_params.as_raw(),
                &mut raw_out,
                null_mut(),
            );
            let _out_guard = ComPtr::new(raw_out);
            hr.is_ok()
        }
    }

    pub fn query_ddc_brightness(hmon: isize) -> Option<(u32, u32, u32)> {
        let api = Dxva2Api::get();
        if !api.valid() || hmon == 0 {
            return None;
        }
        let get_num = api.get_num?;
        let get_phys = api.get_phys?;

        unsafe {
            let mut count = 0u32;
            if get_num(hmon, &mut count) == 0 || count == 0 || count > 16 {
                return None;
            }
            let mut guard = PhysicalMonitorGuard {
                api,
                monitors: (0..count)
                    .map(|_| PhysicalMonitor {
                        handle: null_mut(),
                        desc: [0u16; 128],
                    })
                    .collect(),
            };
            if get_phys(hmon, count, guard.monitors.as_mut_ptr()) == 0 {
                return None;
            }

            for pm in &guard.monitors {
                if let Some(get_bri) = api.get_bri {
                    let (mut min_v, mut cur_v, mut max_v) = (0u32, 0u32, 0u32);
                    if get_bri(pm.handle, &mut min_v, &mut cur_v, &mut max_v) != 0 {
                        return Some((cur_v, min_v, max_v));
                    }
                }
                if let Some(get_vcp) = api.get_vcp {
                    let (mut code_type, mut cur_v, mut max_v) = (0i32, 0u32, 0u32);
                    if get_vcp(
                        pm.handle,
                        VCP_CODE_LUMINANCE,
                        &mut code_type,
                        &mut cur_v,
                        &mut max_v,
                    ) != 0
                    {
                        return Some((cur_v, 0, if max_v > 0 { max_v } else { 100 }));
                    }
                }
            }
            None
        }
    }

    pub fn set_ddc_brightness(
        hmon: isize,
        target_percent: i32,
        min_raw: u32,
        max_raw: u32,
        has_range: bool,
    ) -> bool {
        let api = Dxva2Api::get();
        if !api.valid() || hmon == 0 {
            return false;
        }
        let (Some(get_num), Some(get_phys)) = (api.get_num, api.get_phys) else {
            return false;
        };

        unsafe {
            let mut count = 0u32;
            if get_num(hmon, &mut count) == 0 || count == 0 || count > 16 {
                return false;
            }
            let mut guard = PhysicalMonitorGuard {
                api,
                monitors: (0..count)
                    .map(|_| PhysicalMonitor {
                        handle: null_mut(),
                        desc: [0u16; 128],
                    })
                    .collect(),
            };
            if get_phys(hmon, count, guard.monitors.as_mut_ptr()) == 0 {
                return false;
            }

            let target_raw = if has_range {
                map_percent_to_raw_range(target_percent, min_raw, max_raw)
            } else {
                clamp_brightness_percent(target_percent) as u32
            };

            let mut any_ok = false;
            for pm in &guard.monitors {
                if let Some(set_bri) = api.set_bri
                    && set_bri(pm.handle, target_raw) != 0
                {
                    any_ok = true;
                    continue;
                }
                if let Some(set_vcp) = api.set_vcp
                    && set_vcp(pm.handle, VCP_CODE_LUMINANCE, target_raw) != 0
                {
                    any_ok = true;
                }
            }
            any_ok
        }
    }
}

#[cfg(not(windows))]
mod win_impl {
    pub fn monotonic_tick_ms() -> u64 {
        0
    }
    pub fn monitor_count() -> i32 {
        1
    }
    pub fn monitor_from_point_or_primary(_screen_pt: (i32, i32)) -> isize {
        0
    }
    pub fn is_internal_display_monitor(_hmon: isize) -> bool {
        false
    }
    pub fn query_wmi_brightness() -> Option<i32> {
        None
    }
    pub fn set_wmi_brightness(_target_percent: i32) -> bool {
        false
    }
    pub fn query_ddc_brightness(_hmon: isize) -> Option<(u32, u32, u32)> {
        None
    }
    pub fn set_ddc_brightness(
        _hmon: isize,
        _target_percent: i32,
        _min_raw: u32,
        _max_raw: u32,
        _has_range: bool,
    ) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brightness_percent_clamping_allows_zero_lower_bound() {
        assert_eq!(clamp_brightness_percent(-10), 0);
        assert_eq!(clamp_brightness_percent(0), 0);
        assert_eq!(clamp_brightness_percent(50), 50);
        assert_eq!(clamp_brightness_percent(150), 100);
        assert_eq!(step_brightness_percent(3, -5), 0);
        assert_eq!(step_brightness_percent(98, 5), 100);
    }

    #[test]
    fn brightness_raw_range_round_trip_matches_main_rounding() {
        assert_eq!(map_raw_range_to_percent(50, 0, 100), 50);
        assert_eq!(map_raw_range_to_percent(128, 0, 255), 50);
        assert_eq!(map_percent_to_raw_range(50, 0, 255), 128);
        assert_eq!(map_percent_to_raw_range(0, 10, 110), 10);
        assert_eq!(map_percent_to_raw_range(100, 10, 110), 110);
    }

    #[test]
    fn parse_brightness_step_param_consumes_custom_step_and_defaults_to_5() {
        assert_eq!(parse_brightness_step_param("", DEFAULT_BRIGHTNESS_STEP_PERCENT), 5);
        assert_eq!(parse_brightness_step_param("10", DEFAULT_BRIGHTNESS_STEP_PERCENT), 10);
        assert_eq!(parse_brightness_step_param("15%", DEFAULT_BRIGHTNESS_STEP_PERCENT), 15);
        assert_eq!(parse_brightness_step_param("-8", DEFAULT_BRIGHTNESS_STEP_PERCENT), 8);
        assert_eq!(parse_brightness_step_param("bad", DEFAULT_BRIGHTNESS_STEP_PERCENT), 5);
        assert_eq!(format_brightness_osd_label(65, true), "亮度 65%");
        assert_eq!(format_brightness_osd_label(65, false), "Brightness 65%");
    }
}
