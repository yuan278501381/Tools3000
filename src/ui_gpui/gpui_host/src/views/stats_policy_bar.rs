// ─────────────────────────────────────────────────────────────────────────────
// stats_policy_bar.rs — 本机键鼠统计采集策略与长按连发控制条 (#533)
//
// 职责（高内聚单一职责）：
//   1. 渲染顶部「清空全部」按钮与二次确认模态窗（调用 `stats.clearAll`）；
//   2. 渲染「启用键鼠统计」与「统计长按连发」紧凑双列开关条及总开关关闭态柔和提示横幅；
//   3. 通过 `stats.updateSettings` 即时热同步至 C++ `StatsManager` 与 `KeyboardHook`。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::switch::Switch;
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, FontWeight, Hsla, IntoElement, ParentElement as _, Styled as _, Window,
};
use serde_json::json;
use tools3000_ipc_client::call_rpc_fire_and_forget;

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::{calibrate_srgb_hsla, hex_alpha, GpuiPalette};
use crate::ui_primitives::{elevated_card, BTN_H_COMPACT, R_CONTROL};

use super::{std_button, t3k_btn_icon, SettingsAppView};

fn srgb_hex(hex: u32) -> Hsla {
    calibrate_srgb_hsla(Hsla::from(rgb(hex)))
}

/// 判断按键统计页交互控件激活后是否应主动释放焦点：
/// - 鼠标/触控点击激活（`last_input_was_keyboard == false`）时归还焦点至根容器，
///   彻底杜绝点击开关后敲空格测试键盘热力图时误切开关 (#542)；
/// - 键盘 Tab 导航激活（`last_input_was_keyboard == true`）时保留焦点，保障无障碍键盘操作。
#[inline]
const fn should_release_stats_control_focus(last_input_was_keyboard: bool) -> bool {
    !last_input_was_keyboard
}

