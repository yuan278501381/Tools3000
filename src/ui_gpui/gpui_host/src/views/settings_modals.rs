// ─────────────────────────────────────────────────────────────────────────────
// settings_modals.rs — 6 大全局内嵌原生模态窗
//   1. WhatsNewModal      — 全量结构化双语更新日志、行内 Markdown AST 富文本、时间轴与社区致谢
//   2. FeedbackModal      — 4 态反馈、Textarea 多行复现步骤、剪贴板截图、脱敏预览与双轨提交结果
//   3. OnboardingModal    — 5 步全景向导、实时热键矩阵、场景三联展厅、外观即时预览与实战秘籍
//   4. ConfirmModal       — 通用危险/普通二次确认弹窗
//   5. WindowPickerModal  — 原生屏幕准星抓窗、运行中窗口扫描与 22 款常用软件预设拾取器
//   6. HotkeyExclusion    — 单条全局热键按应用自动避让管理器
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, img, point, px, rgb, AnyElement, Bounds, BoxShadow, ClipboardItem, Context,
    Div, ExternalPaths, FontWeight, HighlightStyle, Hsla, Image, ImageFormat, ImageSource,
    InteractiveElement as _, IntoElement, KeyDownEvent, ObjectFit, ParentElement as _,
    PathBuilder, Pixels, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, StyledText, Window,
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
    std_button, ActiveModal, SettingsAppView,
};
use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{
    self, h_dir, icon_arrow_back, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt,
};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    detect_system_dark_mode, find_accent_spec, hex_alpha, normalize_accent_id,
    resolved_mono_font_family, set_current_surface_material, GpuiPalette,
    ACCENT_PRESETS, MATERIAL_PRESETS,
};
use crate::ui_primitives::{
    app_icon_badge, cache_process_icon_uri, card_shadows, decode_or_get_cached_app_icon,
    elevated_card, floating_shadows, get_cached_process_icon, physical_keycap,
    physical_syntax_keycap, pill_shadows, removable_entity_chip_with_icon, segmented_item,
    segmented_track, status_pill, t3k_btn_icon, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP,
    R_CONTROL, R_OVERLAY,
};

const GITHUB_RELEASES_URL: &str = "https://github.com/yuan278501381/Tools3000/releases";
const GITHUB_ISSUES_URL: &str = "https://github.com/yuan278501381/Tools3000/issues";
const FEEDBACK_MAX_IMAGES: usize = 5;
const FEEDBACK_MAX_IMAGE_BYTES: usize = 6 * 1024 * 1024;
const FB_SCREENSHOTS_JSON_KEY: &str = "fb_screenshots_json";
const FEEDBACK_THUMB_CACHE_MAX: usize = 16;
const FB_SUBMIT_CHANNEL_KEY: &str = "fb_submit_channel";
const FB_CHANNEL_GITHUB: &str = "github";
const FB_CHANNEL_RELAY: &str = "relay";
const FB_AUTO_OPENED_URL_KEY: &str = "fb_auto_opened_url";
const FB_ISSUE_OPENED_KEY: &str = "fb_issue_opened";

/// 校验并解析反馈标题：标题与详细说明至少填写一项；标题留空时自动取详细说明前 36 字作为标题
fn resolve_feedback_submission_title(raw_title: &str, desc: &str) -> Result<String, &'static str> {
    let title = raw_title.trim();
    let desc = desc.trim();
    if title.is_empty() && desc.is_empty() {
        return Err("feedback.validation.titleOrDescRequired");
    }
    if title.is_empty() {
        Ok(desc.chars().take(36).collect())
    } else {
        Ok(title.to_string())
    }
}

/// 问题反馈提交双通道枚举（默认 GitHub Issue 双向沟通，可选免登录加密网关一键直提）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackSubmitChannel {
    Github,
    Relay,
}

impl FeedbackSubmitChannel {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Github => FB_CHANNEL_GITHUB,
            Self::Relay => FB_CHANNEL_RELAY,
        }
    }
}

/// 反馈表单提交路径规划（由提交通道 + 是否附带日志/截图纯函数决定，驱动步骤条与主按钮诚实文案）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackFlowPlan {
    /// GitHub 通道且含日志或截图：2 步（脱敏打包并复制 → 前往 GitHub 粘贴提交）
    GithubTwoStep,
    /// GitHub 通道且无日志无截图：1 步直达（自动预填并拉起浏览器）
    GithubSingleDirect,
    /// 免登录一键直提：1 步闭环（本地脱敏并经官方网关自动代建公开 Issue）
    RelaySingleStep,
}

impl FeedbackFlowPlan {
    #[cfg(test)]
    const fn total_steps(self) -> u8 {
        match self {
            Self::GithubTwoStep => 2,
            Self::GithubSingleDirect | Self::RelaySingleStep => 1,
        }
    }
}

/// 顶部动态进度条状态机（覆盖表单态、第 2 步待粘贴态、单步直达态与免登录直提完成态）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FeedbackStepperMode {
    TwoStep { step1_done: bool },
    SingleDirect { completed: bool },
    SingleRelay { completed: bool },
}

fn normalize_feedback_channel(raw: Option<&str>) -> FeedbackSubmitChannel {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some(FB_CHANNEL_RELAY) => FeedbackSubmitChannel::Relay,
        _ => FeedbackSubmitChannel::Github,
    }
}

fn resolve_feedback_flow_plan(
    channel: FeedbackSubmitChannel,
    include_logs: bool,
    screenshots_count: usize,
) -> FeedbackFlowPlan {
    match channel {
        FeedbackSubmitChannel::Relay => FeedbackFlowPlan::RelaySingleStep,
        FeedbackSubmitChannel::Github => {
            if include_logs || screenshots_count > 0 {
                FeedbackFlowPlan::GithubTwoStep
            } else {
                FeedbackFlowPlan::GithubSingleDirect
            }
        }
    }
}

fn resolve_feedback_stepper_mode(
    plan: FeedbackFlowPlan,
    result: Option<&Value>,
) -> FeedbackStepperMode {
    if let Some(res) = result {
        let mode = res
            .get("mode")
            .and_then(Value::as_str)
            .unwrap_or("fallback_local");
        match mode {
            "relay_submitted" => FeedbackStepperMode::SingleRelay { completed: true },
            "github_direct" => FeedbackStepperMode::SingleDirect { completed: true },
            _ => FeedbackStepperMode::TwoStep { step1_done: true },
        }
    } else {
        match plan {
            FeedbackFlowPlan::GithubTwoStep => FeedbackStepperMode::TwoStep { step1_done: false },
            FeedbackFlowPlan::GithubSingleDirect => {
                FeedbackStepperMode::SingleDirect { completed: false }
            }
            FeedbackFlowPlan::RelaySingleStep => {
                FeedbackStepperMode::SingleRelay { completed: false }
            }
        }
    }
}

/// 紧凑 3D PBT 实体键帽（与全局键帽令牌 100% 同源，专用于 `[Ctrl] + [V]` 动作指引行）
fn pbt_keycap(label: &str, pal: GpuiPalette) -> Div {
    let top_highlight = if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.11)
    } else {
        hsla(0.0, 0.0, 1.0, 0.96)
    };
    let contact_shadow = hsla(0.0, 0.0, 0.0, if pal.dark { 0.42 } else { 0.08 });
    div()
        .h(px(23.0))
        .min_w(px(26.0))
        .px(px(7.5))
        .pb(px(1.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0))
        .bg(pal.keycap_face_bg)
        .border_t_1()
        .border_l_1()
        .border_r_1()
        .border_b(px(2.0))
        .border_color(pal.keycap_border)
        .shadow(vec![
            BoxShadow {
                color: top_highlight,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: true,
            },
            BoxShadow {
                color: pal.keycap_wall_bottom,
                offset: point(px(0.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            },
            BoxShadow {
                color: contact_shadow,
                offset: point(px(0.0), px(1.5)),
                blur_radius: px(2.0),
                spread_radius: px(0.0),
                inset: false,
            },
        ])
        .child(
            div()
                .text_size(px(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.keycap_text)
                .whitespace_nowrap()
                .child(ltr_isolate(label)),
        )
}

/// 反馈弹窗顶部动态步骤指示器（2 步精准 Stepper / 单步直达条 / 免登录 1 步直提条）
fn render_feedback_stepper(mode: FeedbackStepperMode, pal: GpuiPalette) -> AnyElement {
    let white = Hsla::from(rgb(0xFFFFFF));
    match mode {
        FeedbackStepperMode::TwoStep { step1_done } => {
            let step1_circle = div()
                .size(px(20.0))
                .rounded(px(99.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(if step1_done { pal.success } else { pal.accent })
                .child(if step1_done {
                    lucide_svg("check", 12.0)
                        .text_color(white)
                        .into_any_element()
                } else {
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(white)
                        .child("1")
                        .into_any_element()
                });

            let step2_circle = div()
                .size(px(20.0))
                .rounded(px(99.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(if step1_done {
                    pal.accent
                } else {
                    pal.control_track
                })
                .when(!step1_done, |d| {
                    d.border_1().border_color(pal.border_subtle)
                })
                .child(
                    div()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if step1_done { white } else { pal.text_muted })
                        .child("2"),
                );

            let line_color = if step1_done {
                hex_alpha(0x16A34A, if pal.dark { 0xA8 } else { 0x8A })
            } else {
                pal.border_subtle
            };

            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(if step1_done {
                    hex_alpha(0x16A34A, if pal.dark { 0x48 } else { 0x30 })
                } else {
                    pal.border_hairline
                })
                .items_center()
                .gap(px(8.0))
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.5))
                        .child(step1_circle)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if step1_done {
                                    pal.success
                                } else {
                                    pal.text_primary
                                })
                                .child(i18n::t_or(
                                    "",
                                    "填写问题与脱敏打包",
                                    "Fill & Sanitize Bundle",
                                )),
                        ),
                )
                .child(
                    h_dir()
                        .flex_1()
                        .min_w(px(16.0))
                        .items_center()
                        .gap(px(3.0))
                        .child(
                            div()
                                .flex_1()
                                .h(px(2.0))
                                .rounded(px(99.0))
                                .bg(line_color),
                        )
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.0).text_color(if step1_done {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            }),
                        ),
                )
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(6.5))
                        .child(step2_circle)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(if step1_done {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if step1_done {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                })
                                .child(i18n::t_or(
                                    "",
                                    "前往 GitHub 粘贴提交",
                                    "Paste & Submit on GitHub",
                                )),
                        ),
                )
                .into_any_element()
        }
        FeedbackStepperMode::SingleDirect { completed } => {
            let bg = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x12 })
            } else {
                pal.accent_soft
            };
            let border = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x54 } else { 0x38 })
            } else {
                pal.accent_border
            };
            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(bg)
                .border_1()
                .border_color(border)
                .items_center()
                .gap(px(7.5))
                .child(
                    div()
                        .size(px(19.0))
                        .rounded(px(99.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if completed { pal.success } else { pal.accent })
                        .child(if completed {
                            lucide_svg("check", 11.5)
                                .text_color(white)
                                .into_any_element()
                        } else {
                            div()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(white)
                                .child("1")
                                .into_any_element()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if completed {
                            pal.success
                        } else {
                            pal.text_primary
                        })
                        .child(if completed {
                            i18n::t_or(
                                "",
                                "单步直达 · 已在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                                "1-Step Direct · Opened prefilled GitHub Issue in browser — just click Submit",
                            )
                        } else {
                            i18n::t_or(
                                "",
                                "单步直达 · 表单内容将自动预填进 GitHub Issue，打开即可提交",
                                "1-Step Direct · Form content auto-prefills a GitHub Issue ready to submit",
                            )
                        }),
                )
                .into_any_element()
        }
        FeedbackStepperMode::SingleRelay { completed } => {
            let bg = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x12 })
            } else {
                pal.accent_soft
            };
            let border = if completed {
                hex_alpha(0x16A34A, if pal.dark { 0x54 } else { 0x38 })
            } else {
                pal.accent_border
            };
            h_dir()
                .flex_shrink_0()
                .w_full()
                .min_w_0()
                .px(px(11.0))
                .py(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(bg)
                .border_1()
                .border_color(border)
                .items_center()
                .gap(px(7.5))
                .child(
                    div()
                        .size(px(19.0))
                        .rounded(px(99.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(if completed { pal.success } else { pal.accent })
                        .child(
                            lucide_svg(if completed { "check" } else { "zap" }, 11.5)
                                .text_color(white),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(px(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if completed {
                            pal.success
                        } else {
                            pal.text_primary
                        })
                        .child(if completed {
                            i18n::t_or(
                                "",
                                "1 步直提已完成 · 已通过官方加密网关自动创建公开 Issue",
                                "1-Step Instant Submit Completed · Public issue created via official encrypted relay",
                            )
                        } else {
                            i18n::t_or(
                                "",
                                "1 步直提 · 自动本地脱敏并经官方网关代建公开 Issue，无需登录与手动粘贴",
                                "1-Step Instant Submit · Local redaction & auto-created public issue via official relay — no login or manual paste",
                            )
                        }),
                )
                .into_any_element()
        }
    }
}

/// 单条问题反馈多图附件契约（序列化为 `[{"name":"...","size":123,"dataUri":"data:image/..."}]`）
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FeedbackScreenshotItem {
    name: String,
    size: u64,
    data_uri: String,
}

/// 反馈弹窗缩略图有界解码缓存（与全局软件图标缓存物理隔离，关窗即释放，每帧 0 重复 Base64 解码）
fn feedback_thumb_cache() -> &'static Mutex<HashMap<u64, Option<Arc<Image>>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Option<Arc<Image>>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn clear_feedback_thumb_cache() {
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        guard.clear();
    }
}

fn decode_feedback_data_uri_image_cached(uri: &str) -> Option<Arc<Image>> {
    let trimmed = uri.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    trimmed.hash(&mut hasher);
    let key = hasher.finish();
    if let Ok(guard) = feedback_thumb_cache().lock() {
        if let Some(hit) = guard.get(&key) {
            return hit.clone();
        }
    }
    let decoded = decode_feedback_data_uri_image(trimmed);
    if let Ok(mut guard) = feedback_thumb_cache().lock() {
        if guard.len() >= FEEDBACK_THUMB_CACHE_MAX {
            guard.clear();
        }
        guard.insert(key, decoded.clone());
    }
    decoded
}

/// 读取多图反馈附件列表（优先读取 `fb_screenshots_json`，自动向下兼容旧单图 `fb_screenshot_uri`）
fn load_feedback_screenshots(ui_strings: &HashMap<String, String>) -> Vec<FeedbackScreenshotItem> {
    if let Some(raw_json) = ui_strings
        .get(FB_SCREENSHOTS_JSON_KEY)
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        if let Ok(parsed) = serde_json::from_str::<Vec<FeedbackScreenshotItem>>(raw_json) {
            return parsed
                .into_iter()
                .filter(|item| !item.data_uri.trim().is_empty())
                .take(FEEDBACK_MAX_IMAGES)
                .collect();
        }
    }
    // 向下兼容旧版单图状态键
    if let Some(legacy_uri) = ui_strings
        .get("fb_screenshot_uri")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let name = ui_strings
            .get("fb_screenshot_name")
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("clipboard-screenshot.png")
            .to_string();
        let size = ui_strings
            .get("fb_screenshot_size")
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        return vec![FeedbackScreenshotItem {
            name,
            size,
            data_uri: legacy_uri.to_string(),
        }];
    }
    Vec::new()
}

/// 持久化多图附件到 `fb_screenshots_json`，并同步维护首图兼容键
fn save_feedback_screenshots(
    ui_strings: &mut HashMap<String, String>,
    items: &[FeedbackScreenshotItem],
) {
    if items.is_empty() {
        ui_strings.remove(FB_SCREENSHOTS_JSON_KEY);
        ui_strings.remove("fb_screenshot_uri");
        ui_strings.remove("fb_screenshot_name");
        ui_strings.remove("fb_screenshot_size");
        return;
    }
    let bounded: Vec<&FeedbackScreenshotItem> = items.iter().take(FEEDBACK_MAX_IMAGES).collect();
    if let Ok(serialized) = serde_json::to_string(&bounded) {
        ui_strings.insert(FB_SCREENSHOTS_JSON_KEY.into(), serialized);
    }
    if let Some(first) = bounded.first() {
        ui_strings.insert("fb_screenshot_uri".into(), first.data_uri.clone());
        ui_strings.insert("fb_screenshot_name".into(), first.name.clone());
        ui_strings.insert("fb_screenshot_size".into(), first.size.to_string());
    }
}

/// 为重复粘贴/追加的同名附件生成清晰递增序号（如 `clipboard-screenshot-2.png`）
fn make_unique_attachment_name(existing: &[FeedbackScreenshotItem], raw_name: &str) -> String {
    let base = raw_name.trim();
    let candidate = if base.is_empty() {
        "clipboard-screenshot.png"
    } else {
        base
    };
    if !existing
        .iter()
        .any(|it| it.name.eq_ignore_ascii_case(candidate))
    {
        return candidate.to_string();
    }
    let (stem, ext) = match candidate.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() => (s, Some(e)),
        _ => (candidate, None),
    };
    for idx in 2..=99 {
        let next = match ext {
            Some(e) => format!("{stem}-{idx}.{e}"),
            None => format!("{stem}-{idx}"),
        };
        if !existing.iter().any(|it| it.name.eq_ignore_ascii_case(&next)) {
            return next;
        }
    }
    candidate.to_string()
}

/// 向多图列表追加单张截图（严格执行 5 张上限并返回 `(当前总张数, 最终文件名)`）
fn append_feedback_screenshot(
    items: &mut Vec<FeedbackScreenshotItem>,
    raw_name: &str,
    size: u64,
    data_uri: String,
) -> Result<(usize, String), &'static str> {
    if items.len() >= FEEDBACK_MAX_IMAGES {
        return Err("limit_reached");
    }
    let uri = data_uri.trim().to_string();
    if uri.is_empty() {
        return Err("empty");
    }
    let final_name = make_unique_attachment_name(items, raw_name);
    items.push(FeedbackScreenshotItem {
        name: final_name.clone(),
        size,
        data_uri: uri,
    });
    Ok((items.len(), final_name))
}

/// 构造 `feedback.submit` / `feedback.preview` 请求双轨截图载荷（新 `screenshots` 数组 + 兼容首图 `screenshotDataUri`）
fn build_feedback_screenshots_payload(items: &[FeedbackScreenshotItem]) -> (Vec<Value>, String) {
    let arr: Vec<Value> = items
        .iter()
        .take(FEEDBACK_MAX_IMAGES)
        .map(|it| {
            json!({
                "name": it.name,
                "fileName": it.name,
                "size": it.size,
                "byteSize": it.size,
                "dataUri": it.data_uri,
            })
        })
        .collect();
    let first_uri = items
        .first()
        .map(|it| it.data_uri.clone())
        .unwrap_or_default();
    (arr, first_uri)
}

/// 无额外第三方依赖的轻量标准 Base64 编码器（专供本地拖放反馈截图封装 Data URI）
fn encode_base64_standard(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 0x3F) as usize] as char } else { '=' });
    }
    out
}

/// 轻量 Base64 解码器（用于在反馈附件区直出原生 GPUI 缩略图预览）
fn decode_base64_standard(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.is_empty() || clean.len() % 4 != 0 {
        return None;
    }
    let val = |b: u8| -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Some(out)
}

/// 将反馈截图 Data URI 实时解析为 GPUI Image 缩略图对象（供附件区高保真预览）
fn decode_feedback_data_uri_image(uri: &str) -> Option<Arc<Image>> {
    let (header, b64) = uri.split_once(";base64,")?;
    let fmt = if header.contains("png") {
        ImageFormat::Png
    } else if header.contains("jpeg") || header.contains("jpg") {
        ImageFormat::Jpeg
    } else if header.contains("webp") {
        ImageFormat::Webp
    } else if header.contains("bmp") {
        ImageFormat::Bmp
    } else if header.contains("gif") {
        ImageFormat::Gif
    } else {
        ImageFormat::Png
    };
    let bytes = decode_base64_standard(b64)?;
    if bytes.is_empty() || bytes.len() > FEEDBACK_MAX_IMAGE_BYTES {
        return None;
    }
    Some(Arc::new(Image::from_bytes(fmt, bytes)))
}

/// 从本地路径读取图片并编码为 Data URI（<= 6 MB 安全边界）
fn load_local_image_as_data_uri(path: &Path) -> Result<(String, String, u64), String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => {
            return Err(i18n::t_or_str(
                "",
                "仅支持 PNG / JPG / WebP / BMP / GIF 格式的图片文件",
                "Only PNG, JPG, WebP, BMP, and GIF image files are supported",
            ))
        }
    };
    let bytes = std::fs::read(path).map_err(|_| {
        i18n::t_or_str(
            "",
            "无法读取该图片文件，请检查路径权限",
            "Failed to read the image file; please check path permissions",
        )
    })?;
    if bytes.is_empty() {
        return Err(i18n::t_or_str("", "图片文件为空，无法附加", "Image file is empty and cannot be attached"));
    }
    if bytes.len() > FEEDBACK_MAX_IMAGE_BYTES {
        return Err(i18n::t_or_str(
            "",
            "所选图片超过 6 MB 上限，请压缩或裁剪后再附加",
            "Selected image exceeds the 6 MB limit; please compress or crop it first",
        ));
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("attachment.png")
        .to_string();
    let sz = bytes.len() as u64;
    let uri = format!("data:{mime};base64,{}", encode_base64_standard(&bytes));
    Ok((uri, name, sz))
}

