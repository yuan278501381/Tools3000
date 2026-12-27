// ─────────────────────────────────────────────────────────────────────────────
// settings_system/nav_return_stack.rs — 设置中心通用防迷失页面返回栈框架
//
// 架构职责（GitHub Issue #511 决策 3A）：
//   1. 全设置中心可复用的轻量化导航返回栈，状态托管于 `self.ui_values["_nav_return_stack"]`，
//      无需修改 `SettingsAppView` 结构体字段，实现零冲突模块化扩展；
//   2. 最多保留 8 层跳转轨迹（自动淘汰最旧底部记录防无限堆积），跳转时同步快照来源页与
//      快捷键视图筛选/搜索上下文，一键原路返回并无损恢复；
//   3. 当返回栈非空且 `active_page != top.from_page` 时，在主画布顶部渲染一条清爽克制的
//      微晶返回横幅（RTL 感知返回箭头 + 「返回 {{from_label}}」 + 右侧小巧关闭按钮）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(in crate::views::settings_view) const NAV_RETURN_STACK_UI_KEY: &str = "_nav_return_stack";
pub(super) const NAV_PENDING_HK_SEARCH_UI_KEY: &str = "_nav_pending_hk_search";
pub(super) const HK_ACTIVE_TAB_UI_KEY: &str = "hk_active_tab";
pub(super) const HK_SAVED_SEARCH_UI_KEY: &str = "hk_saved_search_query";
pub(super) const NAV_RETURN_STACK_MAX_DEPTH: usize = 8;

/// 单条跨页跳转返回上下文记录
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::settings_view) struct NavReturnEntry {
    pub from_page: String,
    pub from_label: String,
    pub saved_search_query: String,
    pub saved_hotkey_tab: String,
    pub saved_hotkey_domain: String,
}

impl NavReturnEntry {
    fn to_json(&self) -> Value {
        json!({
            "fromPage": self.from_page,
            "fromLabel": self.from_label,
            "savedSearchQuery": self.saved_search_query,
            "savedHotkeyTab": self.saved_hotkey_tab,
            "savedHotkeyDomain": self.saved_hotkey_domain,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let from_page = v.get("fromPage")?.as_str()?.trim().to_string();
        if from_page.is_empty() {
            return None;
        }
        let from_label = v
            .get("fromLabel")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&from_page)
            .to_string();
        let saved_search_query = v
            .get("savedSearchQuery")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let saved_hotkey_tab = v
            .get("savedHotkeyTab")
            .and_then(Value::as_str)
            .unwrap_or("global")
            .to_string();
        let saved_hotkey_domain = v
            .get("savedHotkeyDomain")
            .and_then(Value::as_str)
            .unwrap_or("all")
            .to_string();
        Some(Self {
            from_page,
            from_label,
            saved_search_query,
            saved_hotkey_tab,
            saved_hotkey_domain,
        })
    }
}

/// 从 `ui_values["_nav_return_stack"]` 解析完整返回栈（自动截断至安全深度上限）
pub(super) fn parse_nav_return_stack(raw: Option<&Value>) -> Vec<NavReturnEntry> {
    let Some(arr) = raw.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut entries: Vec<NavReturnEntry> = arr
        .iter()
        .filter_map(NavReturnEntry::from_json)
        .collect();
    if entries.len() > NAV_RETURN_STACK_MAX_DEPTH {
        let overflow = entries.len() - NAV_RETURN_STACK_MAX_DEPTH;
        entries.drain(0..overflow);
    }
    entries
}

/// 序列化返回栈至 `serde_json::Value`
pub(super) fn serialize_nav_return_stack(entries: &[NavReturnEntry]) -> Value {
    Value::Array(entries.iter().map(NavReturnEntry::to_json).collect())
}

/// 压入一条返回记录：同来源页连续压栈自动覆写防重复，超 8 层自动截断最旧底部记录
pub(super) fn push_nav_return_entry(entries: &mut Vec<NavReturnEntry>, entry: NavReturnEntry) {
    if entry.from_page.trim().is_empty() {
        return;
    }
    if entries
        .last()
        .is_some_and(|top| top.from_page == entry.from_page)
    {
        if let Some(top) = entries.last_mut() {
            *top = entry;
        }
    } else {
        entries.push(entry);
    }
    if entries.len() > NAV_RETURN_STACK_MAX_DEPTH {
        let overflow = entries.len() - NAV_RETURN_STACK_MAX_DEPTH;
        entries.drain(0..overflow);
    }
}

/// 弹出栈顶返回记录
pub(super) fn pop_nav_return_entry(entries: &mut Vec<NavReturnEntry>) -> Option<NavReturnEntry> {
    entries.pop()
}

/// 读取当前页应当展示的返回横幅栈顶项（栈非空且当前页 != 栈顶来源页）
pub(super) fn peek_visible_nav_return<'a>(
    entries: &'a [NavReturnEntry],
    current_page: &str,
) -> Option<&'a NavReturnEntry> {
    let top = entries.last()?;
    if top.from_page == current_page {
        None
    } else {
        Some(top)
    }
}

