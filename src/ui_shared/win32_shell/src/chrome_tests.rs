use super::*;
use crate::maximize_guard::{
    compute_desired_maximized_outer_rect, workspace_rect_to_screen_rect,
};

#[test]
fn dwm_backdrop_resolution_gracefully_degrades_on_unsupported_hosts() {
    assert_eq!(DwmBackdropMode::from_material_id("mica"), DwmBackdropMode::Mica);
    assert_eq!(DwmBackdropMode::from_material_id("mica_alt"), DwmBackdropMode::MicaAlt);
    assert_eq!(DwmBackdropMode::from_material_id("acrylic"), DwmBackdropMode::Acrylic);
    assert_eq!(DwmBackdropMode::from_material_id("solid"), DwmBackdropMode::None);
    assert_eq!(DwmBackdropMode::from_material_id("warm"), DwmBackdropMode::None);

    assert_eq!(DwmBackdropMode::None.dwmsbt_value(), 1);
    assert_eq!(DwmBackdropMode::Mica.dwmsbt_value(), 2);
    assert_eq!(DwmBackdropMode::Acrylic.dwmsbt_value(), 3);
    assert_eq!(DwmBackdropMode::MicaAlt.dwmsbt_value(), 4);

    assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Mica, true), DwmBackdropMode::Mica);
    assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Acrylic, true), DwmBackdropMode::Acrylic);
    assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Mica, false), DwmBackdropMode::None);
    assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::MicaAlt, false), DwmBackdropMode::None);
    assert_eq!(resolve_effective_dwm_backdrop(DwmBackdropMode::Acrylic, false), DwmBackdropMode::None);
}

#[test]
fn frameless_resizable_window_always_retains_ws_thickframe_for_8way_resize_and_aero_snap() {
    let stripped = compute_frameless_style_bits(WS_POPUP.0 as isize, false, true);
    assert_ne!(stripped & (WS_THICKFRAME.0 as isize), 0);
    assert_ne!(stripped & (WS_MAXIMIZEBOX.0 as isize), 0);
    assert_ne!(stripped & (WS_MINIMIZEBOX.0 as isize), 0);
    assert_ne!(stripped & (WS_SYSMENU.0 as isize), 0);
    assert_eq!(stripped & (WS_CAPTION.0 as isize), 0);
    assert_eq!(stripped & (WS_POPUP.0 as isize), 0);

    let popup = compute_frameless_style_bits(stripped, true, false);
    assert_eq!(popup & (WS_THICKFRAME.0 as isize), 0);
    assert_ne!(popup & (WS_POPUP.0 as isize), 0);
}

#[test]
fn dwm_backdrop_diff_suppresses_redundant_calls_and_only_mutates_changed_attrs() {
    // 首次初始化：margins + dark + backdrop 三项全置位
    let first = compute_dwm_backdrop_diff(None, false, DwmBackdropMode::Mica);
    assert!(first.need_zero_margins);
    assert!(first.need_dark_and_border);
    assert!(first.need_backdrop_attr);
    assert!(!first.is_noop());

    // 同态重入（例如切换强调色 / 重复 IPC 回声）：零次 Win32 调用
    let same = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), false, DwmBackdropMode::Mica);
    assert!(same.is_noop());

    // 纯净瓷纸 <-> 护眼暖纸（均为 DwmBackdropMode::None）：零次 Win32 调用
    let solid_warm = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::None)), false, DwmBackdropMode::None);
    assert!(solid_warm.is_noop());

    // 仅切材质（云母 -> 亚克力）：不触碰 margins 与 dark/border，只更新 backdrop 属性
    let mat_only = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), false, DwmBackdropMode::Acrylic);
    assert!(!mat_only.need_zero_margins);
    assert!(!mat_only.need_dark_and_border);
    assert!(mat_only.need_backdrop_attr);

    // 仅切深浅色：不触碰 margins 与 backdrop，只更新 dark/border
    let dark_only = compute_dwm_backdrop_diff(Some((false, DwmBackdropMode::Mica)), true, DwmBackdropMode::Mica);
    assert!(!dark_only.need_zero_margins);
    assert!(dark_only.need_dark_and_border);
    assert!(!dark_only.need_backdrop_attr);
}

#[test]
fn hit_test_8way_detects_all_edges_and_corners() {
    assert_eq!(hit_test_8way_rect(102, 102, 100, 100, 900, 700, 6), HTTOPLEFT);
    assert_eq!(hit_test_8way_rect(898, 102, 100, 100, 900, 700, 6), HTTOPRIGHT);
    assert_eq!(hit_test_8way_rect(102, 698, 100, 100, 900, 700, 6), HTBOTTOMLEFT);
    assert_eq!(hit_test_8way_rect(898, 698, 100, 100, 900, 700, 6), HTBOTTOMRIGHT);
    assert_eq!(hit_test_8way_rect(102, 400, 100, 100, 900, 700, 6), HTLEFT);
    assert_eq!(hit_test_8way_rect(898, 400, 100, 100, 900, 700, 6), HTRIGHT);
    assert_eq!(hit_test_8way_rect(400, 102, 100, 100, 900, 700, 6), HTTOP);
    assert_eq!(hit_test_8way_rect(400, 698, 100, 100, 900, 700, 6), HTBOTTOM);
    assert_eq!(hit_test_8way_rect(400, 400, 100, 100, 900, 700, 6), HTCLIENT);
}

