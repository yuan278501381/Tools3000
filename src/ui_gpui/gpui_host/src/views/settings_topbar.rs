// ─────────────────────────────────────────────────────────────────────────────
// settings_topbar.rs — 顶栏品牌区（方案 B 对齐侧栏边界）、微晶触发胶囊与双浮卡
//
// 对标并超越旧版 WebView2 TitleBar.tsx：
//   1. 左上角绝对纯净品牌主角：24x24 微晶瓷砖底托 + 官方红 T Logo + Tools3000；
//      侧栏收起/展开按钮位于方案 B 黄金交界位（展开态精准对齐左侧栏 218px 右缘，
//      收起态随边界左移至 Tools3000 右侧舒展留白处，绝不遮挡 Logo）；
//   2. 右侧微晶快捷矩阵：视图模式分段器 | 1px 竖分隔线 | 语言胶囊 | 外观与材质胶囊；
//   3. 语言弹出浮卡：顶部「跟随系统语言」+ 2x8 全部 16 官方语种（等宽代码徽章 + 原生母语名）
//      + 自动呈现自定义扩展语言包；
//   4. 「外观与材质」三合一浮卡：深浅模式三段凹槽 + 5 档表面材质微缩光学卡片 + 2x3 现代宝石色网格；
//   5. 严守 Win11 Mica 下浮层防透字铁律：双浮卡均采用 100% 实体不透明色板 + 高阶空气投影。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc_fire_and_forget;
use tools3000_settings_model::{write_dotted_value, SettingsViewMode};
use tools3000_win32_shell::probe_backdrop_capabilities;

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{
    detect_system_dark_mode, hex_alpha, normalize_accent_id, sync_theme_font_for_current_locale,
    GpuiPalette, SurfaceMaterial, ACCENT_PRESETS, MATERIAL_PRESETS,
};
use crate::ui_primitives::{
    floating_shadows, pill_shadows, segmented_item, segmented_track, titlebar_clickable,
    tools3000_brand_logo, BTN_H_COMPACT, R_CARD, R_CONTROL, TITLEBAR_H,
};

use super::SettingsAppView;

/// 返回当前语种下的表面材质名称（全 16 语种词典 + 地道英文回退）
pub(super) fn localized_material_label(mat: SurfaceMaterial) -> SharedString {
    match mat {
        SurfaceMaterial::Mica => i18n::t_or("", "云母轻透", "Mica"),
        SurfaceMaterial::MicaAlt => i18n::t_or("", "深层云母", "Mica Alt"),
        SurfaceMaterial::Acrylic => i18n::t_or("", "磨砂亚克力", "Acrylic"),
        SurfaceMaterial::Solid => i18n::t_or("", "纯净瓷纸", "Solid Ceramic"),
        SurfaceMaterial::Warm => i18n::t_or("", "护眼暖纸", "Warm Paper"),
    }
}

/// 返回当前语种下的表面材质说明
pub(super) fn localized_material_desc(mat: SurfaceMaterial) -> String {
    match mat {
        SurfaceMaterial::Mica => i18n::t_or_str(
            "",
            "Win11 原生柔和吸取壁纸色相，静谧高级",
            "Native Windows 11 backdrop gently tinted by your desktop wallpaper",
        ),
        SurfaceMaterial::MicaAlt => i18n::t_or_str(
            "",
            "更丰富的壁纸氛围层次，多窗沉浸感拉满",
            "Deeper wallpaper-tinted tabbed surface with richer ambient depth",
        ),
        SurfaceMaterial::Acrylic => i18n::t_or_str(
            "",
            "实时透出背后窗口光影的霜面玻璃质感",
            "Frosted translucent glass revealing soft light from windows behind",
        ),
        SurfaceMaterial::Solid => i18n::t_or_str(
            "",
            "矿石白瓷与曜石炭黑实底，零干扰最高对比",
            "Opaque mineral ceramic & obsidian surface for maximum contrast",
        ),
        SurfaceMaterial::Warm => i18n::t_or_str(
            "",
            "米杏宣纸与暖炭咖啡人因色调，久看不累眼",
            "Warm editorial ivory & espresso paper tones for long reading comfort",
        ),
    }
}

/// 返回当前语种下的主题强调色名称
pub(super) fn localized_accent_label(id: &str, fallback_zh: &str) -> SharedString {
    let en = match id {
        "blue" => "Ocean Blue",
        "cyan" => "Aurora Cyan",
        "amber" => "Obsidian Amber",
        "mint" => "Mint Green",
        "coral" => "Sunset Coral",
        "violet" => "Royal Violet",
        _ => id,
    };
    i18n::t_or("", fallback_zh, en)
}

/// 顶栏互斥浮层枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TopBarPopover {
    Lang,
    Theme,
}

/// 16 语种单一事实源（严格对齐 ui/src/i18n/languages.ts SUPPORTED_LANGUAGES）
#[derive(Debug, Clone, Copy)]
pub(super) struct SupportedLangMeta {
    pub code: &'static str,
    pub badge: &'static str,
    pub native_name: &'static str,
}

pub(super) const SUPPORTED_LANGUAGES: &[SupportedLangMeta] = &[
    SupportedLangMeta { code: "zh-CN", badge: "ZH", native_name: "简体中文" },
    SupportedLangMeta { code: "zh-TW", badge: "TW", native_name: "繁體中文" },
    SupportedLangMeta { code: "en-US", badge: "EN", native_name: "English" },
    SupportedLangMeta { code: "ja-JP", badge: "JA", native_name: "日本語" },
    SupportedLangMeta { code: "ko-KR", badge: "KO", native_name: "한국어" },
    SupportedLangMeta { code: "ru-RU", badge: "RU", native_name: "Русский" },
    SupportedLangMeta { code: "pt-BR", badge: "PT", native_name: "Português (Brasil)" },
    SupportedLangMeta { code: "es-ES", badge: "ES", native_name: "Español" },
    SupportedLangMeta { code: "de-DE", badge: "DE", native_name: "Deutsch" },
    SupportedLangMeta { code: "fr-FR", badge: "FR", native_name: "Français" },
    SupportedLangMeta { code: "pl-PL", badge: "PL", native_name: "Polski" },
    SupportedLangMeta { code: "tr-TR", badge: "TR", native_name: "Türkçe" },
    SupportedLangMeta { code: "vi-VN", badge: "VI", native_name: "Tiếng Việt" },
    SupportedLangMeta { code: "it-IT", badge: "IT", native_name: "Italiano" },
    SupportedLangMeta { code: "id-ID", badge: "ID", native_name: "Bahasa Indonesia" },
    SupportedLangMeta { code: "ar-SA", badge: "AR", native_name: "العربية" },
];

