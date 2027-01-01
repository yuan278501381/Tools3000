//! 录屏持久化 DIB 采集泵、绝对节拍器、光标/波纹合成与倒计时 65ms 消隐音画锁相 (`capture_pump.rs`)。
//!
//! 关键工程改进：
//! 1. `PersistentGdiCapturer` 复用单块持久化 `CreateDIBSection`，彻底消除每帧新建/销毁 DIBSection；
//! 2. 抓屏启用 `SRCCOPY | CAPTUREBLT`，完整捕获 Keycast / 画笔标注等分层浮层；
//! 3. 非演播室模式（或 GIF）绘制真实鼠标光标（`GetCursorInfo` + `DrawIconEx`，零 GDI 句柄泄漏）
//!    并按需叠加 `t3k_capture_record::CursorOverlay` 点击波纹；演播室非 GIF 模式保持 Clean-Plate 无光标母带；
//! 4. 绝对时间 `deadline` 节拍器 + 取消 512 点稀疏哈希吞动效帧，精确扣除暂停时长并实时更新
//!    `effective_fps` / `performance_limited` / `storage_warning` / `estimated_remaining_sec`；
//! 5. 倒计时归零留 65ms DWM 消隐缓冲后发 `recording.syncStart` 给 P1 实现音画零点锁相。

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::json;
use t3k_capture_record::constants::{REC_FRAME_TIMEOUT_MS, REC_INIT_TIMEOUT_MS};
use t3k_capture_record::{
    CaptureRegionRect, CursorOverlay, RecordState, WindowCaptureBackendKind,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleDC,
    CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP, HDC, HGDIOBJ,
    ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetCursorPos, GetIconInfo,
    ICONINFO,
};
use windows::core::PCWSTR;

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::now_epoch_ms;

use super::state_lock;
use super::timeline_recorder::{set_timeline_recorder_paused, start_timeline_recorder};
use super::window_capturer::{
    DxgiHdrRegionCapturer, PrintWindowCapturer, WgcWindowCapturer,
    fill_secure_desktop_placeholder, is_capturable_top_level_window,
    is_desktop_temporarily_inaccessible, resolve_pump_window_backend_kind,
};

/// 倒计时归零后的 DWM 消隐门闩：仅当 65ms 消隐完成并发送 `recording.syncStart` 后释放。
static SYNC_START_READY: AtomicBool = AtomicBool::new(true);

struct VideoFrameProducerHandle {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

static VIDEO_FRAME_PRODUCER: OnceLock<Mutex<Option<VideoFrameProducerHandle>>> = OnceLock::new();

fn video_producer_slot() -> &'static Mutex<Option<VideoFrameProducerHandle>> {
    VIDEO_FRAME_PRODUCER.get_or_init(|| Mutex::new(None))
}

/// 标记当前是否正在等待倒计时 65ms 消隐同步零点。
pub fn set_sync_start_ready(ready: bool) {
    SYNC_START_READY.store(ready, Ordering::Release);
}

/// 倒计时归零切入正式录制瞬间：异步等待 65ms DWM 消隐确保倒计时窗完全退场 -> 向 P1 发 `recording.syncStart`
/// 锁定音画零点 -> 放开视频泵并启动 `StudioTimelineRecorder`。
pub fn trigger_countdown_sync_start_async(session_id: String, region: RectI, fps: u32) {
    if cfg!(test) {
        SYNC_START_READY.store(true, Ordering::Release);
        start_timeline_recorder(region, fps);
        if OverlayIpcClient::global().has_pipe_session() {
            let _ = OverlayIpcClient::global().notify_host(
                "recording.syncStart",
                json!({ "sessionId": session_id }),
            );
        }
        return;
    }

    SYNC_START_READY.store(false, Ordering::Release);
    let _ = std::thread::Builder::new()
        .name("t3k-rec-sync-start".to_string())
        .spawn(move || {
            // 留出 65ms DWM 消隐窗口确保倒计时微晶胶囊彻底退场，避免混入首帧
            std::thread::sleep(Duration::from_millis(65));
            let still_active = {
                let g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                g.visible
                    && g.session_id == session_id
                    && matches!(g.state, RecordState::Recording | RecordState::Paused)
            };
            if !still_active {
                SYNC_START_READY.store(true, Ordering::Release);
                return;
            }
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "recording.syncStart",
                    json!({ "sessionId": session_id }),
                );
            }
            start_timeline_recorder(region, fps);
            SYNC_START_READY.store(true, Ordering::Release);
        });
}

