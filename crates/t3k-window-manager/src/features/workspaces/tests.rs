use super::*;
use crate::core::constants::WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS;
use crate::core::topology::{MonitorOrientation, NormalizedWorkRect};
use std::time::Duration;
    #[test]
    fn missing_secondary_monitor_collapses_gracefully_onto_primary_via_normalized_rect() {
        let primary = MonitorInfo {
            hmonitor: 1,
            id: "DISPLAY#PRIMARY".to_string(),
            device_name: r"\\.\DISPLAY1".to_string(),
            friendly_name: "Laptop 1080p".to_string(),
            physical_rect: RectI::new(0, 0, 1920, 1080),
            work_rect: RectI::new(0, 0, 1920, 1040),
            dpi: 120,
            scale_percent: 125,
            is_primary: true,
        };
        let app = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: String::new(),
            app_name: "VS Code".to_string(),
            process_name: "Code.exe".to_string(),
            exe_path: r"C:\VSCode\Code.exe".to_string(),
            args: String::new(),
            title_hint: String::new(),
            aumid: String::new(),
            monitor_id: "DISPLAY#OFFLINE_4K".to_string(),
            monitor_friendly: "Dell 4K".to_string(),
            monitor_orientation: Some(MonitorOrientation::Landscape),
            monitor_index: Some(1),
            rect: Some(RectI::new(3840, 0, 5760, 2100)), // 离线副屏绝对坐标
            rel_rect: Some(NormalizedWorkRect {
                rel_x: 0.0,
                rel_y: 0.0,
                rel_w: 0.5,
                rel_h: 1.0,
            }),
            zone_index: None,
            zone_indices: Vec::new(),
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };
        let profile = WorkspaceProfile {
            id: "ws1".to_string(),
            name: "Dev".to_string(),
            bound_layout_id: String::new(),
            move_existing_windows: true,
            minimize_unrelated: None,
            unrelated_action: None,
            apps: vec![app.clone()],
        };
        let cfg = WindowKitConfig::default();
        let resolved = resolve_workspace_app_target_rect(&app, &profile, &cfg, &[primary]).unwrap();
        // 自动折叠到 1080p 主屏左半边，绝不飞出屏幕外！
        assert_eq!(resolved.left, 0);
        assert_eq!(resolved.right, 960);
        assert_eq!(resolved.bottom, 1040);
    }

    #[test]
    fn workspace_launch_suppression_blocks_target_processes_and_releases_after_grace() {
        let mut sup = WorkspaceLaunchSuppression::new();
        let t0 = Instant::now();
        assert!(!sup.is_suppressed(0x1001, "Code.exe", t0));

        // 启动工作区并登记进程与 HWND
        sup.begin_launch(vec!["Code.exe".to_string(), "chrome.exe".to_string()], false, t0);
        sup.register_hwnd(0x2002, Some("notepad.exe"), t0);

        assert!(sup.is_suppressed(0x9999, "code.exe", t0 + Duration::from_millis(50)));
        assert!(sup.is_suppressed(0x9999, "CHROME.EXE", t0 + Duration::from_millis(50)));
        assert!(sup.is_suppressed(0x2002, "other.exe", t0 + Duration::from_millis(50)));
        assert!(!sup.is_suppressed(0x9999, "calc.exe", t0 + Duration::from_millis(50)));

        // 并发二次启动引用计数：首次 finish 不提前退出
        sup.begin_launch(vec!["explorer.exe".to_string()], false, t0 + Duration::from_millis(100));
        sup.finish_launch(
            t0 + Duration::from_millis(200),
            Duration::from_millis(WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS),
        );
        assert!(sup.is_suppressed(0x9999, "code.exe", t0 + Duration::from_millis(5000)));

        // 全部启动完成后进入 2500ms 宽限期，超时后自动过期释放
        let t_end = t0 + Duration::from_millis(5000);
        sup.finish_launch(
            t_end,
            Duration::from_millis(WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS),
        );
        assert!(sup.is_suppressed(0x9999, "code.exe", t_end + Duration::from_millis(2499)));
        assert!(!sup.is_suppressed(0x9999, "code.exe", t_end + Duration::from_millis(2500)));
        assert!(!sup.is_suppressed(0x2002, "notepad.exe", t_end + Duration::from_millis(2501)));
    }

    #[test]
    fn same_monitor_free_window_restores_exact_rect_without_zone_distortion() {
        let primary = MonitorInfo {
            hmonitor: 1,
            id: "DISPLAY#MAIN".to_string(),
            device_name: r"\\.\DISPLAY1".to_string(),
            friendly_name: "Main 2K".to_string(),
            physical_rect: RectI::new(0, 0, 2560, 1440),
            work_rect: RectI::new(0, 0, 2560, 1392),
            dpi: 96,
            scale_percent: 100,
            is_primary: true,
        };
        let captured_rect = RectI::from_xywh(412, 188, 1180, 760);
        let app = WorkspaceAppEntry {
            entry_kind: "app".to_string(),
            project_path: String::new(),
            app_name: "Notepad".to_string(),
            process_name: "notepad.exe".to_string(),
            exe_path: r"C:\Windows\notepad.exe".to_string(),
            args: String::new(),
            title_hint: String::new(),
            aumid: String::new(),
            monitor_id: "DISPLAY#MAIN".to_string(),
            monitor_friendly: "Main 2K".to_string(),
            monitor_orientation: Some(MonitorOrientation::Landscape),
            monitor_index: Some(0),
            rect: Some(captured_rect),
            rel_rect: NormalizedWorkRect::from_rect_in_work_area(captured_rect, primary.work_rect),
            zone_index: None,
            zone_indices: Vec::new(),
            maximized: false,
            minimized: false,
            run_as_admin: false,
            always_on_top: false,
            opacity_percent: None,
        };
        let profile = WorkspaceProfile {
            id: "ws-single".to_string(),
            name: "Single Free Window".to_string(),
            bound_layout_id: String::new(),
            move_existing_windows: true,
            minimize_unrelated: None,
            unrelated_action: None,
            apps: vec![app.clone()],
        };
        let mut cfg = WindowKitConfig::default();
        cfg.features.snap_zones = true;
        // 同屏自由单窗必须像素级精确还原 rect，绝不因 SnapZones 开启而被移位或缩放！
        let resolved =
            resolve_workspace_app_target_rect(&app, &profile, &cfg, std::slice::from_ref(&primary)).unwrap();
        assert_eq!(resolved, captured_rect);

        // 同屏分辨率大幅缩小（例如 2560x1392 -> 1024x720）时自动按 rel_rect 无损缩放
        let shrunk_same_id = MonitorInfo {
            work_rect: RectI::new(0, 0, 1024, 720),
            physical_rect: RectI::new(0, 0, 1024, 768),
            ..primary
        };
        let scaled =
            resolve_workspace_app_target_rect(&app, &profile, &cfg, &[shrunk_same_id]).unwrap();
        assert!(scaled.width() < 600 && scaled.height() < 500);
        assert!(scaled.left >= 0 && scaled.right <= 1024 && scaled.bottom <= 720);
    }

    #[test]
    fn post_placement_verification_tolerates_8px_and_corrects_drift_or_state_mismatch() {
        let target = RectI::from_xywh(200, 150, 1000, 700);

        // <= 8px 偏差不重放
        let within_8 = RectI::new(target.left + 8, target.top - 5, target.right + 4, target.bottom - 8);
        assert_eq!(
            evaluate_post_placement_correction(Some(target), false, false, Some(within_8), false, false, false),
            PostPlacementCorrection::None
        );

        // > 8px 偏差（9px 或浏览器冷启自移）触发补拉
        let drifted_9 = RectI::new(target.left + 9, target.top, target.right + 9, target.bottom);
        assert_eq!(
            evaluate_post_placement_correction(Some(target), false, false, Some(drifted_9), false, false, false),
            PostPlacementCorrection::RestoreAndReposition
        );

        // 期望正常态却被应用自行最大化 -> 还原并重定位
        assert_eq!(
            evaluate_post_placement_correction(Some(target), false, false, Some(target), true, false, false),
            PostPlacementCorrection::RestoreAndReposition
        );

        // 期望最大化但当前非最大化 -> 补最大化
        assert_eq!(
            evaluate_post_placement_correction(Some(target), true, false, Some(target), false, false, false),
            PostPlacementCorrection::Maximize
        );

        // 期望最小化但当前未最小化 -> 补最小化
        assert_eq!(
            evaluate_post_placement_correction(Some(target), false, true, Some(target), false, false, false),
            PostPlacementCorrection::Minimize
        );

        // 用户正在拖拽中 -> 绝不抢鼠标
        assert_eq!(
            evaluate_post_placement_correction(Some(target), false, false, Some(drifted_9), false, false, true),
            PostPlacementCorrection::None
        );
    }