/// 解析自定义语言包 ID（如 "custom:my_pack" -> Some("my_pack")）
fn extract_custom_pack_id(raw: &str) -> Option<&str> {
    raw.trim()
        .strip_prefix("custom:")
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 生成自定义语言包两位字母徽章
fn custom_pack_badge(id: &str) -> String {
    let letters: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(2)
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if letters.is_empty() {
        "CP".to_string()
    } else {
        letters
    }
}

/// 将语言偏好归一为标准官方代码 / "auto" / "custom:<id>"
pub(super) fn canonical_lang_pref(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") || trimmed.eq_ignore_ascii_case("system") {
        return "auto".to_string();
    }
    if let Some(cid) = extract_custom_pack_id(trimmed) {
        return format!("custom:{cid}");
    }
    if let Some(meta) = SUPPORTED_LANGUAGES
        .iter()
        .find(|m| m.code.eq_ignore_ascii_case(trimmed))
    {
        return meta.code.to_string();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("zh-tw") || low.starts_with("zh-hk") || low.starts_with("zh-hant") {
        return "zh-TW".to_string();
    }
    if low.starts_with("zh") {
        return "zh-CN".to_string();
    }
    if low.starts_with("en") {
        return "en-US".to_string();
    }
    if let Some(meta) = SUPPORTED_LANGUAGES
        .iter()
        .find(|m| low.starts_with(&m.badge.to_ascii_lowercase()))
    {
        return meta.code.to_string();
    }
    "zh-CN".to_string()
}

/// 计算顶栏语言触发胶囊展示文本与是否命中自定义语言包覆盖态
pub(super) fn resolve_language_pill_info(
    raw_lang: &str,
    custom_packs: &[Value],
) -> (String, bool, bool) {
    let pref = canonical_lang_pref(raw_lang);
    let is_auto = pref == "auto";

    if let Some(cid) = extract_custom_pack_id(&pref) {
        let pack_label = custom_packs
            .iter()
            .find(|p| p.get("id").and_then(Value::as_str) == Some(cid))
            .and_then(|p| {
                p.get("nativeName")
                    .or_else(|| p.get("name"))
                    .and_then(Value::as_str)
            })
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(cid);
        return (pack_label.to_string(), false, true);
    }

    let auto_resolved = match i18n::locale_code().as_str() {
        "zh" => "zh-CN",
        "zh-TW" => "zh-TW",
        "en" => "en-US",
        "ja" => "ja-JP",
        "ko" => "ko-KR",
        "ru" => "ru-RU",
        "pt" => "pt-BR",
        "es" => "es-ES",
        "de" => "de-DE",
        "fr" => "fr-FR",
        "pl" => "pl-PL",
        "tr" => "tr-TR",
        "vi" => "vi-VN",
        "it" => "it-IT",
        "id" => "id-ID",
        "ar" => "ar-SA",
        _ => "zh-CN",
    };
    let resolved_code = if is_auto { auto_resolved } else { pref.as_str() };
    let meta = SUPPORTED_LANGUAGES
        .iter()
        .find(|m| m.code.eq_ignore_ascii_case(resolved_code))
        .unwrap_or(&SUPPORTED_LANGUAGES[0]);

    let has_official_override = custom_packs.iter().any(|p| {
        p.get("isOfficialOverride").and_then(Value::as_bool).unwrap_or(false)
            && (p.get("officialTag").and_then(Value::as_str) == Some(meta.code)
                || p.get("id").and_then(Value::as_str) == Some(meta.code))
    });

    (meta.native_name.to_string(), is_auto, has_official_override)
}

/// 计算顶栏下拉浮卡距窗口右缘的安全偏移（精准贴合触发胶囊右缘，同时绝不越出窗口左边界）
fn compute_topbar_popover_right_offset(viewport_w: f32, card_w: f32, preferred_right: f32) -> f32 {
    let max_safe_right = (viewport_w - card_w - 14.0).max(14.0);
    preferred_right.min(max_safe_right).max(14.0)
}

/// 顶栏材质自适应微晶浮卡色板（全站单一事实源：随 5 档材质同步色温与高阻光微晶态，零透字重影）
struct SolidPopoverTokens {
    bg: Hsla,
    well_bg: Hsla,
    tile_bg: Hsla,
    tile_hover: Hsla,
    border: Hsla,
    divider: Hsla,
    badge_bg: Hsla,
}

fn solid_popover_tokens(pal: GpuiPalette) -> SolidPopoverTokens {
    SolidPopoverTokens {
        bg: pal.popover_bg,
        well_bg: pal.control_track,
        tile_bg: pal.surface_elevated,
        tile_hover: pal.wash_strong,
        border: pal.overlay_border,
        divider: pal.divider,
        badge_bg: pal.control_track,
    }
}

/// 迷你材质微缩预览条（供顶栏「外观与材质」三合一浮卡直接预览 5 档光学材质）
fn render_mini_material_swatch(mat: SurfaceMaterial, pal: GpuiPalette) -> gpui_kit::Div {
    let h = px(18.0);
    let r = px(4.5);
    match mat {
        SurfaceMaterial::Mica => h_flex()
            .h(h)
            .w_full()
            .rounded(r)
            .overflow_hidden()
            .bg(if pal.dark { rgb(0x191F30) } else { rgb(0xE4ECF9) })
            .border_1()
            .border_color(pal.border_hairline)
            .p(px(2.5))
            .gap(px(2.5))
            .child(
                div()
                    .w(px(12.0))
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { hex_alpha(0x7FA7FF, 0x2A) } else { hex_alpha(0xFFFFFF, 0xA8) }),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { rgb(0x1E222D) } else { rgb(0xFFFFFF) }),
            ),
        SurfaceMaterial::MicaAlt => h_flex()
            .h(h)
            .w_full()
            .rounded(r)
            .overflow_hidden()
            .bg(if pal.dark { rgb(0x211A36) } else { rgb(0xDFD9FA) })
            .border_1()
            .border_color(pal.border_hairline)
            .p(px(2.5))
            .gap(px(2.5))
            .child(
                div()
                    .w(px(12.0))
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { hex_alpha(0xB497FF, 0x36) } else { hex_alpha(0xFFFFFF, 0x8C) }),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { hex_alpha(0x202330, 0xEC) } else { hex_alpha(0xFFFFFF, 0xEC) }),
            ),
        SurfaceMaterial::Acrylic => h_flex()
            .h(h)
            .w_full()
            .rounded(r)
            .overflow_hidden()
            .relative()
            .bg(if pal.dark { rgb(0x182534) } else { rgb(0xDFF1FC) })
            .border_1()
            .border_color(pal.border_hairline)
            .child(
                div()
                    .absolute()
                    .left(px(5.0))
                    .top(px(-2.0))
                    .size(px(16.0))
                    .rounded(px(99.0))
                    .bg(if pal.dark { hex_alpha(0x38BDF8, 0x50) } else { hex_alpha(0x60A5FA, 0x52) }),
            )
            .child(
                div()
                    .absolute()
                    .right(px(6.0))
                    .bottom(px(-3.0))
                    .size(px(15.0))
                    .rounded(px(99.0))
                    .bg(if pal.dark { hex_alpha(0xA855F7, 0x46) } else { hex_alpha(0xF472B6, 0x42) }),
            )
            .child(
                h_flex()
                    .relative()
                    .size_full()
                    .p(px(2.5))
                    .gap(px(2.5))
                    .child(
                        div()
                            .w(px(12.0))
                            .h_full()
                            .rounded(px(2.0))
                            .bg(if pal.dark { hex_alpha(0x12151E, 0x90) } else { hex_alpha(0xFFFFFF, 0x96) }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .rounded(px(2.0))
                            .bg(if pal.dark { hex_alpha(0x1E222D, 0xC4) } else { hex_alpha(0xFFFFFF, 0xD0) }),
                    ),
            ),
        SurfaceMaterial::Solid => h_flex()
            .h(h)
            .w_full()
            .rounded(r)
            .overflow_hidden()
            .bg(if pal.dark { rgb(0x0E1014) } else { rgb(0xEEF0F4) })
            .border_1()
            .border_color(pal.border_hairline)
            .p(px(2.5))
            .gap(px(2.5))
            .child(
                div()
                    .w(px(12.0))
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { rgb(0x1B1E26) } else { rgb(0xFFFFFF) }),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { rgb(0x1B1E26) } else { rgb(0xFFFFFF) }),
            ),
        SurfaceMaterial::Warm => h_flex()
            .h(h)
            .w_full()
            .rounded(r)
            .overflow_hidden()
            .bg(if pal.dark { rgb(0x161310) } else { rgb(0xEFECE4) })
            .border_1()
            .border_color(pal.border_hairline)
            .p(px(2.5))
            .gap(px(2.5))
            .child(
                div()
                    .w(px(12.0))
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { rgb(0x25211C) } else { rgb(0xFFFDF9) }),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .rounded(px(2.0))
                    .bg(if pal.dark { rgb(0x25211C) } else { rgb(0xFFFDF9) }),
            ),
    }
}