#[test]
fn attach_thread_probe_rejects_hung_unresponsive_and_capture_overlay_windows() {
    let healthy = AttachThreadProbeInput {
        fg_valid_window: true,
        fg_tid: 2001,
        cur_tid: 1001,
        fg_is_hung: false,
        wm_null_responsive: true,
        unsafe_overlay_class: false,
    };
    assert!(should_allow_attach_thread_input(healthy));

    // 无效窗口或同线程绝不挂载
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        fg_valid_window: false,
        ..healthy
    }));
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        fg_tid: 0,
        ..healthy
    }));
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        fg_tid: 1001,
        ..healthy
    }));

    // 挂起窗口、50ms WM_NULL 超时窗口、微信/系统截图覆盖层必须严禁 AttachThreadInput
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        fg_is_hung: true,
        ..healthy
    }));
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        wm_null_responsive: false,
        ..healthy
    }));
    assert!(!should_allow_attach_thread_input(AttachThreadProbeInput {
        unsafe_overlay_class: true,
        ..healthy
    }));

    // 外部截图覆盖层类名识别回归
    assert!(is_unsafe_attach_target_class("WeChatScreenShot"));
    assert!(is_unsafe_attach_target_class("SnapshotWnd"));
    assert!(is_unsafe_attach_target_class("ScreenClippingHost"));
    assert!(is_unsafe_attach_target_class("TXGuiFoundation"));
    assert!(!is_unsafe_attach_target_class("Notepad"));
    assert!(!is_unsafe_attach_target_class("Chrome_WidgetWin_1"));
    assert!(!is_unsafe_attach_target_class(""));
}

#[test]
fn foreground_show_cmd_handles_maximized_iconic_and_zoomed_states() {
    assert_eq!(compute_foreground_show_cmd(true, false, false), SW_SHOWMAXIMIZED);
    assert_eq!(compute_foreground_show_cmd(true, true, false), SW_SHOWMAXIMIZED);
    assert_eq!(compute_foreground_show_cmd(false, true, false), SW_RESTORE);
    assert_eq!(compute_foreground_show_cmd(false, false, true), SW_RESTORE);
    assert_eq!(compute_foreground_show_cmd(false, false, false), SW_SHOW);
}

#[test]
fn gpui_maximize_guard_and_reassert_fail_closed_safely_on_null_hwnd() {
    let null_hwnd = HWND(std::ptr::null_mut());
    assert!(!install_gpui_maximize_backdrop_guard(null_hwnd));
    assert!(!has_active_translucent_backdrop(null_hwnd));
    assert!(!reassert_dwm_surface_backdrop(null_hwnd, false));
    assert!(!reassert_dwm_surface_backdrop(null_hwnd, true));
    assert!(!is_window_covering_full_monitor(null_hwnd));
    assert!(!crate::maximize_guard::is_hwnd_flagged_full_monitor(null_hwnd));
    cleanup_dwm_backdrop_cache(null_hwnd);
}

