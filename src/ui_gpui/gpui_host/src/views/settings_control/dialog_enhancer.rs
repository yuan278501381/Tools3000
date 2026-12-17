// ─────────────────────────────────────────────────────────────────────────────
// settings_control/dialog_enhancer.rs — 文件对话框增强（收藏路径 / 记忆 / 黑名单）工作台
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    // ═════════════════════════════════════════════════════════════════════════
    // 6. 文件对话框增强 (dialog_enhancer) — 双页签分治（behavior 专注 Schema / lists 收藏与名单工作台）
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_dialog_enhancer_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        // 检测快捷跳转热键与内嵌路径搜索热键冲突（均非空且忽略大小写相同）
        let dlg_dom = self.domains.get("dialog");
        let quick_jump_hk = dlg_dom
            .and_then(|v| v.get("quickJumpHotkey"))
            .and_then(Value::as_str)
            .unwrap_or("Ctrl+G")
            .trim()
            .to_string();
        let inline_search_hk = dlg_dom
            .and_then(|v| v.get("inlineSearchHotkey"))
            .and_then(Value::as_str)
            .unwrap_or("Ctrl+Shift+G")
            .trim()
            .to_string();
        let hotkey_conflict = !quick_jump_hk.is_empty()
            && !inline_search_hk.is_empty()
            && quick_jump_hk.eq_ignore_ascii_case(&inline_search_hk);

        // behavior 页签专注清爽的 Schema「行为与快捷键」设置卡，仅在快捷键真冲突时浮现轻量提示
        if self.active_sub_tab != "lists" {
            if hotkey_conflict {
                return notice_banner(
                    "circle-alert",
                    pal.warning,
                    i18n::tr_zh_str("检测到对话框快捷键冲突"),
                    i18n::tr_zh_fmt_str(
                        "快捷跳转菜单与内嵌路径搜索均设为「{{quick_jump_hk}}」，在文件对话框内按下时可能互相抢占；建议在上方将其中一项修改为不同组合键。",
                        &[("quick_jump_hk", &quick_jump_hk)],
                    ),
                    pal,
                )
                .into_any_element();
            }
            return div().hidden().into_any_element();
        }

        let favs = self.dialog_favorites.clone();
        let mems = self.dialog_app_memories.clone();
        let blist = self.dialog_blacklist.clone();
        let fixed_count = mems
            .iter()
            .filter(|m| m.get("isFixed").and_then(Value::as_bool).unwrap_or(false))
            .count();

        let blist_add = blist.clone();
        let blist_presets = blist.clone();
        let mem_count = mems.len();
        let bl_presets_open = *self.ui_flags.get("dlg_bl_presets_open").unwrap_or(&false);

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 1. 常用收藏目录（支持直接拖放本地文件夹/文件自动取父目录 + 浏览目录 + 完整路径悬停提示）
            .child(
                elevated_card(pal)
                    .id("dlg-fav-dropzone")
                    .p(px(16.0))
                    .gap(px(12.0))
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                        let dropped = paths.paths();
                        if dropped.is_empty() {
                            return;
                        }
                        let mut existing_paths: Vec<String> = this
                            .dialog_favorites
                            .iter()
                            .filter_map(|f| {
                                f.as_str()
                                    .or_else(|| f.get("path").and_then(Value::as_str))
                                    .map(normalize_windows_path)
                            })
                            .filter(|s| !s.is_empty())
                            .collect();
                        let mut added: Vec<String> = Vec::new();
                        for p in dropped {
                            let target_dir = if p.is_dir() {
                                p.as_path()
                            } else if let Some(parent) = p.parent() {
                                parent
                            } else {
                                p.as_path()
                            };
                            let norm = normalize_windows_path(&target_dir.to_string_lossy());
                            if norm.is_empty() {
                                continue;
                            }
                            if !existing_paths.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                existing_paths.push(norm.clone());
                                added.push(norm);
                            }
                        }
                        if added.is_empty() {
                            this.toast_text = Some((
                                i18n::tr_zh_str("所拖放的目录均已在常用收藏夹中"),
                                false,
                            ));
                            cx.notify();
                            return;
                        }
                        this.dialog_favorites = existing_paths
                            .iter()
                            .map(|s| Value::String(s.clone()))
                            .collect();
                        let msg = if added.len() == 1 {
                            i18n::tr_zh_fmt_str("已通过拖放收藏目录：{{v1}}", &[("v1", &format!("{}", added[0]))])
                        } else {
                            i18n::tr_zh_fmt_str("已通过拖放批量收藏 {{count}} 个常用目录", &[("count", &format!("{}", added.len()))])
                        };
                        this.invoke_host_action_and_refresh(
                            "dialog.setFavorites",
                            json!({ "favorites": existing_paths }),
                            msg,
                            "dialog_enhancer",
                            cx,
                        );
                    }))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("常用收藏目录 ({{count}})", &[("count", &format!("{}", favs.len()))])),
                                            )
                                            .child(micro_tag(i18n::tr_zh_str("支持拖放文件夹"), true, pal)),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("直接将本地文件夹（或文件自动取其父目录）拖进此卡片即可瞬间收藏，在打开/保存对话框一键直达")),
                                    ),
                            )
                            .child(
                                std_button("dlg-browse-fav-dir", i18n::tr_zh_str("浏览目录"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("folder-open"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !is_ipc_connected() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("当前为独立预览模式，请手动输入路径或从主程序打开"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let dirty = this.async_dirty.clone();
                                        call_rpc("settings", "dialog.browseDirectory", json!({}), move |v| {
                                            push_control_async("dlg_browse_fav", v, &dirty);
                                        });
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir().items_center())
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::DlgFavPath)).cleanable(true)),
                            )
                            .child(
                                std_button("dlg-add-fav", i18n::tr_zh_str("添加收藏目录"), BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .primary()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw_p = this.lazy_input(super::LazyInputSlot::DlgFavPath).read(cx).value().to_string();
                                        let norm_p = normalize_windows_path(&raw_p);
                                        if norm_p.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请输入或浏览选择一个有效目录路径"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.lazy_input(super::LazyInputSlot::DlgFavPath)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        this.invoke_host_action_and_refresh(
                                            "dialog.addFavorite",
                                            json!({ "path": norm_p }),
                                            i18n::tr_zh_fmt_str("已收藏目录：{{norm_p}}", &[("norm_p", &format!("{}", norm_p))]),
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if favs.is_empty() {
                        notice_banner(
                            "star",
                            pal.text_muted,
                            i18n::tr_zh_str("暂未添加收藏文件夹"),
                            i18n::tr_zh_str("直接从资源管理器拖放文件夹到此卡片，或点击「浏览目录」添加；后续在任意文件对话框按中键或点击浮条即可秒切。"),
                            pal,
                        )
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .children(favs.into_iter().enumerate().map(|(i, f)| {
                                let path_str = f
                                    .as_str()
                                    .or_else(|| f.get("path").and_then(Value::as_str))
                                    .unwrap_or("")
                                    .to_string();
                                let rm_path = path_str.clone();
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .min_h(px(36.0))
                                    .py(px(4.0))
                                    .px(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("folder", 14.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("dlg-fav-path-{i}")),
                                                    ltr_isolate(&path_str).to_string(),
                                                    crate::typography::TYPE_CAPTION,
                                                    FontWeight::MEDIUM,
                                                    pal.text_primary,
                                                )
                                                .flex_1(),
                                            ),
                                    )
                                    .child(
                                        ctrl_flat_trash_button(
                                            SharedString::from(format!("dlg-fav-del-{i}")),
                                            i18n::tr_zh_str("移除此收藏目录"),
                                            pal,
                                        )
                                        .flex_shrink_0()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action_and_refresh(
                                                "dialog.removeFavorite",
                                                json!({ "path": rm_path }),
                                                i18n::tr_zh_str("已移除收藏目录"),
                                                "dialog_enhancer",
                                                cx,
                                            );
                                        })),
                                    )
                            }))
                    }),
            )
            // 2. 应用独立目录记忆与固定工作区（精简紧凑列表 + Pin/Unpin + 确认弹窗清空）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child(i18n::tr_zh_fmt_str("应用专属路径记忆 ({{mem_count}})", &[("mem_count", &format!("{}", mem_count))])),
                                            )
                                            .when(fixed_count > 0, |r| {
                                                r.child(micro_tag(
                                                    i18n::tr_zh_fmt_str("已固定 {{fixed_count}} 项", &[("fixed_count", &format!("{}", fixed_count))]),
                                                    true,
                                                    pal,
                                                ))
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("全量展示所有已学习应用的上次目录；点击「固定工作区」后，该软件每次弹出文件框都将优先锁定在此目录")),
                                    ),
                            )
                            .child(
                                std_button("dlg-clear-mems", i18n::tr_zh_str("清空全部记忆"), BTN_H_COMPACT)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .disabled(mem_count == 0)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_confirm_modal(
                                            i18n::tr_zh_str("确认清空全部应用路径记忆"),
                                            i18n::tr_zh_fmt_str("将清除全部 {{mem_count}} 条应用历史目录及固定工作区记录（不影响上方手动添加的收藏目录）。此操作不可撤销，确定继续？", &[("mem_count", &format!("{}", mem_count))]),
                                            i18n::tr_zh_str("确认清空"),
                                            true,
                                            "dialog.clearAppMemories",
                                            json!({}),
                                            i18n::tr_zh_str("已清空全部应用路径记忆"),
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(if mems.is_empty() {
                        notice_banner(
                            "history",
                            pal.text_muted,
                            i18n::tr_zh_str("暂无已记录的应用路径记忆"),
                            i18n::tr_zh_str("当您在 Photoshop、Word、微信、浏览器等软件中使用「打开 / 保存」对话框并切换目录后，将自动沉淀于此并支持一键固定工作区。"),
                            pal,
                        )
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .children(mems.into_iter().enumerate().map(|(i, m)| {
                                let proc_name = m
                                    .get("processName")
                                    .or_else(|| m.get("appName"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown.exe")
                                    .to_string();
                                let last_path = m
                                    .get("lastPath")
                                    .or_else(|| m.get("path"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let fixed_ws = m
                                    .get("fixedWorkspace")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .trim()
                                    .to_string();
                                let is_fixed = m
                                    .get("isFixed")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let last_ts = m
                                    .get("lastUsedTimestamp")
                                    .and_then(Value::as_i64)
                                    .unwrap_or(0);
                                let ts_label = format_unix_timestamp(last_ts);
                                let display_path = if !fixed_ws.is_empty() {
                                    fixed_ws.clone()
                                } else {
                                    last_path.clone()
                                };
                                let pin_target_path = if is_fixed {
                                    String::new()
                                } else if !fixed_ws.is_empty() {
                                    fixed_ws.clone()
                                } else {
                                    last_path.clone()
                                };
                                let proc_pin = proc_name.clone();
                                let proc_del = proc_name.clone();
                                let next_fixed = !is_fixed;
                                let display_path_text = if display_path.is_empty() {
                                    i18n::tr_zh_str("（暂无记录路径）")
                                } else {
                                    ltr_isolate(&display_path).to_string()
                                };

                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col().items_start_dir())
                                    .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                                    .py(px(7.0))
                                    .px(px(8.0))
                                    .gap(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .w_full()
                                            .min_w_0()
                                            .items_start_dir()
                                            .overflow_hidden()
                                            .gap(px(2.5))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(app_icon_badge(
                                                        get_cached_process_icon(&proc_name),
                                                        if is_fixed { "pin" } else { "app-window" },
                                                        16.0,
                                                        if is_fixed {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    ))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("dlg-mem-proc-{i}")),
                                                            ltr_isolate(&proc_name).to_string(),
                                                            crate::typography::TYPE_BODY,
                                                            FontWeight::SEMIBOLD,
                                                            pal.text_primary,
                                                        ),
                                                    )
                                                    .when(is_fixed, |r| {
                                                        r.child(micro_tag(i18n::tr_zh_str("已固定工作区"), true, pal))
                                                    })
                                                    .when(!ts_label.is_empty(), |r| {
                                                        r.child(
                                                            h_dir()
                                                                .flex_shrink_0()
                                                                .gap(px(4.0))
                                                                .items_center()
                                                                .child(
                                                                    lucide_svg("clock", 11.5)
                                                                        .flex_shrink_0()
                                                                        .text_color(pal.text_muted),
                                                                )
                                                                .child(
                                                                    div()
                                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                        .font_weight(FontWeight::MEDIUM)
                                                                        .text_color(pal.text_muted)
                                                                        .child(ts_label),
                                                                ),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("dlg-mem-path-{i}")),
                                                    display_path_text,
                                                    crate::typography::TYPE_CAPTION,
                                                    FontWeight::MEDIUM,
                                                    pal.text_secondary,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                std_button(
                                                    SharedString::from(format!("dlg-mem-pin-{i}")),
                                                    if is_fixed { i18n::tr_zh_str("取消固定") } else { i18n::tr_zh_str("固定工作区") },
                                                    BTN_H_COMPACT,
                                                )
                                                .flex_shrink_0()
                                                .when(is_fixed, |b| b.primary())
                                                .when(!is_fixed, |b| b.outline())
                                                .icon(t3k_btn_icon("pin"))
                                                .disabled(!is_fixed && pin_target_path.is_empty())
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "dialog.setAppFixedWorkspace",
                                                        json!({
                                                            "processName": proc_pin,
                                                            "workspacePath": pin_target_path,
                                                            "isFixed": next_fixed,
                                                            "appName": proc_pin,
                                                            "path": pin_target_path,
                                                            "fixed": next_fixed,
                                                        }),
                                                        if next_fixed {
                                                            i18n::tr_zh_fmt_str("已为 {{proc_pin}} 固定专属工作区", &[("proc_pin", &format!("{}", proc_pin))])
                                                        } else {
                                                            i18n::tr_zh_fmt_str("已取消 {{proc_pin}} 的固定工作区", &[("proc_pin", &format!("{}", proc_pin))])
                                                        },
                                                        "dialog_enhancer",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                ctrl_flat_trash_button(
                                                    SharedString::from(format!("dlg-mem-del-{i}")),
                                                    i18n::tr_zh_str("删除该应用路径记忆"),
                                                    pal,
                                                )
                                                .flex_shrink_0()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "dialog.removeAppMemory",
                                                        json!({ "processName": proc_del }),
                                                        i18n::tr_zh_fmt_str("已删除 {{proc_del}} 的路径记忆", &[("proc_del", &format!("{}", proc_del))]),
                                                        "dialog_enhancer",
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                    }),
            )
            // 3. 对话框助手进程黑名单（紧凑实体标签流 + 准星抓窗/运行窗口添加 + 默认折叠常用预设微条）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(11.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_fmt_str("对话框助手进程黑名单 ({{count}})", &[("count", &format!("{}", blist.len()))])),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("列入黑名单的软件弹出文件对话框时完全保持原生行为；支持分号/逗号批量录入或直接准星抓取窗口")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button("dlg-bl-screen-pick", i18n::tr_zh_str("屏幕准星抓窗"), BTN_H_COMPACT)
                                            .flex_shrink_0()
                                            .primary()
                                            .icon(t3k_btn_icon("crosshair"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.start_native_screen_window_pick("dlg_blacklist", cx);
                                            })),
                                    )
                                    .child(
                                        std_button(
                                            "dlg-bl-winpicker",
                                            i18n::t_or("", "从运行窗口添加", "Add from Running Windows"),
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .outline()
                                        .icon(t3k_btn_icon("app-window"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_window_picker_modal(
                                                "dlg_blacklist",
                                                i18n::tr_zh_str("选择对话框助手排除应用"),
                                                cx,
                                            );
                                        })),
                                    ),
                            ),
                    )
                    .when(!blist.is_empty(), |col| {
                        let all_bl = blist.clone();
                        col.child(flat_divider(pal)).child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(blist.into_iter().enumerate().map(|(i, proc_name)| {
                                    let p_rm = proc_name.clone();
                                    let cur_list = all_bl.clone();
                                    let rm_tip = SharedString::from(i18n::tr_zh_str("移出黑名单"));
                                    let rm_btn = entity_chip_remove_btn(
                                        SharedString::from(format!("dlg-bl-del-{i}")),
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut next = cur_list.clone();
                                        next.retain(|x| !x.eq_ignore_ascii_case(&p_rm));
                                        this.dialog_blacklist = next.clone();
                                        this.invoke_host_action_and_refresh(
                                            "dialog.setBlacklist",
                                            json!({ "blacklist": next }),
                                            i18n::tr_zh_fmt_str("已将 {{p_rm}} 移出对话框黑名单", &[("p_rm", &format!("{}", p_rm))]),
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    }));
                                    let icon_el = app_icon_badge(
                                        get_cached_process_icon(&proc_name),
                                        "shield",
                                        16.0,
                                        pal.text_muted,
                                    );
                                    removable_entity_chip_custom_icon(
                                        icon_el, proc_name, true, 220.0, pal, rm_btn,
                                    )
                                })),
                        )
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::DlgBlacklist)).cleanable(true)),
                            )
                            .child(
                                std_button("dlg-add-bl", i18n::tr_zh_str("添加排除进程"), BTN_H_STANDARD)
                                    .flex_shrink_0()
                                    .outline()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        let raw_val = this.lazy_input(super::LazyInputSlot::DlgBlacklist).read(cx).value().to_string();
                                        let parsed = parse_multi_process_names(&raw_val);
                                        if parsed.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请输入要排除的进程名（支持 ; / , 分隔批量添加，如 photoshop.exe; wechat.exe）"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        let mut next = blist_add.clone();
                                        let mut added: Vec<String> = Vec::new();
                                        for p in parsed {
                                            if !next.iter().any(|x| x.eq_ignore_ascii_case(&p)) {
                                                next.push(p.clone());
                                                added.push(p);
                                            }
                                        }
                                        this.lazy_input(super::LazyInputSlot::DlgBlacklist)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                        if added.is_empty() {
                                            this.toast_text = Some((i18n::tr_zh_str("所输入的进程均已在对话框黑名单中"), false));
                                            cx.notify();
                                            return;
                                        }
                                        this.dialog_blacklist = next.clone();
                                        let toast_msg = if added.len() == 1 {
                                            i18n::tr_zh_fmt_str("已将 {{v1}} 加入对话框黑名单", &[("v1", &format!("{}", added[0]))])
                                        } else {
                                            i18n::tr_zh_fmt_str("已批量将 {{count}} 个进程加入对话框黑名单", &[("count", &format!("{}", added.len()))])
                                        };
                                        this.invoke_host_action_and_refresh(
                                            "dialog.setBlacklist",
                                            json!({ "blacklist": next }),
                                            toast_msg,
                                            "dialog_enhancer",
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    // 默认折叠的「+ 常用预设」展开微条（点击按需展开，彻底消灭首屏视觉噪音）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .id("dlg-bl-presets-toggle")
                                    .h(px(26.0))
                                    .px(px(9.0))
                                    .gap(px(5.0))
                                    .items_center()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.surface_elevated).border_color(pal.border_subtle))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags
                                            .insert("dlg_bl_presets_open".into(), !bl_presets_open);
                                        cx.notify();
                                    }))
                                    .child(
                                        lucide_svg(
                                            if bl_presets_open { "chevron-down" } else { "plus" },
                                            12.0,
                                        )
                                        .flex_shrink_0()
                                        .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(if bl_presets_open {
                                                i18n::t_or("", "收起常用预设", "Hide Common Presets")
                                            } else {
                                                i18n::t_or("", "常用预设", "Common Presets")
                                            }),
                                    ),
                            )
                            .when(bl_presets_open, |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .items_center()
                                        .children(COMMON_APP_PRESETS.iter().take(8).enumerate().map(
                                            |(pi, app)| {
                                                let proc_s = app.process;
                                                let already = blist_presets
                                                    .iter()
                                                    .any(|x| x.eq_ignore_ascii_case(proc_s));
                                                let bl_now = blist_presets.clone();
                                                let lbl_str = format!(
                                                    "{} ({})",
                                                    i18n::tr_zh_str(app.label),
                                                    ltr_isolate(proc_s)
                                                );
                                                h_dir()
                                                    .id(SharedString::from(format!("dlg-bl-preset-{pi}")))
                                                    .h(crate::typography::spx(BTN_H_COMPACT))
                                                    .max_w_full()
                                                    .overflow_hidden()
                                                    .px(px(9.0))
                                                    .rounded(px(R_CONTROL))
                                                    .gap(px(5.5))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if already {
                                                        pal.surface_bg
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .border_1()
                                                    .border_color(if already {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .when(!already, |el| {
                                                        el.hover(move |s| {
                                                            s.bg(pal.surface_elevated)
                                                                .border_color(pal.border_subtle)
                                                                .text_color(pal.text_primary)
                                                        })
                                                    })
                                                    .child(app_icon_badge(
                                                        get_cached_process_icon(proc_s),
                                                        "app-window",
                                                        15.0,
                                                        if already {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_muted
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if already {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if already {
                                                                pal.text_primary
                                                            } else {
                                                                pal.text_secondary
                                                            })
                                                            .child(lbl_str),
                                                    )
                                                    .when(already, |el| {
                                                        el.child(
                                                            lucide_svg("check", 11.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.accent_text),
                                                        )
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let mut next = bl_now.clone();
                                                        if already {
                                                            next.retain(|x| !x.eq_ignore_ascii_case(proc_s));
                                                        } else {
                                                            next.push(proc_s.to_string());
                                                            this.request_process_icons_for([proc_s.to_string()], cx);
                                                        }
                                                        this.dialog_blacklist = next.clone();
                                                        this.invoke_host_action_and_refresh(
                                                            "dialog.setBlacklist",
                                                            json!({ "blacklist": next }),
                                                            if already {
                                                                i18n::tr_zh_fmt_str(
                                                                    "已移出黑名单：{{proc_s}}",
                                                                    &[("proc_s", &format!("{}", proc_s))],
                                                                )
                                                            } else {
                                                                i18n::tr_zh_fmt_str(
                                                                    "已加入黑名单：{{proc_s}}",
                                                                    &[("proc_s", &format!("{}", proc_s))],
                                                                )
                                                            },
                                                            "dialog_enhancer",
                                                            cx,
                                                        );
                                                    }))
                                            },
                                        )),
                                )
                            }),
                    ),
            )
            .into_any_element()
    }

}
