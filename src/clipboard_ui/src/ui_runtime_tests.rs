use super::*;
use crate::protocol::{next_list_density, normalize_density_category};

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
fn resolve_effective_list_density_respects_global_and_per_category_modes_issue_450() {
    // 1. 合法分类白名单与非法键拦截
    for cat in ["all", "pinned", "text", "image", "files", "color"] {
        assert_eq!(normalize_density_category(cat), Some(cat));
    }
    assert_eq!(normalize_density_category("  IMAGE "), Some("image"));
    assert_eq!(normalize_density_category("Text"), Some("text"));
    assert_eq!(normalize_density_category(""), None);
    assert_eq!(normalize_density_category("trash"), None);
    assert_eq!(normalize_density_category("audio"), None);

    // 2. 清洗分类覆盖表：剔除非法键并规范化非法密度值
    let mut dirty_map = HashMap::new();
    dirty_map.insert(" Image ".to_string(), "COMFORTABLE".to_string());
    dirty_map.insert("text".to_string(), "Compact".to_string());
    dirty_map.insert("files".to_string(), "bogus_density".to_string());
    dirty_map.insert("invalid_tab".to_string(), "compact".to_string());
    let sanitized = sanitize_density_by_category(&dirty_map);
    assert_eq!(sanitized.len(), 3);
    assert_eq!(sanitized.get("image").map(String::as_str), Some("comfortable"));
    assert_eq!(sanitized.get("text").map(String::as_str), Some("compact"));
    assert_eq!(sanitized.get("files").map(String::as_str), Some("comfortable"));
    assert!(!sanitized.contains_key("invalid_tab"));

    // 3. 关闭 remember_density_per_category：即使覆盖表有数据也统一走全局 list_density
    let mut settings = SettingsPayload {
        list_density: "standard".to_string(),
        remember_density_per_category: false,
        list_density_by_category: HashMap::from([
            ("text".to_string(), "compact".to_string()),
            ("image".to_string(), "comfortable".to_string()),
        ]),
        ..Default::default()
    };
    for cat in ["all", "pinned", "text", "image", "files", "color", "unknown"] {
        assert_eq!(resolve_effective_list_density(&settings, cat), "standard");
    }

    // 4. 开启 remember_density_per_category：已配置分类独立生效，未配置与非法分类回退全局 list_density
    settings.remember_density_per_category = true;
    assert_eq!(resolve_effective_list_density(&settings, "text"), "compact");
    assert_eq!(resolve_effective_list_density(&settings, "image"), "comfortable");
    assert_eq!(resolve_effective_list_density(&settings, "all"), "standard");
    assert_eq!(resolve_effective_list_density(&settings, "pinned"), "standard");
    assert_eq!(resolve_effective_list_density(&settings, "files"), "standard");
    assert_eq!(resolve_effective_list_density(&settings, "color"), "standard");
    assert_eq!(resolve_effective_list_density(&settings, "unknown"), "standard");
}

