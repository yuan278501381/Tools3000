//! 演播室独立后台帧解码预取线程 (`studio_preview/frame_prefetch.rs`)。
//!
//! 根治 B8-UI 主线程同步 CPU 软解卡顿并恢复 `v1.7.25` 双层超清解码契约：
//! - 独立后台线程持有一个 `StudioVideoDecoder`（与 UI 线程零锁竞争）；
//! - 采用「最新目标时间戳覆盖槽 (`Mutex<PrefetchSlot>` + `Condvar`)」，快速拖动/播放时自动合并中间过时请求，
//!   永不堆积队列、绝不卡死 UI 消息循环；
//! - 快速拖动/播放期先投递代理分辨率帧，停播/停手满 `65ms` (`STUDIO_HIRES_UPGRADE_IDLE_MS`) 后
//!   自动无感升采样解码原生全清帧 (`is_proxy = false`)；
//! - 解码完成经 `WorkerWakeEvent::PreviewFrameReady` + `PostMessageW` 唤醒 UI 线程；
//! - `shutdown()` 确定性唤醒并 `join()`，在 `close_window()` 时 100% 释放后台 `IMFSourceReader` 原片文件锁。

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::video_decoder::StudioVideoDecoder;
use super::{WM_STUDIO_WORKER_EVENT, WorkerWakeEvent};

/// 演播室停播/停手后自动将代理预览帧升采样为原生全清帧的静默阈值（毫秒）。
pub(crate) const STUDIO_HIRES_UPGRADE_IDLE_MS: u64 = 65;

/// 停手/停播 `65ms` 高清升采样追踪器（同步守护 UI 定时器与后台预取双通道）。
#[derive(Debug, Clone, Default)]
pub(crate) struct PrefetchIdleUpgradeTracker {
    pending_proxy_src_sec: Option<f64>,
    last_activity_ms: u64,
}

impl PrefetchIdleUpgradeTracker {
    /// 记录最近一次代理帧刷新时间点。
    pub fn mark_proxy_activity(&mut self, src_sec: f64, now_ms: u64) {
        self.pending_proxy_src_sec = Some(src_sec.max(0.0));
        self.last_activity_ms = now_ms;
    }

    /// 已有原生高清帧到达或切入全清模式时复位。
    pub fn mark_hires_satisfied(&mut self) {
        self.pending_proxy_src_sec = None;
    }

    /// 当处于静止/暂停且距最后一次拖动已满 `idle_ms`（默认 `65ms`）时，返回待升采样时间戳并消费状态。
    pub fn poll_should_upgrade(&mut self, now_ms: u64, idle_ms: u64) -> Option<f64> {
        let sec = self.pending_proxy_src_sec?;
        if now_ms.saturating_sub(self.last_activity_ms) >= idle_ms {
            self.pending_proxy_src_sec = None;
            Some(sec)
        } else {
            None
        }
    }
}

#[derive(Default)]
struct PrefetchSlot {
    shutdown: bool,
    pending_request: Option<(f64, bool)>,
    pending_hires_upgrade: Option<(f64, Instant)>,
}

