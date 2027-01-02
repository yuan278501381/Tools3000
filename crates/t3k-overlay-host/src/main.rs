//! `Tools3000_Overlay.exe` (P3 统一原生视觉合成器) 主入口。
//!
//! 统一承载全部 23 类桌面浮窗/交互覆层 + 原 `Tools3000_WindowKit.exe` 5 大原生 D2D/DW 窗体：
//! - **0 GPUI、0 Slint、0 `t3k-hooks`、0 低级钩子**；
//! - **三通道 IPC**（控制面命名管道 + 实时流面 SHM 协调块/1000Hz 环 + 大载荷面 BGRA 贴图 50ms 原地重建）；
//! - **跨进程五档材质、通用圆角双保险与全窗关闭冷路径内存归 0 MB**；
//! - **支持 CLI 探针与无头冒烟** (`--probe-window <kind>`, `--headless-smoke`, `--managed --config`, `--dump-monitors`, `--capture-workspace`)。

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod capture;
mod capture_visibility;
mod dcomp_presenter;
mod dcomp_surface;
mod ipc_client;
mod ipc_dispatch;
mod ipc_dispatch_extras;
mod layered_presenter;
mod ledger_restore;
mod native_win;
mod overlay_i18n;
mod overlay_shell_guard;
mod overlays;
mod probe;
mod render;
mod studio_ocr;
mod surface_host;
mod theme_sync;
mod ui_native;
mod visual_snapshot;
mod visual_snapshot_phase3;
mod visual_snapshot_phase4;
mod window_manager;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use t3k_logging::{
    LogLevel, RotatingSinkConfig, flush_global_logger, init_global_logger, t3k_info, t3k_warn,
};
use windows::Win32::Foundation::{CloseHandle, HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetCurrentThreadId, OpenProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW, SetPriorityClass, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GWL_STYLE, GetClassNameW, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostQuitMessage, QS_ALLINPUT,
    TranslateMessage, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_QUIT, WM_SETTINGCHANGE, WS_CAPTION,
    WS_POPUP,
};
use windows::core::PWSTR;

use crate::ipc_client::{OverlayIpcClient, OverlayStartupArgs, parse_overlay_startup_args};
use crate::ipc_dispatch::{
    OverlayUiCommand, dispatch_host_command, init_ui_command_channel,
    overlay_compositor_idle_release_ms, process_ui_command_on_main_thread,
    register_main_ui_thread_id, take_trim_memory_requested,
};
use crate::native_win::now_epoch_ms;
use crate::overlays::gesture_hotzone::{
    consume_low_memory_epoch, consume_trim_memory_epoch, current_low_memory_epoch,
    current_trim_memory_epoch, ensure_memory_governance_observers_installed,
};
use crate::surface_host::{
    on_all_windows_closed_cold_path, on_all_windows_closed_explicit_cold_path,
    on_window_hidden_l1_surface_trim, record_idle_watermark_activity, should_purge_idle_and_exit,
    visible_window_count,
};
use crate::theme_sync::OverlayThemeHub;
use crate::window_manager::runtime::{shutdown_runtime_on_main_thread, tick_runtime_on_main_thread};

/// 计算 P3 主消息循环动态 L1 表面回收阈值（毫秒，对齐 8GB=15s / 16GB=25s / 32GB+=45s 硬件分档）。
#[inline]
fn current_idle_release_grace_ms() -> u64 {
    overlay_compositor_idle_release_ms().clamp(1_000, 120_000)
}

/// P3 主消息循环 L2 超长空闲深度设备销毁阈值（90 秒完全无交互销毁核心 GPU 设备壳至 all_zero=true，
/// 前 15~45 秒 L1 保持热设备壳保 F1 截图/手势 0ms 瞬开）。
const IDLE_L2_DEEP_RELEASE_MS: u64 = 90_000;

