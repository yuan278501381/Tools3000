//! `t3k-screen-selector` — Tools3000 R3.1 平级解耦共享屏幕取景底座 (Layer 1)。
//!
//! 职责边界：
//! - **零 `t3k-capture-*` 反向依赖**，**`--no-default-features` 零 `windows` 依赖**；
//! - 统一承载 `SelectorCaptureMode::{FrozenFrame, LivePassthrough}`、负坐标多屏矩形几何、
//!   显示器拓扑映射、施密特滞回智能吸附候选框与 R3.1 独立开关软联动状态机。

pub mod geometry;
pub mod mode;
pub mod monitor;
pub mod snap;

pub use geometry::{
    ScreenPoint, ScreenRect, SelectionHandle, clamp_finite_f32, clamp_i32_safe,
    clamp_point_to_bounds, clamp_rect_to_bounds, hit_test_selection_handle,
    resize_rect_by_handle, translate_rect_clamped,
};
pub use mode::{
    SelectorCaptureMode, SelectorClientRole, SelectorFeatureFlags, SelectorPhase,
    SelectorSessionState, SoftLinkTransition,
};
pub use monitor::{MonitorDescriptor, VirtualScreenLayout};
pub use snap::{
    SmartSnapResolver, SnapCandidate, SnapCandidateKind, SnapPolicyConfig,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_layout() -> VirtualScreenLayout {
        VirtualScreenLayout::new(vec![
            MonitorDescriptor {
                id: "left".to_string(),
                friendly_name: "Left 150%".to_string(),
                bounds: ScreenRect::new(-1920, 0, 1920, 1080),
                work_area: ScreenRect::new(-1920, 0, 1920, 1040),
                dpi_x: 144,
                dpi_y: 144,
                is_primary: false,
            },
            MonitorDescriptor {
                id: "primary".to_string(),
                friendly_name: "Primary 100%".to_string(),
                bounds: ScreenRect::new(0, 0, 2560, 1440),
                work_area: ScreenRect::new(0, 0, 2560, 1400),
                dpi_x: 96,
                dpi_y: 96,
                is_primary: true,
            },
        ])
    }

    #[test]
    fn frozen_frame_and_live_passthrough_soft_link_transitions() {
        let layout = sample_layout();
        let flags = SelectorFeatureFlags::default();
        let mut session = SelectorSessionState::new_idle(layout.virtual_bounds(), flags);

        // 1. 截图模式默认 FrozenFrame（允许放大镜、冻屏、不穿透内区点击）
        session.begin_for_role(SelectorClientRole::Screenshot).unwrap();
        assert_eq!(session.mode, SelectorCaptureMode::FrozenFrame);
        assert!(session.mode.freezes_screen());
        assert!(session.mode.allows_magnifier());
        assert!(!session.mode.passthrough_interior_mouse());

        // 2. 选区越界夹紧至虚拟桌面（含副屏负坐标）
        let clamped = session
            .set_selection_clamped(ScreenRect::new(-2100, -50, 400, 300), 16)
            .unwrap();
        assert_eq!(clamped, ScreenRect::new(-1920, 0, 400, 300));
        assert_eq!(session.phase, SelectorPhase::Adjusting);

        // 3. R3.1 软联动：截图工具栏直接切录屏（FrozenFrame -> LivePassthrough，保留选区）
        let transition = session.soft_link_switch_to_recording().unwrap();
        assert_eq!(transition.new_role, SelectorClientRole::Recording);
        assert_eq!(transition.new_mode, SelectorCaptureMode::LivePassthrough);
        assert_eq!(transition.preserved_rect, clamped);
        assert!(!session.mode.freezes_screen());
        assert!(session.mode.passthrough_interior_mouse());

        // 4. R3.1 软联动：录屏期间抓拍贴图不断流
        let snap_rect = session.soft_link_snapshot_pin_during_recording().unwrap();
        assert_eq!(snap_rect, clamped);
        assert_eq!(session.soft_link_snapshot_count, 1);

        // 5. 关闭录屏开关后禁止启动录屏，也不允许软联动
        let mut only_shot = SelectorSessionState::new_idle(
            layout.virtual_bounds(),
            SelectorFeatureFlags {
                screenshot_enabled: true,
                recording_enabled: false,
                pin_enabled: true,
                ocr_enabled: true,
            },
        );
        assert!(only_shot.begin_for_role(SelectorClientRole::Recording).is_err());
        only_shot.begin_for_role(SelectorClientRole::Screenshot).unwrap();
        only_shot.set_selection_clamped(ScreenRect::new(100, 100, 300, 200), 16);
        assert!(only_shot.soft_link_switch_to_recording().is_err());
    }

    #[test]
    fn multi_monitor_mapping_and_safe_geometry_never_panic() {
        let layout = sample_layout();
        assert_eq!(
            layout.virtual_bounds(),
            ScreenRect::new(-1920, 0, 4480, 1440)
        );

        let left = layout.monitor_at_point(ScreenPoint::new(-500, 200)).unwrap();
        assert_eq!(left.id, "left");
        assert!((left.scale_factor() - 1.5).abs() < 1e-4);
        assert_eq!(left.logical_to_physical_px(100.0), 150);

        // 跨双屏选区可精确切分为两块屏幕各自本地坐标
        let cross = ScreenRect::new(-200, 100, 500, 300);
        let hits = layout.monitors_intersecting_rect(cross);
        assert_eq!(hits.len(), 2);
        let local_left = layout.screen_rect_to_monitor_local(hits[0], cross).unwrap();
        assert_eq!(local_left, ScreenRect::new(1720, 100, 200, 300));
        assert_eq!(
            layout.monitor_local_to_screen_rect(hits[0], local_left),
            ScreenRect::new(-200, 100, 200, 300)
        );

        // 非法逆序边界夹紧绝不 panic
        assert_eq!(clamp_i32_safe(50, 100, 20), 100);
        assert_eq!(clamp_finite_f32(f32::NAN, 1.0, 2.0), 1.0);

        // 手柄命中与缩放测试
        let rect = ScreenRect::new(100, 100, 200, 150);
        assert_eq!(
            hit_test_selection_handle(rect, ScreenPoint::new(100, 100), 6),
            SelectionHandle::NorthWest
        );
        assert_eq!(
            hit_test_selection_handle(rect, ScreenPoint::new(200, 175), 6),
            SelectionHandle::InteriorMove
        );
        let resized = resize_rect_by_handle(
            rect,
            SelectionHandle::SouthEast,
            ScreenPoint::new(500, 400),
            layout.virtual_bounds(),
            20,
        );
        assert_eq!(resized, ScreenRect::new(100, 100, 400, 300));
    }

    #[test]
    fn smart_snap_resolver_applies_schmitt_hysteresis_and_window_edge_priority() {
        let mut resolver = SmartSnapResolver::new(SnapPolicyConfig::default());
        let win_rect = ScreenRect::new(100, 100, 800, 600);
        let inner_btn = ScreenRect::new(105, 105, 80, 30);

        let candidates = vec![
            SnapCandidate {
                id: 1,
                kind: SnapCandidateKind::WindowFrame,
                bounds: win_rect,
                z_order: 0,
                confidence: 0.95,
                label: "MainWindow".to_string(),
            },
            SnapCandidate {
                id: 2,
                kind: SnapCandidateKind::UiElement,
                bounds: inner_btn,
                z_order: 1,
                confidence: 0.90,
                label: "ToolbarButton".to_string(),
            },
        ];

        // 1. 光标落在窗口外框 10px 磁吸带内 -> 优先吸附 WindowFrame
        let hit_edge = resolver
            .resolve_at_cursor(ScreenPoint::new(103, 120), &candidates)
            .unwrap();
        assert_eq!(hit_edge.id, 1);

        // 2. 光标轻移到 14px（处于 16px 退出滞回带内）-> 保持 WindowFrame 不抖动
        let hit_hyst = resolver
            .resolve_at_cursor(ScreenPoint::new(114, 120), &candidates)
            .unwrap();
        assert_eq!(hit_hyst.id, 1);

        // 3. 光标深入内区按钮（> 16px 退出滞回带）-> 切换至精确 UI 控件
        let hit_inner = resolver
            .resolve_at_cursor(ScreenPoint::new(140, 120), &candidates)
            .unwrap();
        assert_eq!(hit_inner.id, 2);
    }

    #[test]
    fn ocr_and_annotator_roles_confirm_cancel_and_translate_work() {
        let layout = sample_layout();
        let flags = SelectorFeatureFlags {
            screenshot_enabled: false,
            recording_enabled: true,
            pin_enabled: false,
            ocr_enabled: true,
        };
        let mut s = SelectorSessionState::new_idle(layout.virtual_bounds(), flags);
        assert!(s.begin_for_role(SelectorClientRole::Screenshot).is_err());
        assert!(s.begin_for_role(SelectorClientRole::RegionAnnotator).is_err());
        s.begin_for_role(SelectorClientRole::Ocr).unwrap();
        assert_eq!(s.mode, SelectorCaptureMode::FrozenFrame);

        let sel = s
            .set_selection_clamped(ScreenRect::new(50, 50, 200, 120), 16)
            .unwrap();
        let moved = translate_rect_clamped(sel, -3000, -500, layout.virtual_bounds());
        assert_eq!(moved, ScreenRect::new(-1920, 0, 200, 120));
        assert_eq!(s.confirm_selection().unwrap(), sel);
        assert_eq!(s.phase, SelectorPhase::Confirmed);

        s.cancel();
        assert_eq!(s.phase, SelectorPhase::Cancelled);
        assert!(s.selection.is_none());
        assert!(s.confirm_selection().is_err());
    }
}
