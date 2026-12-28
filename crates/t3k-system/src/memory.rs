//! 系统物理内存修剪、低内存资源通知、进程内存/CPU 遥测与静默水位守卫 (`memory.rs`)。
//!
//! 严格遵循 Tools3000 冷路径退场修剪原则：
//! - 绝不在 1000Hz 键鼠钩子、打字流或 60FPS 渲染循环中调用 `trim_working_set_guarded`；
//! - 机械硬盘 (HDD) 专项保护：`allow_hdd_eviction == false` 时仅紧缩进程堆，严禁强刷 `pagefile.sys`；
//! - 仅用户显式点击「立即释放闲置内存」传入 `(true, true)`；
//! - 级联修剪严格排除 `Tools3000_Service.exe` 搜索服务，仅触及白名单 UI 宿主子进程。

use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::fs_atomic::is_path_on_rotational_disk;
use crate::resource_profile::AdaptiveResourceBudgets;

const TRIM_THROTTLE_INTERVAL_MS: u64 = 2_000;

static LAST_TRIM_TICK_MS: AtomicU64 = AtomicU64::new(0);

#[cfg(windows)]
#[repr(C)]
#[derive(Default)]
struct ProcessMemoryCountersEx {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
    private_usage: usize,
}

#[cfg(windows)]
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTimeRaw {
    dw_low_date_time: u32,
    dw_high_date_time: u32,
}

#[cfg(windows)]
impl FileTimeRaw {
    fn to_u64(self) -> u64 {
        (u64::from(self.dw_high_date_time) << 32) | u64::from(self.dw_low_date_time)
    }
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetTickCount64() -> u64;
    fn GetProcessHeap() -> *mut c_void;
    fn HeapCompact(hHeap: *mut c_void, dwFlags: u32) -> usize;
    fn GetWindowsDirectoryW(lpBuffer: *mut u16, uSize: u32) -> u32;
    fn SetProcessWorkingSetSizeEx(
        hProcess: *mut c_void,
        dwMinimumWorkingSetSize: usize,
        dwMaximumWorkingSetSize: usize,
        Flags: u32,
    ) -> i32;
    fn K32EmptyWorkingSet(hProcess: *mut c_void) -> i32;
    fn K32GetProcessMemoryInfo(
        Process: *mut c_void,
        ppsmemCounters: *mut ProcessMemoryCountersEx,
        cb: u32,
    ) -> i32;
    fn CreateMemoryResourceNotification(NotificationType: i32) -> *mut c_void;
    fn QueryMemoryResourceNotification(
        ResourceNotificationHandle: *mut c_void,
        ResourceState: *mut i32,
    ) -> i32;
    fn GetProcessTimes(
        hProcess: *mut c_void,
        lpCreationTime: *mut FileTimeRaw,
        lpExitTime: *mut FileTimeRaw,
        lpKernelTime: *mut FileTimeRaw,
        lpUserTime: *mut FileTimeRaw,
    ) -> i32;
    fn GetSystemTimes(
        lpIdleTime: *mut FileTimeRaw,
        lpKernelTime: *mut FileTimeRaw,
        lpUserTime: *mut FileTimeRaw,
    ) -> i32;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
    fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
    fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut ProcessEntry32W) -> i32;
}

#[cfg(windows)]
#[repr(C)]
struct ProcessEntry32W {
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
impl Default for ProcessEntry32W {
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

/// 进程内存实时采样快照。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ProcessMemorySample {
    pub working_set_bytes: u64,
    pub private_bytes: u64,
    pub working_set_mb: f64,
    pub private_mb: f64,
}

/// 采样当前进程实时物理工作集 (`WorkingSetSize`) 与私有提交 (`PrivateUsage`)。
pub fn sample_process_memory_counters() -> ProcessMemorySample {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::GetCurrentProcess;
        let mut pmc = ProcessMemoryCountersEx {
            cb: std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            ..Default::default()
        };
        let proc_h = unsafe { GetCurrentProcess() };
        let ok = unsafe {
            K32GetProcessMemoryInfo(
                proc_h.0,
                &mut pmc,
                std::mem::size_of::<ProcessMemoryCountersEx>() as u32,
            )
        };
        if ok != 0 {
            let ws = pmc.working_set_size as u64;
            let priv_b = if pmc.private_usage > 0 {
                pmc.private_usage as u64
            } else {
                pmc.pagefile_usage as u64
            };
            const MIB: f64 = 1024.0 * 1024.0;
            return ProcessMemorySample {
                working_set_bytes: ws,
                private_bytes: priv_b,
                working_set_mb: ((ws as f64 / MIB) * 10.0).round() / 10.0,
                private_mb: ((priv_b as f64 / MIB) * 10.0).round() / 10.0,
            };
        }
    }
    ProcessMemorySample::default()
}

