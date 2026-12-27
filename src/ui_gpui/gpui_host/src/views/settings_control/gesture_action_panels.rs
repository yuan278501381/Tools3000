// ─────────────────────────────────────────────────────────────────────────────
// settings_control/gesture_action_panels.rs — 手势编辑器 4 类扩展动作面板
//
// 职责：高内聚承接「快捷键 / 启动应用 / 终端命令 / Lua 脚本」动作表单渲染，
// 落实主角置顶、因果显隐、精简速插与默认折叠环境/权限的高呼吸感布局。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 焦点 ② · 快捷键面板（机械内凹 3D PBT 拟物录键槽 + 一键清空 + 轻盈手动微调输入框）
    pub(super) fn render_action_hotkey_panel(
        &self,
        inp: &GestureEditorInputs,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hk_rec = self.hotkey_ui.inline_hotkey_target.as_deref() == Some("gst-hotkey");
        let cur_ks = inp.keystroke.read(cx).value().trim().to_string();
        let quick_ks = ["Alt+Left", "Alt+Right", "Ctrl+W", "Ctrl+Shift+T", "Ctrl+T", "Ctrl+C", "Ctrl+V", "Win+D", "Win+Tab", "Alt+F4"];
        let ks_in_quick = inp.keystroke.clone();
        let ks_in_clear = inp.keystroke.clone();

        v_flex().w_full().gap(px(8.0))
            .child(
                h_dir().w_full().gap(px(8.0)).items_center().flex_wrap()
                    .child(
                        div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                            hotkey_recorder_slot("gst-rec-hk", hk_rec, false, pal)
                                .min_w(spx(156.0))
                                .tooltip(|w, cx| {
                                    Tooltip::new(i18n::t_or(
                                        "",
                                        "点击录制快捷键（Esc 取消）",
                                        "Click to record shortcut (Esc to cancel)",
                                    ))
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    if this.hotkey_ui.inline_hotkey_target.as_deref() == Some("gst-hotkey") {
                                        this.cancel_hotkey_recording(cx);
                                    } else {
                                        this.begin_inline_hotkey_recording("gst-hotkey", true, window, cx);
                                    }
                                }))
                                .child(if hk_rec {
                                    hotkey_recording_prompt(i18n::tr_zh_str("请按键... (Esc取消)"), pal)
                                        .into_any_element()
                                } else if cur_ks.is_empty() {
                                    hotkey_empty_prompt(i18n::tr_zh_str("未绑定 · 点击录制"), pal)
                                        .into_any_element()
                                } else {
                                    kbd_combo(&cur_ks, pal).into_any_element()
                                }),
                        ),
                    )
                    .when(!cur_ks.is_empty(), |row| {
                        row.child(
                            div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                                ctrl_flat_trash_button(
                                    "gst-clr-hk",
                                    i18n::tr_zh_str("清空快捷键"),
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.hotkey_ui.inline_hotkey_target.as_deref() == Some("gst-hotkey") {
                                        this.cancel_hotkey_recording(cx);
                                    }
                                    ks_in_clear.update(cx, |s, cx| s.set_value(String::new(), window, cx));
                                    cx.notify();
                                })),
                            ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.0))
                            .child(t3k_input(&inp.keystroke, BTN_H_STANDARD).cleanable(true)),
                    ),
            )
            .child(
                h_dir().gap(px(4.0)).flex_wrap().children(quick_ks.into_iter().enumerate().map(|(ki, k)| {
                    let ksin = ks_in_quick.clone();
                    clickable_kbd_preset_pill(SharedString::from(format!("gst-qks-{ki}")), k, false, pal)
                        .on_click(cx.listener(move |_, _, window, cx| {
                            ksin.update(cx, |s, cx| s.set_value(k.to_string(), window, cx));
                            cx.notify();
                        }))
                })),
            )
            .into_any_element()
    }

    /// 焦点 ② · 启动应用面板（清晰字段标签 + 严格因果联动：仅激活/切换模式展示匹配规则）
    pub(super) fn render_action_program_panel(
        &self,
        inp: &GestureEditorInputs,
        is_narrow: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let run_mode_now = self.ui_strings.get("gst_edit_run_mode").cloned().unwrap_or_else(|| "always_new".into());
        let show_match_fields = run_mode_now != "always_new";
        let run_modes: [(&'static str, String); 3] = [
            ("activate_or_run", i18n::tr_zh_str("激活已有窗口或启动")),
            ("toggle_or_run", i18n::tr_zh_str("显隐切换（已前台则最小化）")),
            ("always_new", i18n::tr_zh_str("每次新建实例")),
        ];
        v_flex().w_full().gap(px(10.0))
            .child(
                div().flex().when(is_narrow, |d| d.flex_col()).when(!is_narrow, |d| d.flex_row_dir()).gap(px(10.0))
                    .child(
                        v_flex().flex_1().min_w_0().gap(px(4.0))
                            .child(editor_caption(i18n::t_or("", "程序路径", "Program Path"), pal.text_secondary))
                            .child(t3k_input(&inp.prog_path, BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        v_flex().flex_1().min_w_0().gap(px(4.0))
                            .child(editor_caption(i18n::tr_zh_str("启动参数（可选）"), pal.text_secondary))
                            .child(t3k_input(&inp.prog_args, BTN_H_STANDARD).cleanable(true)),
                    ),
            )
            .child(
                h_dir().gap(px(8.0)).items_center().flex_wrap()
                    .child(editor_caption(i18n::tr_zh_str("窗口激活策略："), pal.text_muted))
                    .child(segmented_track(pal).flex_wrap().children(run_modes.iter().map(|(mid, mlbl)| {
                        let next_m = (*mid).to_string();
                        segmented_item(SharedString::from(format!("gst-rmode-{mid}")), mlbl.clone(), run_mode_now == *mid, 24.0, pal)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.ui_strings.insert("gst_edit_run_mode".into(), next_m.clone());
                                cx.notify();
                            }))
                    }))),
            )
            .when(show_match_fields, |col| {
                col.child(
                    v_flex().w_full().gap(px(6.0))
                        .child(editor_caption(i18n::t_or("", "精准窗口匹配（可选）", "Window Matching (Optional)"), pal.text_muted))
                        .child(
                            div().flex().when(is_narrow, |d| d.flex_col()).when(!is_narrow, |d| d.flex_row_dir()).gap(px(8.0))
                                .child(div().flex_1().min_w_0().child(t3k_input(&inp.match_cmd, BTN_H_STANDARD).cleanable(true)))
                                .child(div().flex_1().min_w_0().child(t3k_input(&inp.match_title, BTN_H_STANDARD).cleanable(true))),
                        ),
                )
            })
            .into_any_element()
    }

    /// 焦点 ② · 终端命令面板（主角命令区置顶 + 精简变量条 + 执行环境折叠带实时摘要）
    pub(super) fn render_action_shell_panel(
        &self,
        inp: &GestureEditorInputs,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shell_type_now = self.ui_strings.get("gst_edit_shell_type").cloned().unwrap_or_else(|| "powershell".into());
        let shell_style_now = self.ui_strings.get("gst_edit_shell_style").cloned().unwrap_or_else(|| "keep_open".into());
        let shell_wdmode_now = self.ui_strings.get("gst_edit_shell_wdmode").cloned().unwrap_or_else(|| "context_window".into());
        let shell_use_wt_now = *self.ui_flags.get("gst_edit_shell_wt").unwrap_or(&false);
        let shell_admin_now = *self.ui_flags.get("gst_edit_shell_admin").unwrap_or(&false);
        let env_open = *self.ui_flags.get("gst_shell_env_open").unwrap_or(&false) || shell_wdmode_now == "custom";

        let win_styles: [(&'static str, String); 3] = [
            ("keep_open", i18n::t_or_str("", "保持窗口", "Keep open")),
            ("normal", i18n::t_or_str("", "执行后关闭", "Close after run")),
            ("hidden", i18n::t_or_str("", "后台静默", "Run hidden")),
        ];
        let wd_modes: [(&'static str, String); 3] = [
            ("context_window", i18n::tr_zh_str("当前窗口目录")),
            ("custom", i18n::tr_zh_str("自定义工作目录")),
            ("user_home", i18n::tr_zh_str("用户主目录")),
        ];
        let vars: [(&'static str, String); 5] = [
            ("{{dir}}", i18n::tr_zh_str("当前目录")), ("{{file}}", i18n::tr_zh_str("选中文件")),
            ("{{title}}", i18n::tr_zh_str("窗口标题")), ("{{exe}}", i18n::tr_zh_str("进程路径")),
            ("{{clipboard}}", i18n::tr_zh_str("剪贴板")),
        ];
        let style_lbl = win_styles.iter().find(|(k, _)| *k == shell_style_now).map(|(_, l)| l.as_str()).unwrap_or("");
        let wd_lbl = wd_modes.iter().find(|(k, _)| *k == shell_wdmode_now).map(|(_, l)| l.as_str()).unwrap_or("");
        let mut env_summary = format!("{shell_type_now} · {style_lbl} · {wd_lbl}");
        if shell_admin_now {
            env_summary.push_str(" · UAC");
        }
        let (scmd_in_tpl, scmd_in_var, name_in_tpl) = (inp.shell_cmd.clone(), inp.shell_cmd.clone(), inp.name.clone());

        v_flex().w_full().gap(px(9.0))
            .child(
                h_dir().gap(px(6.0)).flex_wrap().items_center()
                    .child(editor_caption(i18n::tr_zh_str("一键模板："), pal.text_muted))
                    .children([
                        ("open_wt", i18n::tr_zh_str("在此打开终端"), "powershell", "keep_open", "context_window", true, ""),
                        ("open_cmd", i18n::tr_zh_str("在此打开 CMD"), "cmd", "keep_open", "context_window", false, ""),
                        ("copy_dir", i18n::tr_zh_str("复制当前目录路径"), "powershell", "hidden", "context_window", false, "Set-Clipboard -Value '{{dir}}'"),
                    ].into_iter().map(|(tid, tlbl, t_sh, t_st, t_wd, t_wt, t_cmd)| {
                        let (sc, ni, tlbl_clk) = (scmd_in_tpl.clone(), name_in_tpl.clone(), tlbl.clone());
                        std_button(SharedString::from(format!("gst-sh-tpl-{tid}")), &tlbl, BTN_H_COMPACT)
                            .outline().icon(t3k_btn_icon("terminal"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ui_strings.insert("gst_edit_shell_type".into(), t_sh.into());
                                this.ui_strings.insert("gst_edit_shell_style".into(), t_st.into());
                                this.ui_strings.insert("gst_edit_shell_wdmode".into(), t_wd.into());
                                this.ui_flags.insert("gst_edit_shell_wt".into(), t_wt);
                                this.ui_flags.insert("gst_edit_shell_admin".into(), false);
                                sc.update(cx, |s, cx| s.set_value(t_cmd, window, cx));
                                if ni.read(cx).value().trim().is_empty() {
                                    ni.update(cx, |s, cx| s.set_value(tlbl_clk.clone(), window, cx));
                                    this.ui_strings.insert("gst_auto_filled_name".into(), tlbl_clk.clone());
                                }
                                this.toast_text = Some((i18n::tr_zh_fmt_str("已套用 Shell 模板：{{name}}", &[("name", &tlbl_clk)]), false));
                                cx.notify();
                            }))
                    })),
            )
            .child(t3k_textarea(&inp.shell_cmd))
            .child(
                h_dir().gap(px(5.0)).flex_wrap().items_center()
                    .child(editor_caption(i18n::tr_zh_str("插入上下文变量："), pal.text_muted))
                    .children(vars.iter().enumerate().map(|(vi, (tok, vdesc))| {
                        let (sc, tok_s, tip_s) = (scmd_in_var.clone(), *tok, format!("{tok} — {vdesc}"));
                        div().id(SharedString::from(format!("gst-sh-var-{vi}")))
                            .px(px(7.5)).py(px(2.5)).rounded(px(R_CHIP))
                            .bg(pal.surface_elevated).border_1().border_color(pal.border_hairline).cursor_pointer()
                            .font_family(cached_mono_font_family()).text_size(fpx(TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary)
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border).text_color(pal.accent_text))
                            .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let cur = sc.read(cx).value().to_string();
                                let next = if cur.is_empty() || cur.ends_with([' ', '\n', '\'']) { format!("{cur}{tok_s}") } else { format!("{cur} {tok_s}") };
                                sc.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            }))
                            .child(ltr_isolate(tok))
                    })),
            )
            .child(
                v_flex().w_full().rounded(px(R_CONTROL)).bg(pal.surface_elevated).border_1().border_color(pal.border_hairline).overflow_hidden()
                    .child(
                        h_dir().id("gst-shell-env-toggle").w_full().px(px(11.0)).py(px(8.0)).cursor_pointer()
                            .items_center().justify_between().gap(px(8.0)).hover(move |s| s.bg(pal.wash))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !*this.ui_flags.get("gst_shell_env_open").unwrap_or(&false);
                                this.ui_flags.insert("gst_shell_env_open".into(), next);
                                cx.notify();
                            }))
                            .child(
                                h_dir().flex_shrink_0().gap(px(6.0)).items_center()
                                    .child(lucide_svg(if env_open { "chevron-down" } else { icon_chevron_forward() }, 12.5).text_color(pal.text_muted))
                                    .child(editor_caption(i18n::t_or("", "执行环境与权限", "Runtime & Permissions"), pal.text_primary)),
                            )
                            .child(div().flex_1().min_w_0().text_end_dir().truncate().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_muted).child(env_summary)),
                    )
                    .when(env_open, |box_c| {
                        box_c.child(flat_divider(pal)).child(
                            v_flex().w_full().p(px(11.0)).gap(px(8.0))
                                .child(
                                    h_dir().gap(px(8.0)).flex_wrap().items_center()
                                        .child(editor_caption(i18n::t_or("", "终端引擎：", "Shell:"), pal.text_muted))
                                        .child(segmented_track(pal).children(["powershell", "cmd", "pwsh"].into_iter().map(|sh| {
                                            segmented_item(SharedString::from(format!("gst-sh-eng-{sh}")), sh, shell_type_now == sh, 24.0, pal)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("gst_edit_shell_type".into(), sh.into());
                                                    cx.notify();
                                                }))
                                        }))),
                                )
                                .child(
                                    h_dir().gap(px(8.0)).flex_wrap().items_center()
                                        .child(editor_caption(i18n::t_or("", "窗口行为：", "Window:"), pal.text_muted))
                                        .child(segmented_track(pal).flex_wrap().children(win_styles.iter().map(|(st_id, st_lbl)| {
                                            let next_st = (*st_id).to_string();
                                            segmented_item(SharedString::from(format!("gst-sh-sty-{st_id}")), st_lbl.clone(), shell_style_now == *st_id, 24.0, pal)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("gst_edit_shell_style".into(), next_st.clone());
                                                    cx.notify();
                                                }))
                                        }))),
                                )
                                .child(
                                    h_dir().gap(px(8.0)).flex_wrap().items_center()
                                        .child(editor_caption(i18n::t_or("", "工作目录：", "Directory:"), pal.text_muted))
                                        .child(segmented_track(pal).flex_wrap().children(wd_modes.iter().map(|(wm_id, wm_lbl)| {
                                            let next_wm = (*wm_id).to_string();
                                            segmented_item(SharedString::from(format!("gst-sh-wdm-{wm_id}")), wm_lbl.clone(), shell_wdmode_now == *wm_id, 24.0, pal)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("gst_edit_shell_wdmode".into(), next_wm.clone());
                                                    cx.notify();
                                                }))
                                        })))
                                        .when(shell_wdmode_now == "custom", |r| {
                                            r.child(div().flex_1().min_w(px(180.0)).child(t3k_input(&inp.shell_dir, BTN_H_STANDARD).cleanable(true)))
                                        }),
                                )
                                .child(
                                    h_dir().gap(px(14.0)).flex_wrap().items_center()
                                        .child(
                                            h_dir().gap(px(6.0)).items_center()
                                                .child(Switch::new("gst-sh-wt-sw").checked(shell_use_wt_now).on_change(cx.listener(|this, v, _, cx| {
                                                    this.ui_flags.insert("gst_edit_shell_wt".into(), *v);
                                                    cx.notify();
                                                })))
                                                .child(editor_caption(i18n::tr_zh_str("优先在 Windows Terminal 中打开"), pal.text_secondary)),
                                        )
                                        .child(
                                            h_dir().gap(px(6.0)).items_center()
                                                .child(Switch::new("gst-sh-admin-sw").checked(shell_admin_now).on_change(cx.listener(|this, v, _, cx| {
                                                    this.ui_flags.insert("gst_edit_shell_admin".into(), *v);
                                                    cx.notify();
                                                })))
                                                .child(editor_caption(i18n::tr_zh_str("以管理员权限运行 (UAC)"), pal.text_secondary)),
                                        ),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// 焦点 ② · Lua 脚本面板（代码框置顶 + 精简短芯片速插 + 10 项权限默认折叠管控）
    pub(super) fn render_action_lua_panel(
        &self,
        inp: &GestureEditorInputs,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cur_lua_perms = extract_lua_permissions(self.ui_values.get("gst_edit_lua_perms"));
        let perm_cnt_s = cur_lua_perms.len().to_string();
        let perm_total_s = LUA_PERMISSION_SPECS.len().to_string();
        let perm_badge = tools3000_settings_model::i18n::format_interpolated(
            &i18n::t_or_str(
                "gesture.lua.permsBadge",
                "已授权 {{count}} / {{total}} 项 t3k.* 权限",
                "{{count}} / {{total}} t3k.* permissions enabled",
            ),
            &[("count", perm_cnt_s.as_str()), ("total", perm_total_s.as_str())],
            is_rtl(),
        );
        let perms_open = *self.ui_flags.get("gst_lua_perms_open").unwrap_or(&false);
        let quick_snippets: [(&str, SharedString, &str); 5] = [
            ("toast", i18n::t_or("", "弹窗提示", "Toast"), "t3k.toast(\"Hello!\")"),
            ("proc", i18n::t_or("", "当前进程", "Active App"), "local p = t3k.window.getProcess()"),
            ("clip", i18n::t_or("", "读剪贴板", "Clipboard"), "local s = t3k.clipboard.getText()"),
            ("keys", i18n::t_or("", "发快捷键", "Send Keys"), "t3k.keyboard.sendKeys(\"Ctrl+C\")"),
            ("open", i18n::t_or("", "打开网址", "Open URL"), "t3k.shell.open(\"https://\")"),
        ];
        let lua_in_snippet = inp.lua.clone();

        v_flex().w_full().gap(px(9.0))
            .child(t3k_textarea(&inp.lua))
            .child(
                h_dir().w_full().gap(px(5.0)).flex_wrap().items_center()
                    .child(editor_caption(i18n::t_or("", "快捷插入：", "Quick insert:"), pal.text_muted))
                    .children(quick_snippets.into_iter().map(|(sid, lbl, snippet)| {
                        let area = lua_in_snippet.clone();
                        div().id(SharedString::from(format!("gst-lua-snip-{sid}")))
                            .px(px(8.0)).py(px(3.0)).rounded(px(R_CHIP))
                            .bg(pal.surface_elevated).border_1().border_color(pal.border_hairline).cursor_pointer()
                            .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary)
                            .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border).text_color(pal.accent_text))
                            .tooltip(move |w, cx| Tooltip::new(snippet).build(w, cx))
                            .on_click(cx.listener(move |_, _, window, cx| {
                                let cur = area.read(cx).value().to_string();
                                let next = if cur.trim().is_empty() { snippet.to_string() } else if cur.ends_with('\n') { format!("{cur}{snippet}") } else { format!("{cur}\n{snippet}") };
                                area.update(cx, |s, cx| s.set_value(next, window, cx));
                                cx.notify();
                            }))
                            .child(lbl)
                    })),
            )
            .child(
                v_flex().w_full().rounded(px(R_CONTROL)).bg(pal.surface_elevated).border_1().border_color(pal.border_hairline).overflow_hidden()
                    .child(
                        h_dir().id("gst-lua-perms-toggle").w_full().px(px(11.0)).py(px(8.0)).cursor_pointer()
                            .items_center().justify_between().gap(px(8.0)).hover(move |s| s.bg(pal.wash))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let next = !*this.ui_flags.get("gst_lua_perms_open").unwrap_or(&false);
                                this.ui_flags.insert("gst_lua_perms_open".into(), next);
                                cx.notify();
                            }))
                            .child(
                                h_dir().flex_shrink_0().gap(px(6.0)).items_center()
                                    .child(lucide_svg(if perms_open { "chevron-down" } else { icon_chevron_forward() }, 12.5).text_color(pal.text_muted))
                                    .child(editor_caption(i18n::t_or("", "脚本能力授权", "Script Permissions"), pal.text_primary)),
                            )
                            .child(micro_tag(perm_badge, cur_lua_perms.len() < LUA_PERMISSION_SPECS.len(), pal)),
                    )
                    .when(perms_open, |box_c| {
                        box_c.child(flat_divider(pal)).child(
                            v_flex().w_full().p(px(11.0)).gap(px(8.0))
                                .when(cur_lua_perms.len() < LUA_PERMISSION_SPECS.len(), |col| {
                                    col.child(
                                        h_dir().justify_end().child(
                                            std_button("gst-lua-perm-all", i18n::t_or_str("", "全选默认", "Select All"), BTN_H_COMPACT).ghost()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.ui_values.insert("gst_edit_lua_perms".into(), json!(DEFAULT_LUA_PERMISSIONS));
                                                    cx.notify();
                                                })),
                                        ),
                                    )
                                })
                                .child(h_dir().gap(px(5.0)).flex_wrap().children(LUA_PERMISSION_SPECS.iter().enumerate().map(|(pi, (pkey, pzh, pen))| {
                                    let checked = cur_lua_perms.iter().any(|x| x == pkey);
                                    let pkey_owned = (*pkey).to_string();
                                    selectable_chip(SharedString::from(format!("gst-lua-perm-{pi}")), i18n::t_or_str("", pzh, pen), checked, pal)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let mut next = extract_lua_permissions(this.ui_values.get("gst_edit_lua_perms"));
                                            if let Some(pos) = next.iter().position(|x| x == &pkey_owned) {
                                                if next.len() > 1 { next.remove(pos); }
                                            } else {
                                                next.push(pkey_owned.clone());
                                            }
                                            this.ui_values.insert("gst_edit_lua_perms".into(), json!(next));
                                            cx.notify();
                                        }))
                                }))),
                        )
                    }),
            )
            .into_any_element()
    }
}