#[test]
fn cycle_list_density_and_filter_switching_stay_isolated_and_drive_page_step_issue_450() {
    // 1. 全局模式：轮转只写全局 list_density 且不上报 category
    let mut settings = SettingsPayload {
        list_density: "comfortable".to_string(),
        remember_density_per_category: false,
        ..Default::default()
    };
    let (next, cat) = cycle_list_density_for_state(&mut settings, "image");
    assert_eq!(next, "standard");
    assert_eq!(cat, None);
    assert_eq!(settings.list_density, "standard");
    assert!(settings.list_density_by_category.is_empty());

    // 2. 按分类模式：在 text / image 分别轮转，互不干扰且 page_step 同步联动
    settings.remember_density_per_category = true;
    // text 从全局回退 standard 轮转 -> compact
    let (next_text, cat_text) = cycle_list_density_for_state(&mut settings, "text");
    assert_eq!(next_text, "compact");
    assert_eq!(cat_text, Some("text"));
    assert_eq!(settings.list_density, "standard"); // 全局基线未被污染
    assert_eq!(resolve_effective_list_density(&settings, "text"), "compact");
    assert_eq!(page_step_for_density(resolve_effective_list_density(&settings, "text")), 14);

    // 切到 image：仍回退 standard -> 轮转两次变成 comfortable
    assert_eq!(resolve_effective_list_density(&settings, "image"), "standard");
    let (img1, _) = cycle_list_density_for_state(&mut settings, "image");
    assert_eq!(img1, "compact");
    let (img2, cat_img) = cycle_list_density_for_state(&mut settings, "image");
    assert_eq!(img2, "comfortable");
    assert_eq!(cat_img, Some("image"));
    assert_eq!(page_step_for_density(resolve_effective_list_density(&settings, "image")), 5);

    // 切回 text 仍是 compact；files 未覆盖仍回退 standard
    assert_eq!(resolve_effective_list_density(&settings, "text"), "compact");
    assert_eq!(resolve_effective_list_density(&settings, "files"), "standard");

    // 3. 协议向后兼容反序列化（缺省默认 false + 空表；带字段正常解析）
    let legacy: SettingsPayload = serde_json::from_str(r#"{"listDensity":"standard"}"#)
        .expect("legacy settings payload");
    assert!(!legacy.remember_density_per_category);
    assert!(legacy.list_density_by_category.is_empty());

    let modern: SettingsPayload = serde_json::from_str(
        r#"{"listDensity":"standard","rememberDensityPerCategory":true,"densityScopeHintDismissed":true,"listDensityByCategory":{"text":"compact","image":"comfortable"}}"#,
    )
    .expect("modern settings payload");
    assert!(modern.remember_density_per_category);
    assert!(modern.density_scope_hint_dismissed);
    assert_eq!(resolve_effective_list_density(&modern, "text"), "compact");
    assert_eq!(resolve_effective_list_density(&modern, "image"), "comfortable");
    assert_eq!(resolve_effective_list_density(&modern, "all"), "standard");
}

#[test]
fn density_scope_micro_hint_lifecycle_graduates_cleanly_on_enable_or_keep_issue_450() {
    // 路径 A：首次切密度触发微引导 -> 点击「开启分栏记忆」落当前分类并永久毕业
    let mut s_enable = SettingsPayload {
        list_density: "comfortable".to_string(),
        remember_density_per_category: false,
        density_scope_hint_dismissed: false,
        ..Default::default()
    };
    assert!(should_show_density_scope_hint(&s_enable));
    let (cycled, cat_opt) = cycle_list_density_for_state(&mut s_enable, "image");
    assert_eq!(cycled, "standard");
    assert_eq!(cat_opt, None);

    let (enabled, persisted_cat) = apply_density_scope_hint_decision(&mut s_enable, "image", true);
    assert!(enabled);
    assert_eq!(persisted_cat, Some(("image", "standard")));
    assert!(s_enable.remember_density_per_category);
    assert!(s_enable.density_scope_hint_dismissed);
    assert_eq!(
        s_enable.list_density_by_category.get("image").map(String::as_str),
        Some("standard")
    );
    // 毕业后永不再弹出
    assert!(!should_show_density_scope_hint(&s_enable));

    // 路径 B：首次切密度触发微引导 -> 点击「保持统一」（或关闭）保持全局并永久毕业
    let mut s_keep = SettingsPayload {
        list_density: "comfortable".to_string(),
        remember_density_per_category: false,
        density_scope_hint_dismissed: false,
        ..Default::default()
    };
    assert!(should_show_density_scope_hint(&s_keep));
    let (cycled2, _) = cycle_list_density_for_state(&mut s_keep, "text");
    assert_eq!(cycled2, "standard");
    let (enabled2, persisted_cat2) = apply_density_scope_hint_decision(&mut s_keep, "text", false);
    assert!(!enabled2);
    assert_eq!(persisted_cat2, None);
    assert!(!s_keep.remember_density_per_category);
    assert!(s_keep.density_scope_hint_dismissed);
    assert!(s_keep.list_density_by_category.is_empty());
    // 再次点击切密度绝不重复弹出
    assert!(!should_show_density_scope_hint(&s_keep));

    // 路径 C：用户在设置页已手动开启 remember_density_per_category -> 直接不弹
    let s_manual = SettingsPayload {
        list_density: "comfortable".to_string(),
        remember_density_per_category: true,
        density_scope_hint_dismissed: false,
        ..Default::default()
    };
    assert!(!should_show_density_scope_hint(&s_manual));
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

#[test]
fn resolve_image_item_id_for_row_accepts_only_image_entries_issue_464() {
    let items = vec![
        ClipboardItemDto { id: 11, kind: "text".to_string(), ..Default::default() },
        ClipboardItemDto { id: 22, kind: "image".to_string(), ..Default::default() },
        ClipboardItemDto { id: 33, kind: "files".to_string(), ..Default::default() },
        ClipboardItemDto { id: 44, kind: "color".to_string(), ..Default::default() },
    ];
    assert_eq!(resolve_image_item_id_for_row(&items, 0), None);
    assert_eq!(resolve_image_item_id_for_row(&items, 1), Some(22));
    assert_eq!(resolve_image_item_id_for_row(&items, 2), None);
    assert_eq!(resolve_image_item_id_for_row(&items, 3), None);
    assert_eq!(resolve_image_item_id_for_row(&items, 4), None);
}

#[test]
fn clipboard_a11y_effective_ui_scale_preserves_default_and_caps_system_text_scale() {
    // 1. 常规系统文本缩放 (<= 1.01 或非有限值) 100% 透传用户缩放，零影响 99% 常规用户
    for sys_ts in [0.5_f32, 1.0, 1.005, 1.01, f32::NAN, f32::INFINITY, -2.0] {
        assert!((resolve_clipboard_effective_ui_scale(1.0, sys_ts) - 1.0).abs() < 1e-6);
        assert!((resolve_clipboard_effective_ui_scale(0.85, sys_ts) - 0.85).abs() < 1e-6);
        assert!((resolve_clipboard_effective_ui_scale(1.12, sys_ts) - 1.12).abs() < 1e-6);
        assert!((resolve_clipboard_effective_ui_scale(1.25, sys_ts) - 1.25).abs() < 1e-6);
        assert!((resolve_clipboard_effective_ui_scale(1.50, sys_ts) - 1.50).abs() < 1e-6);
    }

    // 2. 用户已手动偏离默认缩放档位时，严禁与系统 TextScaleFactor 二次叠加
    for user_scale in [0.85_f32, 0.90, 1.08, 1.12, 1.25, 1.50] {
        for sys_ts in [1.10_f32, 1.25, 1.50, 2.00, 2.25] {
            assert!(
                (resolve_clipboard_effective_ui_scale(user_scale, sys_ts) - user_scale).abs()
                    < 1e-6,
                "manual user_scale={user_scale} must not stack with system_text_scale={sys_ts}"
            );
        }
    }

    // 3. 默认标准缩放 + 系统开启辅助功能「文本大小」(1.05..=2.25)：严格单调递增且平滑封顶于 <= 1.35
    let s105 = resolve_clipboard_effective_ui_scale(1.0, 1.05);
    let s125 = resolve_clipboard_effective_ui_scale(1.0, 1.25);
    let s150 = resolve_clipboard_effective_ui_scale(1.0, 1.50);
    let s200 = resolve_clipboard_effective_ui_scale(1.0, 2.00);
    let s225 = resolve_clipboard_effective_ui_scale(1.0, 2.25);
    let s300 = resolve_clipboard_effective_ui_scale(1.0, 3.00);
    assert!(1.0 < s105 && s105 < s125 && s125 < s150 && s150 < s200 && s200 < s225);
    assert!((s225 - CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX).abs() < 1e-6);
    assert!((s300 - CLIPBOARD_TEXT_SCALE_EFFECTIVE_MAX).abs() < 1e-6);
    assert!(s225 <= 1.35 + 1e-6);

    // 非法用户缩放值回退 1.0 后同样正确协同系统 TextScaleFactor
    assert!((resolve_clipboard_effective_ui_scale(0.0, 1.50) - s150).abs() < 1e-6);
    assert!((resolve_clipboard_effective_ui_scale(f32::NAN, 2.25) - 1.35).abs() < 1e-6);

    // 4. 校验最大协同缩放 (1.35x) 下紧凑单行卡片行高受控在合理区间（round(34*1.35)=46px）
    let max_compact_row = crate::pin_order::density_row_height_logical("compact", s225);
    assert!(
        (44.0..=48.0).contains(&max_compact_row),
        "compact card height under max system text scale should stay bounded, got {max_compact_row}"
    );
}

#[test]
fn clipboard_high_contrast_tokens_satisfy_wcag_aaa_in_dark_and_light_modes() {
    // 1. 画布与次级区域实底基准核验
    assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.bg_base, 0x000000);
    assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.card_bg, 0x000000);
    assert_eq!(ClipboardA11yTokens::DARK_HIGH_CONTRAST.bg_surface, 0x0A0A0A);
    assert_eq!(ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.bg_base, 0xFFFFFF);
    assert_eq!(ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.card_bg, 0xFFFFFF);
    assert_eq!(ClipboardA11yTokens::LIGHT_HIGH_CONTRAST.bg_surface, 0xF5F5F5);

    // 2. 深/浅两套高对比度令牌全矩阵突破 WCAG AAA (>= 7.0)
    assert!(verify_high_contrast_tokens_wcag_aaa(true));
    assert!(verify_high_contrast_tokens_wcag_aaa(false));

    for dark in [false, true] {
        let t = ClipboardA11yTokens::for_high_contrast(dark);
        for (bg_name, bg) in [
            ("bg_base", t.bg_base),
            ("bg_surface", t.bg_surface),
            ("card_bg", t.card_bg),
        ] {
            for (fg_name, fg) in [
                ("text_primary", t.text_primary),
                ("text_secondary", t.text_secondary),
                ("text_muted", t.text_muted),
                ("border_outer", t.border_outer),
                ("border_subtle", t.border_subtle),
                ("border_strong", t.border_strong),
                ("accent", t.accent),
                ("danger", t.danger),
                ("success", t.success),
                ("warning", t.warning),
            ] {
                let cr = srgb_hex_contrast_ratio(fg, bg);
                assert!(
                    cr >= 7.0,
                    "high contrast dark={dark} {fg_name} (#{fg:06X}) vs {bg_name} (#{bg:06X}) CR={cr:.2} < 7.0"
                );
            }
        }
        let cr_on_accent = srgb_hex_contrast_ratio(t.text_on_accent, t.accent);
        assert!(
            cr_on_accent >= 7.0,
            "high contrast dark={dark} text_on_accent vs accent CR={cr_on_accent:.2} < 7.0"
        );
        let cr_on_danger = srgb_hex_contrast_ratio(t.text_on_accent, t.danger);
        assert!(
            cr_on_danger >= 7.0,
            "high contrast dark={dark} text_on_accent vs danger CR={cr_on_danger:.2} < 7.0"
        );
    }

    // 3. 强调色解析：常规模式像素级不变，高对比度模式切至 AAA 纯色
    for accent_id in ["blue", "violet", "cyan", "amber", "mint", "coral"] {
        for dark in [false, true] {
            assert_eq!(
                resolve_clipboard_accent_color(accent_id, dark, false),
                resolve_accent_color(accent_id, dark)
            );
            assert_eq!(
                resolve_clipboard_accent_color(accent_id, dark, true),
                ClipboardA11yTokens::accent_color(dark)
            );
        }
    }

    // 4. Win32 背景画刷 COLORREF 与能力刷新修订号去重边界
    assert_eq!(
        win32_host::theme_background_colorref_for_contrast(true, false),
        win32_host::theme_background_colorref(true)
    );
    assert_eq!(
        win32_host::theme_background_colorref_for_contrast(false, false),
        win32_host::theme_background_colorref(false)
    );
    assert_eq!(win32_host::theme_background_colorref_for_contrast(true, true), 0x0000_0000);
    assert_eq!(win32_host::theme_background_colorref_for_contrast(false, true), 0x00FF_FFFF);
    assert!(!win32_host::should_notify_capabilities_refresh(0, 0));
    assert!(!win32_host::should_notify_capabilities_refresh(2, 2));
    assert!(win32_host::should_notify_capabilities_refresh(0, 1));
    assert!(win32_host::should_notify_capabilities_refresh(1, 2));
}