#[test]
fn live_win32_subclasses_clamp_maximized_nccalcsize_minmax_and_preserve_dwm_light_mica() {
    use windows::core::w;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::Graphics::Dwm::DwmGetWindowAttribute;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW,
        WINDOW_EX_STYLE, WNDCLASSW, WS_MAXIMIZE, WS_OVERLAPPEDWINDOW,
    };

    unsafe extern "system" fn dummy_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe {
        let hinst = HINSTANCE::default();
        let cls = w!("Tools3000_Issue444_TestWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dummy_wnd_proc),
            hInstance: hinst,
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        // 1. 验证 GPUI 主窗守护子类：浅色 Mica 建窗 + WM_NCCALCSIZE 最大化收敛 + 系统 ImmersiveColorSet 广播防覆写
        let hwnd_gpui = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Issue444_GpuiGuard"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            900,
            640,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW gpui");
        assert!(install_gpui_maximize_backdrop_guard(hwnd_gpui));
        // 幂等二次安装不重复挂载
        assert!(install_gpui_maximize_backdrop_guard(hwnd_gpui));
        let _ = apply_dwm_surface_backdrop_force(hwnd_gpui, false, DwmBackdropMode::Mica);

        // 模拟窗口处于最大化态（保持隐藏，零屏幕闪烁），并传入覆盖整屏溢出矩形测试 WM_NCCALCSIZE 收敛
        let prev_style = GetWindowLongPtrW(hwnd_gpui, GWL_STYLE);
        SetWindowLongPtrW(hwnd_gpui, GWL_STYLE, prev_style | (WS_MAXIMIZE.0 as isize));

        let hmon = MonitorFromWindow(hwnd_gpui, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        assert!(GetMonitorInfoW(hmon, &mut mi).as_bool());

        let mut ncc = NCCALCSIZE_PARAMS::default();
        ncc.rgrc[0] = RECT {
            left: mi.rcMonitor.left - 12,
            top: mi.rcMonitor.top - 12,
            right: mi.rcMonitor.right + 12,
            bottom: mi.rcMonitor.bottom + 12,
        };
        let lr = SendMessageW(
            hwnd_gpui,
            WM_NCCALCSIZE,
            Some(WPARAM(1)),
            Some(LPARAM(&mut ncc as *mut NCCALCSIZE_PARAMS as isize)),
        );
        assert_eq!(lr, LRESULT(0));
        // 必须严格收敛在 rcWork 内（绝不覆盖任务栏，且绝不溢出 8~12px）
        assert!(ncc.rgrc[0].left >= mi.rcWork.left);
        assert!(ncc.rgrc[0].top >= mi.rcWork.top);
        assert!(ncc.rgrc[0].right <= mi.rcWork.right);
        assert!(ncc.rgrc[0].bottom <= mi.rcWork.bottom);

        // 验证系统广播 ImmersiveColorSet 后，浅色 (dark=0) 与 Mica (2) 均被立即重申守住
        let setting_name: Vec<u16> = "ImmersiveColorSet\0".encode_utf16().collect();
        let _ = SendMessageW(
            hwnd_gpui,
            WM_SETTINGCHANGE,
            Some(WPARAM(0)),
            Some(LPARAM(setting_name.as_ptr() as isize)),
        );
        let mut dark_attr: i32 = -1;
        if DwmGetWindowAttribute(
            hwnd_gpui,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&mut dark_attr as *mut i32).cast(),
            std::mem::size_of::<i32>() as u32,
        )
        .is_ok()
        {
            assert_eq!(dark_attr, 0, "浅色模式 DWMWA_USE_IMMERSIVE_DARK_MODE 绝不可被篡改为深色");
        }
        let _ = DestroyWindow(hwnd_gpui);
        assert!(!has_active_translucent_backdrop(hwnd_gpui));

        // 2. 验证 universal_frameless_subclass_proc（无 WS_CAPTION）：WM_GETMINMAXINFO + WM_NCCALCSIZE 均严格受限于 rcWork
        let hwnd_uni = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Issue444_Universal"),
            WS_OVERLAPPEDWINDOW,
            120,
            120,
            800,
            600,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW universal");
        assert!(install_universal_frameless_subclass(
            hwnd_uni,
            UniversalWindowChromeConfig {
                dark: false,
                ..Default::default()
            }
        ));
        let mut mmi = MINMAXINFO::default();
        let _ = SendMessageW(
            hwnd_uni,
            WM_GETMINMAXINFO,
            Some(WPARAM(0)),
            Some(LPARAM(&mut mmi as *mut MINMAXINFO as isize)),
        );
        let expected_work_w = mi.rcWork.right - mi.rcWork.left;
        let expected_work_h = mi.rcWork.bottom - mi.rcWork.top;
        assert!(
            mmi.ptMaxSize.x > 0 && mmi.ptMaxSize.x <= expected_work_w,
            "无 WS_CAPTION 最大化宽 {} 不得超出工作区宽 {}",
            mmi.ptMaxSize.x,
            expected_work_w
        );
        assert!(
            mmi.ptMaxSize.y > 0 && mmi.ptMaxSize.y <= expected_work_h,
            "无 WS_CAPTION 最大化高 {} 不得超出工作区高 {}",
            mmi.ptMaxSize.y,
            expected_work_h
        );

        let uni_style = GetWindowLongPtrW(hwnd_uni, GWL_STYLE);
        SetWindowLongPtrW(hwnd_uni, GWL_STYLE, uni_style | (WS_MAXIMIZE.0 as isize));
        let mut ncc2 = NCCALCSIZE_PARAMS::default();
        ncc2.rgrc[0] = RECT {
            left: mi.rcMonitor.left - 8,
            top: mi.rcMonitor.top - 8,
            right: mi.rcMonitor.right + 8,
            bottom: mi.rcMonitor.bottom + 8,
        };
        let lr2 = SendMessageW(
            hwnd_uni,
            WM_NCCALCSIZE,
            Some(WPARAM(1)),
            Some(LPARAM(&mut ncc2 as *mut NCCALCSIZE_PARAMS as isize)),
        );
        assert_eq!(lr2, LRESULT(0));
        assert!(ncc2.rgrc[0].left >= mi.rcWork.left);
        assert!(ncc2.rgrc[0].top >= mi.rcWork.top);
        assert!(ncc2.rgrc[0].right <= mi.rcWork.right);
        assert!(ncc2.rgrc[0].bottom <= mi.rcWork.bottom);

        let _ = DestroyWindow(hwnd_uni);
    }
}