/// 采样当前进程 CPU 占用率百分比（基于前后两次 `GetProcessTimes` vs `GetSystemTimes` 差值）。
pub fn sample_process_cpu_percent() -> f64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::GetCurrentProcess;
        #[derive(Default, Clone, Copy)]
        struct CpuSample {
            proc_100ns: u64,
            sys_100ns: u64,
            initialized: bool,
        }
        static PREV: OnceLock<Mutex<CpuSample>> = OnceLock::new();
        let mut c = FileTimeRaw::default();
        let mut e = FileTimeRaw::default();
        let mut k = FileTimeRaw::default();
        let mut u = FileTimeRaw::default();
        let mut si = FileTimeRaw::default();
        let mut sk = FileTimeRaw::default();
        let mut su = FileTimeRaw::default();
        let ok_p = unsafe {
            GetProcessTimes(GetCurrentProcess().0, &mut c, &mut e, &mut k, &mut u) != 0
        };
        let ok_s = unsafe { GetSystemTimes(&mut si, &mut sk, &mut su) != 0 };
        if !ok_p || !ok_s {
            return 0.0;
        }
        let proc_now = k.to_u64().saturating_add(u.to_u64());
        let sys_now = sk.to_u64().saturating_add(su.to_u64());
        let lock = PREV.get_or_init(|| Mutex::new(CpuSample::default()));
        let mut prev = lock.lock().unwrap_or_else(|p| p.into_inner());
        let pct = if prev.initialized && sys_now > prev.sys_100ns {
            let dp = proc_now.saturating_sub(prev.proc_100ns) as f64;
            let ds = sys_now.saturating_sub(prev.sys_100ns) as f64;
            ((dp / ds) * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        *prev = CpuSample {
            proc_100ns: proc_now,
            sys_100ns: sys_now,
            initialized: true,
        };
        (pct * 10.0).round() / 10.0
    }
    #[cfg(not(windows))]
    {
        0.0
    }
}

/// 探测系统盘是否为机械旋转磁盘 (HDD)，进程级缓存 0 热路径 I/O。
pub fn is_system_drive_rotational() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| {
        #[cfg(windows)]
        {
            let mut win_dir = [0u16; 260];
            let len = unsafe { GetWindowsDirectoryW(win_dir.as_mut_ptr(), win_dir.len() as u32) };
            if len > 0 && (len as usize) < win_dir.len() {
                let s = String::from_utf16_lossy(&win_dir[..len as usize]);
                return is_path_on_rotational_disk(Path::new(&s));
            }
        }
        false
    })
}

/// 纯函数：判定给定系统盘介质与显式允许标记下是否允许驱逐工作集至页面文件。
#[inline]
pub const fn should_evict_working_set_to_pagefile(
    is_rotational_system_drive: bool,
    allow_hdd_eviction: bool,
) -> bool {
    allow_hdd_eviction || !is_rotational_system_drive
}

/// 纯函数：判定给定后代进程名是否允许被级联修剪（严格排除 `Tools3000_Service.exe`）。
pub fn should_trim_descendant_process(exe_name: &str) -> bool {
    let base = exe_name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(exe_name)
        .trim();
    if base.eq_ignore_ascii_case("Tools3000_Service.exe") {
        return false;
    }
    base.eq_ignore_ascii_case("Tools3000_GpuiHost.exe")
        || base.eq_ignore_ascii_case("Tools3000_Overlay.exe")
}