/// 持久化 GDI DIBSection 抓帧器（同一会话尺寸不变时 0 次重复 Create/Delete DIB）。
pub(crate) struct PersistentGdiCapturer {
    width: i32,
    height: i32,
    screen_dc: HDC,
    mem_dc: HDC,
    dib: HBITMAP,
    old_obj: HGDIOBJ,
    bits: *mut u8,
}

impl PersistentGdiCapturer {
    pub fn new(width: i32, height: i32) -> Option<Self> {
        if width <= 0 || height <= 0 {
            return None;
        }
        unsafe {
            let screen_dc = GetDC(None);
            if screen_dc.is_invalid() {
                return None;
            }
            let mem_dc = CreateCompatibleDC(Some(screen_dc));
            if mem_dc.is_invalid() {
                let _ = ReleaseDC(None, screen_dc);
                return None;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = null_mut();
            let Ok(dib) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            };
            if bits.is_null() {
                let _ = DeleteObject(dib.into());
                let _ = DeleteDC(mem_dc);
                let _ = ReleaseDC(None, screen_dc);
                return None;
            }
            let old_obj = SelectObject(mem_dc, dib.into());
            Some(Self {
                width,
                height,
                screen_dc,
                mem_dc,
                dib,
                old_obj,
                bits: bits.cast::<u8>(),
            })
        }
    }

    /// 抓捕指定屏幕区域至内部持久 DIB，按需绘制真实系统光标并填满 Alpha=255。
    pub fn capture_into_slice(
        &mut self,
        src_x: i32,
        src_y: i32,
        draw_cursor: bool,
        dst: &mut [u8],
    ) -> Option<(i32, i32)> {
        let frame_bytes = (self.width as usize) * (self.height as usize) * 4;
        if dst.len() < frame_bytes {
            return None;
        }
        let ok = unsafe {
            BitBlt(
                self.mem_dc,
                0,
                0,
                self.width,
                self.height,
                Some(self.screen_dc),
                src_x,
                src_y,
                SRCCOPY | CAPTUREBLT,
            )
            .is_ok()
        };
        if !ok {
            return None;
        }

        let mut cursor_pos = (src_x - 100, src_y - 100);
        if draw_cursor {
            cursor_pos = draw_real_cursor_onto_dc(self.mem_dc, src_x, src_y);
        }

        let src_slice = unsafe { std::slice::from_raw_parts(self.bits, frame_bytes) };
        dst[..frame_bytes].copy_from_slice(src_slice);
        for px in dst[..frame_bytes].as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Some(cursor_pos)
    }
}

impl Drop for PersistentGdiCapturer {
    fn drop(&mut self) {
        unsafe {
            if !self.mem_dc.is_invalid() {
                if !self.old_obj.is_invalid() {
                    let _ = SelectObject(self.mem_dc, self.old_obj);
                }
                if !self.dib.is_invalid() {
                    let _ = DeleteObject(self.dib.into());
                }
                let _ = DeleteDC(self.mem_dc);
            }
            if !self.screen_dc.is_invalid() {
                let _ = ReleaseDC(None, self.screen_dc);
            }
        }
    }
}