#[test]
fn ime_composition_lparam_resolution_and_live_subclass_tracking_are_exact() {
    use windows::core::w;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::UI::Input::Ime::{GCS_COMPATTR, GCS_CURSORPOS};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SendMessageW,
        WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_POPUP,
    };

    // 1. 纯函数状态转移校验
    assert!(resolve_ime_composing_from_composition_lparam(false, GCS_COMPSTR.0));
    assert!(resolve_ime_composing_from_composition_lparam(true, GCS_COMPSTR.0 | GCS_RESULTSTR.0));
    assert!(!resolve_ime_composing_from_composition_lparam(true, GCS_RESULTSTR.0));
    assert!(!resolve_ime_composing_from_composition_lparam(true, 0));
    // 纯光标/属性更新必须保持先前状态，严防误清空组字态
    assert!(resolve_ime_composing_from_composition_lparam(true, GCS_CURSORPOS.0 | GCS_COMPATTR.0));
    assert!(!resolve_ime_composing_from_composition_lparam(false, GCS_CURSORPOS.0));
    assert!(!install_gpui_ime_observer(HWND(std::ptr::null_mut())));

    unsafe extern "system" fn dummy_ime_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe {
        let cls = w!("Tools3000_Issue474_ImeTestWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dummy_ime_proc),
            hInstance: HINSTANCE::default(),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        // 2. 主窗守护子类：跟踪 WM_IME_STARTCOMPOSITION / WM_IME_COMPOSITION / WM_IME_ENDCOMPOSITION
        let hwnd_main = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Issue474_Main"),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            320,
            200,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW main");
        assert!(install_gpui_maximize_backdrop_guard(hwnd_main));
        assert!(!is_ime_composing(hwnd_main));
        let _ = SendMessageW(hwnd_main, WM_IME_STARTCOMPOSITION, Some(WPARAM(0)), Some(LPARAM(0)));
        assert!(is_ime_composing(hwnd_main));
        let _ = SendMessageW(
            hwnd_main,
            WM_IME_COMPOSITION,
            Some(WPARAM(0)),
            Some(LPARAM(GCS_CURSORPOS.0 as isize)),
        );
        assert!(is_ime_composing(hwnd_main));
        let _ = SendMessageW(
            hwnd_main,
            WM_IME_COMPOSITION,
            Some(WPARAM(0)),
            Some(LPARAM(GCS_RESULTSTR.0 as isize)),
        );
        assert!(!is_ime_composing(hwnd_main));
        let _ = SendMessageW(
            hwnd_main,
            WM_IME_COMPOSITION,
            Some(WPARAM(0)),
            Some(LPARAM(GCS_COMPSTR.0 as isize)),
        );
        assert!(is_ime_composing(hwnd_main));
        let _ = SendMessageW(hwnd_main, WM_IME_ENDCOMPOSITION, Some(WPARAM(0)), Some(LPARAM(0)));
        assert!(!is_ime_composing(hwnd_main));
        let _ = DestroyWindow(hwnd_main);
        assert!(query_ime_tracked_state(hwnd_main.0 as isize).is_none());

        // 3. 悬浮弹窗纯观测子类：同样零 ImmGetContext 精准追踪
        let hwnd_popup = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Issue474_Popup"),
            WS_POPUP,
            0,
            0,
            320,
            140,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW popup");
        assert!(install_gpui_ime_observer(hwnd_popup));
        assert!(install_gpui_ime_observer(hwnd_popup)); // 幂等
        assert!(!is_ime_composing(hwnd_popup));
        let _ = SendMessageW(hwnd_popup, WM_IME_STARTCOMPOSITION, Some(WPARAM(0)), Some(LPARAM(0)));
        assert!(is_ime_composing(hwnd_popup));
        let _ = SendMessageW(hwnd_popup, WM_IME_ENDCOMPOSITION, Some(WPARAM(0)), Some(LPARAM(0)));
        assert!(!is_ime_composing(hwnd_popup));
        let _ = DestroyWindow(hwnd_popup);
        assert!(query_ime_tracked_state(hwnd_popup.0 as isize).is_none());
    }
}

