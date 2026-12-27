// ─────────────────────────────────────────────────────────────────────────────
// settings_control/keyboard_remapper_groups.rs — 键盘映射多应用分组与跨方案规则复制/导入
//
// 职责：
//   1. 统一「单应用 / 多应用分组」进程集合 (processNames[] + 向下兼容 processName) 解析与变更辅助。
//   2. 作用域切换顶栏、新建应用/分组面板（多选进程 + 复制已有方案全部规则）、
//      已绑定应用胶囊管理栏（原地重命名 + 随时增删应用）。
//   3. 跨方案批量导入规则面板 + 单条规则「复制到其他方案」原地目标选择条。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(super) const UI_FLAG_RENAME_OPEN: &str = "rm_grp_rename_open";
pub(super) const UI_FLAG_ADD_APP_OPEN: &str = "rm_grp_add_app_open";
pub(super) const UI_FLAG_IMPORT_OPEN: &str = "rm_grp_import_open";
pub(super) const UI_STR_CREATE_COPY_SRC: &str = "rm_grp_create_copy_src";
pub(super) const UI_STR_IMPORT_SRC: &str = "rm_grp_import_src";
pub(super) const UI_STR_IMPORT_SEL: &str = "rm_grp_import_sel";
pub(super) const UI_STR_COPY_RULE_KEY: &str = "rm_grp_copy_rule_key";

fn push_unique_proc(out: &mut Vec<String>, raw: &str) {
    let norm = normalize_exe_name(raw);
    if !norm.is_empty() && !out.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
        out.push(norm);
    }
}

/// 提取方案绑定的所有归一化进程名（优先 `processNames[]`，缺失或为空时无缝回退旧单字段 `processName`）
pub(super) fn profile_process_names(profile: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = profile.get("processNames").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                push_unique_proc(&mut out, s);
            }
        }
    }
    if out.is_empty() {
        if let Some(single) = profile.get("processName").and_then(Value::as_str) {
            push_unique_proc(&mut out, single);
        }
    }
    out
}

/// 解析用户输入的多进程名（支持逗号、中文逗号、分号、换行及纯 exe 名间的空格分隔；保留含路径项）
pub(super) fn parse_multi_process_input(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in raw.split([',', '，', ';', '；', '\r', '\n']) {
        let trimmed = chunk.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.contains('\\') || trimmed.contains('/') {
            push_unique_proc(&mut out, trimmed);
        } else {
            for tok in trimmed.split_whitespace() {
                push_unique_proc(&mut out, tok);
            }
        }
    }
    out
}

/// 同步更新方案对象的 `processNames`（规范数组）与 `processName`（首项或空串，100% 兼容老配置）
pub(super) fn set_profile_process_names(profile: &mut Value, procs: Vec<String>) {
    let mut deduped = Vec::new();
    for raw in procs {
        push_unique_proc(&mut deduped, &raw);
    }
    let primary = deduped.first().cloned().unwrap_or_default();
    if let Some(obj) = profile.as_object_mut() {
        obj.insert("processName".into(), json!(primary));
        obj.insert("processNames".into(), json!(deduped));
    }
}

/// 合并待追加进程名列表（大小写不敏感去重保序），返回 `(合并后列表, 新增条数, 重复条数)`
pub(super) fn merge_profile_process_names(
    existing: &[String],
    incoming: &[String],
) -> (Vec<String>, usize, usize) {
    let mut next = Vec::new();
    for raw in existing {
        push_unique_proc(&mut next, raw);
    }
    let (mut added, mut dup) = (0usize, 0usize);
    for raw in incoming {
        let norm = normalize_exe_name(raw);
        if norm.is_empty() {
            continue;
        }
        if next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
            dup += 1;
        } else {
            next.push(norm);
            added += 1;
        }
    }
    (next, added, dup)
}

/// 从方案中移除指定进程；至少需保留 1 个进程，若移除后将为空则返回 `None`
pub(super) fn remove_profile_process_name(existing: &[String], target: &str) -> Option<Vec<String>> {
    let norm_target = normalize_exe_name(target);
    let mut next = Vec::new();
    for raw in existing {
        let norm = normalize_exe_name(raw);
        if !norm.is_empty() && !norm.eq_ignore_ascii_case(&norm_target) {
            push_unique_proc(&mut next, &norm);
        }
    }
    (!next.is_empty()).then_some(next)
}

/// 切换多选进程列表中的某一项（已选中则移除，未选中则追加）
pub(super) fn toggle_process_in_list(existing: &[String], proc_name: &str) -> Vec<String> {
    let norm = normalize_exe_name(proc_name);
    let mut next = Vec::new();
    for raw in existing {
        push_unique_proc(&mut next, raw);
    }
    if !norm.is_empty() {
        if let Some(pos) = next.iter().position(|x| x.eq_ignore_ascii_case(&norm)) {
            next.remove(pos);
        } else {
            next.push(norm);
        }
    }
    next
}

