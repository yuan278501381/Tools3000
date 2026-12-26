// ─────────────────────────────────────────────────────────────────────────────
// settings_system/mod.rs — 系统与洞察专属工作台模块入口与共享组件
//
// 职责切分：
//   - general.rs     : 常规设置（主题/强调色/文件管理器/语言包/引擎/隐私/全局排除）
//   - backup.rs      : 云备份与导入导出（本地目录 / WebDAV / S3 / 加密与恢复）
//   - backup_page.rs : 独立「备份与同步」一级页面工作台 (backup)
//   - plugins.rs     : 模块管理工作台（内置域 + 外部扩展 + 权限抽屉 + QuickLook）
//   - hotkeys.rs     : 快捷键中心与功能内上下文快捷键
//   - workflows.rs   : 动作流与超级面板（预设/自定义编辑器/Dry-Run 预览）
//   - performance.rs : 性能与内存治理（遥测画像/策略阈值/22 项内存治理矩阵）
//   - about.rs       : 关于与开源信息（版本更新/技术栈/版权致谢）
// ─────────────────────────────────────────────────────────────────────────────

pub(in self) use std::collections::{HashMap, HashSet};
pub(in self) use std::sync::atomic::Ordering;
pub(in self) use std::time::{SystemTime, UNIX_EPOCH};

pub(in self) use gpui_kit::component::button::ButtonVariants;
pub(in self) use gpui_kit::component::switch::Switch;
pub(in self) use gpui_kit::component::tooltip::Tooltip;
pub(in self) use gpui_kit::component::{h_flex, v_flex, Disableable, Sizable};
pub(in self) use gpui_kit::prelude::FluentBuilder;
pub(in self) use gpui_kit::{
    div, px, rgb, Context, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
pub(in self) use serde_json::{json, Value};
pub(in self) use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
pub(in self) use tools3000_settings_model::{
    default_value, find_setting_by_id, group_hotkey_names, hotkey_supports_app_exclusion,
    normalize_plugin_id, resolve_domain_value, resolve_hotkey_display_name, HotkeyDomainId,
    SettingDef, SettingsViewMode, HOTKEY_DOMAIN_SPECS,
};
pub(in self) use tools3000_win32_shell::probe_backdrop_capabilities;

pub(in self) use super::{
    fmt_bilingual, format_bytes_human, icon_button, selectable_chip, std_button, ActiveModal,
    LazyInputSlot, SettingsAppView,
};
pub(in self) use crate::assets_icons::lucide_svg;
pub(in self) use crate::host_router::is_ipc_connected;
pub(in self) use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
pub(in self) use crate::theme_bridge::{
    cached_mono_font_family, detect_system_dark_mode, find_accent_spec, hex_alpha,
    normalize_accent_id, GpuiPalette, ACCENT_PRESETS, MATERIAL_PRESETS,
};
pub(in self) use crate::ui_primitives::{
    app_icon_badge, closing_motto_banner, code_badge, collapsible_section_card,
    collapsible_section_header, elevated_card, flat_divider, format_hotkey_exclusion_tooltip,
    get_cached_process_icon, gradient_hero_card, hotkey_empty_prompt, hotkey_exclusion_trigger,
    hotkey_recorder_slot, hotkey_recording_prompt, inset_nav_row, kbd_combo,
    material_preview_swatch, notice_banner, section_heading, segmented_item, segmented_track,
    status_pill, t3k_btn_icon, t3k_input, t3k_textarea, tools3000_brand_logo_framed,
    truncated_text_with_tooltip, TypographyExt, BTN_H_COMPACT, BTN_H_STANDARD,
    HOTKEY_EXCLUSION_RAIL_WIDTH_PX, R_CARD, R_CHIP, R_CONTROL,
};
pub(in self) use crate::window_shell::current_working_set_mb;

mod about;
pub(in crate::views) mod auto_theme;
mod auto_theme_modal;
mod backup;
mod backup_page;
mod backup_sync;
mod contextual_hotkeys_catalog;
mod custom_lang_banner;
mod drop_bridge;
mod file_manager;
mod general;
mod hotkey_conflict_ui;
mod hotkeys;
mod nav_return_stack;
mod performance;
mod plugins;
mod seasonal;
mod star_prompt;
mod update_channel;
mod workflows;
mod workflows_drag;
mod workflows_modal;
mod workflows_picker;
mod workflows_script;
mod workflows_superpanel;
pub(crate) use backup_sync::format_utc_iso_or_http_to_local;
pub(in crate::views::settings_view) use star_prompt::STAR_PROMPT_UI_KEY;
pub(in crate::views::settings_view) use update_channel::{
    beta_capsule_badge, is_current_runtime_prerelease, lucide_flask_conical_icon,
};
pub(in crate::views::settings_view) use workflows_script::WorkflowScriptUiState;
pub(in crate::views::settings_view) use workflows_superpanel::parse_superpanel_builtins_state;

pub(in crate::views::settings_view) use hotkeys::{
    is_bare_single_key_hotkey, sided_space_hotkey_suggestion,
};

/// 支持动态多语言 Tooltip 的扁平删除按钮
fn sys_flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let tip = tip.into();
    div()
        .id(id)
        .size(px(26.0))
        .flex_shrink_0()
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

/// 支持多语言与 RTL 逻辑方向的录制态提示
fn sys_hotkey_recording_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    h_dir()
        .px(px(4.5))
        .gap(px(6.0))
        .items_center()
        .child(lucide_svg("keyboard", 13.5).flex_shrink_0().text_color(pal.accent_text))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.accent_text)
                .whitespace_nowrap()
                .child(text.into()),
        )
}

/// 支持多语言的未绑定提示
fn sys_hotkey_empty_prompt(text: impl Into<SharedString>, pal: GpuiPalette) -> Div {
    div()
        .px(px(4.5))
        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_muted)
        .whitespace_nowrap()
        .child(text.into())
}

/// 支持多语言与 RTL 镜像箭头的动作流节点流水线（柔和 6px 微圆角节点 + 均匀折行间距，清晰区分键盘键帽与语义胶囊）
fn sys_pipeline_flow_chips(steps: &[(String, u32)], pal: GpuiPalette) -> Div {
    let mut row = h_dir().gap_x(px(5.0)).gap_y(px(5.0)).items_center().flex_wrap();
    for (idx, (label, _tint)) in steps.iter().enumerate() {
        if idx > 0 {
            row = row.child(
                lucide_svg(icon_chevron_forward(), 11.5)
                    .flex_shrink_0()
                    .text_color(pal.text_muted),
            );
        }
        let is_last = idx + 1 == steps.len();
        row = row.child(
            div()
                .px(px(8.5))
                .py(px(2.5))
                .rounded(px(6.0))
                .bg(if is_last { pal.wash_strong } else { pal.control_track })
                .border_1()
                .border_color(if is_last { pal.border_subtle } else { pal.border_hairline })
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(if is_last { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .whitespace_nowrap()
                .text_color(if is_last { pal.text_primary } else { pal.text_secondary })
                .child(label.clone()),
        );
    }
    row
}