#[test]
fn swapchain_resync_tracker_handles_minimize_restore_maximize_and_show_drift_without_loops() {
    let mut tracker = SwapchainResyncTracker {
        last_client_w: 1120,
        last_client_h: 820,
        ..Default::default()
    };

    // 1. 常规拖窗缩放不触发额外补发
    assert_eq!(tracker.on_wm_size(SIZE_RESTORED as usize, 1200, 860), None);
    assert_eq!((tracker.last_client_w, tracker.last_client_h), (1200, 860));
    assert!(!tracker.was_minimized);
    assert!(!tracker.pending_swapchain_resync);

    // 2. 最小化 -> 还原：必须补发一次幂等 WM_SIZE，且补发到达后自动清标志绝不二次重入
    assert_eq!(tracker.on_wm_size(SIZE_MINIMIZED as usize, 0, 0), None);
    assert!(tracker.was_minimized);
    assert_eq!(
        tracker.on_wm_size(SIZE_RESTORED as usize, 1200, 860),
        Some(SwapchainResyncAction {
            size_type: SIZE_RESTORED as usize,
            width: 1200,
            height: 860,
        })
    );
    assert!(!tracker.was_minimized);
    assert!(tracker.pending_swapchain_resync);
    // 补发的那一条到达 -> 消费 pending 标志，不再发第二条（0 无限循环）
    assert_eq!(tracker.on_wm_size(SIZE_RESTORED as usize, 1200, 860), None);
    assert!(!tracker.pending_swapchain_resync);

    // 3. 最小化 -> 最大化跨尺寸恢复（复现 Win11 / WinServer RDP 1928x1846 -> 1950x1858 裁切）
    assert_eq!(tracker.on_wm_size(SIZE_MINIMIZED as usize, 0, 0), None);
    assert_eq!(
        tracker.on_wm_size(SIZE_MAXIMIZED as usize, 1950, 1858),
        Some(SwapchainResyncAction {
            size_type: SIZE_MAXIMIZED as usize,
            width: 1950,
            height: 1858,
        })
    );
    assert_eq!((tracker.last_client_w, tracker.last_client_h), (1950, 1858));
    // 挂起期间即便收到 WM_SHOWWINDOW / WM_DISPLAYCHANGE 也不重复补发
    assert_eq!(
        tracker.on_surface_geometry_event(true, false, true, 1950, 1858),
        None
    );
    assert_eq!(tracker.on_wm_size(SIZE_MAXIMIZED as usize, 1950, 1858), None);
    assert!(!tracker.pending_swapchain_resync);

    // 4. WM_SHOWWINDOW 隐藏复显 & WM_DPICHANGED / WM_DISPLAYCHANGE 尺寸漂移补发
    assert_eq!(
        tracker.on_surface_geometry_event(true, false, false, 1950, 1858),
        Some(SwapchainResyncAction {
            size_type: SIZE_RESTORED as usize,
            width: 1950,
            height: 1858,
        })
    );
    assert_eq!(tracker.on_wm_size(SIZE_RESTORED as usize, 1950, 1858), None);

    // 非复显事件尺寸未变 -> 无多余补发；尺寸发生漂移 -> 精确补发新尺寸
    assert_eq!(
        tracker.on_surface_geometry_event(false, false, false, 1950, 1858),
        None
    );
    assert_eq!(
        tracker.on_surface_geometry_event(false, false, false, 1600, 900),
        Some(SwapchainResyncAction {
            size_type: SIZE_RESTORED as usize,
            width: 1600,
            height: 900,
        })
    );
    // 最小化态 / 零尺寸永不误补发
    tracker.pending_swapchain_resync = false;
    assert_eq!(
        tracker.on_surface_geometry_event(true, true, false, 1600, 900),
        None
    );
    assert_eq!(
        tracker.on_surface_geometry_event(true, false, false, 0, 900),
        None
    );

    // lparam 打包/解包保真校验
    let packed = pack_wm_size_lparam(3840, 2160);
    assert_eq!(unpack_wm_size_lparam(packed), (3840, 2160));
}