/// 使用 GPUI 原生 Canvas 分层绘制柔和顶部径向氛围微光（100% 联动深浅双主题与 6 款强调色）
fn onboarding_top_ambient_glow(pal: GpuiPalette) -> AnyElement {
    let accent = pal.accent;
    let is_dark = pal.dark;
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let cx = x0 + w * 0.5;
            let cy = y0 - h * 0.14;

            // 28 层同心椭圆柔光叠加近似 Gaussian 径向渐隐，消除可见阶梯环，零位图开销
            const LAYERS: usize = 28;
            const SEGMENTS: usize = 64;
            let per_layer_alpha = if is_dark { 0.0072 } else { 0.0044 };
            for layer in 0..LAYERS {
                let t = layer as f32 / (LAYERS - 1) as f32;
                let frac = 1.0 - t * 0.84;
                let rx = w * 0.58 * frac;
                let ry = h * 1.08 * frac;
                let mut pb = PathBuilder::fill();
                for s in 0..=SEGMENTS {
                    let theta = (s as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
                    let px_x = cx + rx * theta.cos();
                    let px_y = cy + ry * theta.sin();
                    let pt = point(px(px_x), px(px_y));
                    if s == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, hsla(accent.h, accent.s, accent.l, per_layer_alpha));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(px(210.0))
    .into_any_element()
}

/// 欢迎页克制低饱和彩色语义图标令牌（自动适配浅深双主题对比度）
fn onboarding_chromatic(light_hex: u32, dark_hex: u32, pal: GpuiPalette) -> (Hsla, Hsla) {
    let hex = if pal.dark { dark_hex } else { light_hex };
    (
        Hsla::from(rgb(hex)),
        hex_alpha(hex, if pal.dark { 0x26 } else { 0x16 }),
    )
}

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

/// 标准化单条更新日志 Section 的分类键
fn normalize_changelog_cat(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "feature" | "feat" | "added" => "feature",
        "fix" | "bugfix" | "fixed" => "fix",
        _ => "improvement",
    }
}

/// 判定某更新 Section 是否命中关键词
fn changelog_section_matches(sec: &ReleaseSection, q_lower: &str) -> bool {
    if q_lower.is_empty() {
        return true;
    }
    if strip_markdown_inline(&sec.title).to_ascii_lowercase().contains(q_lower) {
        return true;
    }
    if let Some(attr) = &sec.attribution {
        if attr.label.to_ascii_lowercase().contains(q_lower) {
            return true;
        }
        if let Some(num) = attr.issue_number {
            if format!("#{num}").contains(q_lower) || num.to_string().contains(q_lower) {
                return true;
            }
        }
    }
    sec.items
        .iter()
        .any(|it| strip_markdown_inline(it).to_ascii_lowercase().contains(q_lower))
}

/// 分类语义色彩令牌（低饱和精准配色，兼容浅深双主题）
fn changelog_cat_visual(cat: &str, pal: GpuiPalette) -> (&'static str, &'static str, &'static str, Hsla, Hsla) {
    match cat {
        "feature" => {
            let hex = if pal.dark { 0x60A5FA } else { 0x2563EB };
            ("新功能", "New", "sparkles", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
        "fix" => {
            let hex = if pal.dark { 0xFBBF24 } else { 0xD97706 };
            ("问题修复", "Fix", "wrench", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
        _ => {
            let hex = if pal.dark { 0x34D399 } else { 0x15803D };
            ("优化改进", "Improved", "sliders-horizontal", Hsla::from(rgb(hex)), hex_alpha(hex, if pal.dark { 0x24 } else { 0x16 }))
        }
    }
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

impl SettingsAppView {
    pub(super) fn render_active_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.active_modal.clone()?;
        let is_whats_new = matches!(modal, ActiveModal::WhatsNew);
        let is_feedback = matches!(modal, ActiveModal::Feedback);
        let is_onboarding = matches!(modal, ActiveModal::Onboarding { .. });
        let is_hk_excl = matches!(modal, ActiveModal::HotkeyExclusion { .. });
        let return_hk_excl_on_dismiss: Option<String> = match &modal {
            ActiveModal::WindowPicker { target_tag, .. } => {
                target_tag.strip_prefix("hotkey_excl:").map(String::from)
            }
            _ => None,
        };

        let (max_w_px, max_h_px, body) = match modal {
            ActiveModal::Onboarding { step } => (
                860.0_f32,
                608.0_f32,
                self.render_onboarding_modal(step, pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::Feedback => (
                680.0_f32,
                680.0_f32,
                self.render_feedback_modal(pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::WhatsNew => (
                860.0_f32,
                670.0_f32,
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
                460.0_f32,
                420.0_f32,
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
                                    .text_size(px(crate::typography::TYPE_TITLE))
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
                            .text_size(px(crate::typography::TYPE_BODY))
                            .line_height(px(20.0))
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
                700.0_f32,
                650.0_f32,
                self.render_window_picker_modal(target_tag, title, pal, window, cx)
                    .into_any_element(),
            ),
            ActiveModal::HotkeyExclusion { hotkey_name } => (
                620.0_f32,
                640.0_f32,
                self.render_hotkey_exclusion_modal(hotkey_name, pal, window, cx)
                    .into_any_element(),
            ),
        };

        let vp_h: f32 = window.viewport_size().height.into();
        let effective_max_h = max_h_px.min((vp_h - 40.0).max(320.0));
        let fixed_shell_h = is_whats_new || is_feedback || is_hk_excl;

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
                .on_click(cx.listener(move |this, _, _, cx| {
                    if is_whats_new && is_ipc_connected() {
                        call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                    }
                    if is_feedback {
                        this.clear_feedback_heavy_cache();
                    }
                    if let Some(hk_name) = return_hk_excl_on_dismiss.clone() {
                        this.cancel_native_screen_window_pick(cx);
                        this.active_modal = Some(ActiveModal::HotkeyExclusion { hotkey_name: hk_name });
                    } else {
                        this.active_modal = None;
                    }
                    cx.notify();
                }))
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
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(body),
                )
                .into_any_element(),
        )
    }

    /// 关闭反馈弹窗时立即释放大 Base64 截图、解码缩略图与诊断预览缓存，杜绝隐式常驻内存滞留
    pub(super) fn clear_feedback_heavy_cache(&mut self) {
        self.ui_strings.remove(FB_SCREENSHOTS_JSON_KEY);
        self.ui_strings.remove("fb_screenshot_uri");
        self.ui_strings.remove("fb_screenshot_name");
        self.ui_strings.remove("fb_screenshot_size");
        self.ui_strings.remove("fb_error");
        self.ui_values.remove("fb_preview");
        self.ui_flags.remove("fb_preview_open");
        self.ui_flags.remove("fb_preview_loading");
        self.ui_flags.remove("fb_preview_full");
        self.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
        self.ui_flags.remove(FB_ISSUE_OPENED_KEY);
        self.domains.remove("__fb_clip_img");
        self.domains.remove("__fb_pick_imgs");
        self.domains.remove("__fb_preview_res");
        clear_feedback_thumb_cache();
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 1. WhatsNewModal — 全量双语结构化更新日志（0 截断、真富文本 AST、社区致谢）
    // ═════════════════════════════════════════════════════════════════════════
    fn render_inline_markdown_flow(
        &self,
        raw: &str,
        base_color: Hsla,
        text_size_px: f32,
        id_prefix: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let spans = parse_inline_markdown(raw);
        let mut full_text = String::with_capacity(raw.len());
        let mut highlights: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
        let mut links: Vec<(String, String)> = Vec::new();

        for span in spans {
            match span {
                InlineSpan::Text(t) => {
                    full_text.push_str(&t);
                }
                InlineSpan::Bold(b) => {
                    let start = full_text.len();
                    full_text.push_str(&b);
                    let end = full_text.len();
                    if end > start {
                        highlights.push((
                            start..end,
                            HighlightStyle {
                                color: Some(pal.text_primary),
                                font_weight: Some(FontWeight::SEMIBOLD),
                                ..Default::default()
                            },
                        ));
                    }
                }
                InlineSpan::Code(c) => {
                    let start = full_text.len();
                    full_text.push(' ');
                    full_text.push_str(&c);
                    full_text.push(' ');
                    let end = full_text.len();
                    highlights.push((
                        start..end,
                        HighlightStyle {
                            color: Some(pal.accent_text),
                            background_color: Some(pal.kbd_bg),
                            font_weight: Some(FontWeight::MEDIUM),
                            ..Default::default()
                        },
                    ));
                }
                InlineSpan::Link { label, url } => {
                    let start = full_text.len();
                    full_text.push_str(&label);
                    let end = full_text.len();
                    if end > start {
                        highlights.push((
                            start..end,
                            HighlightStyle {
                                color: Some(pal.accent_text),
                                font_weight: Some(FontWeight::MEDIUM),
                                ..Default::default()
                            },
                        ));
                    }
                    links.push((label, url));
                }
            }
        }

        let styled = if highlights.is_empty() {
            StyledText::new(full_text)
        } else {
            StyledText::new(full_text).with_highlights(highlights)
        };

        let text_block = div()
            .w_full()
            .min_w_0()
            .text_start_dir()
            .text_size(px(text_size_px))
            .line_height(px((text_size_px * 1.50).max(18.5)))
            .text_color(base_color)
            .child(styled);

        if links.is_empty() {
            return text_block.into_any_element();
        }

        let mut link_row = h_dir().flex_wrap().gap(px(6.0)).items_center();
        for (idx, (label, url)) in links.into_iter().enumerate() {
            let open_url = url.clone();
            let link_id = SharedString::from(format!("{id_prefix}-lnk-{idx}"));
            link_row = link_row.child(
                h_dir()
                    .id(link_id)
                    .px(px(7.0))
                    .py(px(1.5))
                    .rounded(px(R_CHIP))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .gap(px(3.5))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.accent_text)
                    .hover(move |s| s.opacity(0.84))
                    .tooltip(move |w, cx| Tooltip::new(url.clone()).build(w, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.invoke_host_action(
                            "system.openUrl",
                            json!({ "url": open_url }),
                            i18n::t_or_str("", "已在默认浏览器中打开链接", "Link opened in default browser"),
                            cx,
                        );
                    }))
                    .child(label)
                    .child(lucide_svg("external-link", 11.0).text_color(pal.accent_text)),
            );
        }

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(4.0))
            .child(text_block)
            .child(link_row)
            .into_any_element()
    }

    fn render_whats_new_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let log = structured_changelog();
        let all_releases = &log.releases;

        // 更新日志正文语言偏好：支持右上角手动切 中文/EN，默认按当前规范语种（仅 zh/zh-TW 默认中文，其余 14 语种默认英文）
        let is_zh = match self.ui_strings.get("wn_lang").map(String::as_str) {
            Some("zh") => true,
            Some("en") => false,
            _ => {
                let loc = i18n::locale_code();
                loc == "zh" || loc == "zh-TW"
            }
        };
        let rtl = is_rtl();
        let cat_filter = self
            .ui_strings
            .get("wn_cat")
            .cloned()
            .unwrap_or_else(|| "all".to_string());
        let compact_mode = self
            .ui_strings
            .get("wn_density")
            .map(|s| s == "compact")
            .unwrap_or(false);
        let expand_all_override = self.ui_strings.get("wn_expand_all").cloned().unwrap_or_default();
        let visible_limit = self
            .ui_strings
            .get("wn_limit")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(10)
            .max(10);
        let focused_ver = self.ui_strings.get("wn_focus_ver").cloned().unwrap_or_default();

        // 搜索输入
        let wn_search_ph = i18n::t_or_str(
            "",
            "搜索版本号、功能名称、快捷键或修复关键词...",
            "Search version, feature, shortcut or fix...",
        );
        let search_inp = self.get_or_create_input(
            "wn-search-input",
            &wn_search_ph,
            window,
            cx,
        );
        let raw_query = search_inp.read(cx).value().to_string();
        let q_lower = raw_query.trim().to_ascii_lowercase();
        let has_query = !q_lower.is_empty();

        // 升级迁移横幅数据（兼容多种字段名）
        let prev_tag = self
            .changelog_state
            .get("prevTag")
            .or_else(|| self.changelog_state.get("previousTag"))
            .or_else(|| self.changelog_state.get("previousVersion"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let latest_tag = self
            .changelog_state
            .get("latestTag")
            .or_else(|| self.changelog_state.get("currentVersion"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| all_releases.first().map(|r| r.tag.clone()).unwrap_or_default());
        let missed_count = self
            .changelog_state
            .get("missedCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let show_upgrade_banner = !prev_tag.is_empty() && !latest_tag.is_empty() && (missed_count > 0 || prev_tag != latest_tag);

        // 全局实时分面计数（响应关键词动态更新）
        let mut cnt_feat = 0usize;
        let mut cnt_impr = 0usize;
        let mut cnt_fix = 0usize;
        for rel in all_releases {
            let blk = rel.locale_block(is_zh);
            let ver_hit = !has_query
                || rel.tag.to_ascii_lowercase().contains(&q_lower)
                || rel.version.to_ascii_lowercase().contains(&q_lower)
                || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower);
            for sec in &blk.sections {
                if !has_query || ver_hit || changelog_section_matches(sec, &q_lower) {
                    match normalize_changelog_cat(&sec.category) {
                        "feature" => cnt_feat += 1,
                        "fix" => cnt_fix += 1,
                        _ => cnt_impr += 1,
                    }
                }
            }
        }
        let cnt_total = cnt_feat + cnt_impr + cnt_fix;

        // 筛选匹配版本
        let filtered: Vec<&StructuredRelease> = all_releases
            .iter()
            .filter(|rel| {
                let blk = rel.locale_block(is_zh);
                let ver_hit = has_query
                    && (rel.tag.to_ascii_lowercase().contains(&q_lower)
                        || rel.version.to_ascii_lowercase().contains(&q_lower)
                        || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower));
                let any_sec = blk.sections.iter().any(|sec| {
                    let cat_ok = cat_filter == "all" || normalize_changelog_cat(&sec.category) == cat_filter;
                    if !cat_ok {
                        return false;
                    }
                    !has_query || ver_hit || changelog_section_matches(sec, &q_lower)
                });
                any_sec || (cat_filter == "all" && ver_hit)
            })
            .collect();

        let displayed_count = if has_query {
            filtered.len()
        } else {
            filtered.len().min(visible_limit)
        };
        let remaining_count = filtered.len().saturating_sub(displayed_count);
        let displayed: Vec<&StructuredRelease> = filtered.iter().copied().take(displayed_count).collect();

        let is_rel_expanded = |rel: &StructuredRelease, idx: usize| -> bool {
            if has_query {
                return true;
            }
            if !focused_ver.is_empty() && focused_ver == rel.version {
                return true;
            }
            if let Some(&over) = self.ui_flags.get(&format!("wn_rel:{}", rel.version)) {
                return over;
            }
            match expand_all_override.as_str() {
                "expanded" => true,
                "collapsed" => false,
                _ => idx == 0,
            }
        };

        let all_expanded = !displayed.is_empty()
            && displayed
                .iter()
                .enumerate()
                .all(|(i, r)| is_rel_expanded(r, i));

        let show_on_update = self
            .domains
            .get("general")
            .and_then(|g| g.get("showChangelogOnUpdate"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 预先构建版本卡片元素（渲染富文本需要 &Context）
        let mut release_cards: Vec<AnyElement> = Vec::with_capacity(displayed.len());
        for (idx, rel) in displayed.iter().enumerate() {
            // 若用户点击时间轴聚焦某版，且该版就在显示列表中，则标出高亮边框
            let is_focused = !focused_ver.is_empty() && focused_ver == rel.version;
            let expanded = is_rel_expanded(rel, idx);
            let blk = rel.locale_block(is_zh);
            let is_latest = all_releases.first().map(|r| r.version == rel.version).unwrap_or(idx == 0);
            let ver_key = rel.version.clone();
            let ver_key_copy = rel.version.clone();
            let tag_open = rel.tag.clone();
            let plain_export = rel.to_plain_text(is_zh);

            // 筛选当前版本可见 sections
            let ver_hit = has_query
                && (rel.tag.to_ascii_lowercase().contains(&q_lower)
                    || rel.version.to_ascii_lowercase().contains(&q_lower)
                    || strip_markdown_inline(&blk.summary).to_ascii_lowercase().contains(&q_lower));
            let visible_sections: Vec<&ReleaseSection> = blk
                .sections
                .iter()
                .filter(|sec| {
                    let cat_ok = cat_filter == "all" || normalize_changelog_cat(&sec.category) == cat_filter;
                    cat_ok && (!has_query || ver_hit || changelog_section_matches(sec, &q_lower))
                })
                .collect();

            // 计算该版 3 类数量
            let (mut rc_f, mut rc_i, mut rc_x) = (blk.counts.feature, blk.counts.improvement, blk.counts.fix);
            if rc_f + rc_i + rc_x == 0 {
                for s in &blk.sections {
                    match normalize_changelog_cat(&s.category) {
                        "feature" => rc_f += 1,
                        "fix" => rc_x += 1,
                        _ => rc_i += 1,
                    }
                }
            }

            let kind_badge: Option<(SharedString, Hsla, Hsla)> = match rel.kind.as_str() {
                "major" => Some((
                    i18n::t_or("", "重大版本 Major", "Major"),
                    pal.accent_text,
                    pal.accent_soft,
                )),
                "minor" => Some((
                    i18n::t_or("", "功能版本 Minor", "Minor"),
                    Hsla::from(rgb(if pal.dark { 0x34D399 } else { 0x15803D })),
                    hex_alpha(0x16A34A, if pal.dark { 0x24 } else { 0x14 }),
                )),
                _ => None,
            };

            let mut sec_els: Vec<AnyElement> = Vec::new();
            if expanded {
                if !blk.summary.trim().is_empty() {
                    let sum_el = self.render_inline_markdown_flow(
                        blk.summary.trim(),
                        pal.text_secondary,
                        12.5,
                        &format!("wn-sum-{idx}"),
                        pal,
                        cx,
                    );
                    sec_els.push(
                        div()
                            .px(px(12.0))
                            .py(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(sum_el)
                            .into_any_element(),
                    );
                }

                for (s_idx, sec) in visible_sections.iter().enumerate() {
                    let cat_key = normalize_changelog_cat(&sec.category);
                    let (cat_zh, cat_en, cat_icon, cat_fg, cat_bg) = changelog_cat_visual(cat_key, pal);
                    let title_el = self.render_inline_markdown_flow(
                        &sec.title,
                        pal.text_primary,
                        13.0,
                        &format!("wn-st-{idx}-{s_idx}"),
                        pal,
                        cx,
                    );

                    let mut bullet_els: Vec<AnyElement> = Vec::new();
                    if !compact_mode {
                        for (b_idx, item) in sec.items.iter().enumerate() {
                            let item_el = self.render_inline_markdown_flow(
                                item,
                                pal.text_secondary,
                                12.3,
                                &format!("wn-it-{idx}-{s_idx}-{b_idx}"),
                                pal,
                                cx,
                            );
                            bullet_els.push(
                                h_dir()
                                    .items_start()
                                    .gap(px(8.0))
                                    .when(rtl, |el| el.pr(px(4.0)))
                                    .when(!rtl, |el| el.pl(px(4.0)))
                                    .child(
                                        div()
                                            .mt(px(7.0))
                                            .size(px(4.5))
                                            .rounded(px(99.0))
                                            .flex_shrink_0()
                                            .bg(cat_fg),
                                    )
                                    .child(div().flex_1().min_w_0().child(item_el))
                                    .into_any_element(),
                            );
                        }
                    }

                    let attr_el = sec.attribution.as_ref().and_then(|attr| {
                        if attr.label.trim().is_empty() {
                            return None;
                        }
                        let issue_num = attr.issue_number;
                        let lbl = attr.label.clone();
                        let chip_id = SharedString::from(format!("wn-attr-{idx}-{s_idx}"));
                        let el = h_dir()
                            .id(chip_id)
                            .px(px(8.0))
                            .py(px(2.0))
                            .rounded(px(99.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(px(4.0))
                            .items_center()
                            .when(issue_num.is_some(), |c| {
                                let num = issue_num.unwrap();
                                let url = format!("{GITHUB_ISSUES_URL}/{num}");
                                let num_s = num.to_string();
                                let tip_s = fmt_bilingual(
                                    "打开 GitHub Issue #{{num}}",
                                    "Open GitHub Issue #{{num}}",
                                    &[("num", &num_s)],
                                );
                                let opened_s = fmt_bilingual(
                                    "已在浏览器打开 GitHub Issue #{{num}}",
                                    "Opened GitHub Issue #{{num}} in browser",
                                    &[("num", &num_s)],
                                );
                                c.cursor_pointer()
                                    .hover(move |s| s.opacity(0.84))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_s.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": url }),
                                            opened_s.clone(),
                                            cx,
                                        );
                                    }))
                            })
                            .child(lucide_svg("star", 11.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .child(lbl),
                            )
                            .when(issue_num.is_some(), |c| {
                                c.child(lucide_svg("external-link", 10.5).text_color(pal.accent_text))
                            });
                        Some(el.into_any_element())
                    });

                    sec_els.push(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(11.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.paper_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(7.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_start()
                                            .gap(px(7.0))
                                            .child(
                                                h_dir()
                                                    .mt(px(1.5))
                                                    .px(px(7.0))
                                                    .py(px(1.5))
                                                    .rounded(px(R_CHIP))
                                                    .bg(cat_bg)
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .child(lucide_svg(cat_icon, 11.5).text_color(cat_fg))
                                                    .child(
                                                        div()
                                                            .whitespace_nowrap()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(cat_fg)
                                                            .child(i18n::t_or("", cat_zh, cat_en)),
                                                    ),
                                            )
                                            .child(div().flex_1().min_w_0().child(title_el)),
                                    )
                                    .when_some(attr_el, |col, chip| {
                                        col.child(h_dir().w_full().items_center().child(chip))
                                    }),
                            )
                            .when(!bullet_els.is_empty(), |col| {
                                col.child(v_flex().w_full().min_w_0().gap(px(4.5)).children(bullet_els))
                            })
                            .into_any_element(),
                    );
                }
            }

            let card = v_flex()
                .w_full()
                .min_w_0()
                .rounded(px(R_CARD))
                .bg(pal.surface_bg)
                .when(is_focused, |c| c.border(px(1.5)).border_color(pal.accent))
                .when(!is_focused, |c| c.border_1().border_color(pal.border_subtle))
                .overflow_hidden()
                .child(
                    h_dir()
                        .px(px(12.0))
                        .py(px(10.0))
                        .bg(if is_latest { pal.surface_elevated } else { pal.surface_bg })
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .id(SharedString::from(format!("wn-toggle-rel-{idx}")))
                                .flex_1()
                                .min_w(px(220.0))
                                .gap(px(7.0))
                                .items_center()
                                .flex_wrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let k = format!("wn_rel:{ver_key}");
                                    this.ui_flags.insert(k, !expanded);
                                    this.ui_strings.remove("wn_focus_ver");
                                    cx.notify();
                                }))
                                .child(
                                    lucide_svg(
                                        if expanded { "chevron-down" } else { icon_chevron_forward() },
                                        14.0,
                                    )
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(1.5))
                                        .rounded(px(R_CHIP))
                                        .bg(if is_latest { pal.accent_soft } else { pal.control_track })
                                        .border_1()
                                        .border_color(if is_latest {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_latest {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(ltr_isolate(&rel.tag)),
                                )
                                .when(is_latest, |r| {
                                    r.child(
                                        div()
                                            .px(px(6.5))
                                            .py(px(1.5))
                                            .rounded(px(99.0))
                                            .bg(pal.accent)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "最新", "Latest")),
                                    )
                                })
                                .when_some(kind_badge, |r, (klbl, kfg, kbg)| {
                                    r.child(
                                        div()
                                            .px(px(6.5))
                                            .py(px(1.5))
                                            .rounded(px(R_CHIP))
                                            .bg(kbg)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(kfg)
                                            .child(klbl),
                                    )
                                })
                                .when(!rel.date_day().is_empty(), |r| {
                                    r.child(
                                        h_dir()
                                            .gap(px(4.0))
                                            .items_center()
                                            .child(lucide_svg("calendar", 12.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(rel.date_day())),
                                            ),
                                    )
                                })
                                .when(rc_f > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("feature", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "+{{count}} 新",
                                                "+{{count}} New",
                                                &[("count", &rc_f.to_string())],
                                            )),
                                    )
                                })
                                .when(rc_i > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("improvement", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "{{count}} 优",
                                                "{{count}} Imp",
                                                &[("count", &rc_i.to_string())],
                                            )),
                                    )
                                })
                                .when(rc_x > 0, |r| {
                                    let (_, _, _, fg, bg) = changelog_cat_visual("fix", pal);
                                    r.child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(99.0))
                                            .bg(bg)
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child(fmt_bilingual(
                                                "{{count}} 修",
                                                "{{count}} Fix",
                                                &[("count", &rc_x.to_string())],
                                            )),
                                    )
                                }),
                        )
                        .child(
                            h_dir()
                                .gap(px(4.0))
                                .items_center()
                                .child(
                                    icon_button(
                                        SharedString::from(format!("wn-copy-{idx}")),
                                        "copy",
                                        i18n::t_or("", "复制本版纯文本日志", "Copy plain text release notes"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(plain_export.clone()));
                                        this.toast_text = Some((
                                            fmt_bilingual(
                                                "已复制 v{{ver}} 纯文本更新日志",
                                                "Copied plain text release notes for v{{ver}}",
                                                &[("ver", &ver_key_copy)],
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    icon_button(
                                        SharedString::from(format!("wn-gh-{idx}")),
                                        "external-link",
                                        i18n::t_or("", "在 GitHub 查看此版本", "View this release on GitHub"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let url = format!("{GITHUB_RELEASES_URL}/tag/{tag_open}");
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": url }),
                                            fmt_bilingual(
                                                "已打开 {{tag}} GitHub 发布页",
                                                "Opened GitHub release page for {{tag}}",
                                                &[("tag", &tag_open)],
                                            ),
                                            cx,
                                        );
                                    })),
                                ),
                        ),
                )
                .when(expanded && !sec_els.is_empty(), |card| {
                    card.child(
                        v_flex()
                            .p(px(12.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .gap(px(8.0))
                            .children(sec_els),
                    )
                })
                .into_any_element();

            release_cards.push(card);
        }

        // 左侧紧凑版本时间轴项
        let timeline_items: Vec<AnyElement> = displayed
            .iter()
            .enumerate()
            .map(|(idx, rel)| {
                let active = (!focused_ver.is_empty() && focused_ver == rel.version)
                    || (focused_ver.is_empty() && idx == 0);
                let v_click = rel.version.clone();
                let total_c = rel.locale_block(is_zh).sections.len();
                h_dir()
                    .id(SharedString::from(format!("wn-tl-{idx}")))
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(R_CONTROL))
                    .cursor_pointer()
                    .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
                    .when(active, |el| el.border_1().border_color(pal.accent_border))
                    .when(!active, |el| el.hover(move |s| s.bg(pal.wash)))
                    .items_center()
                    .justify_between()
                    .gap(px(4.0))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.ui_strings.insert("wn_focus_ver".into(), v_click.clone());
                        this.ui_flags.insert(format!("wn_rel:{v_click}"), true);
                        this.whats_new_scroll.scroll_to_item(idx);
                        cx.notify();
                    }))
                    .child(
                        v_flex()
                            .items_start_dir()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                    .text_color(if active { pal.accent_text } else { pal.text_primary })
                                    .child(ltr_isolate(&rel.tag)),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate(rel.date_day())),
                            ),
                    )
                    .child(
                        div()
                            .px(px(5.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(pal.control_track)
                            .text_size(px(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(ltr_isolate(&format!("{total_c}"))),
                    )
                    .into_any_element()
            })
            .collect();

        let prev_tag_disp = if prev_tag.starts_with('v') { prev_tag.clone() } else { format!("v{prev_tag}") };
        let latest_tag_disp = if latest_tag.starts_with('v') { latest_tag.clone() } else { format!("v{latest_tag}") };

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(18.0))
            .gap(px(12.0))
            // ── 头部：标题 + 中文/EN 切换 + 关闭 ──
            .child(
                h_dir()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 16.0).text_color(pal.accent_text)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        h_dir()
                                            .gap(px(8.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_TITLE))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "版本更新日志", "Release Notes")),
                                            )
                                            .when(!latest_tag_disp.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .px(px(7.0))
                                                        .py(px(1.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.control_track)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(ltr_isolate(&latest_tag_disp)),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(fmt_bilingual(
                                                "离线完整收录 {{releases}} 个双语正式发行版本（共 {{changes}} 条结构化变更 · 零截断）",
                                                "Bundled {{releases}} bilingual releases ({{changes}} structured changes · zero truncation)",
                                                &[
                                                    ("releases", &all_releases.len().to_string()),
                                                    ("changes", &cnt_total.to_string()),
                                                ],
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item("wn-lang-zh", "中文", is_zh, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_lang".into(), "zh".into());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        segmented_item("wn-lang-en", "EN", !is_zh, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_lang".into(), "en".into());
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                icon_button(
                                    "close-whatsnew",
                                    "x",
                                    i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                                    BTN_H_COMPACT,
                                )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                                        }
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            // ── 升级迁移横幅（若有跨版本升级上下文） ──
            .when(show_upgrade_banner, |col| {
                let span_cnt = missed_count.max(1);
                col.child(
                    h_dir()
                        .px(px(12.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("sparkles", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(fmt_bilingual(
                                            "已从 {{prev}} 升级至 {{latest}}（跨越 {{count}} 个版本更新）",
                                            "Upgraded from {{prev}} to {{latest}} (spanning {{count}} releases)",
                                            &[
                                                ("prev", &prev_tag_disp),
                                                ("latest", &latest_tag_disp),
                                                ("count", &span_cnt.to_string()),
                                            ],
                                        )),
                                ),
                        ),
                )
            })
            // ── 双层工具栏：搜索 + 密度 + 全展控 + 4 态分类胶囊 ──
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(220.0))
                                    .child(Input::new(&search_inp).cleanable(true)),
                            )
                            .child(
                                segmented_track(pal)
                                    .child(
                                        segmented_item("wn-dens-detail", i18n::t_or("", "详览", "Detailed"), !compact_mode, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_density".into(), "detailed".into());
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        segmented_item("wn-dens-compact", i18n::t_or("", "简览", "Compact"), compact_mode, 24.0, pal)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_strings.insert("wn_density".into(), "compact".into());
                                                cx.notify();
                                            })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "wn-expand-all-btn",
                                    if all_expanded {
                                        i18n::t_or("", "全部收起", "Collapse All")
                                    } else {
                                        i18n::t_or("", "全部展开", "Expand All")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon(if all_expanded { icon_chevron_forward() } else { "chevron-down" }))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ui_flags.retain(|k, _| !k.starts_with("wn_rel:"));
                                    this.ui_strings.remove("wn_focus_ver");
                                    this.ui_strings.insert(
                                        "wn_expand_all".into(),
                                        if all_expanded { "collapsed" } else { "expanded" }.into(),
                                    );
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .flex_wrap()
                                    .children(
                                        [
                                            ("all", fmt_bilingual("全部 ({{count}})", "All ({{count}})", &[("count", &cnt_total.to_string())])),
                                            ("feature", fmt_bilingual("新功能 ({{count}})", "Features ({{count}})", &[("count", &cnt_feat.to_string())])),
                                            ("improvement", fmt_bilingual("优化改进 ({{count}})", "Improvements ({{count}})", &[("count", &cnt_impr.to_string())])),
                                            ("fix", fmt_bilingual("问题修复 ({{count}})", "Fixes ({{count}})", &[("count", &cnt_fix.to_string())])),
                                        ]
                                        .into_iter()
                                        .map(|(cid, lbl)| {
                                            let active = cat_filter == cid;
                                            let next_c = cid.to_string();
                                            selectable_chip(
                                                SharedString::from(format!("wn-cat-{cid}")),
                                                lbl,
                                                active,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let cur = this.ui_strings.get("wn_cat").map(String::as_str).unwrap_or("all");
                                                let target = if cur == next_c && next_c != "all" {
                                                    "all".to_string()
                                                } else {
                                                    next_c.clone()
                                                };
                                                this.ui_strings.insert("wn_cat".into(), target);
                                                cx.notify();
                                            }))
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(fmt_bilingual(
                                        "当前展示 {{shown}} / {{total}} 版",
                                        "Showing {{shown}} of {{total}} releases",
                                        &[
                                            ("shown", &displayed.len().to_string()),
                                            ("total", &filtered.len().to_string()),
                                        ],
                                    )),
                            ),
                    ),
            )
            // ── 主体区：左侧紧凑时间轴 + 右侧结构化版本卡片流（响应式 flex_1 绝不在矮屏裁切底部栏）──
            .child(
                div()
                    .flex()
                    .flex_row_dir()
                    .items_stretch()
                    .w_full()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .gap(px(10.0))
                    .overflow_hidden()
                    .when(!timeline_items.is_empty(), |row| {
                        row.child(
                            div()
                                .id("wn-timeline-scroll")
                                .w(px(148.0))
                                .flex_shrink_0()
                                .h_full()
                                .min_h_0()
                                .rounded(px(R_CARD))
                                .bg(pal.paper_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .overflow_y_scrollbar()
                                .child(
                                    v_flex()
                                        .w_full()
                                        .p(px(6.0))
                                        .gap(px(3.0))
                                        .children(timeline_items),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("wn-releases-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .min_h_0()
                            .track_scroll(&self.whats_new_scroll)
                            .overflow_y_scrollbar()
                            .child(if release_cards.is_empty() {
                                v_flex()
                                    .w_full()
                                    .py(px(48.0))
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or("", "未找到匹配的版本或条目", "No matching releases found")),
                                    )
                                    .child(
                                        std_button("wn-reset-flt", i18n::t_or("", "重置筛选条件", "Reset Filters"), BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("rotate-ccw"))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings.insert("wn_cat".into(), "all".into());
                                                search_inp.update(cx, |s, cx| s.set_value("", window, cx));
                                                cx.notify();
                                            })),
                                    )
                                    .into_any_element()
                            } else {
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .when(rtl, |col| col.pl(px(10.0)))
                                    .when(!rtl, |col| col.pr(px(10.0)))
                                    .gap(px(10.0))
                                    .children(release_cards)
                                    .when(remaining_count > 0, |col| {
                                        let next_lim = visible_limit + 10;
                                        col.child(
                                            std_button(
                                                "wn-load-more",
                                                fmt_bilingual(
                                                    "加载更多历史版本（还剩 {{count}} 个）",
                                                    "Load more releases ({{count}} remaining)",
                                                    &[("count", &remaining_count.to_string())],
                                                ),
                                                BTN_H_STANDARD,
                                            )
                                            .outline()
                                            .w_full()
                                            .icon(t3k_btn_icon("chevron-down"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.ui_strings.insert("wn_limit".into(), next_lim.to_string());
                                                cx.notify();
                                            })),
                                        )
                                    })
                                    .into_any_element()
                            }),
                    ),
            )
            // ── 底部固定栏：双向自动显示开关 + GitHub 全部版本 + 我知道了 ──
            .child(
                h_dir()
                    .flex_shrink_0()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                Switch::new("wn-auto-show-sw")
                                    .checked(show_on_update)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let next = *checked;
                                        let dom = this.domains.entry("general".into()).or_insert_with(|| json!({}));
                                        write_dotted_value(dom, "showChangelogOnUpdate", json!(next));
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "showChangelogOnUpdate": next }),
                                            );
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                div()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t_or("", "更新后自动显示更新日志", "Show release notes after updates")),
                            ),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                std_button("wn-open-gh-all", i18n::t_or("", "查看 GitHub 全部版本", "All GitHub Releases"), BTN_H_STANDARD)
                                    .outline()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.invoke_host_action(
                                            "system.openUrl",
                                            json!({ "url": GITHUB_RELEASES_URL }),
                                            i18n::t_or_str("", "已打开 GitHub Releases 全部发行版本页面", "Opened GitHub Releases page"),
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                std_button("wn-ack-btn", i18n::t_or("", "我知道了", "Got it"), BTN_H_STANDARD)
                                    .primary()
                                    .icon(t3k_btn_icon("check"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                                        }
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // ═════════════════════════════════════════════════════════════════════════
    // 2. FeedbackModal — 4 态反馈、多图附件画廊、专注脱敏核验页与双轨结果页
    // ═════════════════════════════════════════════════════════════════════════
    fn render_feedback_modal(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        // 消费异步剪贴板读图回包（追加模式，绝不静默覆盖已有截图）
        if let Some(res) = self.domains.remove("__fb_clip_img") {
            let too_large = res.get("tooLarge").and_then(Value::as_bool).unwrap_or(false);
            let ok = res.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if too_large {
                let msg = i18n::t_or_str(
                    "",
                    "剪贴板图片超过 6 MB 上限，请先压缩或裁剪后再附加",
                    "Clipboard image exceeds the 6 MB limit; please compress or crop it first",
                );
                self.ui_strings.insert("fb_error".into(), msg.clone());
                self.toast_text = Some((msg, true));
            } else if ok {
                if let Some(uri) = res
                    .get("dataUri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let fname = res
                        .get("fileName")
                        .or_else(|| res.get("name"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("clipboard-screenshot.png");
                    let sz = res
                        .get("byteSize")
                        .or_else(|| res.get("size"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    let mut items = load_feedback_screenshots(&self.ui_strings);
                    match append_feedback_screenshot(&mut items, fname, sz, uri.to_string()) {
                        Ok((idx_1based, final_name)) => {
                            save_feedback_screenshots(&mut self.ui_strings, &items);
                            self.ui_strings.remove("fb_error");
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "已添加第 {{index}} 张截图 ({{name}})",
                                    "Added screenshot #{{index}} ({{name}})",
                                    &[
                                        ("index", &idx_1based.to_string()),
                                        ("name", &final_name),
                                    ],
                                ),
                                false,
                            ));
                        }
                        Err("limit_reached") => {
                            let msg = i18n::t_or_str(
                                "",
                                "已附满 5 张截图，请先移除不需要的图片后再添加",
                                "Maximum of 5 screenshots reached; remove one before adding another",
                            );
                            self.toast_text = Some((msg, true));
                        }
                        Err(_) => {
                            self.toast_text = Some((
                                i18n::t_or_str(
                                    "",
                                    "当前剪贴板中没有可用图片",
                                    "No image available in clipboard",
                                ),
                                true,
                            ));
                        }
                    }
                } else {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "当前剪贴板中没有可用图片",
                            "No image available in clipboard",
                        ),
                        true,
                    ));
                }
            } else {
                self.toast_text = Some((
                    i18n::t_or_str(
                        "",
                        "剪贴板中未检测到截图图像，请先截图或复制图片",
                        "No screenshot image detected in clipboard; please capture or copy an image first",
                    ),
                    true,
                ));
            }
        }

        // 消费异步本地多图选择回包（feedback.pickImageFiles，兼容 images/screenshots/files/paths 多契约）
        if let Some(res) = self.domains.remove("__fb_pick_imgs") {
            let cancelled = res.get("cancelled").and_then(Value::as_bool).unwrap_or(false);
            if !cancelled {
                struct PickBatchAcc {
                    items: Vec<FeedbackScreenshotItem>,
                    added_count: usize,
                    last_added_idx: usize,
                    last_added_name: String,
                    skipped_limit: usize,
                    skipped_too_large: usize,
                    last_err: Option<String>,
                }
                impl PickBatchAcc {
                    fn push_uri(&mut self, raw_name: &str, sz: u64, uri: String) {
                        if self.items.len() >= FEEDBACK_MAX_IMAGES {
                            self.skipped_limit += 1;
                            return;
                        }
                        if sz as usize > FEEDBACK_MAX_IMAGE_BYTES {
                            self.skipped_too_large += 1;
                            return;
                        }
                        if let Ok((idx, final_name)) =
                            append_feedback_screenshot(&mut self.items, raw_name, sz, uri)
                        {
                            self.added_count += 1;
                            self.last_added_idx = idx;
                            self.last_added_name = final_name;
                        }
                    }

                    fn push_path(&mut self, path_str: &str) {
                        if self.items.len() >= FEEDBACK_MAX_IMAGES {
                            self.skipped_limit += 1;
                            return;
                        }
                        match load_local_image_as_data_uri(Path::new(path_str)) {
                            Ok((uri, name, sz)) => {
                                if let Ok((idx, final_name)) =
                                    append_feedback_screenshot(&mut self.items, &name, sz, uri)
                                {
                                    self.added_count += 1;
                                    self.last_added_idx = idx;
                                    self.last_added_name = final_name;
                                }
                            }
                            Err(err) => {
                                self.last_err = Some(err);
                            }
                        }
                    }
                }

                let init_items = load_feedback_screenshots(&self.ui_strings);
                let init_len = init_items.len();
                let mut acc = PickBatchAcc {
                    items: init_items,
                    added_count: 0,
                    last_added_idx: init_len,
                    last_added_name: String::new(),
                    skipped_limit: 0,
                    skipped_too_large: res
                        .get("skippedOversized")
                        .or_else(|| res.get("skippedTooLarge"))
                        .or_else(|| res.get("tooLargeCount"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as usize,
                    last_err: (res
                        .get("skippedUnsupported")
                        .and_then(Value::as_u64)
                        .unwrap_or(0)
                        > 0)
                        .then(|| {
                            i18n::t_or_str(
                                "",
                                "仅支持 PNG / JPG / WebP / BMP / GIF 格式的图片文件",
                                "Only PNG, JPG, WebP, BMP, and GIF image files are supported",
                            )
                        }),
                };

                if let Some(arr) = res
                    .get("images")
                    .or_else(|| res.get("screenshots"))
                    .or_else(|| res.get("files"))
                    .and_then(Value::as_array)
                {
                    for entry in arr {
                        if let Some(p) = entry.as_str() {
                            acc.push_path(p);
                            continue;
                        }
                        if entry.get("tooLarge").and_then(Value::as_bool).unwrap_or(false) {
                            acc.skipped_too_large += 1;
                            continue;
                        }
                        if let Some(uri) = entry
                            .get("dataUri")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let fname = entry
                                .get("name")
                                .or_else(|| entry.get("fileName"))
                                .and_then(Value::as_str)
                                .unwrap_or("attachment.png");
                            let sz = entry
                                .get("size")
                                .or_else(|| entry.get("byteSize"))
                                .and_then(Value::as_u64)
                                .unwrap_or(0);
                            acc.push_uri(fname, sz, uri.to_string());
                        } else if let Some(p) = entry
                            .get("path")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            acc.push_path(p);
                        }
                    }
                } else if let Some(paths) = res.get("paths").and_then(Value::as_array) {
                    for p in paths.iter().filter_map(Value::as_str) {
                        acc.push_path(p);
                    }
                } else if let Some(uri) = res
                    .get("dataUri")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let fname = res
                        .get("name")
                        .or_else(|| res.get("fileName"))
                        .and_then(Value::as_str)
                        .unwrap_or("attachment.png");
                    let sz = res
                        .get("size")
                        .or_else(|| res.get("byteSize"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    acc.push_uri(fname, sz, uri.to_string());
                } else if let Some(p) = res
                    .get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    acc.push_path(p);
                }

                let PickBatchAcc {
                    items,
                    added_count,
                    last_added_idx,
                    last_added_name,
                    skipped_limit,
                    skipped_too_large,
                    last_err,
                } = acc;

                if added_count > 0 {
                    save_feedback_screenshots(&mut self.ui_strings, &items);
                    self.ui_strings.remove("fb_error");
                    let toast_msg = if added_count == 1 && skipped_limit == 0 && skipped_too_large == 0 {
                        fmt_bilingual(
                            "已添加第 {{index}} 张截图 ({{name}})",
                            "Added screenshot #{{index}} ({{name}})",
                            &[
                                ("index", &last_added_idx.to_string()),
                                ("name", &last_added_name),
                            ],
                        )
                    } else if skipped_limit > 0 || skipped_too_large > 0 {
                        fmt_bilingual(
                            "已添加 {{added}} 张截图（当前 {{total}} / 5 张，部分图片因超 6 MB 或达 5 张上限已略过）",
                            "Added {{added}} screenshots ({{total}} / 5 total; some exceeded 6 MB or the 5-image limit)",
                            &[
                                ("added", &added_count.to_string()),
                                ("total", &items.len().to_string()),
                            ],
                        )
                    } else {
                        fmt_bilingual(
                            "已添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                            "Added {{added}} screenshots ({{total}} / 5 total; latest: {{name}})",
                            &[
                                ("added", &added_count.to_string()),
                                ("total", &items.len().to_string()),
                                ("name", &last_added_name),
                            ],
                        )
                    };
                    self.toast_text = Some((toast_msg, false));
                } else if skipped_too_large > 0 {
                    let msg = i18n::t_or_str(
                        "",
                        "所选图片超过 6 MB 上限，请压缩或裁剪后再附加",
                        "Selected image exceeds the 6 MB limit; please compress or crop it first",
                    );
                    self.ui_strings.insert("fb_error".into(), msg.clone());
                    self.toast_text = Some((msg, true));
                } else if skipped_limit > 0 {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "已附满 5 张截图，请先移除不需要的图片后再添加",
                            "Maximum of 5 screenshots reached; remove one before adding another",
                        ),
                        true,
                    ));
                } else if let Some(err) = last_err {
                    self.ui_strings.insert("fb_error".into(), err.clone());
                    self.toast_text = Some((err, true));
                } else if let Some(raw_err) = res
                    .get("errorMessage")
                    .or_else(|| res.get("error"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                {
                    let msg = friendly_backend_error(raw_err);
                    self.ui_strings.insert("fb_error".into(), msg.clone());
                    self.toast_text = Some((msg, true));
                }
            }
        }

        if let Some(res) = self.domains.remove("__fb_preview_res") {
            self.ui_flags.insert("fb_preview_loading".into(), false);
            if res.get("ok").and_then(Value::as_bool).unwrap_or(true) {
                self.ui_values.insert("fb_preview".into(), res);
                self.ui_flags.insert("fb_preview_open".into(), true);
                self.ui_strings.remove("fb_error");
            } else {
                self.ui_flags.insert("fb_preview_open".into(), false);
                let fallback_err = i18n::t_or_str(
                    "",
                    "收集脱敏诊断预览失败",
                    "Failed to collect sanitized diagnostic preview",
                );
                let err = res
                    .get("errorMessage")
                    .or_else(|| res.get("error"))
                    .and_then(Value::as_str)
                    .map(friendly_backend_error)
                    .unwrap_or(fallback_err);
                self.ui_strings.insert("fb_error".into(), err.clone());
                self.toast_text = Some((err, true));
            }
        }

        // 严格修正 P0 枚举（兼容兜底：杜绝历史 "suggestion" 泄漏）
        if !matches!(self.feedback_type, "bug" | "feature" | "performance" | "other") {
            self.feedback_type = "feature";
        }
        let fb_types: &[(&str, &str, &str)] = &[
            ("bug", "功能缺陷", "Bug Report"),
            ("feature", "功能建议", "Feature Request"),
            ("performance", "性能与内存", "Performance & Memory"),
            ("other", "其他反馈", "Other"),
        ];

        let desc_ph = i18n::t_or_str(
            "",
            "请详细描述遇到的问题现象、预期行为与实际表现，或您的功能改进构想...",
            "Describe the issue, expected vs. actual behavior, or your feature idea...",
        );
        let steps_ph = i18n::t_or_str(
            "",
            "1. 打开 ...\n2. 按下 ...\n3. 观察到 ...",
            "1. Open ...\n2. Press ...\n3. Observe ...",
        );
        let desc_area = self.get_or_create_textarea(
            "fb-desc-area",
            &desc_ph,
            2,
            6,
            window,
            cx,
        );
        let steps_area = self.get_or_create_textarea(
            "fb-steps-area",
            &steps_ph,
            3,
            6,
            window,
            cx,
        );

        let fb_error = self.ui_strings.get("fb_error").cloned().unwrap_or_default();
        let screenshots = load_feedback_screenshots(&self.ui_strings);
        let screenshots_count = screenshots.len();
        let preview_open = self.ui_flags.get("fb_preview_open").copied().unwrap_or(false);
        let preview_loading = self.ui_flags.get("fb_preview_loading").copied().unwrap_or(false);
        let preview_val = self.ui_values.get("fb_preview").cloned();
        let has_result = self.feedback_result.is_some();

        // ── 方案 A：专注「脱敏数据核验页」子视图（点击「预览脱敏数据」立即切入，0 滚动寻址） ──
        if !has_result && preview_open {
            let redactions = preview_val
                .as_ref()
                .and_then(|v| v.get("totalRedactions"))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let report_txt = preview_val
                .as_ref()
                .and_then(|v| v.get("markdownReport"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let total_lines = report_txt.lines().count();
            let report_for_copy = report_txt.clone();
            let mono_font = resolved_mono_font_family(cx);

            return v_flex()
                .w_full()
                .flex_1()
                .min_h_0()
                .p(px(16.0))
                .gap(px(10.0))
                // 顶部固定头栏：← 返回反馈表单 + 绿色脱敏统计徽章 + 复制脱敏报文 + 关闭
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    std_button(
                                        "fb-preview-back-top",
                                        i18n::t_or("", "返回反馈表单", "Back to Form"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .icon(t3k_btn_icon(icon_arrow_back()))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_flags.insert("fb_preview_open".into(), false);
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    h_dir()
                                        .px(px(9.0))
                                        .py(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(hex_alpha(0x16A34A, if pal.dark { 0x24 } else { 0x14 }))
                                        .border_1()
                                        .border_color(hex_alpha(0x16A34A, if pal.dark { 0x56 } else { 0x3A }))
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(lucide_svg("shield", 12.5).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.success)
                                                .child(if preview_loading {
                                                    i18n::t_or_str(
                                                        "",
                                                        "正在本地扫描并脱敏...",
                                                        "Scanning & redacting locally...",
                                                    )
                                                } else {
                                                    fmt_bilingual(
                                                        "已在本地脱敏 {{count}} 处隐私字段",
                                                        "Redacted {{count}} private fields locally",
                                                        &[("count", &redactions.to_string())],
                                                    )
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    std_button(
                                        "fb-preview-copy",
                                        i18n::t_or("", "复制脱敏报文", "Copy Sanitized Report"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .disabled(preview_loading || report_txt.is_empty())
                                    .icon(t3k_btn_icon("copy"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            report_for_copy.clone(),
                                        ));
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "已复制完整脱敏诊断报文到剪贴板",
                                                "Full sanitized diagnostic report copied to clipboard",
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    icon_button(
                                        "close-feedback-preview",
                                        "x",
                                        i18n::t_or("", "关闭 (Esc)", "Close (Esc)"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.clear_feedback_heavy_cache();
                                        this.active_modal = None;
                                        cx.notify();
                                    })),
                                ),
                        ),
                )
                // 核验页说明与元信息条
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .px(px(10.0))
                        .py(px(6.5))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(i18n::t_or(
                                    "",
                                    "以下为即将打包/提交的完整本地脱敏报文，返回后您填写的表单内容与截图附件均完整保留",
                                    "Complete locally redacted report ready for export/submission; your form inputs and screenshots stay intact when you return",
                                )),
                        )
                        .when(!preview_loading, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(fmt_bilingual(
                                        "共 {{lines}} 行 · 附件 {{shots}} 张",
                                        "{{lines}} lines · {{shots}} screenshots",
                                        &[
                                            ("lines", &total_lines.to_string()),
                                            ("shots", &screenshots_count.to_string()),
                                        ],
                                    )),
                            )
                        }),
                )
                // 100% 全高单轴可流畅滚动完整等宽脱敏报文主体
                .child(
                    div()
                        .id("fb-preview-full-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .rounded(px(R_CARD))
                        .bg(pal.paper_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .overflow_y_scrollbar()
                        .child(if preview_loading {
                            v_flex()
                                .w_full()
                                .py(px(64.0))
                                .px(px(20.0))
                                .items_center()
                                .justify_center()
                                .gap(px(10.0))
                                .child(
                                    lucide_svg("loader-circle", 24.0)
                                        .text_color(pal.accent_text),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::t_or(
                                            "",
                                            "正在本地收集并执行 10 规则隐私脱敏...",
                                            "Collecting diagnostics and running 10-rule local privacy redaction...",
                                        )),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "全程仅在本地处理，不会向任何外部服务器上传未确认数据",
                                            "Processed strictly locally; nothing is sent externally before your confirmation",
                                        )),
                                )
                                .into_any_element()
                        } else if report_txt.is_empty() {
                            v_flex()
                                .w_full()
                                .py(px(56.0))
                                .items_center()
                                .gap(px(8.0))
                                .child(lucide_svg("info", 20.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_BODY))
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "暂无可预览的脱敏报文内容",
                                            "No sanitized report content available to preview",
                                        )),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .w_full()
                                .p(px(12.0))
                                .when(rtl, |d| d.pl(px(16.0)))
                                .when(!rtl, |d| d.pr(px(16.0)))
                                .font_family(mono_font)
                                .text_size(px(crate::typography::TYPE_CAPTION))
                                .line_height(px(18.5))
                                .text_color(pal.text_primary)
                                .whitespace_normal()
                                .child(report_txt)
                                .into_any_element()
                        }),
                )
                // 核验页底部便捷返回条
                .child(
                    h_dir()
                        .flex_shrink_0()
                        .pt(px(8.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(lucide_svg("shield", 13.0).text_color(pal.success))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "已自动清除用户名、路径、API 密钥、邮箱与 IP",
                                            "Usernames, paths, API keys, emails, and IPs are automatically redacted",
                                        )),
                                ),
                        )
                        .child(
                            std_button(
                                "fb-preview-back-bottom",
                                i18n::t_or("", "返回反馈表单", "Back to Form"),
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .icon(t3k_btn_icon(icon_arrow_back()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_flags.insert("fb_preview_open".into(), false);
                                cx.notify();
                            })),
                        ),
                );
        }

        let selected_channel = normalize_feedback_channel(
            self.ui_strings.get(FB_SUBMIT_CHANNEL_KEY).map(String::as_str),
        );
        let flow_plan = resolve_feedback_flow_plan(
            selected_channel,
            self.feedback_include_logs,
            screenshots_count,
        );
        let is_relay_channel = selected_channel == FeedbackSubmitChannel::Relay;
        let is_github_channel = !is_relay_channel;

        // 无日志无截图单步直达（mode == "github_direct"）时，自动触发一次浏览器打开预填 GitHub Issue
        let pending_direct_open_url: Option<String> = self.feedback_result.as_ref().and_then(|res| {
            let mode = res.get("mode").and_then(Value::as_str).unwrap_or("");
            if mode != "github_direct" {
                return None;
            }
            if self
                .ui_flags
                .get(FB_AUTO_OPENED_URL_KEY)
                .copied()
                .unwrap_or(false)
            {
                return None;
            }
            let url = res
                .get("issueUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://github.com/yuan278501381/Tools3000/issues/new");
            Some(url.to_string())
        });
        if let Some(direct_url) = pending_direct_open_url {
            self.ui_flags.insert(FB_AUTO_OPENED_URL_KEY.into(), true);
            self.ui_flags.insert(FB_ISSUE_OPENED_KEY.into(), true);
            if is_ipc_connected() {
                self.invoke_host_action(
                    "feedback.openExternalUrl",
                    json!({ "url": direct_url, "bundlePath": "" }),
                    i18n::t_or_str(
                        "",
                        "已为您在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                        "Opened the prefilled GitHub Issue in your browser — just click Submit",
                    ),
                    cx,
                );
            }
        }

        let stepper_mode = resolve_feedback_stepper_mode(flow_plan, self.feedback_result.as_ref());
        let mono_font = resolved_mono_font_family(cx);
        let issue_opened = self
            .ui_flags
            .get(FB_ISSUE_OPENED_KEY)
            .copied()
            .unwrap_or(false);
        let include_logs_now = self.feedback_include_logs;

        // 构造双通道提交结果视图（免登录 1 步闭环成功页 / GitHub 第 2 步极简行动指引页）
        let result_body: Option<AnyElement> = self.feedback_result.as_ref().map(|res| {
            let mode = res
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("fallback_local");
            let is_relay_submitted = mode == "relay_submitted";
            let is_github_direct = mode == "github_direct";
            let requested_channel = res
                .get("requestedChannel")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(selected_channel.as_str());
            let is_relay_fallback =
                requested_channel.eq_ignore_ascii_case(FB_CHANNEL_RELAY) && !is_relay_submitted;
            let relay_fallback_reason = res
                .get("relayFallbackReason")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let tracking_id = res
                .get("trackingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let redactions = res
                .get("totalRedactions")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            let bundle_path = res
                .get("exportedBundlePath")
                .or_else(|| res.get("bundlePath"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let bundle_required = res
                .get("bundleRequired")
                .and_then(Value::as_bool)
                .unwrap_or(!bundle_path.is_empty());
            let copied_to_clipboard = res
                .get("copiedToClipboard")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let screenshot_path = res
                .get("exportedScreenshotPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let exported_shots_from_res = res
                .get("exportedScreenshotPaths")
                .and_then(Value::as_array)
                .map(|a| a.len())
                .filter(|&n| n > 0)
                .unwrap_or_else(|| if screenshot_path.is_empty() { 0 } else { 1 });
            let packed_shots_count = if is_relay_submitted {
                exported_shots_from_res.max(screenshots_count)
            } else {
                exported_shots_from_res
            };
            let issue_url = res
                .get("issueUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("https://github.com/yuan278501381/Tools3000/issues/new")
                .to_string();
            let md_report = res
                .get("markdownReport")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();

            if is_relay_submitted {
                let url_open = issue_url.clone();
                let url_copy = issue_url.clone();
                let url_tip = issue_url.clone();
                let summary_desc = match (include_logs_now, packed_shots_count > 0) {
                    (true, true) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带诊断日志与 {{shots}} 张截图",
                        "Redacted {{redactions}} private fields locally and automatically attached diagnostic logs and {{shots}} screenshots",
                        &[
                            ("redactions", &redactions.to_string()),
                            ("shots", &packed_shots_count.to_string()),
                        ],
                    ),
                    (true, false) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带脱敏诊断日志",
                        "Redacted {{redactions}} private fields locally and automatically attached sanitized diagnostic logs",
                        &[("redactions", &redactions.to_string())],
                    ),
                    (false, true) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，并已随单自动附带 {{shots}} 张截图",
                        "Redacted {{redactions}} private fields locally and automatically attached {{shots}} screenshots",
                        &[
                            ("redactions", &redactions.to_string()),
                            ("shots", &packed_shots_count.to_string()),
                        ],
                    ),
                    (false, false) => fmt_bilingual(
                        "已在本地脱敏 {{redactions}} 处隐私信息，已通过官方加密网关直达公开 Issue",
                        "Redacted {{redactions}} private fields locally and published directly via the official encrypted relay",
                        &[("redactions", &redactions.to_string())],
                    ),
                };

                return v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(12.0))
                    // 绿色大确认卡（真 · 1 步闭环）
                    .child(
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .p(px(16.0))
                            .rounded(px(R_CARD))
                            .bg(hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x10 }))
                            .border_1()
                            .border_color(hex_alpha(0x16A34A, if pal.dark { 0x58 } else { 0x3A }))
                            .gap(px(11.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(11.0))
                                    .items_start()
                                    .child(
                                        div()
                                            .size(px(34.0))
                                            .rounded(px(99.0))
                                            .flex_shrink_0()
                                            .bg(pal.success)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("check", 19.0)
                                                    .text_color(Hsla::from(rgb(0xFFFFFF))),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.5))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(8.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_TITLE))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "反馈已免登录一键直提成功",
                                                                "Feedback Submitted Instantly Without Login",
                                                            )),
                                                    )
                                                    .when(!tracking_id.is_empty(), |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(9.0))
                                                                .py(px(2.0))
                                                                .rounded(px(99.0))
                                                                .flex_shrink_0()
                                                                .bg(pal.surface_bg)
                                                                .border_1()
                                                                .border_color(hex_alpha(
                                                                    0x16A34A,
                                                                    if pal.dark { 0x66 } else { 0x45 },
                                                                ))
                                                                .font_family(mono_font.clone())
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.success)
                                                                .child(ltr_isolate(&tracking_id)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .line_height(px(19.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(summary_desc),
                                            ),
                                    ),
                            )
                            .when(!issue_url.is_empty(), |card| {
                                card.child(
                                    h_dir()
                                        .id("fb-relay-issue-url-chip")
                                        .w_full()
                                        .min_w_0()
                                        .px(px(9.0))
                                        .py(px(6.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .items_center()
                                        .gap(px(6.5))
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(url_tip.clone()).build(w, cx)
                                        })
                                        .child(
                                            lucide_svg("link-2", 13.0)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .font_family(mono_font.clone())
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&issue_url)),
                                        ),
                                )
                            }),
                    )
                    // 主操作条
                    .child(
                        h_dir()
                            .w_full()
                            .pt(px(2.0))
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .items_center()
                                    .child(
                                        std_button(
                                            "fb-relay-open-issue",
                                            i18n::t_or(
                                                "",
                                                "在浏览器中查看 Issue 进度",
                                                "View Issue Progress in Browser",
                                            ),
                                            BTN_H_STANDARD,
                                        )
                                        .primary()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "feedback.openExternalUrl",
                                                json!({ "url": url_open, "bundlePath": "" }),
                                                i18n::t_or_str(
                                                    "",
                                                    "已在浏览器中打开 GitHub Issue 页面",
                                                    "Opened GitHub Issue page in browser",
                                                ),
                                                cx,
                                            );
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "fb-relay-copy-url",
                                            i18n::t_or("", "复制 Issue 链接", "Copy Issue Link"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("copy"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                url_copy.clone(),
                                            ));
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "已复制公开 Issue 链接到剪贴板",
                                                    "Public Issue link copied to clipboard",
                                                ),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "fb-relay-done-close",
                                            i18n::t_or("", "完成并关闭", "Done & Close"),
                                            BTN_H_STANDARD,
                                        )
                                        .outline()
                                        .icon(t3k_btn_icon("check"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_feedback_heavy_cache();
                                            this.feedback_result = None;
                                            this.active_modal = None;
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .child(
                                std_button(
                                    "fb-relay-new-one",
                                    i18n::t_or("", "再提一条反馈", "Submit Another"),
                                    BTN_H_STANDARD,
                                )
                                .ghost()
                                .icon(t3k_btn_icon("rotate-ccw"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.clear_feedback_heavy_cache();
                                    this.feedback_result = None;
                                    if let Some(inp) =
                                        this.try_lazy_input(super::LazyInputSlot::FeedbackTitle).cloned()
                                    {
                                        inp.update(cx, |s, cx| {
                                            s.set_value(String::new(), window, cx)
                                        });
                                    }
                                    if let Some(inp) = this
                                        .try_lazy_input(super::LazyInputSlot::FeedbackContact)
                                        .cloned()
                                    {
                                        inp.update(cx, |s, cx| {
                                            s.set_value(String::new(), window, cx)
                                        });
                                    }
                                    this.textarea_inputs.remove("fb-desc-area");
                                    this.textarea_inputs.remove("fb-steps-area");
                                    cx.notify();
                                })),
                            ),
                    )
                    .into_any_element();
            }

            // ── GitHub 第 2 步结果页（含无附件单步直达 & Relay 离线降级无缝承接） ──
            let bp_copy = bundle_path.clone();
            let bp_reveal = bundle_path.clone();
            let bp_open_issue = bundle_path.clone();
            let bp_tip = bundle_path.clone();
            let url_open = issue_url.clone();
            let needs_paste_bundle =
                !is_github_direct && (bundle_required || !bundle_path.is_empty());

            let step1_title = if is_github_direct {
                i18n::t_or(
                    "",
                    "已为您在浏览器打开预填的 GitHub Issue，直接点击 Submit 即可",
                    "Opened the prefilled GitHub Issue in your browser — just click Submit",
                )
            } else if !bundle_path.is_empty() && copied_to_clipboard {
                i18n::t_or(
                    "",
                    "本地脱敏诊断包已生成，并已自动写入系统剪贴板",
                    "Sanitized diagnostic bundle is ready and copied to your clipboard",
                )
            } else if !bundle_path.is_empty() {
                i18n::t_or(
                    "",
                    "本地脱敏诊断包已生成，请点击下方「重新复制诊断包」后粘贴",
                    "Sanitized diagnostic bundle is ready; click 'Copy Bundle Again' below before pasting",
                )
            } else {
                i18n::t_or(
                    "",
                    "本地脱敏反馈报告已生成就绪",
                    "Sanitized local feedback report is ready",
                )
            };

            let step1_metrics = if packed_shots_count > 0 {
                fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息 · 已打包 {{shots}} 张截图",
                    "Redacted {{redactions}} private fields locally · Bundled {{shots}} screenshots",
                    &[
                        ("redactions", &redactions.to_string()),
                        ("shots", &packed_shots_count.to_string()),
                    ],
                )
            } else {
                fmt_bilingual(
                    "已在本地脱敏 {{redactions}} 处隐私信息",
                    "Redacted {{redactions}} private fields locally",
                    &[("redactions", &redactions.to_string())],
                )
            };

            let fallback_reason_clean = if relay_fallback_reason.is_empty() {
                String::new()
            } else {
                friendly_backend_error(&relay_fallback_reason)
            };

            v_flex()
                .w_full()
                .min_w_0()
                .gap(px(11.0))
                // 可选：Relay 通道离线/网关未就绪降级琥珀提示条
                .when(is_relay_fallback, |col| {
                    col.child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(9.5))
                            .rounded(px(R_CONTROL))
                            .bg(hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x14 }))
                            .border_1()
                            .border_color(hex_alpha(0xD97706, if pal.dark { 0x58 } else { 0x3C }))
                            .gap(px(8.5))
                            .items_start()
                            .child(
                                lucide_svg("circle-alert", 15.0)
                                    .flex_shrink_0()
                                    .mt(px(1.5))
                                    .text_color(pal.warning),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .line_height(px(17.5))
                                            .text_color(pal.text_primary)
                                            .child(if !bundle_path.is_empty() {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝生成本地脱敏包，可一键改用 GitHub 发布，填写内容完整保留",
                                                    "No-login instant submit is currently unavailable (offline or relay not ready). A sanitized local bundle has been prepared so you can publish via GitHub with all inputs preserved.",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "免登录直提通道当前不可用（离线或网关暂未就绪），已为您无缝切换至 GitHub 发布，填写内容完整保留",
                                                    "No-login instant submit is currently unavailable (offline or relay not ready). Switched seamlessly to GitHub publishing with all inputs preserved.",
                                                )
                                            }),
                                    )
                                    .when(!fallback_reason_clean.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(fmt_bilingual(
                                                    "详情：{{reason}}",
                                                    "Details: {{reason}}",
                                                    &[("reason", &fallback_reason_clean)],
                                                )),
                                        )
                                    }),
                            ),
                    )
                })
                // 步骤 1 已完成状态卡（绿色柔和底）
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(13.0))
                        .rounded(px(R_CARD))
                        .bg(hex_alpha(0x16A34A, if pal.dark { 0x20 } else { 0x10 }))
                        .border_1()
                        .border_color(hex_alpha(0x16A34A, if pal.dark { 0x52 } else { 0x36 }))
                        .gap(px(8.5))
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(9.5))
                                .items_start()
                                .child(
                                    lucide_svg("check-circle-2", 18.0)
                                        .flex_shrink_0()
                                        .mt(px(1.0))
                                        .text_color(pal.success),
                                )
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start_dir()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .line_height(px(20.0))
                                                .text_color(pal.text_primary)
                                                .child(step1_title),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(step1_metrics),
                                        ),
                                ),
                        )
                        .when(!bundle_path.is_empty(), |card| {
                            card.child(
                                h_dir()
                                    .id("fb-bundle-path-pill")
                                    .w_full()
                                    .min_w_0()
                                    .px(px(9.0))
                                    .py(px(5.5))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .gap(px(6.5))
                                    .tooltip(move |w, cx| Tooltip::new(bp_tip.clone()).build(w, cx))
                                    .child(
                                        lucide_svg("file-archive", 13.0)
                                            .flex_shrink_0()
                                            .text_color(pal.success),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .font_family(mono_font.clone())
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(ltr_isolate(&bundle_path)),
                                    ),
                            )
                        }),
                )
                // 步骤 2 核心行动卡（视觉唯一焦点，消除冗余点击与按钮堆砌）
                .child(
                    v_flex()
                        .w_full()
                        .min_w_0()
                        .p(px(14.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.accent_border)
                        .gap(px(11.0))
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
                                        .px(px(8.5))
                                        .py(px(2.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .items_center()
                                        .gap(px(5.0))
                                        .child(
                                            lucide_svg("external-link", 12.0)
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(if is_github_direct {
                                                    i18n::t_or(
                                                        "",
                                                        "在浏览器确认并提交",
                                                        "Confirm & Submit in Browser",
                                                    )
                                                } else {
                                                    i18n::t_or(
                                                        "",
                                                        "第 2 步 · 在浏览器发布",
                                                        "Step 2 · Publish in Browser",
                                                    )
                                                }),
                                        ),
                                )
                                .when(issue_opened, |row| {
                                    row.child(
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(
                                                0x16A34A,
                                                if pal.dark { 0x24 } else { 0x14 },
                                            ))
                                            .border_1()
                                            .border_color(hex_alpha(
                                                0x16A34A,
                                                if pal.dark { 0x55 } else { 0x3A },
                                            ))
                                            .items_center()
                                            .gap(px(4.5))
                                            .child(lucide_svg("check", 11.5).text_color(pal.success))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.success)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "已打开浏览器页面",
                                                        "Opened in browser",
                                                    )),
                                            ),
                                    )
                                }),
                        )
                        // 唯一蓝色大主按钮
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .child(
                                    std_button(
                                        "fb-open-issue-url",
                                        if is_github_direct && issue_opened {
                                            i18n::t_or(
                                                "",
                                                "重新打开预填的 GitHub Issue",
                                                "Reopen Prefilled GitHub Issue",
                                            )
                                        } else {
                                            i18n::t_or(
                                                "",
                                                "打开已预填的 GitHub Issue",
                                                "Open Prefilled GitHub Issue",
                                            )
                                        },
                                        36.0,
                                    )
                                    .px(px(16.0))
                                    .primary()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ui_flags.insert(FB_ISSUE_OPENED_KEY.into(), true);
                                        this.invoke_host_action(
                                            "feedback.openExternalUrl",
                                            json!({
                                                "url": url_open,
                                                "bundlePath": bp_open_issue,
                                            }),
                                            i18n::t_or_str(
                                                "",
                                                "已在浏览器中打开预填的 GitHub Issue 页面",
                                                "Opened prefilled GitHub Issue page in browser",
                                            ),
                                            cx,
                                        );
                                        cx.notify();
                                    })),
                                ),
                        )
                        // 紧贴主按钮下方的实体键帽引导行 / 无附件直发说明
                        .child(if needs_paste_bundle {
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .flex_wrap()
                                .gap(px(5.0))
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "feedback.step2.pasteGuidePrefix",
                                            "网页打开后，先点击正文输入框 (Add a description) 内部，再按",
                                            "Once opened, click inside the description box first, then press",
                                        )),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(4.0))
                                        .flex_shrink_0()
                                        .child(pbt_keycap("Ctrl", pal))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child("+"),
                                        )
                                        .child(pbt_keycap("V", pal)),
                                )
                                .child(
                                    div()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "feedback.step2.pasteGuideSuffix",
                                            "粘贴完整日志与截图，点击 Submit 即可",
                                            "to paste logs & screenshots and click Submit",
                                        )),
                                )
                                .into_any_element()
                        } else {
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .gap(px(7.0))
                                .child(
                                    lucide_svg("check", 13.5)
                                        .flex_shrink_0()
                                        .text_color(pal.success),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_start_dir()
                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "正文已自动预填完成，无需粘贴任何附件，点击 Submit 即可",
                                            "The issue body is already prefilled — no attachments to paste, just click Submit",
                                        )),
                                )
                                .into_any_element()
                        }),
                )
                // 次级辅助工具条（轻量紧凑，不抢主视觉）
                .child(
                    h_dir()
                        .w_full()
                        .pt(px(2.0))
                        .gap(px(6.5))
                        .flex_wrap()
                        .items_center()
                        .when(!bundle_path.is_empty(), |row| {
                            row.child(
                                std_button(
                                    "fb-copy-bundle",
                                    i18n::t_or("", "重新复制诊断包", "Copy Bundle Again"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("copy"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "feedback.copyBundleFiles",
                                        json!({ "bundlePath": bp_copy, "screenshotPath": "" }),
                                        i18n::t_or_str(
                                            "",
                                            "已将脱敏诊断 .zip 包复制到剪贴板，在 GitHub 按 Ctrl+V 即可上传",
                                            "Diagnostic .zip bundle copied to clipboard; press Ctrl+V on GitHub to upload",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "fb-reveal-bundle",
                                    i18n::t_or("", "打开诊断包目录", "Open Bundle Folder"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.invoke_host_action(
                                        "feedback.revealBundle",
                                        json!({ "path": bp_reveal }),
                                        i18n::t_or_str(
                                            "",
                                            "已在资源管理器中定位脱敏诊断包",
                                            "Located sanitized diagnostic bundle in Explorer",
                                        ),
                                        cx,
                                    );
                                })),
                            )
                        })
                        .when(!md_report.is_empty(), |row| {
                            row.child(
                                std_button(
                                    "fb-copy-md",
                                    i18n::t_or("", "复制 Markdown 报告", "Copy Markdown Report"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .icon(t3k_btn_icon("file-text"))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        md_report.clone(),
                                    ));
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "已复制脱敏 Markdown 诊断报告到剪贴板",
                                            "Sanitized Markdown report copied to clipboard",
                                        ),
                                        false,
                                    ));
                                    cx.notify();
                                })),
                            )
                        })
                        .child(
                            std_button(
                                "fb-back-edit",
                                i18n::t_or("", "返回上一步修改", "Back to Edit"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("rotate-ccw"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.feedback_result = None;
                                this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                cx.notify();
                            })),
                        ),
                )
                .into_any_element()
        });

        // 构造表单提交与预览回调所共享的克隆句柄
        let desc_for_preview = desc_area.clone();
        let steps_for_preview = steps_area.clone();
        let desc_for_submit = desc_area.clone();
        let steps_for_submit = steps_area.clone();

        v_flex()
            .w_full()
            .flex_1()
            .min_h_0()
            .p(px(16.0))
            .gap(px(10.0))
            // 表单态 Ctrl+V 全局快捷贴图（剪贴板有纯文本时完全放行给输入框，纯图片时直接追加截图）
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                if this.feedback_result.is_some()
                    || this.ui_flags.get("fb_preview_open").copied().unwrap_or(false)
                {
                    return;
                }
                let is_ctrl_v = ev.keystroke.modifiers.control
                    && !ev.keystroke.modifiers.alt
                    && !ev.keystroke.modifiers.shift
                    && ev.keystroke.key.eq_ignore_ascii_case("v");
                if !is_ctrl_v {
                    return;
                }
                let has_clipboard_text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|t| !t.is_empty());
                if has_clipboard_text {
                    return;
                }
                let cur_items = load_feedback_screenshots(&this.ui_strings);
                if cur_items.len() >= FEEDBACK_MAX_IMAGES {
                    this.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "已附满 5 张截图，请先移除不需要的图片后再添加",
                            "Maximum of 5 screenshots reached; remove one before adding another",
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                if !is_ipc_connected() {
                    this.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "独立预览模式无法读取系统剪贴板图片",
                            "Cannot read system clipboard image in standalone preview mode",
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                this.fetch_rpc_into("__fb_clip_img", "feedback.readClipboardImage", json!({}), cx);
            }))
            // ── 顶部标题栏 + 10 规则本地隐私脱敏徽标 ──
            .child(
                h_dir()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(3.0))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or("", "问题反馈与诊断打包", "Feedback & Diagnostic Bundle")),
                                    )
                                    .child(
                                        h_dir()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(0x16A34A, if pal.dark { 0x22 } else { 0x14 }))
                                            .border_1()
                                            .border_color(hex_alpha(0x16A34A, if pal.dark { 0x52 } else { 0x35 }))
                                            .gap(px(4.5))
                                            .items_center()
                                            .child(lucide_svg("shield", 12.0).text_color(pal.success))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.success)
                                                    .child(i18n::t_or("", "10 规则本地隐私脱敏", "10-Rule Local Privacy Redaction")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "提交或导出前自动在本地清除用户名、路径、API 密钥、邮箱与 IP，全程可控可预览",
                                        "Automatically strips usernames, paths, API keys, emails, and IPs locally before export or submission — fully previewable",
                                    )),
                            ),
                    )
                    .child(
                        icon_button("close-feedback", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_feedback_heavy_cache();
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
            // ── 顶部动态进度条（Stepper — 一眼明确总步数与当前所在步骤） ──
            .child(render_feedback_stepper(stepper_mode, pal))
            // ── 单层可滚动主体（严禁嵌套子滚动劫持滚轮，自适应视口高度零裁切） ──
            .child(
                div()
                    .id("fb-modal-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(if let Some(res_el) = result_body {
                        div()
                            .when(rtl, |d| d.pl(px(6.0)))
                            .when(!rtl, |d| d.pr(px(6.0)))
                            .child(res_el)
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .when(rtl, |d| d.pl(px(6.0)))
                            .when(!rtl, |d| d.pr(px(6.0)))
                            .gap(px(9.5))
                            .when(!fb_error.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .px(px(11.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(hex_alpha(0xDC2626, if pal.dark { 0x24 } else { 0x12 }))
                                        .border_1()
                                        .border_color(hex_alpha(0xDC2626, if pal.dark { 0x58 } else { 0x38 }))
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("circle-alert", 14.5).flex_shrink_0().text_color(pal.danger))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.danger)
                                                .child(fb_error.clone()),
                                        ),
                                )
                            })
                            // 精炼双通道单选卡片（默认选中 GitHub Issue，一眼看清核心区别与步骤数）
                            .child({
                                let gh_flow_hint = if self.feedback_include_logs || screenshots_count > 0 {
                                    i18n::t_or(
                                        "",
                                        "2 步：自动打包复制 → 打开页粘贴提交",
                                        "2 steps: auto-bundle & copy -> open page & paste",
                                    )
                                } else {
                                    i18n::t_or(
                                        "",
                                        "1 步：自动预填正文，打开即发",
                                        "1 step: prefilled body, open & submit",
                                    )
                                };
                                let gh_card_bg = if is_github_channel {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                };
                                let gh_card_border = if is_github_channel {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                };
                                let relay_card_bg = if is_relay_channel {
                                    pal.accent_soft
                                } else {
                                    pal.surface_elevated
                                };
                                let relay_card_border = if is_relay_channel {
                                    pal.accent
                                } else {
                                    pal.border_hairline
                                };
                                let radio_dot = |selected: bool| {
                                    div()
                                        .size(px(16.0))
                                        .rounded(px(99.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .bg(if selected { pal.accent } else { pal.surface_bg })
                                        .border_1()
                                        .border_color(if selected {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .when(selected, |d| {
                                            d.child(
                                                lucide_svg("check", 10.5)
                                                    .text_color(Hsla::from(rgb(0xFFFFFF))),
                                            )
                                        })
                                };

                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "提交方式", "Submission Channel")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(9.0))
                                            .items_stretch()
                                            // 左卡：GitHub Issue（默认 · 双向沟通）
                                            .child(
                                                v_flex()
                                                    .id("fb-channel-github")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(10.5))
                                                    .rounded(px(R_CARD))
                                                    .bg(gh_card_bg)
                                                    .border_1()
                                                    .border_color(gh_card_border)
                                                    .gap(px(5.5))
                                                    .cursor_pointer()
                                                    .when(!is_github_channel, |d| {
                                                        d.hover(move |s| {
                                                            s.bg(pal.surface_bg)
                                                                .border_color(pal.border_subtle)
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_strings.insert(
                                                            FB_SUBMIT_CHANNEL_KEY.into(),
                                                            FB_CHANNEL_GITHUB.into(),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.0))
                                                            .child(
                                                                h_dir()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .flex_wrap()
                                                                    .gap(px(5.5))
                                                                    .child(
                                                                        lucide_svg("message-square-text", 14.5)
                                                                            .flex_shrink_0()
                                                                            .text_color(if is_github_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.text_primary)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "GitHub Issue",
                                                                                "GitHub Issue",
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(6.5))
                                                                            .py(px(1.5))
                                                                            .rounded(px(99.0))
                                                                            .flex_shrink_0()
                                                                            .bg(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark { 0x24 } else { 0x14 },
                                                                            ))
                                                                            .border_1()
                                                                            .border_color(hex_alpha(
                                                                                0x16A34A,
                                                                                if pal.dark { 0x52 } else { 0x35 },
                                                                            ))
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.success)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "推荐 · 可沟通",
                                                                                "Recommended · Two-way",
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(radio_dot(is_github_channel)),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .line_height(px(17.0))
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "使用个人 GitHub 账号发布，可追踪修复进度并收到作者回复",
                                                                "Publish with your GitHub account to track fixes and receive author replies",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .pt(px(3.0))
                                                            .border_t_1()
                                                            .border_color(if is_github_channel {
                                                                pal.accent_border
                                                            } else {
                                                                pal.divider
                                                            })
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if is_github_channel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(gh_flow_hint),
                                                    ),
                                            )
                                            // 右卡：免登录一键直提（1 步 · 免账号）
                                            .child(
                                                v_flex()
                                                    .id("fb-channel-relay")
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(10.5))
                                                    .rounded(px(R_CARD))
                                                    .bg(relay_card_bg)
                                                    .border_1()
                                                    .border_color(relay_card_border)
                                                    .gap(px(5.5))
                                                    .cursor_pointer()
                                                    .when(!is_relay_channel, |d| {
                                                        d.hover(move |s| {
                                                            s.bg(pal.surface_bg)
                                                                .border_color(pal.border_subtle)
                                                        })
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.ui_strings.insert(
                                                            FB_SUBMIT_CHANNEL_KEY.into(),
                                                            FB_CHANNEL_RELAY.into(),
                                                        );
                                                        cx.notify();
                                                    }))
                                                    .child(
                                                        h_dir()
                                                            .w_full()
                                                            .min_w_0()
                                                            .items_center()
                                                            .justify_between()
                                                            .gap(px(6.0))
                                                            .child(
                                                                h_dir()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .items_center()
                                                                    .flex_wrap()
                                                                    .gap(px(5.5))
                                                                    .child(
                                                                        lucide_svg("zap", 14.5)
                                                                            .flex_shrink_0()
                                                                            .text_color(if is_relay_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            }),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(pal.text_primary)
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "免登录一键直提",
                                                                                "No-Login Instant Submit",
                                                                            )),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .px(px(6.5))
                                                                            .py(px(1.5))
                                                                            .rounded(px(99.0))
                                                                            .flex_shrink_0()
                                                                            .bg(if is_relay_channel {
                                                                                pal.surface_bg
                                                                            } else {
                                                                                pal.control_track
                                                                            })
                                                                            .border_1()
                                                                            .border_color(if is_relay_channel {
                                                                                pal.accent_border
                                                                            } else {
                                                                                pal.border_hairline
                                                                            })
                                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                                            .font_weight(FontWeight::SEMIBOLD)
                                                                            .text_color(if is_relay_channel {
                                                                                pal.accent_text
                                                                            } else {
                                                                                pal.text_secondary
                                                                            })
                                                                            .child(i18n::t_or(
                                                                                "",
                                                                                "1 步 · 免账号",
                                                                                "1 Step · No Account",
                                                                            )),
                                                                    ),
                                                            )
                                                            .child(radio_dot(is_relay_channel)),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .line_height(px(17.0))
                                                            .text_color(pal.text_secondary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "无需 GitHub 账号与手动粘贴，经官方加密网关自动代建公开单",
                                                                "No GitHub account or manual paste — auto-creates a public issue via official encrypted relay",
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .min_w_0()
                                                            .pt(px(3.0))
                                                            .border_t_1()
                                                            .border_color(if is_relay_channel {
                                                                pal.accent_border
                                                            } else {
                                                                pal.divider
                                                            })
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if is_relay_channel {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(i18n::t_or(
                                                                "",
                                                                "无法自动收回复，如需跟进请填写下方联系方式",
                                                                "No auto-reply notifications; add contact info below if you want follow-up",
                                                            )),
                                                    ),
                                            ),
                                    )
                            })
                            // 4 态反馈类型
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "反馈类型", "Feedback Type")),
                                    )
                                    .child(
                                        segmented_track(pal).w_full().flex_wrap().children(fb_types.iter().map(|(tid, lbl_zh, lbl_en)| {
                                            let active = self.feedback_type == *tid;
                                            let next_t = *tid;
                                            segmented_item(
                                                SharedString::from(format!("fb-type-{tid}")),
                                                i18n::t_or("", lbl_zh, lbl_en),
                                                active,
                                                26.0,
                                                pal,
                                            )
                                            .flex_1()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.feedback_type = next_t;
                                                cx.notify();
                                            }))
                                        })),
                                    ),
                            )
                            // 问题标题（与详细说明二选一，留空自动取详细说明首句）
                            .child(
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(5.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "问题标题", "Title")),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "feedback.titleOptionalHint",
                                                        "留空时自动取详细说明首句",
                                                        "Auto-fills from description if left blank",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        Input::new(
                                            self.lazy_input(super::LazyInputSlot::FeedbackTitle),
                                        )
                                        .cleanable(true),
                                    ),
                            )
                            // 详细说明（Textarea 多行文本域）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "详细说明", "Description")),
                                    )
                                    .child(Textarea::new(&desc_area)),
                            )
                            // 独立复现步骤（Textarea 多行文本域）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "复现步骤（选填，建议按步骤编号）", "Steps to Reproduce (optional, numbered recommended)")),
                                    )
                                    .child(Textarea::new(&steps_area)),
                            )
                            // 联系方式（选免登录直提时智能强化引导）
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if is_relay_channel {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(if is_relay_channel {
                                                i18n::t_or(
                                                    "",
                                                    "联系方式（免登录推荐选填，便于跟进回复）",
                                                    "Contact (recommended for no-login follow-up)",
                                                )
                                            } else {
                                                i18n::t_or("", "联系方式（可选）", "Contact (optional)")
                                            }),
                                    )
                                    .child(Input::new(self.lazy_input(super::LazyInputSlot::FeedbackContact)).cleanable(true)),
                            )
                            // 多图附件画廊（最多 5 张，每张 <= 6 MB：本地多选 + 剪贴板追加 + Ctrl+V + 多图拖放 + 缩略图网格）
                            .child({
                                let at_limit = screenshots_count >= FEEDBACK_MAX_IMAGES;
                                let count_badge_label = fmt_bilingual(
                                    "已附 {{count}} / 5 张",
                                    "Attached {{count}} / 5",
                                    &[("count", &screenshots_count.to_string())],
                                );
                                let gallery_el: AnyElement = if screenshots.is_empty() {
                                    h_dir()
                                        .w_full()
                                        .px(px(10.0))
                                        .py(px(11.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .items_center()
                                        .justify_center()
                                        .gap(px(7.0))
                                        .child(lucide_svg("image", 14.5).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "可将多张 PNG / JPG / WebP 截图直接拖放至此，或按 Ctrl+V 粘贴（最多 5 张，单张 <= 6 MB）",
                                                    "Drag & drop PNG / JPG / WebP images here, or press Ctrl+V to paste (up to 5 images, <= 6 MB each)",
                                                )),
                                        )
                                        .into_any_element()
                                } else {
                                    let mut grid = v_flex().w_full().gap(px(8.0));
                                    for (row_idx, row_slice) in screenshots.chunks(3).enumerate() {
                                        let mut row = h_dir().w_full().gap(px(8.0));
                                        for (col_idx, item) in row_slice.iter().enumerate() {
                                            let abs_idx = row_idx * 3 + col_idx;
                                            let thumb_img = decode_feedback_data_uri_image_cached(&item.data_uri);
                                            let rm_tip = i18n::t_or("", "移除此截图", "Remove screenshot");
                                            let size_label = if item.size > 0 {
                                                format_bytes_human(item.size)
                                            } else {
                                                i18n::t_or_str("", "已就绪", "Ready")
                                            };
                                            let name_for_tip = item.name.clone();
                                            let card = v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .overflow_hidden()
                                                .child(
                                                    div()
                                                        .relative()
                                                        .w_full()
                                                        .h(px(72.0))
                                                        .bg(pal.control_track)
                                                        .overflow_hidden()
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .child(if let Some(t_img) = thumb_img {
                                                            img(ImageSource::Image(t_img))
                                                                .size_full()
                                                                .object_fit(ObjectFit::Cover)
                                                                .into_any_element()
                                                        } else {
                                                            lucide_svg("image", 18.0)
                                                                .text_color(pal.text_muted)
                                                                .into_any_element()
                                                        })
                                                        // 左上角序号微标 (#1..#5)
                                                        .child(
                                                            div()
                                                                .absolute()
                                                                .top(px(4.0))
                                                                .left(px(4.0))
                                                                .px(px(5.0))
                                                                .py(px(1.0))
                                                                .rounded(px(4.0))
                                                                .bg(hex_alpha(0x090C14, 0xB8))
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(Hsla::from(rgb(0xFFFFFF)))
                                                                .child(format!("#{}", abs_idx + 1)),
                                                        )
                                                        // 右上角独立移除按钮 ×
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("fb-rm-ss-{abs_idx}")))
                                                                .absolute()
                                                                .top(px(4.0))
                                                                .right(px(4.0))
                                                                .size(px(20.0))
                                                                .rounded(px(99.0))
                                                                .bg(hex_alpha(0x090C14, 0xC4))
                                                                .border_1()
                                                                .border_color(hsla(0.0, 0.0, 1.0, 0.22))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(move |s| s.bg(pal.danger))
                                                                .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    let mut next = load_feedback_screenshots(&this.ui_strings);
                                                                    if abs_idx < next.len() {
                                                                        let removed = next.remove(abs_idx);
                                                                        save_feedback_screenshots(&mut this.ui_strings, &next);
                                                                        this.toast_text = Some((
                                                                            fmt_bilingual(
                                                                                "已移除截图：{{name}}",
                                                                                "Removed screenshot: {{name}}",
                                                                                &[("name", &removed.name)],
                                                                            ),
                                                                            false,
                                                                        ));
                                                                        cx.notify();
                                                                    }
                                                                }))
                                                                .child(
                                                                    lucide_svg("x", 11.0)
                                                                        .text_color(Hsla::from(rgb(0xFFFFFF))),
                                                                ),
                                                        ),
                                                )
                                                .child(
                                                    v_flex()
                                                        .w_full()
                                                        .min_w_0()
                                                        .px(px(7.0))
                                                        .py(px(5.0))
                                                        .gap(px(1.0))
                                                        .items_start_dir()
                                                        .child(
                                                            div()
                                                                .id(SharedString::from(format!("fb-ss-name-{abs_idx}")))
                                                                .w_full()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .tooltip(move |w, cx| Tooltip::new(name_for_tip.clone()).build(w, cx))
                                                                .child(ltr_isolate(&item.name)),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(size_label),
                                                        ),
                                                );
                                            row = row.child(card);
                                        }
                                        for _ in row_slice.len()..3 {
                                            row = row.child(div().flex_1().min_w_0());
                                        }
                                        grid = grid.child(row);
                                    }
                                    grid.into_any_element()
                                };

                                v_flex()
                                    .id("fb-screenshot-dropzone")
                                    .p(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(8.0))
                                    .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                                        if paths.paths().is_empty() {
                                            return;
                                        }
                                        let mut items = load_feedback_screenshots(&this.ui_strings);
                                        let mut added_count = 0usize;
                                        let mut last_idx = items.len();
                                        let mut last_name = String::new();
                                        let mut skipped_limit = 0usize;
                                        let mut last_err: Option<String> = None;

                                        for path in paths.paths() {
                                            if items.len() >= FEEDBACK_MAX_IMAGES {
                                                skipped_limit += 1;
                                                continue;
                                            }
                                            match load_local_image_as_data_uri(path) {
                                                Ok((uri, name, sz)) => {
                                                    if let Ok((idx, final_name)) =
                                                        append_feedback_screenshot(&mut items, &name, sz, uri)
                                                    {
                                                        added_count += 1;
                                                        last_idx = idx;
                                                        last_name = final_name;
                                                    }
                                                }
                                                Err(err_msg) => {
                                                    last_err = Some(err_msg);
                                                }
                                            }
                                        }

                                        if added_count > 0 {
                                            save_feedback_screenshots(&mut this.ui_strings, &items);
                                            this.ui_strings.remove("fb_error");
                                            let msg = if added_count == 1 && skipped_limit == 0 && last_err.is_none() {
                                                fmt_bilingual(
                                                    "已添加第 {{index}} 张截图 ({{name}})",
                                                    "Added screenshot #{{index}} ({{name}})",
                                                    &[
                                                        ("index", &last_idx.to_string()),
                                                        ("name", &last_name),
                                                    ],
                                                )
                                            } else if skipped_limit > 0 || last_err.is_some() {
                                                fmt_bilingual(
                                                    "已拖放添加 {{added}} 张截图（当前 {{total}} / 5 张，部分文件因超限或格式不支持已略过）",
                                                    "Dropped {{added}} screenshots ({{total}} / 5 total; some files were skipped due to limits or unsupported format)",
                                                    &[
                                                        ("added", &added_count.to_string()),
                                                        ("total", &items.len().to_string()),
                                                    ],
                                                )
                                            } else {
                                                fmt_bilingual(
                                                    "已拖放添加 {{added}} 张截图（当前共 {{total}} / 5 张，最新：{{name}}）",
                                                    "Dropped {{added}} screenshots ({{total}} / 5 total; latest: {{name}})",
                                                    &[
                                                        ("added", &added_count.to_string()),
                                                        ("total", &items.len().to_string()),
                                                        ("name", &last_name),
                                                    ],
                                                )
                                            };
                                            this.toast_text = Some((msg, false));
                                        } else if skipped_limit > 0 {
                                            this.toast_text = Some((
                                                i18n::t_or_str(
                                                    "",
                                                    "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                    "Maximum of 5 screenshots reached; remove one before adding another",
                                                ),
                                                true,
                                            ));
                                        } else if let Some(err_msg) = last_err {
                                            this.ui_strings.insert("fb_error".into(), err_msg.clone());
                                            this.toast_text = Some((err_msg, true));
                                        }
                                        cx.notify();
                                    }))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        std_button(
                                                            "fb-pick-local-imgs",
                                                            i18n::t_or("", "选择本地图片", "Choose Local Images"),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .icon(t3k_btn_icon("folder-open"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let cur = load_feedback_screenshots(&this.ui_strings);
                                                            if cur.len() >= FEEDBACK_MAX_IMAGES {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                                        "Maximum of 5 screenshots reached; remove one before adding another",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            if !is_ipc_connected() {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "独立预览模式无法打开本地文件选择器，可直接拖放图片至此区域",
                                                                        "Cannot open native file picker in standalone preview; drag and drop images directly here instead",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            let remaining = FEEDBACK_MAX_IMAGES - cur.len();
                                                            this.fetch_rpc_into(
                                                                "__fb_pick_imgs",
                                                                "feedback.pickImageFiles",
                                                                json!({
                                                                    "maxCount": remaining,
                                                                    "maxBytes": FEEDBACK_MAX_IMAGE_BYTES,
                                                                }),
                                                                cx,
                                                            );
                                                        })),
                                                    )
                                                    .child(
                                                        std_button(
                                                            "fb-paste-clip-img",
                                                            i18n::t_or("", "从剪贴板粘贴 (Ctrl+V)", "Paste from Clipboard (Ctrl+V)"),
                                                            BTN_H_COMPACT,
                                                        )
                                                        .outline()
                                                        .icon(t3k_btn_icon("clipboard-list"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            let cur = load_feedback_screenshots(&this.ui_strings);
                                                            if cur.len() >= FEEDBACK_MAX_IMAGES {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "已附满 5 张截图，请先移除不需要的图片后再添加",
                                                                        "Maximum of 5 screenshots reached; remove one before adding another",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            if !is_ipc_connected() {
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str(
                                                                        "",
                                                                        "独立预览模式无法读取系统剪贴板图片",
                                                                        "Cannot read system clipboard image in standalone preview mode",
                                                                    ),
                                                                    true,
                                                                ));
                                                                cx.notify();
                                                                return;
                                                            }
                                                            this.fetch_rpc_into(
                                                                "__fb_clip_img",
                                                                "feedback.readClipboardImage",
                                                                json!({}),
                                                                cx,
                                                            );
                                                        })),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .flex_shrink_0()
                                                    .child(
                                                        div()
                                                            .px(px(8.0))
                                                            .py(px(2.0))
                                                            .rounded(px(99.0))
                                                            .flex_shrink_0()
                                                            .bg(if at_limit {
                                                                hex_alpha(0xD97706, if pal.dark { 0x2A } else { 0x18 })
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.control_track
                                                            })
                                                            .border_1()
                                                            .border_color(if at_limit {
                                                                hex_alpha(0xD97706, if pal.dark { 0x58 } else { 0x3D })
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_hairline
                                                            })
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if at_limit {
                                                                pal.warning
                                                            } else if screenshots_count > 0 {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            })
                                                            .child(count_badge_label),
                                                    )
                                                    .when(screenshots_count > 0, |row| {
                                                        row.child(
                                                            flat_trash_button(
                                                                "fb-clear-all-ss",
                                                                i18n::t_or("", "清空全部截图附件", "Clear all screenshot attachments"),
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                save_feedback_screenshots(&mut this.ui_strings, &[]);
                                                                clear_feedback_thumb_cache();
                                                                this.toast_text = Some((
                                                                    i18n::t_or_str("", "已清空全部截图附件", "Cleared all screenshot attachments"),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            })),
                                                        )
                                                    }),
                                            ),
                                    )
                                    .when(!screenshots.is_empty(), |box_el| {
                                        box_el.child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "也可直接按 Ctrl+V 粘贴截图或拖放更多图片（最多 5 张，每张 <= 6 MB）",
                                                    "You can also press Ctrl+V to paste or drag & drop more images (up to 5 images, <= 6 MB each)",
                                                )),
                                        )
                                    })
                                    .child(gallery_el)
                            })
                            // 脱敏日志开关 + 一键切入专注脱敏数据核验页按钮
                            .child(
                                h_dir()
                                    .pt(px(8.0))
                                    .border_t_1()
                                    .border_color(pal.divider)
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w(px(220.0))
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                Switch::new("fb-inc-logs")
                                                    .checked(self.feedback_include_logs)
                                                    .on_change(cx.listener(|this, checked, _, cx| {
                                                        this.feedback_include_logs = *checked;
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .items_start_dir()
                                                    .gap(px(1.0))
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .child(i18n::t_or("", "附带脱敏环境与最近 1000 行日志", "Include sanitized environment & last 1,000 log lines")),
                                                    )
                                                    .child(
                                                        div()
                                                            .w_full()
                                                            .whitespace_normal()
                                                            .text_start_dir()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::t_or("", "本地自动剔除个人目录、令牌与凭据，协助快速定位根因", "Automatically removes personal paths, tokens, and credentials locally to speed up root-cause analysis")),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            "fb-toggle-preview",
                                            if preview_loading {
                                                i18n::t_or("", "正在脱敏采集...", "Collecting & redacting...")
                                            } else {
                                                i18n::t_or("", "预览脱敏数据", "Preview Sanitized Data")
                                            },
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .disabled(preview_loading)
                                        .icon(t3k_btn_icon("eye"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str("", "独立预览模式无法实时采集本地脱敏预览", "Cannot collect live sanitized preview in standalone preview mode"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_flags.insert("fb_preview_loading".into(), true);
                                            this.ui_flags.insert("fb_preview_open".into(), true);
                                            let title = this.lazy_input(super::LazyInputSlot::FeedbackTitle).read(cx).value().trim().to_string();
                                            let desc = desc_for_preview.read(cx).value().trim().to_string();
                                            let steps = steps_for_preview.read(cx).value().trim().to_string();
                                            let contact = this.lazy_input(super::LazyInputSlot::FeedbackContact).read(cx).value().trim().to_string();
                                            let cur_shots = load_feedback_screenshots(&this.ui_strings);
                                            let (shots_arr, first_uri) = build_feedback_screenshots_payload(&cur_shots);
                                            this.fetch_rpc_into(
                                                "__fb_preview_res",
                                                "feedback.preview",
                                                json!({
                                                    "feedbackType": this.feedback_type,
                                                    "title": title,
                                                    "description": desc,
                                                    "stepsToReproduce": steps,
                                                    "contact": contact,
                                                    "includeLogs": this.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": shots_arr,
                                                }),
                                                cx,
                                            );
                                            cx.notify();
                                        })),
                                    ),
                            )
                            .into_any_element()
                    }),
            )
            // ── 底部固定操作栏（表单态显示） ──
            .when(!has_result, |col| {
                col.child(
                    h_dir()
                        .flex_shrink_0()
                        .pt(px(10.0))
                        .border_t_1()
                        .border_color(pal.divider)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            std_button("fb-gh-direct", i18n::t_or("", "前往 GitHub Issues", "Open GitHub Issues"), BTN_H_STANDARD)
                                .ghost()
                                .icon(t3k_btn_icon("external-link"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.invoke_host_action(
                                        "system.openUrl",
                                        json!({ "url": GITHUB_ISSUES_URL }),
                                        i18n::t_or_str("", "已打开 GitHub Issues 页面", "Opened GitHub Issues page"),
                                        cx,
                                    );
                                })),
                        )
                        .child(
                            h_dir()
                                .gap(px(8.0))
                                .flex_wrap()
                                .child(
                                    std_button("fb-cancel-btn", i18n::t_or("common.cancel", "取消", "Cancel"), BTN_H_STANDARD)
                                        .outline()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.clear_feedback_heavy_cache();
                                            this.active_modal = None;
                                            cx.notify();
                                        })),
                                )
                                .child({
                                    let (submit_icon, submit_label) = match flow_plan {
                                        FeedbackFlowPlan::RelaySingleStep => (
                                            "zap",
                                            if self.feedback_submitting {
                                                i18n::t_or("", "正在安全直提...", "Submitting securely...")
                                            } else {
                                                i18n::t_or("", "一键直提反馈", "Submit Instantly")
                                            },
                                        ),
                                        FeedbackFlowPlan::GithubTwoStep => (
                                            "file-archive",
                                            if self.feedback_submitting {
                                                i18n::t_or("", "正在脱敏打包...", "Redacting & bundling...")
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "生成脱敏包 · 下一步",
                                                    "Generate Bundle · Next",
                                                )
                                            },
                                        ),
                                        FeedbackFlowPlan::GithubSingleDirect => (
                                            "external-link",
                                            if self.feedback_submitting {
                                                i18n::t_or(
                                                    "",
                                                    "正在准备预填链接...",
                                                    "Preparing prefilled link...",
                                                )
                                            } else {
                                                i18n::t_or(
                                                    "",
                                                    "打开预填 GitHub Issue",
                                                    "Open Prefilled GitHub Issue",
                                                )
                                            },
                                        ),
                                    };
                                    let submit_channel = selected_channel.as_str();
                                    std_button("fb-submit-btn", submit_label, BTN_H_STANDARD)
                                        .primary()
                                        .disabled(self.feedback_submitting)
                                        .icon(t3k_btn_icon(submit_icon))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let title_input = this
                                                .lazy_input(super::LazyInputSlot::FeedbackTitle)
                                                .clone();
                                            let raw_title = title_input.read(cx).value().to_string();
                                            let desc = desc_for_submit.read(cx).value().trim().to_string();
                                            let title = match resolve_feedback_submission_title(&raw_title, &desc) {
                                                Ok(t) => t,
                                                Err(err_key) => {
                                                    let msg = i18n::t_or_str(
                                                        err_key,
                                                        "请至少填写「问题标题」或「详细说明」其中一项",
                                                        "Please fill in at least the Title or Description",
                                                    );
                                                    this.ui_strings.insert("fb_error".into(), msg.clone());
                                                    this.toast_text = Some((msg, true));
                                                    title_input.update(cx, |st, cx| st.focus(window, cx));
                                                    cx.notify();
                                                    return;
                                                }
                                            };
                                            if !is_ipc_connected() {
                                                this.toast_text = Some((
                                                    i18n::t_or_str("", "独立预览模式无法打包本地诊断日志", "Cannot bundle local diagnostic logs in standalone preview mode"),
                                                    true,
                                                ));
                                                cx.notify();
                                                return;
                                            }
                                            this.ui_strings.remove("fb_error");
                                            this.ui_flags.remove(FB_AUTO_OPENED_URL_KEY);
                                            this.ui_flags.remove(FB_ISSUE_OPENED_KEY);
                                            let steps = steps_for_submit.read(cx).value().trim().to_string();
                                            let contact = this.lazy_input(super::LazyInputSlot::FeedbackContact).read(cx).value().trim().to_string();
                                            let cur_shots = load_feedback_screenshots(&this.ui_strings);
                                            let (shots_arr, first_uri) = build_feedback_screenshots_payload(&cur_shots);
                                            let fb_type = if matches!(this.feedback_type, "bug" | "feature" | "performance" | "other") {
                                                this.feedback_type
                                            } else {
                                                "feature"
                                            };
                                            this.feedback_submitting = true;
                                            let q = this.pending_action_results.clone();
                                            let dirty = this.async_dirty.clone();
                                            call_rpc(
                                                "settings",
                                                "feedback.submit",
                                                json!({
                                                    "submitChannel": submit_channel,
                                                    "feedbackType": fb_type,
                                                    "title": title,
                                                    "description": desc,
                                                    "stepsToReproduce": steps,
                                                    "contact": contact,
                                                    "includeLogs": this.feedback_include_logs,
                                                    "screenshotDataUri": first_uri,
                                                    "screenshots": shots_arr,
                                                }),
                                                move |val| {
                                                    if let Ok(mut g) = q.lock() {
                                                        g.push(("_feedback_submit".to_string(), val));
                                                    }
                                                    dirty.store(true, Ordering::Release);
                                                },
                                            );
                                            cx.notify();
                                        }))
                                }),
                        ),
                )
            })
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 3. OnboardingModal — 5 步豪华全景向导（实时热键同步 + 场景展厅 + 外观层级）
    // ═════════════════════════════════════════════════════════════════════════
    fn resolve_live_onboarding_hotkey(&self, aliases: &[&str], fallback: &str) -> String {
        for item in &self.hotkeys_list {
            if let Some(n) = item.get("name").and_then(Value::as_str) {
                if aliases.iter().any(|a| n.eq_ignore_ascii_case(a)) {
                    let sc = item.get("shortcut").and_then(Value::as_str).unwrap_or("").trim();
                    if !sc.is_empty() {
                        return sc.to_string();
                    }
                }
            }
        }
        fallback.to_string()
    }

    fn complete_onboarding_and_close(
        &mut self,
        apply_appearance_choices: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if apply_appearance_choices {
            self.view_mode = self.onboarding_view_mode;
            self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
            self.theme_mode = self.onboarding_theme.clone();
            self.surface_material = self.onboarding_material;
            set_current_surface_material(self.onboarding_material);
            let dark = match self.theme_mode.as_str() {
                "dark" => true,
                "light" => false,
                _ => detect_system_dark_mode(),
            };
            self.set_appearance(dark, self.onboarding_accent.clone(), window, cx);
            if is_ipc_connected() {
                call_rpc_fire_and_forget(
                    "settings",
                    "config.set",
                    json!({ "key": "/settings/viewMode", "value": this_view_mode_str(self.view_mode) }),
                );
                call_rpc_fire_and_forget(
                    "settings",
                    "general.updateSettings",
                    json!({
                        "theme": self.theme_mode,
                        "accentColor": self.accent,
                        "surfaceMaterial": self.surface_material.as_str(),
                        "showOnboarding": false,
                    }),
                );
            }
        } else if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "general.updateSettings",
                json!({ "showOnboarding": false }),
            );
        }
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "config.set",
                json!({ "key": "/app/onboardingCompleted", "value": true }),
            );
        }
        self.active_modal = None;
        self.toast_text = Some((
            i18n::t_or_str(
                "",
                "新手引导已完成，随时可在左侧底部重开",
                "Onboarding complete. You can reopen it anytime from the bottom of the sidebar.",
            ),
            false,
        ));
        cx.notify();
    }

    fn render_onboarding_modal(
        &mut self,
        step: u8,
        pal: GpuiPalette,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        const TOTAL_STEPS: u8 = 5;
        let step_idx = (step as usize).min((TOTAL_STEPS - 1) as usize);
        let mono_font = resolved_mono_font_family(cx);
        let rtl = is_rtl();

        // 实时从 self.hotkeys_list 读取真实快捷键（按重要度与工作流关联性组织）
        let hk_search = self.resolve_live_onboarding_hotkey(&["Toggle Search", "Search"], "Alt+Space");
        let hk_clip = self.resolve_live_onboarding_hotkey(&["Toggle Clipboard", "Clipboard"], "Alt+V");
        let hk_cap = self.resolve_live_onboarding_hotkey(&["Screenshot", "Capture"], "F1");
        let hk_pin = self.resolve_live_onboarding_hotkey(&["Pin Paste", "Paste as Pin"], "F3");
        let hk_ocr = self.resolve_live_onboarding_hotkey(&["OCR", "Text OCR"], "Ctrl+Shift+O");
        let hk_tr = self.resolve_live_onboarding_hotkey(&["Translate Selection", "Quick Translate"], "Alt+X");
        let hk_rec = self.resolve_live_onboarding_hotkey(&["Record", "Screen Record"], "Ctrl+Shift+R");
        let hk_dlg = self.resolve_live_onboarding_hotkey(&["Dialog Quick Jump"], "Ctrl+G");
        let hk_q_next = self.resolve_live_onboarding_hotkey(&["Paste Queue Next"], "Alt+Q");
        let hk_q_rec = self.resolve_live_onboarding_hotkey(&["Toggle Paste Queue Recording"], "Alt+Shift+Q");
        let hk_snap = self.resolve_live_onboarding_hotkey(&["WindowKit: Open Layout Editor"], "Win+Shift+~");
        let hk_ws = self.resolve_live_onboarding_hotkey(&["WindowKit: Open Workspace Hub"], "Win+Ctrl+~");
        let hk_super = self.resolve_live_onboarding_hotkey(&["Super Panel", "Show Super Panel"], "Alt+Shift+Space");
        let hk_todo = self.resolve_live_onboarding_hotkey(&["Open To Do", "Toggle To Do"], "Alt+Shift+D");
        let hk_remote_flush = self
            .domains
            .get("remote")
            .and_then(|v| v.get("emergencyShortcut"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(String::from)
            .unwrap_or_else(|| "Ctrl+Alt+Backspace".to_string());

        let showcase_tab = self
            .ui_strings
            .get("ob_showcase_tab")
            .cloned()
            .unwrap_or_else(|| "windows".to_string());

        let ob_accent_canonical = normalize_accent_id(&self.onboarding_accent);
        let ob_accent_label =
            localized_accent_label(ob_accent_canonical, find_accent_spec(ob_accent_canonical).label_zh);

        // 弹窗内悬浮卡片衬底：全部接入单一事实源，严格随 5 档材质自适应（半透呈微晶光感、暖纸呈温润宣纸）
        let card_bg = pal.surface_bg;
        let inner_well_bg = pal.surface_elevated;
        let icon_tile_bg = pal.surface_elevated;
        let icon_tile_border = pal.border_subtle;

        // 居中画廊式页头辅助（Step 0 独立大标题零副标题，其余步骤大标题 + 克制居中副标题）
        let gallery_header = |title: SharedString, subtitle: Option<SharedString>| {
            v_flex()
                .w_full()
                .items_center()
                .text_center()
                .gap(px(6.0))
                .mb(px(if subtitle.is_some() { 18.0 } else { 26.0 }))
                .child(
                    div()
                        .text_size(px(if subtitle.is_some() { 22.5 } else { 25.5 }))
                        .font_weight(FontWeight::BOLD)
                        .text_color(pal.text_primary)
                        .child(title),
                )
                .when_some(subtitle, |col, sub| {
                    col.child(
                        div()
                            .max_w(px(620.0))
                            .text_size(px(crate::typography::TYPE_BODY))
                            .line_height(px(19.5))
                            .text_color(pal.text_muted)
                            .child(sub),
                    )
                })
        };

        let step_body: AnyElement = match step_idx {
            // ── Step 0: 严格对齐旗舰参考图 4×2 能力橱窗（纯白微晶图标盒 + 精准 8 大核心模块文案）──
            0 => {
                let cards: &[(&str, &str, &str, &str, &str)] = &[
                    (
                        "search",
                        "全能秒搜",
                        "Instant Search",
                        "文件、内容、书签、应用与命令一站聚合，毫秒级极速定位",
                        "Search files, content, bookmarks, apps, and commands in milliseconds",
                    ),
                    (
                        "camera",
                        "截图、贴图与原位翻译",
                        "Capture, Pin & Translate",
                        "智能标注贴图、长截图、多语离线 OCR、原位与全局划词翻译",
                        "Smart annotation pins, scrolling capture, offline OCR, and in-place translation",
                    ),
                    (
                        "mouse",
                        "全局手势与边缘控制",
                        "Gestures & Screen Edges",
                        "自定义鼠标手势、边缘触发与 Lua 脚本扩展，内置专业软件右键避让",
                        "Custom mouse gestures, screen-edge triggers, Lua automation, and app exclusions",
                    ),
                    (
                        "list-ordered",
                        "持久化剪贴板与粘贴队列",
                        "Clipboard & Paste Queue",
                        "跨重启不丢失，支持 Alt+Q 顺序接力粘贴、多行拆弹与 Tab 自动连填表单",
                        "Persistent across restarts with Alt+Q sequential paste, multi-line split, and Tab auto-fill",
                    ),
                    (
                        "layout-grid",
                        "磁吸分屏与工作区快照",
                        "Snap Zones & Workspaces",
                        "拖窗按 Shift 磁吸分屏、一键捕获/恢复整套桌面工作区与增强 Alt+Tab",
                        "Hold Shift while dragging to snap windows, restore workspace layouts, and enhanced Alt+Tab",
                    ),
                    (
                        "folder-symlink",
                        "文件对话框快跳",
                        "Dialog Quick Jump",
                        "打开/保存框按 Ctrl+G 一键直达目录，支持内嵌即搜与路径记忆",
                        "Press Ctrl+G in Open/Save dialogs to jump straight to favorite and recent folders",
                    ),
                    (
                        "video",
                        "电影级自动运镜录屏",
                        "Cinematic Screen Recording",
                        "点击自动平滑推拉、音轨波形剪辑与一键导出高清 MP4/GIF",
                        "Auto-zoom cursor tracking, audio waveform trim, and crisp MP4/GIF export",
                    ),
                    (
                        "cast",
                        "演示放大与远控守护",
                        "Presentation & Remote Guard",
                        "双击 Ctrl 电影级交互放大、聚光灯、按键回显与远控防卡键",
                        "Double-tap Ctrl for interactive zoom, spotlight, keycast HUD, and stuck-key guard",
                    ),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(i18n::t_or("", "欢迎使用 Tools3000", "Welcome to Tools3000"), None))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(812.0))
                            .gap(px(11.0))
                            .children((0..2).map(|row_i| {
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .gap(px(11.0))
                                    .items_stretch()
                                    .children((0..4).map(|col_i| {
                                        let idx = row_i * 4 + col_i;
                                        let (ic, title_zh, title_en, desc_zh, desc_en) = cards[idx];
                                        v_flex()
                                            .id(SharedString::from(format!("ob-feat-{idx}")))
                                            .flex_1()
                                            .min_w_0()
                                            .min_h(px(158.0))
                                            .px(px(9.0))
                                            .py(px(15.0))
                                            .rounded(px(13.0))
                                            .bg(card_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .shadow(card_shadows(pal.dark))
                                            .items_center()
                                            .justify_center()
                                            .text_center()
                                            .gap(px(8.5))
                                            .hover(move |s| {
                                                s.border_color(pal.accent_border).bg(if pal.dark {
                                                    pal.wash_strong
                                                } else {
                                                    pal.surface_elevated
                                                })
                                            })
                                            // 复刻参考图纯白微晶立体小方盒（细腻描边 + 轻影 + 主题色精致矢量图标）
                                            .child(
                                                div()
                                                    .size(px(36.0))
                                                    .rounded(px(9.5))
                                                    .bg(icon_tile_bg)
                                                    .border_1()
                                                    .border_color(icon_tile_border)
                                                    .shadow(pill_shadows(pal.dark))
                                                    .flex_shrink_0()
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(lucide_svg(ic, 18.5).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", title_zh, title_en)),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(18.0))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or("", desc_zh, desc_en)),
                                            )
                                    }))
                            })),
                    )
                    .into_any_element()
            }
            // ── Step 1: 按重要度与工作流关联性编排的 2×6 核心快捷键矩阵 + 逼真 3D 实体机械键帽 ──
            1 => {
                let rows: Vec<(&str, u32, u32, SharedString, String)> = vec![
                    ("search", 0x2563EB, 0x60A5FA, i18n::t_or("", "全局快速搜索", "Global Quick Search"), hk_search.clone()),
                    ("clipboard-list", 0x0284C7, 0x38BDF8, i18n::t_or("", "历史剪贴板", "Clipboard History"), hk_clip.clone()),
                    ("camera", 0x16A34A, 0x4ADE80, i18n::t_or("", "区域截图与标注", "Region Capture & Annotate"), hk_cap.clone()),
                    ("pin", 0xEA580C, 0xFB923C, i18n::t_or("", "剪贴板直接贴图", "Pin Clipboard to Screen"), hk_pin.clone()),
                    ("scan-text", 0xDB2777, 0xF472B6, i18n::t_or("", "离线文字识别 (OCR)", "Offline Text OCR"), hk_ocr.clone()),
                    ("globe", 0x0891B2, 0x22D3EE, i18n::t_or("", "划词 / 原位翻译", "Selection / In-Place Translate"), hk_tr.clone()),
                    ("video", 0xD97706, 0xFBBF24, i18n::t_or("", "电影级区域录屏", "Cinematic Region Recorder"), hk_rec.clone()),
                    ("folder-symlink", 0xCA8A04, 0xFCD34D, i18n::t_or("", "文件对话框快跳", "Dialog Quick Jump"), hk_dlg.clone()),
                    ("play", 0xE11D48, 0xFB7185, i18n::t_or("", "粘贴队列 · 连续录制", "Paste Queue · Record"), hk_q_rec.clone()),
                    ("list-ordered", 0x059669, 0x34D399, i18n::t_or("", "粘贴队列 · 顺序粘贴", "Paste Queue · Paste Next"), hk_q_next.clone()),
                    ("layout-grid", 0x4F46E5, 0x818CF8, i18n::t_or("", "磁吸分屏 · 布局编辑", "Snap Zones · Layout Editor"), hk_snap.clone()),
                    ("app-window", 0x7C3AED, 0xA78BFA, i18n::t_or("", "工作区快照面板", "Workspace Snapshot Hub"), hk_ws.clone()),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(
                        i18n::t_or("", "核心快捷键一图掌握", "Essential Shortcuts at a Glance"),
                        Some(i18n::t_or(
                            "",
                            "按日常高频与工作流顺序排列，所有键位实时同步自您的真实配置，随时可在「快捷键一览」调整",
                            "Ordered by daily workflow frequency and synced live with your configuration; customize anytime in Shortcuts",
                        )),
                    ))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(768.0))
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap(px(8.5))
                                    .children((0..6).map(|r_i| {
                                        let render_cell = |idx: usize| {
                                            let (ic, l_hex, d_hex, ref lbl, ref combo) = rows[idx];
                                            let (fg, _) = onboarding_chromatic(l_hex, d_hex, pal);
                                            h_dir()
                                                .id(SharedString::from(format!("ob-hk-{idx}")))
                                                .flex_1()
                                                .min_w_0()
                                                .h(px(42.0))
                                                .px(px(13.0))
                                                .rounded(px(10.5))
                                                .bg(card_bg)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .shadow(card_shadows(pal.dark))
                                                .hover(move |s| {
                                                    s.border_color(pal.accent_border).bg(pal.accent_soft)
                                                })
                                                .items_center()
                                                .justify_between()
                                                .gap(px(10.0))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .gap(px(8.5))
                                                        .items_center()
                                                        .child(lucide_svg(ic, 15.0).flex_shrink_0().text_color(fg))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .truncate()
                                                                .text_start_dir()
                                                                .text_size(px(crate::typography::TYPE_BODY))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(lbl.clone()),
                                                        ),
                                                )
                                                .child(div().flex_shrink_0().child(physical_keycap(combo, mono_font.clone(), pal)))
                                        };
                                        h_dir()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(10.0))
                                            .child(render_cell(r_i * 2))
                                            .child(render_cell(r_i * 2 + 1))
                                    })),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(14.0))
                                    .py(px(9.5))
                                    .rounded(px(11.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.5))
                                            .items_center()
                                            .child(lucide_svg("search", 13.5).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "全能搜索前缀语法", "Search Prefix Syntax")),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .flex_wrap()
                                            .child(physical_syntax_keycap("app:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("bm:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("cmd:", false, mono_font.clone(), pal))
                                            .child(physical_syntax_keycap("content:", false, mono_font.clone(), pal))
                                            .child(div().text_size(px(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("+"))
                                            .child(physical_syntax_keycap("Space", true, mono_font.clone(), pal))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or("", "QuickLook 预览", "QuickLook Preview")),
                                            ),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            // ── Step 2: 手势与高频场景双翼实战展厅（分屏工作区 / 粘贴队列 / 演示与远控 / 动作流与待办）──
            2 => {
                let gestures: &[(&str, &str, &str)] = &[
                    ("↓", "最小化窗口", "Minimize"),
                    ("↑", "最大化窗口", "Maximize"),
                    ("←", "后退页面", "Back"),
                    ("→", "前进页面", "Forward"),
                    ("↓ →", "关闭标签页", "Close Tab"),
                    ("→ ↓", "恢复关闭标签", "Reopen Tab"),
                ];
                let tab_items: Vec<(&str, u32, u32, SharedString, Option<String>)> = match showcase_tab.as_str() {
                    "queue" => vec![
                        ("play", 0xE11D48, 0xFB7185, i18n::t_or("", "开启连续录制后，多次 Ctrl+C 将自动按顺序排队装弹", "Enable recording and repeated Ctrl+C copies are queued sequentially"), Some(hk_q_rec.clone())),
                        ("list-ordered", 0x059669, 0x34D399, i18n::t_or("", "在目标表单逐条顺序粘贴，普通 Ctrl+V 完全不受影响", "Paste items one by one into target forms without affecting regular Ctrl+V"), Some(hk_q_next.clone())),
                        ("layers", 0x0284C7, 0x38BDF8, i18n::t_or("", "剪贴板支持多行文本一键拆弹入队，悬浮胶囊点击「Tab 连填」自动跳格", "Split multi-line text into queue items and click Tab Fill to auto-advance fields"), None),
                        ("sparkles", 0xD97706, 0xFBBF24, i18n::t_or("", "零抢焦点悬浮胶囊实时预览下一条，点击红标 REC 随时停录或清空", "Non-focus floating pill previews the next item; click REC to stop or clear anytime"), None),
                    ],
                    "present" => vec![
                        ("sparkles", 0x0284C7, 0x38BDF8, i18n::t_or("", "双击 Ctrl 启动交互式屏幕放大或聚光灯聚焦，放大态仍可正常打字", "Double-tap Ctrl for interactive screen zoom or spotlight while keeping full typing"), Some("Double+Ctrl".into())),
                        ("keyboard", 0x7C3AED, 0xA78BFA, i18n::t_or("", "内置原生按键回显 HUD 与三键分色水波纹，教学演示更直观", "Built-in native Keycast HUD and color-coded mouse ripples make demos crystal clear"), None),
                        ("cast", 0x4F46E5, 0x818CF8, i18n::t_or("", "远控客户端（RDP / RustDesk / ToDesk / 向日葵）获焦时自动让出热键", "Automatically yields hotkeys when remote desktop clients (RDP / RustDesk / ToDesk) are focused"), None),
                        ("rotate-ccw", 0xDC2626, 0xF87171, i18n::t_or("", "修饰键卡死时一键 11 通道应急冲刷释放全部卡键状态", "One-key 11-channel emergency flush immediately releases any stuck modifier keys"), Some(hk_remote_flush.clone())),
                    ],
                    "workflows" => vec![
                        ("zap", 0x7C3AED, 0xA78BFA, i18n::t_or("", "超级动作面板：选中文字或文件一键呼出动作流，支持无弹窗原位翻译替换", "Super Panel: trigger action flows on selected text or files, including in-place translation"), Some(hk_super.clone())),
                        ("sliders-horizontal", 0x0067C0, 0x60A5FA, i18n::t_or("", "自由编排工作流：将截图、OCR、翻译、短语与系统命令按快捷键或手势任意串联", "Custom Workflows: chain capture, OCR, translate, snippets, and commands via hotkeys or gestures"), None),
                        ("square-check", 0x059669, 0x34D399, i18n::t_or("", "独立任务栏待办：原生纯 Rust + WAL 零丢失存储，支持我的一天、循环与子步骤", "Standalone Taskbar To Do: native Rust + WAL storage with My Day, recurrence, and subtasks"), Some(hk_todo.clone())),
                        ("download", 0xD97706, 0xFBBF24, i18n::t_or("", "Microsoft To Do 一键无损迁移：自动探测本机数据库，100% 保留清单与任务原序", "One-click lossless migration from Microsoft To Do preserving all lists and task ordering"), None),
                    ],
                    // 默认首发「分屏与工作区」，紧承首页核心能力矩阵
                    _ => vec![
                        ("layout-grid", 0x4F46E5, 0x818CF8, i18n::t_or("", "拖窗时按住 Shift 或右键磁吸分区，随时定制多屏网格布局", "Hold Shift or right-click while dragging windows to snap into custom multi-monitor zones"), Some(hk_snap.clone())),
                        ("app-window", 0x7C3AED, 0xA78BFA, i18n::t_or("", "一键快照当前打开应用与窗口排布，随时整套恢复桌面工作区", "Capture open apps and window layouts into workspace snapshots and restore in one click"), Some(hk_ws.clone())),
                        ("layers", 0x0284C7, 0x38BDF8, i18n::t_or("", "Quick Switch 增强 Alt+Tab 支持拼音搜窗、置顶、透明度与托盘收纳", "Quick Switch upgrades Alt+Tab with fuzzy window search, always-on-top, opacity, and tray dock"), None),
                        ("zap", 0x059669, 0x34D399, i18n::t_or("", "独立纯 Rust 引擎仅占约 1 MB，停用即零后台开销", "Standalone pure-Rust engine takes ~1 MB RAM and zero overhead when disabled"), None),
                    ],
                };

                v_flex()
                    .w_full()
                    .items_center()
                    .child(gallery_header(
                        i18n::t_or("", "手势操控与高频场景实战", "Gestures & High-Frequency Workflows"),
                        Some(i18n::t_or(
                            "",
                            "按住鼠标右键划动手势，并在右侧探索分屏工作区、粘贴队列、演示远控与动作流待办",
                            "Hold the right mouse button to draw gestures, and explore snap zones, paste queue, presentation, and workflows",
                        )),
                    ))
                    .child(
                        h_dir()
                            .w_full()
                            .max_w(px(796.0))
                            .gap(px(14.0))
                            .items_stretch()
                            // 左翼：鼠标手势 2×3 精致横向胶囊 + 浅蓝边缘滚轮提示
                            .child(
                                v_flex()
                                    .w(px(302.0))
                                    .flex_shrink_0()
                                    .p(px(15.0))
                                    .rounded(px(14.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(card_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .pb(px(8.0))
                                            .border_b_1()
                                            .border_color(pal.divider)
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(lucide_svg("mouse", 15.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or("", "右键高频鼠标手势", "Right-Click Mouse Gestures")),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .gap(px(7.5))
                                            .children((0..3).map(|ri| {
                                                let g_card = |(arrow, lbl_zh, lbl_en): (&'static str, &'static str, &'static str)| {
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .px(px(8.0))
                                                        .py(px(7.0))
                                                        .rounded(px(9.0))
                                                        .bg(inner_well_bg)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .items_center()
                                                        .gap(px(8.0))
                                                        .child(
                                                            div()
                                                                .size(px(28.0))
                                                                .rounded(px(7.0))
                                                                .bg(pal.accent_soft)
                                                                .flex_shrink_0()
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::BOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(ltr_isolate(arrow)),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .whitespace_normal()
                                                                .text_start_dir()
                                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .child(i18n::t_or("", lbl_zh, lbl_en)),
                                                        )
                                                };
                                                h_dir()
                                                    .gap(px(7.5))
                                                    .child(g_card(gestures[ri * 2]))
                                                    .child(g_card(gestures[ri * 2 + 1]))
                                            })),
                                    )
                                    .child(
                                        h_dir()
                                            .mt(px(2.0))
                                            .p(px(10.0))
                                            .rounded(px(10.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .gap(px(8.0))
                                            .items_start()
                                            .child(lucide_svg("sliders-horizontal", 14.0).flex_shrink_0().text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(17.5))
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "屏幕左右边缘滚动滚轮：直接调节系统音量或外接显示器硬件亮度",
                                                        "Scroll at the left/right screen edges to adjust system volume or external monitor brightness",
                                                    )),
                                            ),
                                    ),
                            )
                            // 右翼：4 联场景实战展厅（分屏工作区 / 粘贴队列 / 演示与远控 / 动作流与待办）
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .p(px(15.0))
                                    .rounded(px(14.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(card_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .child(
                                        segmented_track(pal).w_full().flex_wrap().children(
                                            [
                                                ("windows", "分屏工作区", "Workspaces"),
                                                ("queue", "粘贴队列", "Paste Queue"),
                                                ("present", "演示与远控", "Present & Remote"),
                                                ("workflows", "动作流与待办", "Flows & To Do"),
                                            ]
                                            .into_iter()
                                            .map(|(tid, lbl_zh, lbl_en)| {
                                                let active = showcase_tab == tid;
                                                let nt = tid.to_string();
                                                segmented_item(
                                                    SharedString::from(format!("ob-sc-{tid}")),
                                                    i18n::t_or("", lbl_zh, lbl_en),
                                                    active,
                                                    26.0,
                                                    pal,
                                                )
                                                .flex_1()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("ob_showcase_tab".into(), nt.clone());
                                                    cx.notify();
                                                }))
                                            }),
                                        ),
                                    )
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .min_w_0()
                                            .gap(px(7.5))
                                            .children(tab_items.into_iter().map(|(ic, l_hex, d_hex, txt, kbd_opt)| {
                                                let (fg, bg_tint) = onboarding_chromatic(l_hex, d_hex, pal);
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px(px(10.0))
                                                    .py(px(8.5))
                                                    .rounded(px(9.5))
                                                    .bg(inner_well_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .gap(px(9.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        h_dir()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(9.0))
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .size(px(26.0))
                                                                    .rounded(px(7.0))
                                                                    .bg(bg_tint)
                                                                    .flex_shrink_0()
                                                                    .flex()
                                                                    .items_center()
                                                                    .justify_center()
                                                                    .child(lucide_svg(ic, 13.5).text_color(fg)),
                                                            )
                                                            .child(
                                                                div()
                                                                    .flex_1()
                                                                    .min_w_0()
                                                                    .whitespace_normal()
                                                                    .text_start_dir()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .line_height(px(17.5))
                                                                    .text_color(pal.text_primary)
                                                                    .child(txt),
                                                            ),
                                                    )
                                                    .when_some(kbd_opt, |row, combo| {
                                                        row.child(div().flex_shrink_0().child(physical_keycap(&combo, mono_font.clone(), pal)))
                                                    })
                                            })),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
            // ── Step 3: 定制您的专属工作区（居中画廊风：视图层级 + 迷你窗口主题预览 + 5 档材质 + 6 色强调色）──
            3 => v_flex()
                .w_full()
                .items_center()
                .child(
                    v_flex()
                        .w_full()
                        .items_center()
                        .text_center()
                        .gap(px(5.0))
                        .mb(px(14.0))
                        .child(
                            div()
                                .text_size(px(crate::typography::TYPE_DISPLAY))
                                .font_weight(FontWeight::BOLD)
                                .text_color(pal.text_primary)
                                .child(i18n::t_or("", "定制您的专属工作区", "Personalize Your Workspace")),
                        )
                        .child(
                            div()
                                .max_w(px(620.0))
                                .text_size(px(crate::typography::TYPE_BODY))
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "视图层级仅控制设置项展示详略，绝不擅自开关您已启用或停用的任何功能模块",
                                    "View density only adjusts how many settings are shown and never toggles your enabled modules",
                                )),
                        ),
                )
                .child(
                    v_flex()
                        .w_full()
                        .max_w(px(760.0))
                        .gap(px(9.5))
                        // 1. 视图层级 3 联居中卡
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(10.0))
                                .items_stretch()
                                .children(
                                    [
                                        (SettingsViewMode::Simple, "sparkles", "简洁模式", "Simple", "仅展示核心开关与热键，隐藏进阶参数", "Core switches and shortcuts only"),
                                        (SettingsViewMode::Standard, "sliders-horizontal", "标准模式 · 推荐", "Standard · Recommended", "兼顾日常高效配置与进阶调优选项", "Balanced daily controls and tuning options"),
                                        (SettingsViewMode::Advanced, "layers", "高级模式", "Advanced", "直接展开全部 190+ 项底层精细参数", "Expose all 190+ advanced parameters"),
                                    ]
                                    .into_iter()
                                    .map(|(vm, ic, title_zh, title_en, desc_zh, desc_en)| {
                                        let active = self.onboarding_view_mode == vm;
                                        v_flex()
                                            .id(SharedString::from(format!("ob-vm-{}", vm.as_str())))
                                            .flex_1()
                                            .min_w_0()
                                            .px(px(12.0))
                                            .py(px(10.5))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(card_bg)
                                            .shadow(pill_shadows(pal.dark))
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.accent_border))
                                            })
                                            .items_center()
                                            .text_center()
                                            .gap(px(5.0))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.onboarding_view_mode = vm;
                                                cx.notify();
                                            }))
                                            .child(
                                                h_dir()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg(ic, 14.5).text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_BODY))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .child(i18n::t_or("", title_zh, title_en)),
                                                    )
                                                    .when(active, |r| {
                                                        r.child(lucide_svg("check", 13.5).text_color(pal.accent_text))
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                    .line_height(px(16.5))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or("", desc_zh, desc_en)),
                                            )
                                    }),
                                ),
                        )
                        // 2. 迷你窗口可视化主题预览 3 联卡
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(px(10.0))
                                .children(
                                    [
                                        ("system", "跟随系统", "System"),
                                        ("light", "浅色瓷白", "Light"),
                                        ("dark", "深色曜石", "Dark"),
                                    ]
                                    .into_iter()
                                    .map(|(tid, label_zh, label_en)| {
                                        let active = self.onboarding_theme == tid;
                                        let next_t = tid.to_string();
                                        let preview_half = |is_dark_half: bool| {
                                            h_flex()
                                                .flex_1()
                                                .h_full()
                                                .bg(rgb(if is_dark_half { 0x13151B } else { 0xFAFAFC }))
                                                .child(
                                                    v_flex()
                                                        .w(px(26.0))
                                                        .h_full()
                                                        .p(px(5.0))
                                                        .gap(px(3.5))
                                                        .bg(rgb(if is_dark_half { 0x0E1014 } else { 0xF2F3F6 }))
                                                        .child(div().h(px(3.5)).w(px(12.0)).rounded(px(2.0)).bg(pal.accent))
                                                        .child(div().h(px(3.0)).w(px(14.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x2F3340 } else { 0xD4D7DF })))
                                                        .child(div().h(px(3.0)).w(px(10.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x2F3340 } else { 0xD4D7DF }))),
                                                )
                                                .child(
                                                    v_flex()
                                                        .flex_1()
                                                        .p(px(5.5))
                                                        .gap(px(4.5))
                                                        .child(div().h(px(3.5)).w(px(34.0)).rounded(px(2.0)).bg(rgb(if is_dark_half { 0x3B4050 } else { 0xCDD3DC })))
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .w_full()
                                                                .rounded(px(4.0))
                                                                .bg(rgb(if is_dark_half { 0x1A1D25 } else { 0xFFFFFF }))
                                                                .border_1()
                                                                .border_color(rgb(if is_dark_half { 0x2B303D } else { 0xE5E7EB })),
                                                        ),
                                                )
                                        };
                                        v_flex()
                                            .id(SharedString::from(format!("ob-theme-{tid}")))
                                            .flex_1()
                                            .min_w_0()
                                            .p(px(9.0))
                                            .rounded(px(12.0))
                                            .cursor_pointer()
                                            .bg(card_bg)
                                            .shadow(pill_shadows(pal.dark))
                                            .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(pal.border_subtle)
                                                    .hover(move |s| s.border_color(pal.accent_border))
                                            })
                                            .items_center()
                                            .gap(px(6.5))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.onboarding_theme = next_t.clone();
                                                let dark = match next_t.as_str() {
                                                    "dark" => true,
                                                    "light" => false,
                                                    _ => detect_system_dark_mode(),
                                                };
                                                this.theme_mode = next_t.clone();
                                                this.set_appearance(dark, this.onboarding_accent.clone(), window, cx);
                                            }))
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .h(px(44.0))
                                                    .rounded(px(7.0))
                                                    .overflow_hidden()
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .when(tid == "system", |r| r.child(preview_half(false)).child(preview_half(true)))
                                                    .when(tid == "light", |r| r.child(preview_half(false)))
                                                    .when(tid == "dark", |r| r.child(preview_half(true))),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .when(active, |r| {
                                                        r.child(lucide_svg("square-check", 13.0).text_color(pal.accent_text))
                                                    })
                                                    .child(
                                                        div()
                                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(if active { pal.accent_text } else { pal.text_primary })
                                                            .child(i18n::t_or("", label_zh, label_en)),
                                                    ),
                                            )
                                    }),
                                ),
                        )
                        // 3. 表面材质 5 档实时切换条
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(15.0))
                                .py(px(8.5))
                                .rounded(px(12.0))
                                .bg(card_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow(pill_shadows(pal.dark))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .flex_shrink_0()
                                        .child(lucide_svg("layers", 14.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or("", "窗口表面材质", "Window Material")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.5))
                                        .items_center()
                                        .flex_wrap()
                                        .children(MATERIAL_PRESETS.iter().map(|spec| {
                                            let active = self.onboarding_material == spec.material;
                                            let next_m = spec.material;
                                            let tip_s = localized_material_desc(spec.material);
                                            h_dir()
                                                .id(SharedString::from(format!("ob-mat-{}", spec.id)))
                                                .h(px(26.0))
                                                .px(px(10.0))
                                                .rounded(px(7.0))
                                                .cursor_pointer()
                                                .items_center()
                                                .gap(px(4.5))
                                                .when(active, |el| {
                                                    el.bg(pal.accent_soft)
                                                        .border_1()
                                                        .border_color(pal.accent_border)
                                                })
                                                .when(!active, |el| {
                                                    el.bg(inner_well_bg)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .hover(move |s| s.border_color(pal.accent_border))
                                                })
                                                .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.onboarding_material = next_m;
                                                    this.set_surface_material(next_m, window, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .whitespace_nowrap()
                                                        .text_size(px(crate::typography::TYPE_CAPTION))
                                                        .font_weight(if active {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        })
                                                        .text_color(if active {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .child(localized_material_label(spec.material)),
                                                )
                                        })),
                                ),
                        )
                        // 4. 主题强调色胶囊条（6 款现代宝石色）
                        .child(
                            h_dir()
                                .w_full()
                                .px(px(15.0))
                                .py(px(8.5))
                                .rounded(px(12.0))
                                .bg(card_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .shadow(pill_shadows(pal.dark))
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("palette", 14.0).text_color(pal.accent_text))
                                        .child(
                                            div()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(i18n::t_or("", "全局主题强调色（点击实时预览）", "Accent Color (click to preview live)")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(7.0))
                                        .items_center()
                                        .children(ACCENT_PRESETS.iter().map(|spec| {
                                            let active = ob_accent_canonical == spec.id;
                                            let aid = spec.id.to_string();
                                            let dot_color = crate::theme_bridge::calibrated_rgb(spec.swatch_hex);
                                            let tip_s = localized_accent_label(spec.id, spec.label_zh);
                                            div()
                                                .id(SharedString::from(format!("ob-acc-{}", spec.id)))
                                                .size(px(26.0))
                                                .rounded(px(99.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .when(active, |el| el.border_2().border_color(dot_color))
                                                .when(!active, |el| {
                                                    el.border_1()
                                                        .border_color(gpui_kit::transparent_black())
                                                        .hover(move |s| s.border_color(pal.border_strong))
                                                })
                                                .tooltip(move |w, cx| Tooltip::new(tip_s.clone()).build(w, cx))
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.onboarding_accent = aid.clone();
                                                    this.set_appearance(this.dark, aid.clone(), window, cx);
                                                }))
                                                .child(div().size(px(18.0)).rounded(px(99.0)).bg(dot_color))
                                        }))
                                        .child(
                                            div()
                                                .when(rtl, |d| d.pr(px(4.0)))
                                                .when(!rtl, |d| d.pl(px(4.0)))
                                                .text_size(px(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(ob_accent_label),
                                        ),
                                ),
                        ),
                )
                .into_any_element(),
            // ── Step 4: 仪式感收尾（68px 强调色光环主徽章 + 居中大标题 + 4 条精致居中胶囊贴士）──
            _ => {
                let tips: &[(&str, &str, &str)] = &[
                    (
                        "square-check",
                        "可将「Tools3000 To Do」固定到任务栏独立使用，或一键无损导入 Microsoft To Do 历史清单",
                        "Pin Tools3000 To Do to the taskbar for standalone use, or migrate Microsoft To Do lists losslessly in one click",
                    ),
                    (
                        "zap",
                        "在「动作流与超级面板」自由串联截图、OCR、原位翻译替换与键盘/手势触发，打造专属效率流",
                        "Chain capture, OCR, in-place translation, and hotkey/gesture triggers in Workflows & Super Panel",
                    ),
                    (
                        "image",
                        "在「Picasa 看图器」一键设为默认看图工具；在任意应用键入 ;date 或 ;now 瞬间展开短语",
                        "Set Picasa Viewer as your default image viewer in one click, or type ;date / ;now anywhere to expand text snippets",
                    ),
                    (
                        "cloud",
                        "所有功能模块均可在「功能模块」或托盘随时单独开关（停用零占用），并支持三通道加密云备份",
                        "Toggle any module individually in Modules or tray (zero overhead when off) with encrypted multi-channel cloud backup",
                    ),
                ];
                v_flex()
                    .w_full()
                    .items_center()
                    .text_center()
                    // 标志性圆形微光主视觉徽章
                    .child(
                        div()
                            .size(px(82.0))
                            .rounded(px(99.0))
                            .bg(pal.accent_soft)
                            .mb(px(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(64.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent)
                                    .shadow(floating_shadows(pal.dark))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("sparkles", 28.0).text_color(pal.on_accent)),
                            ),
                    )
                    .child(gallery_header(
                        i18n::t_or("", "一切就绪，开始高效体验", "All Set — Ready to Boost Your Workflow"),
                        Some(i18n::t_or("", "掌握这 4 条开箱实用小贴士，让每天的桌面操作快人一步", "Four quick tips to get the most out of Tools3000 right away")),
                    ))
                    .child(
                        v_flex()
                            .w_full()
                            .max_w(px(620.0))
                            .gap(px(9.0))
                            .children(tips.iter().map(|(ic, text_zh, text_en)| {
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(15.0))
                                    .py(px(10.5))
                                    .rounded(px(11.0))
                                    .bg(card_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .shadow(pill_shadows(pal.dark))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg(ic, 15.5).flex_shrink_0().text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .line_height(px(18.0))
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", text_zh, text_en)),
                                    )
                            })),
                    )
                    .into_any_element()
            }
        };

        div()
            .relative()
            .w_full()
            .h(px(596.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            // 1. 顶部温润径向氛围光晕层（底层非交互）
            .child(onboarding_top_ambient_glow(pal))
            // 2. 逻辑右上角（RTL 下左上角）悬浮极简「跳过引导」（终页已有主行动钮，自动隐藏）
            .when(step_idx + 1 < TOTAL_STEPS as usize, |root| {
                root.child(
                    div()
                        .absolute()
                        .top(px(14.0))
                        .when(rtl, |d| d.left(px(18.0)))
                        .when(!rtl, |d| d.right(px(18.0)))
                        .child(
                            std_button("ob-skip-btn", i18n::t_or("", "跳过引导", "Skip"), BTN_H_COMPACT)
                                .ghost()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.complete_onboarding_and_close(false, window, cx);
                                })),
                        ),
                )
            })
            // 3. 居中画廊主内容舞台（充裕四周留白）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .px(px(26.0))
                    .pt(px(36.0))
                    .pb(px(10.0))
                    .items_center()
                    .justify_center()
                    .child(step_body),
            )
            // 4. 极简通透底部导航栏（无硬横切线、无多余灰字、Step 0 零灰掉死按钮）
            .child(
                h_dir()
                    .w_full()
                    .px(px(32.0))
                    .pt(px(8.0))
                    .pb(px(24.0))
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .children((0..TOTAL_STEPS).map(|i| {
                                let cur = (i as usize) == step_idx;
                                div()
                                    .id(SharedString::from(format!("ob-dot-{i}")))
                                    .w(px(if cur { 24.0 } else { 8.0 }))
                                    .h(px(8.0))
                                    .rounded(px(99.0))
                                    .cursor_pointer()
                                    .bg(if cur { pal.accent } else { pal.border_strong })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_modal = Some(ActiveModal::Onboarding { step: i });
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(
                        h_dir()
                            .gap(px(8.0))
                            .items_center()
                            .when(step_idx > 0, |row| {
                                row.child(
                                    std_button("ob-prev", i18n::t_or("", "上一步", "Back"), BTN_H_STANDARD)
                                        .ghost()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.active_modal = Some(ActiveModal::Onboarding {
                                                step: (step_idx - 1) as u8,
                                            });
                                            cx.notify();
                                        })),
                                )
                            })
                            .child(if step_idx < (TOTAL_STEPS - 1) as usize {
                                h_dir()
                                    .id("ob-next")
                                    .h(px(34.0))
                                    .px(px(16.0))
                                    .rounded(px(9.0))
                                    .bg(pal.accent)
                                    .hover(move |s| s.opacity(0.90))
                                    .shadow(pill_shadows(pal.dark))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap(px(5.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.active_modal = Some(ActiveModal::Onboarding {
                                            step: (step_idx + 1) as u8,
                                        });
                                        cx.notify();
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "下一步", "Next")),
                                    )
                                    .child(lucide_svg(icon_chevron_forward(), 14.5).text_color(pal.on_accent))
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .id("ob-finish")
                                    .h(px(34.0))
                                    .px(px(18.0))
                                    .rounded(px(9.0))
                                    .bg(pal.accent)
                                    .hover(move |s| s.opacity(0.90))
                                    .shadow(pill_shadows(pal.dark))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap(px(6.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.complete_onboarding_and_close(true, window, cx);
                                    }))
                                    .child(lucide_svg("check", 14.5).text_color(pal.on_accent))
                                    .child(
                                        div()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.on_accent)
                                            .child(i18n::t_or("", "开始使用 Tools3000", "Start Using Tools3000")),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 4. WindowPickerModal — 原生屏幕准星抓窗 + 运行中窗口 + 22 款 4 分类软件预设
    // ═════════════════════════════════════════════════════════════════════════
    pub(super) fn apply_window_picker_selection(
        &mut self,
        target_tag: &str,
        raw_proc: &str,
        cx: &mut Context<Self>,
    ) {
        let procs = split_process_entries(raw_proc);
        if procs.is_empty() {
            self.toast_text = Some((
                i18n::t_or_str("", "未获取到有效进程名", "No valid process name detected"),
                true,
            ));
            cx.notify();
            return;
        }
        // 自动缓存来自屏幕直接抓取或运行中窗口列表的真实软件图标（全站所有进程芯片立即可用）
        if let Some(meta) = self.ui_values.get(&format!("picked_app_meta:{target_tag}")) {
            if let Some(uri) = meta
                .get("iconDataUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                for p in &procs {
                    cache_process_icon_uri(p, uri);
                }
            }
        }
        if target_tag == "global_excl" {
            for p in &procs {
                if !self.global_exclusions.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                    self.global_exclusions.push(p.clone());
                }
            }
            let next_list = self.global_exclusions.clone();
            let joined = procs.join(", ");
            self.invoke_host_action(
                "hotkey.setGlobalExclusions",
                json!({ "apps": next_list }),
                fmt_bilingual(
                    "已添加至全局免打扰黑名单：{{apps}}",
                    "Added to global exclusion list: {{apps}}",
                    &[("apps", &joined)],
                ),
                cx,
            );
            self.active_modal = None;
        } else if let Some(hk_name) = target_tag.strip_prefix("hotkey_excl:") {
            let entry = self
                .per_hotkey_exclusions
                .entry(hk_name.to_string())
                .or_default();
            for p in &procs {
                if !entry.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                    entry.push(p.clone());
                }
            }
            let next_apps = entry.clone();
            let hk_owned = hk_name.to_string();
            let i18n_ctx = i18n::current_settings_i18n();
            let disp_hk = resolve_hotkey_display_name_i18n(hk_name, &i18n_ctx);
            let joined = procs.join(", ");
            self.invoke_host_action_and_refresh(
                "hotkey.setHotkeyExclusions",
                json!({ "name": hk_owned, "apps": next_apps }),
                fmt_bilingual(
                    "已为「{{name}}」添加避让进程：{{apps}}",
                    "Added excluded apps for \"{{name}}\": {{apps}}",
                    &[("name", &disp_hk), ("apps", &joined)],
                ),
                "hotkeys",
                cx,
            );
            self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
            self.active_modal = Some(ActiveModal::HotkeyExclusion {
                hotkey_name: hk_name.to_string(),
            });
        } else {
            let trimmed = raw_proc.trim();
            self.ui_strings
                .insert(format!("picked_app:{target_tag}"), trimmed.to_string());
            self.toast_text = Some((
                fmt_bilingual(
                    "已选定目标应用：{{app}}",
                    "Selected target application: {{app}}",
                    &[("app", trimmed)],
                ),
                false,
            ));
            self.active_modal = None;
        }
        cx.notify();
    }

    fn render_window_picker_modal(
        &mut self,
        target_tag: String,
        title: String,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let is_screen_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        let active_tab = self
            .ui_strings
            .get("wp_tab")
            .cloned()
            .unwrap_or_else(|| "running".to_string());
        let preset_cat = self
            .ui_strings
            .get("wp_preset_cat")
            .cloned()
            .unwrap_or_else(|| "all".to_string());

        let filter_ph = i18n::t_or_str(
            "",
            "过滤窗口标题、进程名或常用软件...",
            "Filter window title, process name, or common apps...",
        );
        let manual_ph = i18n::t_or_str(
            "",
            "或直接输入进程名（支持分号批量，如 cs2.exe;Photoshop.exe）",
            "Or enter process names directly (semicolon-separated, e.g. cs2.exe;Photoshop.exe)",
        );
        let filter_inp = self.get_or_create_input(
            "wp-filter-input",
            &filter_ph,
            window,
            cx,
        );
        let manual_inp = self.get_or_create_input(
            "wp-manual-input",
            &manual_ph,
            window,
            cx,
        );
        let q_lower = filter_inp.read(cx).value().trim().to_ascii_lowercase();

        // 去重并过滤当前运行窗口（双保险过滤 Tools3000 自身套件进程，同时预热全局进程软件图标缓存）
        let mut seen_proc = std::collections::HashSet::new();
        let running_windows: Vec<(String, String, String, String)> = self
            .open_windows
            .iter()
            .filter_map(|w| {
                let proc_n = w.get("processName").and_then(Value::as_str).unwrap_or("").trim();
                let title_s = w.get("title").and_then(Value::as_str).unwrap_or("").trim();
                let cls_s = w.get("windowClass").and_then(Value::as_str).unwrap_or("").trim();
                let icon_uri = w.get("iconDataUrl").and_then(Value::as_str).unwrap_or("").trim();
                if proc_n.is_empty() || is_tools3000_suite_process(proc_n) {
                    return None;
                }
                if !icon_uri.is_empty() {
                    cache_process_icon_uri(proc_n, icon_uri);
                }
                if !q_lower.is_empty()
                    && !proc_n.to_ascii_lowercase().contains(&q_lower)
                    && !title_s.to_ascii_lowercase().contains(&q_lower)
                    && !cls_s.to_ascii_lowercase().contains(&q_lower)
                {
                    return None;
                }
                let dedup_k = format!("{}|{}", proc_n.to_ascii_lowercase(), title_s.to_ascii_lowercase());
                if !seen_proc.insert(dedup_k) {
                    return None;
                }
                Some((
                    if title_s.is_empty() { proc_n.to_string() } else { title_s.to_string() },
                    proc_n.to_string(),
                    cls_s.to_string(),
                    icon_uri.to_string(),
                ))
            })
            .collect();

        // 动态提取 COMMON_APP_PRESETS 分类
        let mut preset_cats: Vec<&'static str> = vec!["all"];
        for p in COMMON_APP_PRESETS {
            if !preset_cats.contains(&p.category) {
                preset_cats.push(p.category);
            }
        }
        let filtered_presets: Vec<_> = COMMON_APP_PRESETS
            .iter()
            .filter(|p| preset_cat == "all" || p.category == preset_cat)
            .filter(|p| {
                if q_lower.is_empty() {
                    return true;
                }
                let lbl_loc = i18n::t_or_str("", p.label, app_preset_label_en(p.label));
                let cat_loc = i18n::t_or_str("", p.category, app_preset_category_en(p.category));
                p.label.to_ascii_lowercase().contains(&q_lower)
                    || lbl_loc.to_ascii_lowercase().contains(&q_lower)
                    || app_preset_label_en(p.label).to_ascii_lowercase().contains(&q_lower)
                    || p.process.to_ascii_lowercase().contains(&q_lower)
                    || p.category.to_ascii_lowercase().contains(&q_lower)
                    || cat_loc.to_ascii_lowercase().contains(&q_lower)
                    || app_preset_category_en(p.category).to_ascii_lowercase().contains(&q_lower)
            })
            .collect();

        let tag_for_pick = target_tag.clone();
        let tag_for_manual = target_tag.clone();
        let manual_for_btn = manual_inp.clone();

        v_flex()
            .w_full()
            .h_full()
            .max_h(px(646.0))
            .p(px(18.0))
            .gap(px(12.0))
            // 顶部栏
            .child(
                h_dir()
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_TITLE))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(if title.is_empty() {
                                        i18n::t_or_str("", "选择目标应用程序", "Select Target Application")
                                    } else {
                                        title
                                    }),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "支持直接从屏幕点击抓取任意窗口，或从运行中窗口与常见软件预设中快速选择",
                                        "Click any window on screen directly, or choose from running windows and common app presets",
                                    )),
                            ),
                    )
                    .child({
                        let return_hk = target_tag.strip_prefix("hotkey_excl:").map(String::from);
                        icon_button("close-wp", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_native_screen_window_pick(cx);
                                if let Some(hk_name) = return_hk.clone() {
                                    this.active_modal = Some(ActiveModal::HotkeyExclusion { hotkey_name: hk_name });
                                } else {
                                    this.active_modal = None;
                                }
                                cx.notify();
                            }))
                    }),
            )
            // 原生屏幕准星吸管抓窗主控条（指哪抓哪，彻底告别 3 秒倒计时）
            .child(
                h_dir()
                    .flex_shrink_0()
                    .p(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(if is_screen_picking { pal.accent_soft } else { pal.surface_elevated })
                    .border_1()
                    .border_color(if is_screen_picking { pal.accent_border } else { pal.border_hairline })
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .bg(if is_screen_picking { pal.accent } else { pal.accent_soft })
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("crosshair", 15.0).text_color(if is_screen_picking {
                                        pal.on_accent
                                    } else {
                                        pal.accent_text
                                    })),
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
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(if is_screen_picking {
                                                i18n::t_or("", "屏幕抓窗已就绪：请移至目标窗口并左键点击", "Picker Active: Hover target window and left-click")
                                            } else {
                                                i18n::t_or("", "从屏幕直接抓取窗口（指哪抓哪）", "Pick Window Directly from Screen")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "自动暂隐设置窗并高亮鼠标下方的目标窗口外框，左键锁定，右键或 Esc 取消",
                                                "Temporarily hides Settings and highlights the hovered window frame. Left-click to select; right-click or Esc to cancel",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .flex_wrap()
                            .child(
                                std_button("wp-refresh-wins", i18n::t_or("", "刷新窗口", "Refresh"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                        this.toast_text = Some((
                                            i18n::t_or_str("", "已刷新当前运行中的窗口列表", "Refreshed running windows list"),
                                            false,
                                        ));
                                        cx.notify();
                                    })),
                            )
                            .child(if is_screen_picking {
                                std_button("wp-cancel-screen-pick", i18n::t_or("", "取消抓取 (Esc)", "Cancel (Esc)"), BTN_H_COMPACT)
                                    .outline()
                                    .icon(t3k_btn_icon("x"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_native_screen_window_pick(cx);
                                    }))
                            } else {
                                std_button("wp-start-screen-pick", i18n::t_or("", "从屏幕直接抓取", "Pick from Screen"), BTN_H_COMPACT)
                                    .primary()
                                    .icon(t3k_btn_icon("crosshair"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.start_native_screen_window_pick(tag_for_pick.clone(), cx);
                                    }))
                            }),
                    ),
            )
            // 切页与过滤栏
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        segmented_track(pal)
                            .child(
                                segmented_item(
                                    "wp-tab-running",
                                    fmt_bilingual(
                                        "运行中窗口 ({{count}})",
                                        "Running Windows ({{count}})",
                                        &[("count", &running_windows.len().to_string())],
                                    ),
                                    active_tab == "running",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.insert("wp_tab".into(), "running".into());
                                    this.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                                    cx.notify();
                                })),
                            )
                            .child(
                                segmented_item(
                                    "wp-tab-presets",
                                    fmt_bilingual(
                                        "常用软件预设 ({{count}})",
                                        "Common Apps ({{count}})",
                                        &[("count", &COMMON_APP_PRESETS.len().to_string())],
                                    ),
                                    active_tab == "presets",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings.insert("wp_tab".into(), "presets".into());
                                    cx.notify();
                                })),
                            ),
                    )
                    .child(div().flex_1().min_w(px(180.0)).child(Input::new(&filter_inp).cleanable(true))),
            )
            // 主列表区（定高外壳 + 内部独立滚动轴，杜绝 Taffy 压缩截断）
            .child(
                div()
                    .w_full()
                    .h(px(280.0))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .child(
                        div()
                            .id("wp-list-scroll")
                            .size_full()
                            .overflow_y_scrollbar()
                            .when(rtl, |d| d.pl(px(10.0)))
                            .when(!rtl, |d| d.pr(px(10.0)))
                            .child(if active_tab == "running" {
                                if running_windows.is_empty() {
                                    v_flex()
                                        .w_full()
                                        .py(px(36.0))
                                        .items_center()
                                        .gap(px(8.0))
                                        .child(lucide_svg("app-window", 22.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_center()
                                                .text_size(px(crate::typography::TYPE_BODY))
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "暂未扫描到匹配的运行中窗口，可点击上方「从屏幕直接抓取」或切换至「常用软件预设」",
                                                    "No matching running windows found. Try 'Pick from Screen' above or switch to 'Common Apps'",
                                                )),
                                        )
                                        .into_any_element()
                                } else {
                                    let rows_cnt = running_windows.len().div_ceil(2);
                                    v_flex()
                                        .gap(px(6.0))
                                        .children((0..rows_cnt).map(|ri| {
                                            let left = &running_windows[ri * 2];
                                            let right = running_windows.get(ri * 2 + 1);
                                            let mk_item = |idx_k: usize, (wtitle, wproc, wcls, wicon): &(String, String, String, String)| {
                                                let p_sel = wproc.clone();
                                                let t_sel = target_tag.clone();
                                                let meta_title = wtitle.clone();
                                                let meta_cls = wcls.clone();
                                                let meta_icon = wicon.clone();
                                                let icon_img = if !wicon.is_empty() {
                                                    decode_or_get_cached_app_icon(
                                                        &format!("win:{}:{}", wproc.to_ascii_lowercase(), wtitle),
                                                        wicon,
                                                    )
                                                    .or_else(|| get_cached_process_icon(wproc))
                                                } else {
                                                    get_cached_process_icon(wproc)
                                                };
                                                let tip = fmt_bilingual(
                                                    "窗口：{{title}}\n进程：{{proc}}\n类名：{{cls}}",
                                                    "Window: {{title}}\nProcess: {{proc}}\nClass: {{cls}}",
                                                    &[("title", wtitle), ("proc", wproc), ("cls", wcls)],
                                                );
                                                h_dir()
                                                    .id(SharedString::from(format!("wp-win-{idx_k}")))
                                                    .flex_1()
                                                    .min_w_0()
                                                    .p(px(9.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.paper_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                                    .cursor_pointer()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if !meta_icon.is_empty() {
                                                            cache_process_icon_uri(&p_sel, &meta_icon);
                                                        }
                                                        this.ui_values.insert(
                                                            format!("picked_app_meta:{t_sel}"),
                                                            json!({
                                                                "processName": p_sel,
                                                                "title": meta_title,
                                                                "windowClass": meta_cls,
                                                                "iconDataUrl": meta_icon,
                                                            }),
                                                        );
                                                        this.apply_window_picker_selection(&t_sel, &p_sel, cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(26.0))
                                                            .rounded(px(R_CHIP))
                                                            .bg(pal.surface_elevated)
                                                            .flex_shrink_0()
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(app_icon_badge(
                                                                icon_img,
                                                                app_icon_for_process(wproc),
                                                                16.0,
                                                                pal.text_secondary,
                                                            )),
                                                    )
                                                    .child(
                                                        v_flex()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .items_start_dir()
                                                            .overflow_hidden()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .text_start_dir()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .truncate()
                                                                    .child(wtitle.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .w_full()
                                                                    .min_w_0()
                                                                    .text_start_dir()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .text_color(pal.text_muted)
                                                                    .truncate()
                                                                    .child(ltr_isolate(wproc)),
                                                            ),
                                                    )
                                            };
                                            h_dir()
                                                .flex_shrink_0()
                                                .gap(px(6.0))
                                                .child(mk_item(ri * 2, left))
                                                .when_some(right, |r, it| r.child(mk_item(ri * 2 + 1, it)))
                                                .when(right.is_none(), |r| r.child(div().flex_1()))
                                        }))
                                        .into_any_element()
                                }
                            } else {
                                v_flex()
                                    .gap(px(10.0))
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .children(preset_cats.into_iter().map(|cat| {
                                                let active = preset_cat == cat;
                                                let lbl = if cat == "all" {
                                                    i18n::t_or_str("", "全部分类", "All Categories")
                                                } else {
                                                    i18n::t_or_str("", cat, app_preset_category_en(cat))
                                                };
                                                let nc = cat.to_string();
                                                selectable_chip(
                                                    SharedString::from(format!("wp-pcat-{cat}")),
                                                    lbl,
                                                    active,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.ui_strings.insert("wp_preset_cat".into(), nc.clone());
                                                    cx.notify();
                                                }))
                                            })),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(filtered_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                let proc_s = preset.process.to_string();
                                                let lbl_loc = i18n::t_or_str("", preset.label, app_preset_label_en(preset.label));
                                                let lbl_s = lbl_loc.clone();
                                                let t_sel = target_tag.clone();
                                                let tip = format!("{lbl_loc} ({})", preset.process);
                                                let preset_cached_icon = split_process_entries(preset.process)
                                                    .iter()
                                                    .find_map(|p| get_cached_process_icon(p));
                                                h_dir()
                                                    .id(SharedString::from(format!("wp-preset-{pi}")))
                                                    .px(px(10.0))
                                                    .py(px(7.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.paper_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(move |s| s.bg(pal.wash).border_color(pal.accent_border))
                                                    .cursor_pointer()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.ui_values.insert(
                                                            format!("picked_app_meta:{t_sel}"),
                                                            json!({
                                                                "processName": proc_s,
                                                                "title": lbl_s,
                                                                "windowClass": "",
                                                            }),
                                                        );
                                                        this.apply_window_picker_selection(&t_sel, &proc_s, cx);
                                                    }))
                                                    .child(app_icon_badge(
                                                        preset_cached_icon,
                                                        app_icon_for_process(preset.process),
                                                        15.0,
                                                        pal.accent_text,
                                                    ))
                                                    .child(
                                                        v_flex()
                                                            .items_start_dir()
                                                            .gap(px(1.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_primary)
                                                                    .child(lbl_loc),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                                                    .text_color(pal.text_muted)
                                                                    .child(ltr_isolate(preset.process)),
                                                            ),
                                                    )
                                            })),
                                    )
                                    .into_any_element()
                            }),
                    ),
            )
            // 底部手动补录进程栏
            .child(
                h_dir()
                    .flex_shrink_0()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .gap(px(8.0))
                    .items_center()
                    .child(div().flex_1().child(Input::new(&manual_inp).cleanable(true)))
                    .child(
                        std_button("wp-manual-add", i18n::t_or("", "确定使用", "Confirm"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let raw = manual_for_btn.read(cx).value().trim().to_string();
                                if raw.is_empty() {
                                    this.toast_text = Some((
                                        i18n::t_or_str("", "请先输入进程名或从上方列表点选", "Enter a process name or pick one from the list above"),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                manual_for_btn.update(cx, |s, cx| s.set_value("", window, cx));
                                this.apply_window_picker_selection(&tag_for_manual, &raw, cx);
                            })),
                    ),
            )
    }

    // ═════════════════════════════════════════════════════════════════════════
    // 5. HotkeyExclusionModal — 单条全局热键按应用自动避让管理
    // ═════════════════════════════════════════════════════════════════════════
    fn save_single_hotkey_exclusions(
        &mut self,
        hotkey_name: &str,
        next_apps: Vec<String>,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        self.per_hotkey_exclusions
            .insert(hotkey_name.to_string(), next_apps.clone());
        // 同步更新内存热键列表里的 excludedApps 便于即刻显示数量
        for item in &mut self.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("excludedApps".into(), json!(next_apps));
                }
            }
        }
        self.invoke_host_action_and_refresh(
            "hotkey.setHotkeyExclusions",
            json!({ "name": hotkey_name, "apps": next_apps }),
            msg,
            "hotkeys",
            cx,
        );
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        cx.notify();
    }

    fn render_hotkey_exclusion_modal(
        &mut self,
        hotkey_name: String,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        // 同步预热运行中窗口的真实软件图标到全局进程缓存（相同 URI O(1) 短路零重复解码）
        for w in &self.open_windows {
            if let (Some(proc_n), Some(uri)) = (
                w.get("processName").and_then(Value::as_str).map(str::trim),
                w.get("iconDataUrl").and_then(Value::as_str).map(str::trim),
            ) {
                if !proc_n.is_empty() && !uri.is_empty() && !is_tools3000_suite_process(proc_n) {
                    cache_process_icon_uri(proc_n, uri);
                }
            }
        }
        let i18n_ctx = i18n::current_settings_i18n();
        let disp_name = resolve_hotkey_display_name_i18n(&hotkey_name, &i18n_ctx);

        // 优先读 per_hotkey_exclusions，缺失时兜底读 hotkeys_list 中该条目的 excludedApps
        let mut apps: Vec<String> = self
            .per_hotkey_exclusions
            .get(&hotkey_name)
            .cloned()
            .unwrap_or_default();
        if apps.is_empty() {
            if let Some(arr) = self
                .hotkeys_list
                .iter()
                .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name.as_str()))
                .and_then(|it| it.get("excludedApps"))
                .and_then(Value::as_array)
            {
                apps = arr.iter().filter_map(Value::as_str).map(String::from).collect();
            }
        }

        let add_ph = i18n::t_or_str(
            "",
            "输入进程名（支持逗号/分号批量，如 Photoshop.exe;Code.exe）",
            "Enter process names (comma/semicolon-separated, e.g. Photoshop.exe;Code.exe)",
        );
        let add_inp = self.get_or_create_input(
            "hk-excl-add-input",
            &add_ph,
            window,
            cx,
        );
        let add_inp_btn = add_inp.clone();
        let hk_for_add = hotkey_name.clone();
        let hk_for_pick = hotkey_name.clone();
        let apps_for_add = apps.clone();
        let disp_for_pick = disp_name.clone();

        // 精选常用游戏 / IDE / 设计软件一键芯片
        let quick_presets: Vec<_> = COMMON_APP_PRESETS
            .iter()
            .filter(|p| matches!(p.category, "开发工具" | "设计建模" | "热门游戏"))
            .collect();

        v_flex()
            .w_full()
            .h_full()
            .max_h(px(636.0))
            .p(px(18.0))
            .gap(px(12.0))
            // 顶部栏
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.5))
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .id("hk-excl-modal-title")
                                            .text_size(px(crate::typography::TYPE_TITLE))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .tooltip({
                                                let raw_hk = hotkey_name.clone();
                                                move |w, cx| {
                                                    let tip = fmt_bilingual(
                                                        "快捷键标识：{{id}}",
                                                        "Shortcut ID: {{id}}",
                                                        &[("id", &raw_hk)],
                                                    );
                                                    Tooltip::new(tip).build(w, cx)
                                                }
                                            })
                                            .child(fmt_bilingual(
                                                "单热键应用避让 · {{name}}",
                                                "Per-Shortcut App Exclusions · {{name}}",
                                                &[("name", &disp_name)],
                                            )),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(px(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "当下列软件处于前台焦点时，自动让出此快捷键给目标软件，避免快捷键冲突",
                                        "Automatically yields this shortcut to the target app whenever any of the apps below is focused",
                                    )),
                            ),
                    )
                    .child(
                        icon_button("close-hk-excl", "x", i18n::t_or("", "关闭 (Esc)", "Close (Esc)"), BTN_H_COMPACT)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
            // 添加输入框 + 从运行中窗口/预设拾取
            .child(
                h_dir()
                    .gap(px(7.0))
                    .items_center()
                    .flex_wrap()
                    .child(div().flex_1().min_w(px(200.0)).child(Input::new(&add_inp).cleanable(true)))
                    .child(
                        std_button("hk-excl-add-btn", i18n::t_or("", "添加", "Add"), BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("plus"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let raw = add_inp_btn.read(cx).value().trim().to_string();
                                let items = split_process_entries(&raw);
                                if items.is_empty() {
                                    this.toast_text = Some((
                                        i18n::t_or_str(
                                            "",
                                            "请先输入要避让的进程名（如 Photoshop.exe）",
                                            "Enter a process name to exclude (e.g. Photoshop.exe)",
                                        ),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                }
                                let mut next = apps_for_add.clone();
                                for p in &items {
                                    if !next.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                                        next.push(p.clone());
                                    }
                                }
                                add_inp_btn.update(cx, |s, cx| s.set_value("", window, cx));
                                let joined = items.join(", ");
                                this.save_single_hotkey_exclusions(
                                    &hk_for_add,
                                    next,
                                    fmt_bilingual(
                                        "已添加避让进程：{{apps}}",
                                        "Added excluded apps: {{apps}}",
                                        &[("apps", &joined)],
                                    ),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button("hk-excl-pick-win", i18n::t_or("", "从屏幕抓取 / 选择应用", "Pick from Screen / Apps"), BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("crosshair"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_window_picker_modal(
                                    format!("hotkey_excl:{hk_for_pick}"),
                                    fmt_bilingual(
                                        "为「{{name}}」选择要避让的应用",
                                        "Choose Excluded Apps for \"{{name}}\"",
                                        &[("name", &disp_for_pick)],
                                    ),
                                    cx,
                                );
                            })),
                    ),
            )
            // 可滚动内容：当前已排除进程芯片 + 常用游戏/IDE 快捷芯片（响应式高度防矮屏裁切）
            .child(
                div()
                    .id("hk-excl-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .when(rtl, |col| col.pl(px(6.0)))
                            .when(!rtl, |col| col.pr(px(6.0)))
                            .gap(px(14.0))
                            .child(
                                elevated_card(pal)
                                    .p(px(12.0))
                                    .gap(px(9.0))
                                    .child(
                                        h_dir()
                                            .items_center()
                                            .justify_between()
                                            .flex_wrap()
                                            .gap(px(8.0))
                                            .child(
                                                div()
                                                    .text_size(px(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(fmt_bilingual(
                                                        "已配置避让进程 ({{count}})",
                                                        "Excluded Processes ({{count}})",
                                                        &[("count", &apps.len().to_string())],
                                                    )),
                                            )
                                            .when(!apps.is_empty(), |r| {
                                                let hk_clr = hotkey_name.clone();
                                                r.child(
                                                    std_button("hk-excl-clear-all", i18n::t_or("", "全部清空", "Clear All"), BTN_H_COMPACT)
                                                        .ghost()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.save_single_hotkey_exclusions(
                                                                &hk_clr,
                                                                Vec::new(),
                                                                i18n::t_or_str("", "已清空该热键的全部应用避让规则", "Cleared all app exclusions for this shortcut"),
                                                                cx,
                                                            );
                                                        })),
                                                )
                                            }),
                                    )
                                    .child(if apps.is_empty() {
                                        div()
                                            .w_full()
                                            .py(px(8.0))
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "暂无专属避让进程；该热键在全部非全局黑名单应用中均正常生效",
                                                "No per-shortcut exclusions configured; this shortcut works in all apps not in the global blocklist",
                                            ))
                                            .into_any_element()
                                    } else {
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(apps.iter().enumerate().map(|(i, app)| {
                                                let app_rm = app.clone();
                                                let hk_rm = hotkey_name.clone();
                                                let cur_apps = apps.clone();
                                                let icon_el = app_icon_badge(
                                                    get_cached_process_icon(app),
                                                    app_icon_for_process(app),
                                                    14.0,
                                                    pal.text_secondary,
                                                );
                                                removable_entity_chip_with_icon(
                                                    SharedString::from(format!("hk-excl-rm-{i}")),
                                                    icon_el,
                                                    app.clone(),
                                                    i18n::t_or("", "移除避让进程", "Remove excluded process"),
                                                    pal,
                                                    cx.listener(move |this, _, _, cx| {
                                                        let mut next = cur_apps.clone();
                                                        next.retain(|a| !a.eq_ignore_ascii_case(&app_rm));
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_rm,
                                                            next,
                                                            fmt_bilingual(
                                                                "已移除避让进程：{{app}}",
                                                                "Removed excluded process: {{app}}",
                                                                &[("app", &app_rm)],
                                                            ),
                                                            cx,
                                                        );
                                                    }),
                                                )
                                            }))
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                v_flex()
                                    .gap(px(7.0))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(px(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::t_or("", "常见开发 / 设计 / 游戏软件一键切换", "Quick Toggle Common Dev / Design / Game Apps")),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .children(quick_presets.into_iter().enumerate().map(|(pi, preset)| {
                                                let preset_procs = split_process_entries(preset.process);
                                                let all_added = !preset_procs.is_empty()
                                                    && preset_procs
                                                        .iter()
                                                        .all(|pp| apps.iter().any(|a| a.eq_ignore_ascii_case(pp)));
                                                let hk_q = hotkey_name.clone();
                                                let cur_apps = apps.clone();
                                                let lbl = i18n::t_or_str("", preset.label, app_preset_label_en(preset.label));
                                                let lbl_click = lbl.clone();
                                                selectable_chip(
                                                    SharedString::from(format!("hk-excl-qp-{pi}")),
                                                    lbl,
                                                    all_added,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = cur_apps.clone();
                                                    if all_added {
                                                        next.retain(|a| !preset_procs.iter().any(|pp| a.eq_ignore_ascii_case(pp)));
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_q,
                                                            next,
                                                            fmt_bilingual(
                                                                "已取消避让：{{app}}",
                                                                "Removed exclusion: {{app}}",
                                                                &[("app", &lbl_click)],
                                                            ),
                                                            cx,
                                                        );
                                                    } else {
                                                        for pp in &preset_procs {
                                                            if !next.iter().any(|a| a.eq_ignore_ascii_case(pp)) {
                                                                next.push(pp.clone());
                                                            }
                                                        }
                                                        this.save_single_hotkey_exclusions(
                                                            &hk_q,
                                                            next,
                                                            fmt_bilingual(
                                                                "已一键加入避让：{{app}}",
                                                                "Added exclusion: {{app}}",
                                                                &[("app", &lbl_click)],
                                                            ),
                                                            cx,
                                                        );
                                                    }
                                                }))
                                            })),
                                    ),
                            ),
                    ),
            )
            // 底部栏
            .child(
                h_dir()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(status_pill(
                        if apps.is_empty() { pal.text_muted } else { pal.accent },
                        fmt_bilingual(
                            "当前避让 {{count}} 个进程",
                            "{{count}} excluded processes",
                            &[("count", &apps.len().to_string())],
                        ),
                        pal,
                    ))
                    .child(
                        std_button("hk-excl-done", i18n::t_or("", "完成", "Done"), BTN_H_STANDARD)
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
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
        // 默认通道必须是 GitHub Issue（双向沟通），异常/空白值均安全归一到 github
        assert_eq!(normalize_feedback_channel(None), FeedbackSubmitChannel::Github);
        assert_eq!(normalize_feedback_channel(Some("")), FeedbackSubmitChannel::Github);
        assert_eq!(normalize_feedback_channel(Some("GITHUB")), FeedbackSubmitChannel::Github);
        assert_eq!(normalize_feedback_channel(Some("unknown")), FeedbackSubmitChannel::Github);
        assert_eq!(normalize_feedback_channel(Some(" relay ")), FeedbackSubmitChannel::Relay);
        assert_eq!(FeedbackSubmitChannel::Github.as_str(), "github");
        assert_eq!(FeedbackSubmitChannel::Relay.as_str(), "relay");

        // GitHub + 无日志无截图 => 单步直达（1 步）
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

        // GitHub + 有日志或有截图 => 2 步（打包复制 -> 打开 GitHub 粘贴提交）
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

        // Relay 免登录一键直提 => 无论有无日志/截图均 1 步直提；若离线降级到本地包则切入第 2 步待发布态
        for (logs, shots) in [(false, 0), (true, 0), (false, 3), (true, 5)] {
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
}
