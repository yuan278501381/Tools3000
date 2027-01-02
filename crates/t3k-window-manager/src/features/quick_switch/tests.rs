use super::*;
use crate::core::config::WindowKitConfig;
use crate::core::topology::monitor_for_rect;
use std::time::Duration;

    #[test]
    fn quick_switch_hover_guard_blocks_stationary_and_debounces_keyboard_nav() {
        let t0 = Instant::now();
        let origin = (320, 240);

        // 1. 键盘导航后 250ms 防抖窗口内：即使鼠标大跨度移动也拒绝悬停抢选
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (420, 340),
            t0 + Duration::from_millis(120),
        ));

        // 2. 越过 250ms 后，但光标纹丝不动（悬停在第 1 行）-> 严禁抢回第 1 项
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            origin,
            t0 + Duration::from_millis(600),
        ));

        // 3. 越过 250ms 后，微抖动 3px (< 4px 阈值) -> 仍拒绝
        assert!(!should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (323, 242),
            t0 + Duration::from_millis(600),
        ));

        // 4. 越过 250ms 且光标真实移动 >= 4px -> 允许鼠标接管选中行
        assert!(should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (324, 240),
            t0 + Duration::from_millis(260),
        ));
        assert!(should_accept_mouse_hover_select(
            Some(t0),
            Some(origin),
            (320, 244),
            t0 + Duration::from_millis(300),
        ));

        // 5. 鼠标已接管（守卫清空）后，跨行微动直接放行零粘滞
        assert!(should_accept_mouse_hover_select(
            None,
            None,
            (321, 245),
            t0 + Duration::from_millis(310),
        ));
    }

    #[test]
    fn quick_switch_v2_defaults_and_bounds_config_parse_cleanly() {
        let raw = r#"{
            "schemaVersion": 3,
            "enabled": true,
            "features": { "quickSwitch": true },
            "quickSwitch": {
                "replaceAltTab": false,
                "sameAppEnabled": true,
                "previewInDesktopPosition": true,
                "currentDesktopOnly": true,
                "rememberBounds": true,
                "customWidthDip": 1120,
                "customHeightDip": 680,
                "listWidthRatio": 0.42,
                "customMonitorId": "MON-A",
                "customRelRect": { "x": 0.2, "y": 0.15, "w": 0.5, "h": 0.6 }
            }
        }"#;
        let cfg = WindowKitConfig::from_json_str(raw).expect("parse v3 quickSwitch");
        assert!(!cfg.quick_switch.replace_alt_tab);
        assert!(cfg.quick_switch.same_app_enabled);
        assert!(cfg.quick_switch.preview_in_desktop_position);
        assert!(cfg.quick_switch.current_desktop_only);
        assert!(cfg.quick_switch.remember_bounds);
        assert_eq!(cfg.quick_switch.custom_width_dip, Some(1120.0));
        assert_eq!(cfg.quick_switch.custom_height_dip, Some(680.0));
        assert!((cfg.quick_switch.list_width_ratio - 0.42).abs() < 0.001);
        assert_eq!(cfg.quick_switch.custom_monitor_id, "MON-A");
        assert!(cfg.quick_switch.custom_rel_rect.is_some());
    }

    #[cfg(feature = "windows-pal")]
    #[test]
    fn quick_switch_process_identity_rejects_null_hwnd() {
        let id = ProcessIdentity {
            pid: 999_999,
            started_at: 12345,
        };
        assert!(!id.verify_live(HWND::default()));
    }

    #[test]
    fn quick_switch_focus_loss_guard_protects_active_alt_tab_session() {
        // 1. 开窗 280ms 保护期内绝不误关
        assert!(!should_dismiss_on_focus_loss(120, true, false, false, false));

        // 2. 通过 Alt+Tab 打开、未锁定搜索、用户仍物理按住 Alt 且未点鼠标 -> 拒绝瞬态失焦自毁
        assert!(!should_dismiss_on_focus_loss(600, true, false, true, false));

        // 3. 若用户用鼠标点击了外部窗口 -> 立即允许失焦关闭
        assert!(should_dismiss_on_focus_loss(600, true, false, true, true));

        // 4. 若已进入搜索锁定态且未按住 Alt，点击外部失焦 -> 正常关闭
        assert!(should_dismiss_on_focus_loss(600, true, true, false, false));

        // 5. 若 Alt 已松开超过保护期失焦 -> 正常关闭
        assert!(should_dismiss_on_focus_loss(600, true, false, false, false));
    }

    #[test]
    fn quick_switch_mru_sort_is_immune_to_topmost_and_enables_ping_pong() {
        // 模拟场景：EnumWindows 将 TopMost 置顶窗 (999) 排在首位，
        // 但真实前景是 A (101)，上一活动窗是 B (202)，更早之前是 C (303)。
        let mut mru = Vec::new();
        update_mru_stack(&mut mru, 303);
        update_mru_stack(&mut mru, 202);
        update_mru_stack(&mut mru, 101);
        assert_eq!(mru, vec![101, 202, 303]);

        // 1. 首次 Alt+Tab（当前前景 A=101）：TopMost=999 不得挤占 0/1 号位，默认高亮必须是上一窗口 B=202！
        let mut z_order = vec![999_isize, 101, 202, 303, 404];
        sort_entries_by_mru(&mut z_order, &mru, 101, |&h| h);
        assert_eq!(z_order, vec![101, 202, 303, 999, 404]);
        let idx1 = resolve_initial_alt_tab_index(&z_order, 101, false);
        assert_eq!(idx1, 1);
        assert_eq!(z_order[idx1], 202);

        // 2. 切至 B=202 并更新 MRU 后再次轻点 Alt+Tab：默认高亮必须精准切回 A=101（完整 A <-> B 乒乓）！
        update_mru_stack(&mut mru, 202);
        assert_eq!(mru, vec![202, 101, 303]);
        let mut z_order_after = vec![999_isize, 202, 101, 303, 404];
        sort_entries_by_mru(&mut z_order_after, &mru, 202, |&h| h);
        assert_eq!(z_order_after, vec![202, 101, 303, 999, 404]);
        let idx2 = resolve_initial_alt_tab_index(&z_order_after, 202, false);
        assert_eq!(idx2, 1);
        assert_eq!(z_order_after[idx2], 101);

        // 3. 焦点位于桌面/任务栏（fg 不在候选列表中）时，正向 Alt+Tab 直接选中 0 号位最近工作窗
        assert_eq!(resolve_initial_alt_tab_index(&z_order_after, 7777, false), 0);
        // 4. Alt+Shift+Tab 反向默认选中末尾窗口
        assert_eq!(
            resolve_initial_alt_tab_index(&z_order_after, 202, true),
            z_order_after.len() - 1
        );
    }

    #[test]
    fn alt_release_watchdog_and_staging_class_filter_behave_safely() {
        // 1. Windows 10/11 过渡壳层与原生切换器类名必须过滤，真实用户窗口类名正常放行
        assert!(is_transient_shell_staging_class("ForegroundStaging"));
        assert!(is_transient_shell_staging_class("foregroundstaging"));
        assert!(is_transient_shell_staging_class("MultitaskingViewFrame"));
        assert!(is_transient_shell_staging_class("TaskSwitcherWnd"));
        assert!(is_transient_shell_staging_class("TaskSwitcherOverlayWnd"));
        assert!(is_transient_shell_staging_class("XamlExplorerHostIslandWindow"));
        assert!(!is_transient_shell_staging_class("Chrome_WidgetWin_1"));
        assert!(!is_transient_shell_staging_class("CASCADIA_HOSTING_WINDOW_CLASS"));

        // 2. 宽限期内或物理 Alt 仍按下时绝不误触发，且计数器归零
        assert_eq!(should_auto_commit_stale_alt_release(true, false, 40, false, 3), (false, 0));
        assert_eq!(should_auto_commit_stale_alt_release(true, false, 300, true, 3), (false, 0));
        // 3. 搜索锁定态或非 Alt+Tab 呼出绝不自动提交
        assert_eq!(should_auto_commit_stale_alt_release(true, true, 500, false, 3), (false, 0));
        assert_eq!(should_auto_commit_stale_alt_release(false, false, 500, false, 3), (false, 0));

        // 4. 物理 Alt 持续抬起满 QS_ALT_UP_WATCHDOG_TICKS 帧后立即自愈提交
        let mut ticks = 0u8;
        for step in 1..QS_ALT_UP_WATCHDOG_TICKS {
            let (commit, next) = should_auto_commit_stale_alt_release(true, false, 200, false, ticks);
            assert!(!commit, "must not commit early at tick {step}");
            ticks = next;
        }
        let (commit, final_ticks) = should_auto_commit_stale_alt_release(true, false, 200, false, ticks);
        assert!(commit);
        assert_eq!(final_ticks, QS_ALT_UP_WATCHDOG_TICKS);

        // 5. 零抢焦导航态 (search_mode=false) 收到瞬态失焦绝不允许反手抢焦，防止与 ForegroundStaging 死循环拉锯
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(false, true, false));
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(false, false, false));
        assert!(should_refocus_quick_switch_on_transient_focus_loss(true, true, false));
        assert!(!should_refocus_quick_switch_on_transient_focus_loss(true, true, true));
    }

    #[test]
    fn jis_hankaku_zenkaku_guard_protects_japanese_ime_without_blocking_other_layouts() {
        // 1. Japanese IME + JIS 106/109 (0x04110411) or US 101 + Japanese IME (0xE0010411 / 0x04090411)
        //    pressing top-left Hankaku/Zenkaku (scan 0x29) or synthetic scan 0 with VK_OEM_3 (0xC0): must yield to IME
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0xE001_0411_u32 as isize));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0409_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x00, 0x0411_0411));
        // English input with Japanese JIS hardware layout (0x04110409)
        assert!(is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0x0411_0409));

        // 2. Native Japanese IME VKs (VK_KANJI=0x19, VK_OEM_AUTO=0xF3, VK_OEM_ENLW=0xF4) always yield
        assert!(is_jis_hankaku_zenkaku_conflict(0x19, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xF3, 0x29, 0x0411_0411));
        assert!(is_jis_hankaku_zenkaku_conflict(0xF4, 0x29, 0x0411_0411));

        // 3. JIS 106/109 dedicated '@'/'`' key right of 'P' (scan 0x1A) is NOT Hankaku/Zenkaku -> allowed
        assert!(!is_jis_hankaku_zenkaku_conflict(0xC0, 0x1A, 0x0411_0411));

        // 4. Non-Japanese layouts (en-US, zh-CN, de-DE, ru-RU, ar-SA) -> Alt+` works normally
        for hkl in [0x0409_0409_isize, 0x0804_0804, 0x0407_0407, 0x0419_0419, 0x0401_0401] {
            assert!(
                !is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, hkl),
                "non-Japanese HKL 0x{hkl:08X} must not trigger JIS IME guard"
            );
        }
        // Special substituted KLID 0xF011 with en-US input (0x0409) must NOT false-positive
        assert!(!is_jis_hankaku_zenkaku_conflict(0xC0, 0x29, 0xF011_0409_u32 as isize));
    }

    fn make_test_monitor(id: &str, left: i32, top: i32, width: i32, height: i32, is_primary: bool) -> MonitorInfo {
        let physical = RectI::from_xywh(left, top, width, height);
        let work = RectI::from_xywh(left, top, width, height - 40);
        MonitorInfo {
            hmonitor: if is_primary { 1 } else { 2 },
            id: id.to_string(),
            device_name: format!(r"\\.\{id}"),
            friendly_name: id.to_string(),
            physical_rect: physical,
            work_rect: work,
            dpi: 96,
            scale_percent: 100,
            is_primary,
        }
    }

    #[test]
    fn monitor_for_rect_selects_largest_overlap_or_nearest_monitor() {
        let left_sec = make_test_monitor("LEFT_SEC", -1920, 0, 1920, 1080, false);
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let right_sec = make_test_monitor("RIGHT_SEC", 2560, 0, 1920, 1080, false);
        let monitors = vec![left_sec, primary, right_sec];

        // 1. 位于右侧副屏的窗口
        let on_right = monitor_for_rect(RectI::from_xywh(2700, 100, 900, 600), &monitors).unwrap();
        assert_eq!(on_right.id, "RIGHT_SEC");

        // 2. 位于左侧负坐标副屏的窗口
        let on_left = monitor_for_rect(RectI::from_xywh(-1600, 120, 800, 500), &monitors).unwrap();
        assert_eq!(on_left.id, "LEFT_SEC");

        // 3. 跨主屏与右侧副屏，70% 面积落在右侧副屏 -> 选 RIGHT_SEC
        let span_mostly_right = monitor_for_rect(RectI::from_xywh(2260, 100, 1000, 600), &monitors).unwrap();
        assert_eq!(span_mostly_right.id, "RIGHT_SEC");

        // 4. 略微探出右侧副屏外的离屏窗口 -> 最近显示器回退到 RIGHT_SEC
        let off_right = monitor_for_rect(RectI::from_xywh(4600, 200, 600, 400), &monitors).unwrap();
        assert_eq!(off_right.id, "RIGHT_SEC");

        // 5. 无效矩形 -> 回退主屏 PRIMARY
        let invalid = monitor_for_rect(RectI::new(100, 100, 100, 100), &monitors).unwrap();
        assert_eq!(invalid.id, "PRIMARY");
    }

    #[test]
    fn quick_switch_dual_monitor_minimized_window_maps_to_secondary_without_panic() {
        // 复现 #430：主屏 2560x1440，右侧副屏 [2560..4480, 0..1080]
        // 最小化窗口的 GetWindowRect 为 (-32000, -32000)，GetWindowPlacement 还原矩形位于副屏 left=2600
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let right_sec = make_test_monitor("RIGHT_SEC", 2560, 0, 1920, 1080, false);
        let monitors = vec![primary.clone(), right_sec];

        let minimized_sentinel = RectI::from_xywh(-32000, -32000, 160, 28);
        let normal_on_right = RectI::from_xywh(2600, 104, 960, 520);

        let norm = resolve_quick_switch_preview_norm_rect(
            minimized_sentinel,
            Some(normal_on_right),
            true,
            &monitors,
            Some(&primary),
        )
        .expect("must resolve normalized preview rect on secondary monitor");

        let (nx, ny, nw, nh) = norm;
        // 必须归属右侧副屏 (work_rect = [2560, 0, 4480, 1040])，而非错误落回主屏导致 nx 溢出！
        assert!((nx - (40.0 / 1920.0)).abs() < 1e-3, "expected secondary x, got {nx}");
        assert!((ny - 0.10).abs() < 1e-3, "expected secondary y, got {ny}");
        assert!((nw - 0.50).abs() < 1e-3, "expected secondary w, got {nw}");
        assert!((nh - 0.50).abs() < 1e-3, "expected secondary h, got {nh}");
        assert!(nx + nw <= 1.0 + 1e-6 && ny + nh <= 1.0 + 1e-6);
    }

    #[test]
    fn quick_switch_preview_norm_handles_negative_left_monitor_and_overflow_edges() {
        let primary = make_test_monitor("PRIMARY", 0, 0, 2560, 1440, true);
        let left_sec = make_test_monitor("LEFT_SEC", -1920, 0, 1920, 1080, false);
        let monitors = vec![primary.clone(), left_sec];

        // 1. 左侧负坐标副屏上的最小化窗口
        let left_normal = RectI::from_xywh(-1440, 260, 960, 520);
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            RectI::from_xywh(-32000, -32000, 160, 28),
            Some(left_normal),
            true,
            &monitors,
            Some(&primary),
        )
        .expect("left negative monitor rect");
        assert!((nx - 0.25).abs() < 1e-3);
        assert!((ny - 0.25).abs() < 1e-3);
        assert!((nw - 0.50).abs() < 1e-3);
        assert!((nh - 0.50).abs() < 1e-3);

        // 2. 极端场景：单屏列表但窗口坐标位于屏幕右侧极远溢出处（例如拔屏瞬间残影）+ 零宽高
        let single_mon = vec![primary.clone()];
        let far_right = RectI::from_xywh(5200, 2800, 0, 0);
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            far_right,
            None,
            false,
            &single_mon,
            Some(&primary),
        )
        .expect("far right overflow must not panic");
        assert!((0.0..=0.90 + 1e-6).contains(&nx));
        assert!((0.0..=0.90 + 1e-6).contains(&ny));
        assert!(nw >= 0.10 - 1e-6 && nx + nw <= 1.0 + 1e-6);
        assert!(nh >= 0.10 - 1e-6 && ny + nh <= 1.0 + 1e-6);

        // 3. 最小化窗且 GetWindowPlacement 失败返回 None（保留哨兵坐标）-> 优雅回退不 panic
        let (nx, ny, nw, nh) = resolve_quick_switch_preview_norm_rect(
            RectI::from_xywh(-32000, -32000, 160, 28),
            None,
            true,
            &monitors,
            Some(&primary),
        )
        .expect("minimized without placement must fallback cleanly");
        assert!(nx >= 0.0 && ny >= 0.0 && nw >= 0.10 - 1e-6 && nh >= 0.10 - 1e-6);
        assert!(nx + nw <= 1.0 + 1e-6 && ny + nh <= 1.0 + 1e-6);
    }

    #[test]
    fn quick_switch_mru_stack_promotes_latest_and_deduplicates_without_exceeding_cap() {
        let mut stack: Vec<isize> = Vec::new();
        for id in 1..=(MAX_MRU_HISTORY as isize + 10) {
            update_mru_stack(&mut stack, id);
        }
        assert_eq!(stack.len(), MAX_MRU_HISTORY);
        let top_before = stack[0];
        let third = stack[2];
        update_mru_stack(&mut stack, third);
        assert_eq!(stack[0], third);
        assert_eq!(stack[1], top_before);
        assert_eq!(stack.iter().filter(|&&h| h == third).count(), 1);
    }

    #[test]
    fn persistent_icon_cache_preserves_per_window_icons_and_invalidates_on_theme_or_dpi_change() {
        let mut cache = PersistentIconCache::new();
        cache.sync_context(48, false);
        let red = (2, 2, [255u8, 0, 0, 255].repeat(4));
        let blue = (2, 2, [0u8, 0, 255, 255].repeat(4));

        cache.put(1001, 500, Some("c:\\chrome.exe"), red.clone());
        cache.put(1002, 500, Some("c:\\chrome.exe"), blue.clone());

        // 同进程多窗口各自精准保留独立图标（如 Chrome 多 Profile 角标），绝不互串
        assert_eq!(cache.get_exact(1001, 500), Some(red.clone()));
        assert_eq!(cache.get_exact(1002, 500), Some(blue.clone()));
        // 不同 PID（模拟 HWND 句柄复用）不会误命中旧窗口图标
        assert_eq!(cache.get_exact(1001, 999), None);
        // 二级应用共享键可为新开窗口提供 0ms 首帧占位
        assert_eq!(cache.get_shared("c:\\chrome.exe"), Some(blue.clone()));

        // 深浅主题或 DPI 变更必须整库失效，绝不残留错色图标
        cache.sync_context(48, true);
        assert_eq!(cache.exact_len(), 0);
        assert_eq!(cache.get_exact(1001, 500), None);
        assert_eq!(cache.get_shared("c:\\chrome.exe"), None);

        // 容量硬上限有界防泄漏
        for i in 1..=(PERSISTENT_ICON_CACHE_MAX_ENTRIES as isize + 20) {
            cache.put(i, 700, None, red.clone());
        }
        assert_eq!(cache.exact_len(), PERSISTENT_ICON_CACHE_MAX_ENTRIES);
    }