#[test]
fn live_gpui_guard_posts_single_resync_wm_size_on_minimize_restore_maximize_and_show() {
    use windows::core::w;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, SendMessageW, MSG, PM_REMOVE, WINDOW_EX_STYLE, WNDCLASSW,
        WS_OVERLAPPEDWINDOW,
    };

    unsafe extern "system" fn dummy_resync_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe {
        let cls = w!("Tools3000_SwapchainResync_TestWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dummy_resync_proc),
            hInstance: HINSTANCE::default(),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("SwapchainResyncGuard"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            920,
            640,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW resync");
        assert!(install_gpui_maximize_backdrop_guard(hwnd));

        let mut cr = RECT::default();
        assert!(GetClientRect(hwnd, &mut cr).is_ok());
        let real_w = cr.right - cr.left;
        let real_h = cr.bottom - cr.top;
        assert!(real_w > 0 && real_h > 0);

        let drain_posted_wm_size = |target: HWND| -> Vec<(usize, i32, i32)> {
            let mut out = Vec::new();
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, Some(target), WM_SIZE, WM_SIZE, PM_REMOVE).as_bool() {
                let (w, h) = unpack_wm_size_lparam(msg.lParam);
                out.push((msg.wParam.0, w, h));
                let _ = DispatchMessageW(&msg);
            }
            out
        };
        let _ = drain_posted_wm_size(hwnd);

        // 1. 最小化 -> 还原：恰好补发 1 条 WM_SIZE，分发消费后再无二次补发（0 循环）
        let _ = SendMessageW(hwnd, WM_SIZE, Some(WPARAM(SIZE_MINIMIZED as usize)), Some(LPARAM(0)));
        let _ = SendMessageW(
            hwnd,
            WM_SIZE,
            Some(WPARAM(SIZE_RESTORED as usize)),
            Some(pack_wm_size_lparam(real_w, real_h)),
        );
        let posted1 = drain_posted_wm_size(hwnd);
        assert_eq!(posted1, vec![(SIZE_RESTORED as usize, real_w, real_h)]);
        assert!(
            drain_posted_wm_size(hwnd).is_empty(),
            "补发消费后绝不可出现二次重入循环"
        );

        // 2. 最小化 -> 最大化跨尺寸：同样恰好补发 1 条并保留 SIZE_MAXIMIZED 标志，消费后 0 循环
        let _ = SendMessageW(hwnd, WM_SIZE, Some(WPARAM(SIZE_MINIMIZED as usize)), Some(LPARAM(0)));
        let _ = SendMessageW(
            hwnd,
            WM_SIZE,
            Some(WPARAM(SIZE_MAXIMIZED as usize)),
            Some(pack_wm_size_lparam(1950, 1858)),
        );
        let posted2 = drain_posted_wm_size(hwnd);
        assert_eq!(posted2, vec![(SIZE_MAXIMIZED as usize, 1950, 1858)]);
        assert!(drain_posted_wm_size(hwnd).is_empty());

        // 3. WM_SHOWWINDOW(wparam=1) 从隐藏复显且客户区与上次记录漂移：补发真实 GetClientRect 尺寸且 0 循环
        let _ = SendMessageW(hwnd, WM_SHOWWINDOW, Some(WPARAM(1)), Some(LPARAM(0)));
        let posted3 = drain_posted_wm_size(hwnd);
        assert_eq!(posted3, vec![(SIZE_RESTORED as usize, real_w, real_h)]);
        assert!(drain_posted_wm_size(hwnd).is_empty());

        let _ = DestroyWindow(hwnd);
    }
}

#[test]
fn record_external_dwm_backdrop_mode_syncs_cached_mode_without_resetting_dark_or_margins() {
    let fake_hwnd = HWND(0x0001_7788usize as *mut core::ffi::c_void);
    cleanup_dwm_backdrop_cache(fake_hwnd);
    // 未登记句柄调用必须为安全 no-op（不提前伪造缓存，确保首次 apply 仍会初始化 zero_margins 与 dark）
    record_external_dwm_backdrop_mode(fake_hwnd, DwmBackdropMode::Mica);
    assert!(!has_active_translucent_backdrop(fake_hwnd));

    // 登记后仅刷新 mode 字段，dark 与初始化态保持不变
    if let Ok(mut map) = dwm_backdrop_cache().lock() {
        map.insert(
            fake_hwnd.0 as isize,
            DwmBackdropWindowState {
                dark: true,
                mode: DwmBackdropMode::None,
            },
        );
    }
    record_external_dwm_backdrop_mode(fake_hwnd, DwmBackdropMode::Mica);
    let state = dwm_backdrop_cache()
        .lock()
        .ok()
        .and_then(|map| map.get(&(fake_hwnd.0 as isize)).copied())
        .expect("cached entry must remain present");
    assert!(state.dark, "dark flag must remain preserved");
    assert_eq!(state.mode, DwmBackdropMode::Mica);
    // 紧随其后切换到 Acrylic 时 diff.need_backdrop_attr 必须为 true，切换到 Mica 则完全 noop（0 双写）
    let diff_to_mica = compute_dwm_backdrop_diff(Some((state.dark, state.mode)), true, DwmBackdropMode::Mica);
    assert!(diff_to_mica.is_noop());
    let diff_to_acrylic =
        compute_dwm_backdrop_diff(Some((state.dark, state.mode)), true, DwmBackdropMode::Acrylic);
    assert!(diff_to_acrylic.need_backdrop_attr);
    assert!(!diff_to_acrylic.need_zero_margins);
    assert!(!diff_to_acrylic.need_dark_and_border);

    cleanup_dwm_backdrop_cache(fake_hwnd);
}

