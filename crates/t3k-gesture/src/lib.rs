//! `t3k-gesture` — Tools3000 纯 Rust 2024 鼠标手势与屏幕触发角领域引擎。
//!
//! 职责边界：
//! - `geometry` & `shapes` & `recognizer`：DPI 尺度无关轨迹归一化、8 方向提取、6 类内置 + 自定义 `$1` 连续曲线模板匹配与防误触死区；
//! - `pacer` & `reinject_guard` & `input_policy`：1000Hz–8000Hz 热路径零堆分配步调控制（绝不调用 `trimWorkingSet`）、
//!   右键重放防自环守卫 (`#331`/`#332`) 与休眠/电源恢复残留触发态刷清门控 (`#524`)；
//! - `scope_rule` & `profile` & `action`：多态作用域分发、分层覆写配置集与多态动作策略分发；
//! - `hot_corner` & `double_click`：8 热区 × 6 模态多屏负坐标触发角几何与空白处左键双击 Fail-Closed 检测；
//! - `trail_bounds` & `module`：严格局部最小包围盒（防 Windows 专注助手误判）与 `gesture.*` / `hotcorner.*` RPC 注册。

pub mod action;
pub mod constants;
pub mod default_presets;
pub mod double_click;
pub mod geometry;
pub mod hook_state;
pub mod hot_corner;
pub mod input_policy;
pub mod module;
pub mod pacer;
pub mod profile;
pub mod recognizer;
pub mod reinject_guard;
pub mod scope_rule;
pub mod shapes;
pub mod trail_bounds;