impl SettingsAppView {
    /// 若当前交互源自指针点击而非键盘 Tab 导航，将焦点安全归还至根容器，防止空格/回车误触发开关或按钮
    #[inline]
    fn release_stats_control_focus_if_pointer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if should_release_stats_control_focus(window.last_input_was_keyboard()) {
            window.focus(&self.root_focus_handle, cx);
        }
    }

    /// 渲染统计页顶部「清空全部」按钮（二次确认后调用 `stats.clearAll`）
    pub(super) fn render_stats_clear_all_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        std_button("stats-clear-all", i18n::tr_zh("清空全部"), BTN_H_COMPACT)
            .outline()
            .icon(t3k_btn_icon("trash-2"))
            .on_click(cx.listener(|this, _, window, cx| {
                this.release_stats_control_focus_if_pointer(window, cx);
                this.open_confirm_modal(
                    i18n::tr_zh_str("清空全部按键与鼠标统计"),
                    i18n::tr_zh_str(
                        "确认要永久清空本机所有历史日期与今日的键盘敲击、鼠标点击、滚轮与移动距离统计吗？此操作不可撤销。",
                    ),
                    i18n::tr_zh_str("确认清空全部"),
                    true,
                    "stats.clearAll",
                    json!({}),
                    i18n::tr_zh_str("已清空全部按键与鼠标统计数据"),
                    "stats",
                    cx,
                );
            }))
    }

    /// 渲染紧凑的本机键鼠统计采集策略设置条（启用键鼠统计 / 统计长按连发 + 暂停态提示横幅）
    pub(super) fn render_stats_policy_bar(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        elevated_card(pal)
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .items_stretch()
                    .gap(px(12.0))
                    // 左列：启用键鼠统计总开关
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .size(px(28.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .bg(if self.stats_perf.stats_enabled {
                                                pal.accent_soft
                                            } else {
                                                pal.control_track
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("activity", 14.0).text_color(
                                                if self.stats_perf.stats_enabled {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                },
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("启用键鼠统计")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh(
                                                        "关闭后停止记录本机按键敲击、鼠标点击与移动距离，不影响热键与手势",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Switch::new("stats-enabled-switch")
                                    .small()
                                    .checked(self.stats_perf.stats_enabled)
                                    .on_change(cx.listener(|this, checked, window, cx| {
                                        this.release_stats_control_focus_if_pointer(window, cx);
                                        let next = *checked;
                                        this.stats_perf.stats_enabled = next;
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "stats.updateSettings",
                                                json!({ "enabled": next }),
                                            );
                                        }
                                        this.toast_text = Some((
                                            if next {
                                                i18n::tr_zh_str("已开启本机键鼠统计")
                                            } else {
                                                i18n::tr_zh_str("已暂停本机键鼠统计")
                                            },
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                            ),
                    )
                    // 分隔线
                    .child(if is_narrow {
                        div().w_full().h(px(1.0)).bg(pal.divider)
                    } else {
                        div().w(px(1.0)).my(px(2.0)).bg(pal.divider)
                    })
                    // 右列：统计长按连发开关（总开关关闭时自动置灰禁用）
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .when(!self.stats_perf.stats_enabled, |el| el.opacity(0.55))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .size(px(28.0))
                                            .flex_shrink_0()
                                            .rounded(px(7.0))
                                            .bg(if self.stats_perf.stats_enabled && self.stats_perf.stats_count_key_repeat {
                                                pal.accent_soft
                                            } else {
                                                pal.control_track
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("repeat", 14.0).text_color(
                                                if self.stats_perf.stats_enabled && self.stats_perf.stats_count_key_repeat
                                                {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                },
                                            )),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("统计长按连发")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh(
                                                        "默认仅统计物理按压次数；开启后按住不松触发的系统连发也会累计计数",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Switch::new("stats-count-repeat-switch")
                                    .small()
                                    .checked(self.stats_perf.stats_count_key_repeat)
                                    .disabled(!self.stats_perf.stats_enabled)
                                    .on_change(cx.listener(|this, checked, window, cx| {
                                        this.release_stats_control_focus_if_pointer(window, cx);
                                        if !this.stats_perf.stats_enabled {
                                            return;
                                        }
                                        let next = *checked;
                                        this.stats_perf.stats_count_key_repeat = next;
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "stats.updateSettings",
                                                json!({ "countKeyRepeat": next }),
                                            );
                                        }
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // 总开关关闭态柔和提示横幅
            .when(!self.stats_perf.stats_enabled, |card| {
                let banner_fg = if pal.dark {
                    srgb_hex(0xFDE68A)
                } else {
                    srgb_hex(0x92400E)
                };
                let banner_icon = if pal.dark {
                    srgb_hex(0xFBBF24)
                } else {
                    srgb_hex(0xB45309)
                };
                card.child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(10.0))
                        .py(px(7.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xF59E0B, if pal.dark { 0x1E } else { 0x14 }))
                        .border_1()
                        .border_color(hex_alpha(0xF59E0B, if pal.dark { 0x4D } else { 0x40 }))
                        .child(
                            lucide_svg("pause", 13.5)
                                .flex_shrink_0()
                                .text_color(banner_icon),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(banner_fg)
                                .child(i18n::tr_zh(
                                    "当前已暂停本机键鼠统计，不记录新的键盘与鼠标活动",
                                )),
                        ),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_control_focus_release_blurs_pointer_and_preserves_keyboard_navigation() {
        assert!(
            should_release_stats_control_focus(false),
            "mouse/pointer clicks must release switch focus so pressing Space on the stats page never toggles it"
        );
        assert!(
            !should_release_stats_control_focus(true),
            "keyboard Tab + Space/Enter navigation must keep focus on the switch for accessibility"
        );
    }

    #[test]
    fn stats_policy_bar_switches_wire_pointer_focus_release() {
        let src = include_str!("stats_policy_bar.rs");
        for switch_id in ["stats-enabled-switch", "stats-count-repeat-switch"] {
            let start = src
                .find(switch_id)
                .unwrap_or_else(|| panic!("missing switch {switch_id}"));
            let rest = &src[start..];
            let end = rest.find("cx.notify()").unwrap_or(rest.len());
            let snippet = &rest[..end];
            assert!(
                snippet.contains("release_stats_control_focus_if_pointer(window, cx)"),
                "{switch_id} must release pointer focus after toggling (#542)"
            );
        }
    }
}