/// 安全紧缩当前进程默认堆（不遍历第三方私有堆，避免跨线程 `HEAP_NO_SERIALIZE` 崩溃）。
pub fn compact_process_heaps() -> bool {
    #[cfg(windows)]
    {
        let heap = unsafe { GetProcessHeap() };
        if !heap.is_null() {
            unsafe {
                let _ = HeapCompact(heap, 0);
            }
            return true;
        }
        false
    }
    #[cfg(not(windows))]
    {
        true
    }
}

/// 封装 `CreateMemoryResourceNotification(LowMemoryResourceNotification)`。
///
/// 返回的原始 Win32 HANDLE 可直接传入 `WaitForSingleObject` / `MsgWaitForMultipleObjectsEx`
/// 并在不再使用时经 `close_low_memory_notification` 释放。
pub fn create_low_memory_notification() -> Option<isize> {
    #[cfg(windows)]
    {
        // LowMemoryResourceNotification = 0
        let h = unsafe { CreateMemoryResourceNotification(0) };
        if h.is_null() || h == (-1isize as *mut c_void) {
            None
        } else {
            Some(h as isize)
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 查询低内存通知句柄当前是否处于触发状态。
pub fn query_low_memory_notification(handle: isize) -> bool {
    if handle == 0 || handle == -1 {
        return false;
    }
    #[cfg(windows)]
    {
        let mut state: i32 = 0;
        let ok = unsafe { QueryMemoryResourceNotification(handle as *mut c_void, &mut state) };
        ok != 0 && state != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// 释放 `create_low_memory_notification` 返回的句柄。
pub fn close_low_memory_notification(handle: isize) {
    if handle == 0 || handle == -1 {
        return;
    }
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{CloseHandle, HANDLE};
        let _ = CloseHandle(HANDLE(handle as *mut c_void));
    }
}

/// 重置节流计时器（仅限单元测试使用）。
pub fn reset_trim_throttle_for_testing() {
    LAST_TRIM_TICK_MS.store(0, Ordering::Release);
}

/// 受保护的物理内存工作集修剪（2000ms 节流 + HDD 零换页保护 + 白名单后代级联）。
///
/// - `force`: 为 `true` 时绕过 2000ms 节流（用于主动释放或设备销毁后）；
/// - `allow_hdd_eviction`: 后台自动修剪必须传 `false`（HDD 仅紧缩堆不强刷 `pagefile.sys`）；
///   仅用户在设置页手动点击「立即释放闲置内存」传入 `(true, true)`。
pub fn trim_working_set_guarded(force: bool, allow_hdd_eviction: bool) -> bool {
    #[cfg(windows)]
    {
        let now = unsafe { GetTickCount64() };
        if !force {
            let mut last = LAST_TRIM_TICK_MS.load(Ordering::Relaxed);
            loop {
                if last != 0 && now >= last && (now - last) < TRIM_THROTTLE_INTERVAL_MS {
                    return false;
                }
                match LAST_TRIM_TICK_MS.compare_exchange_weak(
                    last,
                    now,
                    Ordering::AcqRel,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => break,
                    Err(cur) => last = cur,
                }
            }
        } else {
            LAST_TRIM_TICK_MS.store(now, Ordering::Release);
        }

        let _ = compact_process_heaps();
        let on_hdd = is_system_drive_rotational();
        if !should_evict_working_set_to_pagefile(on_hdd, allow_hdd_eviction) {
            return true;
        }

        trim_current_and_descendants_os();
        true
    }
    #[cfg(not(windows))]
    {
        let _ = (force, allow_hdd_eviction);
        true
    }
}

#[cfg(windows)]
fn trim_current_and_descendants_os() {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        PROCESS_SET_QUOTA,
    };

    let h_cur = unsafe { GetCurrentProcess() };
    unsafe {
        let _ = SetProcessWorkingSetSizeEx(h_cur.0, usize::MAX, usize::MAX, 0);
        let _ = K32EmptyWorkingSet(h_cur.0);
    }

    // 级联修剪符合白名单的后代 UI 宿主子进程（严格排除 Tools3000_Service.exe）
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    let cur_pid = unsafe { GetCurrentProcessId() };
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap == INVALID_HANDLE_VALUE.0 {
        return;
    }

    let mut entries: Vec<(u32, u32, String)> = Vec::new();
    let mut pe = ProcessEntry32W::default();
    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            let end = pe
                .sz_exe_file
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(pe.sz_exe_file.len());
            let name = String::from_utf16_lossy(&pe.sz_exe_file[..end]);
            entries.push((pe.th32_process_id, pe.th32_parent_process_id, name));
            pe.dw_size = std::mem::size_of::<ProcessEntry32W>() as u32;
            if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                break;
            }
        }
    }
    unsafe {
        let _ = CloseHandle(HANDLE(snap));
    }

    let mut queue = vec![cur_pid];
    let mut head = 0usize;
    let mut targets = Vec::new();
    while head < queue.len() {
        let parent = queue[head];
        head += 1;
        for (pid, ppid, name) in &entries {
            if *ppid == parent
                && *pid != 0
                && *pid != cur_pid
                && should_trim_descendant_process(name)
                && !targets.contains(pid)
            {
                targets.push(*pid);
                queue.push(*pid);
            }
        }
    }

    for pid in targets {
        if let Ok(h) = unsafe {
            OpenProcess(PROCESS_SET_QUOTA | PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
        } {
            unsafe {
                let _ = SetProcessWorkingSetSizeEx(h.0, usize::MAX, usize::MAX, 0);
                let _ = K32EmptyWorkingSet(h.0);
                let _ = CloseHandle(h);
            }
        }
    }
}

/// 静默水位守卫 (`QuietIdleWatermarkGuard`)。
///
/// 仅当：
/// 1. 非活跃繁忙状态 (`!is_busy`)；
/// 2. 距离最近用户交互已达 `idle_threshold_ms`（匹配 `overlay_compositor_idle_release_ms`：15s/25s/45s）；
/// 3. 距离上次自动修剪已达 `cooldown_ms`；
/// 4. 当前私有工作集超过 `max(baseline_private_ws, watermark_bytes)` 水位；
///
/// 方可执行冷路径 `trim_working_set_guarded(false, false)`（HDD 自动零换页）。
pub struct QuietIdleWatermarkGuard {
    idle_threshold_ms: u64,
    watermark_bytes: u64,
    cooldown_ms: u64,
    is_hdd: AtomicBool,
    last_activity_ms: AtomicU64,
    last_trim_ms: AtomicU64,
    baseline_private_ws_bytes: AtomicU64,
}

impl QuietIdleWatermarkGuard {
    pub fn new(
        idle_threshold_ms: u64,
        watermark_bytes: u64,
        cooldown_ms: u64,
        is_hdd: bool,
    ) -> Self {
        Self {
            idle_threshold_ms,
            watermark_bytes,
            cooldown_ms,
            is_hdd: AtomicBool::new(is_hdd),
            last_activity_ms: AtomicU64::new(0),
            last_trim_ms: AtomicU64::new(0),
            baseline_private_ws_bytes: AtomicU64::new(0),
        }
    }

    pub fn from_budgets(budgets: &AdaptiveResourceBudgets, system_drive_rotational: bool) -> Self {
        Self::new(
            u64::from(budgets.overlay_compositor_idle_release_ms),
            budgets.idle_private_ws_watermark_bytes,
            budgets.idle_trim_cooldown_ms,
            system_drive_rotational,
        )
    }

    #[inline]
    pub fn record_activity(&self, now_ms: u64) {
        self.last_activity_ms.store(now_ms, Ordering::Release);
    }

    #[inline]
    pub fn set_baseline_private_ws(&self, bytes: u64) {
        self.baseline_private_ws_bytes
            .store(bytes, Ordering::Release);
    }

    #[inline]
    pub fn baseline_private_ws(&self) -> u64 {
        self.baseline_private_ws_bytes.load(Ordering::Acquire)
    }

    #[inline]
    pub fn idle_threshold_ms(&self) -> u64 {
        self.idle_threshold_ms
    }

    #[inline]
    pub fn watermark_bytes(&self) -> u64 {
        self.watermark_bytes
    }

    #[inline]
    pub fn is_hdd(&self) -> bool {
        self.is_hdd.load(Ordering::Acquire)
    }

    /// 评估当前时刻是否满足静默水位修剪条件（无副作用纯判断）。
    pub fn should_trim_now(
        &self,
        now_ms: u64,
        current_private_ws_bytes: u64,
        is_busy: bool,
    ) -> bool {
        if is_busy {
            return false;
        }
        let last_act = self.last_activity_ms.load(Ordering::Acquire);
        if last_act > 0 && now_ms.saturating_sub(last_act) < self.idle_threshold_ms {
            return false;
        }
        let last_trim = self.last_trim_ms.load(Ordering::Acquire);
        if last_trim > 0 && now_ms.saturating_sub(last_trim) < self.cooldown_ms {
            return false;
        }
        let effective_watermark = self
            .watermark_bytes
            .max(self.baseline_private_ws_bytes.load(Ordering::Acquire));
        current_private_ws_bytes > effective_watermark
    }

    /// 满足静默水位条件时触发冷路径修剪（始终传 `allow_hdd_eviction = false` 保护机械盘）。
    pub fn maybe_trim(
        &self,
        now_ms: u64,
        current_private_ws_bytes: u64,
        is_busy: bool,
    ) -> bool {
        if !self.should_trim_now(now_ms, current_private_ws_bytes, is_busy) {
            return false;
        }
        self.last_trim_ms.store(now_ms, Ordering::Release);
        if self.is_hdd.load(Ordering::Acquire) {
            let _ = compact_process_heaps();
            return true;
        }
        trim_working_set_guarded(false, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdd_zero_pagefile_eviction_policy_matches_main_contract() {
        // HDD + allow_hdd_eviction=false -> 严禁驱逐至页面文件
        assert!(!should_evict_working_set_to_pagefile(true, false));
        // HDD + allow_hdd_eviction=true (用户手动点击立即清理) -> 允许完整修剪
        assert!(should_evict_working_set_to_pagefile(true, true));
        // SSD 两种模式均允许
        assert!(should_evict_working_set_to_pagefile(false, false));
        assert!(should_evict_working_set_to_pagefile(false, true));
    }

    #[test]
    fn descendant_trim_whitelist_strictly_excludes_search_service() {
        assert!(!should_trim_descendant_process("Tools3000_Service.exe"));
        assert!(!should_trim_descendant_process(
            r"C:\Program Files\Tools3000\Tools3000_Service.exe"
        ));
        assert!(should_trim_descendant_process("Tools3000_GpuiHost.exe"));
        assert!(should_trim_descendant_process("Tools3000_Overlay.exe"));
        assert!(!should_trim_descendant_process("notepad.exe"));
    }

    #[test]
    fn low_memory_notification_handle_lifecycle_works() {
        if let Some(h) = create_low_memory_notification() {
            assert_ne!(h, 0);
            let _ = query_low_memory_notification(h);
            close_low_memory_notification(h);
        }
    }

    #[test]
    fn quiet_idle_watermark_guard_blocks_busy_and_sub_watermark_and_fires_on_idle_spike() {
        let guard = QuietIdleWatermarkGuard::new(15_000, 10 * 1024 * 1024, 45_000, true);
        guard.set_baseline_private_ws(12 * 1024 * 1024);
        guard.record_activity(10_000);

        // 活跃繁忙期绝不触发
        assert!(!guard.should_trim_now(40_000, 64 * 1024 * 1024, true));
        // 未满 15s 空闲窗口不触发
        assert!(!guard.should_trim_now(20_000, 64 * 1024 * 1024, false));
        // 低于基线水位 (12MB) 不触发
        assert!(!guard.should_trim_now(30_000, 11 * 1024 * 1024, false));
        // 满空闲且超过水位 -> 允许触发
        assert!(guard.should_trim_now(30_000, 20 * 1024 * 1024, false));
        assert!(guard.maybe_trim(30_000, 20 * 1024 * 1024, false));
        // 冷却期 (45s) 内不重复触发
        assert!(!guard.should_trim_now(50_000, 20 * 1024 * 1024, false));
        // 冷却期满后恢复允许
        assert!(guard.should_trim_now(80_000, 20 * 1024 * 1024, false));
    }

    #[test]
    fn sample_process_memory_counters_returns_non_zero_working_set() {
        let sample = sample_process_memory_counters();
        assert!(sample.working_set_bytes > 0);
        assert!(sample.working_set_mb > 0.0);
    }
}