/// 将持久化的热键域字符串还原为静态 `'static str`（未命中安全回落 `"all"`）
pub(super) fn resolve_static_hotkey_domain(raw: &str) -> &'static str {
    HOTKEY_DOMAIN_SPECS
        .iter()
        .map(|spec| match spec.id {
            HotkeyDomainId::Core => "core",
            HotkeyDomainId::PasteQueue => "paste_queue",
            HotkeyDomainId::PinOcr => "pin_ocr",
            HotkeyDomainId::Recording => "recording",
            HotkeyDomainId::Dialog => "dialog",
            HotkeyDomainId::WindowManager => "window_manager",
            HotkeyDomainId::Input => "input",
        })
        .find(|&k| k == raw)
        .unwrap_or("all")
}

impl SettingsAppView {
    /// 压栈当前页面与快捷键筛选上下文，并平滑跳转至目标设置页（可选定位目标子页签）
    pub(in crate::views::settings_view) fn navigate_with_return_context(
        &mut self,
        target_page: &str,
        target_sub_tab: Option<&str>,
        from_label: String,
        cx: &mut Context<Self>,
    ) {
        let current_page = self.active_page.clone();
        if current_page != target_page {
            let saved_search_query = self
                .inputs.text_inputs
                .get("hk-search")
                .map(|inp| inp.read(cx).value().to_string())
                .or_else(|| self.ui_strings.get(HK_SAVED_SEARCH_UI_KEY).cloned())
                .unwrap_or_default();
            let saved_hotkey_tab = self
                .ui_strings
                .get(HK_ACTIVE_TAB_UI_KEY)
                .cloned()
                .unwrap_or_else(|| "global".to_string());
            let saved_hotkey_domain = self.hotkey_ui.hotkey_filter_domain.to_string();

            let mut stack = parse_nav_return_stack(self.ui_values.get(NAV_RETURN_STACK_UI_KEY));
            push_nav_return_entry(
                &mut stack,
                NavReturnEntry {
                    from_page: current_page,
                    from_label,
                    saved_search_query,
                    saved_hotkey_tab,
                    saved_hotkey_domain,
                },
            );
            self.ui_values.insert(
                NAV_RETURN_STACK_UI_KEY.into(),
                serialize_nav_return_stack(&stack),
            );
        }
        self.navigate(target_page, target_sub_tab.map(String::from), cx);
    }