#[test]
fn clipboard_a11y_slint_tokens_runtime_wiring_and_pin_order_543_contracts_hold() {
    let tokens_src = include_str!("../ui/tokens.slint");
    let comp_src = include_str!("../ui/components.slint");
    let root_src = include_str!("../ui/clipboard.slint");
    let list_src = include_str!("../ui/list_pane.slint");
    let runtime_src = include_str!("ui_runtime.rs");
    let host_src = include_str!("win32_host.rs");

    // 1. ThemeTokens 必须声明 high-contrast / reduced-motion 及统一动效时长令牌
    assert!(tokens_src.contains("in-out property <bool> high-contrast: false;"));
    assert!(tokens_src.contains("in-out property <bool> reduced-motion: false;"));
    assert!(tokens_src.contains("out property <duration> motion-fast: root.reduced-motion ? 0ms : 120ms;"));
    assert!(tokens_src.contains("out property <duration> motion-scrollbar: root.reduced-motion ? 0ms : 130ms;"));

    // 2. tokens.slint 高对比度关键色值与 ClipboardA11yTokens 单一事实源一致
    for expected_hex in [
        "#000000", "#0a0a0a", "#ffffff", "#f2f2f2", "#d4d4d4", "#ffe600", "#ff7a7a",
        "#f5f5f5", "#141414", "#262626", "#003399", "#990000",
    ] {
        assert!(
            tokens_src.contains(expected_hex),
            "tokens.slint missing high-contrast color token {expected_hex}"
        );
    }

    // 3. 全部关键动画均已受 ThemeTokens.motion-fast / motion-scrollbar 门控（reduced-motion=true 时归零 0ms）
    assert!(comp_src.contains("duration: ThemeTokens.motion-fast;"));
    assert!(!comp_src.contains("duration: 120ms;"));
    assert!(root_src.contains("duration: ThemeTokens.motion-fast;"));
    assert!(!root_src.contains("duration: 120ms;"));
    assert!(list_src.contains("duration: ThemeTokens.motion-scrollbar;"));
    assert!(!list_src.contains("duration: 130ms;"));

    // 4. 运行期热同步贯通：win32_host WM_SETTINGCHANGE -> refresh_runtime_capabilities -> ui_runtime ThemeTokens
    assert!(host_src.contains("WM_SETTINGCHANGE | WM_THEMECHANGED_MSG | WM_SYSCOLORCHANGE_MSG =>"));
    assert!(host_src.contains("tools3000_win32_shell::refresh_runtime_capabilities()"));
    assert!(host_src.contains("LocalWin32Event::SystemCapabilitiesChanged"));
    assert!(runtime_src.contains("tokens.set_high_contrast(caps.high_contrast);"));
    assert!(runtime_src.contains("tokens.set_reduced_motion(caps.reduced_motion);"));
    assert!(runtime_src.contains("LocalWin32Event::SystemCapabilitiesChanged =>"));

    // 5. 防回退交叉核验：严禁破坏 #543 剪贴板悬浮条安全顺序 [复制 · 贴图? · 重标注? · 置顶 | 删除(末端标红)]
    let bar_start = list_src
        .find("inline-actions-bar := Rectangle")
        .expect("inline-actions-bar missing");
    let bar_src = &list_src[bar_start..];
    let copy_pos = bar_src.find("act-copy-ta := TouchArea").expect("act-copy-ta");
    let pin_img_pos = bar_src.find("act-pin-img-ta := TouchArea").expect("act-pin-img-ta");
    let reannotate_pos = bar_src.find("act-reannotate-ta := TouchArea").expect("act-reannotate-ta");
    let pin_pos = bar_src.find("act-pin-ta := TouchArea").expect("act-pin-ta");
    let del_pos = bar_src.find("act-del-ta := TouchArea").expect("act-del-ta");
    assert!(
        copy_pos < pin_img_pos
            && pin_img_pos < reannotate_pos
            && reannotate_pos < pin_pos
            && pin_pos < del_pos,
        "#543 inline actions bar safe order must remain strictly intact"
    );
}
