//! 动态物理显示器刷新率感知与高精度两阶段混合节拍器 (`pacer.rs`)。
//!
//! 1:1 复刻原版 `src/gesture/GesturePacer.cpp`:
//! - 动态感知光标所在显示器的物理刷新率 (`60Hz..=360Hz`)、真实工作区 `rcWork` 与每屏 DPI 缩放；
//! - Phase 1：`CreateWaitableTimerExW(CREATE_WAITABLE_TIMER_HIGH_RESOLUTION)` 内核零忙等挂起，
//!   同时经 `MsgWaitForMultipleObjectsEx` 监听 `wake_event` 与窗口消息，完全释放 CPU 给 DWM 与前台工作负载；
//! - Phase 2：极短尾隙让步对齐（`> 60µs` 主动 `SwitchToThread()` 绝不在 CPU 100% 满载时饿死 DWM / 输入钩子）；
//! - 漂移重锚定防帧爆发，确保高负载下每一帧都在最新光标位置平滑呈现。

use std::ffi::c_void;

use t3k_gesture::ScreenRect;
use windows::Win32::Foundation::{CloseHandle, HANDLE, POINT, RECT, WAIT_EVENT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFOEXW, MonitorFromPoint,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CancelWaitableTimer, CreateWaitableTimerExW,
    SetWaitableTimer, SwitchToThread,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, QS_ALLINPUT,
};
use windows::core::PCWSTR;

use crate::overlays::shared_ui::overlay_effective_scale_for_point;

const MIN_REFRESH_HZ: u32 = 60;
const MAX_REFRESH_HZ: u32 = 360;
const DEFAULT_REFRESH_HZ: u32 = 60;
const TIMER_ALL_ACCESS: u32 = 0x001F_0003;

/// 显示器实时节拍与工作区几何元数据。
#[derive(Debug, Clone, Copy)]
pub struct DisplayPacingMeta {
    pub monitor_rect: ScreenRect,
    pub work_rect: ScreenRect,
    pub refresh_hz: u32,
    pub dpi_scale: f32,
}

impl Default for DisplayPacingMeta {
    fn default() -> Self {
        Self {
            monitor_rect: ScreenRect::new(0, 0, 1920, 1080),
            work_rect: ScreenRect::new(0, 0, 1920, 1040),
            refresh_hz: DEFAULT_REFRESH_HZ,
            dpi_scale: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PacerPhase {
    Idle,
    Active,
    Fadeout,
}

/// 高精度 QPC + Win10 1803+ High-Resolution WaitableTimer 节拍器。
pub struct NativeGesturePacer {
    qpc_freq: u64,
    timer_handle: HANDLE,
    phase: PacerPhase,
    refresh_hz: u32,
    frame_period_ticks: u64,
    spin_budget_ticks: u64,
    target_deadline_qpc: u64,
    first_frame_of_stroke: bool,
    cached_meta: Option<DisplayPacingMeta>,
}

impl NativeGesturePacer {
    pub fn new() -> Self {
        let mut freq = 10_000_000i64;
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        let qpc_freq = (freq.max(1)) as u64;
        let timer_handle = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
            .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS))
            .unwrap_or(HANDLE::default())
        };
        let mut p = Self {
            qpc_freq,
            timer_handle,
            phase: PacerPhase::Idle,
            refresh_hz: DEFAULT_REFRESH_HZ,
            frame_period_ticks: qpc_freq / u64::from(DEFAULT_REFRESH_HZ),
            spin_budget_ticks: (qpc_freq * 400) / 1_000_000, // 0.4ms 极短尾隙
            target_deadline_qpc: 0,
            first_frame_of_stroke: true,
            cached_meta: None,
        };
        p.set_refresh_rate(DEFAULT_REFRESH_HZ);
        p
    }

    #[inline]
    pub fn phase(&self) -> PacerPhase {
        self.phase
    }

