// ─────────────────────────────────────────────────────────────────────────────
// settings_system/hotkey_conflict_ui.rs — 快捷键外部冲突溯源解决条与强制钩子接管 UI
//
// 职责（GitHub Issue #538）：
//   1. 外部冲突行内闭环解决条：展示疑似占用软件溯源、最多 3 枚即刻可用替代键胶囊与强制钩子接管按钮；
//   2. 已开启强制钩子接管热键的标题旁温和状态胶囊 + 一键「恢复标准注册」回退按钮；
//   3. 乐观态更新 + `hotkey.setForceHook` RPC 持久化与全量刷新。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 解析后端 `suggestedAlternatives` 字段并去重截断至最多 3 条非空替代键
pub(super) fn parse_suggested_alternatives(item: &Value) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = item.get("suggestedAlternatives").and_then(Value::as_array) else {
        return out;
    };
    for v in arr {
        let Some(raw) = v.as_str() else {
            continue;
        };
        let trimmed = raw.trim();
        if trimmed.is_empty() || out.iter().any(|s: &String| s.eq_ignore_ascii_case(trimmed)) {
            continue;
        }
        out.push(trimmed.to_string());
        if out.len() >= 3 {
            break;
        }
    }
    out
}

impl SettingsAppView {
    /// 读取指定热键是否已开启底层键盘钩子强制接管
    pub(in crate::views::settings_view) fn is_hotkey_force_hook(&self, hotkey_name: &str) -> bool {
        self.hotkey_ui.hotkeys_list
            .iter()
            .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name))
            .and_then(|it| it.get("forceHook"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// 切换单条全局热键的底层键盘钩子强制接管态（乐观刷新 + RPC 持久化 + 全量同步）
    pub(super) fn toggle_hotkey_force_hook(
        &mut self,
        hotkey_name: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        for item in &mut self.hotkey_ui.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("forceHook".into(), json!(enabled));
                    if enabled {
                        obj.insert("conflict".into(), json!(false));
                        obj.insert("conflictType".into(), json!("none"));
                        obj.insert("conflictWith".into(), json!(""));
                    }
                }
            }
        }
        if enabled {
            self.hotkey_ui.hotkey_conflicts.remove(hotkey_name);
        }
        let msg = if enabled {
            i18n::tr_zh_str("已开启底层键盘钩子强制接管")
        } else {
            i18n::tr_zh_str("已恢复标准快捷键注册")
        };
        self.invoke_host_action_and_refresh(
            "hotkey.setForceHook",
            json!({ "name": hotkey_name, "enabled": enabled }),
            msg,
            "hotkeys",
            cx,
        );
        cx.notify();
    }

    /// 渲染已开启强制钩子接管时的标题旁「钩子接管」胶囊 + 一键「恢复标准注册」切换按钮
    pub(super) fn render_force_hook_active_badges(
        &self,
        raw_name: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let restore_name = raw_name.to_string();
        let restore_tip = i18n::tr_zh_str("取消底层钩子强占，恢复系统标准 RegisterHotKey 注册");
        h_dir()
            .gap(crate::typography::spx(5.0))
            .items_center()
            .flex_wrap()
            .child(status_pill(
                pal.accent,
                i18n::tr_zh_str("钩子接管"),
                pal,
            ))
            .child(
                h_dir()
                    .id(SharedString::from(format!("hk-fh-off-{raw_name}")))
                    .px(crate::typography::spx(7.0))
                    .py(crate::typography::spx(2.0))
                    .rounded(px(999.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(crate::typography::spx(3.5))
                    .items_center()
                    .cursor_pointer()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .hover(move |s| {
                        s.bg(pal.wash)
                            .border_color(pal.border_subtle)
                            .text_color(pal.text_primary)
                    })
                    .tooltip(move |w, cx| Tooltip::new(restore_tip.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_hotkey_force_hook(&restore_name, false, cx);
                    }))
                    .child(
                        lucide_svg("rotate-ccw", crate::typography::scale_dim(11.0))
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(i18n::tr_zh_str("恢复标准注册")),
            )
    }

    /// 外部冲突行内闭环解决条：疑似占用软件溯源 + 最多 3 枚无冲突推荐替代键 + 克制强制钩子接管按钮
    pub(super) fn render_external_conflict_resolution_bar(
        &self,
        raw_name: &str,
        suspected_occupant: &str,
        suggested_alternatives: &[String],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let fh_name = raw_name.to_string();
        let fh_tip = i18n::tr_zh_str(
            "通过底层键盘钩子优先抢占，覆盖外部软件占用，仍遵循全屏避让",
        );
        let mut actions = h_dir()
            .gap(crate::typography::spx(6.0))
            .items_center()
            .flex_wrap();
        for (idx, alt) in suggested_alternatives.iter().take(3).enumerate() {
            let apply_name = raw_name.to_string();
            let apply_combo = alt.clone();
            let chip_label = i18n::tr_zh_fmt_str("改用 {{combo}}", &[("combo", alt)]);
            actions = actions.child(
                selectable_chip(
                    SharedString::from(format!("hk-ext-alt-{raw_name}-{idx}")),
                    chip_label,
                    false,
                    pal,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.apply_hotkey_binding(&apply_name, &apply_combo, cx);
                })),
            );
        }
        actions = actions.child(
            h_dir()
                .id(SharedString::from(format!("hk-fh-on-{raw_name}")))
                .px(crate::typography::spx(8.0))
                .py(crate::typography::spx(3.0))
                .rounded(crate::typography::spx(R_CHIP))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_subtle)
                .gap(crate::typography::spx(4.5))
                .items_center()
                .cursor_pointer()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_secondary)
                .hover(move |s| {
                    s.bg(pal.accent_soft)
                        .border_color(pal.accent_border)
                        .text_color(pal.accent_text)
                })
                .tooltip(move |w, cx| Tooltip::new(fh_tip.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_hotkey_force_hook(&fh_name, true, cx);
                }))
                .child(
                    lucide_svg("zap", crate::typography::scale_dim(12.0))
                        .flex_shrink_0()
                        .text_color(pal.accent_text),
                )
                .child(i18n::tr_zh_str("强制钩子接管")),
        );

        v_flex()
            .w_full()
            .min_w_0()
            .mt(crate::typography::spx(3.0))
            .px(crate::typography::spx(9.0))
            .py(crate::typography::spx(7.0))
            .rounded(crate::typography::spx(R_CHIP))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(crate::typography::spx(6.0))
            .when(!suspected_occupant.is_empty(), |box_el| {
                let occ_text =
                    i18n::tr_zh_fmt_str("疑似被 {{app}} 占用", &[("app", suspected_occupant)]);
                box_el.child(
                    h_dir()
                        .gap(crate::typography::spx(5.0))
                        .items_center()
                        .child(
                            lucide_svg("info", crate::typography::scale_dim(12.0))
                                .flex_shrink_0()
                                .text_color(pal.warning),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(
                                    crate::typography::TYPE_CAPTION,
                                ))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(occ_text),
                        ),
                )
            })
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_suggested_alternatives_deduplicates_trims_and_caps_at_three() {
        let item = json!({
            "suggestedAlternatives": [
                " Ctrl+Alt+Space ",
                "",
                "ctrl+alt+space",
                "Alt+Shift+Space",
                "Win+Alt+Space",
                "Ctrl+Shift+Space"
            ]
        });
        assert_eq!(
            parse_suggested_alternatives(&item),
            vec![
                "Ctrl+Alt+Space".to_string(),
                "Alt+Shift+Space".to_string(),
                "Win+Alt+Space".to_string()
            ]
        );
        assert!(parse_suggested_alternatives(&json!({})).is_empty());
    }
}