#[test]
fn issue525_nccalcsize_invariant_never_expands_shrunken_outer_and_clamps_overflow() {
    // 复现 GitHub Issue #525：2880x1800 @ 200% DPI，工作区 (0,0)-(2880,1704)，边框 16px
    let target_client = PhysicalRect::new(0, 0, 2880, 1704);

    // 1. 案发现场：WS_MAXIMIZE 窗口被意外缩成 1950x1084 非最大化外框 -> 必须返回 None，绝不撑大成 2880x1704！
    let shrunken_1950 = PhysicalRect::new(465, 310, 465 + 1950, 310 + 1084);
    assert_eq!(
        clamp_maximized_nccalcsize_rect(shrunken_1950, target_client),
        None
    );

    // 2. 正常最大化外框 (-16,-16)-(2896,1720) -> 精准向内收敛至 (0,0)-(2880,1704)
    let normal_max_outer = PhysicalRect::new(-16, -16, 2896, 1720);
    assert_eq!(
        clamp_maximized_nccalcsize_rect(normal_max_outer, target_client),
        Some(target_client)
    );

    // 3. 溢出覆盖任务栏的外框 (-16,-16)-(2896,1816) -> 精准收敛至安全工作区 (0,0)-(2880,1704)
    let taskbar_overflow = PhysicalRect::new(-16, -16, 2896, 1816);
    assert_eq!(
        clamp_maximized_nccalcsize_rect(taskbar_overflow, target_client),
        Some(target_client)
    );

    // 4. 临界 >=85% 但局部缩进的外框 (100, 0, 2700, 1704) -> 只取交集，四边严格 <= incoming_outer，绝不撑破外框 1px！
    let partial_90 = PhysicalRect::new(100, 0, 2700, 1704);
    let clamped_90 = clamp_maximized_nccalcsize_rect(partial_90, target_client)
        .expect("90% outer rect should intersect safely");
    assert_eq!(clamped_90, partial_90);
    assert!(clamped_90.left >= partial_90.left && clamped_90.right <= partial_90.right);
    assert!(clamped_90.top >= partial_90.top && clamped_90.bottom <= partial_90.bottom);

    // 5. 左侧负坐标副屏溢出外框 -> 精准收敛至负坐标工作区
    let neg_target = PhysicalRect::new(-1920, -120, 0, 920);
    let neg_outer = PhysicalRect::new(-1930, -130, 10, 930);
    assert_eq!(
        clamp_maximized_nccalcsize_rect(neg_outer, neg_target),
        Some(neg_target)
    );

    // 6. 不相交/非法矩形安全返回 None
    let disjoint = PhysicalRect::new(3000, 0, 5880, 1704);
    assert_eq!(clamp_maximized_nccalcsize_rect(disjoint, target_client), None);
    assert_eq!(
        clamp_maximized_nccalcsize_rect(PhysicalRect::new(10, 10, 10, 10), target_client),
        None
    );
}

#[test]
fn issue525_heal_detector_catches_shrunken_maximized_window_without_false_positives() {
    // 2880x1800 @ 200% DPI，工作区 (0,0)-(2880,1704)，WS_CAPTION 边框 16px -> desired_outer = (-16,-16)-(2896,1720)
    let target_client = PhysicalRect::new(0, 0, 2880, 1704);
    let target_outer = compute_desired_maximized_outer_rect(target_client, true, 16, 16);
    assert_eq!(target_outer, PhysicalRect::new(-16, -16, 2896, 1720));

    // 1. 案发现场 1950x1084 必检出并自愈
    let shrunken_centered = PhysicalRect::new(465, 310, 465 + 1950, 310 + 1084);
    assert!(should_heal_shrunken_maximized_window(
        shrunken_centered,
        target_outer
    ));
    let shrunken_origin_aligned = PhysicalRect::new(-16, -16, -16 + 1950, -16 + 1084);
    assert!(should_heal_shrunken_maximized_window(
        shrunken_origin_aligned,
        target_outer
    ));

    // 2. 仅高度缩偏或原点显著偏移超过 32px 必检出
    let height_shrunk = PhysicalRect::new(-16, -16, 2896, 1200);
    assert!(should_heal_shrunken_maximized_window(
        height_shrunk,
        target_outer
    ));
    let shifted_right = PhysicalRect::new(120, -16, 3032, 1720);
    assert!(should_heal_shrunken_maximized_window(
        shifted_right,
        target_outer
    ));

    // 3. 正常最大化（精确匹配、±8~16px 边框容差、自动隐藏任务栏 2px 避让、DWM 1px 防护）绝不误触发
    assert!(!should_heal_shrunken_maximized_window(
        target_outer,
        target_outer
    ));
    assert!(!should_heal_shrunken_maximized_window(
        PhysicalRect::new(-8, -8, 2888, 1712),
        target_outer
    ));
    assert!(!should_heal_shrunken_maximized_window(
        PhysicalRect::new(0, 0, 2880, 1704),
        target_outer
    ));
    assert!(!should_heal_shrunken_maximized_window(
        PhysicalRect::new(-16, -16, 2896, 1718),
        target_outer
    ));
    assert!(!should_heal_shrunken_maximized_window(
        PhysicalRect::new(-16, -16, 2896, 1719),
        target_outer
    ));

    // 4. 工作区坐标 <-> 屏幕坐标互转在顶部/左侧任务栏下精确可逆
    let screen = PhysicalRect::new(200, 160, 1200, 840);
    for origin in [(0, 0), (0, 48), (64, 0)] {
        let ws = screen_rect_to_workspace_rect(screen, origin);
        assert_eq!(workspace_rect_to_screen_rect(ws, origin), screen);
    }
}

