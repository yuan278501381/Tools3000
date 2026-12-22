use super::*;

#[test]
fn shutdown_flag_resets_cleanly_when_runtime_stopped() {
    RUNTIME_STARTED.store(false, Ordering::Release);
    RUNTIME_SHUTTING_DOWN.store(true, Ordering::Release);
    assert!(try_reset_shutdown_flag_when_stopped());
    assert!(!RUNTIME_SHUTTING_DOWN.load(Ordering::Acquire));
}

#[test]
fn list_density_normalization_cycling_and_page_steps() {
    assert_eq!(normalize_list_density(""), "comfortable");
    assert_eq!(normalize_list_density("comfortable"), "comfortable");
    assert_eq!(normalize_list_density("  STANDARD "), "standard");
    assert_eq!(normalize_list_density("Compact"), "compact");
    assert_eq!(normalize_list_density("invalid"), "comfortable");

    assert_eq!(next_list_density("comfortable"), "standard");
    assert_eq!(next_list_density("standard"), "compact");
    assert_eq!(next_list_density("compact"), "comfortable");
    assert_eq!(next_list_density("unknown"), "standard");

    assert_eq!(page_step_for_density("comfortable"), 5);
    assert_eq!(page_step_for_density("standard"), 8);
    assert_eq!(page_step_for_density("compact"), 14);
    assert_eq!(page_step_for_density("unknown"), 5);
}

