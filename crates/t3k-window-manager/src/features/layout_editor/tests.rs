use super::*;
use crate::core::config::ZoneLayoutType;
use crate::core::geometry::{RectI, ResolvedZone};
use crate::core::i18n::WindowKitLanguage;
use crate::core::win_utils::RealWindowSnapshot;

const VK_SHIFT_CODE: u16 = 0x10;
const VK_CONTROL_CODE: u16 = 0x11;
const VK_MENU_CODE: u16 = 0x12;
const VK_LEFT_CODE: u16 = 0x25;
const VK_UP_CODE: u16 = 0x26;
const VK_RIGHT_CODE: u16 = 0x27;
const VK_DOWN_CODE: u16 = 0x28;

    fn sample_grid() -> EditorSnapshot {
        EditorSnapshot {
            mode: ZoneLayoutType::Grid,
            zone_gap: 8,
            rows: 1,
            columns: 2,
            row_weights: vec![100.0],
            col_weights: vec![50.0, 50.0],
            cell_map: vec![vec![0, 1]],
            canvas_zones: Vec::new(),
        }
    }

    #[test]
    fn grid_split_merge_divider_and_delete_preserve_topology() {
        let mut snap = sample_grid();
        // 纵切右侧区域 (id=1) 在 75% 处 -> 3 列 (50 / 25 / 25)
        assert!(snap.split_grid_zone_at(1, false, 0.75));
        assert_eq!(snap.columns, 3);
        assert_eq!(snap.cell_map, vec![vec![0, 1, 2]]);
        assert!((snap.col_weights.iter().sum::<f64>() - 100.0).abs() < 0.2);

        // 横切中间区域 (id=1) -> 2 行 3 列，仅中间列被上下拆开
        assert!(snap.split_grid_zone_at(1, true, 0.5));
        assert_eq!(snap.rows, 2);
        assert_eq!(snap.columns, 3);
        assert_eq!(snap.cell_map[0][0], snap.cell_map[1][0]); // 左列保持合并
        assert_ne!(snap.cell_map[0][1], snap.cell_map[1][1]); // 中列上下独立

        // 拖动第一条纵分割线至 40%
        assert!(snap.move_grid_divider(true, 0, 0.40));
        assert!((snap.col_weights[0] - 40.0).abs() < 0.2);

        // 框选合并中间上下两格 -> 自动折叠回 1 行
        let mid_top = snap.cell_map[0][1];
        let mid_bot = snap.cell_map[1][1];
        assert!(snap.merge_grid_zones(&[mid_top, mid_bot]));
        assert_eq!(snap.rows, 1);
        assert_eq!(snap.columns, 3);

        // 删除最右格 -> 并入相邻格后折叠回 2 列
        let right_id = snap.cell_map[0][2];
        assert!(snap.delete_grid_zone(right_id));
        assert_eq!(snap.columns, 2);
    }

    #[test]
    fn snap_engine_prioritizes_real_window_edges_and_gap_targets() {
        let work = RectI::new(0, 0, 2000, 1000);
        let real_wins = vec![RealWindowSnapshot {
            process_name: "Code.exe".to_string(),
            rect: RectI::new(120, 40, 1180, 960),
            is_maximized: false,
        }];
        let other_zones = vec![ResolvedZone {
            index: 0,
            rect: RectI::new(8, 8, 600, 992),
        }];
        let (xs, ys) = build_snap_targets(work, &other_zones, &real_wins, 8, WindowKitLanguage::EnUS);

        // 靠近底层真实窗口右边缘 1180（偏 5px）-> 精准磁吸并标出 Code.exe
        let (sx, guide_x) = snap_coord_to_targets(1185, &xs, 10, true);
        assert_eq!(sx, 1180);
        assert_eq!(guide_x.as_ref().map(|g| g.label.as_str()), Some("Code.exe"));

        // 靠近其他分区右侧 + zone_gap (600 + 8 = 608) -> 磁吸贴缝
        let (sx2, guide_x2) = snap_coord_to_targets(612, &xs, 10, true);
        assert_eq!(sx2, 608);
        assert_eq!(guide_x2.as_ref().map(|g| g.label.as_str()), Some("Zone 1"));

        // 靠近屏幕 50% 中心线 (500) -> 磁吸 50%
        let (sy, guide_y) = snap_coord_to_targets(504, &ys, 10, false);
        assert_eq!(sy, 500);
        assert_eq!(guide_y.as_ref().map(|g| g.label.as_str()), Some("50%"));

        // 远离一切目标 -> 不误吸
        let (raw, none_g) = snap_coord_to_targets(873, &xs, 10, true);
        assert_eq!(raw, 873);
        assert!(none_g.is_none());
    }

    #[test]
    fn capture_zones_from_real_windows_filters_duplicates_and_clamps() {
        let work = RectI::new(0, 0, 2000, 1000);
        let wins = vec![
            RealWindowSnapshot {
                process_name: "Code.exe".to_string(),
                rect: RectI::new(0, 0, 1200, 1000),
                is_maximized: false,
            },
            // 几乎完全重叠的重复窗口 -> 应被过滤
            RealWindowSnapshot {
                process_name: "Code.exe".to_string(),
                rect: RectI::new(5, 5, 1195, 995),
                is_maximized: false,
            },
            // 右侧聊天窗口
            RealWindowSnapshot {
                process_name: "WeChat.exe".to_string(),
                rect: RectI::new(1210, 50, 1990, 950),
                is_maximized: false,
            },
            // 最大化背景窗 -> 存在非最大化普通窗时跳过
            RealWindowSnapshot {
                process_name: "msedge.exe".to_string(),
                rect: RectI::new(0, 0, 2000, 1000),
                is_maximized: true,
            },
        ];

        let captured = capture_zones_from_real_windows(work, &wins);
        assert_eq!(captured.len(), 2);
        assert!((captured[0].x - 0.0).abs() < 0.01);
        assert!((captured[0].width - 0.6).abs() < 0.01);
        assert!((captured[1].x - 0.605).abs() < 0.01);
        assert!(captured.iter().all(|z| z.x >= 0.0 && z.y >= 0.0 && z.x + z.width <= 1.001 && z.y + z.height <= 1.001));
    }

    #[test]
    fn grid_to_canvas_conversion_is_lossless_and_bounded() {
        let mut snap = sample_grid();
        assert!(snap.split_grid_zone_at(1, true, 0.4));
        let canvas = grid_snapshot_to_canvas_zones(
            snap.rows,
            snap.columns,
            &snap.row_weights,
            &snap.col_weights,
            &snap.cell_map,
        );
        assert_eq!(canvas.len(), 3);
        for z in &canvas {
            assert!(z.x >= 0.0 && z.y >= 0.0);
            assert!(z.x + z.width <= 1.0001);
            assert!(z.y + z.height <= 1.0001);
        }
    }

    #[test]
    fn grid_slicer_snaps_to_classic_fractions_real_windows_and_respects_alt_disable() {
        let work = RectI::new(0, 0, 1920, 1080);
        let zone = RectI::new(0, 0, 1920, 1080);
        let real_wins = vec![RealWindowSnapshot {
            process_name: "Code.exe".to_string(),
            rect: RectI::new(0, 0, 1100, 1080),
            is_maximized: false,
        }];

        // 1. 靠近分区 50% (960) 偏移 5px -> 精准微磁吸到 960 (50% | 50%, 960 | 960)
        let mid = compute_grid_slicer_preview(
            zone,
            work,
            (965, 500),
            false,
            false,
            &real_wins,
            8,
            WindowKitLanguage::EnUS,
        );
        assert!(mid.snapped);
        assert!(!mid.snap_from_window);
        assert_eq!(mid.cut_local_px, 960);
        assert_eq!(mid.first_pct, 50);
        assert_eq!(mid.second_pct, 50);
        assert_eq!(mid.first_px, 960);
        assert_eq!(mid.second_px, 960);

        // 2. 靠近 33.3% (640) 偏移 4px -> 磁吸 33.3% (33% | 67%)
        let third = compute_grid_slicer_preview(
            zone,
            work,
            (636, 500),
            false,
            false,
            &real_wins,
            8,
            WindowKitLanguage::EnUS,
        );
        assert!(third.snapped);
        assert_eq!(third.cut_local_px, 640);
        assert_eq!(third.first_pct, 33);
        assert_eq!(third.second_pct, 67);

        // 3. 靠近底层真实窗口边缘 1100 偏移 6px -> 磁吸至 Code.exe 边缘 1100
        let win_snap = compute_grid_slicer_preview(
            zone,
            work,
            (1106, 500),
            false,
            false,
            &real_wins,
            8,
            WindowKitLanguage::EnUS,
        );
        assert!(win_snap.snapped);
        assert!(win_snap.snap_from_window);
        assert_eq!(win_snap.cut_local_px, 1100);
        assert_eq!(win_snap.snap_label.as_deref(), Some("Code.exe"));
        assert_eq!(win_snap.first_px + win_snap.second_px, 1920);

        // 4. 按住 Alt 关闭磁吸 -> 即使在 965 处也不吸附到 960
        let free = compute_grid_slicer_preview(
            zone,
            work,
            (965, 500),
            false,
            true,
            &real_wins,
            8,
            WindowKitLanguage::EnUS,
        );
        assert!(!free.snapped);
        assert_eq!(free.cut_local_px, 965);
        assert_eq!(free.snap_label, None);

        // 5. 所见即所得：带 zone_gap 的 2 列布局，在左列 50% 磁吸处落刀，左列精确对半切分为 25/25/50
        let mut grid = sample_grid();
        let resolved = grid.resolve(work);
        let left_local = resolved[0].rect;
        let left_mid_x = (left_local.left + left_local.right) / 2 + 3;
        let left_slicer = compute_grid_slicer_preview(
            left_local,
            work,
            (left_mid_x, 400),
            false,
            false,
            &[],
            8,
            WindowKitLanguage::EnUS,
        );
        assert!(left_slicer.snapped);
        assert_eq!(left_slicer.first_pct, 50);
        let frac = grid.zone_split_abs_fraction(0, false, &left_slicer);
        assert!(grid.split_grid_zone_at(0, false, frac));
        assert_eq!(grid.columns, 3);
        assert!((grid.col_weights[0] - 25.0).abs() < 0.2);
        assert!((grid.col_weights[1] - 25.0).abs() < 0.2);
        assert!((grid.col_weights[2] - 50.0).abs() < 0.2);
    }

    #[test]
    fn canvas_single_active_focus_follows_cursor_and_promotes_z_order() {
        // 1. 先前选中区域 0，鼠标移到区域 2 -> 唯一激活焦点切换为区域 2（绝不双区高亮）
        let active = resolve_active_canvas_zone(
            ZoneLayoutType::Canvas,
            None,
            Some(2),
            Some(0),
            5,
        );
        assert_eq!(active, Some(2));
        assert_eq!(canvas_render_order(5, active), vec![0, 1, 3, 4, 2]);

        // 2. 正在拖拽区域 0 期间，即使鼠标短暂掠过区域 2，激活焦点严格锁定为拖拽区 0
        let active_drag = resolve_active_canvas_zone(
            ZoneLayoutType::Canvas,
            Some(0),
            Some(2),
            Some(0),
            5,
        );
        assert_eq!(active_drag, Some(0));
        assert_eq!(canvas_render_order(5, active_drag), vec![1, 2, 3, 4, 0]);

        // 3. 鼠标移到画布空白处（hovered=None）-> 平滑回落至键盘选中区 0，支持方向键微调
        let active_fallback = resolve_active_canvas_zone(
            ZoneLayoutType::Canvas,
            None,
            None,
            Some(0),
            5,
        );
        assert_eq!(active_fallback, Some(0));

        // 4. 越界下标与 Grid 模式均安全返回 None
        assert_eq!(
            resolve_active_canvas_zone(ZoneLayoutType::Canvas, None, Some(99), Some(0), 5),
            Some(0)
        );
        assert_eq!(
            resolve_active_canvas_zone(ZoneLayoutType::Grid, None, Some(2), Some(0), 5),
            None
        );
    }

    #[test]
    fn modifier_auto_repeat_filter_drops_held_shift_alt_ctrl_but_preserves_arrows() {
        let first_down: isize = 0x0000_0001;
        let repeat_down: isize = 0x4000_0001;

        // 首次按下 Shift / Alt / Ctrl 必须放行以立即切换切割方向或磁吸开关
        assert!(!should_ignore_modifier_auto_repeat(VK_SHIFT_CODE, first_down));
        assert!(!should_ignore_modifier_auto_repeat(VK_MENU_CODE, first_down));
        assert!(!should_ignore_modifier_auto_repeat(VK_CONTROL_CODE, first_down));

        // 长按重复（bit 30 = 1）的纯修饰键必须 100% 丢弃，防止 30Hz 全屏无效重绘卡顿
        assert!(should_ignore_modifier_auto_repeat(VK_SHIFT_CODE, repeat_down));
        assert!(should_ignore_modifier_auto_repeat(VK_MENU_CODE, repeat_down));
        assert!(should_ignore_modifier_auto_repeat(VK_CONTROL_CODE, repeat_down));

        // 方向键等微调控制键的长按连发必须保留
        assert!(!should_ignore_modifier_auto_repeat(VK_UP_CODE, repeat_down));
        assert!(!should_ignore_modifier_auto_repeat(VK_DOWN_CODE, repeat_down));
        assert!(!should_ignore_modifier_auto_repeat(VK_LEFT_CODE, repeat_down));
        assert!(!should_ignore_modifier_auto_repeat(VK_RIGHT_CODE, repeat_down));
    }

    #[test]
    fn editor_wheel_layout_switch_guards_dragging_dirty_and_dock_area() {
        assert!(can_editor_wheel_switch_layout(false, false, false));
        assert!(!can_editor_wheel_switch_layout(true, false, false));
        assert!(!can_editor_wheel_switch_layout(false, true, false));
        assert!(!can_editor_wheel_switch_layout(false, false, true));
    }
