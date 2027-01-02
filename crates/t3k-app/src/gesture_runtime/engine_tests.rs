use super::*;

fn mk_ev(ty: MouseEventType, x: i32, y: i32, ts: u64, suppressed: bool) -> DispatchedMouseEvent {
    DispatchedMouseEvent {
        event_type: ty,
        position: TrackPoint::new(x, y),
        timestamp_ms: ts,
        down_was_suppressed: suppressed,
        has_left_hold_truth: true,
        left_hold_truth: false,
        foreground_hwnd: 0,
        modifiers: 0,
        edge_zone: ScreenEdgeZone::None,
    }
}

#[test]
fn short_right_click_triggers_reinject_without_flashing_trail() {
    let shared = Arc::new(GestureSharedState::new());
    let filter = Arc::new(GestureHookFilter::new());
    let mut engine = GestureEngineState::new(shared, filter);
    let mut out = Vec::new();

    engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::Move, 403, 402, 15, false), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 403, 402, 20, true), &mut out);

    // 绝不闪出 TrailBegin，且精确输出 ReinjectClick(RightDown)
    assert!(!out.iter().any(|e| matches!(e, EngineEffect::TrailBegin { .. })));
    assert!(out.iter().any(|e| matches!(
        e,
        EngineEffect::ReinjectClick {
            trigger: MouseEventType::RightDown
        }
    )));
}

#[test]
fn right_drag_down_right_executes_close_tab_and_fades_trail() {
    let shared = Arc::new(GestureSharedState::new());
    let filter = Arc::new(GestureHookFilter::new());
    let mut engine = GestureEngineState::new(shared, filter);
    let mut out = Vec::new();

    engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
    for i in 1..=10 {
        engine.on_mouse_event(
            mk_ev(MouseEventType::Move, 400, 400 + i * 12, 10 + i as u64 * 4, false),
            &mut out,
        );
    }
    for i in 1..=10 {
        engine.on_mouse_event(
            mk_ev(MouseEventType::Move, 400 + i * 12, 520, 60 + i as u64 * 4, false),
            &mut out,
        );
    }
    engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 520, 520, 120, true), &mut out);

    assert!(out.iter().any(|e| matches!(e, EngineEffect::TrailBegin { .. })));
    assert!(out.iter().any(|e| matches!(e, EngineEffect::TrailEnd { recognized: true, .. })));
    assert!(out.iter().any(|e| matches!(
        e,
        EngineEffect::ExecuteAction { action, .. }
        if action.action_type == ActionType::SendKeys
            && action.key_stroke == t3k_gesture::KeyStroke::parse_str("Ctrl+W")
    )));
    assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));
}

#[test]
fn right_left_rocker_executes_navigate_back_and_suppresses_right_click() {
    let shared = Arc::new(GestureSharedState::new());
    let filter = Arc::new(GestureHookFilter::new());
    let mut engine = GestureEngineState::new(shared, filter);
    let mut out = Vec::new();

    engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 10, true), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::LeftDown, 500, 500, 20, true), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::LeftUp, 500, 500, 30, true), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 40, true), &mut out);

    assert!(out.iter().any(|e| matches!(
        e,
        EngineEffect::ExecuteAction { action, .. }
        if action.action_type == ActionType::SendKeys
            && action.key_stroke == t3k_gesture::KeyStroke::parse_str("Alt+Left")
    )));
    assert!(
        out.iter().any(|e| matches!(
            e,
            EngineEffect::TrailBegin { points, hud_label, recognized, .. }
            if points.is_empty() && !hud_label.is_empty() && *recognized
        )),
        "摇杆手势必须走统一手势动作提示通道 (TrailBegin -> TrailEnd)，共享 hudPosition 与卡片样式"
    );
    assert!(
        out.iter().any(|e| matches!(
            e,
            EngineEffect::TrailEnd { hud_label, recognized, cancelled, .. }
            if !hud_label.is_empty() && *recognized && !*cancelled
        )),
        "摇杆手势执行成功后必须产出成对 TrailEnd 动作提示卡"
    );
    assert!(
        !out.iter().any(|e| matches!(e, EngineEffect::TrailCancel { .. })),
        "摇杆执行后松开右键严禁发出 TrailCancel 误杀刚弹出的提示卡"
    );
    assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));

    // 验证设置页开关矩阵：
    // 1) showTrail=false, showActionHint=true, hudPosition="cursor" -> 摇杆继续按用户 cursor 位置弹提示卡
    let shared2 = Arc::new(GestureSharedState::new());
    shared2.load_from_config_json(&serde_json::json!({
        "enabled": true,
        "enableRockerGestures": true,
        "showTrail": false,
        "showActionHint": true,
        "trailFadeEnabled": false,
        "hudPosition": "cursor"
    }));
    let filter2 = Arc::new(GestureHookFilter::new());
    let mut engine2 = GestureEngineState::new(Arc::clone(&shared2), Arc::clone(&filter2));
    let mut out2 = Vec::new();
    engine2.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 10, true), &mut out2);
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftDown, 500, 500, 20, true), &mut out2);
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftUp, 500, 500, 30, true), &mut out2);
    // 连续第二次摇杆必须单调递增 epoch
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftDown, 500, 500, 50, true), &mut out2);
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftUp, 500, 500, 60, true), &mut out2);
    engine2.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 70, true), &mut out2);
    let begin_epochs: Vec<u64> = out2
        .iter()
        .filter_map(|e| match e {
            EngineEffect::TrailBegin {
                epoch,
                hud_position,
                show_trail,
                show_action_hint,
                fade_enabled,
                ..
            } => {
                assert_eq!(hud_position, "cursor");
                assert!(!*show_trail);
                assert!(*show_action_hint);
                assert!(!*fade_enabled);
                Some(*epoch)
            }
            _ => None,
        })
        .collect();
    assert_eq!(begin_epochs.len(), 2, "连续两次摇杆均须发出统一提示卡");
    assert!(begin_epochs[1] > begin_epochs[0], "连续摇杆代际必须单调递增防被吞");

    // 2) showActionHint=false -> 摇杆完全静默执行，0 弹窗
    shared2.load_from_config_json(&serde_json::json!({
        "enabled": true,
        "enableRockerGestures": true,
        "showTrail": true,
        "showActionHint": false
    }));
    let mut out3 = Vec::new();
    engine2.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 110, true), &mut out3);
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftDown, 500, 500, 120, true), &mut out3);
    engine2.on_mouse_event(mk_ev(MouseEventType::LeftUp, 500, 500, 130, true), &mut out3);
    engine2.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 140, true), &mut out3);
    assert!(
        !out3.iter().any(|e| matches!(e, EngineEffect::TrailBegin { .. } | EngineEffect::TrailEnd { .. })),
        "关闭显示手势动作提示文字后，摇杆必须静默执行 0 弹窗"
    );
}

