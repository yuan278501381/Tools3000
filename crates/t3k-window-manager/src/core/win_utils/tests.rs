use super::*;
#[cfg(feature = "windows-pal")]
use std::ffi::c_void;
#[cfg(feature = "windows-pal")]
use windows::core::PCWSTR;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HWND, POINT, RECT};
#[cfg(feature = "windows-pal")]
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, WS_CHILD};

    #[cfg(feature = "windows-pal")]
    #[test]
    fn tray_recovery_registry_tracks_and_clears_slots() {
        let fake_hwnd = HWND(0x123456 as *mut c_void);
        register_tray_recovery_hwnd(fake_hwnd);
        // 重复注册不应占双槽
        register_tray_recovery_hwnd(fake_hwnd);
        let count = TRAY_RECOVERY_HWNDS
            .iter()
            .filter(|s| s.load(Ordering::Acquire) == 0x123456)
            .count();
        assert_eq!(count, 1);

        unregister_tray_recovery_hwnd(fake_hwnd);
        let after = TRAY_RECOVERY_HWNDS
            .iter()
            .filter(|s| s.load(Ordering::Acquire) == 0x123456)
            .count();
        assert_eq!(after, 0);
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn runtime_stats_reports_valid_process_metrics() {
        let stats = query_runtime_stats_json(2, 1, &["snapZones", "alwaysOnTop"]);
        assert!(stats.get_bool("running", false));
        assert!(stats.get("pid").and_then(|v| v.as_u32()).unwrap_or(0) > 0);
        assert!(stats.get("workingSetBytes").and_then(|v| v.as_i64()).unwrap_or(0) > 0);
        assert_eq!(stats.get_i32("pinnedCount", -1), 2);
        assert_eq!(stats.get_i32("trayMinimizedCount", -1), 1);
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn hicon_to_png_data_url_encodes_valid_png_signature() {
        use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
        let hicon = unsafe { LoadIconW(None, IDI_APPLICATION) }.expect("IDI_APPLICATION icon");
        let data_url =
            hicon_to_png_data_url(hicon, 32).expect("WIC PNG encoder must encode system HICON");
        // PNG 文件头魔数 89 50 4E 47 0D 0A 1A 0A 经 Base64 编码后恒为 iVBORw0KGgo
        assert!(
            data_url.starts_with("data:image/png;base64,iVBORw0KGgo"),
            "unexpected PNG data URL prefix: {}",
            &data_url[..data_url.len().min(48)]
        );
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn hicon_to_rgba8_rasterizes_system_icon_cleanly() {
        use windows::Win32::UI::WindowsAndMessaging::{LoadIconW, IDI_APPLICATION};
        let hicon = unsafe { LoadIconW(None, IDI_APPLICATION) }.expect("IDI_APPLICATION icon");
        let (w, h, rgba) = hicon_to_rgba8(hicon, 32).expect("RGBA8 icon rasterization must succeed");
        assert_eq!((w, h), (32, 32));
        assert_eq!(rgba.len(), 32 * 32 * 4);
        assert!(
            rgba.as_chunks::<4>().0.iter().any(|px| px[3] > 0),
            "rasterized RGBA8 icon must contain visible non-transparent pixels"
        );
    }

    #[test]
    fn uwp_cloaked_policy_preserves_minimized_uwp_on_current_desktop_and_filters_ghosts() {
        // 未 cloak 的窗口始终可见
        assert!(!should_treat_window_as_cloaked(0, "ApplicationFrameWindow", false, true));
        // 当前虚拟桌面上最小化的真实 UWP 窗口带 DWM_CLOAKED_SHELL (2)：保留入列表
        assert!(!should_treat_window_as_cloaked(
            DWM_CLOAKED_SHELL_FLAG,
            "ApplicationFrameWindow",
            true,
            true
        ));
        // 未最小化但带 DWM_CLOAKED_SHELL 的后台预加载 UWP 幽灵窗：继续过滤
        assert!(should_treat_window_as_cloaked(
            DWM_CLOAKED_SHELL_FLAG,
            "ApplicationFrameWindow",
            false,
            true
        ));
        // 位于其他虚拟桌面的最小化 UWP：继续过滤
        assert!(should_treat_window_as_cloaked(
            DWM_CLOAKED_SHELL_FLAG,
            "ApplicationFrameWindow",
            true,
            false
        ));
        // 应用自身隐藏 DWM_CLOAKED_APP (1)：继续过滤
        assert!(should_treat_window_as_cloaked(
            1,
            "ApplicationFrameWindow",
            true,
            true
        ));
        // 常规 Win32 窗口带 cloak：继续过滤
        assert!(should_treat_window_as_cloaked(
            DWM_CLOAKED_SHELL_FLAG,
            "Chrome_WidgetWin_1",
            true,
            true
        ));
    }

    #[test]
    fn collect_unique_attach_tids_deduplicates_and_excludes_self_and_zero() {
        let tids = collect_unique_attach_tids(100, &[0, 100, 200, 300, 200, 400, 100, 0]);
        assert_eq!(tids, vec![200, 300, 400]);
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn child_window_is_blocked_by_top_level_guard_and_place_window_visual_rect() {
        use windows::Win32::Graphics::Gdi::MapWindowPoints;
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HMENU, WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        };
        use windows::Win32::Foundation::HINSTANCE;

        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let dlg_cls = to_wide("#32770");
            let dlg_title = to_wide("Open Folder");
            let parent = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(dlg_cls.as_ptr()),
                PCWSTR(dlg_title.as_ptr()),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                1200,
                900,
                None,
                Some(HMENU::default()),
                Some(hinst),
                None,
            )
            .expect("create parent dialog window");

            // 模拟现代 IFileDialog / 资源管理器内嵌 SHELLDLL_DefView（WS_CHILD、GW_OWNER=NULL、标题非空 "ShellView"）
            let child_cls = to_wide("STATIC");
            let child_title = to_wide("ShellView");
            let child = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(child_cls.as_ptr()),
                PCWSTR(child_title.as_ptr()),
                WS_CHILD | WS_VISIBLE,
                160,
                80,
                960,
                720,
                Some(parent),
                Some(HMENU::default()),
                Some(hinst),
                None,
            )
            .expect("create child ShellView window");

            let mut before_rc = RECT::default();
            GetWindowRect(child, &mut before_rc).expect("child rect before");
            let _ = MapWindowPoints(
                None,
                Some(parent),
                std::slice::from_raw_parts_mut(&mut before_rc as *mut RECT as *mut POINT, 2),
            );
            assert_eq!((before_rc.left, before_rc.top), (160, 80));

            // 四重防线全部必须硬拒绝该 WS_CHILD 子窗口；同时父 #32770 对话框也必须被 auto_center/auto_snap 过滤
            assert!(is_top_level_window(parent));
            let (parent_meta, _, _) =
                inspect_window_meta(parent).expect("visible top-level parent meta");
            assert!(!parent_meta.is_child);
            assert!(parent_meta.class_name.eq_ignore_ascii_case("#32770"));
            assert!(!crate::core::filter::is_eligible_for_auto_center(
                &parent_meta,
                &[]
            ));
            assert!(!crate::core::filter::is_eligible_for_auto_snap(
                &parent_meta,
                &[]
            ));

            assert!(!is_top_level_window(child));
            assert!(inspect_window_meta(child).is_none());
            assert!(!is_manageable_window(child, false, &[]));
            assert!(!is_auto_center_candidate(child, &[]));
            assert!(!is_auto_snap_candidate(child, &[]));
            // 底层写屏障必须熔断，绝不把屏幕坐标 (1056, 629) 当客户区偏移打到子控件上
            assert!(!place_window_visual_rect(
                child,
                RectI::from_xywh(1056, 629, 960, 720)
            ));

            let mut after_rc = RECT::default();
            GetWindowRect(child, &mut after_rc).expect("child rect after");
            let _ = MapWindowPoints(
                None,
                Some(parent),
                std::slice::from_raw_parts_mut(&mut after_rc as *mut RECT as *mut POINT, 2),
            );
            assert_eq!(
                (after_rc.left, after_rc.top, after_rc.right, after_rc.bottom),
                (before_rc.left, before_rc.top, before_rc.right, before_rc.bottom),
                "WS_CHILD geometry must remain 100% untouched"
            );

            let _ = DestroyWindow(parent);
        }
    }

    #[test]
    fn alt_unlock_stage_honors_hook_phys_state_over_lagging_async_key_state() {
        // 1. 禁止解锁时（如按住 Alt 导航期）绝对不发送任何破锁脉冲
        assert!(!should_run_alt_unlock_stage(false, false, false, true));
        assert!(!should_run_alt_unlock_stage(false, false, false, false));

        // 2. 钩子已安装且物理 Alt 刚抬起（phys=false），即便内核 GetAsyncKeyState 仍有 1ms 滞后（async=true），
        //    也必须放行阶段 C 纯净左 Alt 掩码破锁，防止松手切窗被 ForegroundLock 静默拒绝
        assert!(should_run_alt_unlock_stage(true, true, false, true));
        assert!(should_run_alt_unlock_stage(true, false, false, true));

        // 3. 物理 Alt 仍处于按住态时严禁注入破锁脉冲
        assert!(!should_run_alt_unlock_stage(true, true, true, true));
        assert!(!should_run_alt_unlock_stage(true, false, true, true));

        // 4. 钩子未挂载时安全回退到 GetAsyncKeyState
        assert!(should_run_alt_unlock_stage(true, false, false, false));
        assert!(!should_run_alt_unlock_stage(true, true, false, false));
    }

    #[test]
    fn strip_executable_from_cmdline_handles_unicode_fullwidth_whitespace_without_panic() {
        // U+3000 (3-byte fullwidth space) 与 U+00A0 (2-byte NBSP) 绝不可触发 UTF-8 切片 panic
        let fullwidth = "app.exe\u{3000}--flag\u{3000}value".to_string();
        assert_eq!(strip_executable_from_cmdline(&fullwidth), "--flag\u{3000}value");

        let nbsp = "notepad.exe\u{00A0}README.md".to_string();
        assert_eq!(strip_executable_from_cmdline(&nbsp), "README.md");

        assert_eq!(
            strip_executable_from_cmdline(r#""C:\Program Files\App\app.exe" --mode=fast"#),
            "--mode=fast"
        );
    }

    #[test]
    fn issue86_foreground_activation_plan_prefers_zero_attach_before_attach_thread_input() {
        // Issue #86 核心防回退不变量：
        // 松开 Alt 提交单点 Alt+Tab 切窗时，必须先执行零 AttachThreadInput 的 MaskedAltUnlockDirect，
        // 避免把小狼毫/TSF 独立输入法线程与目标 Win11 记事本 XAML 线程强行粘合撕裂导致焦点丢失与候选栏错位；
        // 且降级 Attach 时也必须先仅附着前台线程 (AttachForegroundOnly)，最后才附着目标线程。
        let commit_plan = resolve_foreground_activation_plan(true, false, false, true);
        assert_eq!(
            commit_plan,
            &[
                ForegroundActivationStep::DirectSetForeground,
                ForegroundActivationStep::MaskedAltUnlockDirect,
                ForegroundActivationStep::AttachForegroundOnly,
                ForegroundActivationStep::AttachForegroundAndTarget,
            ]
        );

        // 物理 Alt 仍按住时严禁注入 Alt 脉冲
        let held_plan = resolve_foreground_activation_plan(true, true, true, true);
        assert_eq!(
            held_plan,
            &[
                ForegroundActivationStep::DirectSetForeground,
                ForegroundActivationStep::AttachForegroundOnly,
                ForegroundActivationStep::AttachForegroundAndTarget,
            ]
        );
    }

    #[test]
    fn issue86_synthetic_alt_unlock_drain_and_foreground_settle_policies() {
        // 1. 掩码虚键统一采用 0xE8 (Microsoft Unassigned)，左 Alt 扫描码为标准 0x38
        assert_eq!(crate::core::constants::VK_ALT_MENU_SUPPRESS_MASK, 0xE8);
        assert_eq!(crate::core::constants::SCAN_CODE_LMENU, 0x38);

        // 2. 排空屏障：仅低级钩子挂载且完整提交 4 事件时启用，避免钩子未挂或发送失败时白白等待
        assert!(should_wait_synthetic_alt_unlock_drain(true, 4));
        assert!(!should_wait_synthetic_alt_unlock_drain(false, 4));
        assert!(!should_wait_synthetic_alt_unlock_drain(true, 0));
        assert!(!should_wait_synthetic_alt_unlock_drain(true, 3));

        // 3. 跨进程/WinUI 3 异步前景落稳轮询：仅 SetForegroundWindow 返回 TRUE 且首查尚未落稳时启用，
        //    既避免被前台锁拒绝 (false) 时浪费时间，又彻底阻断误判失败后多余执行双边 AttachThreadInput
        assert!(should_poll_foreground_settle(true, false));
        assert!(!should_poll_foreground_settle(true, true));
        assert!(!should_poll_foreground_settle(false, false));
        assert!(!should_poll_foreground_settle(false, true));
    }

    #[test]
    fn issue137_native_task_switcher_window_class_guard_matrix() {
        // 1. Windows 10/11 专属原生 Alt+Tab / 多任务视图 / 切屏过渡类名无条件命中（大小写不敏感）
        for cls in [
            "MultitaskingViewFrame",
            "multitaskingviewframe",
            "TaskSwitcherWnd",
            "TASKSWITCHERWND",
            "TaskSwitcherOverlayWnd",
            "ForegroundStaging",
            "  MultitaskingViewFrame  ",
        ] {
            assert!(
                is_windows_native_task_switcher_window(cls, None),
                "expected native switcher match for class '{cls}'"
            );
            assert!(is_windows_native_task_switcher_window(
                cls,
                Some("explorer.exe")
            ));
        }

        // 2. Windows 11 XamlExplorerHostIslandWindow：无进程名或归属 explorer.exe（含完整路径）时命中，
        //    非 explorer.exe 进程时精准拒绝，避免误伤第三方窗口
        assert!(is_windows_native_task_switcher_window(
            "XamlExplorerHostIslandWindow",
            None
        ));
        assert!(is_windows_native_task_switcher_window(
            "XamlExplorerHostIslandWindow",
            Some("")
        ));
        assert!(is_windows_native_task_switcher_window(
            "xamlexplorerhostislandwindow",
            Some("Explorer.EXE")
        ));
        assert!(is_windows_native_task_switcher_window(
            "XamlExplorerHostIslandWindow",
            Some(r"C:\Windows\explorer.exe")
        ));
        assert!(!is_windows_native_task_switcher_window(
            "XamlExplorerHostIslandWindow",
            Some("notepad.exe")
        ));
        assert!(!is_windows_native_task_switcher_window(
            "XamlExplorerHostIslandWindow",
            Some(r"C:\Tools\custom_host.exe")
        ));

        // 3. 普通用户应用与桌面/任务栏类名绝不误命中
        for normal_cls in [
            "",
            "   ",
            "Chrome_WidgetWin_1",
            "Notepad",
            "CabinetWClass",
            "ApplicationFrameWindow",
            "Progman",
            "WorkerW",
            "Shell_TrayWnd",
            "CASCADIA_HOSTING_WINDOW_CLASS",
        ] {
            assert!(
                !is_windows_native_task_switcher_window(normal_cls, Some("explorer.exe")),
                "normal class '{normal_cls}' must not trigger native switcher guard"
            );
        }

        // 4. 零堆分配宽字符比对与 ASCII 语义完全一致
        let w_match: Vec<u16> = "MultitaskingViewFrame".encode_utf16().collect();
        let w_lower: Vec<u16> = "multitaskingviewframe".encode_utf16().collect();
        let w_unicode: Vec<u16> = "窗口".encode_utf16().collect();
        assert!(wide_eq_ascii_ignore_case(&w_match, "MultitaskingViewFrame"));
        assert!(wide_eq_ascii_ignore_case(&w_lower, "MultitaskingViewFrame"));
        assert!(!wide_eq_ascii_ignore_case(&w_match, "TaskSwitcherWnd"));
        assert!(!wide_eq_ascii_ignore_case(&w_unicode, "ab"));
    }

    #[test]
    fn child_ui_shutdown_level_outranks_host_and_applies() {
        assert_eq!(CHILD_UI_SHUTDOWN_LEVEL, 0x300);
        const { assert!(CHILD_UI_SHUTDOWN_LEVEL > 0x280); }
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn query_process_command_line_args_matches_current_process_without_vm_read() {
        assert!(query_process_command_line_args(0).is_empty());
        assert!(query_process_command_line_args(4).is_empty());

        let actual = query_process_command_line_args(std::process::id());
        let expected_args: Vec<String> = std::env::args().skip(1).collect();
        if expected_args.is_empty() {
            assert!(actual.is_empty());
        } else {
            for arg in &expected_args {
                assert!(
                    actual.contains(arg),
                    "expected queried cmdline args '{actual}' to contain '{arg}'"
                );
            }
        }
    }