fn draw_real_cursor_onto_dc(mem_dc: HDC, region_left: i32, region_top: i32) -> (i32, i32) {
    let mut ci = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut ci) }.is_err() {
        return (region_left - 100, region_top - 100);
    }
    let pt: POINT = ci.ptScreenPos;
    if (ci.flags.0 & CURSOR_SHOWING.0) != 0 && !ci.hCursor.is_invalid() {
        let mut ii = ICONINFO::default();
        let (hx, hy) = if unsafe { GetIconInfo(ci.hCursor.into(), &mut ii) }.is_ok() {
            unsafe {
                if !ii.hbmMask.is_invalid() {
                    let _ = DeleteObject(ii.hbmMask.into());
                }
                if !ii.hbmColor.is_invalid() {
                    let _ = DeleteObject(ii.hbmColor.into());
                }
            }
            (ii.xHotspot as i32, ii.yHotspot as i32)
        } else {
            (0, 0)
        };
        let draw_x = pt.x - region_left - hx;
        let draw_y = pt.y - region_top - hy;
        unsafe {
            let _ = DrawIconEx(
                mem_dc,
                draw_x,
                draw_y,
                ci.hCursor.into(),
                0,
                0,
                0,
                None,
                DI_NORMAL,
            );
        }
    }
    (pt.x, pt.y)
}

/// 查询输出路径所在磁盘剩余字节数并估算剩余可录时长（秒）。
pub(crate) fn probe_disk_storage_budget(output_path: &str, bitrate_mbps: u32) -> (bool, i64) {
    let dir_path = Path::new(output_path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| ".".to_string());
    let wide = crate::native_win::to_wide_null(&dir_path);
    let mut free_avail: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(wide.as_ptr()),
            Some(&mut free_avail),
            None,
            None,
        )
        .is_ok()
    };
    if !ok {
        return (false, -1);
    }
    let bytes_per_sec = ((bitrate_mbps.max(2) as u64) * 1_000_000 / 8).max(250_000);
    let est_sec = (free_avail / bytes_per_sec).min(i64::MAX as u64) as i64;
    let low_disk = free_avail < 512 * 1024 * 1024 || est_sec < 120;
    (low_disk, est_sec)
}

pub fn stop_video_frame_producer() {
    let handle = video_producer_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some(mut h) = handle {
        h.stop.store(true, Ordering::Release);
        if let Some(j) = h.join.take() {
            let _ = j.join();
        }
    }
}

/// `P1-D5`: 当 WGC / PrintWindow / DXGI HDR 路径未走 GDI 光标采集时，回退 `GetCursorPos` 获取真实屏幕坐标。
pub(crate) fn resolve_capture_pump_cursor_pos(
    frame_src: CapturePumpFrameSource,
    gdi_cursor_pos: (i32, i32),
    draw_cursor: bool,
    live_cursor_pos: Option<(i32, i32)>,
) -> (i32, i32) {
    if draw_cursor
        && frame_src != CapturePumpFrameSource::GdiBitBlt
        && let Some(live) = live_cursor_pos
    {
        return live;
    }
    gdi_cursor_pos
}

/// 绑定 P1 返回的 `record-encode` 共享内存槽并启动持久化 DIB + 绝对 deadline 推流线程。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CapturePumpFrameSource {
    Wgc,
    PrintWindow,
    DxgiHdr,
    GdiBitBlt,
    Placeholder,
}

pub(crate) fn run_window_or_region_capture_step<FWgc, FPrint, FHdr, FGdi>(
    strict_window_mode: bool,
    secure_desktop_active: bool,
    buf: &mut [u8],
    mut try_wgc: FWgc,
    mut try_print_window: FPrint,
    mut try_dxgi_hdr: FHdr,
    mut try_gdi_bitblt: FGdi,
) -> (bool, CapturePumpFrameSource)
where
    FWgc: FnMut(&mut [u8]) -> bool,
    FPrint: FnMut(&mut [u8]) -> bool,
    FHdr: FnMut(&mut [u8]) -> bool,
    FGdi: FnMut(&mut [u8]) -> bool,
{
    if secure_desktop_active {
        return (false, CapturePumpFrameSource::Placeholder);
    }
    if strict_window_mode {
        // 独立窗口模式严禁穿透回落到全屏/区域 GDI BitBlt 或 DXGI 桌面抓帧（防止录下遮挡窗体）；
        // WGC Frame 0 尚未就绪时仅按 WGC -> PrintWindow -> 占位帧 链路退避。
        if try_wgc(buf) {
            return (true, CapturePumpFrameSource::Wgc);
        }
        if try_print_window(buf) {
            return (true, CapturePumpFrameSource::PrintWindow);
        }
        return (false, CapturePumpFrameSource::Placeholder);
    }
    if try_dxgi_hdr(buf) {
        return (true, CapturePumpFrameSource::DxgiHdr);
    }
    if try_gdi_bitblt(buf) {
        return (true, CapturePumpFrameSource::GdiBitBlt);
    }
    (false, CapturePumpFrameSource::Placeholder)
}