    /// 弹栈回跳至上一来源页，并无损恢复跳转前保存的快捷键页签、筛选域与搜索词上下文
    pub(in crate::views::settings_view) fn pop_nav_return_and_go_back(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        let mut stack = parse_nav_return_stack(self.ui_values.get(NAV_RETURN_STACK_UI_KEY));
        let Some(entry) = pop_nav_return_entry(&mut stack) else {
            return;
        };
        if stack.is_empty() {
            self.ui_values.remove(NAV_RETURN_STACK_UI_KEY);
        } else {
            self.ui_values.insert(
                NAV_RETURN_STACK_UI_KEY.into(),
                serialize_nav_return_stack(&stack),
            );
        }

        if entry.from_page == "hotkeys" {
            let next_tab = if entry.saved_hotkey_tab == "contextual" {
                "contextual"
            } else {
                "global"
            };
            self.ui_strings
                .insert(HK_ACTIVE_TAB_UI_KEY.into(), next_tab.to_string());
            self.hotkey_ui.hotkey_filter_domain = resolve_static_hotkey_domain(&entry.saved_hotkey_domain);
            self.ui_strings.insert(
                HK_SAVED_SEARCH_UI_KEY.into(),
                entry.saved_search_query.clone(),
            );
            self.ui_strings
                .insert(NAV_PENDING_HK_SEARCH_UI_KEY.into(), entry.saved_search_query);
        }

        self.navigate(&entry.from_page, None, cx);
    }

    /// 清空全部返回栈并立即收起顶部返回横幅
    pub(in crate::views::settings_view) fn clear_nav_return_stack(&mut self, cx: &mut Context<Self>) {
        self.ui_values.remove(NAV_RETURN_STACK_UI_KEY);
        self.ui_strings.remove(NAV_PENDING_HK_SEARCH_UI_KEY);
        cx.notify();
    }

