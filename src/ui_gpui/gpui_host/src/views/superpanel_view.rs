// ─────────────────────────────────────────────────────────────────────────────
// superpanel_view.rs — Tools3000 原生 GPUI 上下文超级面板 (SuperPanelView)
//
// 视觉与体验基准（Quiet Precision 静谧精密浮层）：
//   - 纯中性浮窗壳（R_OVERLAY 12px + overlay_bg + 1px border_subtle + floating_shadows）；
//   - 顶部紧凑 surface_elevated 上下文预览条 + 无蓝框精密模糊过滤输入框；
//   - 34px 精密扁平动作流列表（14px 单色 Lucide 图标 + 选中态 wash_strong + 2.5px 强调竖条 + 精巧键帽）；
//   - 优先渲染宿主推送的上下文动作，缺省时无缝回退 workflow.getAll；失焦或外点自动收起。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, emit_event};
use tools3000_win32_shell::probe_backdrop_capabilities;

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{current_surface_material, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    animated_popup_enter, app_icon_badge, clear_search_capsule, desktop_status_bar, flat_divider,
    floating_shadows, get_cached_process_icon, kbd_cap, kbd_cap_compact, micro_tag, t3k_btn_icon,
    t3k_button, t3k_input_bare, truncated_text_with_tooltip, BTN_H_COMPACT, R_CARD, R_CONTROL,
    R_OVERLAY,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, should_auto_dismiss_popup,
    sync_own_popup_backdrop_by_title,
};

pub const SUPERPANEL_WINDOW_TITLE: &str = "Tools3000 超级面板";
const WATCHDOG_INTERVAL_MS: u64 = 80;
const AUTO_DISMISS_GRACE_MS: u64 = 280;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuperPanelActionItem {
    pub id: String,
    pub label: String,
    pub subtitle: String,
    pub icon: &'static str,
    pub category: String,
    pub app_specific: bool,
}

#[derive(Debug, Clone)]
struct SuperPanelContextSummary {
    badge: String,
    preview: String,
    source_app: String,
    app_label: String,
    kind: String,
    selected_file_count: usize,
}

impl Default for SuperPanelContextSummary {
    fn default() -> Self {
        Self {
            badge: i18n::tr_zh_str("快捷动作"),
            preview: String::new(),
            source_app: String::new(),
            app_label: String::new(),
            kind: "general".into(),
            selected_file_count: 0,
        }
    }
}

/// 当后端未显式传入 `foregroundAppLabel` 时，由 `foregroundProcess` 推导友好应用展示名
pub fn derive_friendly_app_label(process: &str) -> String {
    let trimmed = process.trim().trim_matches('"');
    let base = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    if base.is_empty() {
        return String::new();
    }
    let lower = base.to_ascii_lowercase();
    match lower.as_str() {
        "code.exe" | "code - insiders.exe" => return "VS Code".to_string(),
        "chrome.exe" => return "Chrome".to_string(),
        "msedge.exe" => return "Edge".to_string(),
        "firefox.exe" => return "Firefox".to_string(),
        "explorer.exe" => return i18n::t_or_str("", "资源管理器", "Explorer"),
        "windowsterminal.exe" | "wt.exe" => return "Terminal".to_string(),
        "winword.exe" => return "Word".to_string(),
        "excel.exe" => return "Excel".to_string(),
        "powerpnt.exe" => return "PowerPoint".to_string(),
        "wechat.exe" | "weixin.exe" => return "WeChat".to_string(),
        "figma.exe" => return "Figma".to_string(),
        "photoshop.exe" => return "Photoshop".to_string(),
        "obsidian.exe" => return "Obsidian".to_string(),
        "notion.exe" => return "Notion".to_string(),
        _ => {}
    }
    let stem = base
        .strip_suffix(".exe")
        .or_else(|| base.strip_suffix(".EXE"))
        .unwrap_or(base)
        .trim();
    let mut chars = stem.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// 解析超级面板数字快选键（支持 `Alt+1`..`Alt+9` 直达执行第 1..9 个可见动作，不干扰搜索框输入数字）
pub fn parse_superpanel_quick_digit_index(key: &str, mods: gpui_kit::Modifiers) -> Option<usize> {
    if !mods.alt || mods.control || mods.platform {
        return None;
    }
    let trimmed = key.trim();
    if trimmed.len() == 1 {
        let b = trimmed.as_bytes()[0];
        if (b'1'..=b'9').contains(&b) {
            return Some((b - b'1') as usize);
        }
    }
    None
}

/// 将后端下发的任意图标标识安全映射到 assets_icons.rs 真实内嵌的官方 Lucide 图标名
fn resolve_action_lucide_icon(raw_icon: &str, action_id: &str, category: &str) -> &'static str {
    let icon = raw_icon.trim().to_ascii_lowercase();
    match icon.as_str() {
        "sparkles" | "wand" | "magic" => return "sparkles",
        "zap" | "bolt" | "workflow" => return "zap",
        "globe" | "web" | "url" | "link" | "translate" | "languages" => return "globe",
        "search" => return "search",
        "code" | "braces" | "json" => return "code",
        "copy" | "clipboard" => return "copy",
        "clipboard-list" => return "clipboard-list",
        "pin" => return "pin",
        "camera" | "screenshot" | "crop" => return "camera",
        "scan-text" | "ocr" => return "scan-text",
        "eye" | "quicklook" => return "eye",
        "lock-open" | "unlock" => return "lock-open",
        "image" | "photo" => return "image",
        "square-check" | "todo" | "check" => return "square-check",
        "file-text" | "text" | "document" => return "file-text",
        "folder" | "folder-open" => return "folder-open",
        "layout-grid" | "window" => return "layout-grid",
        "terminal" => return "terminal",
        "scissors" => return "scissors",
        _ => {}
    }

    let id_lower = action_id.to_ascii_lowercase();
    if id_lower.contains("translate") || id_lower.contains("url") || id_lower.contains("web") {
        "globe"
    } else if id_lower.contains("todo") {
        "square-check"
    } else if id_lower.contains("pin") {
        "pin"
    } else if id_lower.contains("ocr") || id_lower.contains("scan") {
        "scan-text"
    } else if id_lower.contains("screenshot") || id_lower.contains("capture") {
        "camera"
    } else if id_lower.contains("search") {
        "search"
    } else if id_lower.contains("copy") || id_lower.contains("clipboard") {
        "copy"
    } else if id_lower.contains("quicklook") {
        "eye"
    } else if id_lower.contains("locksmith") {
        "lock-open"
    } else if id_lower.contains("picasa") || id_lower.contains("image") {
        "image"
    } else if id_lower.contains("window") {
        "layout-grid"
    } else if id_lower.contains("code") || id_lower.contains("base64") || id_lower.contains("json") {
        "code"
    } else if category.eq_ignore_ascii_case("text") {
        "file-text"
    } else {
        "zap"
    }
}

fn context_kind_icon(kind: &str) -> &'static str {
    match kind {
        "selected_text" => "file-text",
        "url_text" => "globe",
        "code_text" => "code",
        "selected_files" => "folder-open",
        "clipboard_image" => "image",
        _ => "sparkles",
    }
}