/// 关闭 Windows 11 后台 EcoQoS 电源降频节流并提升进程调度基座至 `ABOVE_NORMAL_PRIORITY_CLASS`，
/// 确保 CPU 100% 满载下全部原生浮层与手势 DComp 渲染线程稳定抢占物理性能核而不卡段（对标 WGestures 2）。
fn disable_eco_qos_for_overlay() {
    #[cfg(windows)]
    unsafe {
        let cur = GetCurrentProcess();
        let _ = SetPriorityClass(cur, ABOVE_NORMAL_PRIORITY_CLASS);
        #[repr(C)]
        struct ProcessPowerThrottlingState {
            version: u32,
            control_mask: u32,
            state_mask: u32,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetProcessInformation(
                hProcess: windows::Win32::Foundation::HANDLE,
                ProcessInformationClass: i32,
                ProcessInformation: *const core::ffi::c_void,
                ProcessInformationSize: u32,
            ) -> i32;
        }
        let state = ProcessPowerThrottlingState {
            version: 1,
            control_mask: 0x1,
            state_mask: 0,
        };
        let _ = SetProcessInformation(
            cur,
            4, // ProcessPowerThrottling
            (&state as *const ProcessPowerThrottlingState).cast(),
            std::mem::size_of::<ProcessPowerThrottlingState>() as u32,
        );
    }
}

fn is_parent_alive(parent_pid: u32) -> bool {
    if parent_pid == 0 {
        return true;
    }
    let Ok(h) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) }) else {
        return false;
    };
    let wait = unsafe { WaitForSingleObject(h, 0) };
    unsafe {
        let _ = windows::Win32::Foundation::CloseHandle(h);
    }
    wait.0 == 0x0000_0102 // WAIT_TIMEOUT -> 父进程依然存活
}

