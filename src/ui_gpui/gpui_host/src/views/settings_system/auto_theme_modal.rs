// ─────────────────────────────────────────────────────────────────────────────
// settings_system/auto_theme_modal.rs — 自动深浅色修改 Windows 系统注册表显式确认弹窗
//
// 职责：
//   承载「确认修改 Windows 系统主题注册表」全局居中模态弹窗（含 Win11 彩色任务栏
//   `ColorPrevalence` 智能避坑提醒与一键改用「仅 Windows 应用」动作），保持
//   `auto_theme.rs` 职责单一且严守单文件行数门禁。
// ─────────────────────────────────────────────────────────────────────────────

use super::auto_theme::{
    AutoThemeRegistryConfirmAction, AutoThemeRegistryConfirmModalState,
    PERSONALIZE_REGISTRY_DISPLAY_PATH,
};
use super::*;

impl SettingsAppView {
    /// 打开「确认修改 Windows 系统主题注册表」显式授权弹窗
    pub(super) fn open_auto_theme_registry_confirm_modal(
        &mut self,
        action: AutoThemeRegistryConfirmAction,
        target_scope: String,
        color_prevalence_active: bool,
        cx: &mut Context<Self>,
    ) {
        self.modal_feedback.active_modal = Some(ActiveModal::AutoThemeRegistryConfirm(
            AutoThemeRegistryConfirmModalState {
                action,
                target_scope,
                color_prevalence_active,
            },
        ));
        cx.notify();
    }

    /// 渲染全局居中「确认修改 Windows 系统主题注册表」弹窗（含 Win11 彩色任务栏智能避坑提醒）
    pub(in crate::views::settings_view) fn render_auto_theme_registry_confirm_modal(
        &mut self,
        modal_state: AutoThemeRegistryConfirmModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_system_and_apps = modal_state.target_scope == "system_and_apps";
        let show_color_prevalence_tip = modal_state.color_prevalence_active && is_system_and_apps;
        let scope_detail_text = if is_system_and_apps {
            i18n::tr_zh_str(
                "即将同步调整：系统任务栏与开始菜单模式（SystemUsesLightTheme）、Windows 应用模式（AppsUseLightTheme）",
            )
        } else {
            i18n::tr_zh_str(
                "即将同步调整：仅 Windows 应用模式（AppsUseLightTheme），不改动任务栏深浅色与任务栏配色",
            )
        };
        let alt_apps_only_label = match &modal_state.action {
            AutoThemeRegistryConfirmAction::ApplyNow { .. } => {
                i18n::tr_zh_str("改用「仅 Windows 应用」并应用")
            }
            AutoThemeRegistryConfirmAction::EnableWithScope { .. }
            | AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled { .. } => {
                i18n::tr_zh_str("改用「仅 Windows 应用」并启用")
            }
        };

        let confirm_action = modal_state.action.clone();
        let alt_action = modal_state.action;

        let mut modal = v_flex()
            .w_full()
            .min_w_0()
            .p(px(20.0))
            .gap(px(14.0))
            // 1. 弹窗标题栏
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(9.0))
                    .items_center()
                    .child(
                        lucide_svg("shield", 18.0)
                            .flex_shrink_0()
                            .text_color(pal.warning),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_TITLE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_str("确认修改 Windows 系统主题注册表")),
                    ),
            )
            // 2. 自动备份与无损回滚承诺说明 + 注册表路径与具体键值明细
            .child(
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .line_height(crate::typography::spx(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(i18n::tr_zh_str(
                                "开启前将自动备份您当前的系统主题与任务栏配色设置，关闭自动切换或切回「仅 Tools3000」时将自动无损还原。",
                            )),
                    )
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(10.0))
                            .gap(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .whitespace_normal()
                                    .child(ltr_isolate(PERSONALIZE_REGISTRY_DISPLAY_PATH)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(scope_detail_text),
                            ),
                    ),
            );

        // 3. Windows 11 彩色任务栏智能避坑醒目提醒
        if show_color_prevalence_tip {
            modal = modal.child(notice_banner(
                "circle-alert",
                pal.warning,
                i18n::tr_zh_str("检测到 Windows 任务栏已开启显示主题色"),
                i18n::tr_zh_str(
                    "检测到您开启了 Windows 任务栏显示主题色。在浅色时段切换「系统任务栏」会令 Windows 暂时隐藏任务栏颜色；若希望保留彩色任务栏，建议改用「仅 Windows 应用」",
                ),
                pal,
            ));
        }

        // 4. 操作按钮行（取消 / 可选智能避坑快捷按钮 / 主确认按钮）
        let mut actions_row = h_dir()
            .w_full()
            .pt(px(4.0))
            .justify_end()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                std_button(
                    "auto-theme-reg-confirm-cancel",
                    i18n::tr_zh_str("取消"),
                    BTN_H_STANDARD,
                )
                .outline()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modal_feedback.active_modal = None;
                    cx.notify();
                })),
            );

        if show_color_prevalence_tip {
            actions_row = actions_row.child(
                std_button(
                    "auto-theme-reg-confirm-apps-only",
                    alt_apps_only_label,
                    BTN_H_STANDARD,
                )
                .outline()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.modal_feedback.active_modal = None;
                    match &alt_action {
                        AutoThemeRegistryConfirmAction::EnableWithScope { .. } => {
                            this.submit_auto_theme_patch(
                                json!({
                                    "enabled": true,
                                    "scope": "apps_only",
                                    "confirmSystemRegistry": true
                                }),
                                None,
                                cx,
                            );
                        }
                        AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled { .. } => {
                            this.submit_auto_theme_patch(
                                json!({
                                    "scope": "apps_only",
                                    "confirmSystemRegistry": true
                                }),
                                None,
                                cx,
                            );
                        }
                        AutoThemeRegistryConfirmAction::ApplyNow { .. } => {
                            this.trigger_apply_auto_theme_now_with_options(
                                Some("apps_only".to_string()),
                                true,
                                cx,
                            );
                        }
                    }
                    cx.notify();
                })),
            );
        }

        actions_row = actions_row.child(
            std_button(
                "auto-theme-reg-confirm-ok",
                i18n::tr_zh_str("确认修改系统主题"),
                BTN_H_STANDARD,
            )
            .primary()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.modal_feedback.active_modal = None;
                match &confirm_action {
                    AutoThemeRegistryConfirmAction::EnableWithScope { scope } => {
                        this.submit_auto_theme_patch(
                            json!({
                                "enabled": true,
                                "scope": scope,
                                "confirmSystemRegistry": true
                            }),
                            None,
                            cx,
                        );
                    }
                    AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled { scope } => {
                        this.submit_auto_theme_patch(
                            json!({
                                "scope": scope,
                                "confirmSystemRegistry": true
                            }),
                            None,
                            cx,
                        );
                    }
                    AutoThemeRegistryConfirmAction::ApplyNow { scope } => {
                        this.trigger_apply_auto_theme_now_with_options(
                            Some(scope.clone()),
                            true,
                            cx,
                        );
                    }
                }
                cx.notify();
            })),
        );

        modal.child(actions_row)
    }
}