fn parse_action_item(v: &Value) -> Option<SuperPanelActionItem> {
    let id = v.get("id").and_then(Value::as_str)?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    if v.get("enabled").and_then(Value::as_bool) == Some(false)
        || v.get("hidden").and_then(Value::as_bool) == Some(true)
        || v.get("visible").and_then(Value::as_bool) == Some(false)
    {
        return None;
    }
    let raw_label = v
        .get("label")
        .or_else(|| v.get("name"))
        .or_else(|| v.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id);
    let label = i18n::tr_zh_str(raw_label);
    let raw_subtitle = v
        .get("subtitle")
        .or_else(|| v.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let subtitle = if raw_subtitle.is_empty() {
        String::new()
    } else {
        i18n::tr_zh_str(raw_subtitle)
    };
    let raw_cat = v
        .get("workflowCategory")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            v.get("category")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .or_else(|| {
            v.get("group")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("");
    let category = match raw_cat.to_ascii_lowercase().as_str() {
        "" | "default" => i18n::tr_zh_str("默认"),
        "workflow" | "workflows" => i18n::tr_zh_str("动作流"),
        "text" => i18n::tr_zh_str("文本处理"),
        "files" | "file" => i18n::tr_zh_str("文件处理"),
        "image" => i18n::tr_zh_str("图像与视觉"),
        "tools" | "tool" => i18n::tr_zh_str("系统工具"),
        "context" => i18n::tr_zh_str("上下文快捷"),
        "dev" => i18n::tr_zh_str("开发类"),
        "office" => i18n::tr_zh_str("办公类"),
        "media" => i18n::tr_zh_str("媒体与识字"),
        "system" => i18n::tr_zh_str("系统工具"),
        _ => i18n::tr_zh_str(raw_cat),
    };
    let raw_icon = v.get("icon").and_then(Value::as_str).unwrap_or("");
    let icon = resolve_action_lucide_icon(raw_icon, &id, &category);
    let app_specific = v
        .get("appSpecific")
        .or_else(|| v.get("app_specific"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(SuperPanelActionItem {
        id,
        label,
        subtitle,
        icon,
        category,
        app_specific,
    })
}

fn parse_actions_from_value(val: &Value) -> Vec<SuperPanelActionItem> {
    let hidden_ids: HashSet<String> = val
        .get("hiddenBuiltinIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect()
        })
        .unwrap_or_default();

    let arr_opt = val
        .get("actions")
        .or_else(|| val.get("items"))
        .or_else(|| val.get("workflows"))
        .and_then(Value::as_array)
        .or_else(|| val.as_array());

    arr_opt
        .map(|arr| {
            arr.iter()
                .filter(|raw| {
                    let bid = raw
                        .get("builtinId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("");
                    bid.is_empty() || !hidden_ids.contains(bid)
                })
                .filter_map(parse_action_item)
                .filter(|item| !hidden_ids.contains(&item.id))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_context_summary(payload: &Value) -> SuperPanelContextSummary {
    let kind = payload
        .get("contextKind")
        .and_then(Value::as_str)
        .unwrap_or("general")
        .to_string();
    let source_app = payload
        .get("foregroundProcess")
        .or_else(|| payload.get("sourceApp"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let app_label = payload
        .get("foregroundAppLabel")
        .or_else(|| payload.get("appLabel"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| derive_friendly_app_label(&source_app));
    let selected_file_count = payload
        .get("selectedFiles")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .or_else(|| {
            payload
                .get("selectedFileCount")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
        })
        .unwrap_or(0);
    let badge = if kind == "selected_files" && selected_file_count > 0 {
        i18n::tr_zh_fmt_str(
            "已选 {{count}} 个文件",
            &[("count", &selected_file_count.to_string())],
        )
    } else {
        payload
            .get("contextBadge")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(i18n::tr_zh_str)
            .unwrap_or_else(|| {
                if selected_file_count > 0 {
                    i18n::tr_zh_fmt_str(
                        "已选 {{count}} 个文件",
                        &[("count", &selected_file_count.to_string())],
                    )
                } else {
                    match kind.as_str() {
                        "selected_text" => i18n::tr_zh_str("已选中文本"),
                        "url_text" => i18n::tr_zh_str("已识别网址"),
                        "code_text" => i18n::tr_zh_str("代码片段"),
                        "selected_files" => i18n::tr_zh_str("选中文件"),
                        "clipboard_image" => i18n::tr_zh_str("剪贴板图片"),
                        _ => i18n::tr_zh_str("上下文快捷动作"),
                    }
                }
            })
    };
    let raw_preview = payload
        .get("contextPreview")
        .or_else(|| payload.get("selectedText"))
        .and_then(Value::as_str)
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let preview = if raw_preview == "可直接悬浮贴图或提取文字" {
        i18n::tr_zh_str("可直接悬浮贴图或提取文字")
    } else {
        raw_preview
    };

    SuperPanelContextSummary {
        badge,
        preview,
        source_app,
        app_label,
        kind,
        selected_file_count,
    }
}

/// 判断宿主推送的载荷动作清单是否为权威结果（即使为空数组 `[]` 也不得回退拉取或塞入假兜底）
fn is_authoritative_actions_payload(payload: &Value) -> bool {
    payload
        .get("actionsAuthoritative")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || payload.get("actions").and_then(Value::as_array).is_some()
}

#[derive(Debug, PartialEq, Eq)]
enum InitialPayloadActionResolution {
    UseExact(Vec<SuperPanelActionItem>),
    FetchFallbackRpc,
    UseOfflineFallback,
}

fn resolve_initial_payload_actions(
    payload: &Value,
    ipc_connected: bool,
) -> InitialPayloadActionResolution {
    let parsed = parse_actions_from_value(payload);
    if !parsed.is_empty() || is_authoritative_actions_payload(payload) {
        InitialPayloadActionResolution::UseExact(parsed)
    } else if ipc_connected {
        InitialPayloadActionResolution::FetchFallbackRpc
    } else {
        InitialPayloadActionResolution::UseOfflineFallback
    }
}

fn default_fallback_actions() -> Vec<SuperPanelActionItem> {
    vec![
        SuperPanelActionItem {
            id: "preset.clean_copy".into(),
            label: i18n::tr_zh_str("清理 PDF 硬折行并复制"),
            subtitle: i18n::tr_zh_str("合并段落断行、规范空白并写入剪贴板"),
            icon: "file-text",
            category: i18n::tr_zh_str("文本处理"),
            app_specific: false,
        },
        SuperPanelActionItem {
            id: "builtin.quick_translate".into(),
            label: i18n::tr_zh_str("划词即时翻译"),
            subtitle: i18n::tr_zh_str("弹出悬浮翻译卡片并自动识别语种"),
            icon: "globe",
            category: i18n::tr_zh_str("效率翻译"),
            app_specific: false,
        },
        SuperPanelActionItem {
            id: "preset.send_to_todo".into(),
            label: i18n::tr_zh_str("一键收入待办清单"),
            subtitle: i18n::tr_zh_str("将当前选区或文件创建为今日待办事项"),
            icon: "square-check",
            category: i18n::tr_zh_str("任务协同"),
            app_specific: false,
        },
        SuperPanelActionItem {
            id: "builtin.screenshot".into(),
            label: i18n::tr_zh_str("区域截图与标注"),
            subtitle: i18n::tr_zh_str("立即唤起选区截图、贴图与 OCR"),
            icon: "camera",
            category: i18n::tr_zh_str("系统工具"),
            app_specific: false,
        },
        SuperPanelActionItem {
            id: "builtin.toggle_search".into(),
            label: i18n::tr_zh_str("唤起全局秒搜"),
            subtitle: i18n::tr_zh_str("全盘文件名、全文与离线计算器"),
            icon: "search",
            category: i18n::tr_zh_str("系统工具"),
            app_specific: false,
        },
    ]
}

pub fn filter_superpanel_actions<'a>(
    actions: &'a [SuperPanelActionItem],
    query: &str,
) -> Vec<&'a SuperPanelActionItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return actions.iter().collect();
    }
    let tokens: Vec<&str> = q.split_whitespace().filter(|s| !s.is_empty()).collect();
    actions
        .iter()
        .filter(|a| {
            let hay = format!(
                "{} {} {} {}",
                a.label.to_lowercase(),
                a.subtitle.to_lowercase(),
                a.category.to_lowercase(),
                a.id.to_lowercase()
            );
            tokens.iter().all(|tok| hay.contains(tok))
        })
        .collect()
}

/// 按动作流出现顺序动态提取去重分类列表及各项计数（供顶部分类过滤条与分组头共享 SSOT）
pub fn extract_superpanel_categories(actions: &[SuperPanelActionItem]) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for item in actions {
        let cat = if item.category.trim().is_empty() {
            i18n::tr_zh_str("默认")
        } else {
            item.category.clone()
        };
        if let Some((_, cnt)) = out.iter_mut().find(|(c, _)| c == &cat) {
            *cnt += 1;
        } else {
            out.push((cat, 1));
        }
    }
    out
}

/// 超级面板可见动作双区切分单一事实源：
/// - `app_specific` 恒定置顶占据索引 `0 .. app_specific.len()`；
/// - `general` 紧随其后占据 `app_specific.len() .. total`，彻底保证渲染顺序与键盘索引 100% 连续一致。
#[derive(Debug)]
pub struct SuperPanelVisiblePartition<'a> {
    pub app_specific: Vec<&'a SuperPanelActionItem>,
    pub general: Vec<&'a SuperPanelActionItem>,
    pub general_categories: Vec<(String, usize)>,
}

/// 按置顶「应用专属」+「通用上下文」计算屏幕可见动作切分（供渲染与键盘导航共用 SSOT）
pub fn partition_visible_superpanel_actions<'a>(
    actions: &'a [SuperPanelActionItem],
    query: &str,
    active_category: Option<&str>,
    collapsed_categories: &HashSet<String>,
) -> SuperPanelVisiblePartition<'a> {
    let q = query.trim();
    if !q.is_empty() {
        let matched = filter_superpanel_actions(actions, q);
        let mut app_specific = Vec::new();
        let mut general = Vec::new();
        for item in matched {
            if item.app_specific {
                app_specific.push(item);
            } else {
                general.push(item);
            }
        }
        return SuperPanelVisiblePartition {
            app_specific,
            general,
            general_categories: Vec::new(),
        };
    }

    if let Some(cat) = active_category {
        let mut app_specific = Vec::new();
        let mut general = Vec::new();
        for item in actions.iter().filter(|a| a.category == cat) {
            if item.app_specific {
                app_specific.push(item);
            } else {
                general.push(item);
            }
        }
        return SuperPanelVisiblePartition {
            app_specific,
            general,
            general_categories: Vec::new(),
        };
    }

    let app_specific: Vec<&'a SuperPanelActionItem> =
        actions.iter().filter(|a| a.app_specific).collect();
    let non_app: Vec<&'a SuperPanelActionItem> =
        actions.iter().filter(|a| !a.app_specific).collect();

    let mut general_categories: Vec<(String, usize)> = Vec::new();
    for item in &non_app {
        let cat = if item.category.trim().is_empty() {
            i18n::tr_zh_str("默认")
        } else {
            item.category.clone()
        };
        if let Some((_, cnt)) = general_categories.iter_mut().find(|(c, _)| c == &cat) {
            *cnt += 1;
        } else {
            general_categories.push((cat, 1));
        }
    }

    let general = if general_categories.len() < 2 {
        non_app
    } else {
        let mut ordered = Vec::with_capacity(non_app.len());
        for (cat, _) in &general_categories {
            if collapsed_categories.contains(cat) {
                continue;
            }
            for item in &non_app {
                let item_cat = if item.category.trim().is_empty() {
                    i18n::tr_zh_str("默认")
                } else {
                    item.category.clone()
                };
                if item_cat == *cat {
                    ordered.push(*item);
                }
            }
        }
        ordered
    };

    SuperPanelVisiblePartition {
        app_specific,
        general,
        general_categories,
    }
}

/// 依据关键词、当前选定分类与折叠态计算屏幕上实际可见且可键盘选中的有序动作列表
pub fn visible_superpanel_actions<'a>(
    actions: &'a [SuperPanelActionItem],
    query: &str,
    active_category: Option<&str>,
    collapsed_categories: &HashSet<String>,
) -> Vec<&'a SuperPanelActionItem> {
    let part = partition_visible_superpanel_actions(
        actions,
        query,
        active_category,
        collapsed_categories,
    );
    let mut ordered = Vec::with_capacity(part.app_specific.len() + part.general.len());
    ordered.extend(part.app_specific);
    ordered.extend(part.general);
    ordered
}

pub struct SuperPanelView {
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    context: SuperPanelContextSummary,
    actions: Vec<SuperPanelActionItem>,
    filter_query: String,
    active_category: Option<String>,
    collapsed_categories: HashSet<String>,
    selected_idx: usize,
    shown_at: Instant,
    show_gen: u64,
    watchdog_gen: u64,
    loading_fallback: bool,

    pending_workflows: Arc<Mutex<Option<Vec<SuperPanelActionItem>>>>,
    filter_input: Entity<InputState>,
    last_locale_code: String,
    _subscriptions: Vec<Subscription>,
}

impl SuperPanelView {
    pub fn new(
        initial_payload: Value,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh("输入关键词筛选动作流，回车立即执行..."))
        });

        let mut subs = Vec::new();
        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if key.eq_ignore_ascii_case("escape") && !mods.control && !mods.alt && !mods.platform {
                Self::dismiss_window();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("down") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.move_selection(1, cx));
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("up") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.move_selection(-1, cx));
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("enter") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.execute_selected(cx));
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("tab") && !mods.control && !mods.alt && !mods.platform {
                if let Some(ent) = weak_self.upgrade() {
                    let switched = ent.update(cx, |view, cx| {
                        view.cycle_category_tab(if mods.shift { -1 } else { 1 }, cx)
                    });
                    if switched {
                        cx.stop_propagation();
                    }
                }
            } else if let Some(digit_idx) = parse_superpanel_quick_digit_index(key, mods)
                && let Some(ent) = weak_self.upgrade() {
                    let fired = ent.update(cx, |view, cx| view.execute_at_visible_index(digit_idx, cx));
                    if fired {
                        cx.stop_propagation();
                    }
                }
        }));

        subs.push(cx.subscribe_in(
            &filter_input,
            window,
            |this, state, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.filter_query {
                        this.filter_query = next;
                        this.selected_idx = 0;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.execute_selected(cx);
                }
                _ => {}
            },
        ));

        let mut view = Self {
            dark,
            accent,
            surface_material: current_surface_material(),
            context: SuperPanelContextSummary::default(),
            actions: Vec::new(),
            filter_query: String::new(),
            active_category: None,
            collapsed_categories: HashSet::new(),
            selected_idx: 0,
            shown_at: Instant::now(),
            show_gen: 0,
            watchdog_gen: 0,
            loading_fallback: false,
            pending_workflows: Arc::new(Mutex::new(None)),
            filter_input,
            last_locale_code: i18n::locale_code(),
            _subscriptions: subs,
        };
        view.update_payload(initial_payload, window, cx);
        view
    }

    pub fn update_payload(
        &mut self,
        payload: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_at = Instant::now();
        self.show_gen = self.show_gen.wrapping_add(1);
        self.selected_idx = 0;
        self.active_category = None;
        self.collapsed_categories.clear();
        self.filter_query.clear();
        self.filter_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });

        self.context = parse_context_summary(&payload);
        match resolve_initial_payload_actions(&payload, is_ipc_connected()) {
            InitialPayloadActionResolution::UseExact(exact) => {
                self.actions = exact;
                self.loading_fallback = false;
            }
            InitialPayloadActionResolution::FetchFallbackRpc => {
                self.loading_fallback = true;
                let slot = self.pending_workflows.clone();
                call_rpc("superpanel", "workflow.getAll", json!({}), move |val| {
                    let has_authoritative_list = val.get("items").and_then(Value::as_array).is_some()
                        || val.get("actions").and_then(Value::as_array).is_some()
                        || val.get("workflows").and_then(Value::as_array).is_some();
                    let mut list = parse_actions_from_value(&val);
                    if list.is_empty() && !has_authoritative_list {
                        list = default_fallback_actions();
                    }
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(list);
                    }
                });
                cx.spawn(async move |this, cx| {
                    for _ in 0..40 {
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await;
                        let mut done = false;
                        let ok = this
                            .update(cx, |view, cx| {
                                if view.drain_pending_workflows() {
                                    done = true;
                                    cx.notify();
                                }
                            })
                            .is_ok();
                        if !ok || done {
                            break;
                        }
                    }
                })
                .detach();
            }
            InitialPayloadActionResolution::UseOfflineFallback => {
                self.actions = default_fallback_actions();
                self.loading_fallback = false;
            }
        }

        self.start_auto_dismiss_watchdog(cx);
        cx.notify();
    }

    /// 窗口真正显现并激活后调用：重置失焦自动收起宽限起点、重新聚焦过滤框并强制提交首帧，
    /// 彻底消除冷启耗时耗尽 280ms 宽限期与隐藏态首帧未提交导致的纯白屏。
    pub fn on_revealed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.shown_at = Instant::now();
        self.filter_input.update(cx, |st, cx| {
            st.focus(window, cx);
        });
        self.start_auto_dismiss_watchdog(cx);
        window.refresh();
        cx.notify();
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        let _ = sync_own_popup_backdrop_by_title(SUPERPANEL_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    fn dismiss_window() {
        if is_ipc_connected() {
            emit_event("superpanel", "hidden", json!({}));
        }
        hide_own_window_by_title(SUPERPANEL_WINDOW_TITLE);
    }

    fn start_auto_dismiss_watchdog(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        self.watchdog_gen = self.watchdog_gen.wrapping_add(1);
        let my_gen = self.watchdog_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(WATCHDOG_INTERVAL_MS))
                .await;
            let mut should_continue = false;
            let ok = this
                .update(cx, |view, cx| {
                    if view.watchdog_gen != my_gen {
                        return;
                    }
                    if view.drain_pending_workflows() {
                        cx.notify();
                    }
                    if !is_own_window_visible(SUPERPANEL_WINDOW_TITLE) {
                        return;
                    }
                    if view.shown_at.elapsed() >= Duration::from_millis(AUTO_DISMISS_GRACE_MS)
                        && should_auto_dismiss_popup(SUPERPANEL_WINDOW_TITLE, 0)
                    {
                        Self::dismiss_window();
                        return;
                    }
                    should_continue = true;
                })
                .is_ok();
            if !ok || !should_continue {
                break;
            }
        })
        .detach();
    }

    fn drain_pending_workflows(&mut self) -> bool {
        if let Ok(mut slot) = self.pending_workflows.lock()
            && let Some(list) = slot.take() {
                self.actions = list;
                self.loading_fallback = false;
                if self.selected_idx >= self.actions.len() {
                    self.selected_idx = 0;
                }
                return true;
            }
        false
    }

    fn cycle_category_tab(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let cats = extract_superpanel_categories(&self.actions);
        if cats.len() < 2 {
            return false;
        }
        let total_tabs = cats.len() + 1; // 0 = 全部, 1..=len = 各分类
        let cur_idx: usize = match self.active_category.as_deref() {
            None => 0,
            Some(c) => cats
                .iter()
                .position(|(name, _)| name == c)
                .map(|i| i + 1)
                .unwrap_or(0),
        };
        let next_idx = (cur_idx as isize + delta).rem_euclid(total_tabs as isize) as usize;
        self.active_category = if next_idx == 0 {
            None
        } else {
            cats.get(next_idx - 1).map(|(name, _)| name.clone())
        };
        self.selected_idx = 0;
        cx.notify();
        true
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = visible_superpanel_actions(
            &self.actions,
            &self.filter_query,
            self.active_category.as_deref(),
            &self.collapsed_categories,
        )
        .len();
        if len == 0 {
            self.selected_idx = 0;
            return;
        }
        let next = (self.selected_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.selected_idx = next;
        cx.notify();
    }

    fn execute_action_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        Self::dismiss_window();
        if is_ipc_connected() {
            // 统一路由至 NativeSuperPanelHost 的 actionInvoked 事件：
            // 无论是 builtin.*、preset.* 还是 workflow.*，全部复用呼出超级面板瞬间已捕获的
            // m_lastContext（保留原始选中文本、选中文件与前景应用 HWND），绝不二次空采丢上下文！
            emit_event("superpanel", "actionInvoked", json!({ "actionId": id }));
        }
        cx.notify();
    }

    fn execute_at_visible_index(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let visible = visible_superpanel_actions(
            &self.actions,
            &self.filter_query,
            self.active_category.as_deref(),
            &self.collapsed_categories,
        );
        if let Some(item) = visible.get(index) {
            let id = item.id.clone();
            self.selected_idx = index;
            self.execute_action_by_id(id, cx);
            true
        } else {
            false
        }
    }

    fn execute_selected(&mut self, cx: &mut Context<Self>) {
        let _ = self.execute_at_visible_index(self.selected_idx, cx);
    }
}

