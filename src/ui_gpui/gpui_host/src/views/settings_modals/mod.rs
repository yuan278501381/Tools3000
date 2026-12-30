// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/mod.rs — 6 大全局内嵌原生模态窗总控与共享辅助
//
// 职责切分：
//   - whats_new.rs        : 双语结构化更新日志弹窗与行内 Markdown AST 渲染
//   - feedback_helpers.rs : 反馈弹窗协议常量、步骤流与多媒体附件编解码缓存
//   - feedback_media.rs   : 反馈多媒体拖放/选文件/剪贴板消费与附件托盘 UI
//   - feedback_result.rs  : 脱敏核验子视图与双轨提交结果视图
//   - feedback.rs         : 极简高呼吸感反馈弹窗总控（表单 + 顶底栏）
//   - onboarding.rs       : 5 步全景向导弹窗
//   - window_picker.rs    : 原生屏幕准星抓窗、运行中窗口与预设软件拾取器
//   - hotkey_exclusion.rs : 单条全局热键按应用自动避让管理器
// ─────────────────────────────────────────────────────────────────────────────

 use std::collections::hash_map::DefaultHasher;
 use std::collections::HashMap;
 use std::hash::{Hash, Hasher};
 use std::path::Path;
 use std::sync::atomic::Ordering;
 use std::sync::{Arc, Mutex, OnceLock};

 use gpui_kit::component::button::ButtonVariants;
 use gpui_kit::component::scroll::ScrollableElement;
 use gpui_kit::component::switch::Switch;
 use gpui_kit::component::tooltip::Tooltip;
 use gpui_kit::component::{h_flex, v_flex, Disableable};
 use gpui_kit::prelude::FluentBuilder;
 use gpui_kit::{
    canvas, div, hsla, img, point, px, rgb, AnyElement, Bounds, BoxShadow, ClipboardItem, Context,
    Div, ExternalPaths, FontWeight, HighlightStyle, Hsla, Image, ImageFormat, ImageSource,
    InteractiveElement, IntoElement, KeyDownEvent, ObjectFit, ParentElement, PathBuilder, Pixels,
    SharedString, StatefulInteractiveElement, Styled, StyledImage, StyledText, Window,
};
 use serde_json::{json, Value};
 use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
 use tools3000_settings_model::{
    app_preset_category_en, app_preset_label_en, parse_inline_markdown,
    resolve_hotkey_display_name_i18n, strip_markdown_inline, structured_changelog,
    write_dotted_value, InlineSpan, ReleaseSection, SettingsViewMode, StructuredRelease,
    COMMON_APP_PRESETS,
};

 use super::settings_topbar::{
    localized_accent_label, localized_material_desc, localized_material_label,
};
 use super::{
    flat_trash_button, fmt_bilingual, format_bytes_human, icon_button, selectable_chip,
    std_button, ActiveModal, LazyInputSlot, SettingsAppView,
};
 use crate::assets_icons::lucide_svg;
 use crate::host_router::is_ipc_connected;
 use crate::i18n::{
    self, h_dir, icon_arrow_back, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt,
};
 use crate::ipc_errors::friendly_backend_error;
 use crate::theme_bridge::{
    detect_system_dark_mode, find_accent_spec, hex_alpha, normalize_accent_id,
    resolved_mono_font_family, set_current_surface_material, GpuiPalette, ACCENT_PRESETS,
    MATERIAL_PRESETS,
};
 use crate::ui_primitives::{
    app_icon_badge, cache_process_icon_uri, card_shadows, decode_or_get_cached_app_icon,
    elevated_card, floating_shadows, get_cached_process_icon, physical_keycap,
    physical_syntax_keycap, pill_shadows, removable_entity_chip_with_icon, segmented_item,
    segmented_track, status_pill, t3k_btn_icon, t3k_input, t3k_textarea, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CHIP,
    R_CONTROL, R_OVERLAY,
};

mod data_dir_migration;
mod feedback;
mod feedback_helpers;
mod feedback_history;
mod feedback_media;
mod feedback_result;
mod hotkey_exclusion;
mod onboarding;
mod whats_new;
mod window_picker;
mod workflow_approval;

 use feedback_helpers::*;
pub(in crate::views) use workflow_approval::{
    enqueue_pending_workflow_approval, parse_pending_workflow_approval, PendingWorkflowApprovalDraft,
    L3_APPROVAL_COOLDOWN_MS, MAX_PENDING_L3_DRAFTS,
};
pub(in crate::views) use data_dir_migration::DataDirMigrationModalState;
pub(in crate::views::settings_view) use data_dir_migration::{
    DataDirDisplayInfo, FLAG_DATA_DIR_MIGRATING,
};
pub(in crate::views::settings_view) use feedback_history::{
    FB_HISTORY_AUTO_REFRESHED_KEY, FB_HISTORY_DOMAIN_KEY, FB_HISTORY_REFRESHING_KEY,
};

 const BACKDROP_TAG_FB_LIGHTBOX: &str = "modal:fb_lightbox";

/// 模态弹窗遮罩「双端命中（Down + Up）」防误关状态机（Radix UI / Figma / Chrome Dialog 标准，#567）：
/// - 严禁仅靠 `on_click` 或单次 `on_mouse_up` 关闭模态遮罩，杜绝在弹窗输入框/文本域拖选文字越界松手时误关弹窗；
/// - 仅当左键 `mouse_down` 落在遮罩背景本身（未命中弹窗卡片）、且紧随其后的 `mouse_up` 落在同一遮罩背景时才允许关闭；
/// - 卡片内按下、卡片内松手、窗外松手、无按键移动（兜底子控件吞掉 `mouse_up`）或模态重置均立即清零待关闭武装态。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(in crate::views) struct ModalBackdropDismissGuard {
    armed_tag: Option<&'static str>,
}

impl ModalBackdropDismissGuard {
    pub(in crate::views::settings_view) const fn new() -> Self {
        Self { armed_tag: None }
    }

    pub(in crate::views::settings_view) fn on_backdrop_mouse_down(&mut self, tag: &'static str) {
        self.armed_tag = Some(tag);
    }

    pub(in crate::views::settings_view) fn on_card_mouse_down(&mut self) {
        self.armed_tag = None;
    }