#[test]
fn ui_scale_clamping_and_protocol_deserialization_enforce_ssot_bounds() {
    assert!((clamp_ui_scale(1.0) - 1.0).abs() < 1e-6);
    assert!((clamp_ui_scale(1.12) - 1.12).abs() < 1e-6);
    assert!((clamp_ui_scale(0.50) - 0.85).abs() < 1e-6);
    assert!((clamp_ui_scale(2.50) - 1.50).abs() < 1e-6);
    assert!((clamp_ui_scale(0.0) - 1.0).abs() < 1e-6);
    assert!((clamp_ui_scale(-1.0) - 1.0).abs() < 1e-6);
    assert!((clamp_ui_scale(f32::NAN) - 1.0).abs() < 1e-6);
    assert!((clamp_ui_scale(f32::INFINITY) - 1.0).abs() < 1e-6);

    let show: ShowPayload = serde_json::from_str(r#"{"dpi":144,"uiScale":1.12}"#).expect("show");
    assert_eq!(show.ui_scale, Some(1.12));
    let show_default: ShowPayload = serde_json::from_str(r#"{"dpi":96}"#).expect("show default");
    assert_eq!(show_default.ui_scale, None);

    let app: AppearancePayload = serde_json::from_str(r#"{"dark":true,"uiScale":1.25}"#).expect("app");
    assert_eq!(app.ui_scale, Some(1.25));
}

#[test]
fn single_line_preview_collapses_newlines_and_redundant_whitespace() {
    assert_eq!(
        collapse_preview_single_line("  first line\r\n\tsecond   line\nthird  "),
        "first line second line third"
    );
    assert_eq!(collapse_preview_single_line("   \r\n\t "), "");
    assert_eq!(collapse_preview_single_line("中文\n换行\t测试"), "中文 换行 测试");
}

#[test]
fn assign_group_modes_resolve_single_batch_and_context_row_safely() {
    let model = ClipboardListModel::new(None);
    {
        let mut inner = model.inner.borrow_mut();
        inner.items = vec![
            ClipboardItemDto { id: 101, ..Default::default() },
            ClipboardItemDto { id: 202, ..Default::default() },
            ClipboardItemDto { id: 303, ..Default::default() },
        ];
        inner.selection.active_index = 1;
        inner.selection.selected_ids = vec![303, 101];
    }
    let inner = model.inner.borrow();
    // mode 1: 详情区单条归组 -> 当前激活行
    assert_eq!(resolve_assign_group_item_ids(&inner, 1, 2), vec![202]);
    // mode 2: 批量多选归组 -> 严格勾选集合
    assert_eq!(resolve_assign_group_item_ids(&inner, 2, 0), vec![303, 101]);
    // mode 3: 卡片右键菜单归组 -> 指定右键行（#119 回归防线）
    assert_eq!(resolve_assign_group_item_ids(&inner, 3, 2), vec![303]);
    assert_eq!(resolve_assign_group_item_ids(&inner, 3, -1), Vec::<u64>::new());
    assert_eq!(resolve_assign_group_item_ids(&inner, 3, 99), Vec::<u64>::new());
}

#[test]
fn resolve_effective_plain_text_never_downgrades_image_items_to_placeholder_text() {
    // Issue #184 回归：开启默认纯文本粘贴时，图片条目绝不得退化为 "Image WxH" 占位文字
    assert!(!resolve_effective_plain_text("image", None, true));
    assert!(!resolve_effective_plain_text("image", Some(true), true));
    assert!(!resolve_effective_plain_text("image", Some(false), false));
    // 文件条目默认保持粘贴文件，仅显式纯文本覆写才贴路径
    assert!(!resolve_effective_plain_text("files", None, true));
    assert!(resolve_effective_plain_text("files", Some(true), true));
    // 文本/富文本条目继续尊重默认纯文本设置
    assert!(resolve_effective_plain_text("text", None, true));
    assert!(!resolve_effective_plain_text("text", None, false));
    assert!(resolve_effective_plain_text("text", Some(true), false));
}

#[test]
fn run_ui_callback_guarded_contains_panic_without_terminating_thread() {
    let mut entered = false;
    run_ui_callback_guarded(|| {
        entered = true;
        panic!("simulated unexpected callback panic");
    });
    assert!(entered);
}

fn make_test_group(id: &str, name: &str) -> GroupDto {
    GroupDto {
        id: id.to_string(),
        name: name.to_string(),
        count: 3,
        created_at: 0,
    }
}

#[test]
fn resolve_next_group_id_handles_empty_single_multi_wrap_and_invalid_id_fallback() {
    // 1. 空分组与零步进均静默无操作
    let empty: Vec<GroupDto> = Vec::new();
    assert_eq!(resolve_next_group_id(&empty, "", 1), None);
    assert_eq!(resolve_next_group_id(&empty, "", -1), None);
    assert_eq!(resolve_next_group_id(&empty, "stale", 1), None);

    // 2. 单分组 ["", "g1"] 正反向首尾循环
    let single = vec![make_test_group("g1", "Work")];
    assert_eq!(resolve_next_group_id(&single, "", 0), None);
    assert_eq!(resolve_next_group_id(&single, "", 1).as_deref(), Some("g1"));
    assert_eq!(resolve_next_group_id(&single, "g1", 1).as_deref(), Some(""));
    assert_eq!(resolve_next_group_id(&single, "", -1).as_deref(), Some("g1"));
    assert_eq!(resolve_next_group_id(&single, "g1", -1).as_deref(), Some(""));

    // 3. 多分组 ["", "g1", "g2", "g3"] 完整正反向 wrap-around
    let multi = vec![
        make_test_group("g1", "Work"),
        make_test_group("g2", "Code"),
        make_test_group("g3", "Snippets"),
    ];
    assert_eq!(resolve_group_slot_index(&multi, ""), 0);
    assert_eq!(resolve_group_slot_index(&multi, "g1"), 1);
    assert_eq!(resolve_group_slot_index(&multi, "g3"), 3);
    assert_eq!(resolve_group_slot_index(&multi, "deleted-ghost"), 0);

    let mut cur = String::new();
    let expected_fwd = ["g1", "g2", "g3", ""];
    for expected in expected_fwd {
        cur = resolve_next_group_id(&multi, &cur, 1).expect("next group");
        assert_eq!(cur, expected);
    }
    let expected_bwd = ["g3", "g2", "g1", ""];
    for expected in expected_bwd {
        cur = resolve_next_group_id(&multi, &cur, -1).expect("prev group");
        assert_eq!(cur, expected);
    }

    // 4. 非法当前分组 ID 回退至基准槽位 0 再步进，永不落空
    assert_eq!(resolve_next_group_id(&multi, "non-existent", 1).as_deref(), Some("g1"));
    assert_eq!(resolve_next_group_id(&multi, "non-existent", -1).as_deref(), Some("g3"));
}

#[test]
fn group_bar_visibility_respects_zero_height_when_empty_and_shows_when_groups_exist() {
    // 尚无分组、非新建且未处于分组内 -> 简洁/常规模式均隐藏，0 额外高度
    assert!(!should_show_group_bar(0, false, ""));
    assert!(!should_show_group_bar(0, false, "   "));
    // 已有 >=1 个分组、或正在新建、或处于某分组内 -> 始终展示分组条（包含简洁模式）
    assert!(should_show_group_bar(1, false, ""));
    assert!(should_show_group_bar(0, true, ""));
    assert!(should_show_group_bar(0, false, "g1"));
}

#[test]
fn group_switch_keyboard_focus_isolation_protects_typing_and_search_cursor() {
    // 编辑态（正文编辑/新建/重命名）屏蔽一切裸方向与组合键
    assert!(!should_trigger_group_switch_key(true, true, false, true, false));
    assert!(!should_trigger_group_switch_key(true, true, false, true, true));
    assert!(!should_trigger_group_switch_key(true, true, true, false, true));

    // 无分组时屏蔽一切切换
    assert!(!should_trigger_group_switch_key(false, false, false, true, false));
    assert!(!should_trigger_group_switch_key(false, false, false, true, true));

    // 搜索框未聚焦 -> 裸方向键与组合键全部放行
    assert!(should_trigger_group_switch_key(false, true, false, false, false));
    assert!(should_trigger_group_switch_key(false, true, false, true, false));

    // 搜索框聚焦但为空（刚呼出即按左右键）-> 裸方向键与组合键全部放行
    assert!(should_trigger_group_switch_key(false, true, true, true, false));
    assert!(should_trigger_group_switch_key(false, true, true, true, true));

    // 搜索框聚焦且已有关键词 -> 裸方向键严格透传移动光标，Ctrl/Alt 组合键与摇杆手势随时无缝切组
    assert!(!should_trigger_group_switch_key(false, true, true, false, false));
    assert!(should_trigger_group_switch_key(false, true, true, false, true));
}

#[test]
fn group_wheel_accumulator_steps_cleanly_for_mouse_wheel_and_touchpad() {
    let mut acc = GroupWheelAccumulator::default();
    let t0 = Instant::now();

    // 无效/零输入忽略
    assert_eq!(acc.consume_delta(0.0, t0), None);
    assert_eq!(acc.consume_delta(f32::NAN, t0), None);
    assert_eq!(acc.consume_delta(f32::INFINITY, t0), None);

    // 普通机械鼠标单格滚轮：上滚(+60px)->上一组(-1)，下滚(-60px)->下一组(+1)
    assert_eq!(acc.consume_delta(60.0, t0), Some(-1));
    assert_eq!(acc.consume_delta(-60.0, t0), Some(1));

    // 精密触控板平滑累加至阈值才切一次并清零
    assert_eq!(acc.consume_delta(-6.0, t0), None);
    assert_eq!(acc.consume_delta(-6.0, t0 + Duration::from_millis(20)), None);
    assert_eq!(acc.consume_delta(-7.0, t0 + Duration::from_millis(40)), Some(1));
    assert_eq!(acc.consume_delta(-5.0, t0 + Duration::from_millis(60)), None);

    // 换向立刻清空反向残留
    assert_eq!(acc.consume_delta(10.0, t0 + Duration::from_millis(80)), None);
    assert_eq!(acc.consume_delta(10.0, t0 + Duration::from_millis(100)), Some(-1));

    // 超时(>320ms)自动归零不把旧残留带到下次操作
    assert_eq!(acc.consume_delta(12.0, t0 + Duration::from_millis(200)), None);
    assert_eq!(acc.consume_delta(10.0, t0 + Duration::from_millis(700)), None);
    assert_eq!(acc.consume_delta(10.0, t0 + Duration::from_millis(720)), Some(-1));
}

#[test]
fn no_reentrant_clone_window_call_inside_with_state_blocks() {
    // 防回退守卫 (#119)：禁止任何生产代码在 with_state(...) 可变借用 UI_STATE 期间再调用 clone_window()
    let src = include_str!("ui_runtime.rs");
    let prod_src = src.split("#[cfg(test)]").next().unwrap_or(src);
    let lines: Vec<&str> = prod_src.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if !line.contains("with_state(") || line.trim_start().starts_with("//") {
            continue;
        }
        let mut depth: i32 = 0;
        let mut started = false;
        for scan in &lines[idx..] {
            let code = scan.split("//").next().unwrap_or(scan);
            if started && code.contains("clone_window(") {
                panic!(
                    "Detected forbidden re-entrant clone_window() inside with_state() starting at line {}",
                    idx + 1
                );
            }
            for ch in code.chars() {
                if ch == '(' {
                    depth += 1;
                    started = true;
                } else if ch == ')' {
                    depth -= 1;
                }
            }
            if started && depth <= 0 {
                break;
            }
        }
    }
}

#[test]
fn paste_action_two_phase_fast_hide_emits_paste_before_heavy_cleanup_and_attaches_was_focused() {
    // 1. 校验 wasFocused 字段准确附加，供 C++ 宿主区分「纯无焦点 15ms 快车道」与「失焦恢复 65ms Chromium 回稳」
    let mut payload = json!({"action": "pasteItem", "id": 42, "autoPaste": true, "hideAfter": true});
    attach_was_focused_flag(&mut payload, true);
    assert_eq!(payload["wasFocused"], json!(true));
    attach_was_focused_flag(&mut payload, false);
    assert_eq!(payload["wasFocused"], json!(false));

    // 2. 源码级时序不变量防回退：dispatch_host_paste_action 在 hide_after=true 分支中，
    //    必须先持 ScopedLocalHideGuard -> 0.1ms hide_hwnd_fast_release_foreground -> 立刻 emit_host_action，
    //    最后才执行重型 finish_local_hide_cleanup（win.hide + force_hide_hwnd），绝不可先跑重型隐藏拖延 pasteItem 或抢发 windowDeactivated！
    let src = include_str!("ui_runtime.rs");
    let prod_src = src.split("#[cfg(test)]").next().unwrap_or(src);
    let fn_start = prod_src
        .find("fn dispatch_host_paste_action(")
        .expect("dispatch_host_paste_action missing");
    let fn_body = &prod_src[fn_start..fn_start + 1200.min(prod_src.len() - fn_start)];
    let guard_pos = fn_body
        .find("ScopedLocalHideGuard::enter()")
        .expect("ScopedLocalHideGuard::enter missing in dispatch_host_paste_action");
    let fast_hide_pos = fn_body
        .find("hide_hwnd_fast_release_foreground")
        .expect("hide_hwnd_fast_release_foreground missing in dispatch_host_paste_action");
    let emit_pos = fn_body
        .find("emit_host_action(action);")
        .expect("emit_host_action missing in dispatch_host_paste_action");
    let cleanup_pos = fn_body
        .find("finish_local_hide_cleanup(&w);")
        .expect("finish_local_hide_cleanup missing in dispatch_host_paste_action");
    assert!(
        guard_pos < fast_hide_pos && fast_hide_pos < emit_pos && emit_pos < cleanup_pos,
        "two-phase paste hide order broken: guard={}, fast_hide={}, emit={}, cleanup={}",
        guard_pos,
        fast_hide_pos,
        emit_pos,
        cleanup_pos
    );
}

#[test]
fn detail_pane_bottom_action_bar_prevents_four_button_truncation_and_wires_icon_only_fallback() {
    let detail_src = include_str!("../ui/detail_pane.slint");
    let comp_src = include_str!("../ui/components.slint");
    let root_src = include_str!("../ui/clipboard.slint");

    // 1. 禁止未按 ui-scale 缩放的 340px 阈值把 4 枚按钮硬塞同一行导致 "贴图 ... / 取消..." 截断
    assert!(
        !detail_src.contains("root.width >= 340px") && !detail_src.contains("root.width < 340px"),
        "detail_pane.slint must not use unscaled 340px threshold to cram 4 action buttons onto one row"
    );
    assert!(
        detail_src.contains("property <float> norm-inner-w:")
            && detail_src.contains("property <bool> merge-four-text-actions:")
            && detail_src.contains("self.norm-inner-w >= 480.0")
            && detail_src.contains("property <bool> ultra-narrow-actions: self.norm-inner-w < 205.0;"),
        "detail_pane.slint must use ui-scale-normalized breakpoints with >=480px 4-button merge and <205px icon-only fallback"
    );

    // 2. ActionButton 支持 icon-only、compact-pad 与 tooltip-above，并由 clipboard.slint 接管悬浮提示
    assert!(
        comp_src.contains("in property <bool> icon-only: false;")
            && comp_src.contains("in property <bool> compact-pad: false;")
            && comp_src.contains("in property <bool> tooltip-above: false;")
            && comp_src.contains("callback hover-tooltip(string, length, length);"),
        "ActionButton must expose icon-only, compact-pad, tooltip-above, and hover-tooltip"
    );
    assert!(
        detail_src.contains("callback hover-tooltip(string, length, length);")
            && detail_src.contains("icon-source: LucideIcons.plus;"),
        "ClipDetailPane must forward hover-tooltip and use pure vector LucideIcons.plus for Add-to-Queue"
    );
    let detail_inst = root_src
        .find("detail-pane := ClipDetailPane")
        .expect("detail-pane instantiation missing in clipboard.slint");
    let footer_marker = root_src[detail_inst..]
        .find("7. 底栏快捷键提示")
        .map(|off| detail_inst + off)
        .unwrap_or(root_src.len());
    let detail_block = &root_src[detail_inst..footer_marker];
    assert!(
        detail_block.contains("hover-tooltip(t, tx, ty) =>"),
        "clipboard.slint must wire detail-pane hover-tooltip into global tooltip state"
    );
}