#[test]
fn app_disabled_blocks_fallback_and_1000hz_points_batch_without_loss() {
    let shared = Arc::new(GestureSharedState::new());
    // 在自定义 Profile 中显式禁用 D-R（即使 default 启用了关闭标签页，也严禁穿透到全局或相似曲线兜底）
    shared.load_from_config_json(&serde_json::json!({
        "enabled": true,
        "shapeMatchThreshold": 75,
        "profiles": [
            {
                "name": "blocked_app",
                "mappings": [
                    {
                        "id": "D-R",
                        "enabled": false,
                        "gestureCode": "D-R",
                        "action": { "type": 0, "keyStroke": "Ctrl+W", "name": "关闭标签页" }
                    }
                ]
            }
        ]
    }));
    let filter = Arc::new(GestureHookFilter::new());
    let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
    let mut out = Vec::new();

    engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
    engine.apply_async_context(
        AsyncContextResult {
            epoch: engine.current_context_epoch(),
            disabled: false,
            target_hwnd: 0,
            profile_name: Some("blocked_app".to_string()),
        },
        &mut out,
    );
    // 1000Hz 高频输入（1ms 间隔、每毫秒步进 2px，完整模拟真实 1000Hz 鼠标在 8ms/6px 节流窗内的微距移动）
    for i in 1..=60 {
        engine.on_mouse_event(
            mk_ev(MouseEventType::Move, 400, 400 + i * 2, 10 + i as u64, false),
            &mut out,
        );
    }
    for i in 1..=60 {
        engine.on_mouse_event(
            mk_ev(MouseEventType::Move, 400 + i * 2, 520, 70 + i as u64, false),
            &mut out,
        );
    }
    // 验证 8ms/6px 节流窗内中间采样点被攒批保留（单批点云 >= 2）而非丢弃
    let max_batch_len = out
        .iter()
        .filter_map(|e| match e {
            EngineEffect::TrailPoint { points, .. } => Some(points.len()),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_batch_len >= 2,
        "1000Hz 高频采样必须攒批发送而非丢弃中间点，实际 max_batch_len={max_batch_len}"
    );

    engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 520, 520, 140, true), &mut out);
    assert!(
        !out.iter().any(|e| matches!(e, EngineEffect::ExecuteAction { .. })),
        "应用级显式禁用 D-R 后绝不可穿透全局或相似轨迹兜底误执行"
    );
}

#[test]
fn screen_record_captures_wheel_with_metadata_and_suppresses_right_release() {
    let shared = Arc::new(GestureSharedState::new());
    shared.set_screen_recording(true);
    let filter = Arc::new(GestureHookFilter::new());
    let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
    engine.mark_screen_record_started();
    let mut out = Vec::new();

    engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 10, true), &mut out);
    engine.on_mouse_event(mk_ev(MouseEventType::WheelUp, 500, 500, 20, true), &mut out);

    assert!(!shared.settings_snapshot().screen_recording, "捕获后必须自动退出录制态");
    assert!(out.iter().any(|e| matches!(
        e,
        EngineEffect::ScreenRecordCaptured { is_wheel: true, trigger_button, code, .. }
        if trigger_button == "right" && code.contains("WheelUp")
    )));
    assert!(out.iter().any(|e| matches!(e, EngineEffect::FinishScreenRecordBanner { .. })));
    assert!(!out.iter().any(|e| matches!(e, EngineEffect::ExecuteAction { .. })));

    // 松开右键必须被 suppress_release 吞掉，严禁回放右键菜单
    out.clear();
    engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 35, true), &mut out);
    assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));
}