impl SettingsAppView {
    /// 顶栏逻辑首端：绝对纯净官方品牌区 + 方案 B（对齐侧栏边界线的收起/展开按钮，支持 RTL 逻辑镜像）
    pub(super) fn render_titlebar_brand_and_sidebar_toggle(
        &self,
        pal: GpuiPalette,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let toggle_tip = if collapsed {
            i18n::t_or_str("", "展开侧边栏 (Ctrl+B)", "Expand Sidebar (Ctrl+B)")
        } else {
            i18n::t_or_str("", "收起侧边栏 (Ctrl+B)", "Collapse Sidebar (Ctrl+B)")
        };
        let toggle_icon = if rtl {
            if collapsed { "panel-left-close" } else { "panel-left-open" }
        } else if collapsed {
            "panel-left-open"
        } else {
            "panel-left-close"
        };

        let toggle_btn = titlebar_clickable(
            div()
                .id("top-toggle-sidebar")
                .size(px(BTN_H_COMPACT))
                .flex_shrink_0()
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .text_color(pal.text_muted)
                .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                .tooltip(move |w, cx| Tooltip::new(toggle_tip.clone()).build(w, cx)),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            this.sidebar_user_collapsed = Some(!collapsed);
            cx.notify();
        }))
        .child(lucide_svg(toggle_icon, 14.5).text_color(pal.text_secondary));

        let elevated = self.elevated;
        let priv_tip = if elevated {
            i18n::t_or_str(
                "",
                "当前已以管理员权限运行，手势与快捷键可穿透任务管理器等高权限窗口",
                "Running with administrator privileges; gestures and shortcuts work inside elevated windows such as Task Manager",
            )
        } else {
            i18n::t_or_str(
                "",
                "当前以标准用户权限运行，可在常规设置中开启管理员权限运行",
                "Running with standard privileges; enable Run as Administrator in General Settings if needed",
            )
        };
        let priv_label = if elevated {
            i18n::t_or("", "管理员", "Admin")
        } else {
            i18n::t_or("", "标准", "Standard")
        };

        // Calm Technology 瑞士微盾胶囊：中性微灰底 + 炭黑文字 + 仅盾牌图标带语义色，告别顶栏刺眼大蓝框
        let priv_badge = h_dir()
            .id("titlebar-priv-badge")
            .px(px(6.5))
            .py(px(1.5))
            .rounded(px(99.0))
            .gap(px(4.0))
            .items_center()
            .flex_shrink_0()
            .bg(pal.control_track)
            .border_1()
            .border_color(pal.border_hairline)
            .tooltip(move |w, cx| Tooltip::new(priv_tip.clone()).build(w, cx))
            .child(lucide_svg("shield", 11.0).text_color(if elevated {
                pal.accent_text
            } else {
                pal.text_muted
            }))
            .child(
                div()
                    .text_size(px(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .whitespace_nowrap()
                    .text_color(if elevated {
                        pal.text_secondary
                    } else {
                        pal.text_muted
                    })
                    .child(priv_label),
            );

        let brand_cluster = h_dir()
            .gap(px(7.5))
            .items_center()
            .flex_shrink_0()
            // 无框大气官方红 T 矢量 Logo（与托盘、搜索、待办顶栏完全统一）+ 权限胶囊紧跟标题
            .child(tools3000_brand_logo(19.0))
            .child(
                div()
                    .text_size(px(crate::typography::TYPE_BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .whitespace_nowrap()
                    .text_color(pal.text_primary)
                    .child(ltr_isolate("Tools3000")),
            )
            .child(priv_badge);

        if collapsed {
            // 收起态：保留 Logo + Tools3000 + 权限徽标稳坐逻辑首端，留舒展呼吸间距放置展开按钮
            h_dir()
                .items_center()
                .flex_shrink_0()
                .gap(px(10.0))
                .child(brand_cluster)
                .child(toggle_btn)
        } else {
            // 展开态（方案 B）：最小宽度对齐下方侧栏边界线，并在长语种权限词下自然弹性扩展避免重叠
            h_dir()
                .min_w(px(214.0))
                .flex_shrink_0()
                .gap(px(8.0))
                .items_center()
                .justify_between()
                .child(brand_cluster)
                .child(toggle_btn)
        }
    }

    /// 顶栏逻辑末端：视图模式分段器 + 竖分隔线 + 语言微晶触发胶囊 + 外观与材质微晶触发胶囊
    pub(super) fn render_titlebar_quick_actions(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let view_modes: [(SettingsViewMode, SharedString); 3] = [
            (SettingsViewMode::Simple, i18n::t_or("", "简洁", "Simple")),
            (SettingsViewMode::Standard, i18n::t_or("", "标准", "Standard")),
            (SettingsViewMode::Advanced, i18n::t_or("", "高级", "Advanced")),
        ];
        let vm_tip = i18n::t_or_str(
            "",
            "切换设置展示层级，不影响任何功能模块的启用或停用",
            "Switch settings visibility level without enabling or disabling any modules",
        );

        let (lang_pill_label, _is_auto_lang, lang_has_custom_dot) =
            resolve_language_pill_info(&self.lang, &self.custom_lang_packs);
        let lang_open = self.active_topbar_popover == Some(TopBarPopover::Lang);
        let theme_open = self.active_topbar_popover == Some(TopBarPopover::Theme);

        let (theme_icon, theme_pill_label) = match self.theme_mode.as_str() {
            "dark" => ("moon", i18n::t_or("general.themeDark", "深色", "Dark")),
            "light" => ("sun", i18n::t_or("general.themeLight", "浅色", "Light")),
            _ => ("monitor", i18n::t_or("general.themeSystem", "跟随系统", "System")),
        };

        let canonical_accent = normalize_accent_id(&self.accent);
        let accent_dot_color = ACCENT_PRESETS
            .iter()
            .find(|p| p.id == canonical_accent)
            .map(|p| crate::theme_bridge::calibrated_rgb(p.swatch_hex))
            .unwrap_or(pal.accent);

        let mat_label = localized_material_label(self.surface_material);
        let lang_trigger_tip = {
            let tmpl = i18n::t_or_str(
                "",
                "界面语言：{{lang}}（点击展开 16 语种与自定义语言包）",
                "Interface Language: {{lang}} (Click to choose from 16 languages & custom packs)",
            );
            tools3000_settings_model::i18n::format_interpolated(
                &tmpl,
                &[("lang", lang_pill_label.as_str())],
                is_rtl(),
            )
        };
        let theme_trigger_tip = {
            let tmpl = i18n::t_or_str(
                "",
                "外观与材质：{{mode}} · {{material}}（点击快速切换主题、材质与强调色）",
                "Appearance & Material: {{mode}} · {{material}} (Click to customize theme, backdrop & accent)",
            );
            tools3000_settings_model::i18n::format_interpolated(
                &tmpl,
                &[
                    ("mode", theme_pill_label.as_ref()),
                    ("material", mat_label.as_ref()),
                ],
                is_rtl(),
            )
        };

        h_dir()
            .gap(px(5.0))
            .items_center()
            .flex_shrink_0()
            // 1. 视图模式中性灰白分段器（简洁 | 标准 | 高级）
            .child(
                titlebar_clickable(segmented_track(pal)).children(view_modes.into_iter().map(
                    |(vm, lbl)| {
                        let active = self.view_mode == vm;
                        let next_vm = vm;
                        let tip = vm_tip.clone();
                        segmented_item(
                            SharedString::from(format!("vm-{}", vm.as_str())),
                            lbl.to_string(),
                            active,
                            22.0,
                            pal,
                        )
                        .px(px(9.0))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.active_topbar_popover = None;
                            this.view_mode = next_vm;
                            this.advanced_expanded = matches!(next_vm, SettingsViewMode::Advanced);
                            if is_ipc_connected() {
                                call_rpc_fire_and_forget(
                                    "settings",
                                    "config.set",
                                    json!({ "key": "/settings/viewMode", "value": next_vm.as_str() }),
                                );
                            }
                            cx.notify();
                        }))
                    },
                )),
            )
            // 极淡 1px 竖分隔线：将视图模式与外观/语言全局快捷胶囊拉开舒适节奏
            .child(
                div()
                    .w(px(1.0))
                    .h(px(14.0))
                    .mx(px(3.0))
                    .flex_shrink_0()
                    .bg(pal.divider),
            )
            // 2. 多语言微晶触发胶囊（1:1 复刻 WebView2 TitleBar：图标 + 完整母语名 + 下拉旋转箭头）
            .child(
                titlebar_clickable(
                    h_dir()
                        .id("top-lang-trigger")
                        .h(px(BTN_H_COMPACT))
                        .px(px(9.0))
                        .flex_shrink_0()
                        .rounded(px(R_CONTROL))
                        .gap(px(5.5))
                        .items_center()
                        .cursor_pointer()
                        .border_1()
                        .when(lang_open, |el| {
                            el.bg(pal.nav_active_bg)
                                .border_color(pal.border_strong)
                                .shadow(pill_shadows(pal.dark))
                                .text_color(pal.text_primary)
                        })
                        .when(!lang_open, |el| {
                            el.bg(gpui_kit::transparent_black())
                                .border_color(gpui_kit::transparent_black())
                                .text_color(pal.text_secondary)
                                .hover(move |s| {
                                    s.bg(pal.wash)
                                        .border_color(pal.border_hairline)
                                        .text_color(pal.text_primary)
                                })
                        })
                        .tooltip(move |w, cx| Tooltip::new(lang_trigger_tip.clone()).build(w, cx)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let next = if this.active_topbar_popover == Some(TopBarPopover::Lang) {
                        None
                    } else {
                        Some(TopBarPopover::Lang)
                    };
                    this.active_topbar_popover = next;
                    if next.is_some() && is_ipc_connected() {
                        this.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
                    }
                    cx.notify();
                }))
                .child(
                    lucide_svg("globe", 13.0).text_color(if lang_open {
                        pal.accent_text
                    } else {
                        pal.text_muted
                    }),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .child(lang_pill_label),
                )
                .when(lang_has_custom_dot, |el| {
                    el.child(
                        div()
                            .size(px(6.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(pal.accent),
                    )
                })
                .child(
                    lucide_svg(if lang_open { "chevron-up" } else { "chevron-down" }, 11.5)
                        .text_color(if lang_open { pal.accent_text } else { pal.text_muted }),
                ),
            )
            // 3. 外观与材质微晶触发胶囊（图标 + 强调色宝石预览圆点 + 模式标签 + 下拉旋转箭头）
            .child(
                titlebar_clickable(
                    h_dir()
                        .id("top-theme-trigger")
                        .h(px(BTN_H_COMPACT))
                        .px(px(9.0))
                        .flex_shrink_0()
                        .rounded(px(R_CONTROL))
                        .gap(px(5.5))
                        .items_center()
                        .cursor_pointer()
                        .border_1()
                        .when(theme_open, |el| {
                            el.bg(pal.nav_active_bg)
                                .border_color(pal.border_strong)
                                .shadow(pill_shadows(pal.dark))
                                .text_color(pal.text_primary)
                        })
                        .when(!theme_open, |el| {
                            el.bg(gpui_kit::transparent_black())
                                .border_color(gpui_kit::transparent_black())
                                .text_color(pal.text_secondary)
                                .hover(move |s| {
                                    s.bg(pal.wash)
                                        .border_color(pal.border_hairline)
                                        .text_color(pal.text_primary)
                                })
                        })
                        .tooltip(move |w, cx| Tooltip::new(theme_trigger_tip.clone()).build(w, cx)),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_topbar_popover =
                        if this.active_topbar_popover == Some(TopBarPopover::Theme) {
                            None
                        } else {
                            Some(TopBarPopover::Theme)
                        };
                    cx.notify();
                }))
                .child(
                    lucide_svg(theme_icon, 13.0).text_color(if theme_open {
                        pal.accent_text
                    } else {
                        pal.text_muted
                    }),
                )
                // 强调色宝石预览小圆点（1:1 对标 WebView2 TitleBar.tsx:488 + Per-Monitor ICC 校准）
                .child(
                    div()
                        .size(px(8.0))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(accent_dot_color)
                        .border_1()
                        .border_color(if pal.dark {
                            hex_alpha(0xFFFFFF, 0x3A)
                        } else {
                            hex_alpha(0x000000, 0x16)
                        }),
                )
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .child(theme_pill_label),
                )
                .child(
                    lucide_svg(if theme_open { "chevron-up" } else { "chevron-down" }, 11.5)
                        .text_color(if theme_open { pal.accent_text } else { pal.text_muted }),
                ),
            )
    }

    /// 应用语言切换、即时刷新进程级 i18n/RTL/字族栈并同步持久化至主进程配置
    fn select_topbar_language(
        &mut self,
        next_lang: String,
        display_name: String,
        window: &mut gpui_kit::Window,
        cx: &mut Context<Self>,
    ) {
        self.active_topbar_popover = None;
        self.lang = next_lang.clone();
        let custom_id = extract_custom_pack_id(&next_lang).map(str::to_string);
        let rtl_override = custom_id.as_deref().and_then(|cid| {
            self.custom_lang_packs
                .iter()
                .find(|p| p.get("id").and_then(Value::as_str) == Some(cid))
                .and_then(|p| p.get("dir").and_then(Value::as_str))
                .map(|d| d.eq_ignore_ascii_case("rtl"))
        });
        let clear_overrides = if custom_id.is_none() {
            Some(HashMap::new())
        } else {
            None
        };
        i18n::set_locale_state(
            &next_lang,
            None,
            rtl_override,
            custom_id.as_deref(),
            clear_overrides,
        );
        sync_theme_font_for_current_locale(cx);
        self.refresh_localized_placeholders(window, cx);

        let dom = self.domains.entry("general".to_string()).or_insert_with(|| json!({}));
        write_dotted_value(dom, "language", json!(next_lang));
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "general.updateSettings",
                json!({ "language": next_lang }),
            );
        }
        let shown_name = if next_lang == "auto" {
            i18n::t_or_str("general.languageAuto", "跟随系统语言", "Follow System")
        } else {
            display_name
        };
        let tmpl = i18n::t_or_str(
            "",
            "界面语言已切换：{{lang}}",
            "Interface language switched to: {{lang}}",
        );
        let msg = tools3000_settings_model::i18n::format_interpolated(
            &tmpl,
            &[("lang", shown_name.as_str())],
            is_rtl(),
        );
        self.toast_text = Some((msg, false));
        cx.notify();
    }

    /// 渲染顶栏下拉弹出层（100% 实体不透明浮卡 + 点击外部透明关闭遮罩）
    pub(super) fn render_topbar_popover_overlay(
        &self,
        pal: GpuiPalette,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let kind = self.active_topbar_popover?;
        let tok = solid_popover_tokens(pal);

        let card_el: gpui_kit::AnyElement = match kind {
            TopBarPopover::Lang => {
                self.render_language_popover_card(pal, &tok, viewport_w, viewport_h, cx)
            }
            TopBarPopover::Theme => {
                self.render_theme_material_popover_card(pal, &tok, viewport_w, viewport_h, cx)
            }
        };

        // 透明全屏外点关闭遮罩：加 .occlude() 物理阻断鼠标悬停穿透底层卡片触发误高亮或 Tooltip；浮卡阻止点击冒泡
        Some(
            div()
                .id("topbar-popover-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.active_topbar_popover = None;
                        cx.notify();
                    }),
                )
                .child(card_el)
                .into_any_element(),
        )
    }

    /// 浮卡 A：多语言 2x8 全部 16 语种精密网格 + 跟随系统 + 自定义扩展包分组
    fn render_language_popover_card(
        &self,
        pal: GpuiPalette,
        tok: &SolidPopoverTokens,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let cur_pref = canonical_lang_pref(&self.lang);
        let is_auto = cur_pref == "auto";

        let mut official_overrides: HashMap<String, String> = HashMap::new();
        let mut extension_packs: Vec<(String, String, bool)> = Vec::new();
        for pack in &self.custom_lang_packs {
            let pid = pack.get("id").and_then(Value::as_str).unwrap_or("").trim();
            if pid.is_empty() {
                continue;
            }
            let is_override = pack
                .get("isOfficialOverride")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if is_override {
                let tag = pack
                    .get("officialTag")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(pid);
                official_overrides.insert(tag.to_string(), pid.to_string());
            } else {
                let display = pack
                    .get("nativeName")
                    .or_else(|| pack.get("name"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(pid)
                    .to_string();
                let is_rtl = pack.get("dir").and_then(Value::as_str) == Some("rtl");
                extension_packs.push((pid.to_string(), display, is_rtl));
            }
        }

        let rtl = is_rtl();
        let card_w = (viewport_w - 28.0).clamp(300.0, 404.0);
        // 按 LTR/RTL 逻辑侧对齐语言触发胶囊，并自动夹紧防左/右越界
        let edge_offset =
            compute_topbar_popover_right_offset(viewport_w, card_w, if rtl { 118.0 } else { 224.0 });
        let tile_hover = tok.tile_hover;
        let badge_bg = tok.badge_bg;

        let mut lang_rows = v_flex().w_full().gap(px(3.0));
        for pair in SUPPORTED_LANGUAGES.chunks(2) {
            let mut row = h_dir().w_full().gap(px(4.0));
            for opt in pair {
                let selected = !is_auto && cur_pref.eq_ignore_ascii_case(opt.code);
                let has_override = official_overrides.contains_key(opt.code);
                let code_s = opt.code.to_string();
                let name_s = opt.native_name.to_string();

                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("lang-opt-{}", opt.code)))
                        .flex_1()
                        .min_w_0()
                        .h(px(32.0))
                        .px(px(8.0))
                        .rounded(px(R_CONTROL))
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .cursor_pointer()
                        .when(selected, |el| {
                            el.bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                        })
                        .when(!selected, |el| {
                            el.bg(gpui_kit::transparent_black())
                                .border_1()
                                .border_color(gpui_kit::transparent_black())
                                .hover(move |s| s.bg(tile_hover))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.select_topbar_language(code_s.clone(), name_s.clone(), window, cx);
                        }))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .items_center()
                                .gap(px(7.5))
                                .child(
                                    div()
                                        .w(px(26.0))
                                        .h(px(18.0))
                                        .flex_shrink_0()
                                        .rounded(px(4.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if selected { pal.accent } else { badge_bg })
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(if selected {
                                            Hsla::from(rgb(0xFFFFFF))
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(ltr_isolate(opt.badge)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_start_dir()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if selected {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(opt.native_name),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .items_center()
                                .gap(px(4.0))
                                .when(has_override, |el| {
                                    el.child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(pal.accent_soft)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .whitespace_nowrap()
                                            .text_color(pal.accent_text)
                                            .child(i18n::t_or("", "定制", "Custom")),
                                    )
                                })
                                .when(selected, |el| {
                                    el.child(lucide_svg("check", 13.0).text_color(pal.accent_text))
                                }),
                        ),
                );
            }
            lang_rows = lang_rows.child(row);
        }

        let max_card_h = (viewport_h - TITLEBAR_H - 18.0).max(240.0);
        let scroll_max_h = (max_card_h - 2.0).max(200.0);
        let auto_lang_label = i18n::t_or("general.languageAuto", "跟随系统语言", "Follow System");
        let mut inner = v_flex()
            .w_full()
            .max_h(px(scroll_max_h))
            .overflow_y_scrollbar()
            .p(px(8.0))
            .gap(px(6.0))
            // 顶部通栏：跟随系统语言
            .child(
                h_dir()
                    .id("lang-opt-auto")
                    .w_full()
                    .h(px(33.0))
                    .px(px(10.0))
                    .rounded(px(R_CONTROL))
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .when(is_auto, |el| {
                        el.bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                    })
                    .when(!is_auto, |el| {
                        el.bg(gpui_kit::transparent_black())
                            .border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |s| s.bg(tile_hover))
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.select_topbar_language(
                            "auto".to_string(),
                            i18n::t_or_str("general.languageAuto", "跟随系统语言", "Follow System"),
                            window,
                            cx,
                        );
                    }))
                    .child(
                        h_dir()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                lucide_svg("monitor", 14.0).text_color(if is_auto {
                                    pal.accent_text
                                } else {
                                    pal.text_muted
                                }),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(if is_auto {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_auto {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    })
                                    .child(auto_lang_label),
                            ),
                    )
                    .when(is_auto, |el| {
                        el.child(lucide_svg("check", 13.5).text_color(pal.accent_text))
                    }),
            )
            .child(div().w_full().h(px(1.0)).bg(tok.divider))
            .child(lang_rows);

        if !extension_packs.is_empty() {
            let mut ext_rows = v_flex().w_full().gap(px(3.0));
            for pair in extension_packs.chunks(2) {
                let mut row = h_dir().w_full().gap(px(4.0));
                for (pid, display, is_pack_rtl) in pair {
                    let pref_key = format!("custom:{pid}");
                    let selected = !is_auto && cur_pref == pref_key;
                    let badge = custom_pack_badge(pid);
                    let display_c = display.clone();
                    let pref_c = pref_key.clone();
                    row = row.child(
                        h_dir()
                            .id(SharedString::from(format!("lang-ext-{pid}")))
                            .flex_1()
                            .min_w_0()
                            .h(px(32.0))
                            .px(px(8.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .when(selected, |el| {
                                el.bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                            })
                            .when(!selected, |el| {
                                el.bg(gpui_kit::transparent_black())
                                    .border_1()
                                    .border_color(gpui_kit::transparent_black())
                                    .hover(move |s| s.bg(tile_hover))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_topbar_language(
                                    pref_c.clone(),
                                    display_c.clone(),
                                    window,
                                    cx,
                                );
                            }))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .items_center()
                                    .gap(px(7.5))
                                    .child(
                                        div()
                                            .w(px(26.0))
                                            .h(px(18.0))
                                            .flex_shrink_0()
                                            .rounded(px(4.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(if selected { pal.accent } else { pal.accent_soft })
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(if selected {
                                                Hsla::from(rgb(0xFFFFFF))
                                            } else {
                                                pal.accent_text
                                            })
                                            .child(ltr_isolate(&badge)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if selected {
                                                pal.accent_text
                                            } else {
                                                pal.text_primary
                                            })
                                            .child(display.clone()),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .px(px(5.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(tok.badge_bg)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .whitespace_nowrap()
                                            .text_color(pal.text_muted)
                                            .child(if *is_pack_rtl {
                                                i18n::t_or("", "自定义 · RTL", "Custom · RTL")
                                            } else {
                                                i18n::t_or("", "自定义", "Custom")
                                            }),
                                    )
                                    .when(selected, |el| {
                                        el.child(lucide_svg("check", 13.0).text_color(pal.accent_text))
                                    }),
                            ),
                    );
                }
                if pair.len() == 1 {
                    row = row.child(div().flex_1());
                }
                ext_rows = ext_rows.child(row);
            }
            inner = inner
                .child(div().w_full().h(px(1.0)).bg(tok.divider))
                .child(
                    div()
                        .w_full()
                        .px(px(6.0))
                        .text_start_dir()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(i18n::t_or("", "自定义语言包", "Custom Language Packs")),
                )
                .child(ext_rows);
        }

        // 外层绝对定位外壳与内层 overflow_y_scrollbar 严格物理分层，并按 LTR/RTL 逻辑侧停靠
        div()
            .id("topbar-lang-popover-card")
            .absolute()
            .top(px(TITLEBAR_H + 5.0))
            .when(!rtl, |d| d.right(px(edge_offset)))
            .when(rtl, |d| d.left(px(edge_offset)))
            .w(px(card_w))
            .max_h(px(max_card_h))
            .rounded(px(12.0))
            .bg(tok.bg)
            .border_1()
            .border_color(tok.border)
            .shadow(floating_shadows(pal.dark))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(inner)
            .into_any_element()
    }

    /// 浮卡 B：「外观与材质」三合一世界级浮卡（深浅模式三段凹槽 + 5 档表面材质 + 2x3 现代宝石强调色）
    fn render_theme_material_popover_card(
        &self,
        pal: GpuiPalette,
        tok: &SolidPopoverTokens,
        viewport_w: f32,
        viewport_h: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let rtl = is_rtl();
        let card_w = (viewport_w - 28.0).clamp(310.0, 364.0);
        // 按 LTR/RTL 逻辑侧对齐「外观与材质」触发胶囊，自动防左/右越界
        let edge_offset =
            compute_topbar_popover_right_offset(viewport_w, card_w, if rtl { 18.0 } else { 114.0 });
        let cap = probe_backdrop_capabilities();
        let canonical_accent = normalize_accent_id(&self.accent);
        let tile_bg = tok.tile_bg;
        let tile_hover = tok.tile_hover;

        // 区块 1：深浅模式三段凹槽切换（1:1 对标 WebView2 TitleBar.tsx:504-532）
        let modes: [(&str, &str, SharedString); 3] = [
            ("light", "sun", i18n::t_or("general.themeLight", "浅色", "Light")),
            ("dark", "moon", i18n::t_or("general.themeDark", "深色", "Dark")),
            ("system", "monitor", i18n::t_or("general.themeSystem", "跟随系统", "System")),
        ];
        let mode_bar = h_dir()
            .w_full()
            .p(px(3.0))
            .gap(px(3.0))
            .rounded(px(9.0))
            .bg(tok.well_bg)
            .border_1()
            .border_color(tok.divider)
            .children(modes.into_iter().map(|(mode_id, icon_name, label)| {
                let active = self.theme_mode == mode_id;
                let mode_s = mode_id.to_string();
                let active_bg = if pal.dark {
                    Hsla::from(rgb(0x2B3140))
                } else {
                    Hsla::from(rgb(0xFFFFFF))
                };
                h_dir()
                    .id(SharedString::from(format!("pop-theme-mode-{mode_id}")))
                    .flex_1()
                    .min_w_0()
                    .h(px(30.0))
                    .px(px(6.0))
                    .rounded(px(6.5))
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .cursor_pointer()
                    .when(active, |el| {
                        el.bg(active_bg)
                            .border_1()
                            .border_color(tok.border)
                            .shadow(pill_shadows(pal.dark))
                    })
                    .when(!active, |el| {
                        el.border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |s| s.bg(tile_hover))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.theme_mode = mode_s.clone();
                        let next_dark = match mode_s.as_str() {
                            "dark" => true,
                            "light" => false,
                            _ => detect_system_dark_mode(),
                        };
                        let dom = this.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                        write_dotted_value(dom, "theme", json!(mode_s));
                        this.set_appearance(next_dark, this.accent.clone(), window, cx);
                        if is_ipc_connected() {
                            call_rpc_fire_and_forget(
                                "settings",
                                "general.updateSettings",
                                json!({ "theme": mode_s }),
                            );
                        }
                    }))
                    .child(
                        lucide_svg(icon_name, 13.0).text_color(if active {
                            pal.accent_text
                        } else {
                            pal.text_muted
                        }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            })
                            .child(label),
                    )
            }));

        // 区块 2：5 档表面材质微缩光学卡片（上排 3 档硬件透明材质，下排 2 档实体纸面材质）
        let render_mat_tile = |spec: &crate::theme_bridge::MaterialSpec, cx: &mut Context<Self>| {
            let active = self.surface_material == spec.material;
            let target_mat = spec.material;
            let mat_id = spec.id.to_string();
            let base_desc = localized_material_desc(spec.material);
            let tip = if spec.requires_win11_dwm && !cap.supports_win11_backdrop {
                let tmpl = i18n::t_or_str(
                    "",
                    "{{desc}}（当前系统自动柔和回退为纯净瓷纸）",
                    "{{desc}} (Gracefully falls back to Solid Ceramic on this OS)",
                );
                tools3000_settings_model::i18n::format_interpolated(
                    &tmpl,
                    &[("desc", base_desc.as_str())],
                    rtl,
                )
            } else {
                base_desc
            };

            v_flex()
                .id(SharedString::from(format!("pop-mat-{}", spec.id)))
                .flex_1()
                .min_w_0()
                .p(px(6.0))
                .gap(px(5.0))
                .rounded(px(R_CARD - 2.0))
                .cursor_pointer()
                .bg(if active { pal.accent_soft } else { tile_bg })
                .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                .when(!active, |el| {
                    el.border_1()
                        .border_color(tok.divider)
                        .hover(move |s| s.bg(tile_hover).border_color(tok.border))
                })
                .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let dom = this.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                    write_dotted_value(dom, "surfaceMaterial", json!(mat_id));
                    this.set_surface_material(target_mat, window, cx);
                    if is_ipc_connected() {
                        call_rpc_fire_and_forget(
                            "settings",
                            "general.updateSettings",
                            json!({ "surfaceMaterial": mat_id }),
                        );
                    }
                }))
                .child(render_mini_material_swatch(spec.material, pal))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_start_dir()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_primary
                                })
                                .child(localized_material_label(spec.material)),
                        )
                        .when(active, |el| {
                            el.child(lucide_svg("check", 11.5).text_color(pal.accent_text))
                        }),
                )
        };

        let mat_row_top = h_dir()
            .w_full()
            .gap(px(6.0))
            .child(render_mat_tile(&MATERIAL_PRESETS[0], cx))
            .child(render_mat_tile(&MATERIAL_PRESETS[1], cx))
            .child(render_mat_tile(&MATERIAL_PRESETS[2], cx));
        let mat_row_bottom = h_dir()
            .w_full()
            .gap(px(6.0))
            .child(render_mat_tile(&MATERIAL_PRESETS[3], cx))
            .child(render_mat_tile(&MATERIAL_PRESETS[4], cx));

        // 区块 3：2x3 现代宝石强调色网格（1:1 复刻 WebView2 TitleBar.tsx:540-562）
        let mut accent_rows = v_flex().w_full().gap(px(6.0));
        for pair in ACCENT_PRESETS.chunks(2) {
            let mut row = h_dir().w_full().gap(px(6.0));
            for spec in pair {
                let selected = canonical_accent == spec.id;
                let aid_s = spec.id.to_string();
                let dot_color = crate::theme_bridge::calibrated_rgb(spec.swatch_hex);

                row = row.child(
                    h_dir()
                        .id(SharedString::from(format!("pop-accent-{}", spec.id)))
                        .flex_1()
                        .min_w_0()
                        .h(px(33.0))
                        .px(px(10.0))
                        .gap(px(8.0))
                        .rounded(px(R_CONTROL))
                        .items_center()
                        .cursor_pointer()
                        .when(selected, |el| {
                            el.bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                        })
                        .when(!selected, |el| {
                            el.bg(tile_bg)
                                .border_1()
                                .border_color(tok.divider)
                                .hover(move |s| s.bg(tile_hover).border_color(tok.border))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let dom = this.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                            write_dotted_value(dom, "accentColor", json!(aid_s));
                            this.set_appearance(this.dark, aid_s.clone(), window, cx);
                            if is_ipc_connected() {
                                call_rpc_fire_and_forget(
                                    "settings",
                                    "general.updateSettings",
                                    json!({ "accentColor": aid_s }),
                                );
                            }
                        }))
                        .child(
                            div()
                                .size(px(15.0))
                                .flex_shrink_0()
                                .rounded(px(99.0))
                                .bg(dot_color)
                                .shadow(pill_shadows(pal.dark))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |el| {
                                    el.child(lucide_svg("check", 10.5).text_color(Hsla::from(rgb(0xFFFFFF))))
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_start_dir()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected {
                                    pal.accent_text
                                } else {
                                    pal.text_primary
                                })
                                .child(localized_accent_label(spec.id, spec.label_zh)),
                        ),
                );
            }
            accent_rows = accent_rows.child(row);
        }

        let dwm_badge_text = if cap.supports_win11_backdrop {
            i18n::t_or("", "Win11 硬件材质", "Win11 Backdrop")
        } else {
            i18n::t_or("", "自动柔和回退", "Soft Fallback")
        };

        let max_card_h = (viewport_h - TITLEBAR_H - 18.0).max(240.0);
        let scroll_max_h = (max_card_h - 2.0).max(200.0);
        // 外层绝对定位外壳与内层 overflow_y_scrollbar 严格物理分层，并按 LTR/RTL 逻辑侧停靠
        div()
            .id("topbar-theme-popover-card")
            .absolute()
            .top(px(TITLEBAR_H + 5.0))
            .when(!rtl, |d| d.right(px(edge_offset)))
            .when(rtl, |d| d.left(px(edge_offset)))
            .w(px(card_w))
            .max_h(px(max_card_h))
            .rounded(px(12.0))
            .bg(tok.bg)
            .border_1()
            .border_color(tok.border)
            .shadow(floating_shadows(pal.dark))
            .overflow_hidden()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                v_flex()
                    .w_full()
                    .max_h(px(scroll_max_h))
                    .overflow_y_scrollbar()
                    .p(px(14.0))
                    .gap(px(11.0))
                    // 浮卡标题栏
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.5))
                            .child(lucide_svg("palette", 14.5).text_color(pal.accent_text))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or("", "外观与材质", "Appearance & Material")),
                            ),
                    )
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(2.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(tok.well_bg)
                            .border_1()
                            .border_color(tok.divider)
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(pal.text_muted)
                            .child(dwm_badge_text),
                    ),
            )
            // 区块 1：明暗三段切换
            .child(mode_bar)
            .child(div().w_full().h(px(1.0)).bg(tok.divider))
            // 区块 2：表面材质 5 档快捷选择
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or("", "表面材质", "Surface Material")),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .text_color(pal.accent_text)
                                    .child(localized_material_label(self.surface_material)),
                            ),
                    )
                    .child(mat_row_top)
                    .child(mat_row_bottom),
            )
            .child(div().w_full().h(px(1.0)).bg(tok.divider))
            // 区块 3：6 款现代宝石主题强调色
            .child(
                v_flex()
                    .w_full()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("general.accentColor", "主题强调色", "Accent Color")),
                    )
                    .child(accent_rows),
            ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topbar_popover_right_offset_stays_anchored_without_overflowing_left_edge() {
        assert!((compute_topbar_popover_right_offset(1120.0, 364.0, 114.0) - 114.0).abs() < 1e-4);
        assert!((compute_topbar_popover_right_offset(1120.0, 404.0, 224.0) - 224.0).abs() < 1e-4);
        // 窄窗下自动收缩右偏移，确保左侧留出至少 14px 边距绝不裁切
        let narrow_r = compute_topbar_popover_right_offset(460.0, 364.0, 224.0);
        assert!(460.0 - 364.0 - narrow_r >= 13.99);
    }

    #[test]
    fn supported_languages_cover_exact_16_official_locales_with_native_names() {
        assert_eq!(SUPPORTED_LANGUAGES.len(), 16);
        assert_eq!(SUPPORTED_LANGUAGES[0].code, "zh-CN");
        assert_eq!(SUPPORTED_LANGUAGES[0].native_name, "简体中文");
        assert_eq!(SUPPORTED_LANGUAGES[15].code, "ar-SA");
        assert_eq!(SUPPORTED_LANGUAGES[15].badge, "AR");
    }

    #[test]
    fn resolve_language_pill_info_handles_auto_official_override_and_custom_extension() {
        let packs = vec![
            json!({
                "id": "zh-CN-refined",
                "isOfficialOverride": true,
                "officialTag": "zh-CN",
                "nativeName": "简体中文（定制）"
            }),
            json!({
                "id": "th-TH",
                "isOfficialOverride": false,
                "nativeName": "ไทย"
            }),
        ];

        let (lbl_auto, is_auto, has_dot_auto) = resolve_language_pill_info("auto", &packs);
        assert_eq!(lbl_auto, "简体中文");
        assert!(is_auto);
        assert!(has_dot_auto);

        let (lbl_en, is_auto_en, has_dot_en) = resolve_language_pill_info("en-US", &packs);
        assert_eq!(lbl_en, "English");
        assert!(!is_auto_en);
        assert!(!has_dot_en);

        let (lbl_ext, is_auto_ext, has_dot_ext) = resolve_language_pill_info("custom:th-TH", &packs);
        assert_eq!(lbl_ext, "ไทย");
        assert!(!is_auto_ext);
        assert!(has_dot_ext);
    }
}