    pub(in crate::views::settings_view) fn on_card_mouse_up(&mut self) {
        self.armed_tag = None;
    }

    pub(in crate::views::settings_view) fn on_mouse_up_outside(&mut self) {
        self.armed_tag = None;
    }

    pub(in crate::views::settings_view) fn on_mouse_move(&mut self, left_button_pressed: bool) {
        if !left_button_pressed {
            self.armed_tag = None;
        }
    }

    pub(in crate::views::settings_view) fn reset(&mut self) {
        self.armed_tag = None;
    }

    pub(in crate::views::settings_view) fn consume_backdrop_mouse_up(
        &mut self,
        tag: &'static str,
    ) -> bool {
        let matched = self.armed_tag == Some(tag);
        self.armed_tag = None;
        matched
    }

    pub(in crate::views::settings_view) fn is_armed(&self) -> bool {
        self.armed_tag.is_some()
    }
}

 fn active_modal_backdrop_tag(modal: &ActiveModal) -> &'static str {
    match modal {
        ActiveModal::Onboarding { .. } => "modal:onboarding",
        ActiveModal::Feedback => "modal:feedback",
        ActiveModal::WhatsNew => "modal:whats_new",
        ActiveModal::Confirm { .. } => "modal:confirm",
        ActiveModal::WindowPicker { .. } => "modal:window_picker",
        ActiveModal::HotkeyExclusion { .. } => "modal:hotkey_exclusion",
        ActiveModal::DataDirMigration(_) => "modal:data_dir_migration",
        ActiveModal::AutoThemeRegistryConfirm(_) => "modal:auto_theme_registry_confirm",
        ActiveModal::WorkflowApproval(_) => "modal:workflow_approval",
    }
}

const GITHUB_RELEASES_URL: &str = "https://github.com/yuan278501381/Tools3000/releases";
const GITHUB_ISSUES_URL: &str = "https://github.com/yuan278501381/Tools3000/issues";

/// 解析分号/逗号（中英文）分隔的多个进程名并去重规范化
fn split_process_entries(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in raw.split([',', ';', '，', '；', '\n']) {
        let trimmed = part.trim();
        if !trimmed.is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(trimmed)) {
            out.push(trimmed.to_string());
        }
    }
    out
}

/// 按进程名智能匹配内置官方 Lucide SVG 名称（全部 100% 存在于 assets_icons.rs）
fn app_icon_for_process(proc_name: &str) -> &'static str {
    let p = proc_name.to_ascii_lowercase();
    if p.contains("chrome") || p.contains("edge") || p.contains("firefox") || p.contains("brave") || p.contains("360") {
        "globe"
    } else if p.contains("code") || p.contains("cursor") || p.contains("idea") || p.contains("clion") || p.contains("pycharm") || p.contains("webstorm") || p.contains("rustrover") || p.contains("devenv") {
        "code"
    } else if p.contains("terminal") || p.contains("cmd") || p.contains("powershell") || p.contains("pwsh") {
        "terminal"
    } else if p.contains("photoshop") || p.contains("figma") || p.contains("blender") || p.contains("acad") || p.contains("sldworks") {
        "palette"
    } else if p.contains("word") || p.contains("excel") || p.contains("powerpnt") || p.contains("wps") || p.contains("notepad") {
        "file-text"
    } else if p.contains("explorer") || p.contains("totalcmd") || p.contains("dopus") || p.contains("arke") {
        "folder"
    } else if p.contains("cs2") || p.contains("valorant") || p.contains("league") || p.contains("yuanshen") || p.contains("steam") || p.contains("b1-") {
        "zap"
    } else {
        "app-window"
    }
}

/// 二级弹窗尺寸档位语义（单一事实源 SSOT，对标 Figma / Linear / Raycast 全屏幕矩阵规范）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::settings_view) enum ModalSizeTier {
    Compact,
    Dialog,
    Standard,
    Rich,
    Onboarding,
}

/// 根据视口尺寸与全幅展开态计算弹窗宽高：
/// 1280px 笔记本自动钳制防溢出；2K / 4K / 带鱼屏默认舒展不再缩成小豆腐块；展开态铺满 94%×92%。
pub(in crate::views::settings_view) fn resolve_modal_bounds(
    tier: ModalSizeTier,
    vp_w: f32,
    vp_h: f32,
    expanded: bool,
) -> (f32, f32) {
    let safe_w = (vp_w - 32.0).max(360.0);
    let safe_h = (vp_h - 32.0).max(320.0);
    if expanded
        && !matches!(
            tier,
            ModalSizeTier::Compact | ModalSizeTier::Dialog | ModalSizeTier::Onboarding
        )
    {
        return (
            ((vp_w - 32.0).min(vp_w * 0.94)).clamp(480.0, safe_w),
            ((vp_h - 32.0).min(vp_h * 0.92)).clamp(360.0, safe_h),
        );
    }
    let (target_w, target_h) = match tier {
        ModalSizeTier::Compact => ((vp_w * 0.38).clamp(420.0, 520.0), 420.0),
        ModalSizeTier::Dialog => (
            (vp_w * 0.48).clamp(520.0, 620.0),
            (vp_h * 0.84).clamp(480.0, 720.0),
        ),
        ModalSizeTier::Standard => (
            (vp_w * 0.62).clamp(620.0, 920.0),
            (vp_h * 0.78).clamp(500.0, 840.0),
        ),
        ModalSizeTier::Rich => (
            (vp_w * 0.78).clamp(760.0, 1180.0),
            (vp_h * 0.84).clamp(540.0, 900.0),
        ),
        ModalSizeTier::Onboarding => (
            (vp_w * 0.68).clamp(740.0, 960.0),
            (vp_h * 0.78).clamp(540.0, 720.0),
        ),
    };
    (target_w.min(safe_w), target_h.min(safe_h))
}

/// 为可展开二级弹窗顶栏绑定「双击放大 / 还原」交互（仅响应左键双击，不影响单击或拖拽）
pub(in crate::views::settings_view) fn attach_modal_header_double_click<E>(
    el: E,
    flag_key: &'static str,
    cx: &mut Context<SettingsAppView>,
) -> E
where
    E: InteractiveElement,
{
    el.on_mouse_down(
        gpui_kit::MouseButton::Left,
        cx.listener(move |this, ev: &gpui_kit::MouseDownEvent, _, cx| {
            if ev.click_count >= 2 {
                let cur = *this.ui_flags.get(flag_key).unwrap_or(&false);
                this.ui_flags.insert(flag_key.into(), !cur);
                cx.notify();
            }
        }),
    )
}