/// 提取规则触发键（兼容旧字段 `key`）
pub(super) fn rule_trigger_key(rule: &Value) -> String {
    rule.get("trigger")
        .or_else(|| rule.get("key"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string()
}

/// 构造作用域与规则页签对应的 `keyboardRemapper.updateSettings` 增量更新载荷
pub(super) fn build_remap_rules_patch(
    scope_idx: usize,
    tab: &str,
    next_rules: Vec<Value>,
    profs: &[Value],
) -> Value {
    if scope_idx == 0 {
        match tab {
            "key" => json!({ "keyRules": next_rules }),
            "shortcut" => json!({ "shortcutRules": next_rules }),
            _ => json!({ "capsLayer": { "rules": next_rules } }),
        }
    } else {
        let mut next_profs = profs.to_vec();
        let tab_key = match tab { "key" => "keyRules", "shortcut" => "shortcutRules", _ => "capsRules" };
        if let Some(obj) = next_profs.get_mut(scope_idx - 1).and_then(Value::as_object_mut) {
            obj.insert(tab_key.to_string(), json!(next_rules));
        }
        json!({ "appProfiles": next_profs })
    }
}

/// 读取指定作用域（0 = 全局默认，1..=N = appProfiles[idx - 1]）在当前页签下的规则列表
pub(super) fn scope_rules_for_tab(
    scope_idx: usize,
    tab: &str,
    global_key: &[Value],
    global_sc: &[Value],
    global_caps: &[Value],
    profs: &[Value],
) -> Vec<Value> {
    if scope_idx == 0 {
        return match tab { "key" => global_key.to_vec(), "shortcut" => global_sc.to_vec(), _ => global_caps.to_vec() };
    }
    let Some(p) = profs.get(scope_idx - 1) else { return Vec::new(); };
    let key = match tab { "key" => "keyRules", "shortcut" => "shortcutRules", _ => "capsRules" };
    p.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

/// 将单条规则复制到目标列表，触发键已存在则返回 `Err(conflict_trigger)`，成功则重写唯一 `id`
pub(super) fn copy_single_rule_to_list(
    dest_rules: &[Value],
    source_rule: &Value,
    id_prefix: &str,
    id_suffix: u64,
) -> Result<Vec<Value>, String> {
    let trig = rule_trigger_key(source_rule);
    if trig.is_empty() { return Err(String::new()); }
    if dest_rules.iter().any(|r| rule_trigger_key(r).eq_ignore_ascii_case(&trig)) {
        return Err(trig);
    }
    let mut cloned = source_rule.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.insert("id".into(), json!(format!("{id_prefix}-cp-{id_suffix}")));
    }
    let mut next = dest_rules.to_vec();
    next.push(cloned);
    Ok(next)
}

/// 批量导入规则到目标列表：自动跳过相同触发键（大小写不敏感）并为导入项重写唯一 `id`
pub(super) fn merge_rules_skip_conflicts(
    dest_rules: &[Value],
    incoming_rules: &[Value],
    id_prefix: &str,
    id_suffix: u64,
) -> (Vec<Value>, usize, usize) {
    let mut next = dest_rules.to_vec();
    let (mut imported, mut skipped) = (0usize, 0usize);
    for (idx, rule) in incoming_rules.iter().enumerate() {
        let trig = rule_trigger_key(rule);
        if trig.is_empty() { continue; }
        if next.iter().any(|r| rule_trigger_key(r).eq_ignore_ascii_case(&trig)) {
            skipped += 1;
            continue;
        }
        let mut cloned = rule.clone();
        if let Some(obj) = cloned.as_object_mut() {
            obj.insert("id".into(), json!(format!("{id_prefix}-imp-{id_suffix}-{idx}")));
        }
        next.push(cloned);
        imported += 1;
    }
    (next, imported, skipped)
}

/// 新建方案时深拷贝来源方案的 3 类全部规则并赋予全新唯一 ID
pub(super) fn clone_all_scope_rules_for_new_profile(
    source_key: &[Value],
    source_sc: &[Value],
    source_caps: &[Value],
    id_suffix: u64,
) -> (Vec<Value>, Vec<Value>, Vec<Value>) {
    let clone_list = |src: &[Value], prefix: &str| -> Vec<Value> {
        src.iter().enumerate().map(|(i, rule)| {
            let mut c = rule.clone();
            if let Some(obj) = c.as_object_mut() {
                obj.insert("id".into(), json!(format!("{prefix}-dup-{id_suffix}-{i}")));
            }
            c
        }).collect()
    };
    (clone_list(source_key, "key"), clone_list(source_sc, "sc"), clone_list(source_caps, "caps"))
}

/// 方案显示名称（优先 `name`，缺失时取首进程名，最后回退默认应用名）
pub(super) fn profile_display_name(profile: &Value) -> String {
    if let Some(name) = profile.get("name").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
        return name.to_string();
    }
    profile_process_names(profile).into_iter().next().unwrap_or_else(|| i18n::tr_zh_str("应用"))
}

/// 作用域可读标签（0 = 全局默认，多应用分组附带 `· N` 数量标识）
pub(super) fn scope_display_label(scope_idx: usize, profs: &[Value]) -> String {
    if scope_idx == 0 {
        return i18n::t_or_str("", "全局默认", "Global Default");
    }
    let Some(p) = profs.get(scope_idx - 1) else { return i18n::tr_zh_str("应用"); };
    let name = profile_display_name(p);
    let cnt = profile_process_names(p).len();
    if cnt > 1 { format!("{name} · {cnt}") } else { name }
}

/// 严格单调递增的 UI 规则唯一 ID 后缀发号器（防同毫秒碰撞与系统时钟回拨，非密码学用途）
fn next_rule_id_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST_ID: AtomicU64 = AtomicU64::new(0);
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_millis()).ok())
        .unwrap_or(1);
    let mut prev = LAST_ID.load(Ordering::Relaxed);
    loop {
        let candidate = if now_ms > prev { now_ms } else { prev.saturating_add(1) };
        match LAST_ID.compare_exchange_weak(prev, candidate, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => return candidate,
            Err(actual) => prev = actual,
        }
    }
}

fn profile_total_rule_count(p: &Value) -> usize {
    p.get("keyRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
        + p.get("shortcutRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
        + p.get("capsRules").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0)
}

fn friendly_proc_caption(proc_name: &str) -> String {
    let friendly = super::settings_modals::friendly_app_label_for_window(proc_name, "");
    if friendly.is_empty() || friendly.eq_ignore_ascii_case(proc_name) { proc_name.to_string() } else { friendly }
}

fn parse_selected_indices(raw: &str, max_len: usize) -> std::collections::HashSet<usize> {
    raw.split(',').filter_map(|s| s.trim().parse::<usize>().ok()).filter(|i| *i < max_len).collect()
}

fn encode_selected_indices(set: &std::collections::HashSet<usize>) -> String {
    let mut v: Vec<usize> = set.iter().copied().collect();
    v.sort_unstable();
    v.into_iter().map(|i| i.to_string()).collect::<Vec<_>>().join(",")
}

fn muted_caption(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    div()
        .flex_shrink_0()
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .child(text.into())
}

fn group_panel_box(pal: GpuiPalette, accent_border: bool) -> Div {
    v_flex()
        .w_full().min_w_0().p(px(12.0)).rounded(px(R_CARD)).bg(pal.surface_elevated)
        .border_1().border_color(if accent_border { pal.accent_border } else { pal.border_hairline })
        .gap(px(9.0))
}

fn process_pick_chip(id: SharedString, proc_name: &str, label: String, checked: bool, pal: GpuiPalette) -> Stateful<Div> {
    h_dir()
        .id(id).h(crate::typography::spx(BTN_H_COMPACT)).px(px(8.5)).gap(px(5.0)).items_center()
        .rounded(px(R_CONTROL)).cursor_pointer()
        .bg(if checked { pal.accent_soft } else { pal.surface_bg })
        .border_1().border_color(if checked { pal.accent } else { pal.border_subtle })
        .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent))
        .child(app_icon_badge(
            get_cached_process_icon(proc_name), "app-window", 14.0,
            if checked { pal.accent_text } else { pal.text_muted },
        ))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(if checked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if checked { pal.text_primary } else { pal.text_secondary })
                .child(label),
        )
        .when(checked, |el| el.child(lucide_svg("check", 11.5).text_color(pal.accent_text)))
}

impl SettingsAppView {
    /// 切换作用域或页签时清理多应用分组与跨方案复制/导入的瞬态展开状态
    pub(super) fn clear_rm_group_transient_ui(&mut self) {
        self.ui_flags.remove(UI_FLAG_RENAME_OPEN);
        self.ui_flags.remove(UI_FLAG_ADD_APP_OPEN);
        self.ui_flags.remove(UI_FLAG_IMPORT_OPEN);
        self.ui_strings.remove(UI_STR_IMPORT_SRC);
        self.ui_strings.remove(UI_STR_IMPORT_SEL);
        self.ui_strings.remove(UI_STR_COPY_RULE_KEY);
    }

