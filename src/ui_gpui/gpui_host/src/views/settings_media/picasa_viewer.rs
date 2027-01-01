// ─────────────────────────────────────────────────────────────────────────────
// settings_media/picasa_viewer.rs — Picasa 看图器格式关联与快捷键工作台 (picasa_viewer)
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::h_flex;
use gpui_kit::AnyElement;

use super::*;

/// Picasa 看图器真实快捷键速查表（100% 对齐 src/viewer/src/app.rs）
pub(super) const PICASA_REAL_SHORTCUTS: &[(&str, &str)] = &[
    ("鼠标滚轮", "以光标为中心无级缩放"),
    ("双击 / 0 / 1", "适配窗口与 1:1 原始像素切换"),
    ("← / →", "切换同目录上 / 下一张图片"),
    ("F5", "启动 / 暂停幻灯片自动放映"),
    ("Q / E · Ctrl+Shift+R / Ctrl+R", "逆时针 / 顺时针旋转 90°"),
    ("Enter", "切换全屏浏览模式"),
    ("P", "一键贴图置顶到屏幕"),
    ("3", "切换 360° 全景漫游模式"),
    ("Esc", "极速退出看图器"),
];

/// Picasa 快捷键渲染片段类型（区分纯鼠标操作与实体键盘键帽）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PicasaShortcutToken<'a> {
    MouseWheel,
    DoubleClick,
    Keyboard(&'a str),
}

/// 将 Picasa 快捷键规则字符串按 `·` 分组、按 `/` 分项解析为语义片段，供 UI 渲染与回归测试共享
fn parse_picasa_shortcut_groups(keys: &str) -> Vec<Vec<PicasaShortcutToken<'_>>> {
    keys.trim()
        .split('·')
        .map(|group| {
            group
                .split('/')
                .map(str::trim)
                .filter(|tok| !tok.is_empty())
                .map(|tok| match tok {
                    "鼠标滚轮" => PicasaShortcutToken::MouseWheel,
                    "双击" => PicasaShortcutToken::DoubleClick,
                    other => PicasaShortcutToken::Keyboard(other),
                })
                .collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect()
}

/// 清爽微晶鼠标操作胶囊（与 24px 标准 3D PBT 实体键帽严格等高对齐）
fn picasa_mouse_action_pill(icon: &'static str, label_zh: &str, pal: GpuiPalette) -> Div {
    h_dir()
        .h(crate::typography::spx(24.0))
        .px(crate::typography::spx(8.0))
        .gap(px(4.5))
        .flex_shrink_0()
        .items_center()
        .rounded(px(R_CHIP + 1.0))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .child(lucide_svg(icon, 12.5).text_color(pal.text_secondary))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_primary)
                .whitespace_nowrap()
                .child(i18n::tr_zh(label_zh)),
        )
}

