//! 演播室独立后台帧解码预取线程 (`studio_preview/frame_prefetch.rs`)。
//!
//! 根治 B8-UI 主线程同步 CPU 软解卡顿：
//! - 独立后台线程持有一个 `StudioVideoDecoder`（与 UI 线程零锁竞争）；
//! - 采用「最新目标时间戳覆盖槽 (`Mutex<PrefetchSlot>` + `Condvar`)」，快速拖动/播放时自动合并中间过时请求，
//!   永不堆积队列、绝不卡死 UI 消息循环；
//! - 解码完成经 `WorkerWakeEvent::PreviewFrameReady` + `PostMessageW` 唤醒 UI 线程，渲染端走
//!   `ID2D1Bitmap::CopyFromMemory` 零每帧毁建；
//! - `shutdown()` 确定性唤醒并 `join()`，在 `close_window()` 时 100% 释放后台 `IMFSourceReader` 原片文件锁。

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

use super::video_decoder::StudioVideoDecoder;
use super::{WM_STUDIO_WORKER_EVENT, WorkerWakeEvent};

#[derive(Default)]
struct PrefetchSlot {
    shutdown: bool,
    pending_src_sec: Option<f64>,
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
                    let target_sec = {
                        let (lock, cv) = &*slot_t;
                        let mut st = lock.lock().unwrap_or_else(|p| p.into_inner());
                        while !st.shutdown && st.pending_src_sec.is_none() {
                            if token.load(Ordering::Acquire) != generation {
                                return;
                            }
                            let (guard, _) = cv
                                .wait_timeout(st, std::time::Duration::from_millis(200))
                                .unwrap_or_else(|p| p.into_inner());
                            st = guard;
                        }
                        if st.shutdown || token.load(Ordering::Acquire) != generation {
                            return;
                        }
                        st.pending_src_sec.take()
                    };

                    let Some(src_sec) = target_sec else {
                        continue;
                    };
                    if token.load(Ordering::Acquire) != generation {
                        return;
                    }
                    if let Some(frame) = dec.decode_frame_at_sec(src_sec) {
                        if token.load(Ordering::Acquire) != generation {
                            return;
                        }
                        {
                            let mut q = events.lock().unwrap_or_else(|p| p.into_inner());
                            // 队列里若已有尚未消费的旧 PreviewFrameReady，直接覆盖为最新帧防堆积
                            if let Some(last) = q.iter_mut().rev().find(|e| {
                                matches!(e, WorkerWakeEvent::PreviewFrameReady { .. })
                            }) {
                                *last = WorkerWakeEvent::PreviewFrameReady { generation, frame };
                            } else {
                                q.push(WorkerWakeEvent::PreviewFrameReady { generation, frame });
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

    /// 非阻塞投递最新目标源时间戳（覆盖旧未处理请求，绝不堆积）。
    pub fn request_src_sec(&self, src_sec: f64) {
        let (lock, cv) = &*self.slot;
        if let Ok(mut st) = lock.lock()
            && !st.shutdown
        {
            st.pending_src_sec = Some(src_sec.max(0.0));
            cv.notify_one();
        }
    }

    /// 确定性关闭并等待后台解码线程退出（100% 释放 `IMFSourceReader` 原片文件句柄）。
    pub fn shutdown(&mut self) {
        {
            let (lock, cv) = &*self.slot;
            if let Ok(mut st) = lock.lock() {
                st.shutdown = true;
                st.pending_src_sec = None;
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