    #[inline]
    pub fn invalidate_cache(&mut self) {
        self.cached_meta = None;
    }

    #[inline]
    pub fn set_refresh_rate(&mut self, hz: u32) {
        let clamped = hz.clamp(MIN_REFRESH_HZ, MAX_REFRESH_HZ);
        self.refresh_hz = clamped;
        self.frame_period_ticks = (self.qpc_freq / u64::from(clamped)).max(1);
    }

    #[inline]
    pub fn begin_stroke(&mut self) {
        self.phase = PacerPhase::Active;
        self.first_frame_of_stroke = true;
        self.target_deadline_qpc = 0;
    }

    #[inline]
    pub fn begin_fadeout(&mut self) {
        self.phase = PacerPhase::Fadeout;
        self.first_frame_of_stroke = true;
        self.target_deadline_qpc = 0;
    }

    #[inline]
    pub fn set_idle(&mut self) {
        self.phase = PacerPhase::Idle;
        self.first_frame_of_stroke = true;
        self.target_deadline_qpc = 0;
    }

    #[inline]
    fn now_qpc(&self) -> u64 {
        let mut li = 0i64;
        unsafe {
            let _ = QueryPerformanceCounter(&mut li);
        }
        li.max(0) as u64
    }

    /// O(1) L1 空间包围盒缓存查询光标所在显示器的真实刷新率、工作区与 DPI。
    pub fn query_display_for_point(&mut self, x: i32, y: i32) -> DisplayPacingMeta {
        if let Some(cached) = self.cached_meta
            && x >= cached.monitor_rect.left
            && x < cached.monitor_rect.right
            && y >= cached.monitor_rect.top
            && y < cached.monitor_rect.bottom
        {
            return cached;
        }
        let meta = probe_monitor_pacing_meta(x, y);
        self.cached_meta = Some(meta);
        if meta.refresh_hz != self.refresh_hz {
            self.set_refresh_rate(meta.refresh_hz);
        }
        meta
    }

    /// 两阶段节拍等待：返回 `true` 表示已到达可呈现截止点；返回 `false` 表示被唤醒事件或窗口消息提前打断。
    #[allow(dead_code)]
    pub fn wait_or_pace(&mut self, wake_event: HANDLE) -> bool {
        self.wait_or_pace_with_extra(wake_event, None)
    }