impl Render for SuperPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_locale = i18n::locale_code();
        if self.last_locale_code != cur_locale {
            self.last_locale_code = cur_locale;
            self.filter_input.update(cx, |st, cx| {
                st.set_placeholder(
                    i18n::tr_zh("输入关键词筛选动作流，回车立即执行..."),
                    window,
                    cx,
                );
            });
        }

        let live_filter = self.filter_input.read(cx).value().to_string();
        if live_filter != self.filter_query {
            self.filter_query = live_filter;
            self.selected_idx = 0;
        }
        let _ = self.drain_pending_workflows();

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let categories = extract_superpanel_categories(&self.actions);
        let has_multi_categories = categories.len() >= 2;
        if let Some(ref active_cat) = self.active_category
            && !categories.iter().any(|(c, _)| c == active_cat) {
                self.active_category = None;
            }
        let (app_specific_items, general_items, general_categories) = {
            let part = partition_visible_superpanel_actions(
                &self.actions,
                &self.filter_query,
                self.active_category.as_deref(),
                &self.collapsed_categories,
            );
            (
                part.app_specific.into_iter().cloned().collect::<Vec<_>>(),
                part.general.into_iter().cloned().collect::<Vec<_>>(),
                part.general_categories,
            )
        };
        let total_visible = app_specific_items.len() + general_items.len();
        if total_visible > 0 && self.selected_idx >= total_visible {
            self.selected_idx = total_visible - 1;
        }
        let grouped_overview_mode = general_categories.len() >= 2
            && self.active_category.is_none()
            && self.filter_query.trim().is_empty();

        let has_preview = !self.context.preview.is_empty();
        let display_app_name = if !self.context.app_label.is_empty() {
            self.context.app_label.clone()
        } else {
            self.context.source_app.clone()
        };
        let has_source = !display_app_name.is_empty();
        let ctx_icon = context_kind_icon(&self.context.kind);
        let rtl = is_rtl();

        let win11_hw_chrome = probe_backdrop_capabilities().supports_win11_backdrop;
        let panel = v_flex()
            .id("superpanel-shell")
            .size_full()
            .rounded(crate::typography::spx(if win11_hw_chrome { 8.0 } else { R_OVERLAY }))
            .bg(pal.floating_glass_bg)
            .when(!win11_hw_chrome, |el| {
                el.border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
            })
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 顶部纯中性上下文摘要与过滤区（半透态零叠涂直出 DWM 硬件玻璃）
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px(crate::typography::spx(10.0))
                    .pt(crate::typography::spx(10.0))
                    .pb(crate::typography::spx(8.0))
                    .gap(crate::typography::spx(7.0))
                    .bg(pal.titlebar_bg)
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(crate::typography::spx(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .gap(crate::typography::spx(7.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg(ctx_icon, crate::typography::scale_dim(14.0)).text_color(pal.text_secondary)),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "superpanel-ctx-badge",
                                            i18n::tr_zh_str(&self.context.badge),
                                            crate::typography::TYPE_BODY,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .text_start_dir(),
                                    )
                                    .when(has_source, |row| {
                                        let src_tip = SharedString::from(display_app_name.clone());
                                        row.child(
                                            div()
                                                .id("superpanel-source-app-chip")
                                                .flex_shrink_0()
                                                .max_w(crate::typography::spx(130.0))
                                                .px(crate::typography::spx(6.5))
                                                .py(crate::typography::spx(1.5))
                                                .rounded(crate::typography::spx(4.0))
                                                .bg(pal.control_track)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .truncate()
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(src_tip.clone()).build(w, cx)
                                                })
                                                .child(ltr_isolate(&display_app_name)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt(
                                        "{{count}} 项",
                                        &[("count", &total_visible.to_string())],
                                    )),
                            ),
                    )
                    // 紧凑 surface_elevated 纸面上下文预览条（1px 细线，截断时悬停显示全文 Tooltip）
                    .when(has_preview || self.context.selected_file_count > 0, |hdr| {
                        let preview_line = if has_preview {
                            self.context.preview.clone()
                        } else {
                            i18n::tr_zh_fmt_str(
                                "已选中 {{count}} 个文件对象",
                                &[("count", &self.context.selected_file_count.to_string())],
                            )
                        };
                        hdr.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(crate::typography::spx(8.0))
                                .py(crate::typography::spx(5.0))
                                .rounded(crate::typography::spx(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    truncated_text_with_tooltip(
                                        "superpanel-context-preview",
                                        preview_line,
                                        12.0,
                                        FontWeight::MEDIUM,
                                        pal.text_secondary,
                                    )
                                    .w_full()
                                    .text_start_dir(),
                                ),
                        )
                    })
                    // 实时模糊过滤输入框（纯中性细边框）
                    .child(
                        h_dir()
                            .h(crate::typography::spx(32.0))
                            .items_center()
                            .gap(crate::typography::spx(7.0))
                            .px(crate::typography::spx(9.0))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("search", crate::typography::scale_dim(14.0)).text_color(pal.text_muted)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .child(t3k_input_bare(&self.filter_input)),
                            )
                            .when(!self.filter_query.is_empty(), |row| {
                                row.child(
                                    clear_search_capsule("superpanel-clear-filter", None, pal)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.filter_query.clear();
                                            this.filter_input.update(cx, |st, cx| {
                                                st.set_value(String::new(), window, cx);
                                                st.focus(window, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                            }),
                    )
                    // 顶部紧凑动态分类过滤条（>= 2 个分类时展现，支持点击与 Tab/Shift+Tab 切换）
                    .when(has_multi_categories, |hdr| {
                        let all_active = self.active_category.is_none();
                        let total_cnt = self.actions.len();
                        hdr.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .gap(crate::typography::spx(4.5))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    h_dir()
                                        .id("sp-cat-all")
                                        .h(crate::typography::spx(22.0))
                                        .px(crate::typography::spx(7.5))
                                        .rounded(crate::typography::spx(R_CONTROL))
                                        .gap(crate::typography::spx(4.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if all_active { pal.accent_soft } else { pal.control_track })
                                        .border_1()
                                        .border_color(if all_active {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.active_category = None;
                                            this.selected_idx = 0;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(if all_active {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if all_active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .child(i18n::tr_zh("全部")),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if all_active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                })
                                                .child(total_cnt.to_string()),
                                        ),
                                )
                                .children(categories.iter().enumerate().map(|(ci, (cat_name, cnt))| {
                                    let active = self.active_category.as_deref() == Some(cat_name.as_str());
                                    let cat_click = cat_name.clone();
                                    h_dir()
                                        .id(SharedString::from(format!("sp-cat-chip-{ci}")))
                                        .h(crate::typography::spx(22.0))
                                        .px(crate::typography::spx(7.5))
                                        .rounded(crate::typography::spx(R_CONTROL))
                                        .gap(crate::typography::spx(4.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.control_track })
                                        .border_1()
                                        .border_color(if active {
                                            pal.accent_border
                                        } else {
                                            pal.border_hairline
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.active_category = Some(cat_click.clone());
                                            this.collapsed_categories.remove(&cat_click);
                                            this.selected_idx = 0;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .max_w(crate::typography::spx(96.0))
                                                .truncate()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                .child(cat_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                })
                                                .child(cnt.to_string()),
                                        )
                                })),
                        )
                    }),
            )
            .child(flat_divider(pal))
            // 2. 动作流列表区（支持多级分组折叠/直达子分组 + 34px 精密扁平项 + 逻辑起始侧 2.5px 强调条）
            .child({
                let render_action_row =
                    |idx: usize, item: SuperPanelActionItem, show_cat_hint: bool, cx: &mut Context<Self>| {
                        let selected = idx == self.selected_idx;
                        let action_id = item.id.clone();
                        let has_sub = !item.subtitle.is_empty();
                        let has_cat = show_cat_hint && !item.category.is_empty();
                        h_dir()
                            .id(SharedString::from(format!("sp-act-{idx}")))
                            .relative()
                            .w_full()
                            .min_h(crate::typography::spx(if has_sub { 40.0 } else { 34.0 }))
                            .px(crate::typography::spx(9.0))
                            .py(crate::typography::spx(if has_sub { 5.0 } else { 4.0 }))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .gap(crate::typography::spx(9.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                pal.wash_strong
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| {
                                s.bg(if selected {
                                    pal.wash_strong
                                } else {
                                    pal.wash
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_idx = idx;
                                this.execute_action_by_id(action_id.clone(), cx);
                            }))
                            .when(selected, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .when(!rtl, |d| d.left(px(0.0)))
                                        .when(rtl, |d| d.right(px(0.0)))
                                        .top(crate::typography::spx(7.0))
                                        .bottom(crate::typography::spx(7.0))
                                        .w(crate::typography::spx(2.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                div().flex_shrink_0().child(
                                    lucide_svg(item.icon, crate::typography::scale_dim(14.0)).text_color(if selected {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    }),
                                ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_start_dir()
                                    .gap(crate::typography::spx(1.5))
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("sp-lbl-{idx}")),
                                            i18n::tr_zh_str(&item.label),
                                            12.5,
                                            if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            },
                                            pal.text_primary,
                                        )
                                        .w_full()
                                        .text_start_dir(),
                                    )
                                    .when(has_sub, |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("sp-sub-{idx}")),
                                                i18n::tr_zh_str(&item.subtitle),
                                                12.0,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full()
                                            .text_start_dir(),
                                        )
                                    }),
                            )
                            .when(selected, |row| {
                                row.child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap(crate::typography::spx(4.0))
                                        .child(kbd_cap("Enter", pal))
                                        .child(
                                            lucide_svg(icon_chevron_forward(), crate::typography::scale_dim(12.0))
                                                .text_color(pal.text_muted),
                                        ),
                                )
                            })
                            .when(!selected && (idx < 9 || has_cat), |row| {
                                row.child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap(crate::typography::spx(5.0))
                                        .when(has_cat, |r| {
                                            r.child(
                                                div()
                                                    .max_w(crate::typography::spx(96.0))
                                                    .truncate()
                                                    .text_end_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh(&item.category)),
                                            )
                                        })
                                        .when(idx < 9, |r| {
                                            let slot_tip = SharedString::from(format!(
                                                "Alt+{}",
                                                idx + 1
                                            ));
                                            r.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "sp-act-slot-{idx}"
                                                    )))
                                                    .flex_shrink_0()
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(slot_tip.clone()).build(w, cx)
                                                    })
                                                    .child(kbd_cap_compact(
                                                        &(idx + 1).to_string(),
                                                        pal,
                                                    )),
                                            )
                                        }),
                                )
                            })
                            .into_any_element()
                    };

                // 渲染「当前应用专属」高优先级紧凑卡片（双列网格或单条全宽，共享同一套连续键盘索引）
                let render_app_specific_card =
                    |idx: usize, item: SuperPanelActionItem, cx: &mut Context<Self>| {
                        let selected = idx == self.selected_idx;
                        let action_id = item.id.clone();
                        let has_sub = !item.subtitle.is_empty();
                        h_dir()
                            .id(SharedString::from(format!("sp-app-act-{idx}")))
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .min_h(crate::typography::spx(if has_sub { 44.0 } else { 36.0 }))
                            .px(crate::typography::spx(8.5))
                            .py(crate::typography::spx(5.0))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .gap(crate::typography::spx(7.5))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                pal.accent_soft
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if selected {
                                pal.accent
                            } else {
                                pal.border_hairline
                            })
                            .hover(move |s| {
                                s.bg(if selected { pal.accent_soft } else { pal.wash })
                                    .border_color(if selected {
                                        pal.accent
                                    } else {
                                        pal.border_subtle
                                    })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_idx = idx;
                                this.execute_action_by_id(action_id.clone(), cx);
                            }))
                            .child(
                                div().flex_shrink_0().child(
                                    lucide_svg(item.icon, crate::typography::scale_dim(14.0))
                                        .text_color(if selected {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        }),
                                ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_start_dir()
                                    .gap(crate::typography::spx(1.0))
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("sp-app-lbl-{idx}")),
                                            i18n::tr_zh_str(&item.label),
                                            crate::typography::TYPE_CAPTION,
                                            FontWeight::SEMIBOLD,
                                            if selected {
                                                pal.accent_text
                                            } else {
                                                pal.text_primary
                                            },
                                        )
                                        .w_full()
                                        .text_start_dir(),
                                    )
                                    .when(has_sub, |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("sp-app-sub-{idx}")),
                                                i18n::tr_zh_str(&item.subtitle),
                                                crate::typography::TYPE_CAPTION,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full()
                                            .text_start_dir(),
                                        )
                                    }),
                            )
                            .when(selected, |row| {
                                row.child(kbd_cap("Enter", pal))
                            })
                            .when(!selected && idx < 9, |row| {
                                let slot_tip = SharedString::from(format!("Alt+{}", idx + 1));
                                row.child(
                                    div()
                                        .id(SharedString::from(format!("sp-app-slot-{idx}")))
                                        .flex_shrink_0()
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(slot_tip.clone()).build(w, cx)
                                        })
                                        .child(kbd_cap_compact(&(idx + 1).to_string(), pal)),
                                )
                            })
                            .into_any_element()
                    };

                let mut list_rows: Vec<gpui_kit::AnyElement> = Vec::new();
                let mut vis_idx = 0usize;

                // 2a. 置顶「应用专属 · <AppName>」微晶分区（#299 Quicker 式按应用自动切换专属快捷按钮）
                if !app_specific_items.is_empty() {
                    let app_header_title = if display_app_name.is_empty() {
                        i18n::t_or_str("", "应用专属", "App Exclusive")
                    } else {
                        let prefix = i18n::t_or_str("", "应用专属", "App Exclusive");
                        format!("{prefix} · {display_app_name}")
                    };
                    let app_cnt_badge = i18n::tr_zh_fmt_str(
                        "{{count}} 项",
                        &[("count", &app_specific_items.len().to_string())],
                    );
                    let mut card_rows: Vec<gpui_kit::AnyElement> = Vec::new();
                    let use_two_cols = app_specific_items.len() >= 2;
                    if use_two_cols {
                        for chunk in app_specific_items.chunks(2) {
                            let mut row = h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_shrink_0()
                                .gap(crate::typography::spx(5.0))
                                .items_stretch();
                            for item in chunk {
                                row = row.child(render_app_specific_card(
                                    vis_idx,
                                    item.clone(),
                                    cx,
                                ));
                                vis_idx += 1;
                            }
                            if chunk.len() == 1 {
                                row = row.child(div().flex_1().min_w_0());
                            }
                            card_rows.push(row.into_any_element());
                        }
                    } else if let Some(only) = app_specific_items.first() {
                        card_rows.push(render_app_specific_card(vis_idx, only.clone(), cx));
                        vis_idx += 1;
                    }

                    list_rows.push(
                        v_flex()
                            .id("sp-app-specific-section")
                            .w_full()
                            .min_w_0()
                            .flex_shrink_0()
                            .p(crate::typography::spx(6.5))
                            .mb(crate::typography::spx(5.0))
                            .rounded(crate::typography::spx(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.accent_border)
                            .gap(crate::typography::spx(5.5))
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(crate::typography::spx(2.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(crate::typography::spx(6.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(crate::typography::spx(5.5))
                                            .items_center()
                                            .child(app_icon_badge(
                                                get_cached_process_icon(&self.context.source_app),
                                                "sparkles",
                                                crate::typography::scale_dim(13.5),
                                                pal.accent_text,
                                            ))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent_text)
                                                    .child(app_header_title),
                                            ),
                                    )
                                    .child(micro_tag(app_cnt_badge, true, pal)),
                            )
                            .children(card_rows)
                            .into_any_element(),
                    );
                }

                // 2b. 紧接着下方展示通用上下文动作（多分类可折叠或扁平列表，索引与上方无缝衔接）
                if grouped_overview_mode {
                    for (gi, (cat_name, cnt)) in general_categories.iter().enumerate() {
                        let is_collapsed = self.collapsed_categories.contains(cat_name);
                        let cat_toggle = cat_name.clone();
                        let cat_enter = cat_name.clone();
                        list_rows.push(
                            h_dir()
                                .id(SharedString::from(format!("sp-grp-hdr-{gi}")))
                                .w_full()
                                .h(crate::typography::spx(26.0))
                                .px(crate::typography::spx(8.0))
                                .mt(crate::typography::spx(if gi > 0 { 4.0 } else { 0.0 }))
                                .rounded(crate::typography::spx(R_CONTROL))
                                .items_center()
                                .justify_between()
                                .gap(crate::typography::spx(6.0))
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if this.collapsed_categories.contains(&cat_toggle) {
                                        this.collapsed_categories.remove(&cat_toggle);
                                    } else {
                                        this.collapsed_categories.insert(cat_toggle.clone());
                                    }
                                    this.selected_idx = 0;
                                    cx.notify();
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(crate::typography::spx(5.0))
                                        .child(
                                            lucide_svg(
                                                if is_collapsed {
                                                    icon_chevron_forward()
                                                } else {
                                                    "chevron-down"
                                                },
                                                crate::typography::scale_dim(12.0),
                                            )
                                            .flex_shrink_0()
                                            .text_color(pal.text_muted),
                                        )
                                        .child(
                                            div()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(cat_name.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(format!("({cnt})")),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .id(SharedString::from(format!("sp-grp-enter-{gi}")))
                                        .flex_shrink_0()
                                        .px(crate::typography::spx(6.0))
                                        .py(crate::typography::spx(1.5))
                                        .rounded(crate::typography::spx(4.0))
                                        .gap(crate::typography::spx(2.5))
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.accent_soft))
                                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.active_category = Some(cat_enter.clone());
                                            this.collapsed_categories.remove(&cat_enter);
                                            this.selected_idx = 0;
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh("查看分组")),
                                        )
                                        .child(
                                            lucide_svg(
                                                icon_chevron_forward(),
                                                crate::typography::scale_dim(11.0),
                                            )
                                            .text_color(pal.accent_text),
                                        ),
                                )
                                .into_any_element(),
                        );
                        if !is_collapsed {
                            let group_items: Vec<SuperPanelActionItem> = self
                                .actions
                                .iter()
                                .filter(|a| {
                                    if a.app_specific {
                                        return false;
                                    }
                                    let item_cat = if a.category.trim().is_empty() {
                                        i18n::tr_zh_str("默认")
                                    } else {
                                        a.category.clone()
                                    };
                                    item_cat == *cat_name
                                })
                                .cloned()
                                .collect();
                            for item in group_items {
                                list_rows.push(render_action_row(vis_idx, item, false, cx));
                                vis_idx += 1;
                            }
                        }
                    }
                } else {
                    for item in general_items {
                        list_rows.push(render_action_row(
                            vis_idx,
                            item,
                            self.active_category.is_none(),
                            cx,
                        ));
                        vis_idx += 1;
                    }
                }

                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(crate::typography::spx(6.0))
                    .gap(crate::typography::spx(2.0))
                    .when(list_rows.is_empty(), |col| {
                        let no_enabled_actions = self.actions.is_empty() && !self.loading_fallback;
                        let empty_msg = if self.loading_fallback {
                            i18n::tr_zh("正在加载可用动作流...")
                        } else if no_enabled_actions {
                            i18n::t_or(
                                "",
                                "当前场景无已启用的快捷动作",
                                "No enabled quick actions for this context",
                            )
                        } else {
                            i18n::tr_zh("未找到匹配的动作流，试试精简关键词")
                        };
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .flex_1()
                                .py(crate::typography::spx(24.0))
                                .px(crate::typography::spx(14.0))
                                .items_center()
                                .justify_center()
                                .gap(crate::typography::spx(8.0))
                                .child(
                                    lucide_svg("zap", crate::typography::scale_dim(20.0))
                                        .text_color(pal.text_muted),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child(empty_msg),
                                )
                                .when(no_enabled_actions, |empty_col| {
                                    empty_col
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_center()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child(i18n::t_or(
                                                    "",
                                                    "可前往「设置 → 动作流与超级面板」启用动作流或恢复内置项",
                                                    "Enable workflows or restore built-in items in Settings -> Workflows & Super Panel",
                                                )),
                                        )
                                        .child(
                                            t3k_button(
                                                "superpanel-open-workflow-settings",
                                                i18n::t_or_str(
                                                    "",
                                                    "打开动作流与超级面板设置",
                                                    "Open Workflow & Super Panel Settings",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("settings"))
                                            .on_click(|_, _, _| {
                                                Self::dismiss_window();
                                                push_host_command(HostUiCommand::ShowSettings {
                                                    page: Some("workflows".into()),
                                                    sub_tab: None,
                                                });
                                            }),
                                        )
                                }),
                        )
                    })
                    .children(list_rows)
                    .overflow_y_scrollbar()
            })
            // 3. 底部极简键盘指引栏（独立微晶键帽胶囊 + 弹性换行，完整保留 16 语种词典语序）
            .child({
                let render_kbd_sentence = |formatted: &str| {
                    let mut row = h_dir()
                        .min_w_0()
                        .flex_wrap()
                        .items_center()
                        .gap(crate::typography::spx(4.0));
                    for seg in formatted.split('\u{0001}') {
                        if let Some((kbd, tail)) = seg.split_once('\u{0002}') {
                            if !kbd.is_empty() {
                                row = row.child(kbd_cap_compact(kbd, pal));
                            }
                            let t = tail.trim();
                            if !t.is_empty() {
                                row = row.child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(t.to_string()),
                                );
                            }
                        } else {
                            let t = seg.trim();
                            if !t.is_empty() {
                                row = row.child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(t.to_string()),
                                );
                            }
                        }
                    }
                    row
                };
                let left_hint = if has_multi_categories {
                    i18n::tr_zh_fmt_str(
                        "{{arrows}} 选择 · {{tab}} 分组 · {{enter}} 执行",
                        &[
                            ("arrows", "\u{0001}↑↓\u{0002}"),
                            ("tab", "\u{0001}Tab\u{0002}"),
                            ("enter", "\u{0001}Enter\u{0002}"),
                        ],
                    )
                } else {
                    i18n::tr_zh_fmt_str(
                        "{{arrows}} 选择 · {{enter}} 执行",
                        &[
                            ("arrows", "\u{0001}↑↓\u{0002}"),
                            ("enter", "\u{0001}Enter\u{0002}"),
                        ],
                    )
                };
                let right_hint =
                    i18n::tr_zh_fmt_str("{{esc}} 关闭", &[("esc", "\u{0001}Esc\u{0002}")]);
                desktop_status_bar(pal)
                    .flex_row_dir()
                    .flex_wrap()
                    .h_auto()
                    .min_h(crate::typography::spx(26.0))
                    .py(crate::typography::spx(3.5))
                    .gap(crate::typography::spx(8.0))
                    .child(render_kbd_sentence(&left_hint))
                    .child(render_kbd_sentence(&right_hint).flex_shrink_0())
            });

        animated_popup_enter(
            SharedString::from(format!("superpanel-enter-{}", self.show_gen)),
            panel,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_superpanel_payload_and_fuzzy_filter() {
        let payload = json!({
            "contextKind": "selected_text",
            "contextBadge": "已选中文本",
            "contextPreview": "hello world",
            "foregroundProcess": "Code.exe",
            "actions": [
                { "id": "preset.quick_translate", "label": "划词翻译", "subtitle": "中英互译", "icon": "globe" },
                { "id": "builtin.copy_file_paths", "label": "复制路径", "subtitle": "写入剪贴板", "icon": "copy" }
            ]
        });
        let ctx = parse_context_summary(&payload);
        assert_eq!(ctx.badge, "已选中文本");
        assert_eq!(ctx.source_app, "Code.exe");

        let items = parse_actions_from_value(&payload);
        assert_eq!(items.len(), 2);
        assert_eq!(filter_superpanel_actions(&items, "翻译").len(), 1);
        assert_eq!(filter_superpanel_actions(&items, "copy").len(), 1);
        assert_eq!(filter_superpanel_actions(&items, "").len(), 2);
    }

    #[test]
    fn superpanel_respects_hidden_builtins_and_multi_level_category_grouping() {
        let payload = json!({
            "hiddenBuiltinIds": ["builtin.screenshot"],
            "actions": [
                { "id": "builtin.screenshot", "label": "区域截图", "category": "系统工具" },
                { "id": "wf.dev_1", "label": "JSON 格式化", "category": "开发类" },
                { "id": "wf.dev_2", "label": "驼峰转换", "category": "开发类" },
                { "id": "wf.office_1", "label": "清理换行", "category": "办公类" },
                { "id": "wf.hidden_inline", "label": "隐藏项", "category": "系统工具", "hidden": true }
            ]
        });
        let items = parse_actions_from_value(&payload);
        assert_eq!(items.len(), 3);
        assert!(!items.iter().any(|a| a.id == "builtin.screenshot"));
        assert!(!items.iter().any(|a| a.id == "wf.hidden_inline"));

        let cats = extract_superpanel_categories(&items);
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0], ("开发类".to_string(), 2));
        assert_eq!(cats[1], ("办公类".to_string(), 1));

        let mut collapsed = HashSet::new();
        collapsed.insert("开发类".to_string());
        let vis_collapsed = visible_superpanel_actions(&items, "", None, &collapsed);
        assert_eq!(vis_collapsed.len(), 1);
        assert_eq!(vis_collapsed[0].id, "wf.office_1");

        // 搜索词非空时自动跨分组扁平匹配（无视折叠态）
        let vis_search = visible_superpanel_actions(&items, "JSON", None, &collapsed);
        assert_eq!(vis_search.len(), 1);
        assert_eq!(vis_search[0].id, "wf.dev_1");

        // 指定分组子视图过滤
        let vis_cat = visible_superpanel_actions(&items, "", Some("开发类"), &collapsed);
        assert_eq!(vis_cat.len(), 2);
    }

    #[test]
    fn issue404_authoritative_empty_actions_never_falls_back_and_blocks_disabled_items() {
        // 1. 宿主返回 actionsAuthoritative: true + actions: [] 时，无论是否联机，都必须 100% 信任空数组
        let auth_empty = json!({
            "contextKind": "general",
            "actionsAuthoritative": true,
            "actions": []
        });
        assert!(is_authoritative_actions_payload(&auth_empty));
        assert_eq!(
            resolve_initial_payload_actions(&auth_empty, true),
            InitialPayloadActionResolution::UseExact(Vec::new())
        );
        assert_eq!(
            resolve_initial_payload_actions(&auth_empty, false),
            InitialPayloadActionResolution::UseExact(Vec::new())
        );

        // 2. 只要包含 actions 数组键，哪怕未传 actionsAuthoritative，也直接采用空数组不回退假兜底
        let array_only_empty = json!({ "actions": [] });
        assert!(is_authoritative_actions_payload(&array_only_empty));
        assert_eq!(
            resolve_initial_payload_actions(&array_only_empty, true),
            InitialPayloadActionResolution::UseExact(Vec::new())
        );

        // 3. 完全空载荷（离线独立预览场景）才走回退逻辑，且默认兜底列表不再包含废弃假 ID
        let empty_obj = json!({});
        assert!(!is_authoritative_actions_payload(&empty_obj));
        assert_eq!(
            resolve_initial_payload_actions(&empty_obj, true),
            InitialPayloadActionResolution::FetchFallbackRpc
        );
        assert_eq!(
            resolve_initial_payload_actions(&empty_obj, false),
            InitialPayloadActionResolution::UseOfflineFallback
        );
        let fallback = default_fallback_actions();
        assert!(!fallback.iter().any(|a| a.id == "preset.clean_pdf_newlines"));
        assert!(!fallback.iter().any(|a| a.id == "preset.quick_translate"));
        assert!(fallback.iter().any(|a| a.id == "preset.clean_copy"));
        assert!(fallback.iter().any(|a| a.id == "builtin.quick_translate"));

        // 4. parse_action_item / parse_actions_from_value 必须严格拦截 enabled: false 的动作流
        let mixed_workflows = json!({
            "items": [
                { "id": "preset.translate_replace", "name": "无弹窗原位翻译替换", "enabled": false },
                { "id": "workflow.disabled_custom", "name": "已禁用自定义流", "enabled": false },
                { "id": "preset.clean_copy", "name": "去除换行并净化复制", "enabled": true }
            ]
        });
        assert!(parse_action_item(&mixed_workflows["items"][0]).is_none());
        let parsed = parse_actions_from_value(&mixed_workflows);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "preset.clean_copy");
    }

    #[test]
    fn issue299_app_specific_actions_pin_to_top_with_contiguous_keyboard_indices() {
        let payload = json!({
            "contextKind": "general",
            "foregroundProcess": "Code.exe",
            "foregroundAppLabel": "VS Code",
            "actionsAuthoritative": true,
            "actions": [
                { "id": "gen.1", "label": "划词翻译", "category": "文本处理", "appSpecific": false },
                { "id": "app.vscode.1", "label": "格式化文档", "subtitle": "Shift+Alt+F", "category": "开发类", "appSpecific": true },
                { "id": "gen.2", "label": "区域截图", "category": "系统工具" },
                { "id": "app.vscode.2", "label": "打开集成终端", "category": "开发类", "appSpecific": true },
                { "id": "gen.3", "label": "清理换行", "category": "文本处理", "appSpecific": false }
            ]
        });

        let ctx = parse_context_summary(&payload);
        assert_eq!(ctx.source_app, "Code.exe");
        assert_eq!(ctx.app_label, "VS Code");
        assert_eq!(derive_friendly_app_label("chrome.exe"), "Chrome");
        assert_eq!(derive_friendly_app_label("custom-app.exe"), "Custom-app");

        let items = parse_actions_from_value(&payload);
        assert_eq!(items.len(), 5);
        assert!(items.iter().filter(|a| a.app_specific).count() == 2);

        // 1. 总览态：appSpecific 恒定置顶占据索引 0..2，通用动作紧跟其后按分类排布占据 2..5，且永不重复
        let collapsed = HashSet::new();
        let part = partition_visible_superpanel_actions(&items, "", None, &collapsed);
        assert_eq!(part.app_specific.len(), 2);
        assert_eq!(part.app_specific[0].id, "app.vscode.1");
        assert_eq!(part.app_specific[1].id, "app.vscode.2");
        assert_eq!(part.general.len(), 3);
        assert_eq!(part.general[0].id, "gen.1");
        assert_eq!(part.general[1].id, "gen.3");
        assert_eq!(part.general[2].id, "gen.2");

        let flat = visible_superpanel_actions(&items, "", None, &collapsed);
        let flat_ids: Vec<&str> = flat.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(
            flat_ids,
            vec!["app.vscode.1", "app.vscode.2", "gen.1", "gen.3", "gen.2"]
        );

        // 2. 折叠通用分组绝不影响顶部「应用专属」置顶动作的可见性与索引 0..2
        let mut collapsed_text = HashSet::new();
        collapsed_text.insert("文本处理".to_string());
        let flat_col = visible_superpanel_actions(&items, "", None, &collapsed_text);
        let col_ids: Vec<&str> = flat_col.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(col_ids, vec!["app.vscode.1", "app.vscode.2", "gen.2"]);

        // 3. 模糊搜索态：命中的 appSpecific 项同样排在前面、通用项排在后面，索引连续一致
        let flat_q = visible_superpanel_actions(&items, "开发", None, &collapsed_text);
        let q_ids: Vec<&str> = flat_q.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(q_ids, vec!["app.vscode.1", "app.vscode.2"]);

        // 4. 数字快选 Alt+1..=9 精准映射索引 0..=8，无 Alt 修饰不抢搜索框数字输入
        let alt = gpui_kit::Modifiers {
            alt: true,
            ..Default::default()
        };
        let bare = gpui_kit::Modifiers::default();
        assert_eq!(parse_superpanel_quick_digit_index("1", alt), Some(0));
        assert_eq!(parse_superpanel_quick_digit_index("9", alt), Some(8));
        assert_eq!(parse_superpanel_quick_digit_index("0", alt), None);
        assert_eq!(parse_superpanel_quick_digit_index("1", bare), None);
    }
}