pub use action::{
    ActionDispatcher, ActionExecutionContext, ActionStrategyHandler, ActionType, BuiltinCommand,
    GestureAction, GestureMapping, KeyStroke,
};
pub use default_presets::{
    GESTURE_MIGRATION_FLAG_KEYS, PRO_RIGHT_CLICK_APP_PRESETS, PresetMigrationOutcome,
    ProRightClickAppPreset, V1725_BROWSER_MAPPING_COUNT, V1725_DEFAULT_GLOBAL_MAPPING_COUNT,
    V1725_DESKTOP_MAPPING_COUNT, V1725_TASKBAR_MAPPING_COUNT, create_v1725_browser_profile,
    create_v1725_default_global_profile, create_v1725_default_profiles_map,
    create_v1725_desktop_profile, create_v1725_factory_profile_by_name,
    create_v1725_taskbar_profile, migrate_and_backfill_profiles_from_config,
};
pub use double_click::{
    DoubleClickThreshold, EmptySpaceDoubleClickMatcher, EmptySpaceHitTarget, MsaaDesktopSnapshot,
    UiaEmptySpaceSnapshot, has_any_enabled_empty_space_double_click_preset,
    has_enabled_empty_space_double_click_in_profile, is_desktop_candidate_window_chain,
    is_desktop_empty_space_msaa_hit, is_desktop_empty_space_uia_hit,
    is_empty_space_double_click_code, is_taskbar_candidate_window_chain,
    is_taskbar_empty_space_uia_hit, migrate_empty_space_double_click_presets,
};
pub use geometry::{
    PathTopologyMetrics, ScaleInvariantBoxMetrics, ScreenRect, ShapeSamplePoint, TrackPoint,
    analyze_scale_invariant_box, clamp_gesture_dpi_scale, compute_scale_invariant_path_topology,
    compute_scaled_gesture_min_segment_px, compute_track_points_screen_bounds,
    simplify_polyline_rdp,
};
pub use hot_corner::{
    ALL_HOT_ZONE_TRIGGERS, ALL_HOT_ZONES, DEFAULT_HOTCORNER_COOLDOWN_MS, HotCornerConfig,
    HotCornerState, HotCornerTickInput, HotCornerTickOutcome, HotZone, HotZoneGeometryParams,
    HotZoneProfile, HotZoneSlotSet, HotZoneTrigger, MonitorHotZoneOverride, MonitorRectInfo,
    MonitorScopeMode, SHARED_BOUNDARY_MIN_DELAY_MS, compute_zone_hit_rect,
    compute_zone_indicator_rect, detect_hot_zone_in_monitor, find_monitor_for_point,
    hotcorner_action_to_json, is_shared_monitor_boundary, parse_hotcorner_action_json,
    resolve_effective_hot_zone_profile, scale_hot_zone_dip,
};
pub use hook_state::{
    GestureHookFilter, GestureHookPointClass, HookPlatformProbe, RAW_GESTURE_RING_CAPACITY,
    RAW_PACKET_DOWN_SUPPRESSED_FLAG, RAW_PACKET_HAS_LEFT_TRUTH_FLAG,
    RAW_PACKET_LEFT_HOLD_TRUTH_FLAG, RAW_PACKET_MESSAGE_MASK, RawGesturePacket, RawGestureRing,
};
pub use input_policy::{
    CloseTabFallbackPolicy, DEFAULT_PAUSE_CANCEL_MS, DEFAULT_PULSE_FADE_MS, DEFAULT_PULSE_HOLD_MS,
    DEFAULT_TRAIL_FADE_HOLD_MS, DEFAULT_TRAIL_FADE_OUT_MS, DEFAULT_TRAIL_OUTLINE_WIDTH_DIP,
    DEFAULT_TRAIL_WIDTH_DIP, GESTURE_SPEECHLESS_MARKER, GESTURE_SPEECHLESS_THRESHOLD_MS,
    GestureBypassModifier, GestureHudPosition, GesturePowerIsolationState, GestureTargetMode,
    LIVE_GESTURE_MATCH_HOLD_MS, LOCAL_TRAIL_DEFAULT_SPAN, LOCAL_TRAIL_GROWTH_PAD,
    LOCAL_TRAIL_GROWTH_QUANT, LOCAL_TRAIL_MAX_REUSABLE_SPAN, LocalTrailViewportPlan,
    PAUSE_CANCEL_JITTER_RADIUS_SQ, PRO_RIGHT_CLICK_APP_PROCESSES, ROCKER_CODE_LEFT_MIDDLE,
    ROCKER_CODE_LEFT_RIGHT, ROCKER_CODE_RIGHT_LEFT, ROCKER_CODE_RIGHT_MIDDLE,
    SPEECHLESS_FADE_HOLD_MS, SPEECHLESS_FADE_OUT_MS, StrokeSuffixMask,
    TrackingSecondaryButtonDecision, TrackingWheelDecision, allows_bare_right_code_fallback,
    can_trigger_left_middle_rocker, can_trigger_left_right_rocker, can_trigger_right_left_rocker,
    can_trigger_right_middle_rocker, can_trigger_stroke_suffix, cancels_gesture_tracking,
    canonical_stroke_suffix_code, clamp_trail_outline_width, clamp_trail_width,
    compute_gesture_hud_center, compute_stepped_trail_surface_bounds, compute_success_pulse_bg_rgb,
    compute_success_pulse_border_width, compute_success_pulse_flash_alpha,
    decide_tracking_secondary_button_down, decide_tracking_wheel_event,
    edge_middle_click_mask_for_zone, edge_slide_mask_for_zone, edge_wheel_mask_for_zone,
    extract_stroke_suffix_from_code, format_full_gesture_code, gesture_fade_alpha,
    gesture_fade_should_finish, gesture_should_interpolate_cursor_tip,
    gesture_success_pulse_intensity, has_moved_beyond_pause_anchor, is_desktop_switch_throttled,
    is_direction_track_segment, is_edge_middle_click_allowed, is_edge_middle_slide_allowed,
    is_gesture_exempt_interactive_class_name, is_gesture_pass_through_class_name,
    is_gesture_speechless_marker, is_gesture_trigger_down, is_in_place_wheel_rocker_combo_active,
    is_known_multi_tab_window_for_close_tab, is_left_button_gesture_allowed,
    is_productivity_toolkit_class_name, is_professional_right_click_app_process,
    is_remote_or_vm_client_process, is_system_desktop_or_shell_class_name,
    is_system_transient_shell_menu_class_name, is_taskbar_host_class_name,
    is_within_rocker_left_move_limit, keep_live_gesture_match, key_stroke_should_close_window,
    key_stroke_should_close_window_with_exe, parse_hex_rgb_f32, plan_local_trail_viewport, required_edge_trigger_key_for_upper_code,
    should_bypass_foreground_event_mask, should_bypass_hook_for_target_window,
    should_ignore_tracking_move, should_show_gesture_result_toast, should_trigger_initial_timeout,
    should_trigger_pause_cancel, should_watchdog_abort_gesture, stroke_suffix_code_for_event,
    stroke_suffix_mask_bit_for_event, stroke_suffix_mask_bit_for_name, trail_outline_widen_width,
    trigger_up_for,
};
pub use module::{
    GestureFeatureModule, GestureRuntimeEnvFlags, GestureSettingsSnapshot, QuickDisableAppStatus,
};
pub use pacer::{
    DisplayPacingInfo, GesturePacer, GesturePacerState, GesturePacerStats, HighRateSample,
};
pub use profile::{
    EffectiveMappingOrigin, EffectiveMappingResult, GestureProfile, TriggerModeState,
    compute_active_trigger_mask, compute_bound_stroke_suffix_mask, compute_rocker_bound_flags,
    migrate_legacy_browser_profile_dr, resolve_effective_action, resolve_effective_mapping,
    resolve_special_target_bypass,
};
pub use recognizer::{
    CompiledDirectionTemplate, CompiledShapePrototype, CompiledShapeTemplate, Direction,
    DirectionSegment, GestureRecognizer, GestureResult, GestureSpatialContext,
    LEADING_INERTIA_LARGE_STROKE_RATIO, LEADING_INERTIA_MAX_PX, LEADING_INERTIA_MAX_RATIO,
    LEADING_INERTIA_MIN_SECOND_SEG_PX, LeadingInertiaTrimCandidate, LiveGestureEvaluation,
    PolylineCornerMetrics, ProfileRecognitionHints, RecognizedSegmentInfo, RecognizerConfig,
    ResolvedStrokeMapping, ShapeMatchCandidate, ShapeMatchDiagnostics, ShapeMatchResult,
    analyze_polyline_corners, code_to_directions, compile_direction_templates,
    compile_gesture_shape_templates, compute_effective_profile_recognition_hints,
    compute_gesture_shape_similarity, directions_to_arrow_string,
    directions_to_code, expand_single_diagonal_code, is_closed_ortho_box_directions,
    match_best_compiled_direction_template, match_best_compiled_gesture_shape,
    match_best_gesture_shape, pack_directions, refine_code_with_path,
    resolve_sharp_diagonal_segments, resolve_stroke_mapping, simplify_directions,
    simplify_segments_detailed, try_trim_leading_inertia, unpack_directions,
};
pub use reinject_guard::{
    GestureTriggerMask, MouseEventType, ReinjectFailureGuard, ReinjectFailureOutcome,
    ReinjectMouseSpec, ScreenEdgeZone, SpecialTargetBypassState, TriggerMode,
    build_reinject_mouse_spec, is_self_reinject_extra_info, sanitize_ascii_diag_token,
    should_clear_stale_left_hold, should_reinject_suppressed_rocker_miss,
    trigger_mask_bit_for_event,
};
pub use scope_rule::{
    MatchMode, RuleEffect, ScopeRule, ScopeRuleEngine, WindowScopeContext,
    is_known_browser_process_name, wildcard_match_ignore_case,
};
pub use shapes::{
    BuiltinGestureShapeSpec, CompiledNamedShapeTemplate, CustomGestureShape, NamedShapeMatchResult,
    builtin_gesture_shapes, builtin_shape_to_json, compile_named_shape_template,
    extract_shape_id_from_code, format_shape_gesture_code, is_shape_gesture_code,
    match_best_named_shape_template, normalize_raw_points_to_32, normalize_track_points_to_32,
    sanitize_custom_shape_id, split_gesture_code_prefix_and_bare,
};
pub use trail_bounds::{
    DisplayChangePlan, DisplayTopologyGeometry, LocalTrailBounds,
    compute_fullscreen_avoidance_span, compute_local_trail_bounds, grow_overlay_rect,
    overlay_can_reuse_surface, plan_gesture_display_topology_update,
};

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use serde_json::json;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};
    use t3k_system::power_policy::{
        PBT_APM_POWER_STATUS_CHANGE, PBT_APM_RESUME_SUSPEND, PBT_APM_SUSPEND,
    };

    use super::*;
    use crate::constants::SELF_REINJECT_MOUSE_EXTRA_INFO;

    #[test]
    fn scale_invariant_gesture_recognition_and_named_shape_matching() {
        // 1. 同一 D-R 手势在 100% DPI 与 200% DPI 放大 2 倍后均准确识别为 D-R
        for (dpi, step) in [(1.0, 60), (2.0, 120)] {
            let mut rec = GestureRecognizer::new(RecognizerConfig {
                min_segment_distance: 14,
                dpi_scale: dpi,
                ..RecognizerConfig::default()
            });
            for i in 0..=10 {
                rec.add_point(200, 200 + i * (step / 10));
            }
            for i in 1..=10 {
                rec.add_point(200 + i * (step / 10), 200 + step);
            }
            let res = rec.finalize().expect("D-R gesture should recognize");
            assert_eq!(res.code, "D-R");
        }

        // 2. 防误触死区：短抖动必须返回 None
        let mut tiny = GestureRecognizer::new(RecognizerConfig::default());
        tiny.add_point(100, 100);
        tiny.add_point(104, 103);
        assert!(tiny.finalize().is_none());

        // 3. 大尺寸宽矩形也能经单位框尺度/纵横比不变引擎命中 SHAPE:square
        let mut wide_box = Vec::new();
        for i in 0..=20 {
            wide_box.push(TrackPoint::new(100 + i * 30, 100));
        }
        for i in 1..=10 {
            wide_box.push(TrackPoint::new(700, 100 + i * 20));
        }
        for i in 1..=20 {
            wide_box.push(TrackPoint::new(700 - i * 30, 300));
        }
        for i in 1..=10 {
            wide_box.push(TrackPoint::new(100, 300 - i * 20));
        }
        let metrics = analyze_scale_invariant_box(&wide_box, 14, 1.0);
        assert!(metrics.is_valid_box);

        let sq_tpl = compile_named_shape_template("SHAPE:square", "square", &[]).unwrap();
        let hit = match_best_named_shape_template(&wide_box, &[sq_tpl], 72, 14, 1.0)
            .expect("wide box must match SHAPE:square");
        assert_eq!(hit.code, "SHAPE:square");
        assert!(hit.similarity_percent >= 80);

        // 4. 圆形模板匹配
        let circle_pts: Vec<TrackPoint> = (0..=48)
            .map(|i| {
                let ang = 2.0 * PI * (i as f64) / 48.0;
                TrackPoint::new(
                    (500.0 + 120.0 * ang.cos()).round() as i32,
                    (500.0 + 120.0 * ang.sin()).round() as i32,
                )
            })
            .collect();
        let cir_tpl = compile_named_shape_template("SHAPE:circle", "circle", &[]).unwrap();
        let cir_hit = match_best_named_shape_template(&circle_pts, &[cir_tpl], 72, 14, 1.0)
            .expect("circle stroke must match SHAPE:circle");
        assert_eq!(cir_hit.shape_id, "circle");
    }

    #[test]
    fn high_rate_1000hz_to_8000hz_pacer_and_reinject_guard_invariants() {
        // 10MHz QPC, 8000Hz 输入间隔 = 1250 ticks
        let mut pacer = GesturePacer::new(10_000_000);
        pacer.set_refresh_rate(240);
        pacer.begin_stroke(100_000);

        // 模拟 8000Hz 微移风暴（128 个微抖点），验证零堆分配步调合并
        let mut accepted = 0usize;
        for i in 0..128u64 {
            let pt = TrackPoint::new(300 + (i / 16) as i32, 300);
            if pacer.ingest_high_rate_point(pt, 100_000 + i * 1_250) {
                accepted += 1;
            }
        }
        assert!(accepted < 128);
        assert!(pacer.stats().coalesced_high_rate_samples > 0);

        // 首帧 0ms 即刻呈现，下一帧在 1/240s 后呈现
        assert!(pacer.evaluate_frame_present(100_000));
        assert!(!pacer.evaluate_frame_present(100_000 + 10_000));
        assert!(pacer.evaluate_frame_present(100_000 + pacer.frame_period_ticks()));

        // 防重放自环守卫签名与 #331 连续失败 2 次熔断
        assert!(is_self_reinject_extra_info(SELF_REINJECT_MOUSE_EXTRA_INFO));
        assert!(!is_self_reinject_extra_info(0));

        let guard = ReinjectFailureGuard::new();
        let f1 = guard.record_failure(MouseEventType::RightDown, 1_000);
        assert!(!f1.tripped_now);
        let f2 = guard.record_failure(MouseEventType::RightDown, 5_000);
        assert!(f2.tripped_now && f2.should_notify_toast);
        assert!(guard.is_button_tripped(MouseEventType::RightDown));
    }

    #[test]
    fn issue_524_power_resume_flushes_only_when_residual_trigger_state_exists() {
        let mut state = GesturePowerIsolationState::default();
        let mut flush_count = 0usize;

        // 电池遥测广播：绝对不刷清
        let tel = state.on_power_broadcast(PBT_APM_POWER_STATUS_CHANGE, || flush_count += 1);
        assert!(!tel.handled && !tel.emergency_flushed);
        assert_eq!(flush_count, 0);

        // 唤醒但无残留触发态：绝不切断修饰键
        let clean_resume = state.on_power_broadcast(PBT_APM_RESUME_SUSPEND, || flush_count += 1);
        assert!(clean_resume.handled && !clean_resume.emergency_flushed);
        assert_eq!(flush_count, 0);

        // 唤醒且存在残留钩子触发态：必须刷清并重置状态
        state.has_pending_hook_trigger = true;
        let dirty_resume = state.on_power_broadcast(PBT_APM_RESUME_SUSPEND, || flush_count += 1);
        assert!(dirty_resume.handled && dirty_resume.emergency_flushed);
        assert!(!state.has_residual_trigger_state());
        assert_eq!(flush_count, 1);

        // 休眠：无条件刷清
        let susp = state.on_power_broadcast(PBT_APM_SUSPEND, || flush_count += 1);
        assert!(susp.handled && susp.emergency_flushed);
        assert_eq!(flush_count, 2);
    }

    #[test]
    fn hot_corner_negative_multimonitor_geometry_and_shared_edge_blocking() {
        let left_mon = MonitorRectInfo {
            id: "DISPLAY2".to_string(),
            device_name: r"\\.\DISPLAY2".to_string(),
            display_name: "Left 2K".to_string(),
            index: 2,
            is_primary: false,
            rc_monitor: ScreenRect::new(-2560, 0, 0, 1440),
            dpi_scale: 1.5,
        };
        let primary_mon = MonitorRectInfo {
            id: "DISPLAY1".to_string(),
            device_name: r"\\.\DISPLAY1".to_string(),
            display_name: "Primary 4K".to_string(),
            index: 1,
            is_primary: true,
            rc_monitor: ScreenRect::new(0, 0, 3840, 2160),
            dpi_scale: 2.0,
        };
        let monitors = vec![left_mon.clone(), primary_mon.clone()];
        let params = HotZoneGeometryParams::default();

        // 左侧负坐标副屏左上角（外角）必须命中且不是共享边
        let outer_corner = TrackPoint::new(-2560, 0);
        let zone = detect_hot_zone_in_monitor(outer_corner, &left_mon, HotZone::None, &params);
        assert_eq!(zone, HotZone::TopLeft);
        assert!(!is_shared_monitor_boundary(
            outer_corner,
            zone,
            &left_mon,
            &monitors
        ));

        // 左侧副屏右上角 (-1, 0) 紧邻主屏 (0, 0)，属于多屏拼接共享内角 -> 必须屏蔽防误触！
        let shared_corner = TrackPoint::new(-1, 0);
        let shared_zone =
            detect_hot_zone_in_monitor(shared_corner, &left_mon, HotZone::None, &params);
        assert_eq!(shared_zone, HotZone::TopRight);
        assert!(is_shared_monitor_boundary(
            shared_corner,
            shared_zone,
            &left_mon,
            &monitors
        ));

        // 微光提示盒必须远小于显示器尺寸（防 Focus Assist）
        let ind = compute_zone_indicator_rect(&left_mon, HotZone::TopLeft, &params);
        assert!(ind.is_valid() && ind.width() < 64 && ind.height() < 64);
    }

    #[test]
    fn local_trail_bounds_never_exceed_virtual_screen_or_trigger_fullscreen_focus_assist() {
        let vscreen = ScreenRect::new(-1920, 0, 1920, 1080);
        let monitors = [
            ScreenRect::new(-1920, 0, 0, 1080),
            ScreenRect::new(0, 0, 1920, 1080),
        ];

        // 1. 局部短手势仅产生极小局部包围盒，绝非虚拟全屏窗
        let local = compute_local_trail_bounds(
            &[TrackPoint::new(-500, 300), TrackPoint::new(-400, 380)],
            vscreen,
            &monitors,
            1.5,
            24.0,
        )
        .unwrap();
        assert!(local.rect.left >= vscreen.left && local.rect.right <= vscreen.right);
        assert!(local.rect.top >= vscreen.top && local.rect.bottom <= vscreen.bottom);
        assert!(local.rect.width() < 300 && local.rect.height() < 300);

        // 2. 即使轨迹拉满整个副屏边界，也必须退让 >= 1px 杜绝触发专注助手
        let full_mon_pts = [TrackPoint::new(-1920, 0), TrackPoint::new(-1, 1079)];
        let safe = compute_local_trail_bounds(&full_mon_pts, vscreen, &monitors, 1.0, 24.0).unwrap();
        assert!(safe.rect.left >= vscreen.left && safe.rect.right <= vscreen.right);
        assert!(safe.rect.top >= vscreen.top && safe.rect.bottom <= vscreen.bottom);
        assert_ne!(safe.rect, monitors[0]);
        assert_ne!(safe.rect, vscreen);
    }

    #[test]
    fn scope_rule_double_click_and_module_rpc_wiring() {
        let se = ScopeRuleEngine::new();
        se.add_rule(ScopeRule {
            id: "disable_blender".to_string(),
            process_name: "blender.exe".to_string(),
            effect: RuleEffect::Disable,
            enabled: true,
            ..ScopeRule::default()
        });
        assert_eq!(
            se.evaluate(&WindowScopeContext {
                process_name: "blender.exe".to_string(),
                ..WindowScopeContext::default()
            }),
            None
        );
        assert_eq!(
            se.evaluate(&WindowScopeContext {
                process_name: "msedge.exe".to_string(),
                ..WindowScopeContext::default()
            }),
            Some("browser".to_string())
        );

        // 空白处双击防三连击与跨 PID 任务栏防护
        let mut dbl = EmptySpaceDoubleClickMatcher::new();
        let th = DoubleClickThreshold::default();
        assert!(!dbl.on_left_down(TrackPoint::new(100, 100), 1000, 0, th));
        dbl.on_left_up(TrackPoint::new(100, 100), th);
        assert!(dbl.on_left_down(TrackPoint::new(102, 101), 1200, 0, th));
        dbl.on_left_up(TrackPoint::new(102, 101), th);
        assert!(!dbl.on_left_down(TrackPoint::new(102, 101), 1350, 0, th));
        assert!(!is_taskbar_candidate_window_chain(
            "TrafficMonitorWnd",
            &["Shell_TrayWnd"],
            9999,
            1000
        ));

        // RPC 路由完整注册验证
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(GestureFeatureModule::new())).unwrap();
        let methods = reg.router().methods();
        assert!(methods.contains(&"gesture.testRecognize"));
        assert!(methods.contains(&"hotcorner.getSettings"));
        assert!(methods.contains(&"hotcorner.updateSettings"));

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "hotcorner.getSettings".to_string(),
            trace_id: "hc-1".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(resp.data.unwrap()["schemaInitialized"], json!(true));
    }

    #[test]
    fn dpi_200_percent_and_100_percent_produce_identical_gesture_tokens() {
        // 100% DPI 下右滑 120px 与 200% DPI 下右滑 240px 经尺度不变归一化后识别结果完全等价
        let mut r100 = GestureRecognizer::new(RecognizerConfig {
            dpi_scale: 1.0,
            ..RecognizerConfig::default()
        });
        for i in 0..=12 {
            r100.add_point(100 + i * 10, 200);
        }
        let mut r200 = GestureRecognizer::new(RecognizerConfig {
            dpi_scale: 2.0,
            ..RecognizerConfig::default()
        });
        for i in 0..=12 {
            r200.add_point(200 + i * 20, 400);
        }

        assert_eq!(r100.finalize().unwrap().code, "R");
        assert_eq!(r200.finalize().unwrap().code, "R");

        // 低于 200% DPI 物理死区阈值的微小抖动（如 16px 在 200% DPI 仅等效 8dp）不得误触发
        let mut jitter = GestureRecognizer::new(RecognizerConfig {
            dpi_scale: 2.0,
            ..RecognizerConfig::default()
        });
        jitter.add_point(500, 500);
        jitter.add_point(516, 504);
        assert!(jitter.finalize().is_none());
    }
}