    /// 两阶段节拍等待（支持附加跨进程 SHM NamedWakeEvent 直唤句柄，0 延迟排空高频轨迹点）。
    pub fn wait_or_pace_with_extra(
        &mut self,
        wake_event: HANDLE,
        extra_wake: Option<HANDLE>,
    ) -> bool {
        if self.phase == PacerPhase::Idle {
            return false;
        }
        if self.first_frame_of_stroke || self.target_deadline_qpc == 0 {
            self.first_frame_of_stroke = false;
            self.target_deadline_qpc = self.now_qpc();
            return true;
        }

        loop {
            let now = self.now_qpc();
            let remaining = (self.target_deadline_qpc as i64) - (now as i64);

            // 若因系统负载抖动落后超过一帧周期，立即防爆发重锚定并呈现最新状态
            if remaining < -(self.frame_period_ticks as i64) {
                self.target_deadline_qpc = now.saturating_add(self.frame_period_ticks);
                return true;
            }
            if remaining <= 0 {
                return true;
            }

            // Phase 2: 极短尾隙让步对齐（超过 60µs 主动 SwitchToThread，绝不饿死 DWM/输入钩子）
            if remaining <= self.spin_budget_ticks as i64 {
                let mut yield_cnt = 0u32;
                let mut cur = now;
                while cur < self.target_deadline_qpc {
                    let diff_us = ((self.target_deadline_qpc - cur) as u128 * 1_000_000)
                        / (self.qpc_freq as u128);
                    if diff_us > 60 || yield_cnt >= 8 {
                        unsafe {
                            let _ = SwitchToThread();
                        }
                        yield_cnt = 0;
                    } else {
                        std::hint::spin_loop();
                        yield_cnt += 1;
                    }
                    cur = self.now_qpc();
                }
                return true;
            }

            // Phase 1: 内核高精度 WaitableTimer 零忙等挂起
            let sleep_ticks = (remaining as u64).saturating_sub(self.spin_budget_ticks);
            let sleep_100ns =
                ((sleep_ticks as u128 * 10_000_000) / (self.qpc_freq as u128)) as i64;
            if sleep_100ns >= 1_000 && !self.timer_handle.is_invalid() && !self.timer_handle.0.is_null() {
                let due = -sleep_100ns;
                unsafe {
                    let _ = SetWaitableTimer(self.timer_handle, &due, 0, None, None, false);
                }
                let mut handles = [HANDLE::default(); 3];
                let mut count = 0usize;
                let mut wake_slots = 0u32;
                if !wake_event.is_invalid() && !wake_event.0.is_null() {
                    handles[count] = wake_event;
                    count += 1;
                    wake_slots += 1;
                }
                if let Some(ew) = extra_wake
                    && !ew.is_invalid()
                    && !ew.0.is_null()
                {
                    handles[count] = ew;
                    count += 1;
                    wake_slots += 1;
                }
                handles[count] = self.timer_handle;
                count += 1;

                let wait_res = unsafe {
                    MsgWaitForMultipleObjectsEx(
                        Some(&handles[..count]),
                        50,
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    )
                };
                unsafe {
                    let _ = CancelWaitableTimer(self.timer_handle);
                }
                if wait_res == WAIT_EVENT(WAIT_OBJECT_0.0 + (count as u32)) {
                    return false;
                }
                if wake_slots > 0
                    && wait_res.0 >= WAIT_OBJECT_0.0
                    && wait_res.0 < WAIT_OBJECT_0.0 + wake_slots
                {
                    return false;
                }
            } else {
                return true;
            }
        }
    }

    pub fn advance_deadline(&mut self) {
        let now = self.now_qpc();
        self.target_deadline_qpc = self.target_deadline_qpc.saturating_add(self.frame_period_ticks);
        if now > self.target_deadline_qpc.saturating_add(self.frame_period_ticks) {
            self.target_deadline_qpc = now.saturating_add(self.frame_period_ticks);
        }
    }
}

impl Drop for NativeGesturePacer {
    fn drop(&mut self) {
        if !self.timer_handle.is_invalid() && !self.timer_handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.timer_handle);
            }
            self.timer_handle = HANDLE(std::ptr::null_mut::<c_void>());
        }
    }
}

fn probe_monitor_pacing_meta(x: i32, y: i32) -> DisplayPacingMeta {
    let hmon = unsafe { MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    let ok = unsafe { GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut _) }.as_bool();
    if !ok {
        return DisplayPacingMeta::default();
    }
    let mr: RECT = mi.monitorInfo.rcMonitor;
    let wr: RECT = mi.monitorInfo.rcWork;
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let hz = if unsafe {
        EnumDisplaySettingsW(
            PCWSTR(mi.szDevice.as_ptr()),
            ENUM_CURRENT_SETTINGS,
            &mut dm,
        )
    }
    .as_bool()
        && dm.dmDisplayFrequency >= MIN_REFRESH_HZ
    {
        dm.dmDisplayFrequency.clamp(MIN_REFRESH_HZ, MAX_REFRESH_HZ)
    } else {
        DEFAULT_REFRESH_HZ
    };
    let dpi_scale = overlay_effective_scale_for_point((x, y)).clamp(1.0, 4.0);
    DisplayPacingMeta {
        monitor_rect: ScreenRect::new(mr.left, mr.top, mr.right, mr.bottom),
        work_rect: ScreenRect::new(wr.left, wr.top, wr.right, wr.bottom),
        refresh_hz: hz,
        dpi_scale,
    }
}