pub(crate) struct StudioFramePrefetcher {
    slot: Arc<(Mutex<PrefetchSlot>, Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl StudioFramePrefetcher {
    pub fn spawn(
        path: String,
        hint_w: u32,
        hint_h: u32,
        generation: u64,
        token: Arc<AtomicU64>,
        events: Arc<Mutex<Vec<WorkerWakeEvent>>>,
        hwnd_raw: usize,
    ) -> Option<Self> {
        if cfg!(test) || path.trim().is_empty() {
            return None;
        }
        let slot = Arc::new((Mutex::new(PrefetchSlot::default()), Condvar::new()));
        let slot_t = Arc::clone(&slot);

        let join = std::thread::Builder::new()
            .name("t3k-studio-prefetch".to_string())
            .spawn(move || {
                let mut dec = StudioVideoDecoder::open(&path, hint_w, hint_h, true);
                if !dec.has_real_video {
                    return;
                }
                loop {
                    let (target_sec, prefer_proxy) = {
                        let (lock, cv) = &*slot_t;
                        let mut st = lock.lock().unwrap_or_else(|p| p.into_inner());
                        loop {
                            if st.shutdown || token.load(Ordering::Acquire) != generation {
                                return;
                            }
                            if let Some(req) = st.pending_request.take() {
                                break req;
                            }
                            if let Some((up_sec, at)) = st.pending_hires_upgrade {
                                let elapsed = at.elapsed();
                                let threshold = Duration::from_millis(STUDIO_HIRES_UPGRADE_IDLE_MS);
                                if elapsed >= threshold {
                                    st.pending_hires_upgrade = None;
                                    break (up_sec, false);
                                }
                                let (guard, _) = cv
                                    .wait_timeout(st, threshold - elapsed)
                                    .unwrap_or_else(|p| p.into_inner());
                                st = guard;
                            } else {
                                let (guard, _) = cv
                                    .wait_timeout(st, Duration::from_millis(200))
                                    .unwrap_or_else(|p| p.into_inner());
                                st = guard;
                            }
                        }
                    };

                    if token.load(Ordering::Acquire) != generation {
                        return;
                    }
                    if let Some(frame) = dec.decode_frame_at_sec_tiered(target_sec, prefer_proxy) {
                        if token.load(Ordering::Acquire) != generation {
                            return;
                        }
                        let is_proxy = frame.is_proxy;
                        {
                            let mut q = events.lock().unwrap_or_else(|p| p.into_inner());
                            if let Some(last) = q.iter_mut().rev().find(|e| {
                                matches!(e, WorkerWakeEvent::PreviewFrameReady { .. })
                            }) {
                                *last = WorkerWakeEvent::PreviewFrameReady { generation, frame };
                            } else {
                                q.push(WorkerWakeEvent::PreviewFrameReady { generation, frame });
                            }
                        }
                        if is_proxy {
                            let (lock, _) = &*slot_t;
                            if let Ok(mut st) = lock.lock()
                                && st.pending_request.is_none()
                            {
                                st.pending_hires_upgrade = Some((target_sec, Instant::now()));
                            }
                        } else {
                            let (lock, _) = &*slot_t;
                            if let Ok(mut st) = lock.lock() {
                                st.pending_hires_upgrade = None;
                            }
                        }
                        if hwnd_raw != 0 {
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as *mut c_void)),
                                    WM_STUDIO_WORKER_EVENT,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    }
                }
            })
            .ok()?;

        Some(Self {
            slot,
            join: Some(join),
        })
    }

    /// 非阻塞投递最新目标源时间戳（默认允许快拖代理预览并在 `65ms` 静止后自动升高清）。
    pub fn request_src_sec(&self, src_sec: f64) {
        self.request_src_sec_tiered(src_sec, true);
    }

    /// 非阻塞投递带分层策略的目标源时间戳 (`prefer_proxy = false` 立即强制原生全清)。
    pub fn request_src_sec_tiered(&self, src_sec: f64, prefer_proxy: bool) {
        let (lock, cv) = &*self.slot;
        if let Ok(mut st) = lock.lock()
            && !st.shutdown
        {
            st.pending_request = Some((src_sec.max(0.0), prefer_proxy));
            if !prefer_proxy {
                st.pending_hires_upgrade = None;
            }
            cv.notify_one();
        }
    }

    /// 确定性关闭并等待后台解码线程退出（100% 释放 `IMFSourceReader` 原片文件句柄）。
    pub fn shutdown(&mut self) {
        {
            let (lock, cv) = &*self.slot;
            if let Ok(mut st) = lock.lock() {
                st.shutdown = true;
                st.pending_request = None;
                st.pending_hires_upgrade = None;
                cv.notify_all();
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

impl Drop for StudioFramePrefetcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_prefetch_upgrades_proxy_to_hires_after_65ms_idle() {
        assert_eq!(STUDIO_HIRES_UPGRADE_IDLE_MS, 65);
        let mut tracker = PrefetchIdleUpgradeTracker::default();
        tracker.mark_proxy_activity(3.25, 1_000);

        // 停手未满 65ms 不得提前触发高清升采样
        assert_eq!(
            tracker.poll_should_upgrade(1_064, STUDIO_HIRES_UPGRADE_IDLE_MS),
            None
        );

        // 停手满 65ms 立即触发一次原生全清升采样并自动消费状态（防重复解码）
        assert_eq!(
            tracker.poll_should_upgrade(1_065, STUDIO_HIRES_UPGRADE_IDLE_MS),
            Some(3.25)
        );
        assert_eq!(
            tracker.poll_should_upgrade(1_200, STUDIO_HIRES_UPGRADE_IDLE_MS),
            None
        );

        // 若已收到原生高清帧则清除待升采样状态
        tracker.mark_proxy_activity(5.5, 2_000);
        tracker.mark_hires_satisfied();
        assert_eq!(
            tracker.poll_should_upgrade(2_200, STUDIO_HIRES_UPGRADE_IDLE_MS),
            None
        );
    }
}
