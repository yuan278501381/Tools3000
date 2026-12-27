// ─────────────────────────────────────────────────────────────────────────────
// search/actions.rs — 搜索交互命令、偏好更新、文件动作与键盘快捷键总控
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SearchAppView {
    pub(super) fn save_settings_patch(&self, patch: Value) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.saveSettings", patch);
        }
    }

    pub(super) fn adjust_ui_scale_shortcut(
        &mut self,
        delta: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next_pref = tools3000_design_tokens::ui_scale::step_ui_scale_pref(
            current_ui_scale_factor(),
            delta,
        );
        apply_appearance_ui_scale_update(&next_pref, Some(window), cx);
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "general.updateSettings",
                json!({ "uiScale": next_pref }),
            );
        }
        self.action_notice = Some(format_ui_scale_toast_label(
            &next_pref,
            current_ui_scale_factor(),
        ));
        cx.notify();
    }

    // ── 窗口隐藏/置顶/占位符/导航辅助 ────────────────────────────────────────

    pub(super) fn dismiss_search_window(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.mark_window_hidden_state(cx);
        // 统一先温和隐藏（保留热 SwapChain 供连续呼出 0ms 瞬弹），超时由 memory_governor 按 SSD 180s / HDD 600s 自动回收；
        // 若用户开启「搜索窗口常驻秒开」，memory_governor 永不销毁。
        hide_own_window_by_title(SEARCH_WINDOW_TITLE);
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "quicklook",
                "quicklook.syncSearchState",
                json!({ "visible": false, "hwnd": 0 }),
            );
        }
    }

    pub(super) fn sync_input_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = if let Some(ref scope) = self.folder_scope {
            let dir_lbl = folder_scope_display_label(scope);
            i18n::tr_zh_fmt_str(
                "在「{{dir}}」目录中搜索文件或内容（空输入按退格键退出目录限定）",
                &[("dir", dir_lbl.as_str())],
            )
        } else if self.search_mode == "content" {
            i18n::tr_zh_str("全文内容穿透搜索（支持代码、Office、WPS、PDF 与配置文件）")
        } else if self.search_mode == "both" {
            i18n::tr_zh_str("智能混合搜索（文件名 + 全文正文同步检索）")
        } else {
            let (hint_zh, hint_en) = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == self.category)
                .map(|c| c.placeholder_hint)
                .unwrap_or(SEARCH_CATEGORIES[0].placeholder_hint);
            i18n::t_or_str("", hint_zh, hint_en)
        };
        self.query_input.update(cx, |st, cx| {
            st.set_placeholder(placeholder, window, cx);
        });
    }

    pub(super) fn sync_all_input_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_input_placeholder(window, cx);
        self.rename_input
            .update(cx, |st, cx| st.set_placeholder(i18n::tr_zh_str("输入新名称…"), window, cx));
        self.prop_search_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("过滤 48+ 扩展属性或输入任意 System.* 规范名（如 System.Author）…"),
                window,
                cx,
            );
        });
        self.pin_name_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedNamePlaceholder",
                    "例如：项目设计稿 / 最近日志…",
                    "e.g. Monthly reports, Project docs...",
                ),
                window,
                cx,
            );
        });
        self.pin_query_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedQueryPlaceholder",
                    "例如：*.psd 或 content:合同（可留空）",
                    "e.g. *.psd or content:contract (optional)",
                ),
                window,
                cx,
            );
        });
        self.pin_folder_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.pinnedFolderPlaceholder",
                    "例如：D:\\Work（可留空全盘）",
                    "e.g. D:\\Work (leave blank for all drives)",
                ),
                window,
                cx,
            );
        });
        self.custom_fmt_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::t_or_str(
                    "search.formatInputPlaceholder",
                    "逗号或空格批量添加后缀，如 ps1, ch, log2…",
                    "Comma or space separated extensions, e.g. ps1, ch, log2...",
                ),
                window,
                cx,
            );
        });
        self.bm_folder_exclude_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("输入书签文件夹名，如 书签栏/工作 或 Edge:临时"),
                window,
                cx,
            );
        });
        self.excl_folder_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("输入或粘贴目录路径后按回车添加排除，如 D:\\Temp"),
                window,
                cx,
            );
        });
        self.excl_file_pattern_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("输入扩展名或文件名模式后回车，如 tmp / *.bak / ~$*"),
                window,
                cx,
            );
        });
        self.web_eng_name_input.update(cx, |st, cx| {
            st.set_placeholder(i18n::tr_zh_str("例如：NPM / DeepSeek / 内网 Wiki"), window, cx);
        });
        self.web_eng_kw_input
            .update(cx, |st, cx| st.set_placeholder(i18n::tr_zh_str("如 npm / ds"), window, cx));
        self.pitem_title_input.update(cx, |st, cx| {
            st.set_placeholder(i18n::tr_zh_str("例如：EditPlus / 常用项目目录"), window, cx);
        });
        self.pitem_target_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("选择或输入 .exe / .lnk / 文件 / 文件夹路径"),
                window,
                cx,
            );
        });
        self.pitem_keywords_input.update(cx, |st, cx| {
            st.set_placeholder(
                i18n::tr_zh_str("例如：edit, ep（精确输入时置顶直达）"),
                window,
                cx,
            );
        });
        self.pitem_args_input.update(cx, |st, cx| {
            st.set_placeholder(i18n::tr_zh_str("可选，例如 --incognito"), window, cx);
        });
        self.pcat_name_input.update(cx, |st, cx| {
            st.set_placeholder(i18n::tr_zh_str("例如：开发工具 / 常用办公"), window, cx);
        });
    }

    /// 返回全部 14 个分类（按用户排序，不剔除隐藏项；供设置抽屉勾选管理使用）
    pub(super) fn all_ordered_categories(&self) -> Vec<CategorySpec> {
        let mut out = Vec::with_capacity(SEARCH_CATEGORIES.len());
        for cid in &self.settings.category_order {
            if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == cid.as_str()) {
                out.push(*spec);
            }
        }
        for spec in SEARCH_CATEGORIES {
            if !out.iter().any(|c| c.id == spec.id) {
                out.push(*spec);
            }
        }
        out
    }

    /// 返回当前可见的有序分类（自动剔除 `hidden_categories`，`all` 永不隐藏）
    pub(super) fn ordered_categories(&self) -> Vec<CategorySpec> {
        self.all_ordered_categories()
            .into_iter()
            .filter(|c| {
                c.id == "all"
                    || !self
                        .settings
                        .hidden_categories
                        .iter()
                        .any(|h| h.eq_ignore_ascii_case(c.id))
            })
            .collect()
    }

    pub(super) fn set_search_mode(&mut self, mode: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_mode == mode {
            return;
        }
        self.search_mode = mode;
        self.settings.default_search_mode = mode.to_string();
        self.save_settings_patch(json!({
            "defaultSearchMode": mode,
            "uiPreferences": { "searchMode": mode }
        }));
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    pub(super) fn set_category(
        &mut self,
        cat: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_apply_default_scope_on_settings_sync = false;
        self.last_applied_launch_scope = None;
        let prev_cat = self.category;
        // 若从「文档」或「代码」直切「全文」，保留子范围（如「全文 · 文档」）
        if cat == "content" {
            if prev_cat == "doc" || prev_cat == "code" {
                self.content_sub_scope = Some(prev_cat);
            } else if prev_cat != "content" {
                self.content_sub_scope = None;
            }
        } else {
            self.content_sub_scope = None;
        }

        // 剥离输入开头的旧分类前缀（避免 `cmd:` 切到 `doc` 时残留 `cmd:`）
        let cleaned = strip_leading_category_prefix(&self.query);
        if cleaned != self.query {
            self.query = cleaned.clone();
            self.query_input.update(cx, |st, cx| {
                st.set_value(cleaned, window, cx);
            });
        }

        self.category = cat;
        self.selected_idx = None;
        if (cat == "app" || cat == "bookmark" || cat == "system") && self.folder_scope.is_some() {
            self.folder_scope = None;
        }
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
    }

    pub(super) fn effective_action_idx(&self) -> Option<usize> {
        if let Some(sel) = self.selected_idx {
            Some(sel)
        } else if self.has_any_rows() {
            Some(0)
        } else {
            None
        }
    }

    pub(super) fn move_selection_wrapped(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.total_row_count();
        if len == 0 {
            self.selected_idx = None;
            return;
        }
        match self.selected_idx {
            None => {
                let next = if delta >= 0 { 0 } else { len - 1 };
                self.selected_idx = Some(next);
                self.ensure_row_visible_vscroll(next);
                self.list_scroll_handle.scroll_to_item(next);
            }
            Some(0) if delta < 0 => {
                // 在第 0 行按 ↑ 温和退回“无选中态”，此时再次按 Alt+Space 可直接关闭搜索窗
                self.selected_idx = None;
            }
            Some(cur) => {
                let next = ((cur as isize + delta).rem_euclid(len as isize)) as usize;
                self.selected_idx = Some(next);
                self.ensure_row_visible_vscroll(next);
                self.list_scroll_handle.scroll_to_item(next);
            }
        }
        cx.notify();
    }

    pub(super) fn move_selection_clamped(&mut self, target: usize, cx: &mut Context<Self>) {
        let len = self.total_row_count();
        if len == 0 {
            self.selected_idx = None;
            return;
        }
        let next = target.min(len - 1);
        self.selected_idx = Some(next);
        self.ensure_row_visible_vscroll(next);
        self.list_scroll_handle.scroll_to_item(next);
        cx.notify();
    }

    pub(super) fn toggle_pinned(&mut self, cx: &mut Context<Self>) {
        self.pinned = !self.pinned;
        let next = self.pinned;
        apply_local_window_topmost(next);
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.setPinned", json!({ "pinned": next }));
        }
        self.action_notice = Some(if next {
            i18n::tr_zh_str("搜索窗口已置顶")
        } else {
            i18n::tr_zh_str("已取消搜索窗口置顶")
        });
        cx.notify();
    }

    pub(super) fn toggle_live_refresh(&mut self, cx: &mut Context<Self>) {
        self.settings.live_refresh_enabled = !self.settings.live_refresh_enabled;
        let next = self.settings.live_refresh_enabled;
        if next {
            self.last_index_generation = None;
        }
        self.save_settings_patch(json!({ "liveRefreshEnabled": next }));
        self.action_notice = Some(if next {
            i18n::tr_zh_str("已开启 Live Watch 实时变动监控")
        } else {
            i18n::tr_zh_str("已暂停 Live Watch 实时监控")
        });
        cx.notify();
    }

    pub(super) fn rebuild_index(&mut self, cx: &mut Context<Self>) {
        if self.rebuilding_index || self.db_stats.rebuild_in_progress {
            self.action_notice = Some(i18n::tr_zh_str("全盘索引正在后台重建中，请稍候…"));
            cx.notify();
            return;
        }
        if !is_ipc_connected() {
            self.action_notice = Some(i18n::tr_zh_str("重建索引需联机主引擎运行"));
            cx.notify();
            return;
        }
        self.rebuilding_index = true;
        self.action_notice = Some(i18n::tr_zh_str("已触发全盘索引后台重建…"));
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.rebuildIndex", json!({}), move |_| {
            Self::push_async(
                &q,
                AsyncUiUpdate::ActionNotice(i18n::tr_zh_str(
                    "全盘索引重建指令已受理，完成后自动刷新",
                )),
            );
        });
        self.fetch_db_stats(cx);
        cx.notify();
    }

    pub(super) fn rebuild_search_index(&mut self, cx: &mut Context<Self>) {
        self.rebuild_index(cx);
    }

    pub(super) fn active_syntax_completion(&self) -> Option<SyntaxCompletionState> {
        if self.syntax_help_open
            || self.history_dropdown_open
            || self.prefs_drawer_open
            || self.pinned_popover_open
            || self.query == self.syntax_completion_dismissed_query
        {
            return None;
        }
        compute_syntax_completions(&self.query)
    }

    pub(super) fn apply_syntax_completion_item(
        &mut self,
        state: &SyntaxCompletionState,
        item: &SyntaxCompletionItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next = apply_syntax_completion_to_query(&self.query, state, item);
        self.query = next.clone();
        self.syntax_completion_idx = 0;
        self.syntax_completion_dismissed_query.clear();
        self.selected_idx = None;
        self.query_input.update(cx, |st, cx| {
            st.set_value(next, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    pub(super) fn toggle_excluded_bookmark_browser(&mut self, browser: &str, cx: &mut Context<Self>) {
        let trimmed = browser.trim();
        if trimmed.is_empty() {
            return;
        }
        if let Some(pos) = self
            .settings
            .excluded_bookmark_browsers
            .iter()
            .position(|b| b.eq_ignore_ascii_case(trimmed))
        {
            self.settings.excluded_bookmark_browsers.remove(pos);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已恢复显示「{{name}}」书签",
                &[("name", trimmed)],
            ));
        } else {
            self.settings.excluded_bookmark_browsers.push(trimmed.to_string());
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已隐藏来自「{{name}}」的书签（可在设置→书签来源恢复）",
                &[("name", trimmed)],
            ));
        }
        self.save_settings_patch(json!({
            "excludedBookmarkBrowsers": self.settings.excluded_bookmark_browsers
        }));
        self.trigger_search(cx);
    }

    pub(super) fn exclude_bookmark_folder_rule(&mut self, rule: String, cx: &mut Context<Self>) {
        let trimmed = rule.trim().trim_matches('/').trim_matches('\\').to_string();
        if trimmed.is_empty() {
            return;
        }
        if !self
            .settings
            .excluded_bookmark_folders
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&trimmed))
        {
            self.settings.excluded_bookmark_folders.push(trimmed.clone());
            self.save_settings_patch(json!({
                "excludedBookmarkFolders": self.settings.excluded_bookmark_folders
            }));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已排除书签文件夹「{{name}}」（可在设置→书签来源恢复）",
                &[("name", trimmed.as_str())],
            ));
            self.trigger_search(cx);
        } else {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "书签文件夹「{{name}}」已在排除列表中",
                &[("name", trimmed.as_str())],
            ));
            cx.notify();
        }
    }

    pub(super) fn add_excluded_bookmark_folder_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.bm_folder_exclude_input.read(cx).value().to_string();
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.bm_folder_exclude_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.exclude_bookmark_folder_rule(trimmed, cx);
    }

    pub(super) fn remove_excluded_bookmark_folder(&mut self, rule: &str, cx: &mut Context<Self>) {
        let before = self.settings.excluded_bookmark_folders.len();
        self.settings
            .excluded_bookmark_folders
            .retain(|x| !x.eq_ignore_ascii_case(rule));
        if self.settings.excluded_bookmark_folders.len() != before {
            self.save_settings_patch(json!({
                "excludedBookmarkFolders": self.settings.excluded_bookmark_folders
            }));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已恢复书签文件夹「{{name}}」",
                &[("name", rule)],
            ));
            self.trigger_search(cx);
        }
    }

    pub(super) fn apply_syntax_example(
        &mut self,
        syntax: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.syntax_help_open = false;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.selected_idx = None;
        self.query = syntax.to_string();
        let val = syntax.to_string();
        self.query_input.update(cx, |st, cx| {
            st.set_value(val, window, cx);
            st.focus(window, cx);
        });
        self.trigger_search(cx);
    }

    /// 3 态列头点击排序：默认方向 -> 反向 -> 恢复相关度默认排序
    pub(super) fn cycle_column_sort(&mut self, field: &str, cx: &mut Context<Self>) {
        let canonical = canonical_sort_field(field);
        if canonical == "relevance" {
            self.reset_sort_to_relevance(cx);
            return;
        }
        let default_dir = default_sort_direction_for_field(&canonical);
        if self.settings.sort_field == canonical {
            if self.settings.sort_direction == default_dir {
                self.settings.sort_direction = if default_dir == "desc" { "asc" } else { "desc" };
            } else {
                // 第 3 次点击恢复默认相关度排序！
                self.reset_sort_to_relevance(cx);
                return;
            }
        } else {
            self.settings.sort_field = canonical;
            self.settings.sort_direction = default_dir;
        }
        self.apply_sort_change(cx);
    }

    pub(super) fn reset_sort_to_relevance(&mut self, cx: &mut Context<Self>) {
        if self.settings.sort_field == "relevance" {
            return;
        }
        self.settings.sort_field = "relevance".into();
        self.settings.sort_direction = "desc";
        self.apply_sort_change(cx);
    }

    pub(super) fn apply_sort_change(&mut self, cx: &mut Context<Self>) {
        self.save_settings_patch(json!({
            "uiPreferences": {
                "sortField": self.settings.sort_field,
                "sortDirection": self.settings.sort_direction,
            }
        }));
        if self.viewport.active
            && self.viewport.session_id != 0
            && is_ipc_connected()
            && is_server_sortable_field(&self.settings.sort_field)
        {
            // 服务端全量全局排序（对全部几百万/千万条记录排序，而非仅排本地缓存页）
            self.trigger_search(cx);
            return;
        }
        if self.viewport.active && self.viewport.session_id == 0 {
            if let Some(page0) = self.viewport.pages.get_mut(&0) {
                sort_hits(
                    page0,
                    &self.settings.sort_field,
                    self.settings.sort_direction,
                    &self.prop_cache,
                );
            }
        } else {
            sort_hits(
                &mut self.results,
                &self.settings.sort_field,
                self.settings.sort_direction,
                &self.prop_cache,
            );
        }
        self.selected_idx = None;
        self.vscroll_row_pos = 0.0;
        self.var_vscroll_px = 0.0;
        cx.notify();
    }

    pub(super) fn set_density(&mut self, density: &'static str, cx: &mut Context<Self>) {
        self.settings.density = density;
        self.save_settings_patch(json!({
            "uiPreferences": { "density": density }
        }));
        cx.notify();
    }

    pub(super) fn toggle_window_maximize(&mut self, cx: &mut Context<Self>) {
        // 严格采用异步 ShowWindowAsync，绝不在持 AppCell 锁栈内同步触发 WM_SIZE 导致 SwapChain 变形！
        let now_max = toggle_own_window_maximized(SEARCH_WINDOW_TITLE);
        self.action_notice = Some(if now_max {
            i18n::tr_zh_str("已铺满当前显示器工作区 (再按 F11 还原)")
        } else {
            i18n::tr_zh_str("已还原搜索窗口尺寸")
        });
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            save_search_window_placement(SEARCH_WINDOW_TITLE);
            let _ = weak.update(cx, |_this, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    /// 异步重置搜索窗口尺寸与位置至当前显示器自适应黄金比例（避免同步 SetWindowPos 重入吞 WM_SIZE）
    pub(super) fn reset_search_window_placement_async(&mut self, cx: &mut Context<Self>) {
        self.action_notice = Some(i18n::tr_zh_str("已重置为当前显示器自适应舒适尺寸并居中"));
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(24))
                .await;
            crate::window_shell::reset_search_window_placement(SEARCH_WINDOW_TITLE);
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            let _ = weak.update(cx, |_this, cx| cx.notify());
        })
        .detach();
        cx.notify();
    }

    pub(super) fn add_excluded_folder_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.excl_folder_input.read(cx).value().to_string();
        let clean = raw
            .trim()
            .trim_matches('"')
            .trim_end_matches(['\\', '/'])
            .to_string();
        if clean.is_empty() {
            return;
        }
        if self.settings.custom_excluded_paths.len() >= EXCLUDED_PATHS_MAX_ITEMS {
            let max_s = EXCLUDED_PATHS_MAX_ITEMS.to_string();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已达到自定义排除目录上限 ({{max}} 条)",
                &[("max", max_s.as_str())],
            ));
            cx.notify();
            return;
        }
        if !self
            .settings
            .custom_excluded_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&clean))
        {
            self.settings.custom_excluded_paths.push(clean.clone());
            self.save_settings_patch(json!({
                "customExcludedPaths": self.settings.custom_excluded_paths
            }));
            self.excl_folder_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已添加排除目录：{{path}}",
                &[("path", clean.as_str())],
            ));
            self.trigger_search(cx);
        } else {
            self.excl_folder_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.action_notice = Some(i18n::tr_zh_str("该目录已在排除列表中"));
            cx.notify();
        }
    }

    pub(super) fn toggle_content_format_category(
        &mut self,
        exts: &[&str],
        enable: bool,
        cx: &mut Context<Self>,
    ) {
        if enable {
            self.settings.disabled_content_formats.retain(|d| {
                !exts.iter().any(|e| d.eq_ignore_ascii_case(e))
            });
        } else {
            for &ext in exts {
                if !self
                    .settings
                    .disabled_content_formats
                    .iter()
                    .any(|d| d.eq_ignore_ascii_case(ext))
                {
                    self.settings.disabled_content_formats.push(ext.to_string());
                }
            }
        }
        self.save_settings_patch(json!({
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "disabledContentFormats": self.settings.disabled_content_formats
            }
        }));
        cx.notify();
    }

    pub(super) fn apply_name_path_width_preset(
        &mut self,
        name_w: f32,
        path_w: f32,
        cx: &mut Context<Self>,
    ) {
        self.columns_config
            .set_col_width(TableColId::Builtin(search_table::SearchColumn::Name), name_w);
        self.columns_config
            .set_col_width(TableColId::Builtin(search_table::SearchColumn::Path), path_w);
        self.columns_config.save_to_default_path();
        cx.notify();
    }

    pub(super) fn select_all_drives(&mut self, cx: &mut Context<Self>) {
        self.settings.enabled_drives.clear();
        self.save_settings_patch(json!({ "enabledDrives": "" }));
        self.trigger_search(cx);
    }

    pub(super) fn deselect_all_drives_except_first(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.drives.first() {
            self.settings.enabled_drives = vec![first.letter.clone()];
            let csv = self.settings.enabled_drives.join(",");
            self.save_settings_patch(json!({ "enabledDrives": csv }));
            self.trigger_search(cx);
        }
    }

    pub(super) fn resume_paused_content_scan(&mut self, cx: &mut Context<Self>) {
        let Some(paused) = self.content_scan_paused.take() else {
            return;
        };
        let Some(ref mut ps) = self.progressive_scan else {
            cx.notify();
            return;
        };
        ps.accumulated_ms = 0;
        ps.cursor = paused.next_cursor as u64;
        if paused.plan_id > 0 {
            ps.plan_id = paused.plan_id;
        }
        let seq = ps.seq;
        let bq = ps.backend_query.clone();
        let mode = ps.mode;
        let cursor = ps.cursor;
        let plan_id = ps.plan_id;
        let remaining = ps.target_limit.saturating_sub(self.results.len()).max(1);
        self.searching = true;
        self.dispatch_progressive_slice(seq, bq, mode, cursor, plan_id, remaining, cx);
        cx.notify();
    }

    pub(super) fn undo_last_excluded_folder(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.last_excluded_undo_path.take() else {
            return;
        };
        self.remove_excluded_folder(&path, cx);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已撤销排除目录：{{path}}",
            &[("path", path.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn remove_excluded_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        let before = self.settings.custom_excluded_paths.len();
        self.settings
            .custom_excluded_paths
            .retain(|p| !p.eq_ignore_ascii_case(path));
        if self.settings.custom_excluded_paths.len() != before {
            self.save_settings_patch(json!({
                "customExcludedPaths": self.settings.custom_excluded_paths
            }));
            self.trigger_search(cx);
        }
    }

    pub(super) fn toggle_content_format(&mut self, ext: &str, cx: &mut Context<Self>) {
        let low = ext.trim().trim_start_matches('.').to_ascii_lowercase();
        if low.is_empty() {
            return;
        }
        if let Some(pos) = self
            .settings
            .disabled_content_formats
            .iter()
            .position(|e| e.eq_ignore_ascii_case(&low))
        {
            self.settings.disabled_content_formats.remove(pos);
        } else {
            self.settings.disabled_content_formats.push(low);
        }
        self.save_settings_patch(json!({
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "disabledContentFormats": self.settings.disabled_content_formats
            }
        }));
        cx.notify();
    }

    pub(super) fn add_custom_content_format_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.custom_fmt_input.read(cx).value().to_string();
        let (added, disabled_changed) = add_custom_content_formats(
            &mut self.settings.custom_content_formats,
            &mut self.settings.disabled_content_formats,
            &raw,
        );
        if added > 0 || disabled_changed {
            self.custom_fmt_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.save_settings_patch(json!({
                "customContentFormats": self.settings.custom_content_formats,
                "disabledContentFormats": self.settings.disabled_content_formats,
                "uiPreferences": {
                    "customContentFormats": self.settings.custom_content_formats,
                    "disabledContentFormats": self.settings.disabled_content_formats,
                }
            }));
            if added > 0 {
                let added_s = added.to_string();
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已添加 {{count}} 个自定义全文检索后缀",
                    &[("count", added_s.as_str())],
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn remove_custom_content_format(&mut self, ext: &str, cx: &mut Context<Self>) {
        remove_custom_content_format_entry(
            &mut self.settings.custom_content_formats,
            &mut self.settings.disabled_content_formats,
            ext,
        );
        self.save_settings_patch(json!({
            "customContentFormats": self.settings.custom_content_formats,
            "disabledContentFormats": self.settings.disabled_content_formats,
            "uiPreferences": {
                "customContentFormats": self.settings.custom_content_formats,
                "disabledContentFormats": self.settings.disabled_content_formats,
            }
        }));
        cx.notify();
    }

    pub(super) fn reset_all_view_preferences(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search_mode = "name";
        self.settings.default_search_mode = "name".into();
        self.settings.ranking_profile = "balanced_frecency".into();
        self.settings.result_type_order = default_result_type_order();
        self.settings.disabled_result_types.clear();
        self.settings.density = "standard";
        self.settings.icon_style = "native".into();
        self.settings.empty_query_show_all = false;
        self.settings.empty_query_mode = "quick_launch".into();
        self.local_empty_query_override = Some((false, Instant::now()));
        self.settings.show_inline_snippets = true;
        self.settings.show_pinned_items_on_empty = true;
        self.settings.show_pinned_on_empty = false;
        self.settings.show_history_on_empty = false;
        self.settings.home_section_order = DEFAULT_HOME_SECTIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        self.settings.exclude_git_and_modules = true;
        self.settings.exclude_hidden = false;
        self.settings.exclude_system = false;
        self.settings.exclude_system_metadata = true;
        self.settings.hidden_categories.clear();
        self.settings.pinyin_enabled = true;
        self.settings.case_sensitive = false;
        self.settings.match_path = false;
        self.settings.auto_scope_active_folder = false;
        self.settings.explorer_type_to_search = false;
        self.settings.hide_on_open = false;
        self.settings.enable_apps_and_commands = true;
        self.settings.include_bookmarks = true;
        self.settings.web_search.enabled = true;
        self.settings.web_search.show_in_results = true;
        self.settings.enabled_drives.clear();
        self.settings.sort_field = "relevance".into();
        self.settings.sort_direction = "desc";
        self.columns_config.reset_to_default();
        self.columns_config.save_to_default_path();
        self.reset_category_order(cx);
        self.save_settings_patch(json!({
            "defaultSearchMode": "name",
            "rankingProfile": "balanced_frecency",
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": [],
            "iconStyle": "native",
            "excludeHidden": false,
            "excludeSystem": false,
            "excludeSystemMetadata": true,
            "pinyinEnabled": true,
            "caseSensitive": false,
            "matchPath": false,
            "autoScopeActiveFolder": false,
            "explorerTypeToSearch": false,
            "hideOnOpen": false,
            "enableAppsAndCommands": true,
            "includeBookmarks": true,
            "webSearch": self.settings.web_search.to_json(),
            "enabledDrives": "",
            "uiPreferences": {
                "searchMode": "name",
                "density": "standard",
                "emptyQueryMode": "quick_launch",
                "emptyQueryShowAll": false,
                "showInlineSnippets": true,
                "showPinnedOnEmpty": false,
                "showHistoryOnEmpty": false,
                "excludeGitAndModules": true,
                "excludeSystemMetadata": true,
                "hiddenCategories": [],
                "sortField": "relevance",
                "sortDirection": "desc",
            }
        }));
        self.sync_input_placeholder(window, cx);
        self.action_notice = Some(i18n::tr_zh_str(
            "已恢复全部视图、列布局与检索偏好至出厂默认",
        ));
        self.trigger_search(cx);
    }

    pub(super) fn open_prefs_drawer(&mut self, tab: Option<&'static str>, cx: &mut Context<Self>) {
        if let Some(t) = tab {
            self.prefs_active_tab = t;
        }
        // 每次打开抽屉均无条件将滚动条复位至顶部，彻底根治再次打开时顶部露出半截残影
        self.prefs_scroll_handle
            .set_offset(gpui_kit::point(px(0.0), px(0.0)));
        self.prefs_drawer_open = true;
        self.syntax_help_open = false;
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.cat_more_menu_open = false;
        self.status_menu_open = false;
        self.column_menu = None;
        if !self.settings.prefs_hint_seen {
            self.settings.prefs_hint_seen = true;
            self.save_settings_patch(json!({ "uiPreferences": { "prefsHintSeen": true } }));
        }
        self.fetch_remote_settings(false, cx);
        self.fetch_system_drives(cx);
        self.fetch_db_stats(cx);
        cx.notify();
    }

    pub(super) fn toggle_prefs_drawer(&mut self, cx: &mut Context<Self>) {
        if self.prefs_drawer_open {
            self.prefs_drawer_open = false;
            cx.notify();
        } else {
            self.open_prefs_drawer(None, cx);
        }
    }

    pub(super) fn toggle_drive_filter(&mut self, letter: &str, cx: &mut Context<Self>) {
        let all_drives: Vec<String> = self.drives.iter().map(|d| d.letter.clone()).collect();
        match toggle_drive_selection(&self.settings.enabled_drives, &all_drives, letter) {
            Ok(next) => {
                self.settings.enabled_drives = next;
                let drives_csv = self.settings.enabled_drives.join(",");
                self.save_settings_patch(json!({ "enabledDrives": drives_csv }));
                self.trigger_search(cx);
            }
            Err(notice) => {
                self.action_notice = Some(i18n::tr_zh_str(notice));
                cx.notify();
            }
        }
    }

    // ── 核心文件操作（15 项右键能力 + CSV 导出 + 重命名）────────────────────

    pub(super) fn copy_text(&mut self, text: String, notice: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.action_notice = Some(notice);
        cx.notify();
    }

    pub(super) fn copy_calc_result(&mut self, copy_equation: bool, cx: &mut Context<Self>) -> bool {
        let Some(calc) = self.calc_result.clone() else {
            return false;
        };
        let (val, note, badge) = if copy_equation {
            (
                calc.equation_text.clone(),
                i18n::tr_zh_fmt_str(
                    "已复制完整等式：{{eq}}",
                    &[("eq", calc.equation_text.as_str())],
                ),
                i18n::tr_zh_str("已复制等式"),
            )
        } else {
            (
                calc.copy_value.clone(),
                i18n::tr_zh_fmt_str(
                    "已复制计算结果：{{val}}",
                    &[("val", calc.display_value.as_str())],
                ),
                i18n::tr_zh_str("已复制"),
            )
        };
        cx.write_to_clipboard(ClipboardItem::new_string(val));
        self.calc_copied_until = Some(Instant::now() + Duration::from_millis(1800));
        self.calc_copied_label = Some(badge);
        self.action_notice = Some(note);
        self.ensure_async_pump(cx);
        cx.notify();
        true
    }

    pub(super) fn handle_enter_primary(
        &mut self,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 显式搜索引擎胶囊态（如 `bi ` / `g ` / `bd `）：按 Enter 立即在浏览器中打开对应搜索
        if let Some(eid) = self.active_web_engine_id.clone() {
            let q = self.query.clone();
            self.open_web_search_with_engine(Some(&eid), &q, window, cx);
            return;
        }
        if shift && self.calc_result.is_some() {
            self.copy_calc_result(true, cx);
            return;
        }
        if shift && self.settings.web_search.enabled && !self.query.trim().is_empty() {
            let q = self.query.clone();
            self.open_web_search_with_engine(None, &q, window, cx);
            return;
        }
        if let Some(calc) = &self.calc_result {
            if calc.explicit_equals {
                self.copy_calc_result(false, cx);
                return;
            }
        }
        // 网址直达：识别为 http(s) 网址/可信裸域名时优先于本地文件结果，Enter 直接打开；
        // Shift+Enter 已在上方分支用默认引擎网页搜索，保留为次选路径。
        if let Some(url) = self.url_direct.clone() {
            self.open_url_direct(&url, window, cx);
            return;
        }
        if self.has_any_rows() {
            self.open_selected(false, window, cx);
            return;
        }
        if self.calc_result.is_some() {
            self.copy_calc_result(false, cx);
            return;
        }
        // 0 命中时，按需一次性切至「全文」分类穿透正文（绝不篡改持久化的默认检索模式！）
        let q = self.query.trim().to_string();
        if !q.is_empty()
            && !self.searching
            && !is_effective_content_search(&q, self.category, self.search_mode)
            && !is_local_only_prefix_query(&q, self.category)
        {
            self.action_notice =
                Some(i18n::tr_zh_str("文件名未命中，已按需切入「全文」穿透检索…"));
            self.set_category("content", window, cx);
        }
    }

    pub(super) fn maybe_hide_after_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.hide_on_open && !self.pinned {
            self.dismiss_search_window(window, cx);
        }
    }

    /// 网址直达：在默认浏览器打开已识别的 http(s) 网址并记录搜索历史
    pub(super) fn open_url_direct(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.record_search_history(url, cx);
        self.open_external_https_url(
            url,
            i18n::tr_zh_str("已在默认浏览器打开该网址"),
            window,
            cx,
        );
    }

    pub(super) fn open_hit(
        &mut self,
        hit: SearchHit,
        reveal_in_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let q_snap = self.query.clone();
        self.record_search_history(&q_snap, cx);
        for item in &mut self.results {
            if item.path == hit.path {
                item.run_count = item.run_count.saturating_add(1);
                break;
            }
        }
        self.viewport.update_path_in_cache(&hit.path, |item| {
            item.run_count = item.run_count.saturating_add(1);
        });

        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            let method = if reveal_in_folder {
                "search.openFolder"
            } else {
                "search.openFile"
            };
            let q = self.async_queue.clone();
            let hit_name = hit.name.clone();
            self.ensure_async_pump(cx);
            call_rpc(
                "search",
                method,
                json!({
                    "path": hit.path,
                    "filepath": hit.path,
                    "resultType": hit.result_type,
                    "launchArgs": hit.launch_args.clone().unwrap_or_default(),
                }),
                move |resp| {
                    let ok = resp
                        .get("success")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let not_found = resp
                        .get("errorCode")
                        .or_else(|| resp.get("error"))
                        .and_then(Value::as_str)
                        == Some("FILE_NOT_FOUND");
                    Self::push_async(
                        &q,
                        AsyncUiUpdate::OpenHitFinished {
                            name: hit_name,
                            reveal: reveal_in_folder,
                            ok,
                            not_found,
                        },
                    );
                },
            );
            cx.notify();
            return;
        }

        if reveal_in_folder {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{}", hit.path))
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已在资源管理器定位：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            let _ = std::process::Command::new("cmd.exe")
                .args(["/C", "start", "", &hit.path])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        }
        self.maybe_hide_after_open(window, cx);
        cx.notify();
    }

    pub(super) fn open_selected(&mut self, reveal_in_folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit(hit, reveal_in_folder, window, cx);
    }

    pub(super) fn finish_open_hit(&mut self, name: String, reveal: bool, ok: bool, not_found: bool) {
        if ok {
            self.action_notice = Some(if reveal {
                i18n::tr_zh_fmt_str("已在资源管理器定位：{{name}}", &[("name", name.as_str())])
            } else {
                i18n::tr_zh_fmt_str("已打开：{{name}}", &[("name", name.as_str())])
            });
            self.pending_hide_after_open = true;
        } else if not_found {
            self.action_notice = Some(i18n::tr_zh_fmt_str("文件不存在或已被移动：{{name}}", &[("name", name.as_str())]));
        } else {
            self.action_notice = Some(if reveal {
                i18n::tr_zh_fmt_str("定位文件失败：{{name}}", &[("name", name.as_str())])
            } else {
                i18n::tr_zh_fmt_str("打开文件失败：{{name}}", &[("name", name.as_str())])
            });
        }
    }

    pub(super) fn copy_hit_path(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        let text = if hit.result_type == "command" {
            hit.command_hint
                .clone()
                .unwrap_or_else(|| hit.path.clone())
        } else {
            hit.path.clone()
        };
        let label = match hit.result_type.as_str() {
            "bookmark" => i18n::tr_zh_str("已复制书签链接到剪贴板"),
            "command" => i18n::tr_zh_str("已复制系统命令到剪贴板"),
            _ => i18n::tr_zh_str("已复制完整路径到剪贴板"),
        };
        self.copy_text(text, label, cx);
    }

    pub(super) fn copy_selected_path(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.copy_hit_path(&hit, cx);
    }

    pub(super) fn copy_hit_file_entity(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.result_type == "bookmark" || hit.result_type == "command" || !is_ipc_connected() {
            self.copy_hit_path(hit, cx);
            return;
        }
        call_rpc_fire_and_forget(
            "search",
            "search.copyFile",
            json!({ "path": hit.path, "filepath": hit.path }),
        );
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已复制文件实体：{{name}}",
            &[("name", hit.name.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn copy_selected_file_entity(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.copy_hit_file_entity(&hit, cx);
    }

    pub(super) fn quick_look_hit(&mut self, hit: &SearchHit, toggle: bool, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            let payload = if toggle {
                json!({ "path": hit.path })
            } else {
                json!({ "path": hit.path, "toggle": false })
            };
            call_rpc_fire_and_forget("search", "search.quickLook", payload);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已唤起 QuickLook 预览：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("QuickLook 预览需联机主引擎运行"));
        }
        cx.notify();
    }

    pub(super) fn quick_look_selected(&mut self, toggle: bool, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.quick_look_hit(&hit, toggle, cx);
    }

    pub(super) fn open_hit_as_admin(&mut self, hit: SearchHit, window: &mut Window, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            call_rpc_fire_and_forget(
                "search",
                "search.openFileAsAdmin",
                json!({ "path": hit.path, "filepath": hit.path, "resultType": hit.result_type }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已请求以管理员运行：{{name}}",
                &[("name", hit.name.as_str())],
            ));
            self.maybe_hide_after_open(window, cx);
        } else {
            self.action_notice = Some(i18n::tr_zh_str("管理员运行需联机主引擎执行"));
        }
        cx.notify();
    }

    pub(super) fn open_selected_as_admin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit_as_admin(hit, window, cx);
    }

    pub(super) fn open_hit_with_notepad(
        &mut self,
        hit: SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget("search", "search.recordRun", json!({ "path": hit.path }));
            call_rpc_fire_and_forget(
                "search",
                "search.openWithNotepad",
                json!({ "path": hit.path, "filepath": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已用记事本打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
            self.maybe_hide_after_open(window, cx);
        } else {
            let _ = std::process::Command::new("notepad.exe")
                .arg(&hit.path)
                .spawn();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已用记事本打开：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        }
        cx.notify();
    }

    pub(super) fn open_selected_with_notepad(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.open_hit_with_notepad(hit, window, cx);
    }

    pub(super) fn show_hit_properties(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.showFileProperties",
                json!({ "path": hit.path, "filepath": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开属性窗口：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("查看文件属性需联机主引擎运行"));
        }
        cx.notify();
    }

    pub(super) fn show_selected_properties(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.show_hit_properties(&hit, cx);
    }

    pub(super) fn open_hit_file_locksmith(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "system.openFileLocksmith",
                json!({ "path": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已打开文件占用诊断：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("文件占用解锁需联机主引擎运行"));
        }
        cx.notify();
    }

    pub(super) fn show_hit_shell_context_menu(
        &mut self,
        hit: &SearchHit,
        extended: bool,
        cx: &mut Context<Self>,
    ) {
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "search.showShellContextMenu",
                json!({
                    "path": hit.path,
                    "filepath": hit.path,
                    "x": -1,
                    "y": -1,
                    "extended": extended,
                }),
            );
        } else {
            self.action_notice = Some(i18n::tr_zh_str("Windows 原生右键菜单需联机主引擎运行"));
            cx.notify();
        }
    }

    pub(super) fn resolve_hit_scope_folder(hit: &SearchHit) -> Option<String> {
        if hit.result_type != "file" && hit.result_type != "app" && hit.result_type != "shortcut" {
            return None;
        }
        let raw = if hit.is_dir {
            hit.path.as_str()
        } else {
            hit.parent_dir.as_str()
        };
        normalize_folder_scope_path(raw)
    }

    /// 将当前命中项（文件夹本身或文件所在父目录）设为目录作用域并清空关键词立即可搜
    pub(super) fn scope_to_hit_folder(
        &mut self,
        hit: &SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(target_dir) = Self::resolve_hit_scope_folder(hit) else {
            return false;
        };
        let dir_lbl = folder_scope_display_label(&target_dir);
        self.active_web_engine_id = None;
        self.folder_scope = Some(target_dir);
        if self.category == "app" || self.category == "bookmark" || self.category == "system" {
            self.category = "all";
        }
        self.query.clear();
        self.selected_idx = None;
        self.syntax_completion_idx = 0;
        self.syntax_completion_dismissed_query.clear();
        self.history_dropdown_open = false;
        self.pinned_popover_open = false;
        self.web_quick_picker_open = false;
        self.context_menu = None;
        self.column_menu = None;
        self.cat_context_menu = None;
        self.query_input.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
            st.focus(window, cx);
        });
        self.sync_input_placeholder(window, cx);
        self.trigger_search(cx);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已限定在「{{dir}}」内搜索",
            &[("dir", dir_lbl.as_str())],
        ));
        cx.notify();
        true
    }

    pub(super) fn exclude_hit_folder(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        let raw_dir = if hit.is_dir {
            hit.path.as_str()
        } else {
            hit.parent_dir.as_str()
        };
        let Some(folder) = normalize_folder_scope_path(raw_dir) else {
            return;
        };
        if self
            .settings
            .custom_excluded_paths
            .iter()
            .any(|p| p.eq_ignore_ascii_case(&folder))
        {
            self.action_notice = Some(i18n::tr_zh_str("该目录已在自定义排除列表中"));
            cx.notify();
            return;
        }
        self.settings.custom_excluded_paths.push(folder.clone());
        self.save_settings_patch(json!({
            "customExcludedPaths": self.settings.custom_excluded_paths
        }));
        let prefix_lower = if folder.ends_with('\\') {
            folder.to_lowercase()
        } else {
            format!("{}\\", folder.to_lowercase())
        };
        let exact_lower = folder.to_lowercase();
        self.results.retain(|item| {
            let norm = item.path.replace('/', "\\").to_lowercase();
            norm != exact_lower && !norm.starts_with(&prefix_lower)
        });
        if let Some(sel) = self.selected_idx {
            if sel >= self.total_row_count() {
                self.selected_idx = None;
            }
        }
        self.last_excluded_undo_path = Some(folder.clone());
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已从搜索中排除目录：{{path}}",
            &[("path", folder.as_str())],
        ));
        if self.viewport.active {
            self.trigger_search_internal(None, true, cx);
        } else {
            cx.notify();
        }
    }

    pub(super) fn pin_hit_image(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.is_dir || !is_pinnable_image_name(&hit.name) {
            self.action_notice = Some(i18n::tr_zh_str("仅图片文件支持一键桌面贴图"));
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "search",
                "capture.pinImageFile",
                json!({ "path": hit.path }),
            );
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已将图片贴至桌面：{{name}}",
                &[("name", hit.name.as_str())],
            ));
        } else {
            self.action_notice = Some(i18n::tr_zh_str("一键贴图需联机主引擎运行"));
        }
        cx.notify();
    }

    pub(super) fn pin_selected_image(&mut self, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.pin_hit_image(&hit, cx);
    }

    fn recycle_selected(&mut self, cx: &mut Context<Self>) {
        if self.recycling { return; }
        let paths = if self.selection.len() > 0 {
            self.selection.verified_paths(self)
        } else {
            self.selected_idx.and_then(|idx| self.hit_at(idx))
                .filter(|hit| hit.result_type == "file" || hit.result_type == "shortcut")
                .map(|hit| vec![hit.path.clone()])
        };
        let Some(paths) = paths else {
            self.action_notice = Some(i18n::t_str("search.recycleFailed"));
            cx.notify();
            return;
        };
        let owner = crate::window_shell::find_own_window_hwnd_u64(SEARCH_WINDOW_TITLE);
        let prompt = i18n::t_str("search.confirmRecycle");
        let queue = self.async_queue.clone();
        self.action_notice = None;
        self.recycling = true;
        if std::thread::Builder::new().name("search-recycle".into()).spawn(move || {
            let result = recycle::confirm_and_recycle(owner, &paths, &prompt);
            Self::push_async(&queue, AsyncUiUpdate::RecycleFinished(paths.len(), result));
        }).is_err() {
            self.recycling = false;
            self.action_notice = Some(i18n::t_str("search.recycleFailed"));
        } else {
            self.ensure_async_pump(cx);
        }
        cx.notify();
    }

    pub(super) fn start_rename_hit(&mut self, hit: SearchHit, window: &mut Window, cx: &mut Context<Self>) {
        if self.selection.len() > 1 {
            self.begin_batch(window, cx);
            return;
        }
        if hit.result_type != "file" && hit.result_type != "shortcut" {
            self.action_notice = Some(i18n::tr_zh_str("仅磁盘文件或文件夹支持重命名"));
            cx.notify();
            return;
        }
        self.context_menu = None;
        let Some(row) = self.effective_action_idx() else { return };
        if self.inline_rename.is_some() || hit.path.is_empty()
            || self.hit_at(row).is_none_or(|current| current.path != hit.path)
        {
            return;
        }
        self.selected_idx = Some(row);
        self.ensure_row_visible_vscroll(row);
        self.action_notice = None;
        let orig_name = hit.name.clone();
        let stem_end = rename_stem_end(&orig_name, hit.is_dir);
        self.inline_rename = Some(InlineRename { hit, row, saving: false });
        self.rename_input.update(cx, |st, cx| {
            st.set_value(orig_name, window, cx);
            st.focus(window, cx);
            if stem_end > 0 {
                st.set_selections(vec![(0..stem_end, false)], cx);
            }
        });
        cx.notify();
    }

    pub(super) fn start_rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(idx) = self.effective_action_idx() else {
            return;
        };
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.start_rename_hit(hit, window, cx);
    }

    pub(super) fn confirm_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.inline_rename.clone() else {
            return;
        };
        if edit.saving || self.hit_at(edit.row).is_none_or(|hit| hit.path != edit.hit.path) {
            return;
        }
        let new_name = self.rename_input.read(cx).value().to_string();
        if new_name.trim().is_empty() || new_name == edit.hit.name {
            self.inline_rename = None;
            self.query_input.update(cx, |st, cx| st.focus(window, cx));
            cx.notify();
            return;
        }
        if !batch::valid_leaf(&new_name) {
            self.action_notice = Some(i18n::tr_zh_str("文件名不能包含 \\ / : * ? \" < > |"));
            cx.notify();
            return;
        }
        let old_path = edit.hit.path;
        if is_ipc_connected() {
            if let Some(state) = &mut self.inline_rename {
                state.saving = true;
            }
            let q = self.async_queue.clone();
            let nn_clone = new_name.clone();
            self.ensure_async_pump(cx);
            call_rpc(
                "search",
                "search.renamePath",
                json!({
                    "oldPath": old_path,
                    "path": old_path,
                    "newName": new_name,
                }),
                move |val| {
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let new_path = val
                        .get("newPath")
                        .and_then(Value::as_str)
                        .map(String::from);
                    let err = val.get("error").and_then(Value::as_str).map(String::from);
                    Self::push_async(
                        &q,
                        AsyncUiUpdate::RenameFinished {
                            old_path,
                            ok,
                            new_path,
                            new_name: nn_clone,
                            error: err,
                        },
                    );
                },
            );
        } else {
            let pb = PathBuf::from(&old_path);
            if let Some(parent) = pb.parent() {
                let target = parent.join(&new_name);
                match rename_without_overwrite(&pb, &target) {
                    Ok(()) => {
                        self.inline_rename = None;
                        self.query_input.update(cx, |st, cx| st.focus(window, cx));
                        let np = target.to_string_lossy().to_string();
                        for hit in &mut self.results {
                            if hit.path == old_path {
                                hit.name = new_name.clone();
                                hit.path = np;
                                break;
                            }
                        }
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "已重命名为：{{name}}",
                            &[("name", new_name.as_str())],
                        ));
                    }
                    Err(e) => {
                        let err_s = e.to_string();
                        self.action_notice = Some(i18n::tr_zh_fmt_str(
                            "重命名失败：{{detail}}",
                            &[("detail", err_s.as_str())],
                        ));
                    }
                }
            }
        }
        cx.notify();
    }

    pub(super) fn export_results_csv(&mut self, cx: &mut Context<Self>) {
        let export_hits: Vec<SearchHit> = if self.viewport.active {
            self.viewport.collect_sample_hits(10_000)
        } else {
            self.results.clone()
        };
        if export_hits.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("当前没有可导出的搜索结果"));
            cx.notify();
            return;
        }
        let base_dir = tools3000_win32_shell::portable_paths::resolve_tools3000_data_dir()
            .unwrap_or_else(|| std::env::temp_dir().join("Tools3000"))
            .join("exports");
        if let Err(e) = std::fs::create_dir_all(&base_dir) {
            let err_s = e.to_string();
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "创建导出目录失败：{{detail}}",
                &[("detail", err_s.as_str())],
            ));
            cx.notify();
            return;
        }
        let ts = current_local_timestamp_compact();
        let file_path = base_dir.join(format!("Tools3000_Search_Export_{ts}.csv"));
        let csv_data = build_results_csv_utf8_bom(
            &export_hits,
            &self.columns_config.visible,
            &self.prop_cache,
        );
        match std::fs::write(&file_path, csv_data.as_bytes()) {
            Ok(()) => {
                let path_str = file_path.to_string_lossy().to_string();
                let count = export_hits.len();
                let total = self.total_row_count();
                if is_ipc_connected() {
                    call_rpc_fire_and_forget(
                        "search",
                        "search.openFolder",
                        json!({ "path": path_str, "filepath": path_str }),
                    );
                } else {
                    let _ = std::process::Command::new("explorer.exe")
                        .arg(format!("/select,{path_str}"))
                        .spawn();
                }
                let count_s = count.to_string();
                let total_s = format_thousands_u64(total as u64);
                self.action_notice = Some(if total > count {
                    i18n::tr_zh_fmt_str(
                        "已导出当前已载入的 {{count}} 条结果（共 {{total}} 项）至 CSV 并定位目录",
                        &[("count", count_s.as_str()), ("total", total_s.as_str())],
                    )
                } else {
                    i18n::tr_zh_fmt_str(
                        "已导出 {{count}} 条结果至 CSV 并定位目录",
                        &[("count", count_s.as_str())],
                    )
                });
            }
            Err(e) => {
                let err_s = e.to_string();
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "导出 CSV 失败：{{detail}}",
                    &[("detail", err_s.as_str())],
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn open_context_menu_for_hit(
        &mut self,
        idx: usize,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hit) = self.hit_cloned(idx) else {
            return;
        };
        self.selected_idx = Some(idx);
        self.context_menu_active_idx = 0;
        // Shift+右键 直呼 Windows 原生 Shell 右键菜单
        if ev.modifiers.shift
            && (hit.result_type == "file"
                || hit.result_type == "app"
                || hit.result_type == "shortcut")
        {
            self.context_menu = None;
            self.show_hit_shell_context_menu(&hit, true, cx);
            cx.notify();
            return;
        }
        let vp = window.viewport_size();
        let vp_w: f32 = vp.width.into();
        let vp_h: f32 = vp.height.into();
        let raw_x: f32 = ev.position.x.into();
        let raw_y: f32 = ev.position.y.into();
        let menu_w = 268.0f32;
        let menu_h = 452.0f32;
        let clamped_x = raw_x.min((vp_w - menu_w - 10.0).max(10.0)).max(10.0);
        let clamped_y = raw_y.min((vp_h - menu_h - 10.0).max(40.0)).max(40.0);
        self.history_dropdown_open = false;
        self.column_menu = None;
        self.context_menu = Some(ContextMenuState {
            x: clamped_x,
            y: clamped_y,
            hit,
        });
        cx.notify();
    }

    // ── 全量快捷键拦截分发器 ─────────────────────────────────────────────────

    pub(super) fn handle_intercepted_keystroke(
        &mut self,
        key: &str,
        ctrl: bool,
        alt: bool,
        shift: bool,
        platform: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // 0. 绝对兜底防御：任何 Alt+Space（连按/长按残余或独立模式直达）绝不允许作为空格字符落入搜索输入框！
        if alt && !ctrl && !shift && !platform && (key.eq_ignore_ascii_case("space") || key == " ")
        {
            return true;
        }

        let query_focused = self.query_input.read(cx).focus_handle(cx).is_focused(window);

        if let Some(batch) = &self.batch {
            if self.batch_input.read(cx).is_composing() { return false; }
            if batch.busy { return true; }
            if should_dismiss_on_escape(key, ctrl, alt, platform) {
                self.close_batch(window, cx);
                return true;
            }
            return false;
        }
        if let Some(edit) = &self.inline_rename {
            if self.rename_input.read(cx).is_composing() {
                return false;
            }
            if edit.saving {
                return true;
            }
            if should_dismiss_on_escape(key, ctrl, alt, platform) {
                self.inline_rename = None;
                self.action_notice = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            return false;
        }

        // 1. Escape 最高优先级逐层退栈（覆盖所有模态窗、拖拽、右键菜单、抽屉与芯片）
        if should_dismiss_on_escape(key, ctrl, alt, platform) {
            if self.vscroll_drag.is_some() || self.hscroll_drag.is_some() {
                self.finish_vscroll_drag(cx);
                self.finish_hscroll_drag(cx);
                return true;
            }
            if self.property_picker_modal.is_some() {
                self.property_picker_modal = None;
                cx.notify();
                return true;
            }
            if self.column_manager_modal.is_some() {
                self.column_manager_modal = None;
                cx.notify();
                return true;
            }
            if self.pinned_item_editor_modal.is_some() {
                self.pinned_item_editor_modal = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.pinned_item_ctx_menu.is_some() {
                self.pinned_item_ctx_menu = None;
                cx.notify();
                return true;
            }
            if self.home_section_drag.is_some() {
                self.cancel_home_section_drag(cx);
                return true;
            }
            if self.pinned_item_card_drag.is_some() {
                self.pinned_item_card_drag = None;
                cx.notify();
                return true;
            }
            if self.pinned_editor_modal.is_some() {
                self.pinned_editor_modal = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.pinned_popover_open {
                self.pinned_popover_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_reorder_drag.is_some() {
                self.cancel_column_reorder(cx);
                return true;
            }
            if self.cat_reorder_drag.is_some() {
                self.cancel_category_drag(cx);
                return true;
            }
            if self.result_order_drag.is_some() {
                self.cancel_result_order_drag(cx);
                return true;
            }
            if self.cat_more_menu_open {
                self.cat_more_menu_open = false;
                cx.notify();
                return true;
            }
            if self.status_menu_open {
                self.status_menu_open = false;
                cx.notify();
                return true;
            }
            if self.cat_context_menu.is_some() {
                self.cat_context_menu = None;
                cx.notify();
                return true;
            }
            if self.web_quick_picker_open {
                self.web_quick_picker_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.web_engine_editor.is_some() {
                self.web_engine_editor = None;
                cx.notify();
                return true;
            }
            if self.prefs_drawer_open {
                self.prefs_drawer_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.syntax_help_open {
                self.syntax_help_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.history_dropdown_open {
                self.history_dropdown_open = false;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_resize_drag.is_some() {
                self.column_resize_drag = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.column_menu.is_some() {
                self.column_menu = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.context_menu.is_some() {
                self.context_menu = None;
                self.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
                return true;
            }
            if self.active_syntax_completion().is_some() {
                self.syntax_completion_dismissed_query = self.query.clone();
                cx.notify();
                return true;
            }
            if !self.query.is_empty() {
                self.clear_query_and_focus(window, cx);
                return true;
            }
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.category != "all" {
                self.set_category("all", window, cx);
                return true;
            }
            if self.folder_scope.is_some() {
                self.apply_folder_scope(None, window, cx);
                return true;
            }
            self.dismiss_search_window(window, cx);
            return true;
        }

        // 模态弹窗打开时屏蔽主列表快捷键（Esc 已在上方处理）
        if self.column_manager_modal.is_some()
            || self.property_picker_modal.is_some()
            || self.pinned_editor_modal.is_some()
        {
            return false;
        }

        // Ctrl+= / Ctrl+- / Ctrl+0 全局界面缩放实时调整与落盘
        if let Some(delta) = parse_ui_scale_shortcut_delta(key, ctrl, alt, shift, platform) {
            self.adjust_ui_scale_shortcut(delta, window, cx);
            return true;
        }

        // F11 切换工作区铺满最大化 / 还原并记住窗口状态
        if !ctrl && !alt && !shift && !platform && key.eq_ignore_ascii_case("f11") {
            self.toggle_window_maximize(cx);
            return true;
        }

        // Ctrl+, 一键开关搜索设置抽屉（与 VS Code / Raycast / Windows Terminal 通用快捷键习惯一致）
        if ctrl && !alt && !shift && !platform && key == "," {
            self.toggle_prefs_drawer(cx);
            return true;
        }

        // 历史下拉键盘导航（↑/↓ 选择，Enter 应用并重置分类）
        if self.history_dropdown_open {
            let filtered = self.filtered_history_items();
            if !filtered.is_empty() && !ctrl && !alt && !shift {
                if key.eq_ignore_ascii_case("down") {
                    self.history_active_idx = (self.history_active_idx + 1) % filtered.len();
                    cx.notify();
                    return true;
                } else if key.eq_ignore_ascii_case("up") {
                    self.history_active_idx = if self.history_active_idx == 0 {
                        filtered.len() - 1
                    } else {
                        self.history_active_idx - 1
                    };
                    cx.notify();
                    return true;
                } else if key.eq_ignore_ascii_case("enter") {
                    let chosen = filtered[self.history_active_idx.min(filtered.len() - 1)]
                        .search
                        .clone();
                    self.category = "all";
                    self.content_sub_scope = None;
                    self.apply_syntax_example(&chosen, window, cx);
                    return true;
                }
            }
        }

        // 2. Alt+Down / Ctrl+H 历史下拉切换
        if (alt && !ctrl && !shift && key.eq_ignore_ascii_case("down"))
            || (ctrl && !alt && !shift && key.eq_ignore_ascii_case("h"))
        {
            self.history_dropdown_open = !self.history_dropdown_open;
            self.history_active_idx = 0;
            if self.history_dropdown_open {
                self.prefs_drawer_open = false;
                self.syntax_help_open = false;
                self.pinned_popover_open = false;
                self.context_menu = None;
                self.column_menu = None;
                self.fetch_search_history(cx);
            }
            cx.notify();
            return true;
        }

        // 2b. 空态快捷启动页 Alt+1~9 零鼠标秒启「常用固定」前 9 项
        if alt
            && !ctrl
            && !shift
            && !platform
            && self.query.trim().is_empty()
            && self.folder_scope.is_none()
            && !self.settings.empty_query_show_all
            && self.settings.show_pinned_items_on_empty
            && key.len() == 1
        {
            if let Some(digit) = key.chars().next().and_then(|c| c.to_digit(10)) {
                if (1..=9).contains(&digit) {
                    let target_idx = (digit - 1) as usize;
                    if let Some(item) = self
                        .settings
                        .pinned_items
                        .iter()
                        .filter(|p| p.show_on_home)
                        .nth(target_idx)
                        .cloned()
                    {
                        self.open_pinned_launch_item(&item, false, window, cx);
                        return true;
                    }
                }
            }
        }

        // 右键菜单、列选择菜单、固定浮卡或抽屉打开时屏蔽后台列表热键穿透
        if self.context_menu.is_some()
            || self.pinned_item_ctx_menu.is_some()
            || self.pinned_item_editor_modal.is_some()
            || self.column_menu.is_some()
            || self.cat_context_menu.is_some()
            || self.pinned_popover_open
            || self.prefs_drawer_open
            || self.syntax_help_open
        {
            return false;
        }

        // 3. 光标位于输入框位置 0（且无选区）按 Backspace 清除作用域芯片（分类 -> 目录）
        if key.eq_ignore_ascii_case("backspace")
            && !ctrl
            && !alt
            && !shift
            && query_focused
            && {
                let st = self.query_input.read(cx);
                st.cursor() == 0 && st.selected_range().is_empty()
            }
        {
            if self.active_web_engine_id.is_some() {
                self.clear_active_web_engine(window, cx);
                return true;
            }
            if self.category != "all" {
                self.set_category("all", window, cx);
                return true;
            }
            if self.folder_scope.is_some() {
                self.apply_folder_scope(None, window, cx);
                return true;
            }
        }

        // 3b. Ctrl+Shift+D / N / S 快速按修改日期 / 名称 / 大小排序；Ctrl+Shift+F 限定文件夹搜索
        if ctrl && shift && !alt && !platform {
            if key.eq_ignore_ascii_case("d") {
                self.cycle_column_sort("modified", cx);
                return true;
            }
            if key.eq_ignore_ascii_case("n") {
                self.cycle_column_sort("name", cx);
                return true;
            }
            if key.eq_ignore_ascii_case("s") {
                self.cycle_column_sort("size", cx);
                return true;
            }
            if key.eq_ignore_ascii_case("f") {
                if let Some(sel_idx) = self.selected_idx {
                    if let Some(hit) = self.hit_cloned(sel_idx) {
                        if self.scope_to_hit_folder(&hit, window, cx) {
                            return true;
                        }
                    }
                }
                self.browse_folder_for_scope(cx);
                return true;
            }
        }

        // 3c. Shift+F10 / ContextMenu 键盘呼出选中行右键菜单
        if ((shift && !ctrl && !alt && key.eq_ignore_ascii_case("f10"))
            || key.eq_ignore_ascii_case("contextmenu"))
            && self.has_any_rows()
        {
            if let Some(idx) = self.effective_action_idx() {
                if let Some(hit) = self.hit_cloned(idx) {
                    self.selected_idx = Some(idx);
                    self.context_menu_active_idx = 0;
                    self.history_dropdown_open = false;
                    self.column_menu = None;
                    self.context_menu = Some(ContextMenuState {
                        x: 240.0,
                        y: 168.0,
                        hit,
                    });
                    cx.notify();
                    return true;
                }
            }
        }

        // 4. F5 / Ctrl+R 重建索引
        if key.eq_ignore_ascii_case("f5")
            || (ctrl && !alt && !shift && key.eq_ignore_ascii_case("r"))
        {
            self.rebuild_index(cx);
            return true;
        }

        // 5. Ctrl+P 置顶窗口
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("p") {
            self.toggle_pinned(cx);
            return true;
        }

        // 6. Ctrl+E 导出 CSV
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("e") {
            self.export_results_csv(cx);
            return true;
        }

        // 7. Ctrl+T 图片贴图到桌面
        if ctrl && !alt && !shift && key.eq_ignore_ascii_case("t") {
            self.pin_selected_image(cx);
            return true;
        }

        let list_focused = self.results_focus.is_focused(window);
        if list_focused && key.eq_ignore_ascii_case("delete") {
            if !ctrl && !shift && !alt && !platform && self.context_menu.is_none()
                && !self.prefs_drawer_open && !self.history_dropdown_open
            {
                self.recycle_selected(cx);
            }
            return true;
        }
        if list_focused && !ctrl && !alt && !platform && !shift && key.eq_ignore_ascii_case("enter") {
            self.handle_enter_primary(false, window, cx);
            return true;
        }
        if list_focused && !alt && !platform && (key.eq_ignore_ascii_case("backspace")
            || (!ctrl && key.chars().count() == 1 && key != " ")
            || (ctrl && key.eq_ignore_ascii_case("v"))) {
            self.query_input.update(cx, |st, cx| st.focus(window, cx));
            return false;
        }

        // 8. F2 重命名选中项
        if !ctrl && !alt && !shift && key.eq_ignore_ascii_case("f2") {
            if !self.query_input.read(cx).is_composing() {
                self.start_rename_selected(window, cx);
            }
            return true;
        }

        // 9. Tab / Shift+Tab：优先接受/轮选智能语法补全，否则切换分类
        if !ctrl && !alt && !platform && key.eq_ignore_ascii_case("tab") {
            if query_focused {
                if let Some(comp) = self.active_syntax_completion() {
                    if !comp.items.is_empty() {
                        if shift {
                            self.syntax_completion_idx =
                                (self.syntax_completion_idx + 1) % comp.items.len();
                            cx.notify();
                        } else {
                            let idx = self
                                .syntax_completion_idx
                                .min(comp.items.len().saturating_sub(1));
                            let item = comp.items[idx].clone();
                            self.apply_syntax_completion_item(&comp, &item, window, cx);
                        }
                        return true;
                    }
                }
            }
            let cats = self.ordered_categories();
            if !cats.is_empty() {
                let curr = cats
                    .iter()
                    .position(|c| c.id == self.category)
                    .unwrap_or(0);
                let delta: isize = if shift { -1 } else { 1 };
                let next_idx =
                    ((curr as isize + delta).rem_euclid(cats.len() as isize)) as usize;
                self.set_category(cats[next_idx].id, window, cx);
            }
            return true;
        }

        // 10. Alt+1..9 直切分类
        if alt && !ctrl && !shift && key.len() == 1 {
            if let Some(d) = key.chars().next().and_then(|c| c.to_digit(10)) {
                if (1..=9).contains(&d) {
                    let cats = self.ordered_categories();
                    if let Some(spec) = cats.get((d - 1) as usize) {
                        self.set_category(spec.id, window, cx);
                        return true;
                    }
                }
            }
        }

        // 11. QuickLook 预览（严格遵守用户自定义 previewShortcut，不再硬编码抢占 Alt+P；列表聚焦时支持单按 Space）
        let is_preview_hk =
            matches_preview_shortcut(&self.settings.preview_shortcut, key, ctrl, alt, shift);
        let is_list_space =
            !query_focused && !ctrl && !alt && !shift && (key == "space" || key == " ");
        if is_preview_hk || is_list_space {
            if self.has_any_rows() {
                self.quick_look_selected(true, cx);
                return true;
            }
        }

        if list_focused && shift && !ctrl && !alt && !platform &&
            (key.eq_ignore_ascii_case("up") || key.eq_ignore_ascii_case("down")) {
            if let Some(row) = self.selected_idx {
                let next = if key.eq_ignore_ascii_case("up") { row.saturating_sub(1) } else { row.saturating_add(1) };
                if next < self.total_row_count() {
                    self.select_file_row(next, false, true);
                    self.ensure_row_visible_vscroll(next);
                    cx.notify();
                }
            }
            return true;
        }
        // Restore query focus when navigating up past the first result.
        if !ctrl && !alt && !shift && !platform && !self.query_input.read(cx).is_composing() {
            let total = self.total_row_count();
            if total > 0 {
                let current = self.selected_idx.unwrap_or(0);
                let navigated = match key.to_ascii_lowercase().as_str() {
                    "down" => { self.move_selection_wrapped(1, cx); true }
                    "up" => { self.move_selection_wrapped(-1, cx); true }
                    "pagedown" => { self.move_selection_clamped(current.saturating_add(10), cx); true }
                    "pageup" => { self.move_selection_clamped(current.saturating_sub(10), cx); true }
                    "home" if !query_focused || self.query.is_empty() => { self.move_selection_clamped(0, cx); true }
                    "end" if !query_focused || self.query.is_empty() => { self.move_selection_clamped(total - 1, cx); true }
                    _ => false,
                };
                if navigated {
                    self.selection = batch::Selection::default();
                    if self.selected_idx.is_some() {
                        window.focus(&self.results_focus, cx);
                    } else {
                        self.query_input.update(cx, |st, cx| st.focus(window, cx));
                    }
                    return true;
                }
            }
        }

        // 13. Enter 组合键家族
        if key.eq_ignore_ascii_case("enter") {
            if ctrl && shift && !alt {
                self.open_selected_as_admin(window, cx);
                return true;
            }
            if ctrl && !alt && !shift {
                self.open_selected(true, window, cx);
                return true;
            }
            if alt && !ctrl && !shift {
                self.show_selected_properties(cx);
                return true;
            }
            if shift && !ctrl && !alt {
                if self.calc_result.is_some() && self.active_web_engine_id.is_none() {
                    self.copy_calc_result(true, cx);
                    return true;
                }
                if self.settings.web_search.enabled && !self.query.trim().is_empty() {
                    let q = self.query.clone();
                    let eid = self.active_web_engine_id.clone();
                    self.open_web_search_with_engine(eid.as_deref(), &q, window, cx);
                    return true;
                }
            }
        }

        // 14. Ctrl+Shift+C 复制完整路径；Ctrl+C 无输入选区时复制文件实体
        if ctrl && !alt && key.eq_ignore_ascii_case("c") {
            if shift {
                if self.has_any_rows() {
                    self.copy_selected_path(cx);
                    return true;
                }
            } else {
                let has_input_selection = query_focused
                    && !self.query_input.read(cx).selected_range().is_empty();
                if !has_input_selection && self.has_any_rows() {
                    self.copy_selected_file_entity(cx);
                    return true;
                }
            }
        }

        false
    }

    /// 一键清空搜索关键词并 0ms 立即清空旧结果与旧虚拟视口，避免全盘重载等待期内滞留上次结果
    pub(super) fn clear_query_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.highlight_keywords.clear();
        self.syntax_completion_dismissed_query.clear();
        self.query_input.update(cx, |st, cx| {
            st.set_value(String::new(), window, cx);
            st.focus(window, cx);
        });
        self.close_active_viewport_session();
        self.results.clear();
        self.calc_result = None;
        self.selected_idx = None;
        self.vscroll_row_pos = 0.0;
        self.var_vscroll_px = 0.0;
        self.elapsed_ms = 0;
        self.error_banner = None;
        self.selection = batch::Selection::default();
        self.trigger_search(cx);
    }

    pub(super) fn handle_key_down(&mut self, _ev: &KeyDownEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        // 核心键盘导航均由窗口级 intercept_keystrokes 统一闭环处理
    }
}
