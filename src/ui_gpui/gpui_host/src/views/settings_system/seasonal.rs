// ─────────────────────────────────────────────────────────────────────────────
// settings_system/seasonal.rs — 常规设置「节日性点缀」独立配置子模块
//
// 设计契约：
//   1. 与 `/general/seasonalDecorations`、`/general/seasonalMotionMode`、
//      `/general/seasonalPreviewTheme` 严格 1:1 对齐；
//   2. 调试预览选项的显隐 100% 由代码写死常量 `EXPOSE_SEASONAL_DEBUG_CONTROLS` 控制
//      （单一事实源位于 `views::search::seasonal_decorations::EXPOSE_SEASONAL_DEBUG_CONTROLS`）；
//   3. 零 Emoji、全量 `i18n::tr_zh*`、完整 RTL 逻辑流（`h_dir` / `text_start_dir`）。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

use crate::views::search::seasonal_decorations::{
    localized_preview_option_label, normalize_preview_theme_id, resolve_active_theme_for_config,
    SeasonalConfig, SeasonalDecorationsMode, SeasonalMotionMode, SeasonalTheme,
    EXPOSE_SEASONAL_DEBUG_CONTROLS,
};

const SEASONAL_PREVIEW_OPTION_IDS: &[&str] = &[
    "auto",
    "christmas",
    "winter_snow",
    "new_year",
    "spring_festival",
    "mid_autumn",
];

