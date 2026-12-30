//! `t3k-tray` — Tools3000 纯 Rust 2024 系统托盘与多屏锚点引擎。
//!
//! 涵盖能力：
//! - Win32 `Shell_NotifyIconW` 封装与 `TaskbarCreated` Explorer 重启自动重建；
//! - 多屏 / 负坐标 / 高 DPI / 上下双屏交界线压边 / 第三方顶部 Dock 托盘菜单锚点精准计算 `TrayPlacement`；
//! - 左键单击触发截图 / 录屏 / OCR 前强制预留 `35ms` 清除系统 Tooltip 气泡防冻结入图策略；
//! - `tray.*` 强类型 RPC 路由与 `t3k-extension-sdk::FeatureModule` 接入。

pub mod click_policy;
pub mod constants;
pub mod module;
pub mod placement;
pub mod win32_icon;

pub use click_policy::{
    QuickFeatureDispatchPlan, TrayClickDispatcher, TrayClickOutcome, TrayLeftClickAction,
    TrayLeftClickFeature, TrayMenuId, tray_feature_needs_tooltip_clear_delay,
};
pub use module::{TrayActionHandler, TrayModule};
pub use placement::{
    ResolvedTrayAnchor, ScreenPoint, ScreenRect, TrayAnchorInput, TrayWindowPlacement,
    compute_tray_window_origin, compute_tray_window_placement_dpi,
    is_taskbar_or_overflow_class_name, resolve_monitor_seam_correction, resolve_tray_menu_anchor,
    scale_dip_for_dpi, should_tray_menu_open_downward,
};
#[cfg(windows)]
pub use placement::{is_taskbar_or_overflow_window_win32, resolve_monitor_for_tray_anchor_win32};
pub use win32_icon::{
    TrayIconController, TrayIconSpec, TrayNotificationIcon, TraySettings, TrayShellBackend,
    TrayWindowEvent, format_localized_tray_tooltip, query_system_double_click_time_ms,
    resolve_tray_icon_resource_id,
};
#[cfg(windows)]
pub use win32_icon::{
    Win32TrayShellBackend, create_badged_tray_icon_win32, is_system_taskbar_dark_win32,
    load_theme_tray_icon_win32,
};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use t3k_extension_sdk::{
        ActivationPolicy, FaultDomain, FeatureModule, ModuleRegistry, RpcRequest,
    };

    use super::*;

    struct MockTrayBackend {
        taskbar_msg: u32,
        add_calls: AtomicUsize,
        modify_calls: AtomicUsize,
        delete_calls: AtomicUsize,
        last_tooltip: Mutex<String>,
        icon_rect: Mutex<Option<ScreenRect>>,
    }

    impl MockTrayBackend {
        fn new() -> Self {
            Self {
                taskbar_msg: 0xC123,
                add_calls: AtomicUsize::new(0),
                modify_calls: AtomicUsize::new(0),
                delete_calls: AtomicUsize::new(0),
                last_tooltip: Mutex::new(String::new()),
                icon_rect: Mutex::new(Some(ScreenRect::new(-100, 1040, -68, 1072))),
            }
        }
    }

    impl TrayShellBackend for MockTrayBackend {
        fn register_taskbar_created_message(&self) -> u32 {
            self.taskbar_msg
        }

        fn add_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
            self.add_calls.fetch_add(1, Ordering::SeqCst);
            *self.last_tooltip.lock().unwrap() = spec.tooltip.clone();
            Ok(())
        }

        fn modify_icon(&self, spec: &TrayIconSpec) -> Result<(), u32> {
            self.modify_calls.fetch_add(1, Ordering::SeqCst);
            *self.last_tooltip.lock().unwrap() = spec.tooltip.clone();
            Ok(())
        }

        fn delete_icon(&self, _hwnd: usize, _uid: u32) -> Result<(), u32> {
            self.delete_calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }

        fn show_balloon(
            &self,
            _hwnd: usize,
            _uid: u32,
            _title: &str,
            _message: &str,
            _icon: TrayNotificationIcon,
            _timeout_ms: u32,
        ) -> Result<(), u32> {
            Ok(())
        }

        fn query_icon_rect(&self, _hwnd: usize, _uid: u32) -> Option<ScreenRect> {
            *self.icon_rect.lock().unwrap()
        }
    }

    #[test]
    fn tray_placement_handles_negative_multimonitor_high_dpi_and_top_dock() {
        // 左侧负坐标副屏（200% DPI = 192）：[-3840, -2160) -> [0, 0)
        let left_work = ScreenRect::new(-3840, -2160, 0, -80);

        // 1. 第三方 Dock 传入伪坐标 (1, 0) 在主屏，真实光标在左侧负坐标屏顶部 Dock -> 必须采信真实光标
        let anchor_res = resolve_tray_menu_anchor(&TrayAnchorInput {
            requested_pt: ScreenPoint::new(1, 0),
            has_requested_coords: true,
            requested_monitor_id: 1,
            cursor_pt: ScreenPoint::new(-3200, -2140),
            has_cursor_pt: true,
            cursor_monitor_id: 2,
            icon_rect: ScreenRect::new(1800, 1040, 1832, 1072),
            has_icon_rect: true,
            icon_monitor_id: 1,
            fallback_pt: ScreenPoint::new(1820, 980),
            ..Default::default()
        });
        assert!(anchor_res.used_cursor);
        assert_eq!(anchor_res.preferred_monitor_id, 2);
        assert_eq!(anchor_res.anchor, ScreenPoint::new(-3200, -2140));

        // 2. 顶部 Dock 锚点应向下展开，且坐标严格钳制在负坐标副屏工作区内（192 DPI 2x 缩放）
        let placement =
            compute_tray_window_placement_dpi(anchor_res.anchor, 280, 360, left_work, 8, 192);
        assert!(placement.open_downward);
        assert_eq!(placement.width_px, 560);
        assert_eq!(placement.height_px, 720);
        assert!(placement.origin_x >= left_work.left);
        assert!(placement.origin_x + placement.width_px <= left_work.right);
        assert!(placement.origin_y >= left_work.top);
        assert!(placement.origin_y + placement.height_px <= left_work.bottom);

        // 3. 上下双屏交界线压边（anchor.y == lower.top == 0）：光标在上屏 (-5) 时必须锁回上屏
        let corrected = resolve_monitor_seam_correction(
            ScreenPoint::new(1850, 0),
            2,
            ScreenRect::new(0, 0, 1920, 1080),
            Some((ScreenPoint::new(1850, -5), 1)),
        );
        assert_eq!(corrected, 1);
    }

    #[test]
    fn left_click_quick_feature_enforces_35ms_tooltip_clear_delay_for_capture_family() {
        assert!(tray_feature_needs_tooltip_clear_delay("screenshot"));
        assert!(tray_feature_needs_tooltip_clear_delay("recording"));
        assert!(tray_feature_needs_tooltip_clear_delay("ocr"));
        assert!(!tray_feature_needs_tooltip_clear_delay("clipboard"));
        assert!(!tray_feature_needs_tooltip_clear_delay("search"));

        let mut dispatcher = TrayClickDispatcher::new();
        let outcome = dispatcher.handle_tray_callback(
            constants::WM_LBUTTONUP_MSG,
            None,
            1000,
            TrayLeftClickAction::TriggerFeature,
            TrayLeftClickFeature::Screenshot,
            500,
        );
        assert_eq!(
            outcome,
            TrayClickOutcome::TriggerQuickFeature(QuickFeatureDispatchPlan {
                feature: TrayLeftClickFeature::Screenshot,
                delay_ms: 35,
                dismiss_tooltip_before_capture: true,
            })
        );

        // 紧随其后的双击消息必须被忽略，防止误弹设置页打断刚进入的截图
        let dbl = dispatcher.handle_tray_callback(
            constants::WM_LBUTTONDBLCLK_MSG,
            None,
            1060,
            TrayLeftClickAction::TriggerFeature,
            TrayLeftClickFeature::Screenshot,
            500,
        );
        assert_eq!(dbl, TrayClickOutcome::None);

        // 非截屏类功能（如剪贴板）无需 35ms 延时
        let clip = dispatcher.handle_tray_callback(
            constants::WM_LBUTTONUP_MSG,
            None,
            1500,
            TrayLeftClickAction::TriggerFeature,
            TrayLeftClickFeature::Clipboard,
            500,
        );
        assert_eq!(
            clip,
            TrayClickOutcome::TriggerQuickFeature(QuickFeatureDispatchPlan {
                feature: TrayLeftClickFeature::Clipboard,
                delay_ms: 0,
                dismiss_tooltip_before_capture: false,
            })
        );
    }

    #[test]
    fn taskbar_created_message_automatically_recreates_tray_icon() {
        let backend = Arc::new(MockTrayBackend::new());
        let ctrl = TrayIconController::with_backend(Arc::clone(&backend) as Arc<dyn TrayShellBackend>);
        ctrl.create(0x1000, 0x2000).expect("initial create ok");
        assert!(ctrl.is_created());
        assert_eq!(backend.add_calls.load(Ordering::SeqCst), 1);

        // 模拟 Explorer 崩溃重启广播 TaskbarCreated
        let ev = ctrl.handle_window_message(backend.taskbar_msg, 0, 0, 2000, 500);
        assert_eq!(
            ev,
            TrayWindowEvent::TaskbarRecreated {
                success: true,
                recreate_count: 1,
            }
        );
        assert!(ctrl.is_created());
        assert_eq!(backend.add_calls.load(Ordering::SeqCst), 2);

        ctrl.set_gesture_paused(true);
        assert!(ctrl.resolved_tooltip().contains("手势已暂停"));
        assert_eq!(backend.modify_calls.load(Ordering::SeqCst), 1);

        ctrl.destroy();
        assert!(!ctrl.is_created());
        assert_eq!(backend.delete_calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn feature_module_registers_tray_rpc_routes_and_eager_tiny_policy() {
        let backend = Arc::new(MockTrayBackend::new());
        let module = TrayModule::with_backend(backend);
        let desc = module.descriptor();
        assert_eq!(desc.fault_domain, FaultDomain::CoreHost);
        assert_eq!(desc.activation_policy, ActivationPolicy::EagerTiny);

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module))
            .expect("tray module registration ok");

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "tray.action".to_string(),
            trace_id: "tray-001".to_string(),
            payload: json!({ "action": "screenshot", "fromLeftClick": true }),
        });
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["tooltipClearDelayMs"], 35);

        let snap = reg.dispatch_rpc(&RpcRequest {
            method: "tray.getSnapshot".to_string(),
            trace_id: "tray-002".to_string(),
            payload: json!({}),
        });
        assert!(snap.ok);
    }

    #[test]
    fn tray_placement_bottom_left_right_docks_and_cursor_fallback() {
        // 底部常规任务栏（150% DPI = 144）：菜单应向上展开且严守工作区边界
        let work = ScreenRect::new(0, 0, 2560, 1380);
        let bottom = compute_tray_window_placement_dpi(
            ScreenPoint::new(2480, 1410),
            260,
            320,
            work,
            8,
            144,
        );
        assert!(!bottom.open_downward);
        assert_eq!(bottom.width_px, 390);
        assert_eq!(bottom.height_px, 480);
        assert!(bottom.origin_x >= work.left && bottom.origin_x + bottom.width_px <= work.right);
        assert!(bottom.origin_y >= work.top && bottom.origin_y + bottom.height_px <= work.bottom);

        // 左侧垂直任务栏与右侧垂直任务栏：无 icon_rect 时安全回退真实光标坐标
        let fallback_anchor = resolve_tray_menu_anchor(&TrayAnchorInput {
            has_requested_coords: false,
            cursor_pt: ScreenPoint::new(24, 600),
            has_cursor_pt: true,
            cursor_monitor_id: 1,
            has_icon_rect: false,
            fallback_pt: ScreenPoint::new(100, 100),
            ..Default::default()
        });
        assert!(fallback_anchor.used_cursor);
        assert_eq!(fallback_anchor.anchor, ScreenPoint::new(24, 600));
        let left_dock = compute_tray_window_placement_dpi(
            fallback_anchor.anchor,
            260,
            320,
            ScreenRect::new(64, 0, 2560, 1440),
            8,
            96,
        );
        assert!(left_dock.origin_x >= 64);

        let right_dock = compute_tray_window_placement_dpi(
            ScreenPoint::new(2540, 700),
            260,
            320,
            ScreenRect::new(0, 0, 2500, 1440),
            8,
            96,
        );
        assert!(right_dock.origin_x + right_dock.width_px <= 2500);
    }

    #[test]
    fn tray_click_actions_and_uncreated_taskbar_recreate_guard() {
        // 1. OpenSettings 左键与双击策略，以及右键弹窗动作
        let mut dispatcher = TrayClickDispatcher::new();
        assert_eq!(
            dispatcher.handle_tray_callback(
                constants::WM_LBUTTONUP_MSG,
                None,
                1000,
                TrayLeftClickAction::OpenSettings,
                TrayLeftClickFeature::Screenshot,
                500,
            ),
            TrayClickOutcome::OpenSettings
        );
        assert_eq!(
            dispatcher.handle_tray_callback(
                constants::WM_CONTEXTMENU_MSG,
                Some(ScreenPoint::new(-800, 500)),
                1100,
                TrayLeftClickAction::OpenSettings,
                TrayLeftClickFeature::Screenshot,
                500,
            ),
            TrayClickOutcome::OpenContextMenu {
                requested_pt: Some(ScreenPoint::new(-800, 500)),
            }
        );
        // 紧随 WM_CONTEXTMENU 到达的 WM_RBUTTONUP 孪生右键消息必须被去重吞掉
        assert_eq!(
            dispatcher.handle_tray_callback(
                constants::WM_RBUTTONUP_MSG,
                None,
                1120,
                TrayLeftClickAction::OpenSettings,
                TrayLeftClickFeature::Screenshot,
                500,
            ),
            TrayClickOutcome::None
        );

        // 2. 尚未 create 托盘前收到 TaskbarCreated 不应触发非法重建
        let backend = Arc::new(MockTrayBackend::new());
        let ctrl =
            TrayIconController::with_backend(Arc::clone(&backend) as Arc<dyn TrayShellBackend>);
        assert!(!ctrl.is_created());
        let ev = ctrl.handle_window_message(backend.taskbar_msg, 0, 0, 1200, 500);
        assert_eq!(ev, TrayWindowEvent::Ignored);
        assert_eq!(backend.add_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn taskbar_created_recovers_after_initial_mount_failure_without_deadlock() {
        use std::sync::atomic::AtomicBool;

        struct FlakyTrayBackend {
            fail_first: AtomicBool,
            add_calls: AtomicUsize,
        }
        impl TrayShellBackend for FlakyTrayBackend {
            fn register_taskbar_created_message(&self) -> u32 {
                0xC456
            }
            fn add_icon(&self, _spec: &TrayIconSpec) -> Result<(), u32> {
                self.add_calls.fetch_add(1, Ordering::SeqCst);
                if self.fail_first.swap(false, Ordering::SeqCst) {
                    Err(1460)
                } else {
                    Ok(())
                }
            }
            fn modify_icon(&self, _spec: &TrayIconSpec) -> Result<(), u32> {
                Ok(())
            }
            fn delete_icon(&self, _hwnd: usize, _uid: u32) -> Result<(), u32> {
                Ok(())
            }
            fn show_balloon(
                &self,
                _hwnd: usize,
                _uid: u32,
                _title: &str,
                _message: &str,
                _icon: TrayNotificationIcon,
                _timeout_ms: u32,
            ) -> Result<(), u32> {
                Ok(())
            }
            fn query_icon_rect(&self, _hwnd: usize, _uid: u32) -> Option<ScreenRect> {
                None
            }
        }

        let backend = Arc::new(FlakyTrayBackend {
            fail_first: AtomicBool::new(true),
            add_calls: AtomicUsize::new(0),
        });
        let ctrl = TrayIconController::with_backend(Arc::clone(&backend) as Arc<dyn TrayShellBackend>);
        assert!(ctrl.create(0x1000, 0x2000).is_err());
        assert!(!ctrl.is_created());
        assert!(ctrl.has_bound_hwnd());

        // Explorer 就绪广播 TaskbarCreated 必须突破 !is_created() 死锁并自愈挂载成功
        let ev = ctrl.handle_window_message(0xC456, 0, 0, 2000, 500);
        assert_eq!(
            ev,
            TrayWindowEvent::TaskbarRecreated {
                success: true,
                recreate_count: 1,
            }
        );
        assert!(ctrl.is_created());
        assert_eq!(backend.add_calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn tray_theme_icon_id_and_multilang_tooltip_match_contract() {
        assert_eq!(resolve_tray_icon_resource_id("light", true), constants::IDI_TRAY_DARK_ICON);
        assert_eq!(resolve_tray_icon_resource_id("dark", false), constants::IDI_TRAY_LIGHT_ICON);
        assert_eq!(resolve_tray_icon_resource_id("color", true), constants::IDI_TRAY_COLOR_ICON);
        assert_eq!(resolve_tray_icon_resource_id("system", true), constants::IDI_TRAY_LIGHT_ICON);
        assert_eq!(resolve_tray_icon_resource_id("system", false), constants::IDI_TRAY_DARK_ICON);

        let en_tip = format_localized_tray_tooltip("en-US", false, false, false, "", false);
        assert!(en_tip.contains("Desktop Productivity Suite"));
        let beta_upd = format_localized_tray_tooltip("en-US", false, true, true, "v1.8.0", true);
        assert!(beta_upd.contains("[BETA]") && beta_upd.contains("v1.8.0"));
        let ja_paused = format_localized_tray_tooltip("ja-JP", true, false, false, "", false);
        assert!(ja_paused.contains("ジェスチャー"));
    }
}
