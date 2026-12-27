// ─────────────────────────────────────────────────────────────────────────────
// settings_control/file_locksmith.rs — 文件占用解锁诊断工作台 (file_locksmith)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
    /// 统一处理拖入「文件占用解锁」的文件/目录路径（原生 OLE on_drop 与管理员 UIPI 穿透桥共享 SSOT）
    pub(in crate::views::settings_view) fn handle_file_locksmith_dropped_paths(
        &mut self,
        dropped: &[std::path::PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = dropped.first() else {
            return;
        };
        let norm = normalize_windows_path(&first.to_string_lossy());
        if norm.is_empty() {
            return;
        }
        let fill = norm.clone();
        if let Some(inp) = self.inputs.text_inputs.get("fl-manual-path").cloned() {
            inp.update(cx, |s, cx| s.set_value(fill, window, cx));
        }
        self.invoke_host_action(
            "system.openFileLocksmith",
            json!({ "path": norm }),
            i18n::tr_zh_fmt_str("已开始检测占用进程：{{norm}}", &[("norm", &format!("{}", norm))]),
            cx,
        );
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 7. 文件占用解锁 (file_locksmith) — 紧凑一体极简诊断卡片
    // ═════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_file_locksmith_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        let manual_path_inp = self.get_or_create_input(
            "fl-manual-path",
            &i18n::tr_zh_str("粘贴或输入被占用文件 / 文件夹完整路径（自动清理引号）..."),
            window,
            cx,
        );
        let manual_path_for_btn = manual_path_inp.clone();

        let fl_dom = self.domains.get("file_locksmith");
        let shell_enabled = fl_dom
            .and_then(|v| v.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let shift_only = fl_dom
            .and_then(|v| v.get("shiftOnly"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        elevated_card(pal)
            .id("fl-instant-dropzone")
            .p(px(14.0))
            .gap(px(10.0))
            .on_drop(cx.listener(move |this, paths: &gpui_kit::ExternalPaths, window, cx| {
                this.handle_file_locksmith_dropped_paths(paths.paths(), window, cx);
            }))
            // 顶部精炼单行标题 + 右侧轻量状态胶囊
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                lucide_svg("lock-open", 15.0)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("文件占用即时诊断台")),
                            ),
                    )
                    .child(if shell_enabled {
                        calm_dot_badge(
                            if shift_only {
                                i18n::t_or_str(
                                    "",
                                    "右键菜单已集成 · Shift+右键",
                                    "Context Menu Active · Shift+Right-Click",
                                )
                            } else {
                                i18n::t_or_str("", "右键菜单已集成", "Context Menu Active")
                            },
                            pal.success,
                            pal,
                        )
                    } else {
                        calm_dot_badge(i18n::tr_zh_str("右键菜单未开启"), pal.text_muted, pal)
                    }),
            )
            // 中间柔和底拖放区 + 右侧内嵌「选择文件 / 选择文件夹」双微按钮
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.accent_border)
                    .flex()
                    .when(is_narrow, |d| d.flex_col().items_start_dir())
                    .when(!is_narrow, |d| d.flex_row_dir().items_center().justify_between())
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("folder-input", 15.5).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "将无法删除的文件或文件夹拖放至此处即刻排查",
                                                "Drop a locked file or folder here to inspect immediately",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str(
                                                "松手即自动扫描全部锁定句柄与关联进程，无需先开启系统右键菜单",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button(
                                    "fl-pick-file",
                                    i18n::t_or("", "选择文件", "Select File"),
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("file"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str(
                                                "当前为独立预览模式，请从 Tools3000 主程序打开以选择文件",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    let q_act = this.pending_action_results.clone();
                                    let dirty = this.async_dirty.clone();
                                    call_rpc(
                                        "settings",
                                        "system.browseFileLocksmithTarget",
                                        json!({ "folder": false }),
                                        move |v| {
                                            if let Ok(mut g) = q_act.lock() {
                                                g.push(("_file_locksmith_browse".into(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        },
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "fl-pick-folder",
                                    i18n::t_or("", "选择文件夹", "Select Folder"),
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if !is_ipc_connected() {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str(
                                                "当前为独立预览模式，请从 Tools3000 主程序打开以选择文件夹",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    }
                                    let q_act = this.pending_action_results.clone();
                                    let dirty = this.async_dirty.clone();
                                    call_rpc(
                                        "settings",
                                        "system.browseFileLocksmithTarget",
                                        json!({ "folder": true }),
                                        move |v| {
                                            if let Ok(mut g) = q_act.lock() {
                                                g.push(("_file_locksmith_browse".into(), v));
                                            }
                                            dirty.store(true, Ordering::Release);
                                        },
                                    );
                                })),
                            ),
                    ),
            )
            // 底部紧贴的一体化路径栏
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
                            .child(t3k_input(&manual_path_inp, BTN_H_STANDARD).cleanable(true)),
                    )
                    .child(
                        std_button("fl-inspect-manual", i18n::tr_zh_str("检测占用"), BTN_H_STANDARD)
                            .flex_shrink_0()
                            .primary()
                            .icon(t3k_btn_icon("lock-open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let raw = manual_path_for_btn.read(cx).value().to_string();
                                let norm = normalize_windows_path(&raw);
                                if norm.is_empty() {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str("请先拖放、选择或输入要检测的文件/文件夹路径"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                this.invoke_host_action(
                                    "system.openFileLocksmith",
                                    json!({ "path": norm }),
                                    i18n::tr_zh_fmt_str("已打开文件占用解锁检测器：{{norm}}", &[("norm", &format!("{}", norm))]),
                                    cx,
                                );
                            })),
                    ),
            )
    }

}