/// 拦截顶栏按钮区左键按下冒泡，防止连点展开/关闭/语言切换按钮误触发双击放大或还原
pub(in crate::views::settings_view) fn stop_modal_header_double_click<E>(el: E) -> E
where
    E: InteractiveElement,
{
    el.on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
        cx.stop_propagation();
    })
}

impl SettingsAppView {
    pub(in crate::views::settings_view) fn render_modal_expand_button(
        &self,
        id: &'static str,
        flag_key: &'static str,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let expanded = *self.ui_flags.get(flag_key).unwrap_or(&false);
        let tip = if expanded {
            i18n::t_or("", "还原大小", "Restore Size")
        } else {
            i18n::t_or("", "展开全幅", "Expand View")
        };
        icon_button(
            id,
            if expanded { "minimize-2" } else { "maximize-2" },
            tip,
            BTN_H_COMPACT,
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            let cur = *this.ui_flags.get(flag_key).unwrap_or(&false);
            this.ui_flags.insert(flag_key.into(), !cur);
            cx.notify();
        }))
    }

    pub(super) fn render_active_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.consume_data_dir_rpc_results(cx);
        let modal = self.active_modal.clone()?;
        let is_whats_new = matches!(modal, ActiveModal::WhatsNew);
        let is_feedback = matches!(modal, ActiveModal::Feedback);
        let is_onboarding = matches!(modal, ActiveModal::Onboarding { .. });
        let is_hk_excl = matches!(modal, ActiveModal::HotkeyExclusion { .. });
        let is_wp = matches!(modal, ActiveModal::WindowPicker { .. });
        let is_data_dir_migration = matches!(modal, ActiveModal::DataDirMigration(_));
        let is_workflow_approval = matches!(modal, ActiveModal::WorkflowApproval(_));
        let backdrop_tag = active_modal_backdrop_tag(&modal);
        let modal_expanded = *self.ui_flags.get("modal_expanded").unwrap_or(&false);
        let vp = window.viewport_size();
        let vp_w = f32::from(vp.width);
        let vp_h = f32::from(vp.height);
        let return_hk_excl_on_dismiss: Option<String> = match &modal {
            ActiveModal::WindowPicker { target_tag, .. } => {
                target_tag.strip_prefix("hotkey_excl:").map(String::from)
            }
            _ => None,
        };

        let (tier, body) = match modal {
            ActiveModal::Onboarding { step } => (
                ModalSizeTier::Onboarding,
                self.render_onboarding_modal(step, pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::Feedback => (
                ModalSizeTier::Rich,
                self.render_feedback_modal(pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::WhatsNew => (
                ModalSizeTier::Rich,
                self.render_whats_new_modal(pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::Confirm {
                title,
                message,
                confirm_label,
                danger,
                rpc_method,
                payload,
                success_msg,
                refresh_page,
            } => (
                ModalSizeTier::Compact,
                v_flex()
                    .p(px(20.0))
                    .gap(px(14.0))
                    .child(
                        h_dir()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                lucide_svg(if danger { "circle-alert" } else { "info" }, 18.0)
                                    .flex_shrink_0()
                                    .text_color(if danger { pal.danger } else { pal.accent_text }),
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
                                    .child(title),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .line_height(crate::typography::spx(20.0))
                            .text_color(pal.text_secondary)
                            .child(message),
                    )
                    .child(
                        h_dir()
                            .pt(px(4.0))
                            .justify_end()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                std_button(
                                    "confirm-modal-cancel",
                                    i18n::t_or("common.cancel", "取消", "Cancel"),
                                    BTN_H_STANDARD,
                                )
                                    .outline()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                std_button("confirm-modal-ok", confirm_label, BTN_H_STANDARD)
                                    .when(danger, |b| b.danger())
                                    .when(!danger, |b| b.primary())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_modal = None;
                                        if refresh_page.is_empty() {
                                            this.invoke_host_action(
                                                rpc_method.clone(),
                                                payload.clone(),
                                                success_msg.clone(),
                                                cx,
                                            );
                                        } else {
                                            this.invoke_host_action_and_refresh(
                                                rpc_method.clone(),
                                                payload.clone(),
                                                success_msg.clone(),
                                                refresh_page.clone(),
                                                cx,
                                            );
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element(),
            ),
            ActiveModal::WindowPicker { target_tag, title } => (
                ModalSizeTier::Standard,
                self.render_window_picker_modal(target_tag, title, pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::HotkeyExclusion { hotkey_name } => (
                ModalSizeTier::Standard,
                self.render_hotkey_exclusion_modal(hotkey_name, pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::DataDirMigration(state) => (
                ModalSizeTier::Dialog,
                self.render_data_dir_migration_modal(state, pal, cx)
                    .into_any_element(),
            ),
            ActiveModal::AutoThemeRegistryConfirm(state) => (
                ModalSizeTier::Dialog,
                self.render_auto_theme_registry_confirm_modal(state, pal, cx)
                    .into_any_element(),
            ),
            ActiveModal::WorkflowApproval(draft_id) => (
                ModalSizeTier::Standard,
                self.render_workflow_approval_modal(draft_id, pal, cx)
                    .into_any_element(),
            ),
        };

        let (max_w_px, effective_max_h) = resolve_modal_bounds(tier, vp_w, vp_h, modal_expanded);
        let fixed_shell_h = is_whats_new || is_feedback || is_hk_excl || is_wp;

        Some(
            div()
                .id("global-modal-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(pal.modal_scrim)
                .flex()
                .items_center()
                .justify_center()
                .p(px(20.0))
                .on_mouse_down(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.modal_backdrop_guard
                            .on_backdrop_mouse_down(backdrop_tag);
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &gpui_kit::MouseMoveEvent, _, _| {
                    if this.modal_backdrop_guard.is_armed() {
                        this.modal_backdrop_guard
                            .on_mouse_move(ev.pressed_button == Some(gpui_kit::MouseButton::Left));
                    }
                }))
                .on_mouse_up(
                    gpui_kit::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if !this
                            .modal_backdrop_guard
                            .consume_backdrop_mouse_up(backdrop_tag)
                        {
                            return;
                        }
                        if is_workflow_approval {
                            return;
                        }
                        if is_data_dir_migration
                            && this
                                .ui_flags
                                .get(FLAG_DATA_DIR_MIGRATING)
                                .copied()
                                .unwrap_or(false)
                        {
                            return;
                        }
                        if is_feedback && this.feedback_submitting {
                            return;
                        }
                        if is_whats_new && is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "settings",
                                "app.markChangelogSeen",
                                json!({}),
                            );
                        }
                        if is_feedback {
                            this.clear_feedback_heavy_cache();
                        }
                        if let Some(hk_name) = return_hk_excl_on_dismiss.clone() {
                            this.cancel_native_screen_window_pick(cx);
                            this.active_modal = Some(ActiveModal::HotkeyExclusion {
                                hotkey_name: hk_name,
                            });
                        } else {
                            this.active_modal = None;
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_up_out(
                    gpui_kit::MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.modal_backdrop_guard.on_mouse_up_outside();
                    }),
                )
                .child(
                    div()
                        .id("global-modal-card-stop")
                        .w(px(max_w_px))
                        .max_w_full()
                        .when(fixed_shell_h, |el| el.h(px(effective_max_h)))
                        .max_h(px(effective_max_h))
                        .max_h_full()
                        .rounded(px(if is_onboarding { 18.0 } else { R_OVERLAY }))
                        .bg(pal.overlay_bg)
                        .border_1()
                        .border_color(pal.overlay_border)
                        .shadow(floating_shadows(pal.dark))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .on_mouse_down(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_down();
                            }),
                        )
                        .on_mouse_up(
                            gpui_kit::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.modal_backdrop_guard.on_card_mouse_up();
                            }),
                        )
                        .on_mouse_down(gpui_kit::MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(body),
                )
                .into_any_element(),
        )
    }

}

fn this_view_mode_str(vm: SettingsViewMode) -> &'static str {
    vm.as_str()
}

/// 判定进程名是否属于 Tools3000 自身套件（与 C++ ScreenWindowPicker::isTools3000SuiteProcess 100% 同构）
pub(super) fn is_tools3000_suite_process(proc_name: &str) -> bool {
    let base = proc_name
        .trim()
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        base.as_str(),
        "tools3000.exe"
            | "tools3000_gpuihost.exe"
            | "tools3000_windowkit.exe"
            | "tools3000_todo.exe"
            | "tools3000_viewer.exe"
            | "tools3000_service.exe"
            | "tools3000_searchservice.exe"
    )
}

/// 为抓取或扫描到的窗口生成人类可读的友好软件名称（优先预设中文名 -> 常见软件名 -> 标题尾段 -> 进程名）
pub(super) fn friendly_app_label_for_window(proc_name: &str, window_title: &str) -> String {
    let proc_trim = proc_name.trim();
    let lower = proc_trim
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(proc_trim)
        .to_ascii_lowercase();

    // 1. 优先精确命中单进程预设名
    for preset in COMMON_APP_PRESETS {
        let entries: Vec<&str> = preset
            .process
            .split([';', ','])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if entries.len() == 1 && entries[0].eq_ignore_ascii_case(&lower) {
            return i18n::t_or_str("", preset.label, app_preset_label_en(preset.label));
        }
    }

    // 2. 常见主流软件映射
    let known = match lower.as_str() {
        "chrome.exe" => Some(("Google Chrome", "Google Chrome")),
        "msedge.exe" => Some(("Microsoft Edge", "Microsoft Edge")),
        "firefox.exe" => Some(("Firefox", "Firefox")),
        "brave.exe" => Some(("Brave", "Brave")),
        "arc.exe" => Some(("Arc 浏览器", "Arc Browser")),
        "explorer.exe" => Some(("文件资源管理器", "File Explorer")),
        "windowsterminal.exe" | "wt.exe" => Some(("Windows Terminal", "Windows Terminal")),
        "notepad.exe" => Some(("记事本", "Notepad")),
        "notepad++.exe" => Some(("Notepad++", "Notepad++")),
        "vmware.exe" => Some(("VMware Workstation", "VMware Workstation")),
        "wechat.exe" | "weixin.exe" => Some(("微信", "WeChat")),
        "qq.exe" => Some(("QQ", "QQ")),
        "dingtalk.exe" => Some(("钉钉", "DingTalk")),
        "feishu.exe" | "lark.exe" => Some(("飞书", "Lark / Feishu")),
        "tg.exe" | "telegram.exe" => Some(("Telegram", "Telegram")),
        "discord.exe" => Some(("Discord", "Discord")),
        "spotify.exe" => Some(("Spotify", "Spotify")),
        "cloudmusic.exe" => Some(("网易云音乐", "NetEase Cloud Music")),
        "qqmusic.exe" => Some(("QQ 音乐", "QQ Music")),
        "obs64.exe" | "obs32.exe" => Some(("OBS Studio", "OBS Studio")),
        "blender.exe" => Some(("Blender", "Blender")),
        "photoshop.exe" => Some(("Photoshop", "Photoshop")),
        "code.exe" => Some(("VS Code", "VS Code")),
        "cursor.exe" => Some(("Cursor", "Cursor")),
        "devenv.exe" => Some(("Visual Studio", "Visual Studio")),
        "idea64.exe" => Some(("IntelliJ IDEA", "IntelliJ IDEA")),
        "pycharm64.exe" => Some(("PyCharm", "PyCharm")),
        "webstorm64.exe" => Some(("WebStorm", "WebStorm")),
        "clion64.exe" => Some(("CLion", "CLion")),
        "rustrover64.exe" => Some(("RustRover", "RustRover")),
        "winword.exe" => Some(("Word", "Word")),
        "excel.exe" => Some(("Excel", "Excel")),
        "powerpnt.exe" => Some(("PowerPoint", "PowerPoint")),
        "wps.exe" => Some(("WPS Office", "WPS Office")),
        "antigravity.exe" => Some(("Antigravity", "Antigravity")),
        _ => None,
    };
    if let Some((zh, en)) = known {
        return if zh == en {
            zh.to_string()
        } else {
            i18n::t_or_str("", zh, en)
        };
    }

    // 3. 从窗口标题末尾（如 "README.md - Typora"）或简洁标题提取人类可读名称
    let t = window_title.trim();
    if !t.is_empty() {
        for sep in [" - ", " — ", " – ", " | "] {
            if let Some((_, tail)) = t.rsplit_once(sep) {
                let tail = tail.trim();
                let chars = tail.chars().count();
                if (2..=24).contains(&chars) && !tail.contains('\\') && !tail.contains('/') {
                    return tail.to_string();
                }
            }
        }
        let chars: Vec<char> = t.chars().collect();
        if chars.len() <= 22 {
            return t.to_string();
        }
        return format!("{}...", chars.into_iter().take(20).collect::<String>());
    }

    // 4. 兜底：去除 .exe 后缀并首字母大写
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    let mut chs = stem.chars();
    match chs.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chs.as_str()),
        None => proc_trim.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_base64_roundtrip_handles_all_padding_boundaries() {
        for sample in [
            b"".as_slice(),
            b"A".as_slice(),
            b"AB".as_slice(),
            b"ABC".as_slice(),
            b"Tools3000-GPUI-Native-Drop!\x00\xFF\x89PNG".as_slice(),
        ] {
            let encoded = encode_base64_standard(sample);
            if sample.is_empty() {
                assert!(encoded.is_empty());
                assert!(decode_base64_standard(&encoded).is_none());
            } else {
                let decoded = decode_base64_standard(&encoded).expect("valid base64");
                assert_eq!(decoded.as_slice(), sample);
            }
        }
        assert!(decode_base64_standard("not-valid-base64!!!").is_none());
    }

    #[test]
    fn split_process_entries_deduplicates_case_insensitively() {
        let items = split_process_entries("code.exe, CODE.EXE; chrome.exe，msedge.exe；\n notepad.exe ");
        assert_eq!(
            items,
            vec!["code.exe", "chrome.exe", "msedge.exe", "notepad.exe"]
        );
    }

    #[test]
    fn feedback_multi_screenshot_gallery_enforces_limit_dedup_names_and_legacy_compat() {
        let mut store = HashMap::new();
        // 向下兼容旧版单图状态键
        store.insert("fb_screenshot_uri".into(), "data:image/png;base64,AAAA".into());
        store.insert("fb_screenshot_name".into(), "legacy.png".into());
        store.insert("fb_screenshot_size".into(), "1024".into());
        let mut items = load_feedback_screenshots(&store);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "legacy.png");
        assert_eq!(items[0].size, 1024);

        // 追加至 5 张上限并自动递增重名序号
        let (idx2, name2) = append_feedback_screenshot(
            &mut items,
            "clipboard-screenshot.png",
            2048,
            "data:image/png;base64,BBBB".into(),
        )
        .expect("append #2");
        assert_eq!((idx2, name2.as_str()), (2, "clipboard-screenshot.png"));

        let (idx3, name3) = append_feedback_screenshot(
            &mut items,
            "clipboard-screenshot.png",
            3072,
            "data:image/png;base64,CCCC".into(),
        )
        .expect("append #3");
        assert_eq!((idx3, name3.as_str()), (3, "clipboard-screenshot-2.png"));

        assert!(append_feedback_screenshot(&mut items, "d.png", 400, "data:image/png;base64,DDDD".into()).is_ok());
        assert!(append_feedback_screenshot(&mut items, "e.png", 500, "data:image/png;base64,EEEE".into()).is_ok());
        assert_eq!(
            append_feedback_screenshot(&mut items, "f.png", 600, "data:image/png;base64,FFFF".into()),
            Err("limit_reached")
        );

        save_feedback_screenshots(&mut store, &items);
        assert!(store.contains_key(FB_SCREENSHOTS_JSON_KEY));
        assert_eq!(store.get("fb_screenshot_uri").map(String::as_str), Some("data:image/png;base64,AAAA"));
        let reloaded = load_feedback_screenshots(&store);
        assert_eq!(reloaded.len(), FEEDBACK_MAX_IMAGES);

        let (payload_arr, first_uri) = build_feedback_screenshots_payload(&reloaded);
        assert_eq!(payload_arr.len(), FEEDBACK_MAX_IMAGES);
        assert_eq!(first_uri, "data:image/png;base64,AAAA");
        assert_eq!(payload_arr[2]["name"], "clipboard-screenshot-2.png");

        // 清空全部附件时同步清除新旧所有状态键
        save_feedback_screenshots(&mut store, &[]);
        assert!(!store.contains_key(FB_SCREENSHOTS_JSON_KEY));
        assert!(!store.contains_key("fb_screenshot_uri"));
    }

    #[test]
    fn feedback_channel_defaults_and_flow_stepper_plan_cover_all_routes() {
        // 方案 4A：默认通道为免登录一键直提（Relay），显式传 github 才切换至 GitHub Issue
        assert_eq!(normalize_feedback_channel(None), FeedbackSubmitChannel::Relay);
        assert_eq!(normalize_feedback_channel(Some("")), FeedbackSubmitChannel::Relay);
        assert_eq!(normalize_feedback_channel(Some("unknown")), FeedbackSubmitChannel::Relay);
        assert_eq!(normalize_feedback_channel(Some(" relay ")), FeedbackSubmitChannel::Relay);
        assert_eq!(normalize_feedback_channel(Some("GITHUB")), FeedbackSubmitChannel::Github);
        assert_eq!(FeedbackSubmitChannel::Github.as_str(), "github");
        assert_eq!(FeedbackSubmitChannel::Relay.as_str(), "relay");

        // GitHub + 无日志无附件 => 单步直达（1 步）
        let gh_direct = resolve_feedback_flow_plan(FeedbackSubmitChannel::Github, false, 0);
        assert_eq!(gh_direct, FeedbackFlowPlan::GithubSingleDirect);
        assert_eq!(gh_direct.total_steps(), 1);
        assert_eq!(
            resolve_feedback_stepper_mode(gh_direct, None),
            FeedbackStepperMode::SingleDirect { completed: false }
        );
        assert_eq!(
            resolve_feedback_stepper_mode(gh_direct, Some(&json!({ "mode": "github_direct" }))),
            FeedbackStepperMode::SingleDirect { completed: true }
        );

        // GitHub + 有日志或有媒体附件 => 2 步（打包复制 -> 打开 GitHub 粘贴提交）
        let gh_logs = resolve_feedback_flow_plan(FeedbackSubmitChannel::Github, true, 0);
        let gh_shots = resolve_feedback_flow_plan(FeedbackSubmitChannel::Github, false, 2);
        assert_eq!(gh_logs, FeedbackFlowPlan::GithubTwoStep);
        assert_eq!(gh_shots, FeedbackFlowPlan::GithubTwoStep);
        assert_eq!(gh_logs.total_steps(), 2);
        assert_eq!(
            resolve_feedback_stepper_mode(gh_logs, None),
            FeedbackStepperMode::TwoStep { step1_done: false }
        );
        assert_eq!(
            resolve_feedback_stepper_mode(gh_logs, Some(&json!({ "mode": "fallback_local" }))),
            FeedbackStepperMode::TwoStep { step1_done: true }
        );

        // Relay 免登录一键直提 => 无论有无日志/附件均 1 步直提；若离线降级到本地包则切入第 2 步待发布态
        for (logs, shots) in [(false, 0), (true, 0), (false, 3), (true, 6)] {
            let relay_plan = resolve_feedback_flow_plan(FeedbackSubmitChannel::Relay, logs, shots);
            assert_eq!(relay_plan, FeedbackFlowPlan::RelaySingleStep);
            assert_eq!(relay_plan.total_steps(), 1);
            assert_eq!(
                resolve_feedback_stepper_mode(relay_plan, None),
                FeedbackStepperMode::SingleRelay { completed: false }
            );
            assert_eq!(
                resolve_feedback_stepper_mode(
                    relay_plan,
                    Some(&json!({ "mode": "relay_submitted" }))
                ),
                FeedbackStepperMode::SingleRelay { completed: true }
            );
            assert_eq!(
                resolve_feedback_stepper_mode(
                    relay_plan,
                    Some(&json!({ "mode": "fallback_local", "requestedChannel": "relay" }))
                ),
                FeedbackStepperMode::TwoStep { step1_done: true }
            );
        }
    }

    #[test]
    fn feedback_clip_storage_payload_and_magic_validation_work_end_to_end() {
        let mut store = HashMap::new();
        assert!(load_feedback_clip(&store).is_none());

        let mp4_clip = FeedbackClipItem {
            name: "repro.mp4".into(),
            size: 1_500_000,
            data_uri: "data:video/mp4;base64,AAAAFGZ0eXBpc29tAAACAGlzb20=".into(),
            mime_type: "video/mp4".into(),
            duration_sec: 8.5,
        };
        assert_eq!(mp4_clip.format_badge(), "MP4");
        assert!(!mp4_clip.is_previewable_image());

        let gif_clip = FeedbackClipItem {
            name: "repro.gif".into(),
            size: 400_000,
            data_uri: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7".into(),
            mime_type: "image/gif".into(),
            duration_sec: 4.0,
        };
        assert_eq!(gif_clip.format_badge(), "GIF");
        assert!(gif_clip.is_previewable_image());

        save_feedback_clip(&mut store, Some(&mp4_clip));
        let loaded = load_feedback_clip(&store).expect("saved clip loads back");
        assert_eq!(loaded.name, "repro.mp4");
        assert_eq!(loaded.size, 1_500_000);

        let shots = vec![FeedbackScreenshotItem {
            name: "shot1.png".into(),
            size: 200_000,
            data_uri: "data:image/png;base64,AAAA".into(),
        }];
        assert_eq!(total_feedback_media_bytes(&shots, Some(&loaded)), 1_700_000);

        let (media_arr, first_uri) = build_feedback_media_payload(&shots, Some(&loaded));
        assert_eq!(media_arr.len(), 2);
        assert_eq!(media_arr[0]["kind"], "image");
        assert_eq!(media_arr[1]["kind"], "clip");
        assert_eq!(media_arr[1]["mimeType"], "video/mp4");
        assert_eq!(first_uri, "data:image/png;base64,AAAA");

        // Magic bytes validation across GIF, MP4, WebM, animated WebP
        assert!(matches_feedback_media_magic("image/gif", b"GIF89a\x01\x00"));
        assert!(matches_feedback_media_magic("video/webm", &[0x1A, 0x45, 0xDF, 0xA3, 0x01]));
        let valid_mp4 = [0x00, 0x00, 0x00, 0x10, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0];
        assert!(matches_feedback_media_magic("video/mp4", &valid_mp4));
        assert!(!matches_feedback_media_magic("video/mp4", b"<html>evil</html>"));

        let mut anim_webp = vec![0u8; 32];
        anim_webp[0..4].copy_from_slice(b"RIFF");
        anim_webp[8..12].copy_from_slice(b"WEBP");
        anim_webp[12..16].copy_from_slice(b"VP8X");
        anim_webp[20] = 0x02;
        assert!(is_animated_webp_bytes(&anim_webp));
        anim_webp[20] = 0x00;
        assert!(!is_animated_webp_bytes(&anim_webp));

        save_feedback_clip(&mut store, None);
        assert!(load_feedback_clip(&store).is_none());
    }

    #[test]
    fn feedback_submission_title_accepts_either_field_and_auto_derives_from_description() {
        // 标题与详细说明均为空时拦截
        assert_eq!(
            resolve_feedback_submission_title("", ""),
            Err("feedback.validation.titleOrDescRequired")
        );
        assert_eq!(
            resolve_feedback_submission_title("   ", "\t\n "),
            Err("feedback.validation.titleOrDescRequired")
        );
        // 填写标题时优先使用标题
        assert_eq!(
            resolve_feedback_submission_title("  截图工具栏建议  ", "详细描述"),
            Ok("截图工具栏建议".to_string())
        );
        // 标题留空但填写详细说明时自动截取前 36 字
        let long_desc = "在浅色磨砂亚克力背景下希望按钮拥有更清晰的实体白瓷边框和微投影层次便于辨识区分";
        let derived = resolve_feedback_submission_title("", long_desc).expect("auto derive title");
        assert_eq!(derived.chars().count(), 36);
        assert!(long_desc.starts_with(&derived));
    }

    #[test]
    fn modal_bounds_adapt_across_laptop_desktop_hidpi_and_expanded() {
        // 1280×720 笔记本自动钳制防溢出
        let (lw, lh) = resolve_modal_bounds(ModalSizeTier::Rich, 1280.0, 720.0, false);
        assert!(lw <= 1248.0 && lh <= 688.0);
        // 3456×2160 高分屏不再缩成 740px 小豆腐块
        let (rw, rh) = resolve_modal_bounds(ModalSizeTier::Rich, 2304.0, 1440.0, false);
        assert_eq!((rw, rh), (1180.0, 900.0));
        // 一键展开全幅铺满 94%×92%（安全留边 32px）
        let (ew, eh) = resolve_modal_bounds(ModalSizeTier::Rich, 1920.0, 1080.0, true);
        assert!((ew - 1804.8).abs() < 1.0 && (eh - 993.6).abs() < 1.0);
        // 紧凑确认框保持克制不随全幅态膨胀
        let (cw, _) = resolve_modal_bounds(ModalSizeTier::Compact, 2304.0, 1440.0, true);
        assert_eq!(cw, 520.0);
    }

    #[test]
    fn feedback_media_structure_guard_accepts_valid_containers_and_blocks_polyglots_and_pixel_bombs() {
        fn make_png(w: u32, h: u32) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
            // IHDR (13B)
            out.extend_from_slice(&13u32.to_be_bytes());
            out.extend_from_slice(b"IHDR");
            out.extend_from_slice(&w.to_be_bytes());
            out.extend_from_slice(&h.to_be_bytes());
            out.extend_from_slice(&[8, 2, 0, 0, 0]);
            out.extend_from_slice(&[0, 0, 0, 0]); // CRC placeholder
            // IDAT (4B)
            out.extend_from_slice(&4u32.to_be_bytes());
            out.extend_from_slice(b"IDAT");
            out.extend_from_slice(&[0x78, 0x9C, 0x03, 0x00]);
            out.extend_from_slice(&[0, 0, 0, 0]);
            // IEND (0B)
            out.extend_from_slice(&0u32.to_be_bytes());
            out.extend_from_slice(b"IEND");
            out.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
            out
        }

        fn make_jpeg(w: u16, h: u16) -> Vec<u8> {
            let mut out = vec![0xFF, 0xD8];
            // APP0 JFIF
            out.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
            out.extend_from_slice(b"JFIF\0\x01\x01\x00\x00\x01\x00\x01\x00\x00");
            // SOF0
            out.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x0B, 0x08]);
            out.extend_from_slice(&h.to_be_bytes());
            out.extend_from_slice(&w.to_be_bytes());
            out.extend_from_slice(&[0x01, 0x01, 0x11, 0x00]);
            // SOS + entropy with FF 00 stuffing & RST0 + EOI
            out.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
            out.extend_from_slice(&[0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56]);
            out.extend_from_slice(&[0xFF, 0xD9]);
            out
        }

        fn make_webp_vp8l(w: u32, h: u32) -> Vec<u8> {
            let bits = ((w - 1) & 0x3FFF) | (((h - 1) & 0x3FFF) << 14);
            let mut chunk = Vec::new();
            chunk.extend_from_slice(b"VP8L");
            chunk.extend_from_slice(&8u32.to_le_bytes());
            chunk.push(0x2F);
            chunk.extend_from_slice(&bits.to_le_bytes());
            chunk.extend_from_slice(&[0, 0, 0]);
            let riff_sz = (4 + chunk.len()) as u32;
            let mut out = Vec::new();
            out.extend_from_slice(b"RIFF");
            out.extend_from_slice(&riff_sz.to_le_bytes());
            out.extend_from_slice(b"WEBP");
            out.extend_from_slice(&chunk);
            out
        }

        fn make_gif(w: u16, h: u16) -> Vec<u8> {
            let mut out = Vec::new();
            out.extend_from_slice(b"GIF89a");
            out.extend_from_slice(&w.to_le_bytes());
            out.extend_from_slice(&h.to_le_bytes());
            out.extend_from_slice(&[0x80, 0x00, 0x00, 0, 0, 0, 255, 255, 255]);
            out.push(0x2C);
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&w.min(2).to_le_bytes());
            out.extend_from_slice(&h.min(2).to_le_bytes());
            out.extend_from_slice(&[0x00, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3B]);
            out
        }

        fn make_mp4() -> Vec<u8> {
            let mut out = Vec::new();
            // ftyp (16B)
            out.extend_from_slice(&16u32.to_be_bytes());
            out.extend_from_slice(b"ftypisom\x00\x00\x02\x00");
            // moov (16B)
            out.extend_from_slice(&16u32.to_be_bytes());
            out.extend_from_slice(b"moov");
            out.extend_from_slice(&[0x11; 8]);
            // mdat (16B)
            out.extend_from_slice(&16u32.to_be_bytes());
            out.extend_from_slice(b"mdat");
            out.extend_from_slice(&[0x22; 8]);
            out
        }

        fn make_webm(doc_type: &[u8]) -> Vec<u8> {
            let mut dt = vec![0x42, 0x82, 0x80 | (doc_type.len() as u8)];
            dt.extend_from_slice(doc_type);
            let mut out = vec![0x1A, 0x45, 0xDF, 0xA3, 0x80 | (dt.len() as u8)];
            out.extend_from_slice(&dt);
            let cluster = [0x1F, 0x43, 0xB6, 0x75, 0x83, 0xE7, 0x81, 0x00];
            out.extend_from_slice(&[0x18, 0x53, 0x80, 0x67, 0x80 | (cluster.len() as u8)]);
            out.extend_from_slice(&cluster);
            out
        }

        // 1. All 6 valid containers pass cleanly
        let valid_png = make_png(64, 64);
        let valid_jpg = make_jpeg(128, 96);
        let valid_webp = make_webp_vp8l(32, 32);
        let valid_gif = make_gif(32, 32);
        let valid_mp4 = make_mp4();
        let valid_webm = make_webm(b"webm");

        assert!(validate_feedback_media_structure("image/png", &valid_png).is_ok());
        assert!(validate_feedback_media_structure("image/jpeg", &valid_jpg).is_ok());
        assert!(validate_feedback_media_structure("image/webp", &valid_webp).is_ok());
        assert!(validate_feedback_media_structure("image/gif", &valid_gif).is_ok());
        assert!(validate_feedback_media_structure("video/mp4", &valid_mp4).is_ok());
        assert!(validate_feedback_media_structure("video/webm", &valid_webm).is_ok());

        // 2. Trailing polyglots (PNG+RAR, JPG+RAR, WebP+RAR, GIF+RAR, MP4+RAR, WebM+RAR) must all be rejected
        let mut png_rar = valid_png.clone();
        png_rar.extend_from_slice(b"Rar!\x1A\x07\x00hidden");
        assert!(validate_feedback_media_structure("image/png", &png_rar).is_err());

        let mut jpg_rar = valid_jpg.clone();
        jpg_rar.extend_from_slice(b"Rar!\x1A\x07\x00hidden");
        assert!(validate_feedback_media_structure("image/jpeg", &jpg_rar).is_err());

        let mut webp_rar = valid_webp.clone();
        webp_rar.extend_from_slice(b"PK\x03\x04zip");
        assert!(validate_feedback_media_structure("image/webp", &webp_rar).is_err());

        let mut gif_rar = valid_gif.clone();
        gif_rar.extend_from_slice(b"Rar!\x1A\x07\x00");
        assert!(validate_feedback_media_structure("image/gif", &gif_rar).is_err());

        let mut mp4_rar = valid_mp4.clone();
        mp4_rar.extend_from_slice(b"Rar!\x1A\x07\x00video_polyglot");
        assert!(validate_feedback_media_structure("video/mp4", &mp4_rar).is_err());

        let mut webm_rar = valid_webm.clone();
        webm_rar.extend_from_slice(b"Rar!\x1A\x07\x00");
        assert!(validate_feedback_media_structure("video/webm", &webm_rar).is_err());
        assert!(validate_feedback_media_structure("video/webm", &make_webm(b"matroska")).is_err());

        // 3. 65535x65535 PNG pixel bomb is rejected BOTH by validator and before thumbnail decode!
        let bomb_png = make_png(65535, 65535);
        assert!(validate_feedback_media_structure("image/png", &bomb_png).is_err());
        let bomb_uri = format!("data:image/png;base64,{}", encode_base64_standard(&bomb_png));
        assert!(decode_feedback_data_uri_image(&bomb_uri).is_none());

        // Oversized GIF (> 4096 animated dim cap) is also rejected
        let bomb_gif = make_gif(4097, 32);
        assert!(validate_feedback_media_structure("image/gif", &bomb_gif).is_err());
    }

    #[test]
    fn modal_backdrop_dismiss_guard_blocks_drag_selection_release_and_requires_paired_down_up() {
        let mut guard = ModalBackdropDismissGuard::new();
        assert!(!guard.is_armed());

        // 1. 核心回归 (#567 Bug 1)：弹窗内（如反馈说明文本域）按下拖选文字 -> 越界到遮罩松手 = 绝不关闭！
        guard.on_card_mouse_down();
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));
        assert!(!guard.is_armed());

        // 甚至子控件自己在 mouse_down 吞掉冒泡导致 on_card_mouse_down 未被调用，直接收到遮罩 mouse_up 也绝不关闭！
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));

        // 2. 遮罩按下 -> 拖入弹窗卡片内松手 = 绝不关闭，且清零武装态防止后续拖选误关
        guard.on_backdrop_mouse_down("modal:feedback");
        assert!(guard.is_armed());
        guard.on_card_mouse_up();
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));

        // 3. 遮罩按下 -> 拖出整个窗口外松手 = 绝不关闭且立即复位
        guard.on_backdrop_mouse_down("modal:feedback");
        guard.on_mouse_up_outside();
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));

        // 4. 二阶残留防线：遮罩按下 -> 拖进卡片某子控件松手且子控件吞掉 mouse_up ->
        //    后续鼠标在未按左键状态下移动时自动清零武装态，杜绝下次卡片内拖选越界松手借尸还魂！
        guard.on_backdrop_mouse_down("modal:feedback");
        guard.on_mouse_move(true); // 左键仍按住微移保持武装
        assert!(guard.is_armed());
        guard.on_mouse_move(false); // 左键已松开，立刻清零
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));

        // 5. 遮罩按下 -> 同一遮罩松手 = 正常关闭，且消费后即刻复位（不可重复触发）
        guard.on_backdrop_mouse_down("modal:feedback");
        assert!(guard.consume_backdrop_mouse_up("modal:feedback"));
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));

        // 6. 跨层 tag 隔离：灯箱遮罩按下不得穿透触发底层反馈模态遮罩关闭
        guard.on_backdrop_mouse_down(BACKDROP_TAG_FB_LIGHTBOX);
        assert!(!guard.consume_backdrop_mouse_up("modal:feedback"));
        assert!(!guard.is_armed());

        // 灯箱遮罩自身成对 down + up 正常关闭灯箱
        guard.on_backdrop_mouse_down(BACKDROP_TAG_FB_LIGHTBOX);
        assert!(guard.consume_backdrop_mouse_up(BACKDROP_TAG_FB_LIGHTBOX));
        assert!(!guard.is_armed());

        // 7. reset() 立即清零
        guard.on_backdrop_mouse_down("modal:confirm");
        assert!(guard.is_armed());
        guard.reset();
        assert!(!guard.is_armed());
        assert!(!guard.consume_backdrop_mouse_up("modal:confirm"));
    }

    #[test]
    fn active_modal_backdrop_tags_are_unique_across_all_modal_variants() {
        let modals = [
            ActiveModal::Onboarding { step: 0 },
            ActiveModal::Feedback,
            ActiveModal::WhatsNew,
            ActiveModal::Confirm {
                title: "t".into(),
                message: "m".into(),
                confirm_label: "ok".into(),
                danger: false,
                rpc_method: "".into(),
                payload: json!({}),
                success_msg: "".into(),
                refresh_page: "".into(),
            },
            ActiveModal::WindowPicker {
                target_tag: "x".into(),
                title: "w".into(),
            },
            ActiveModal::HotkeyExclusion {
                hotkey_name: "k".into(),
            },
        ];
        let mut seen = std::collections::HashSet::new();
        for m in &modals {
            let tag = active_modal_backdrop_tag(m);
            assert!(tag.starts_with("modal:"));
            assert_ne!(tag, BACKDROP_TAG_FB_LIGHTBOX);
            assert!(seen.insert(tag), "duplicate backdrop tag {tag}");
        }
    }
}