impl SettingsAppView {
    /// 乐观更新本地 `domains["general"]` 并经 `general.updateSettings` 写回后端
    fn apply_seasonal_general_patch(
        &mut self,
        patch: Value,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        let gen_entry = self
            .domains
            .entry("general".to_string())
            .or_insert_with(|| json!({}));
        if let (Some(dst), Some(src)) = (gen_entry.as_object_mut(), patch.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }

        if !is_ipc_connected() {
            self.toast_text = Some((success_msg, false));
            cx.notify();
            return;
        }

        let q_toast = self.pending_toasts.clone();
        let q_act = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", "general.updateSettings", patch, move |val| {
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !ok || !err_raw.is_empty() {
                if let Ok(mut g) = q_toast.lock() {
                    g.push((crate::ipc_errors::friendly_backend_error(err_raw), true));
                }
            } else if let Ok(mut g) = q_toast.lock() {
                g.push((success_msg, false));
            }
            if let Ok(mut g) = q_act.lock() {
                g.push(("_refresh_page:general".to_string(), val));
            }
            dirty.store(true, Ordering::Release);
        });
        cx.notify();
    }

    /// 渲染常规设置页「节日性点缀」完整配置卡片（开关 + 搜索栏动效对比 + 条件编译/常量调试预览）
    pub(in crate::views::settings_view) fn render_seasonal_decorations_section(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let general_val = self.domains.get("general");
        let cfg = SeasonalConfig::from_general_json(general_val);
        let enabled = cfg.decorations_mode != SeasonalDecorationsMode::Off;

        let resolved_region = general_val
            .and_then(|v| v.get("resolvedRegion"))
            .and_then(Value::as_str)
            .unwrap_or("global");
        let lang_code = i18n::locale_code();
        let active_theme = resolve_active_theme_for_config(&cfg, &lang_code, resolved_region);

        let (pill_color, pill_label) = if !enabled {
            (pal.text_muted, i18n::tr_zh_str("已关闭"))
        } else if active_theme != SeasonalTheme::None {
            (pal.accent, active_theme.localized_label())
        } else {
            (pal.success, i18n::tr_zh_str("按节气自动呈现"))
        };

        let motion_modes = [
            SeasonalMotionMode::Static,
            SeasonalMotionMode::Entrance,
            SeasonalMotionMode::GentleSnow,
        ];
        let current_preview_id = normalize_preview_theme_id(&cfg.preview_theme);

        let mut card = elevated_card(pal)
            .p(px(16.0))
            .gap(px(12.0))
            // 1. 主开关行：节日性点缀
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(220.0))
                            .items_start_dir()
                            .gap(px(2.5))
                            .child(
                                h_dir()
                                    .gap(px(7.5))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        lucide_svg("sparkles", 14.5)
                                            .flex_shrink_0()
                                            .text_color(if enabled {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(i18n::tr_zh_str("节日性点缀")),
                                    )
                                    .child(status_pill(pill_color, pill_label, pal)),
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
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "在特定节日期间于截图工具栏与全局搜索栏呈现极克制点缀，纯离线日历计算、零联网、绝不遮挡操作",
                                    )),
                            ),
                    )
                    .child(
                        Switch::new("gen-seasonal-decorations-switch")
                            .checked(enabled)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                let next_mode = if *checked { "auto" } else { "off" };
                                let msg = if *checked {
                                    i18n::tr_zh_str("已开启节日性点缀")
                                } else {
                                    i18n::tr_zh_str("已关闭节日性点缀")
                                };
                                this.apply_seasonal_general_patch(
                                    json!({ "seasonalDecorations": next_mode }),
                                    msg,
                                    cx,
                                );
                            })),
                    ),
            );

        if enabled {
            // 2. 搜索栏动效对比选择（纯静态 / 呼窗轻入场 / 极低频微飘雪）
            card = card
                .child(flat_divider(pal))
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
                                .min_w(px(210.0))
                                .items_start_dir()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_str("搜索栏动效（对比试用）")),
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
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str(
                                            "仅作用于全局搜索栏（截图工具栏始终纯静态零耗电），系统开启减少动画时自动静态呈现",
                                        )),
                                ),
                        )
                        .child(
                            segmented_track(pal)
                                .flex_shrink_0()
                                .children(motion_modes.into_iter().map(|mode| {
                                    let active = cfg.motion_mode == mode;
                                    let mode_id = mode.as_str();
                                    segmented_item(
                                        SharedString::from(format!("gen-seasonal-motion-{mode_id}")),
                                        mode.localized_label(),
                                        active,
                                        26.0,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.apply_seasonal_general_patch(
                                                json!({ "seasonalMotionMode": mode_id }),
                                                i18n::tr_zh_str("已切换搜索栏节日动效"),
                                                cx,
                                            );
                                        },
                                    ))
                                })),
                        ),
                );

            // 3. 开发者调试预览氛围行（严格由代码写死常量 EXPOSE_SEASONAL_DEBUG_CONTROLS 控制显隐）
            if EXPOSE_SEASONAL_DEBUG_CONTROLS {
                let dev_badge_bg = hex_alpha(0xF59E0B, if pal.dark { 0x24 } else { 0x16 });
                let dev_badge_border = hex_alpha(0xF59E0B, if pal.dark { 0x58 } else { 0x44 });
                card = card.child(flat_divider(pal)).child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .items_start_dir()
                                .gap(px(2.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh_str("调试预览氛围")),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.5))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(dev_badge_bg)
                                                .border_1()
                                                .border_color(dev_badge_border)
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.warning)
                                                .child(ltr_isolate("[DEV]")),
                                        ),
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
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str(
                                            "开发调试专用：强制预览指定节日氛围，仅在构建开启调试开关时展示",
                                        )),
                                ),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .flex_wrap()
                                .gap(px(6.0))
                                .children(SEASONAL_PREVIEW_OPTION_IDS.iter().map(|&opt_id| {
                                    let active = current_preview_id == opt_id;
                                    selectable_chip(
                                        SharedString::from(format!("gen-seasonal-preview-{opt_id}")),
                                        localized_preview_option_label(opt_id),
                                        active,
                                        pal,
                                    )
                                    .on_click(cx.listener(
                                        move |this, _, _, cx| {
                                            this.apply_seasonal_general_patch(
                                                json!({ "seasonalPreviewTheme": opt_id }),
                                                i18n::tr_zh_str("已切换节日预览氛围"),
                                                cx,
                                            );
                                        },
                                    ))
                                })),
                        ),
                );
            }
        }

        card
    }
}