    /// 顶栏：左侧「全局默认 + 各应用/分组方案胶囊」+ 右侧「抓窗/选应用」「+ 添加应用 / 分组」
    pub(super) fn render_rm_scope_header_bar(
        &mut self,
        scope_idx: usize,
        global_total_cnt: usize,
        app_profiles: &[Value],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let all_procs: Vec<String> = app_profiles.iter().flat_map(profile_process_names).collect();
        if !all_procs.is_empty() {
            self.request_process_icons_for(all_procs, cx);
        }
        h_dir()
            .w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(8.0))
            .child(
                h_dir().flex_1().min_w_0().gap(px(6.0)).flex_wrap().items_center()
                    .child(
                        selectable_chip(
                            "rm-scope-global",
                            fmt_bilingual("全局默认 ({{count}})", "Global Default ({{count}})", &[("count", &global_total_cnt.to_string())]),
                            scope_idx == 0,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.control_pages.rm_selected_profile_idx = 0;
                            this.control_pages.rm_new_rule_open = false;
                            this.control_pages.rm_editing_rule_id = None;
                            this.ui_strings.remove("rm_editing_idx");
                            this.clear_rm_group_transient_ui();
                            cx.notify();
                        })),
                    )
                    .children(app_profiles.iter().enumerate().map(|(pi, p)| {
                        let pname = profile_display_name(p);
                        let procs = profile_process_names(p);
                        let (app_cnt, is_group) = (procs.len(), procs.len() > 1);
                        let primary_proc = procs.first().map(String::as_str).unwrap_or("");
                        let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                        let rule_cnt = profile_total_rule_count(p);
                        let title_text = if is_group { format!("{pname} · {app_cnt}") } else { pname };
                        let label_text = if !pen {
                            fmt_bilingual("{{title}} (已暂停)", "{{title}} (Paused)", &[("title", &title_text)])
                        } else if rule_cnt > 0 {
                            format!("{title_text} ({rule_cnt})")
                        } else {
                            title_text
                        };
                        let is_sel = scope_idx == pi + 1;
                        let icon_color = if is_sel { pal.accent_text } else { pal.text_muted };
                        let leading_icon: AnyElement = if is_group {
                            lucide_svg("layers", 14.0).text_color(icon_color).into_any_element()
                        } else {
                            app_icon_badge(get_cached_process_icon(primary_proc), "app-window", 15.0, icon_color).into_any_element()
                        };
                        h_dir()
                            .id(SharedString::from(format!("rm-scope-app-{pi}")))
                            .h(crate::typography::spx(BTN_H_COMPACT)).max_w_full().overflow_hidden()
                            .px(px(9.0)).rounded(px(R_CONTROL)).gap(px(5.5)).items_center().cursor_pointer()
                            .bg(if is_sel { pal.surface_bg } else { pal.control_track })
                            .border_1().border_color(if is_sel { pal.accent_border } else { pal.border_hairline })
                            .when(!is_sel, |el| el.hover(move |s| s.bg(pal.surface_elevated).border_color(pal.border_subtle).text_color(pal.text_primary)))
                            .child(leading_icon)
                            .child(
                                div().min_w_0().truncate()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(if is_sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if is_sel { pal.text_primary } else if !pen { pal.text_muted } else { pal.text_secondary })
                                    .child(label_text),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.control_pages.rm_selected_profile_idx = pi + 1;
                                this.control_pages.rm_new_rule_open = false;
                                this.control_pages.rm_editing_rule_id = None;
                                this.ui_strings.remove("rm_editing_idx");
                                this.clear_rm_group_transient_ui();
                                cx.notify();
                            }))
                    })),
            )
            .child(
                h_dir().flex_shrink_0().gap(px(6.0)).items_center()
                    .child(
                        std_button("rm-prof-winpicker", i18n::t_or("", "抓窗/选应用", "Pick App"), BTN_H_COMPACT)
                            .outline().icon(t3k_btn_icon("crosshair"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_window_picker_modal("rm_profile", i18n::tr_zh_str("选择分应用键位配置目标进程"), cx);
                            })),
                    )
                    .child(
                        std_button(
                            "rm-toggle-add-prof",
                            if self.control_pages.rm_add_profile_open { i18n::tr_zh_str("收起表单") } else { i18n::t_or_str("", "添加应用 / 分组", "Add App / Group") },
                            BTN_H_COMPACT,
                        )
                        .outline().icon(t3k_btn_icon(if self.control_pages.rm_add_profile_open { "x" } else { "plus" }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.control_pages.rm_add_profile_open = !this.control_pages.rm_add_profile_open;
                            if this.control_pages.rm_add_profile_open && this.open_windows.is_empty() {
                                this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                            }
                            if !this.control_pages.rm_add_profile_open { this.ui_strings.remove(UI_STR_CREATE_COPY_SRC); }
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }

    /// 选中具体方案后的「已绑定应用管理栏」：原地重命名 + 启停/删除 + 应用胶囊流 + 随时追加应用
    pub(super) fn render_rm_active_profile_panel(
        &mut self,
        scope_idx: usize,
        app_profiles: &[Value],
        running_procs: &[(String, String)],
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if scope_idx == 0 || scope_idx > app_profiles.len() {
            return None;
        }
        let pidx = scope_idx - 1;
        let p = &app_profiles[pidx];
        let pname = profile_display_name(p);
        let procs = profile_process_names(p);
        let pen = p.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let is_group = procs.len() > 1;
        let rename_open = self.ui_flags.get(UI_FLAG_RENAME_OPEN).copied().unwrap_or(false);
        let add_app_open = self.ui_flags.get(UI_FLAG_ADD_APP_OPEN).copied().unwrap_or(false);

        let rename_inp = self.get_or_create_input(
            "rm-grp-rename-inp",
            &i18n::t_or_str("", "输入新的方案或分组名称", "Enter new profile or group name"),
            window, cx,
        );
        let append_inp = self.get_or_create_input(
            "rm-grp-append-proc",
            &i18n::t_or_str("", "输入一个或多个进程名，用逗号或空格分隔（如 cursor.exe, notepad++.exe）", "Enter one or more process names (e.g. cursor.exe, notepad++.exe)"),
            window, cx,
        );

        let (profs_sw, profs_del, profs_rename) = (app_profiles.to_vec(), app_profiles.to_vec(), app_profiles.to_vec());
        let (profs_rm, profs_add, profs_pick) = (app_profiles.to_vec(), app_profiles.to_vec(), app_profiles.to_vec());
        let (procs_rm, procs_add, procs_pick) = (procs.clone(), procs.clone(), procs.clone());
        let (pname_edit, rename_inp_edit, rename_inp_save, append_inp_save) = (pname.clone(), rename_inp.clone(), rename_inp.clone(), append_inp.clone());
        let available_running: Vec<(String, String)> = running_procs
            .iter()
            .filter(|(pn, _)| !procs.iter().any(|x| x.eq_ignore_ascii_case(pn)))
            .cloned()
            .collect();

        let head_icon: AnyElement = if is_group {
            lucide_svg("layers", 16.0).text_color(pal.accent_text).into_any_element()
        } else {
            app_icon_badge(get_cached_process_icon(procs.first().map(String::as_str).unwrap_or("")), "app-window", 16.0, pal.accent_text).into_any_element()
        };
        let count_badge = if is_group {
            fmt_bilingual("多应用分组 · {{n}} 个应用", "App Group · {{n}} apps", &[("n", &procs.len().to_string())])
        } else {
            i18n::t_or_str("", "单应用专属（优先于分组）", "Single App (Overrides Groups)")
        };

        Some(
            group_panel_box(pal, false).p(px(11.0)).rounded(px(R_CONTROL))
                .child(
                    h_dir().w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(8.0))
                        .child(if rename_open {
                            h_dir().flex_1().min_w_0().gap(px(6.0)).items_center()
                                .child(head_icon)
                                .child(div().w(px(220.0)).max_w_full().child(t3k_input(&rename_inp, BTN_H_COMPACT).cleanable(true)))
                                .child(
                                    std_button("rm-grp-rename-save", i18n::t_or("", "保存", "Save"), BTN_H_COMPACT)
                                        .primary().icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let next_name = rename_inp_save.read(cx).value().trim().to_string();
                                            if next_name.is_empty() {
                                                this.toast_text = Some((i18n::t_or_str("", "方案名称不能为空", "Profile name cannot be empty"), true));
                                                cx.notify();
                                                return;
                                            }
                                            let mut next = profs_rename.clone();
                                            if let Some(obj) = next.get_mut(pidx).and_then(Value::as_object_mut) {
                                                obj.insert("name".into(), json!(next_name.clone()));
                                            }
                                            this.ui_flags.insert(UI_FLAG_RENAME_OPEN.into(), false);
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings", json!({ "appProfiles": next }),
                                                fmt_bilingual("已将方案重命名为「{{name}}」", "Renamed profile to \"{{name}}\"", &[("name", &next_name)]),
                                                "keyboard_remapper", cx,
                                            );
                                        })),
                                )
                                .child(
                                    std_button("rm-grp-rename-cancel", i18n::t_or("", "取消", "Cancel"), BTN_H_COMPACT).ghost()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ui_flags.insert(UI_FLAG_RENAME_OPEN.into(), false);
                                            cx.notify();
                                        })),
                                )
                                .into_any_element()
                        } else {
                            h_dir().flex_1().min_w_0().gap(px(7.0)).items_center().flex_wrap()
                                .child(head_icon)
                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(pname))
                                .child(
                                    icon_button(SharedString::from(format!("rm-grp-rename-btn-{pidx}")), "pencil", i18n::t_or("", "重命名方案", "Rename profile"), 24.0)
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            rename_inp_edit.update(cx, |s, cx| s.set_value(pname_edit.clone(), window, cx));
                                            this.ui_flags.insert(UI_FLAG_RENAME_OPEN.into(), true);
                                            cx.notify();
                                        })),
                                )
                                .child(micro_tag(count_badge, is_group, pal))
                                .into_any_element()
                        })
                        .child(
                            h_dir().flex_shrink_0().gap(px(8.0)).items_center()
                                .child(muted_caption(if pen { i18n::tr_zh_str("配置已启用") } else { i18n::tr_zh_str("配置已暂停") }, pal))
                                .child(
                                    Switch::new(SharedString::from(format!("rm-prof-sw-{pidx}"))).checked(pen)
                                        .on_change(cx.listener(move |this, next_en, _, cx| {
                                            let mut next = profs_sw.clone();
                                            if let Some(obj) = next.get_mut(pidx).and_then(Value::as_object_mut) {
                                                obj.insert("enabled".into(), json!(*next_en));
                                            }
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings", json!({ "appProfiles": next }),
                                                if *next_en { i18n::tr_zh_str("已启用该应用映射配置") } else { i18n::tr_zh_str("已暂停该应用映射配置") },
                                                "keyboard_remapper", cx,
                                            );
                                        })),
                                )
                                .child(
                                    ctrl_flat_trash_button(SharedString::from(format!("rm-prof-del-{pidx}")), i18n::tr_zh_str("删除此应用配置"), pal)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = profs_del.clone();
                                            if pidx < next.len() { next.remove(pidx); }
                                            this.control_pages.rm_selected_profile_idx = 0;
                                            this.control_pages.rm_new_rule_open = false;
                                            this.control_pages.rm_editing_rule_id = None;
                                            this.ui_strings.remove("rm_editing_idx");
                                            this.clear_rm_group_transient_ui();
                                            this.invoke_host_action_and_refresh(
                                                "keyboardRemapper.updateSettings", json!({ "appProfiles": next }),
                                                i18n::tr_zh_str("已删除该应用专属映射配置"), "keyboard_remapper", cx,
                                            );
                                        })),
                                ),
                        ),
                )
                .child(
                    h_dir().w_full().min_w_0().flex_wrap().items_center().gap(px(6.0))
                        .child(muted_caption(i18n::t_or("", "生效应用：", "Bound apps:"), pal))
                        .children(procs.iter().enumerate().map(|(ai, proc_n)| {
                            let friendly = friendly_proc_caption(proc_n);
                            let chip_text = if friendly.eq_ignore_ascii_case(proc_n) {
                                ltr_isolate(proc_n).to_string()
                            } else {
                                format!("{friendly} ({})", ltr_isolate(proc_n))
                            };
                            let (target_rm, procs_now, profs_now) = (proc_n.clone(), procs_rm.clone(), profs_rm.clone());
                            let rm_tip = SharedString::from(i18n::t_or_str("", "从本方案移出该应用", "Remove app from this profile"));
                            let rm_btn = entity_chip_remove_btn(SharedString::from(format!("rm-grp-app-del-{pidx}-{ai}")), pal)
                                .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(next_procs) = remove_profile_process_name(&procs_now, &target_rm) else {
                                        this.toast_text = Some((
                                            i18n::t_or_str("", "方案至少需保留 1 个应用；如不再需要，请点击右上角删除整个方案", "Keep at least 1 app in a profile, or delete the whole profile instead"),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    };
                                    let mut next_profs = profs_now.clone();
                                    if let Some(prof_val) = next_profs.get_mut(pidx) {
                                        set_profile_process_names(prof_val, next_procs);
                                    }
                                    this.invoke_host_action_and_refresh(
                                        "keyboardRemapper.updateSettings", json!({ "appProfiles": next_profs }),
                                        fmt_bilingual("已从本方案移出 {{proc}}", "Removed {{proc}} from profile", &[("proc", &target_rm)]),
                                        "keyboard_remapper", cx,
                                    );
                                }));
                            let icon_el = app_icon_badge(get_cached_process_icon(proc_n), "app-window", 15.0, pal.text_muted);
                            removable_entity_chip_custom_icon(icon_el, chip_text, false, 260.0, pal, rm_btn)
                        }))
                        .child(
                            std_button(
                                SharedString::from(format!("rm-grp-add-app-toggle-{pidx}")),
                                if add_app_open { i18n::t_or("", "收起", "Close") } else { i18n::t_or("", "添加应用", "Add App") },
                                26.0,
                            )
                            .outline().icon(t3k_btn_icon(if add_app_open { "x" } else { "plus" }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let cur = this.ui_flags.get(UI_FLAG_ADD_APP_OPEN).copied().unwrap_or(false);
                                this.ui_flags.insert(UI_FLAG_ADD_APP_OPEN.into(), !cur);
                                if !cur && this.open_windows.is_empty() {
                                    this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                }
                                cx.notify();
                            })),
                        ),
                )
                .when(add_app_open, |box_col| {
                    box_col.child(
                        v_flex().w_full().min_w_0().pt(px(8.0)).border_t_1().border_color(pal.divider).gap(px(7.0))
                            .child(
                                div().w_full().min_w_0().flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| d.flex_row_dir().items_center())
                                    .gap(px(8.0))
                                    .child(div().flex_1().min_w_0().child(t3k_input(&append_inp, BTN_H_COMPACT).cleanable(true)))
                                    .child(
                                        std_button("rm-grp-append-save", i18n::t_or("", "加入此方案", "Add to Profile"), BTN_H_COMPACT)
                                            .flex_shrink_0().primary().icon(t3k_btn_icon("check"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let incoming = parse_multi_process_input(&append_inp_save.read(cx).value());
                                                if incoming.is_empty() {
                                                    this.toast_text = Some((i18n::t_or_str("", "请输入至少一个有效进程名（如 cursor.exe）", "Enter at least one valid process name (e.g. cursor.exe)"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                let (merged, added, dup) = merge_profile_process_names(&procs_add, &incoming);
                                                if added == 0 {
                                                    this.toast_text = Some((i18n::t_or_str("", "输入的进程均已绑定在此方案中", "All entered apps are already in this profile"), false));
                                                    cx.notify();
                                                    return;
                                                }
                                                let mut next_profs = profs_add.clone();
                                                if let Some(prof_val) = next_profs.get_mut(pidx) {
                                                    set_profile_process_names(prof_val, merged);
                                                }
                                                append_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                this.request_process_icons_for(incoming, cx);
                                                let msg = if dup > 0 {
                                                    fmt_bilingual("已新增 {{added}} 个应用（自动跳过 {{dup}} 个重复项）", "Added {{added}} app(s) ({{dup}} duplicate skipped)", &[("added", &added.to_string()), ("dup", &dup.to_string())])
                                                } else {
                                                    fmt_bilingual("已将 {{added}} 个应用加入本方案", "Added {{added}} app(s) to this profile", &[("added", &added.to_string())])
                                                };
                                                this.invoke_host_action_and_refresh("keyboardRemapper.updateSettings", json!({ "appProfiles": next_profs }), msg, "keyboard_remapper", cx);
                                            })),
                                    ),
                            )
                            .when(!available_running.is_empty(), |col| {
                                col.child(
                                    h_dir().w_full().min_w_0().flex_wrap().items_center().gap(px(5.0))
                                        .child(muted_caption(i18n::t_or("", "点击运行中进程秒加：", "Quick add running:"), pal))
                                        .children(available_running.into_iter().enumerate().map(|(ri, (pn, _))| {
                                            let (p_add, procs_base, profs_base) = (pn.clone(), procs_pick.clone(), profs_pick.clone());
                                            process_pick_chip(SharedString::from(format!("rm-grp-quick-add-{pidx}-{ri}")), &pn, format!("+ {}", ltr_isolate(&pn)), false, pal)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let (merged, added, _) = merge_profile_process_names(&procs_base, std::slice::from_ref(&p_add));
                                                    if added == 0 { return; }
                                                    let mut next_profs = profs_base.clone();
                                                    if let Some(prof_val) = next_profs.get_mut(pidx) {
                                                        set_profile_process_names(prof_val, merged);
                                                    }
                                                    this.request_process_icons_for([p_add.clone()], cx);
                                                    this.invoke_host_action_and_refresh(
                                                        "keyboardRemapper.updateSettings", json!({ "appProfiles": next_profs }),
                                                        fmt_bilingual("已将 {{proc}} 加入本方案", "Added {{proc}} to this profile", &[("proc", &p_add)]),
                                                        "keyboard_remapper", cx,
                                                    );
                                                }))
                                        })),
                                )
                            }),
                    )
                })
                .into_any_element(),
        )
    }

    /// 新建应用 / 多应用分组面板（支持多选运行中进程、逗号/空格输入多个进程、自定义分组名、从已有方案复制全部规则）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rm_add_profile_form(
        &mut self,
        app_profiles: &[Value],
        global_key_rules: &[Value],
        global_sc_rules: &[Value],
        global_caps_rules: &[Value],
        running_procs: &[(String, String)],
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.control_pages.rm_add_profile_open {
            return None;
        }
        // 复用既有输入槽 key，100% 兼容 async_queue.rs 的屏幕抓窗回调
        let rm_prof_name_inp = self.get_or_create_input(
            "rm-add-prof-name",
            &i18n::t_or_str("", "分组或应用名称（如 代码编辑器；单应用留空自动填应用名）", "Group or app name (e.g. Code Editors; optional for single app)"),
            window, cx,
        );
        let rm_prof_proc_inp = self.get_or_create_input(
            "rm-add-prof-proc",
            &i18n::t_or_str("", "一个或多个进程名，逗号或空格分隔（如 code.exe, notepad++.exe, cursor.exe）", "Process names separated by comma or space (e.g. code.exe, cursor.exe)"),
            window, cx,
        );

        let cur_procs = parse_multi_process_input(&rm_prof_proc_inp.read(cx).value());
        let copy_src = self.ui_strings.get(UI_STR_CREATE_COPY_SRC).cloned().unwrap_or_default();
        let global_cnt = global_key_rules.len() + global_sc_rules.len() + global_caps_rules.len();
        let mut copy_sources: Vec<(String, String)> = vec![(String::new(), i18n::t_or_str("", "空白（不复制）", "Blank (No Copy)"))];
        if global_cnt > 0 {
            copy_sources.push(("global".into(), fmt_bilingual("全局默认 ({{n}})", "Global Default ({{n}})", &[("n", &global_cnt.to_string())])));
        }
        for (pi, p) in app_profiles.iter().enumerate() {
            let cnt = profile_total_rule_count(p);
            if cnt > 0 {
                copy_sources.push((format!("prof:{pi}"), format!("{} ({cnt})", scope_display_label(pi + 1, app_profiles))));
            }
        }

        let (prof_name_save, prof_proc_save, prof_proc_toggle) = (rm_prof_name_inp.clone(), rm_prof_proc_inp.clone(), rm_prof_proc_inp.clone());
        let (profs_add, running_for_name) = (app_profiles.to_vec(), running_procs.to_vec());
        let (g_key_cp, g_sc_cp, g_caps_cp) = (global_key_rules.to_vec(), global_sc_rules.to_vec(), global_caps_rules.to_vec());

        Some(
            group_panel_box(pal, true)
                .child(
                    h_dir().w_full().items_center().justify_between().flex_wrap().gap(px(8.0))
                        .child(
                            h_dir().gap(px(6.0)).items_center()
                                .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::t_or("", "新建应用方案 / 多应用分组", "Create App Profile / Multi-App Group")))
                                .when(!cur_procs.is_empty(), |r| r.child(micro_tag(fmt_bilingual("已选 {{n}} 个进程", "{{n}} selected", &[("n", &cur_procs.len().to_string())]), cur_procs.len() > 1, pal))),
                        )
                        .child(muted_caption(i18n::t_or("", "勾选多个进程即可共享同一套改键规则", "Select multiple apps to share one rule set"), pal)),
                )
                .when(!running_procs.is_empty(), |box_col| {
                    box_col.child(
                        v_flex().items_start_dir().gap(px(5.0))
                            .child(muted_caption(i18n::t_or("", "多选当前正在运行的窗口进程（可重复点击取消）：", "Multi-select running window processes (click again to toggle):"), pal))
                            .child(
                                h_dir().w_full().min_w_0().gap(px(5.0)).flex_wrap()
                                    .children(running_procs.iter().enumerate().map(|(wi, (proc_n, _))| {
                                        let is_checked = cur_procs.iter().any(|x| x.eq_ignore_ascii_case(proc_n));
                                        let (pin, p_val) = (prof_proc_toggle.clone(), proc_n.clone());
                                        process_pick_chip(SharedString::from(format!("rm-prof-pick-{wi}")), proc_n, ltr_isolate(proc_n).to_string(), is_checked, pal)
                                            .on_click(cx.listener(move |_, _, window, cx| {
                                                let existing = parse_multi_process_input(&pin.read(cx).value());
                                                let joined = toggle_process_in_list(&existing, &p_val).join(", ");
                                                pin.update(cx, |s, cx| s.set_value(joined, window, cx));
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                })
                .child(
                    div().w_full().min_w_0().flex()
                        .when(is_narrow, |d| d.flex_col())
                        .when(!is_narrow, |d| d.flex_row_dir().items_center())
                        .gap(px(8.0))
                        .child(div().flex_1().min_w_0().child(t3k_input(&rm_prof_name_inp, BTN_H_STANDARD).cleanable(true)))
                        .child(div().flex_1().min_w_0().child(t3k_input(&rm_prof_proc_inp, BTN_H_STANDARD).cleanable(true))),
                )
                .child(
                    h_dir().w_full().min_w_0().items_center().justify_between().flex_wrap().gap(px(8.0))
                        .child(
                            h_dir().flex_1().min_w_0().flex_wrap().items_center().gap(px(5.0))
                                .child(muted_caption(i18n::t_or("", "从已有方案复制规则：", "Copy rules from:"), pal))
                                .children(copy_sources.into_iter().enumerate().map(|(si, (src_id, lbl))| {
                                    let sel = copy_src == src_id;
                                    selectable_chip(SharedString::from(format!("rm-prof-cpsrc-{si}")), lbl, sel, pal)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.ui_strings.insert(UI_STR_CREATE_COPY_SRC.into(), src_id.clone());
                                            cx.notify();
                                        }))
                                })),
                        )
                        .child(
                            std_button("rm-prof-save-new", i18n::tr_zh_str("创建配置"), BTN_H_STANDARD)
                                .flex_shrink_0().primary().icon(t3k_btn_icon("check"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let procs = parse_multi_process_input(&prof_proc_save.read(cx).value());
                                    if procs.is_empty() {
                                        this.toast_text = Some((i18n::t_or_str("", "请勾选或输入至少一个应用进程名（如 code.exe）", "Select or enter at least one process name (e.g. code.exe)"), true));
                                        cx.notify();
                                        return;
                                    }
                                    let chosen_copy = this.ui_strings.get(UI_STR_CREATE_COPY_SRC).cloned().unwrap_or_default();
                                    let mut next = profs_add.clone();
                                    if procs.len() == 1 && chosen_copy.is_empty() {
                                        if let Some(existing_idx) = next.iter().position(|p| {
                                            let ep = profile_process_names(p);
                                            ep.len() == 1 && ep[0].eq_ignore_ascii_case(&procs[0])
                                        }) {
                                            this.control_pages.rm_selected_profile_idx = existing_idx + 1;
                                            this.control_pages.rm_add_profile_open = false;
                                            this.clear_rm_group_transient_ui();
                                            this.toast_text = Some((i18n::tr_zh_fmt_str("已切换至现有应用配置：{{proc_norm}}", &[("proc_norm", &procs[0])]), false));
                                            cx.notify();
                                            return;
                                        }
                                    }

                                    let raw_name = prof_name_save.read(cx).value().trim().to_string();
                                    let disp_name = if !raw_name.is_empty() {
                                        raw_name
                                    } else {
                                        let first_title = running_for_name.iter().find(|(pn, _)| pn.eq_ignore_ascii_case(&procs[0])).map(|(_, t)| t.as_str()).unwrap_or("");
                                        let first_friendly = super::settings_modals::friendly_app_label_for_window(&procs[0], first_title);
                                        if procs.len() == 1 {
                                            if first_friendly.is_empty() { procs[0].clone() } else { first_friendly }
                                        } else {
                                            fmt_bilingual("{{first}} 等 {{n}} 个应用", "{{first}} + {{rest}} apps", &[("first", &first_friendly), ("n", &procs.len().to_string()), ("rest", &(procs.len() - 1).to_string())])
                                        }
                                    };

                                    let id_suffix = next_rule_id_suffix();
                                    let (key_rules, sc_rules, caps_rules) = if chosen_copy == "global" {
                                        clone_all_scope_rules_for_new_profile(&g_key_cp, &g_sc_cp, &g_caps_cp, id_suffix)
                                    } else if let Some(src_p) = chosen_copy.strip_prefix("prof:").and_then(|s| s.parse::<usize>().ok()).and_then(|i| profs_add.get(i)) {
                                        let sk = src_p.get("keyRules").and_then(Value::as_array).cloned().unwrap_or_default();
                                        let ss = src_p.get("shortcutRules").and_then(Value::as_array).cloned().unwrap_or_default();
                                        let sc = src_p.get("capsRules").and_then(Value::as_array).cloned().unwrap_or_default();
                                        clone_all_scope_rules_for_new_profile(&sk, &ss, &sc, id_suffix)
                                    } else {
                                        (Vec::new(), Vec::new(), Vec::new())
                                    };
                                    let copied_total = key_rules.len() + sc_rules.len() + caps_rules.len();
                                    let primary_proc = procs[0].clone();
                                    next.push(json!({
                                        "id": format!("app_{}_{id_suffix}", primary_proc.replace('.', "_")),
                                        "name": disp_name,
                                        "processName": primary_proc,
                                        "processNames": procs,
                                        "enabled": true,
                                        "keyRules": key_rules,
                                        "shortcutRules": sc_rules,
                                        "capsRules": caps_rules,
                                    }));
                                    this.control_pages.rm_selected_profile_idx = next.len();
                                    this.control_pages.rm_add_profile_open = false;
                                    this.ui_strings.remove(UI_STR_CREATE_COPY_SRC);
                                    this.clear_rm_group_transient_ui();
                                    prof_name_save.update(cx, |s, cx| s.set_value("", window, cx));
                                    prof_proc_save.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.request_process_icons_for(procs.clone(), cx);
                                    let toast = if copied_total > 0 {
                                        fmt_bilingual("已创建「{{name}}」并带入 {{cnt}} 条规则", "Created \"{{name}}\" with {{cnt}} copied rule(s)", &[("name", &disp_name), ("cnt", &copied_total.to_string())])
                                    } else {
                                        fmt_bilingual("已创建方案「{{name}}」（绑定 {{n}} 个应用）", "Created profile \"{{name}}\" ({{n}} app(s))", &[("name", &disp_name), ("n", &procs.len().to_string())])
                                    };
                                    this.invoke_host_action_and_refresh("keyboardRemapper.updateSettings", json!({ "appProfiles": next }), toast, "keyboard_remapper", cx);
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// 跨方案导入规则面板（选来源方案 -> 勾选单条或全部规则 -> 自动跳过触发键冲突并反馈条数）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rm_import_rules_panel(
        &mut self,
        scope_idx: usize,
        active_tab: &'static str,
        active_rules: &[Value],
        global_key_rules: &[Value],
        global_sc_rules: &[Value],
        global_caps_rules: &[Value],
        app_profiles: &[Value],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.ui_flags.get(UI_FLAG_IMPORT_OPEN).copied().unwrap_or(false) {
            return None;
        }
        let sources: Vec<(usize, String, Vec<Value>)> = (0..=app_profiles.len())
            .filter(|&si| si != scope_idx)
            .map(|si| (si, scope_display_label(si, app_profiles), scope_rules_for_tab(si, active_tab, global_key_rules, global_sc_rules, global_caps_rules, app_profiles)))
            .collect();
        if sources.is_empty() { return None; }

        let selected_src_idx = self.ui_strings.get(UI_STR_IMPORT_SRC).and_then(|s| s.parse::<usize>().ok())
            .filter(|idx| sources.iter().any(|(si, _, _)| si == idx))
            .unwrap_or_else(|| sources.iter().find(|(_, _, r)| !r.is_empty()).map(|(si, _, _)| *si).unwrap_or(sources[0].0));
        let (_, src_name, src_rules) = sources.iter().find(|(si, _, _)| *si == selected_src_idx).cloned().unwrap_or_else(|| sources[0].clone());

        let conflict_flags: Vec<bool> = src_rules.iter().map(|r| {
            let t = rule_trigger_key(r);
            !t.is_empty() && active_rules.iter().any(|cur| rule_trigger_key(cur).eq_ignore_ascii_case(&t))
        }).collect();
        let non_conflict: std::collections::HashSet<usize> = conflict_flags.iter().enumerate().filter_map(|(i, &dup)| (!dup).then_some(i)).collect();
        let selected_set: std::collections::HashSet<usize> = match self.ui_strings.get(UI_STR_IMPORT_SEL) {
            Some(raw) => parse_selected_indices(raw, src_rules.len()).into_iter().filter(|i| non_conflict.contains(i)).collect(),
            None => non_conflict.clone(),
        };

        let (domains_snap, active_rules_imp, profs_imp, src_rules_imp) = (self.domains.clone(), active_rules.to_vec(), app_profiles.to_vec(), src_rules.clone());
        let (selected_imp, non_conflict_all) = (selected_set.clone(), non_conflict.clone());
        let (non_conflict_cnt, conflict_cnt, chosen_cnt) = (non_conflict.len(), src_rules.len().saturating_sub(non_conflict.len()), selected_set.len());

        Some(
            group_panel_box(pal, true)
                .child(
                    h_dir().w_full().items_center().justify_between().gap(px(8.0))
                        .child(
                            h_dir().gap(px(6.0)).items_center()
                                .child(lucide_svg("folder-input", 14.0).text_color(pal.accent_text))
                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_primary).child(i18n::t_or("", "从其他方案导入规则", "Import Rules from Another Profile"))),
                        )
                        .child(
                            std_button("rm-imp-close", i18n::t_or("", "取消", "Cancel"), BTN_H_COMPACT).ghost()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_flags.insert(UI_FLAG_IMPORT_OPEN.into(), false);
                                    this.ui_strings.remove(UI_STR_IMPORT_SEL);
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    h_dir().w_full().min_w_0().flex_wrap().items_center().gap(px(5.0))
                        .child(muted_caption(i18n::t_or("", "选择来源方案：", "Source profile:"), pal))
                        .children(sources.iter().map(|(si, lbl, rlist)| {
                            let target_si = *si;
                            selectable_chip(SharedString::from(format!("rm-imp-src-{si}")), format!("{lbl} ({})", rlist.len()), target_si == selected_src_idx, pal)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_strings.insert(UI_STR_IMPORT_SRC.into(), target_si.to_string());
                                    this.ui_strings.remove(UI_STR_IMPORT_SEL);
                                    cx.notify();
                                }))
                        })),
                )
                .child(if src_rules.is_empty() {
                    div().px(px(10.0)).py(px(10.0)).rounded(px(R_CONTROL)).bg(pal.surface_bg)
                        .child(muted_caption(fmt_bilingual("「{{name}}」在当前分类下暂无可导入的规则", "\"{{name}}\" has no rules in this category", &[("name", &src_name)]), pal))
                        .into_any_element()
                } else {
                    v_flex().w_full().min_w_0().gap(px(6.0))
                        .child(
                            h_dir().w_full().items_center().justify_between().flex_wrap().gap(px(6.0))
                                .child(muted_caption(
                                    fmt_bilingual("共 {{total}} 条，可导入 {{ok}} 条（{{dup}} 条触发键冲突已跳过）", "{{total}} total, {{ok}} importable ({{dup}} conflict(s) skipped)", &[("total", &src_rules.len().to_string()), ("ok", &non_conflict_cnt.to_string()), ("dup", &conflict_cnt.to_string())]),
                                    pal,
                                ))
                                .child(
                                    h_dir().gap(px(5.0)).items_center()
                                        .child(
                                            std_button("rm-imp-sel-all", i18n::t_or("", "全选可导入", "Select All"), 24.0).outline()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert(UI_STR_IMPORT_SEL.into(), encode_selected_indices(&non_conflict_all));
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            std_button("rm-imp-sel-none", i18n::t_or("", "清空", "Clear"), 24.0).ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_strings.insert(UI_STR_IMPORT_SEL.into(), String::new());
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        .child(
                            v_flex().w_full().min_w_0().max_h(px(220.0)).overflow_y_scrollbar().p(px(6.0))
                                .rounded(px(R_CONTROL)).bg(pal.surface_bg).border_1().border_color(pal.border_hairline).gap(px(4.0))
                                .children(src_rules.iter().enumerate().map(|(ri, rule)| {
                                    let (is_dup, is_sel) = (conflict_flags[ri], !conflict_flags[ri] && selected_set.contains(&ri));
                                    let trig = rule_trigger_key(rule);
                                    let ttype = rule.get("targetType").and_then(Value::as_str).unwrap_or("key");
                                    let summary = super::keyboard_remapper::format_remap_target_summary(rule, &domains_snap);
                                    let set_toggle = selected_set.clone();
                                    h_dir()
                                        .id(SharedString::from(format!("rm-imp-row-{selected_src_idx}-{ri}")))
                                        .w_full().min_w_0().px(px(7.0)).py(px(5.0)).rounded(px(R_CONTROL)).items_center().gap(px(7.0))
                                        .bg(if is_sel { pal.accent_soft } else { pal.surface_bg })
                                        .when(!is_dup, |el| {
                                            el.cursor_pointer().hover(move |s| s.bg(pal.wash)).on_click(cx.listener(move |this, _, _, cx| {
                                                let mut next_set = set_toggle.clone();
                                                if !next_set.remove(&ri) { next_set.insert(ri); }
                                                this.ui_strings.insert(UI_STR_IMPORT_SEL.into(), encode_selected_indices(&next_set));
                                                cx.notify();
                                            }))
                                        })
                                        .child(
                                            div().size(px(16.0)).flex_shrink_0().rounded(px(4.0)).border_1()
                                                .border_color(if is_sel { pal.accent } else { pal.border_subtle })
                                                .bg(if is_sel { pal.accent } else { pal.surface_elevated })
                                                .flex().items_center().justify_center()
                                                .when(is_sel, |b| b.child(lucide_svg("check", 11.0).text_color(rgb(0xFFFFFF)))),
                                        )
                                        .child(match active_tab {
                                            "caps" => kbd_combo(&format!("Caps+{trig}"), pal),
                                            "shortcut" => kbd_combo(&trig, pal),
                                            _ => kbd_cap(trig, pal),
                                        })
                                        .child(lucide_svg(icon_chevron_forward(), 12.0).text_color(pal.text_muted))
                                        .child(micro_tag(super::keyboard_remapper::remap_target_type_label(ttype), !is_dup, pal))
                                        .child(
                                            div().flex_1().min_w_0().truncate()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                                .text_color(if is_dup { pal.text_muted } else { pal.text_primary })
                                                .child(summary),
                                        )
                                        .when(is_dup, |r| r.child(micro_tag(i18n::t_or_str("", "已存在 · 跳过", "Conflict · Skip"), false, pal)))
                                })),
                        )
                        .child(
                            h_dir().w_full().justify_end().items_center().gap(px(8.0)).child(
                                std_button("rm-imp-confirm", fmt_bilingual("导入所选 ({{n}} 条)", "Import Selected ({{n}})", &[("n", &chosen_cnt.to_string())]), BTN_H_COMPACT)
                                    .primary().disabled(chosen_cnt == 0).icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let picked: Vec<Value> = src_rules_imp.iter().enumerate().filter(|(i, _)| selected_imp.contains(i)).map(|(_, r)| r.clone()).collect();
                                        let (merged, imported, skipped) = merge_rules_skip_conflicts(&active_rules_imp, &picked, active_tab, next_rule_id_suffix());
                                        if imported == 0 {
                                            this.toast_text = Some((i18n::t_or_str("", "未导入新规则（所选触发键均已存在）", "No new rules imported (all triggers already exist)"), false));
                                            cx.notify();
                                            return;
                                        }
                                        this.ui_flags.insert(UI_FLAG_IMPORT_OPEN.into(), false);
                                        this.ui_strings.remove(UI_STR_IMPORT_SEL);
                                        let patch = build_remap_rules_patch(scope_idx, active_tab, merged, &profs_imp);
                                        let msg = if skipped > 0 {
                                            fmt_bilingual("已导入 {{imported}} 条规则（跳过 {{skipped}} 条冲突）", "Imported {{imported}} rule(s) ({{skipped}} skipped)", &[("imported", &imported.to_string()), ("skipped", &skipped.to_string())])
                                        } else {
                                            fmt_bilingual("已成功导入 {{imported}} 条规则", "Imported {{imported}} rule(s)", &[("imported", &imported.to_string())])
                                        };
                                        this.invoke_host_action_and_refresh("keyboardRemapper.updateSettings", patch, msg, "keyboard_remapper", cx);
                                    })),
                            ),
                        )
                        .into_any_element()
                })
                .into_any_element(),
        )
    }

    /// 单条规则原地展开的「复制到其他方案」目标选择条（纯静态关联方法，规则循环内零借用冲突）
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_rm_rule_copy_target_bar(
        row_key: &str,
        active_copy_row_key: &str,
        rule: &Value,
        scope_idx: usize,
        active_tab: &'static str,
        global_key_rules: &[Value],
        global_sc_rules: &[Value],
        global_caps_rules: &[Value],
        app_profiles: &[Value],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if active_copy_row_key != row_key || app_profiles.is_empty() {
            return None;
        }
        let trig = rule_trigger_key(rule);
        let targets: Vec<(usize, String, bool)> = (0..=app_profiles.len())
            .filter(|&d| d != scope_idx)
            .map(|dest_idx| {
                let dest_rules = scope_rules_for_tab(dest_idx, active_tab, global_key_rules, global_sc_rules, global_caps_rules, app_profiles);
                let exists = !trig.is_empty() && dest_rules.iter().any(|r| rule_trigger_key(r).eq_ignore_ascii_case(&trig));
                (dest_idx, scope_display_label(dest_idx, app_profiles), exists)
            })
            .collect();

        let (g_key_all, g_sc_all, g_caps_all, profs_all) = (global_key_rules.to_vec(), global_sc_rules.to_vec(), global_caps_rules.to_vec(), app_profiles.to_vec());
        let (rule_clone, row_key_owned) = (rule.clone(), row_key.to_string());

        Some(
            h_dir()
                .w_full().min_w_0().mt(px(6.0)).px(px(10.0)).py(px(7.0))
                .rounded(px(R_CONTROL)).bg(pal.surface_elevated).border_1().border_color(pal.accent_border)
                .items_center().flex_wrap().gap(px(6.0))
                .child(lucide_svg("copy", 12.5).text_color(pal.accent_text))
                .child(div().flex_shrink_0().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child(i18n::t_or("", "复制到其他方案：", "Copy to profile:")))
                .children(targets.into_iter().map(|(dest_idx, dest_lbl, exists)| {
                    let (g_k, g_s, g_c, profs_c, r_src) = (g_key_all.clone(), g_sc_all.clone(), g_caps_all.clone(), profs_all.clone(), rule_clone.clone());
                    let dest_name = dest_lbl.clone();
                    let chip_lbl = if exists { fmt_bilingual("{{name}} (已存在)", "{{name}} (Exists)", &[("name", &dest_lbl)]) } else { dest_lbl };
                    selectable_chip(SharedString::from(format!("rm-cp-dest-{row_key_owned}-{dest_idx}")), chip_lbl, false, pal)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let dest_rules = scope_rules_for_tab(dest_idx, active_tab, &g_k, &g_s, &g_c, &profs_c);
                            match copy_single_rule_to_list(&dest_rules, &r_src, active_tab, next_rule_id_suffix()) {
                                Ok(next_rules) => {
                                    let trig_s = rule_trigger_key(&r_src);
                                    this.ui_strings.remove(UI_STR_COPY_RULE_KEY);
                                    let patch = build_remap_rules_patch(dest_idx, active_tab, next_rules, &profs_c);
                                    this.invoke_host_action_and_refresh(
                                        "keyboardRemapper.updateSettings", patch,
                                        fmt_bilingual("已将规则「{{trig}}」复制到「{{dest}}」", "Copied rule \"{{trig}}\" to \"{{dest}}\"", &[("trig", &trig_s), ("dest", &dest_name)]),
                                        "keyboard_remapper", cx,
                                    );
                                }
                                Err(conflict) => {
                                    this.toast_text = Some((
                                        fmt_bilingual("目标方案「{{dest}}」已存在触发键「{{trig}}」，已跳过未覆盖", "Profile \"{{dest}}\" already has trigger \"{{trig}}\" (skipped)", &[("dest", &dest_name), ("trig", &conflict)]),
                                        true,
                                    ));
                                    cx.notify();
                                }
                            }
                        }))
                }))
                .child(
                    std_button(SharedString::from(format!("rm-cp-cancel-{row_key_owned}")), i18n::t_or("", "取消", "Cancel"), 24.0).ghost()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings.remove(UI_STR_COPY_RULE_KEY);
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod keyboard_remapper_groups_tests {
    use super::*;

    #[test]
    fn profile_process_names_supports_multi_array_and_legacy_fallback() {
        let multi = json!({
            "processName": "old.exe",
            "processNames": ["C:\\VSCode\\Code.EXE", "notepad++.exe", "CODE.exe", "  ", "cursor.exe"]
        });
        assert_eq!(profile_process_names(&multi), vec!["code.exe", "notepad++.exe", "cursor.exe"]);

        let legacy = json!({ "processName": "D:\\Tools\\WeChat.EXE" });
        assert_eq!(profile_process_names(&legacy), vec!["wechat.exe"]);

        let empty_arr_fallback = json!({ "processName": "Chrome.exe", "processNames": [] });
        assert_eq!(profile_process_names(&empty_arr_fallback), vec!["chrome.exe"]);
    }

    #[test]
    fn multi_process_input_add_remove_and_toggle_deduplicate_cleanly() {
        let parsed = parse_multi_process_input(
            "code.exe, notepad++.exe cursor.exe；CODE.EXE\n\"C:\\Program Files\\Sublime Text\\sublime_text.exe\"",
        );
        assert_eq!(parsed, vec!["code.exe", "notepad++.exe", "cursor.exe", "sublime_text.exe"]);

        let (merged, added, dup) = merge_profile_process_names(
            &["code.exe".to_string(), "notepad++.exe".to_string()],
            &["CODE.EXE".to_string(), "cursor.exe".to_string(), "typora.exe".to_string()],
        );
        assert_eq!(added, 2);
        assert_eq!(dup, 1);
        assert_eq!(merged, vec!["code.exe", "notepad++.exe", "cursor.exe", "typora.exe"]);

        let after_rm = remove_profile_process_name(&["code.exe".into(), "cursor.exe".into()], "CODE.EXE");
        assert_eq!(after_rm, Some(vec!["cursor.exe".to_string()]));
        assert_eq!(remove_profile_process_name(&["cursor.exe".into()], "cursor.exe"), None);

        let toggled = toggle_process_in_list(&["code.exe".into()], "cursor.exe");
        assert_eq!(toggled, vec!["code.exe", "cursor.exe"]);
        assert_eq!(toggle_process_in_list(&toggled, "CODE.EXE"), vec!["cursor.exe"]);

        let mut prof = json!({ "id": "p1", "name": "Editors" });
        set_profile_process_names(&mut prof, vec!["Code.exe".into(), "notepad++.exe".into(), "code.exe".into()]);
        assert_eq!(prof["processName"], json!("code.exe"));
        assert_eq!(prof["processNames"], json!(["code.exe", "notepad++.exe"]));
    }

    #[test]
    fn cross_profile_single_copy_and_batch_import_skip_trigger_conflicts_and_rekey_ids() {
        let dest = vec![json!({ "id": "k-1", "trigger": "F13", "targetType": "key", "targetValue": "F14", "enabled": true })];
        let dup_rule = json!({ "id": "src-1", "trigger": "f13", "targetType": "key", "targetValue": "F15", "enabled": true });
        let ok_rule = json!({ "id": "src-2", "trigger": "F16", "targetType": "combo", "targetValue": "Ctrl+S", "enabled": true });

        assert_eq!(copy_single_rule_to_list(&dest, &dup_rule, "key", 100), Err("f13".to_string()));

        let copied = copy_single_rule_to_list(&dest, &ok_rule, "key", 100).expect("should copy");
        assert_eq!(copied.len(), 2);
        assert_eq!(copied[1]["trigger"], json!("F16"));
        assert_ne!(copied[1]["id"], json!("src-2"));

        let incoming_batch = vec![
            dup_rule,
            ok_rule,
            json!({ "id": "src-3", "trigger": "F17", "targetType": "disabled", "targetValue": "", "enabled": true }),
        ];
        let (merged, imported, skipped) = merge_rules_skip_conflicts(&dest, &incoming_batch, "key", 200);
        assert_eq!(imported, 2);
        assert_eq!(skipped, 1);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0]["targetValue"], json!("F14"));
        assert_eq!(merged[1]["trigger"], json!("F16"));
        assert_eq!(merged[2]["trigger"], json!("F17"));
        assert_ne!(merged[1]["id"], merged[2]["id"]);

        let (ck, cs, cc) = clone_all_scope_rules_for_new_profile(&dest, &incoming_batch[1..2], &incoming_batch[2..3], 300);
        assert_eq!(ck.len(), 1);
        assert_eq!(cs.len(), 1);
        assert_eq!(cc.len(), 1);
        assert_ne!(ck[0]["id"], dest[0]["id"]);
        assert_ne!(cs[0]["id"], incoming_batch[1]["id"]);
        assert_ne!(cc[0]["id"], incoming_batch[2]["id"]);

        let s1 = next_rule_id_suffix();
        let s2 = next_rule_id_suffix();
        let s3 = next_rule_id_suffix();
        assert!(s1 > 0 && s2 > s1 && s3 > s2, "rule ID suffixes must be strictly monotonic");
    }
}