/// 将 Picasa 快捷键表项精准拆分为独立 3D PBT 键帽与鼠标微晶胶囊（彻底杜绝整句塞进超长单键帽）
fn render_picasa_shortcut_visual(keys: &str, pal: GpuiPalette) -> AnyElement {
    let groups = parse_picasa_shortcut_groups(keys);
    if let [single_group] = groups.as_slice()
        && let [PicasaShortcutToken::MouseWheel] = single_group.as_slice() {
            return picasa_mouse_action_pill("mouse", "鼠标滚轮", pal).into_any_element();
        }
    let mut row = h_flex().gap(px(4.5)).items_center().flex_wrap();
    for (g_idx, group) in groups.into_iter().enumerate() {
        if g_idx > 0 {
            row = row.child(
                div()
                    .px(px(2.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child("·"),
            );
        }
        for (a_idx, tok) in group.into_iter().enumerate() {
            if a_idx > 0 {
                row = row.child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child("/"),
                );
            }
            match tok {
                PicasaShortcutToken::MouseWheel => {
                    row = row.child(picasa_mouse_action_pill("mouse", "鼠标滚轮", pal));
                }
                PicasaShortcutToken::DoubleClick => {
                    row = row.child(picasa_mouse_action_pill("mouse-pointer-click", "双击", pal));
                }
                PicasaShortcutToken::Keyboard(combo) => {
                    row = row.child(kbd_combo(combo, pal));
                }
            }
        }
    }
    row.into_any_element()
}


impl SettingsAppView {
    // ═══════════════════════════════════════════════════════════════════════════
    // 7. Picasa 看图器工作台 (picasa_viewer) — 缺失告警 + 格式关联概览 + UserChoice 冲突提示 + 动态真实格式高亮 + 真实快捷键
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_picasa_viewer_workbench(
        &mut self,
        pal: GpuiPalette,
        _is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let catalog_fmt_count: usize = REAL_PICASA_FORMAT_GROUPS
            .iter()
            .map(|(_, exts)| exts.len())
            .sum();
        let is_simple_mode = matches!(self.view_mode, SettingsViewMode::Simple);
        let formats_expanded = self
            .ui_flags
            .get("pic_formats_expanded")
            .copied()
            .unwrap_or(!is_simple_mode);

        let pdom = self.domains.get("picasa");
        let pdom_settings = pdom
            .and_then(|v| v.get("settings"))
            .filter(|s| s.is_object())
            .or(pdom);
        let installed = pdom
            .and_then(|v| v.get("installed"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let exe_path = pdom
            .and_then(|v| {
                v.get("exePath")
                    .or_else(|| v.get("binaryPath"))
                    .or_else(|| v.get("binary"))
            })
            .or_else(|| {
                pdom_settings.and_then(|v| {
                    v.get("exePath")
                        .or_else(|| v.get("binaryPath"))
                        .or_else(|| v.get("binary"))
                })
            })
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let reg_cnt = pdom
            .and_then(|v| v.get("registeredCount"))
            .or_else(|| pdom_settings.and_then(|v| v.get("registeredCount")))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let supported_cnt = pdom
            .and_then(|v| v.get("supportedCount"))
            .or_else(|| pdom_settings.and_then(|v| v.get("supportedCount")))
            .and_then(Value::as_u64)
            .filter(|&n| n > 0)
            .unwrap_or(catalog_fmt_count as u64);
        let unassoc_cnt = pdom
            .and_then(|v| v.get("unassociatedCount"))
            .or_else(|| pdom_settings.and_then(|v| v.get("unassociatedCount")))
            .and_then(Value::as_u64)
            .unwrap_or_else(|| supported_cnt.saturating_sub(reg_cnt));
        let eff_default_cnt = pdom
            .and_then(|v| v.get("effectiveDefaultCount"))
            .or_else(|| pdom_settings.and_then(|v| v.get("effectiveDefaultCount")))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let locked_cnt = pdom
            .and_then(|v| v.get("userChoiceLockedCount"))
            .or_else(|| pdom_settings.and_then(|v| v.get("userChoiceLockedCount")))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let ctx_menu_open = pdom_settings
            .and_then(|v| {
                v.get("contextMenuOpenImage")
                    .or_else(|| v.get("shellContextMenu"))
                    .or_else(|| v.get("contextMenuEnabled"))
            })
            .or_else(|| {
                pdom.and_then(|v| {
                    v.get("contextMenuOpenImage")
                        .or_else(|| v.get("shellContextMenu"))
                        .or_else(|| v.get("contextMenuEnabled"))
                })
            })
            .and_then(Value::as_bool)
            .unwrap_or(false);

        let registered_set: HashSet<String> = pdom
            .and_then(|v| v.get("registeredExtensions"))
            .or_else(|| pdom_settings.and_then(|v| v.get("registeredExtensions")))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();

        v_flex()
            .gap(px(14.0))
            // ── 异常告警：仅在未检测到看图器二进制组件时显示（模块总开关统一收归「功能模块」） ──
            .when(!installed, |col| {
                col.child(notice_banner(
                    "circle-alert",
                    pal.danger,
                    i18n::tr_zh_str("未找到 Picasa 看图器组件"),
                    i18n::tr_zh_str("请检查安装目录完整性或是否被安全软件隔离；修复后点击下方「刷新状态」即可恢复。"),
                    pal,
                ))
            })
            // ── 卡片 1：图片格式关联管理 + 快捷体验 + 动态真实格式矩阵（Simple 默认精简收起） ──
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
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh_str("图片格式关联管理")),
                                            )
                                            .child(micro_tag(
                                                i18n::tr_zh_fmt_str("已关联 {{reg_cnt}} / {{supported_cnt}}", &[("reg_cnt", &format!("{}", reg_cnt)), ("supported_cnt", &format!("{}", supported_cnt))]),
                                                reg_cnt > 0,
                                                pal,
                                            )),
                                    )
                                    .when(!exe_path.is_empty(), |c| {
                                        c.child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .gap(px(5.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("folder", 12.0)
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "pic-exe-path",
                                                        i18n::tr_zh_fmt_str("组件路径：{{exe_path}}", &[("exe_path", &exe_path.to_string())]),
                                                        11.8,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        std_button("pic-launch", i18n::tr_zh_str("测试打开看图器"), BTN_H_COMPACT)
                                            .outline()
                                            .flex_shrink_0()
                                            .disabled(!installed)
                                            .icon(t3k_btn_icon("play"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.launchViewer",
                                                    json!({}),
                                                    i18n::tr_zh_str("已拉起 Picasa 看图器"),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        icon_button(
                                            "pic-refresh-st",
                                            "refresh-cw",
                                            i18n::tr_zh_str("刷新格式关联状态"),
                                            BTN_H_COMPACT,
                                        )
                                        .flex_shrink_0()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_rpc_into(
                                                "picasa",
                                                "picasaViewer.getStatus",
                                                json!({}),
                                                cx,
                                            );
                                            this.toast_text =
                                                Some((i18n::tr_zh_str("正在刷新 Picasa 格式关联状态"), false));
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    // 6 项关联与右键菜单状态统计条
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(micro_tag(
                                fmt_bilingual(
                                    "支持 {{n}} 格式",
                                    "{{n}} supported",
                                    &[("n", &supported_cnt.to_string())],
                                ),
                                false,
                                pal,
                            ))
                            .child(micro_tag(
                                fmt_bilingual(
                                    "已关联 {{n}}",
                                    "{{n}} registered",
                                    &[("n", &reg_cnt.to_string())],
                                ),
                                reg_cnt > 0,
                                pal,
                            ))
                            .child(micro_tag(
                                fmt_bilingual(
                                    "未关联 {{n}}",
                                    "{{n}} unassociated",
                                    &[("n", &unassoc_cnt.to_string())],
                                ),
                                false,
                                pal,
                            ))
                            .child(micro_tag(
                                fmt_bilingual(
                                    "系统默认 {{n}}",
                                    "{{n}} system default",
                                    &[("n", &eff_default_cnt.to_string())],
                                ),
                                eff_default_cnt > 0,
                                pal,
                            ))
                            .child(micro_tag(
                                fmt_bilingual(
                                    "系统锁定 {{n}}",
                                    "{{n}} UserChoice locked",
                                    &[("n", &locked_cnt.to_string())],
                                ),
                                false,
                                pal,
                            ))
                            .child(micro_tag(
                                if ctx_menu_open {
                                    i18n::t_or_str("", "右键打开图片: 已启用", "Context Menu: On")
                                } else {
                                    i18n::t_or_str("", "右键打开图片: 已关闭", "Context Menu: Off")
                                },
                                ctx_menu_open,
                                pal,
                            )),
                    )
                    // UserChoice 系统默认应用锁冲突温和提示条
                    .when(installed && locked_cnt > 0, |col| {
                        col.child(
                            h_dir()
                                .px(px(12.0))
                                .py(px(9.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .gap(px(8.0))
                                .items_start()
                                .child(
                                    lucide_svg("circle-alert", 15.0)
                                        .flex_shrink_0()
                                        .mt(px(1.5))
                                        .text_color(pal.warning),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt_str("当前已有 {{eff_default_cnt}} 种格式作为系统默认生效；另有 {{locked_cnt}} 种格式被 Windows UserChoice 默认应用锁保护，可点击下方「打开系统默认应用」手动确认一次即可接管。", &[("eff_default_cnt", &format!("{}", eff_default_cnt)), ("locked_cnt", &format!("{}", locked_cnt))])),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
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
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .child(
                                        std_button(
                                            "pic-assoc-all",
                                            i18n::tr_zh_fmt_str("一键全选关联 ({{supported_cnt}} 格式)", &[("supported_cnt", &format!("{}", supported_cnt))]),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .flex_shrink_0()
                                        .disabled(!installed)
                                        .icon(t3k_btn_icon("layers"))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.associateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                move |view, resp, _, cx| {
                                                    let total_fmt = resp
                                                        .get("status")
                                                        .and_then(|st| st.get("supportedCount"))
                                                        .and_then(Value::as_u64)
                                                        .filter(|&n| n > 0)
                                                        .unwrap_or(catalog_fmt_count as u64);
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_fmt_str("已完成全部 {{total_fmt}} 种图片格式注册关联", &[("total_fmt", &format!("{}", total_fmt))]),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    )
                                    .when(!is_simple_mode || formats_expanded, |r| {
                                        r.child(
                                            std_button(
                                                "pic-custom-fmt",
                                                i18n::tr_zh_str("自定义勾选格式"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .disabled(!installed)
                                            .icon(t3k_btn_icon("sliders-horizontal"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.openFormatConfig",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开 Picasa 自定义图片格式勾选器"),
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .when(!is_simple_mode || formats_expanded || locked_cnt > 0, |r| {
                                        r.child(
                                            std_button(
                                                "pic-def-apps",
                                                i18n::tr_zh_str("打开系统默认应用"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("external-link"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "picasaViewer.openDefaultApps",
                                                    json!({}),
                                                    i18n::tr_zh_str("已打开 Windows 默认应用设置"),
                                                    cx,
                                                );
                                            })),
                                        )
                                    })
                                    .child(
                                        std_button(
                                            "pic-unassoc-all",
                                            i18n::tr_zh_str("全部取消关联"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .flex_shrink_0()
                                        .disabled(!installed || reg_cnt == 0)
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.call_rpc_media_cb(
                                                "picasaViewer.unassociateAll",
                                                json!({}),
                                                8000,
                                                window,
                                                cx,
                                                |view, resp, _, cx| {
                                                    if let Some(st) = resp.get("status") {
                                                        view.domains
                                                            .insert("picasa".into(), st.clone());
                                                    }
                                                    view.toast_text = Some((
                                                        i18n::tr_zh_str("已取消 Picasa 全部图片格式关联"),
                                                        false,
                                                    ));
                                                    view.fetch_domain_for_page("picasa_viewer", cx);
                                                },
                                            );
                                        })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "pic-toggle-formats",
                                    if formats_expanded {
                                        i18n::tr_zh_str("收起格式明细")
                                    } else {
                                        i18n::tr_zh_fmt_str("展开全部 {{supported_cnt}} 种格式明细", &[("supported_cnt", &format!("{}", supported_cnt))])
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon(if formats_expanded {
                                    "chevron-up"
                                } else {
                                    "chevron-down"
                                }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.insert(
                                        "pic_formats_expanded".into(),
                                        !formats_expanded,
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    // REAL_PICASA_FORMAT_GROUPS 真实格式矩阵（Simple 默认折叠，Standard/Advanced 默认直展）
                    .when(formats_expanded, |col| {
                        col.child(v_flex().children(REAL_PICASA_FORMAT_GROUPS.iter().map(
                            |(grp, exts)| {
                                v_flex()
                                    .py(px(9.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(grp)),
                                    )
                                    .child(
                                        h_dir().gap(px(5.0)).flex_wrap().children(exts.iter().map(
                                            |ext| {
                                                let is_reg = registered_set
                                                    .contains(&ext.to_ascii_lowercase());
                                                let upper_lbl =
                                                    format!(".{}", ext.to_ascii_uppercase());
                                                h_dir()
                                                    .px(px(8.5))
                                                    .py(px(2.0))
                                                    .rounded(px(999.0))
                                                    .gap(px(4.5))
                                                    .items_center()
                                                    .bg(if is_reg {
                                                        pal.surface_elevated
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .border_1()
                                                    .border_color(if is_reg {
                                                        pal.accent_border
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .when(is_reg, |c| {
                                                        c.child(
                                                            div()
                                                                .size(px(5.5))
                                                                .rounded(px(999.0))
                                                                .flex_shrink_0()
                                                                .bg(pal.accent),
                                                        )
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(if is_reg {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .whitespace_nowrap()
                                                            .text_color(if is_reg {
                                                                pal.text_primary
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(upper_lbl),
                                                    )
                                            },
                                        )),
                                    )
                            },
                        )))
                    }),
            )
            // ── 卡片 3：快捷键速查卡（100% 对齐 src/viewer/src/app.rs） ────────
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(7.0))
                            .items_center()
                            .child(lucide_svg("keyboard", 14.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(i18n::tr_zh_str("看图器常用操作快捷键（100% 实机键位）")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(10.0))
                            .flex_wrap()
                            .children(PICASA_REAL_SHORTCUTS.iter().map(|(keys, desc)| {
                                h_dir()
                                    .px(px(9.0))
                                    .py(px(5.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(render_picasa_shortcut_visual(keys, pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh(desc)),
                                    )
                            })),
                    ),
            )
            // ── 卡片 4：诚实边界说明微卡片 ───────────────────────────────────
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(14.0))
                    .py(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(9.0))
                    .items_start()
                    .child(
                        lucide_svg("info", 15.0)
                            .flex_shrink_0()
                            .mt(px(1.5))
                            .text_color(pal.accent_text),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("功能边界说明（纯 Rust 复刻轻量极速看图器）")),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("本模块专注于复刻经典 Picasa Photo Viewer 的毫秒级悬浮看图、{{supported_cnt}} 种格式解码、平滑缩放、360° 全景与一键桌面贴图体验；不包含原版 Google Picasa 的相册库索引、人脸聚类或照片修图套件。", &[("supported_cnt", &format!("{}", supported_cnt))])),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod picasa_shortcut_visual_tests {
    use super::*;

    #[test]
    fn parses_mouse_and_compound_keyboard_shortcuts_cleanly() {
        assert_eq!(
            parse_picasa_shortcut_groups("鼠标滚轮"),
            vec![vec![PicasaShortcutToken::MouseWheel]]
        );
        assert_eq!(
            parse_picasa_shortcut_groups("双击 / 0 / 1"),
            vec![vec![
                PicasaShortcutToken::DoubleClick,
                PicasaShortcutToken::Keyboard("0"),
                PicasaShortcutToken::Keyboard("1"),
            ]]
        );
        assert_eq!(
            parse_picasa_shortcut_groups("Q / E · Ctrl+Shift+R / Ctrl+R"),
            vec![
                vec![
                    PicasaShortcutToken::Keyboard("Q"),
                    PicasaShortcutToken::Keyboard("E"),
                ],
                vec![
                    PicasaShortcutToken::Keyboard("Ctrl+Shift+R"),
                    PicasaShortcutToken::Keyboard("Ctrl+R"),
                ],
            ]
        );
        for (keys, _) in PICASA_REAL_SHORTCUTS {
            let groups = parse_picasa_shortcut_groups(keys);
            assert!(!groups.is_empty(), "shortcut `{keys}` should parse into non-empty groups");
        }
    }
}