#[test]
fn live_gpui_guard_blocks_nccalcsize_expansion_and_heals_shrunken_maximized_window_on_show() {
    use windows::core::w;
    use windows::Win32::Foundation::HINSTANCE;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, PeekMessageW,
        RegisterClassW, SendMessageW, MSG, PM_REMOVE, WINDOW_EX_STYLE, WNDCLASSW, WS_MAXIMIZE,
        WS_OVERLAPPEDWINDOW,
    };

    unsafe extern "system" fn dummy_525_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe {
        let cls = w!("Tools3000_Issue525_HealTestWnd");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(dummy_525_proc),
            hInstance: HINSTANCE::default(),
            lpszClassName: cls,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            cls,
            w!("Issue525_ShrunkenMaximized"),
            WS_OVERLAPPEDWINDOW,
            120,
            120,
            640,
            420,
            None,
            None,
            None,
            None,
        )
        .expect("CreateWindowExW issue525");
        assert!(install_gpui_maximize_backdrop_guard(hwnd));

        // 模拟畸形状态：隐藏窗口带有 WS_MAXIMIZE，但物理外框被错误缩成了 640x420
        let prev_style = GetWindowLongPtrW(hwnd, GWL_STYLE);
        SetWindowLongPtrW(hwnd, GWL_STYLE, prev_style | (WS_MAXIMIZE.0 as isize));

        let mut wr_before = RECT::default();
        assert!(GetWindowRect(hwnd, &mut wr_before).is_ok());
        assert_eq!(wr_before.right - wr_before.left, 640);
        assert_eq!(wr_before.bottom - wr_before.top, 420);

        // 1. WM_NCCALCSIZE 几何不变量验证：640x420 缩框绝不被撑大成整屏工作区！
        let mut ncc = NCCALCSIZE_PARAMS::default();
        ncc.rgrc[0] = wr_before;
        let _ = SendMessageW(
            hwnd,
            WM_NCCALCSIZE,
            Some(WPARAM(1)),
            Some(LPARAM(&mut ncc as *mut NCCALCSIZE_PARAMS as isize)),
        );
        assert!(
            ncc.rgrc[0].left >= wr_before.left
                && ncc.rgrc[0].top >= wr_before.top
                && ncc.rgrc[0].right <= wr_before.right
                && ncc.rgrc[0].bottom <= wr_before.bottom,
            "WM_NCCALCSIZE 严禁把缩框客户区撑出外框：outer={:?}, client={:?}",
            wr_before,
            ncc.rgrc[0]
        );

        // 2. WM_SHOWWINDOW(1) 显现自愈验证：异步投递 WM_APP_HEAL_MAXIMIZED_GEOM 并将外框拉回目标最大化外框
        let _ = SendMessageW(hwnd, WM_SHOWWINDOW, Some(WPARAM(1)), Some(LPARAM(0)));
        let mut msg = MSG::default();
        let mut heal_dispatched = 0u32;
        while PeekMessageW(&mut msg, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
            if msg.message == WM_APP_HEAL_MAXIMIZED_GEOM {
                heal_dispatched += 1;
            }
            let _ = DispatchMessageW(&msg);
        }
        assert_eq!(heal_dispatched, 1, "单次显现必须恰好触发一次异步最大化自愈");

        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let desired_outer =
            query_desired_maximized_outer_rect(hwnd, hmon).expect("desired maximized outer");
        let mut wr_after = RECT::default();
        assert!(GetWindowRect(hwnd, &mut wr_after).is_ok());
        assert!(
            !should_heal_shrunken_maximized_window(PhysicalRect::from(wr_after), desired_outer),
            "自愈后外框必须贴合目标最大化外框：after={:?}, desired={:?}",
            wr_after,
            desired_outer
        );

        // 3. 实机验证静默更新 rcNormalPosition：不显窗、不清 WS_MAXIMIZE、不缩窄当前最大化外框
        let new_normal = PhysicalRect::new(140, 110, 140 + 780, 110 + 520);
        assert!(update_window_normal_placement_silently(hwnd, new_normal));
        assert!(
            !IsWindowVisible(hwnd).as_bool(),
            "隐藏窗口静默更新 rcNormalPosition 绝不可提前显现"
        );
        assert!(
            IsZoomed(hwnd).as_bool(),
            "隐藏最大化窗口静默更新 rcNormalPosition 绝不可清除 WS_MAXIMIZE"
        );
        let mut wr_after_wp = RECT::default();
        assert!(GetWindowRect(hwnd, &mut wr_after_wp).is_ok());
        assert_eq!(
            PhysicalRect::from(wr_after_wp),
            PhysicalRect::from(wr_after),
            "静默更新 rcNormalPosition 绝不可改写已最大化窗口的物理外框"
        );
        let mut wp = WINDOWPLACEMENT {
            length: std::mem::size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        assert!(GetWindowPlacement(hwnd, &mut wp).is_ok());
        let expected_ws =
            screen_rect_to_workspace_rect(new_normal, query_primary_monitor_work_origin());
        assert_eq!(PhysicalRect::from(wp.rcNormalPosition), expected_ws);

        let _ = DestroyWindow(hwnd);
    }
}
