//! 搜索服务 3 条后台守护线程：USN 增量监听、内存策略看门狗与 `WM_DEVICECHANGE` 热插拔安全弹出监听。
//!
//! 设计红线：
//! - 全部线程均监听 `state.is_running` 与 `state.scm.is_stop_signaled()`，停机时 `<300ms` 优雅退出；
//! - `DBT_DEVICEQUERYREMOVE` 在 `<50ms` 内调用 `VolumeIndex::release_volume_handle_for_removal()` 放行 USB 安全弹出；
//! - 内存修剪仅在空闲期冷路径执行，绝不在活跃查询期抢占锁或抖动工作集。

use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::GetDriveTypeW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_WNDPROC, GetMessageW,
    HWND_MESSAGE, PostMessageW, PostQuitMessage, SetWindowLongPtrW, TranslateMessage, WM_CLOSE,
    WM_DESTROY, WM_DEVICECHANGE,
};
use windows::core::PCWSTR;

use crate::content::policy::ContentPlanInvalidationReason;
use crate::index::mft_usn::VolumeIndex;
use crate::index::volume_mount::{
    DRIVE_FIXED_TYPE, DRIVE_RAMDISK_TYPE, DRIVE_REMOVABLE_TYPE, make_drive_volume_descriptor,
};
use crate::ipc::dispatch::ServiceRuntimeState;
use crate::lifecycle::memory_policy::{ServiceMemoryMode, perform_process_memory_trim};
use crate::lifecycle::runtime_support::log_info;
use crate::win_utils::{current_epoch_ms, monotonic_tick_ms, to_wide_null};

const DBT_DEVICEARRIVAL: usize = 0x8000;
const DBT_DEVICEQUERYREMOVE: usize = 0x8001;
const DBT_DEVICEQUERYREMOVEFAILED: usize = 0x8002;
const DBT_DEVICEREMOVECOMPLETE: usize = 0x8004;
const DBT_DEVTYP_VOLUME: u32 = 0x0000_0002;
const PERIODIC_SNAPSHOT_INTERVAL_MS: u64 = 30 * 60 * 1000;

#[repr(C)]
struct DevBroadcastHdr {
    dbch_size: u32,
    dbch_devicetype: u32,
    dbch_reserved: u32,
}

#[repr(C)]
struct DevBroadcastVolume {
    dbcv_size: u32,
    dbcv_devicetype: u32,
    dbcv_reserved: u32,
    dbcv_unitmask: u32,
    dbcv_flags: u16,
}

static DEVICE_WATCH_STATE: std::sync::Mutex<Option<Arc<ServiceRuntimeState>>> =
    std::sync::Mutex::new(None);

/// 3 条后台守护线程的统一托管句柄。
pub struct ServiceBackgroundDaemons {
    usn_thread: Option<JoinHandle<()>>,
    watchdog_thread: Option<JoinHandle<()>>,
    device_thread: Option<JoinHandle<()>>,
    device_hwnd: Arc<AtomicIsize>,
}

impl ServiceBackgroundDaemons {
    pub fn start(state: Arc<ServiceRuntimeState>) -> Self {
        let usn_state = Arc::clone(&state);
        let usn_thread = thread::Builder::new()
            .name("t3k-usn-poller".to_string())
            .spawn(move || run_usn_poller_loop(usn_state))
            .ok();

        let wd_state = Arc::clone(&state);
        let watchdog_thread = thread::Builder::new()
            .name("t3k-memory-watchdog".to_string())
            .spawn(move || run_memory_watchdog_loop(wd_state))
            .ok();

        let dev_hwnd = Arc::new(AtomicIsize::new(0));
        let dev_hwnd_bg = Arc::clone(&dev_hwnd);
        let dev_state = Arc::clone(&state);
        let device_thread = thread::Builder::new()
            .name("t3k-device-watch".to_string())
            .spawn(move || run_device_change_watch_loop(dev_state, dev_hwnd_bg))
            .ok();

        Self {
            usn_thread,
            watchdog_thread,
            device_thread,
            device_hwnd: dev_hwnd,
        }
    }