fn probe_foreground_window_for_mouse_stream(
    want_process: bool,
    want_fullscreen: bool,
) -> (String, String, bool) {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return (String::new(), String::new(), false);
    }

    let mut cls_buf = [0u16; 128];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    let cls = if cls_len > 0 {
        String::from_utf16_lossy(&cls_buf[..cls_len as usize])
    } else {
        String::new()
    };

    let exe = if want_process {
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != 0
            && let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        {
            let mut buf = [0u16; 260];
            let mut len = buf.len() as u32;
            let ok = unsafe {
                QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            }
            .is_ok();
            unsafe {
                let _ = CloseHandle(h);
            }
            if ok && len > 0 {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                full.rsplit(['\\', '/']).next().unwrap_or("").to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let is_ppt_slideshow = cls.eq_ignore_ascii_case("screenClass")
        || cls.eq_ignore_ascii_case("WPPFrameClass")
        || ((exe.eq_ignore_ascii_case("powerpnt.exe") || exe.eq_ignore_ascii_case("wpp.exe"))
            && (cls.to_ascii_lowercase().contains("slide")
                || cls.to_ascii_lowercase().contains("screen")));

    let is_fullscreen = if want_fullscreen
        && unsafe { IsWindowVisible(hwnd) }.as_bool()
        && !t3k_keycast::is_allowed_overlay_window_class(&cls)
        && !is_ppt_slideshow
        && !matches!(
            cls.as_str(),
            "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Progman"
                | "WorkerW"
                | "Chrome_WidgetWin_1"
                | "MozillaWindowClass"
        ) {
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
        let borderless = (style & WS_POPUP.0) != 0 || (style & WS_CAPTION.0) != WS_CAPTION.0;
        if borderless {
            let mut wrc = RECT::default();
            let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                GetWindowRect(hwnd, &mut wrc).is_ok()
                    && !mon.is_invalid()
                    && GetMonitorInfoW(mon, &mut mi).as_bool()
                    && wrc.left <= mi.rcMonitor.left + 1
                    && wrc.top <= mi.rcMonitor.top + 1
                    && wrc.right >= mi.rcMonitor.right - 1
                    && wrc.bottom >= mi.rcMonitor.bottom - 1
            }
        } else {
            false
        }
    } else {
        false
    };

    (exe, cls, is_fullscreen)
}

fn run_message_loop(
    args: &OverlayStartupArgs,
    exit_flag: &AtomicBool,
    cmd_rx: &Receiver<OverlayUiCommand>,
    standalone_locksmith: bool,
) {
    register_main_ui_thread_id(unsafe { GetCurrentThreadId() });
    let mut msg = MSG::default();
    let mut last_parent_check = Instant::now();
    let mut last_scroll_z_ms = 0u64;
    let mut last_dynamic_purge_ms = 0u64;
    let mut l1_surface_trimmed_for_idle = false;
    let mut cold_trimmed_for_warm_idle = false;
    let mut last_low_mem_epoch = current_low_memory_epoch();
    let mut last_trim_mem_epoch = current_trim_memory_epoch();
    let mut high_res_timer_boost = crate::overlays::keycast_overlay::HighResTimerBoostGuard::new();

    loop {
        if exit_flag.load(Ordering::Acquire) || OverlayIpcClient::global().is_shutdown_requested() {
            break;
        }

        while let Ok(cmd) = cmd_rx.try_recv() {
            process_ui_command_on_main_thread(cmd);
        }

        while unsafe { PeekMessageW(&mut msg, Some(HWND::default()), 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                exit_flag.store(true, Ordering::Release);
                break;
            }
            match msg.message {
                WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_DPICHANGED => {
                    OverlayThemeHub::global().refresh_local_environment();
                    crate::ui_native::refresh_theme_for_open_windows();
                }
                _ => {}
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        if exit_flag.load(Ordering::Acquire) {
            break;
        }

        // 驱动 WindowKit 5 窗运行时协调器（消费 CoherenceBlockReader + ui_native 事件）
        tick_runtime_on_main_thread();

        // 消费 Channel 2 1000Hz 输入流事件队列并路由至已激活的键鼠/标注/聚光灯浮层
        let stream_slots = OverlayIpcClient::global().drain_input_stream(64);
        if !stream_slots.is_empty() {
            let work = crate::overlays::keycast_overlay::query_active_monitor_work_area(
                crate::native_win::query_primary_work_area(),
            );
            if let Ok(mut kc) = crate::overlays::keycast_overlay::global_keycast_overlay().try_lock()
            {
                let ks = kc.machine.settings();
                let want_mouse = (ks.enabled || kc.machine.is_docked()) && ks.show_mouse;
                if want_mouse {
                    let has_discrete_mouse = stream_slots.iter().any(|s| {
                        s.event_kind == t3k_ipc::InputStreamEventKind::MouseButtonDown as u32
                            || (s.event_kind == t3k_ipc::InputStreamEventKind::MouseWheel as u32
                                && s.vk_or_button == 0)
                    });
                    if has_discrete_mouse {
                        let (live_exe, live_cls, live_fs) =
                            probe_foreground_window_for_mouse_stream(
                                ks.auto_mute_privacy_apps || !ks.privacy_excluded_apps.is_empty(),
                                ks.auto_bypass_fullscreen,
                            );
                        // 实时写回 last_fg_context，杜绝离开隐私应用后下一帧 MouseMove 沿用陈旧进程名误清鼠标回显
                        kc.update_foreground_context(live_exe, live_cls, live_fs);
                    }
                    let fg = kc.last_foreground_context().clone();
                    let _ = kc.consume_stream_and_update(&stream_slots, &fg, work);
                }
            }
            if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock()
                && sp.needs_input_stream()
            {
                // 同帧延迟渲染：仅在此处吸收流事件与粒子采样，交由下方唯一 tick_animation 统一渲染，杜绝单帧双呈递
                let _ = sp.consume_stream_events_deferred(&stream_slots);
            }
            if let Ok(mut an) = crate::overlays::annotator_overlay::global_screen_annotator().try_lock()
                && an.needs_input_stream()
            {
                let _ = an.consume_stream_events(&stream_slots);
            }
            if let Ok(mut sc) = crate::capture::scroll_overlay::ScrollCaptureOverlay::global().try_lock()
                && sc.visible
            {
                sc.handle_input_stream_slots(&stream_slots);
            }
        }

        // 驱动需要动画步进的轻量浮窗、贴图 GIF 帧调度与 QuickLook 播放计时
        let ts = now_epoch_ms();
        if ts.saturating_sub(last_dynamic_purge_ms) >= 500 {
            last_dynamic_purge_ms = ts;
            crate::dcomp_surface::purge_expired_dynamic_dcomp_surfaces(ts);
        }
        let _ = crate::capture::pin_windows::tick_gif_animations(16);
        crate::studio_ocr::recording_indicator::tick_recording_countdown_and_telemetry(ts);
        if let Ok(mut sc) = crate::capture::scroll_overlay::ScrollCaptureOverlay::global().try_lock()
            && sc.visible
        {
            sc.tick_poll_and_auto_scroll();
            if !sc.control_dragging
                && !sc.dock_dragging_scroll
                && ts.saturating_sub(last_scroll_z_ms) >= 100
            {
                last_scroll_z_ms = ts;
                crate::capture::scroll_overlay::enforce_scroll_z_order(&sc);
            }
        }
        let mut toast_animating = false;
        if let Ok(mut toast) = crate::overlays::toast_and_queue::global_toast_overlay().try_lock() {
            let _ = toast.tick();
            toast_animating = toast.is_animating();
        }
        let mut keycast_animating = false;
        let mut spotlight_animating = false;
        let mut annotator_animating = false;
        let mut hotzone_animating = false;
        if let Ok(mut kc) = crate::overlays::keycast_overlay::global_keycast_overlay().try_lock() {
            let _ = kc.tick_fade(ts);
            keycast_animating = kc.has_active_animation();
        }
        if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().try_lock()
            && sp.needs_animation_tick()
        {
            let _ = sp.tick_animation();
            spotlight_animating = true;
        }
        if let Ok(mut an) = crate::overlays::annotator_overlay::global_screen_annotator().try_lock()
            && an.has_active_animations()
        {
            let _ = an.tick_animations(ts);
            annotator_animating = true;
        }
        if let Ok(mut hz) = crate::overlays::gesture_hotzone::global_hot_zone_indicator().try_lock()
        {
            if hz.is_pulse_active() {
                let _ = hz.tick_pulse(ts);
            }
            if hz.is_fading_out() {
                hotzone_animating = hz.tick_fade_out(ts);
            }
        }
        if let Ok(mut pq) = crate::overlays::toast_and_queue::global_paste_queue_overlay().try_lock()
            && pq.visible
        {
            let _ = pq.tick_pulse(ts);
        }
        if let Ok(mut ql) = crate::overlays::dialog_and_tools::global_quicklook_host().try_lock() {
            ql.poll_native_hosts();
        }

        // 全窗关闭且闲置超时 -> 严格冷路径 trimWorkingSet 后退场归 0 MB
        if standalone_locksmith
            && let Ok(fl) = crate::overlays::dialog_and_tools::global_file_locksmith().try_lock()
            && !fl.visible
        {
            t3k_info!("独立提权 FileLocksmith 窗口已关闭，优雅退场");
            break;
        }
        let has_live_pins = crate::capture::pin_windows::live_pin_count() > 0;
        let gesture_engine = crate::overlays::gesture_hotzone::GestureRenderEngine::global();
        let gesture_active = gesture_engine.has_active_or_pending_work();
        let wm_active_ui = crate::window_manager::runtime::has_active_window_manager_ui_on_main_thread();
        let wm_stay_resident = crate::window_manager::runtime::should_stay_resident_on_main_thread();
        let has_active_overlay_anim = keycast_animating
            || spotlight_animating
            || annotator_animating
            || toast_animating
            || hotzone_animating;
        let any_active = compute_overlay_loop_any_active(
            visible_window_count(),
            has_live_pins,
            gesture_active,
            wm_active_ui,
            has_active_overlay_anim,
        );
        if any_active {
            l1_surface_trimmed_for_idle = false;
            cold_trimmed_for_warm_idle = false;
            record_idle_watermark_activity(ts);
        }

        let explicit_trim_now = take_trim_memory_requested()
            || consume_trim_memory_epoch(&mut last_trim_mem_epoch);
        let low_mem_now = consume_low_memory_epoch(&mut last_low_mem_epoch);
        let idle_grace_ms = current_idle_release_grace_ms();

        if !standalone_locksmith && !any_active {
            if explicit_trim_now || low_mem_now {
                if gesture_engine.try_run_cold_trim_if_idle(on_all_windows_closed_explicit_cold_path)
                {
                    l1_surface_trimmed_for_idle = true;
                    cold_trimmed_for_warm_idle = true;
                    t3k_info!(
                        "[INFO] P3 主循环响应低内存/主动清理事件 (low_memory={})：已执行 L2 深度释放 GPU 设备并修剪工作集，保持 keep_warm 进程壳待机",
                        low_mem_now
                    );
                }
            } else if !l1_surface_trimmed_for_idle
                && should_purge_idle_and_exit(ts, idle_grace_ms, has_live_pins)
            {
                if gesture_engine.is_keep_warm() || args.managed_wm_mode || wm_stay_resident {
                    if !t3k_graphics::SharedGpuContext::global().has_live_devices() {
                        // L2 已将 GPU 设备彻底归零且此后仅发生无 GPU 开销的短暂事件：静默闭环，杜绝冗余 L1/L2 日志刷屏
                        l1_surface_trimmed_for_idle = true;
                        cold_trimmed_for_warm_idle = true;
                    } else if gesture_engine
                        .try_run_cold_trim_if_idle(on_window_hidden_l1_surface_trim)
                    {
                        l1_surface_trimmed_for_idle = true;
                        t3k_info!(
                            "[INFO] P3 全部浮层关闭且空闲达 {}ms：已执行 L1 表面显存归零并保活核心 GPU 设备壳，下次 F1 截图/手势/窗口管理 0ms 瞬开（0% CPU 待机）",
                            idle_grace_ms
                        );
                    }
                } else if gesture_engine.try_run_cold_trim_if_idle(on_all_windows_closed_cold_path)
                {
                    t3k_info!(
                        "[INFO] P3 全部浮层关闭且空闲达 {}ms（keep_warm=false）：已释放闲置 GPU 设备与工作集并优雅退场",
                        idle_grace_ms
                    );
                    break;
                }
            } else if l1_surface_trimmed_for_idle
                && !cold_trimmed_for_warm_idle
                && should_purge_idle_and_exit(ts, IDLE_L2_DEEP_RELEASE_MS, has_live_pins)
                && (gesture_engine.is_keep_warm() || args.managed_wm_mode || wm_stay_resident)
                && gesture_engine.try_run_cold_trim_if_idle(on_all_windows_closed_cold_path)
            {
                cold_trimmed_for_warm_idle = true;
                t3k_info!(
                    "[INFO] P3 超长完全空闲达 {}ms：已执行 L2 深度释放闲置 GPU 设备与静默水位修剪，保持 keep_warm 进程壳待机（0% CPU）",
                    IDLE_L2_DEEP_RELEASE_MS
                );
            }
        }

        if last_parent_check.elapsed() >= Duration::from_millis(1000) {
            last_parent_check = Instant::now();
            if args.parent_pid != 0 && !is_parent_alive(args.parent_pid) {
                t3k_warn!(
                    "检测到父进程 PID={} 已退出，P3 合成器主动收尾退场",
                    args.parent_pid
                );
                break;
            }
        }

        // 智能事件驱动等待：活跃动画期启用动态 1ms 高精度定时器与 8ms(120Hz) 步进；常规活跃窗 12ms；纯空闲 200ms 零功耗挂起
        let high_freq_anim = has_active_overlay_anim;
        high_res_timer_boost.set_active(high_freq_anim);
        let has_active_ui = has_live_pins
            || visible_window_count() > 0
            || !stream_slots.is_empty()
            || high_freq_anim;
        let wait_ms: u32 = if high_freq_anim {
            8
        } else if has_active_ui {
            12
        } else {
            200
        };
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, wait_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }

    unsafe { PostQuitMessage(0) };
}

fn release_all_tls_caches_and_cold_path() {
    t3k_capture_markup::clear_text_raster_tls_cache();
    crate::capture::live_window::destroy_live_capture_windows();
    crate::studio_ocr::ocr_result::render::release_ocr_thread_local_caches();
    crate::capture::collage_editor::render::release_collage_icon_cache();
    crate::capture::scroll_overlay::editor_overlay::release_scroll_editor_bitmap_cache();
    crate::studio_ocr::studio_preview::release_studio_thread_local_caches();
    on_all_windows_closed_cold_path();
}

fn main() {
    disable_eco_qos_for_overlay();
    let raw_args: Vec<String> = std::env::args().collect();
    let parsed = parse_overlay_startup_args(raw_args.iter().map(String::as_str));

    let mut runtime_ns = t3k_isolation::RuntimeNamespace::from_env();
    if let Some(clean_ns) = parsed
        .namespace
        .as_deref()
        .and_then(t3k_isolation::sanitize_namespace_prefix)
    {
        let is_prod = clean_ns == t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        runtime_ns.prefix = clean_ns.clone();
        if !is_prod {
            runtime_ns.allow_scm_service = false;
        }
        // SAFETY: 此时处于进程入口单线程初始化阶段（尚未创建任何后台线程），同步显式 CLI --namespace
        // 至进程环境变量，保证启用 prod-namespace 编译的产物在传入 --namespace 时子模块与主入口 100% 物理隔离。
        unsafe {
            std::env::set_var(t3k_isolation::constants::ENV_RUNTIME_NS, &clean_ns);
            if !is_prod {
                std::env::set_var(t3k_isolation::constants::ENV_ALLOW_SCM_SERVICE, "0");
            }
        }
    }
    let log_dir = t3k_system::resolve_app_data_directory(&runtime_ns)
        .path
        .join("logs");
    let ns_stem = runtime_ns.prefix.as_str();
    let mut sink_cfg = RotatingSinkConfig::new(log_dir);
    sink_cfg.log_file_stem = format!("{ns_stem}_overlay");
    sink_cfg.min_level = LogLevel::from_env_or_default();
    let _logger = init_global_logger(sink_cfg);

    if parsed.headless_smoke {
        let code = probe::run_headless_smoke();
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(code);
    }

    if let Some(ref kind) = parsed.probe_window {
        let rep = probe::run_probe_window(kind);
        let json_str = serde_json::to_string_pretty(&rep).unwrap_or_else(|_| "{}".to_string());
        println!("{json_str}");
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(if rep.ok { 0 } else { 1 });
    }

    if let Some(ref out_dir) = parsed.snapshot_phase2 {
        let code = visual_snapshot::run_snapshot_phase2(std::path::Path::new(out_dir));
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(code);
    }

    if let Some(ref out_dir) = parsed.snapshot_phase3 {
        let code = visual_snapshot_phase3::run_snapshot_phase3(std::path::Path::new(out_dir));
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(code);
    }

    if let Some(ref out_dir) = parsed.snapshot_phase4 {
        let code = visual_snapshot_phase4::run_snapshot_phase4(std::path::Path::new(out_dir));
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(code);
    }

    // 兼容 WindowKit 一次性探测指令 (--dump-monitors / --capture-workspace / --managed)
    if let Some(code) = window_manager::handle_window_manager_cli(&raw_args) {
        release_all_tls_caches_and_cold_path();
        flush_global_logger();
        std::process::exit(code);
    }

    // 向 t3k-window-manager 注册 P3 原生 D2D/DW 五窗宿主与 P4 图标提取委托，注册长截图/拼图独立标注入口，并无条件安装进程级低内存与清理监听
    window_manager::register_window_manager_pal();
    capture::scroll_overlay::register_standalone_edit_launcher(
        capture::live_window::begin_standalone_image_edit_live,
    );
    OverlayThemeHub::global().refresh_local_environment();
    ensure_memory_governance_observers_installed();

    let cmd_rx = init_ui_command_channel();
    let exit_flag = Arc::new(AtomicBool::new(false));
    let exit_cb = Arc::clone(&exit_flag);
    OverlayIpcClient::global().set_command_handler(Arc::new(dispatch_host_command));

    let pipe_connected = match OverlayIpcClient::global().connect_from_args(
        &parsed,
        Arc::new(move || {
            exit_cb.store(true, Ordering::Release);
        }),
    ) {
        Ok(connected) => {
            t3k_info!(
                "Tools3000_Overlay 启动就绪 (pipe_connected={}, managed_wm={}, locksmith={}, parent_pid={})",
                connected,
                parsed.managed_wm_mode,
                parsed.file_locksmith_path.is_some(),
                parsed.parent_pid
            );
            if !connected && !parsed.managed_wm_mode && parsed.file_locksmith_path.is_none() {
                release_all_tls_caches_and_cold_path();
                flush_global_logger();
                return;
            }
            if connected || parsed.managed_wm_mode {
                // 在正常 --pipe / --managed 模式下同步激活 WindowKit 5 窗运行时控制器
                let ns = parsed
                    .namespace
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Tools3000");
                window_manager::activate_window_manager_runtime(
                    ns,
                    parsed.parent_pid,
                    parsed.config_path.as_deref(),
                );
            }
            connected
        }
        Err(err) => {
            t3k_warn!("P3 IPC 连接失败: {err}");
            flush_global_logger();
            std::process::exit(1);
        }
    };

    if let Some(ref lock_path) = parsed.file_locksmith_path
        && let Ok(mut fl) = crate::overlays::dialog_and_tools::global_file_locksmith().lock()
    {
        fl.open_and_scan(lock_path);
    }

    let standalone_locksmith = !pipe_connected && parsed.file_locksmith_path.is_some();
    if pipe_connected && !standalone_locksmith {
        // `#556` 启动毒丸熔断自动恢复上次未完成演播室会话（连续 >=2 次未稳态隔离进 quarantine/ 且保留原片 MP4）
        let _ = crate::studio_ocr::studio_preview::persistence::try_recover_studio_session_on_startup();
    }
    run_message_loop(&parsed, &exit_flag, &cmd_rx, standalone_locksmith);

    if let Ok(mut sp) = crate::overlays::spotlight_zoom::global_spotlight_overlay().lock() {
        sp.dismiss_spotlight();
    }
    if let Ok(mut an) = crate::overlays::annotator_overlay::global_screen_annotator().lock() {
        an.dismiss();
    }
    crate::overlays::gesture_hotzone::GestureRenderEngine::global().shutdown();
    shutdown_runtime_on_main_thread();
    crate::capture::live_window::destroy_live_capture_windows();
    crate::capture::pin_windows::close_all_pins();
    OverlayIpcClient::global().stop();
    release_all_tls_caches_and_cold_path();
    flush_global_logger();
}

/// 判定 P3 主消息循环本帧是否处于真实活跃交互/动画状态（严禁受被动背景 `stream_slots` 饿死 L1/L2 闲置回收）。
pub(crate) fn compute_overlay_loop_any_active(
    visible_windows: usize,
    has_live_pins: bool,
    gesture_active: bool,
    wm_active_ui: bool,
    has_active_overlay_anim: bool,
) -> bool {
    visible_windows > 0
        || has_live_pins
        || gesture_active
        || wm_active_ui
        || has_active_overlay_anim
}

#[cfg(test)]
mod tests {
    use super::compute_overlay_loop_any_active;

    #[test]
    fn compute_overlay_loop_any_active_allows_idle_reclaim_when_all_overlays_inactive() {
        assert!(!compute_overlay_loop_any_active(0, false, false, false, false));
        assert!(compute_overlay_loop_any_active(1, false, false, false, false));
        assert!(compute_overlay_loop_any_active(0, true, false, false, false));
        assert!(compute_overlay_loop_any_active(0, false, true, false, false));
        assert!(compute_overlay_loop_any_active(0, false, false, true, false));
        assert!(compute_overlay_loop_any_active(0, false, false, false, true));
    }
}