    /// 设置中心主画布顶部通用微晶返回横幅：
    /// 仅当返回栈非空且当前页 != 栈顶来源页时展示；点击原路返回，右侧关闭按钮一键清空栈。
    pub(in crate::views::settings_view) fn render_nav_return_banner(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let stack = parse_nav_return_stack(self.ui_values.get(NAV_RETURN_STACK_UI_KEY));
        let top = peek_visible_nav_return(&stack, &self.active_page)?;
        let depth = stack.len();
        let has_saved_search = !top.saved_search_query.trim().is_empty();
        let back_label = i18n::tr_zh_fmt_str(
            "返回 {{from_label}}",
            &[("from_label", top.from_label.as_str())],
        );
        let close_tip = i18n::tr_zh_str("关闭返回条");

        Some(
            h_dir()
                .w_full()
                .min_w_0()
                .px(crate::typography::spx(10.0))
                .py(crate::typography::spx(7.0))
                .rounded(crate::typography::spx(R_CARD))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.accent_border)
                .items_center()
                .justify_between()
                .gap(crate::typography::spx(10.0))
                .child(
                    h_dir()
                        .flex_1()
                        .min_w_0()
                        .items_center()
                        .gap(crate::typography::spx(8.0))
                        .flex_wrap()
                        .child(
                            h_dir()
                                .id("nav-return-back-btn")
                                .h(crate::typography::spx(BTN_H_COMPACT))
                                .px(crate::typography::spx(9.0))
                                .rounded(crate::typography::spx(R_CONTROL))
                                .gap(crate::typography::spx(6.0))
                                .items_center()
                                .cursor_pointer()
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .hover(move |s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.pop_nav_return_and_go_back(cx);
                                }))
                                .child(
                                    lucide_svg(
                                        i18n::icon_arrow_back(),
                                        crate::typography::scale_dim(13.5),
                                    )
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .whitespace_nowrap()
                                        .child(back_label),
                                ),
                        )
                        .when(has_saved_search, |row| {
                            row.child(
                                div()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str("返回时将自动恢复刚才的搜索与筛选状态")),
                            )
                        })
                        .when(depth > 1, |row| {
                            row.child(
                                div()
                                    .px(crate::typography::spx(7.0))
                                    .py(crate::typography::spx(1.5))
                                    .rounded(px(999.0))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .whitespace_nowrap()
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh_fmt_str(
                                        "{{count}} 步返回历史",
                                        &[("count", &depth.to_string())],
                                    )),
                            )
                        }),
                )
                .child(
                    div()
                        .id("nav-return-dismiss-btn")
                        .size(crate::typography::spx(26.0))
                        .flex_shrink_0()
                        .rounded(crate::typography::spx(R_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .text_color(pal.text_muted)
                        .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                        .tooltip(move |w, cx| Tooltip::new(close_tip.clone()).build(w, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_nav_return_stack(cx);
                        }))
                        .child(
                            lucide_svg("x", crate::typography::scale_dim(13.0))
                                .text_color(pal.text_muted),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_entry(page: &str, label: &str, q: &str, tab: &str, dom: &str) -> NavReturnEntry {
        NavReturnEntry {
            from_page: page.to_string(),
            from_label: label.to_string(),
            saved_search_query: q.to_string(),
            saved_hotkey_tab: tab.to_string(),
            saved_hotkey_domain: dom.to_string(),
        }
    }

    #[test]
    fn push_pop_and_roundtrip_preserve_context() {
        let mut stack = Vec::new();
        push_nav_return_entry(
            &mut stack,
            mk_entry("hotkeys", "快捷键一览", "贴图", "contextual", "pin_ocr"),
        );
        push_nav_return_entry(
            &mut stack,
            mk_entry("capture", "截图与录屏", "", "global", "all"),
        );
        assert_eq!(stack.len(), 2);

        let serialized = serialize_nav_return_stack(&stack);
        let restored = parse_nav_return_stack(Some(&serialized));
        assert_eq!(restored, stack);

        // 当前页与栈顶来源页相同时不显示返回横幅；位于其他页时显示栈顶
        assert_eq!(peek_visible_nav_return(&restored, "capture"), None);
        assert_eq!(
            peek_visible_nav_return(&restored, "ocr").map(|e| e.from_page.as_str()),
            Some("capture")
        );

        let mut mutable = restored;
        let first = pop_nav_return_entry(&mut mutable).expect("pop capture");
        assert_eq!(first.from_page, "capture");
        let second = pop_nav_return_entry(&mut mutable).expect("pop hotkeys");
        assert_eq!(second.from_page, "hotkeys");
        assert_eq!(second.saved_search_query, "贴图");
        assert_eq!(second.saved_hotkey_tab, "contextual");
        assert_eq!(second.saved_hotkey_domain, "pin_ocr");
        assert!(pop_nav_return_entry(&mut mutable).is_none());
    }

    #[test]
    fn consecutive_same_page_push_deduplicates_and_caps_at_eight_layers() {
        let mut stack = Vec::new();
        push_nav_return_entry(
            &mut stack,
            mk_entry("hotkeys", "快捷键一览", "alt", "global", "core"),
        );
        push_nav_return_entry(
            &mut stack,
            mk_entry("hotkeys", "快捷键一览", "ctrl+t", "contextual", "pin_ocr"),
        );
        assert_eq!(stack.len(), 1);
        assert_eq!(stack[0].saved_search_query, "ctrl+t");
        assert_eq!(stack[0].saved_hotkey_tab, "contextual");

        for i in 1..=12 {
            push_nav_return_entry(
                &mut stack,
                mk_entry(&format!("page_{i}"), &format!("Page {i}"), "", "global", "all"),
            );
        }
        assert_eq!(stack.len(), NAV_RETURN_STACK_MAX_DEPTH);
        assert_eq!(stack.first().unwrap().from_page, "page_5");
        assert_eq!(stack.last().unwrap().from_page, "page_12");

        // 清空语义：空数组解析为空
        let cleared = parse_nav_return_stack(None);
        assert!(cleared.is_empty());
        assert!(peek_visible_nav_return(&cleared, "capture").is_none());
    }

    #[test]
    fn static_hotkey_domain_resolver_falls_back_safely() {
        assert_eq!(resolve_static_hotkey_domain("pin_ocr"), "pin_ocr");
        assert_eq!(resolve_static_hotkey_domain("window_manager"), "window_manager");
        assert_eq!(resolve_static_hotkey_domain("unknown_domain"), "all");
        assert_eq!(resolve_static_hotkey_domain(""), "all");
    }
}