    pub fn shutdown_and_join(mut self) {
        let hwnd_raw = self.device_hwnd.swap(0, Ordering::AcqRel);
        if hwnd_raw != 0 {
            unsafe {
                let _ = PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
        if let Some(h) = self.usn_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.watchdog_thread.take() {
            let _ = h.join();
        }
        if let Some(h) = self.device_thread.take() {
            let _ = h.join();
        }
        *DEVICE_WATCH_STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

fn should_stop(state: &ServiceRuntimeState) -> bool {
    !state.is_running.load(Ordering::Acquire) || state.scm.is_stop_signaled()
}

fn sleep_interruptible(state: &ServiceRuntimeState, total_ms: u64) {
    let mut rem = total_ms;
    while rem > 0 && !should_stop(state) {
        let step = rem.min(200);
        thread::sleep(Duration::from_millis(step));
        rem = rem.saturating_sub(step);
    }
}

fn run_usn_poller_loop(state: Arc<ServiceRuntimeState>) {
    while !should_stop(&state) {
        let cold = state.trimmed_during_idle.load(Ordering::Acquire);
        sleep_interruptible(&state, if cold { 5_000 } else { 1_500 });
        if should_stop(&state) {
            break;
        }
        if !state.search_index_ready.load(Ordering::Acquire) {
            continue;
        }
        let mut any_updated = false;
        for vol in state.snapshot_volumes() {
            if should_stop(&state) {
                break;
            }
            if !vol.is_external_folder
                && vol.is_ready_for_query()
                && !vol.is_fallback_directory_walk()
                && !vol.is_volume_removed()
                && vol.catch_up_usn_journal()
            {
                any_updated = true;
            }
        }
        if any_updated && !cold {
            let _ = state
                .content_plan_cache
                .invalidate(ContentPlanInvalidationReason::RoutineUsnFlush);
        }
    }
}

fn run_memory_watchdog_loop(state: Arc<ServiceRuntimeState>) {
    let mut last_snapshot_tick = monotonic_tick_ms();
    let mut last_snapshot_gen = compute_combined_generation(&state);

    while !should_stop(&state) {
        sleep_interruptible(&state, 5_000);
        if should_stop(&state) {
            break;
        }
        if !state.search_index_ready.load(Ordering::Acquire)
            || state.rebuild_in_progress.load(Ordering::Acquire)
            || state.snapshot_in_progress.load(Ordering::Acquire)
            || state.in_flight_user_queries.load(Ordering::Acquire) > 0
        {
            continue;
        }

        let now = monotonic_tick_ms();
        let last_act = state.last_user_activity_tick.load(Ordering::Acquire);
        let idle_ms = now.saturating_sub(last_act);
        let mode = ServiceMemoryMode::from_u8(state.memory_mode.load(Ordering::Acquire));

        // 1. 定期落盘防意外断电丢失增量 USN
        let cur_gen = compute_combined_generation(&state);
        if cur_gen != last_snapshot_gen
            && now.saturating_sub(last_snapshot_tick) >= PERIODIC_SNAPSHOT_INTERVAL_MS
            && state.save_current_snapshot()
        {
            last_snapshot_tick = now;
            last_snapshot_gen = compute_combined_generation(&state);
        }

        // 2. 空闲期低峰工作集修剪 + 冷态 USN 攒批
        let trim_threshold_ms = u64::from(state.idle_trim_minutes.load(Ordering::Acquire).max(1)) * 60_000;
        if matches!(mode, ServiceMemoryMode::IdleTrim | ServiceMemoryMode::IdleStop)
            && !state.trimmed_during_idle.load(Ordering::Acquire)
            && idle_ms >= trim_threshold_ms
        {
            state.content_engine.text_cache.clear();
            state.viewport_store.clear_if_idle(60_000);
            let _ = perform_process_memory_trim(
                state.db_on_rotational_hdd.load(Ordering::Acquire),
                false,
            );
            state
                .last_trimmed_at_ms
                .store(current_epoch_ms(), Ordering::Release);
            state.trimmed_during_idle.store(true, Ordering::Release);
            state.set_all_cold_usn_batching(true);
            log_info("MemoryPolicyWatchdog performed idle working-set trim");
        }

        // 3. IdleStop 策略：长时间空闲自动落盘并优雅退出（严守 DEMAND_START 下次再按需唤醒）
        let stop_threshold_ms = u64::from(state.idle_stop_minutes.load(Ordering::Acquire).max(1)) * 60_000;
        if mode == ServiceMemoryMode::IdleStop && idle_ms >= stop_threshold_ms {
            log_info("MemoryPolicyWatchdog idle_stop threshold reached; flushing snapshot and exiting");
            state.history_registry.flush_all();
            let _ = state.save_current_snapshot();
            state.request_shutdown();
            break;
        }
    }
}

fn compute_combined_generation(state: &ServiceRuntimeState) -> u64 {
    let mut sum = 0u64;
    for v in state.snapshot_volumes() {
        if !v.is_external_folder {
            sum = sum
                .wrapping_add(v.index_generation())
                .wrapping_add(v.pending_usn_change_count() as u64);
        }
    }
    sum
}

/// 从 `DEV_BROADCAST_VOLUME.dbcv_unitmask` 解析受影响的盘符列表。
pub fn decode_unitmask_drives(unitmask: u32) -> Vec<char> {
    let mut drives = Vec::new();
    for bit in 0..26u32 {
        if (unitmask & (1u32 << bit)) != 0 {
            drives.push((b'A' + bit as u8) as char);
        }
    }
    drives
}

fn handle_volume_device_event(state: &Arc<ServiceRuntimeState>, event: usize, unitmask: u32) {
    let drives = decode_unitmask_drives(unitmask);
    if drives.is_empty() {
        return;
    }
    match event {
        DBT_DEVICEQUERYREMOVE => {
            // <50ms 释放底层卷句柄，保证用户“安全删除硬件”零占用弹窗
            for vol in state.snapshot_volumes() {
                if !vol.is_external_folder
                    && let Some(d) = vol.desc.drive_letter
                    && drives.contains(&d)
                {
                    let _ = vol.release_volume_handle_for_removal();
                }
            }
        }
        DBT_DEVICEQUERYREMOVEFAILED => {
            for vol in state.snapshot_volumes() {
                if !vol.is_external_folder
                    && let Some(d) = vol.desc.drive_letter
                    && drives.contains(&d)
                {
                    let _ = vol.reopen_volume_handle_and_resume();
                }
            }
        }
        DBT_DEVICEREMOVECOMPLETE => {
            let mut guard = state.volumes.write().unwrap_or_else(|e| e.into_inner());
            let mut removed = false;
            guard.retain(|v| {
                if !v.is_external_folder
                    && let Some(d) = v.desc.drive_letter
                    && drives.contains(&d)
                {
                    let _ = v.release_volume_handle_for_removal();
                    removed = true;
                    return false;
                }
                true
            });
            drop(guard);
            if removed {
                let _ = state
                    .content_plan_cache
                    .invalidate(ContentPlanInvalidationReason::VolumeMountOrUnload);
            }
        }
        DBT_DEVICEARRIVAL => {
            let st_bg = Arc::clone(state);
            let _ = thread::Builder::new()
                .name("t3k-hotplug-mount".to_string())
                .spawn(move || {
                    let mut mounted_any = false;
                    for d in drives {
                        let key = d.to_string();
                        if st_bg.exclude_store.is_excluded_volume(&key, Some(d)) {
                            continue;
                        }
                        let exists = st_bg
                            .snapshot_volumes()
                            .iter()
                            .any(|v| !v.is_external_folder && v.desc.volume_key == key);
                        if exists {
                            continue;
                        }
                        if let Some(mut desc) = make_drive_volume_descriptor(d) {
                            let wide = to_wide_null(&desc.mount_root);
                            let dt = unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) };
                            if matches!(
                                dt,
                                DRIVE_FIXED_TYPE | DRIVE_REMOVABLE_TYPE | DRIVE_RAMDISK_TYPE
                            ) {
                                desc.drive_type = dt;
                                let vol = Arc::new(VolumeIndex::new_local(desc));
                                st_bg.add_volume(Arc::clone(&vol));
                                st_bg.dynamic_index_workers.fetch_add(1, Ordering::AcqRel);
                                vol.enumerate_files();
                                st_bg.dynamic_index_workers.fetch_sub(1, Ordering::AcqRel);
                                mounted_any = true;
                            }
                        }
                    }
                    if mounted_any {
                        let _ = st_bg
                            .content_plan_cache
                            .invalidate(ContentPlanInvalidationReason::VolumeMountOrUnload);
                    }
                });
        }
        _ => {}
    }
}

unsafe extern "system" fn device_watch_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_DEVICECHANGE => {
            let evt = wparam.0;
            if matches!(
                evt,
                DBT_DEVICEARRIVAL
                    | DBT_DEVICEQUERYREMOVE
                    | DBT_DEVICEQUERYREMOVEFAILED
                    | DBT_DEVICEREMOVECOMPLETE
            ) && lparam.0 != 0
            {
                let hdr = unsafe { &*(lparam.0 as *const DevBroadcastHdr) };
                if hdr.dbch_devicetype == DBT_DEVTYP_VOLUME
                    && hdr.dbch_size as usize >= std::mem::size_of::<DevBroadcastVolume>()
                {
                    let vol_info = unsafe { &*(lparam.0 as *const DevBroadcastVolume) };
                    let state_opt = DEVICE_WATCH_STATE
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    if let Some(st) = state_opt {
                        handle_volume_device_event(&st, evt, vol_info.dbcv_unitmask);
                    }
                }
            }
            LRESULT(1)
        }
        WM_CLOSE => {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe {
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn run_device_change_watch_loop(state: Arc<ServiceRuntimeState>, hwnd_slot: Arc<AtomicIsize>) {
    *DEVICE_WATCH_STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&state));
    // 直接使用系统预定义 STATIC 类 + HWND_MESSAGE 承载 WM_DEVICECHANGE，零 GDI 依赖
    let cls_name = to_wide_null("STATIC");
    let title = to_wide_null("Tools3000_Service_DeviceWatchWnd");
    let Ok(hwnd) = (unsafe {
        CreateWindowExW(
            Default::default(),
            PCWSTR(cls_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            Default::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }) else {
        return;
    };
    unsafe {
        let _ = SetWindowLongPtrW(
            hwnd,
            GWLP_WNDPROC,
            device_watch_wnd_proc as *const () as usize as isize,
        );
    }
    hwnd_slot.store(hwnd.0 as isize, Ordering::Release);
    if should_stop(&state) {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }

    let mut msg = windows::Win32::UI::WindowsAndMessaging::MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    hwnd_slot.store(0, Ordering::Release);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_unitmask_drives_extracts_exact_letters() {
        // bit 2 = C, bit 4 = E, bit 25 = Z
        let mask = (1u32 << 2) | (1u32 << 4) | (1u32 << 25);
        assert_eq!(decode_unitmask_drives(mask), vec!['C', 'E', 'Z']);
        assert!(decode_unitmask_drives(0).is_empty());
    }
}