pub fn attach_record_encode_shm(
    session_id: &str,
    shm_name: &str,
    frame_slot_bytes: usize,
    enc_w: u32,
    enc_h: u32,
    fps: u32,
) {
    if cfg!(test)
        || shm_name.trim().is_empty()
        || frame_slot_bytes < 64
        || enc_w < 16
        || enc_h < 16
    {
        return;
    }
    stop_video_frame_producer();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_t = Arc::clone(&stop);
    let sid = session_id.to_string();
    let shm_str = shm_name.to_string();
    let safe_fps = fps.clamp(5, 60);

    let join = std::thread::Builder::new()
        .name("t3k-p3-vid-pump".to_string())
        .spawn(move || {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Memory::{
                FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
                UnmapViewOfFile,
            };

            struct MappedShm {
                handle: windows::Win32::Foundation::HANDLE,
                view: MEMORY_MAPPED_VIEW_ADDRESS,
            }
            impl Drop for MappedShm {
                fn drop(&mut self) {
                    unsafe {
                        if !self.view.Value.is_null() {
                            let _ = UnmapViewOfFile(self.view);
                        }
                        if !self.handle.is_invalid() {
                            let _ = CloseHandle(self.handle);
                        }
                    }
                }
            }

            let wide_shm = crate::native_win::to_wide_null(&shm_str);
            let hmap = match unsafe {
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide_shm.as_ptr()))
            } {
                Ok(h) => h,
                Err(err) => {
                    t3k_logging::t3k_warn!("OpenFileMappingW({}) 失败: {}", shm_str, err);
                    return;
                }
            };
            let view =
                unsafe { MapViewOfFile(hmap, FILE_MAP_ALL_ACCESS, 0, 0, frame_slot_bytes) };
            if view.Value.is_null() {
                t3k_logging::t3k_warn!(
                    "MapViewOfFile({}) 返回空指针 (slot_bytes={})",
                    shm_str,
                    frame_slot_bytes
                );
                unsafe {
                    let _ = CloseHandle(hmap);
                }
                return;
            }
            let _shm_guard = MappedShm { handle: hmap, view };
            let slot_ptr = view.Value as *mut u8;

            let stride = enc_w * 4;
            let frame_bytes = (stride as usize).saturating_mul(enc_h as usize);
            if frame_bytes > frame_slot_bytes {
                return;
            }

            let (init_window_mode, init_target_hwnd, init_rect) = {
                let g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                (
                    g.window_capture_mode,
                    g.session_target_window_hwnd,
                    g.border.target_rect,
                )
            };

            let mut wgc_capturer: Option<WgcWindowCapturer> = None;
            let mut print_capturer: Option<PrintWindowCapturer> = None;
            let mut hdr_capturer: Option<DxgiHdrRegionCapturer> = None;
            let strict_window_mode = init_window_mode && init_target_hwnd != 0;
            let active_backend_kind =
                resolve_pump_window_backend_kind(init_window_mode, init_target_hwnd);

            if strict_window_mode {
                let hwnd = HWND(init_target_hwnd as *mut c_void);
                if matches!(active_backend_kind, WindowCaptureBackendKind::WgcDirect3D11)
                    && is_capturable_top_level_window(hwnd)
                {
                    wgc_capturer = WgcWindowCapturer::try_new(hwnd, enc_w, enc_h, false);
                }
                // 即使选择了 WGC 也同步预备 PrintWindow 兜底，确保 Frame 0 尚未吐帧时不穿透桌面 BitBlt
                print_capturer = PrintWindowCapturer::try_new(hwnd, enc_w as i32, enc_h as i32);
            } else {
                hdr_capturer = DxgiHdrRegionCapturer::try_new_if_hdr_monitor(
                    init_rect.left,
                    init_rect.top,
                    enc_w as i32,
                    enc_h as i32,
                );
            }

            let mut gdi_capturer = if strict_window_mode {
                None
            } else {
                PersistentGdiCapturer::new(enc_w as i32, enc_h as i32)
            };
            if gdi_capturer.is_none() && wgc_capturer.is_none() && print_capturer.is_none() {
                t3k_logging::t3k_warn!("PersistentGdiCapturer 初始化失败 ({}x{})", enc_w, enc_h);
                return;
            }
            let Some(mut staging_img) =
                ImageBuf::new_zeroed(enc_w, enc_h, PixelFormat::Bgra8Straight)
            else {
                return;
            };
            let mut last_good_frame = vec![0u8; frame_bytes];
            let mut has_last_good_frame = false;
                let show_click_zoom = crate::native_win::load_sandbox_config()
                    .get("recording")
                    .and_then(|r| r.get("showClickZoom"))
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                let mut cursor_overlay = CursorOverlay::new();
                let mut prev_l_down = false;
                let mut prev_r_down = false;
                let mut last_click_ms: u64 = 0;

            let frame_interval = Duration::from_secs_f64(1.0 / (safe_fps as f64));
            let mut next_deadline = Instant::now();
            let mut active_elapsed = Duration::ZERO;
            let mut active_segment_start: Option<Instant> = None;
            let in_flight = Arc::new(AtomicBool::new(false));
            let mut in_flight_since: Option<Instant> = None;
            let mut sync_wait_since: Option<Instant> = None;
            let mut frame_idx: u64 = 0;
            let mut last_pts: i64 = -1;
            let mut fps_window_start = Instant::now();
            let mut fps_window_frames: u64 = 0;
            let mut last_disk_check = Instant::now() - Duration::from_secs(10);

            while !stop_t.load(Ordering::Acquire) {
                let (
                    active,
                    is_recording,
                    is_paused,
                    rect,
                    clean_plate_studio,
                    show_click_effects,
                    output_path,
                    bitrate_mbps,
                ) = {
                    let g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                    let same = g.visible && g.session_id == sid;
                    let running = matches!(g.state, RecordState::Recording);
                    let paused = matches!(g.state, RecordState::Paused);
                    let ended = matches!(g.state, RecordState::Idle | RecordState::Stopping);
                    let clean_plate =
                        g.session_studio_mode && !g.session_format.eq_ignore_ascii_case("gif");
                    (
                        same && !ended,
                        running,
                        paused,
                        g.border.target_rect,
                        clean_plate,
                        g.session_show_click_effects,
                        g.session_output_path.clone(),
                        g.session_bitrate_mbps.max(2),
                    )
                };
                if !active {
                    break;
                }
                set_timeline_recorder_paused(is_paused || !is_recording);

                if !is_recording {
                    sync_wait_since = None;
                    if let Some(seg) = active_segment_start.take() {
                        active_elapsed += seg.elapsed();
                    }
                    std::thread::sleep(Duration::from_millis(16));
                    next_deadline = Instant::now();
                    continue;
                }
                if !SYNC_START_READY.load(Ordering::Acquire) {
                    let started_wait = sync_wait_since.get_or_insert_with(Instant::now);
                    if started_wait.elapsed().as_millis() >= REC_INIT_TIMEOUT_MS as u128 {
                        t3k_logging::t3k_warn!(
                            "SYNC_START_READY 等待超过 {}ms 熔断放行",
                            REC_INIT_TIMEOUT_MS
                        );
                        SYNC_START_READY.store(true, Ordering::Release);
                    } else {
                        std::thread::sleep(Duration::from_millis(8));
                        next_deadline = Instant::now();
                        continue;
                    }
                }
                sync_wait_since = None;

                if active_segment_start.is_none() {
                    active_segment_start = Some(Instant::now());
                    next_deadline = Instant::now();
                    fps_window_start = Instant::now();
                    fps_window_frames = 0;
                }
                if in_flight.load(Ordering::Acquire) {
                    if let Some(since) = in_flight_since
                        && since.elapsed().as_millis() >= REC_FRAME_TIMEOUT_MS as u128
                    {
                        t3k_logging::t3k_warn!(
                            "record-encode 视频帧回调超时 {}ms，解除阻塞防死锁",
                            REC_FRAME_TIMEOUT_MS
                        );
                        in_flight.store(false, Ordering::Release);
                        in_flight_since = None;
                    } else {
                        std::thread::sleep(Duration::from_millis(3));
                        continue;
                    }
                } else {
                    in_flight_since = None;
                }

                // 非演播室（或 GIF）绘制真实鼠标光标 + CursorOverlay 点击波纹；演播室非 GIF 保持 Clean-Plate
                let draw_cursor = !clean_plate_studio;
                let secure_desktop_active = is_desktop_temporarily_inaccessible();
                let mut cursor_pos = (rect.left - 100, rect.top - 100);
                let mut reused_placeholder = false;
                let (captured_ok, frame_src) = run_window_or_region_capture_step(
                    strict_window_mode,
                    secure_desktop_active,
                    staging_img.as_bytes_mut(),
                    |buf| wgc_capturer.as_mut().is_some_and(|wgc| wgc.capture_into_slice(buf)),
                    |buf| print_capturer.as_mut().is_some_and(|pw| pw.capture_into_slice(buf)),
                    |buf| {
                        hdr_capturer.as_mut().is_some_and(|hdr| {
                            hdr.capture_region_into_slice(
                                rect.left,
                                rect.top,
                                enc_w,
                                enc_h,
                                buf,
                            )
                        })
                    },
                    |buf| {
                        if let Some(ref mut gdi) = gdi_capturer
                            && let Some(pos) =
                                gdi.capture_into_slice(rect.left, rect.top, draw_cursor, buf)
                        {
                            cursor_pos = pos;
                            true
                        } else {
                            false
                        }
                    },
                );

                if captured_ok {
                    if draw_cursor && frame_src != CapturePumpFrameSource::GdiBitBlt {
                        let mut pt = POINT::default();
                        let live = unsafe { GetCursorPos(&mut pt) }.is_ok().then_some((pt.x, pt.y));
                        cursor_pos =
                            resolve_capture_pump_cursor_pos(frame_src, cursor_pos, draw_cursor, live);
                    }
                    if draw_cursor && show_click_effects {
                        let (cx, cy) = cursor_pos;
                        let now_ms = now_epoch_ms();
                        let l_down = unsafe {
                            (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
                        };
                        let r_down = unsafe {
                            (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0
                        };
                        if l_down && !prev_l_down {
                            cursor_overlay.trigger_click(cx, cy, now_ms, false);
                            last_click_ms = now_ms;
                        }
                        if r_down && !prev_r_down {
                            cursor_overlay.trigger_click(cx, cy, now_ms, true);
                            last_click_ms = now_ms;
                        }
                        prev_l_down = l_down;
                        prev_r_down = r_down;
                        let click_zoom_active = show_click_zoom
                            && (l_down
                                || r_down
                                || (last_click_ms != 0 && now_ms.saturating_sub(last_click_ms) <= 260));
                        let reg = CaptureRegionRect {
                            x: rect.left,
                            y: rect.top,
                            width: enc_w,
                            height: enc_h,
                        };
                        let _ = cursor_overlay.apply_to_frame(
                            &mut staging_img,
                            reg,
                            cx,
                            cy,
                            now_ms,
                            click_zoom_active,
                            true,
                        );
                    }
                    let src_b = staging_img.as_bytes();
                    if src_b.len() >= frame_bytes {
                        last_good_frame[..frame_bytes].copy_from_slice(&src_b[..frame_bytes]);
                        has_last_good_frame = true;
                    }
                } else {
                    // UAC 安全桌面 / 锁屏 / 暂空抓帧：补发上一有效帧或 TV-Black 占位帧，保证视频 PTS 与音频严格同步不断流
                    reused_placeholder = fill_secure_desktop_placeholder(
                        &last_good_frame,
                        has_last_good_frame,
                        &mut staging_img.as_bytes_mut()[..frame_bytes],
                    );
                }

                let bytes = staging_img.as_bytes();
                if bytes.len() >= frame_bytes {
                    unsafe {
                        std::ptr::copy_nonoverlapping(bytes.as_ptr(), slot_ptr, frame_bytes);
                    }
                    std::sync::atomic::fence(Ordering::SeqCst);

                    let cur_elapsed = active_elapsed
                        + active_segment_start
                            .map(|s| s.elapsed())
                            .unwrap_or(Duration::ZERO);
                    let elapsed_ms = cur_elapsed.as_millis() as u64;
                    let elapsed_pts =
                        (cur_elapsed.as_secs_f64() * (safe_fps as f64)).round() as i64;
                    let pts = elapsed_pts.max(last_pts + 1);
                    last_pts = pts;
                    let is_key = frame_idx.is_multiple_of((safe_fps as u64) * 2);
                    frame_idx += 1;
                    fps_window_frames += 1;

                    in_flight.store(true, Ordering::Release);
                    in_flight_since = Some(Instant::now());
                    let fl_cb = Arc::clone(&in_flight);
                    let sent = OverlayIpcClient::global().delegate_to_worker(
                        "record-encode",
                        "video-frame",
                        json!({
                            "sessionId": sid,
                            "pts": pts,
                            "width": enc_w,
                            "height": enc_h,
                            "stride": stride,
                            "pixelFormat": "bgra32",
                            "isKeyFrame": is_key,
                            "reusePreviousFrame": reused_placeholder
                        }),
                        move |_| {
                            fl_cb.store(false, Ordering::Release);
                        },
                    );

                    let win_secs = fps_window_start.elapsed().as_secs_f64();
                    let mut eff_fps_opt = None;
                    if win_secs >= 1.0 {
                        eff_fps_opt = Some((fps_window_frames as f64) / win_secs);
                        fps_window_start = Instant::now();
                        fps_window_frames = 0;
                    }

                    let mut disk_opt = None;
                    if last_disk_check.elapsed() >= Duration::from_secs(3) {
                        last_disk_check = Instant::now();
                        disk_opt = Some(probe_disk_storage_budget(&output_path, bitrate_mbps));
                    }

                    if sent == 0 {
                        in_flight.store(false, Ordering::Release);
                        in_flight_since = None;
                    } else if let Ok(mut g) = state_lock().lock()
                        && g.visible
                        && g.session_id == sid
                    {
                        g.frame_count = frame_idx;
                        g.floating_bar.elapsed_ms = elapsed_ms;
                        if let Some(ef) = eff_fps_opt {
                            g.effective_fps = ef;
                            g.performance_limited =
                                frame_idx > (safe_fps as u64) && ef < (safe_fps as f64) * 0.82;
                        }
                        if let Some((warn, rem)) = disk_opt {
                            g.storage_warning = warn;
                            g.estimated_remaining_sec = rem;
                        }
                    }
                }

                // 绝对时间 deadline 节拍器：稳定对齐目标帧率，防累积漂移与雪崩追帧
                next_deadline += frame_interval;
                let now = Instant::now();
                if next_deadline > now {
                    std::thread::sleep(next_deadline - now);
                } else if now.saturating_duration_since(next_deadline) > frame_interval * 2 {
                    next_deadline = now;
                }
            }
        })
        .ok();

    *video_producer_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(VideoFrameProducerHandle { stop, join });
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_record::select_window_capture_backend;

    #[test]
    fn window_capture_pump_selects_wgc_backend_for_valid_window_and_falls_back_cleanly() {
        assert_eq!(
            resolve_pump_window_backend_kind(true, 0),
            WindowCaptureBackendKind::GdiRegionFallback
        );
        assert_eq!(
            resolve_pump_window_backend_kind(false, 0x1234usize),
            WindowCaptureBackendKind::GdiRegionFallback
        );
        assert_eq!(
            select_window_capture_backend(true, true, true, true),
            WindowCaptureBackendKind::WgcDirect3D11
        );
        assert_eq!(
            select_window_capture_backend(true, true, false, true),
            WindowCaptureBackendKind::PrintWindow
        );
        // 测试当前桌面可见顶层窗口或桌面 HWND 不崩溃
        let desktop_hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow() };
        assert!(!desktop_hwnd.0.is_null());
        let _ = is_desktop_temporarily_inaccessible();
    }

    #[test]
    fn capture_pump_emits_placeholder_frame_when_secure_desktop_blocks_capture() {
        let mut last_good = vec![0u8; 64 * 4];
        for px in last_good.as_chunks_mut::<4>().0 {
            px[0] = 90;
            px[1] = 140;
            px[2] = 210;
            px[3] = 255;
        }
        let mut out = vec![0u8; 64 * 4];

        // 1. 若尚无有效历史帧，安全桌面阻塞时填充 TV-Black 安全暗底占位帧 [16,16,16,255]
        let reused_empty = fill_secure_desktop_placeholder(&last_good, false, &mut out);
        assert!(!reused_empty);
        assert_eq!(&out[0..4], &[16, 16, 16, 255]);

        // 2. 已有历史有效帧时，安全桌面切入期间补发上一帧占位，确保视频 PTS 不断流
        let reused_prev = fill_secure_desktop_placeholder(&last_good, true, &mut out);
        assert!(reused_prev);
        assert_eq!(&out[0..4], &[90, 140, 210, 255]);
    }

    #[test]
    fn window_mode_never_falls_through_to_gdi_bitblt_when_wgc_frame0_unready() {
        let mut gdi_called = 0usize;
        let mut hdr_called = 0usize;
        let mut pw_called = 0usize;
        let mut dummy = vec![0u8; 16];

        // 1. 窗口模式下 WGC Frame 0 尚未吐帧，但 PrintWindow 可用：优先走 PrintWindow，严禁触碰 BitBlt/HDR
        let (ok1, src1) = run_window_or_region_capture_step(
            true,
            false,
            &mut dummy,
            |_| false,
            |_| {
                pw_called += 1;
                true
            },
            |_| {
                hdr_called += 1;
                true
            },
            |_| {
                gdi_called += 1;
                true
            },
        );
        assert!(ok1);
        assert_eq!(src1, CapturePumpFrameSource::PrintWindow);
        assert_eq!(pw_called, 1);
        assert_eq!(gdi_called, 0);
        assert_eq!(hdr_called, 0);

        // 2. 窗口模式下 WGC Frame 0 未就绪且 PrintWindow 也暂空：必须落入占位帧路径，仍然禁止穿透桌面 BitBlt
        let (ok2, src2) = run_window_or_region_capture_step(
            true,
            false,
            &mut dummy,
            |_| false,
            |_| false,
            |_| {
                hdr_called += 1;
                true
            },
            |_| {
                gdi_called += 1;
                true
            },
        );
        assert!(!ok2);
        assert_eq!(src2, CapturePumpFrameSource::Placeholder);
        assert_eq!(gdi_called, 0);
        assert_eq!(hdr_called, 0);

        // 3. 非窗口区域模式下，HDR 不可用时才回落 GDI BitBlt
        let (ok3, src3) = run_window_or_region_capture_step(
            false,
            false,
            &mut dummy,
            |_| false,
            |_| false,
            |_| false,
            |_| {
                gdi_called += 1;
                true
            },
        );
        assert!(ok3);
        assert_eq!(src3, CapturePumpFrameSource::GdiBitBlt);
        assert_eq!(gdi_called, 1);

        // P1-D5: strict_window_mode / HDR path resolves live GetCursorPos instead of (rect.left - 100)
        assert_eq!(
            resolve_capture_pump_cursor_pos(
                CapturePumpFrameSource::Wgc,
                (-100, -100),
                true,
                Some((640, 360)),
            ),
            (640, 360)
        );
        assert_eq!(
            resolve_capture_pump_cursor_pos(
                CapturePumpFrameSource::DxgiHdr,
                (-100, -100),
                true,
                Some((812, 420)),
            ),
            (812, 420)
        );
    }
}
