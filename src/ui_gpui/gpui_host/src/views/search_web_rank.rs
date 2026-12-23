// ─────────────────────────────────────────────────────────────────────────────
// search_web_rank.rs — Tools3000 世界级浏览器网页搜索与 7 类结果优先级引擎
//
// 核心架构（高内聚、低耦合、单一事实源 SSOT、零硬编码、0 Emoji）：
//   1. 浏览器网页搜索：
//      - 内置 13 款常用搜索引擎（默认 Bing，涵盖通用 / 开发 / 知识 / 电商）；
//      - 完整 CRUD（新增、编辑、删除、启停、设为默认、恢复内置默认），严格白名单校验 http(s):// 与 {query}/%s；
//      - RFC 3986 完整 UTF-8 URL 编码（完美处理中文、C++、&、#、?、空格）；
//      - 前缀即时触发（`<keyword> <query>` 或 `<keyword>:<query>`），不误触普通英文单词；
//      - 支持 Shift+Enter 一键用默认引擎浏览器直搜、搜索框右侧地球胶囊一键直搜与引擎速切、
//        结果列表/空态直达行与独立引擎胶囊舞台；
//   2. 7 类搜索结果来源优先级排序（与 C++ `InstalledAppIndex::fuseSearchResults` 100% 同构）：
//      - 默认顺序：应用 (`app`) -> 系统设置与命令 (`command`) -> 快捷方式 (`shortcut`) -> 文件夹 (`folder`) -> 文件 (`file`) -> 浏览器书签 (`bookmark`) -> 网页搜索 (`web`)；
//      - 支持 3 组场景一键预设、上下微调/点击调序、单类参与「全部」混排开关与一键恢复默认；
//      - 配置统一持久化至 `/search/resultTypeOrder`、`/search/disabledResultTypes`、`/search/webSearch`。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, floating_shadows, fpx, kbd_cap_compact, kbd_combo_compact, pill_shadows,
    segmented_item, segmented_track, spx, t3k_button, t3k_input, truncated_text_with_tooltip,
    BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, TYPE_CAPTION,
};

use super::SearchAppView;

pub const MAX_WEB_SEARCH_ENGINES: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchEngine {
    pub id: String,
    pub name: String,
    pub keyword: String,
    pub url_template: String,
    pub enabled: bool,
    pub builtin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchConfig {
    pub enabled: bool,
    pub default_engine_id: String,
    pub show_in_results: bool,
    pub engines: Vec<WebSearchEngine>,
}

#[derive(Debug, Clone, Copy)]
pub struct ResultTypeSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub sample: &'static str,
}

/// 7 大搜索结果来源规范元数据（默认顺序 SSOT）
pub const RESULT_TYPE_SPECS: &[ResultTypeSpec] = &[
    ResultTypeSpec {
        id: "app",
        label: "应用程序",
        icon: "app-window",
        sample: "Discord / VS Code",
    },
    ResultTypeSpec {
        id: "command",
        label: "系统设置与命令",
        icon: "sliders-horizontal",
        sample: "env / 环境变量",
    },
    ResultTypeSpec {
        id: "shortcut",
        label: "快捷方式",
        icon: "external-link",
        sample: "桌面 / .lnk",
    },
    ResultTypeSpec {
        id: "folder",
        label: "文件夹",
        icon: "folder",
        sample: "Tools3000",
    },
    ResultTypeSpec {
        id: "file",
        label: "文件",
        icon: "file-text",
        sample: "README.md",
    },
    ResultTypeSpec {
        id: "bookmark",
        label: "浏览器书签",
        icon: "bookmark",
        sample: "GitHub",
    },
    ResultTypeSpec {
        id: "web",
        label: "网页搜索",
        icon: "globe",
        sample: "Bing / Google",
    },
];

#[derive(Debug, Clone, Copy)]
pub struct ResultOrderPreset {
    pub id: &'static str,
    pub ranking_profile: &'static str,
    pub label_zh: &'static str,
    pub label_en: &'static str,
    pub order: &'static [&'static str],
}

/// 3 套场景排序预设（1:1 严格对齐 `settings_model::schema::SEARCH_RANKING_CHOICES` 与 C++ `InstalledAppIndex`）
pub const RESULT_ORDER_PRESETS: &[ResultOrderPreset] = &[
    ResultOrderPreset {
        id: "launcher",
        ranking_profile: "balanced_frecency",
        label_zh: "启动器优先",
        label_en: "Launcher First",
        order: &["app", "command", "shortcut", "folder", "file", "bookmark", "web"],
    },
    ResultOrderPreset {
        id: "files",
        ranking_profile: "files_first",
        label_zh: "文件优先",
        label_en: "Files First",
        order: &["folder", "file", "shortcut", "app", "command", "bookmark", "web"],
    },
    ResultOrderPreset {
        id: "knowledge",
        ranking_profile: "launcher_first",
        label_zh: "书签与开发",
        label_en: "Bookmarks & Dev",
        order: &["app", "command", "shortcut", "bookmark", "file", "folder", "web"],
    },
];

/// 以规范化后的 `result_type_order` 精确匹配当前激活的排序预设
pub fn active_result_order_preset(order: &[String]) -> Option<&'static str> {
    let norm = normalize_result_type_order(order);
    RESULT_ORDER_PRESETS.iter().find_map(|p| {
        if norm.len() == p.order.len() && norm.iter().zip(p.order.iter()).all(|(a, b)| a == b) {
            Some(p.id)
        } else {
            None
        }
    })
}

/// 将搜索窗预设 ID 映射为底层 `rankingProfile` 枚举值
pub fn ranking_profile_for_preset(preset_id: &str) -> &'static str {
    RESULT_ORDER_PRESETS
        .iter()
        .find(|p| p.id == preset_id)
        .map(|p| p.ranking_profile)
        .unwrap_or("balanced_frecency")
}

/// 双端 SSOT 同步：根据 `WebSearchConfig` 状态同步维护 `disabled_result_types` 中的 `"web"`
pub fn sync_web_disabled_from_web_search(web: &WebSearchConfig, disabled: &mut Vec<String>) {
    let web_visible_in_results = web.enabled && web.show_in_results;
    if web_visible_in_results {
        disabled.retain(|x| x != "web");
    } else if !disabled.iter().any(|x| x == "web") {
        disabled.push("web".to_string());
    }
}

/// 双端 SSOT 同步：在「视图与排序」切换 `"web"` 开关时同步更新 `web_search`
pub fn sync_web_search_from_result_type_toggle(
    type_id: &str,
    now_enabled: bool,
    web: &mut WebSearchConfig,
) {
    if type_id != "web" {
        return;
    }
    if now_enabled {
        web.enabled = true;
        web.show_in_results = true;
    } else {
        web.show_in_results = false;
    }
}

fn localized_preset_label(preset: &ResultOrderPreset) -> String {
    if preset.id == "launcher" {
        i18n::t_or_str("", preset.label_zh, preset.label_en)
    } else {
        i18n::tr_zh_str(preset.label_zh)
    }
}

/// 内置 13 款精选搜索引擎（默认 Bing）
pub fn default_web_search_engines() -> Vec<WebSearchEngine> {
    const SPECS: &[(&str, &str, &str, &str)] = &[
        ("bing", "Bing", "bi", "https://www.bing.com/search?q={query}"),
        ("baidu", "百度", "bd", "https://www.baidu.com/s?wd={query}"),
        ("google", "Google", "g", "https://www.google.com/search?q={query}"),
        ("ddg", "DuckDuckGo", "ddg", "https://duckduckgo.com/?q={query}"),
        ("github", "GitHub", "gh", "https://github.com/search?q={query}"),
        (
            "stackoverflow",
            "Stack Overflow",
            "so",
            "https://stackoverflow.com/search?q={query}",
        ),
        (
            "mdn",
            "MDN",
            "mdn",
            "https://developer.mozilla.org/zh-CN/search?q={query}",
        ),
        (
            "zhihu",
            "知乎",
            "zh",
            "https://www.zhihu.com/search?type=content&q={query}",
        ),
        (
            "bilibili",
            "Bilibili",
            "bl",
            "https://search.bilibili.com/all?keyword={query}",
        ),
        (
            "wikipedia",
            "维基百科",
            "wiki",
            "https://zh.wikipedia.org/w/index.php?search={query}",
        ),
        (
            "xiaohongshu",
            "小红书",
            "xhs",
            "https://www.xiaohongshu.com/search_result?keyword={query}",
        ),
        (
            "jd",
            "京东",
            "jd",
            "https://search.jd.com/Search?keyword={query}",
        ),
        (
            "taobao",
            "淘宝",
            "tb",
            "https://s.taobao.com/search?q={query}",
        ),
    ];
    SPECS
        .iter()
        .map(|&(id, name, kw, tmpl)| WebSearchEngine {
            id: id.into(),
            name: name.into(),
            keyword: kw.into(),
            url_template: tmpl.into(),
            enabled: true,
            builtin: true,
        })
        .collect()
}

impl Default for WebSearchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            default_engine_id: "bing".into(),
            show_in_results: true,
            engines: default_web_search_engines(),
        }
    }
}

impl WebSearchConfig {
    pub fn default_engine(&self) -> Option<&WebSearchEngine> {
        self.engines
            .iter()
            .find(|e| e.enabled && e.id.eq_ignore_ascii_case(&self.default_engine_id))
            .or_else(|| self.engines.iter().find(|e| e.enabled))
            .or_else(|| self.engines.first())
    }

    pub fn engine_by_id(&self, id: &str) -> Option<&WebSearchEngine> {
        self.engines
            .iter()
            .find(|e| e.id.eq_ignore_ascii_case(id))
    }

    pub fn enabled_engines(&self) -> Vec<&WebSearchEngine> {
        self.engines.iter().filter(|e| e.enabled).collect()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "enabled": self.enabled,
            "defaultEngineId": self.default_engine_id,
            "showInResults": self.show_in_results,
            "engines": self.engines.iter().map(|e| {
                json!({
                    "id": e.id,
                    "name": e.name,
                    "keyword": e.keyword,
                    "urlTemplate": e.url_template,
                    "enabled": e.enabled,
                    "builtin": e.builtin,
                })
            }).collect::<Vec<_>>()
        })
    }

    pub fn from_json(val: &Value) -> Self {
        let mut cfg = Self::default();
        let Some(obj) = val.as_object() else {
            return cfg;
        };
        if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
            cfg.enabled = en;
        }
        if let Some(show) = obj.get("showInResults").and_then(Value::as_bool) {
            cfg.show_in_results = show;
        }
        if let Some(arr) = obj.get("engines").and_then(Value::as_array) {
            let mut parsed = Vec::new();
            let mut seen = std::collections::HashSet::new();
            for item in arr {
                if parsed.len() >= MAX_WEB_SEARCH_ENGINES {
                    break;
                }
                let id = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let kw = item
                    .get("keyword")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let tmpl = item
                    .get("urlTemplate")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                if id.is_empty()
                    || name.is_empty()
                    || !is_valid_web_search_template(tmpl)
                    || !seen.insert(id.to_ascii_lowercase())
                {
                    continue;
                }
                parsed.push(WebSearchEngine {
                    id: id.to_string(),
                    name: name.to_string(),
                    keyword: kw,
                    url_template: tmpl.to_string(),
                    enabled: item.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                    builtin: item.get("builtin").and_then(Value::as_bool).unwrap_or(false),
                });
            }
            if !parsed.is_empty() {
                cfg.engines = parsed;
            }
        }
        if let Some(def_id) = obj.get("defaultEngineId").and_then(Value::as_str) {
            let trimmed = def_id.trim();
            if cfg
                .engines
                .iter()
                .any(|e| e.enabled && e.id.eq_ignore_ascii_case(trimmed))
            {
                cfg.default_engine_id = trimmed.to_string();
            }
        }
        if !cfg
            .engines
            .iter()
            .any(|e| e.enabled && e.id.eq_ignore_ascii_case(&cfg.default_engine_id))
        {
            if let Some(first) = cfg.engines.iter().find(|e| e.enabled).or(cfg.engines.first()) {
                cfg.default_engine_id = first.id.clone();
            }
        }
        cfg
    }
}

pub fn default_result_type_order() -> Vec<String> {
    RESULT_TYPE_SPECS
        .iter()
        .map(|s| s.id.to_string())
        .collect()
}

pub fn is_known_result_type(id: &str) -> bool {
    RESULT_TYPE_SPECS.iter().any(|s| s.id == id)
}

pub fn result_type_spec(id: &str) -> Option<&'static ResultTypeSpec> {
    RESULT_TYPE_SPECS.iter().find(|s| s.id == id)
}

/// 规范化 7 类结果排序序列（去重、过滤非法项并补齐缺失项）
pub fn normalize_result_type_order(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(RESULT_TYPE_SPECS.len());
    for item in raw {
        let low = item.trim().to_ascii_lowercase();
        if is_known_result_type(&low) && !out.iter().any(|x| x == &low) {
            out.push(low);
        }
    }
    for spec in RESULT_TYPE_SPECS {
        if !out.iter().any(|x| x == spec.id) {
            out.push(spec.id.to_string());
        }
    }
    out
}

pub fn normalize_disabled_result_types(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let low = item.trim().to_ascii_lowercase();
        if is_known_result_type(&low) && !out.iter().any(|x| x == &low) {
            out.push(low);
        }
    }
    out
}

/// 搜索结果 7 类排序表行高 (DIP) 与拖拽激活阈值 (DIP)
pub(super) const RESULT_ORDER_ROW_H: f32 = 34.0;
const RESULT_ORDER_DRAG_THRESHOLD_PX: f32 = 4.0;

/// 搜索结果 7 类来源原生指针拖拽状态（支持 4px 死区、强调色插入线与悬浮跟随胶囊）
#[derive(Debug, Clone)]
pub(super) struct ResultOrderDrag {
    pub type_id: String,
    pub src_idx: usize,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
    pub drop_idx: usize,
}

impl ResultOrderDrag {
    pub(super) fn start(type_id: String, src_idx: usize, start_x: f32, start_y: f32) -> Self {
        Self {
            type_id,
            src_idx,
            start_y,
            cur_x: start_x,
            cur_y: start_y,
            active: false,
            drop_idx: src_idx,
        }
    }

    /// 推进一次指针移动；返回是否触发了需要重绘的状态变化（死区激活、目标槽位或有效位移变化）
    pub(super) fn update_pointer(&mut self, cur_x: f32, cur_y: f32, list_len: usize) -> bool {
        let prev_active = self.active;
        let prev_drop = self.drop_idx;
        let moved = (cur_x - self.cur_x).abs() >= 0.01 || (cur_y - self.cur_y).abs() >= 0.01;
        self.cur_x = cur_x;
        self.cur_y = cur_y;
        if !self.active && (cur_y - self.start_y).abs() >= RESULT_ORDER_DRAG_THRESHOLD_PX {
            self.active = true;
        }
        if self.active {
            self.drop_idx =
                compute_result_order_drop_index(self.src_idx, list_len, self.start_y, cur_y);
        }
        self.active != prev_active || self.drop_idx != prev_drop || (self.active && moved)
    }

    /// 结束拖拽并计算新排序序列（未跨越死区或顺序未实质变化时返回 `None`）
    pub(super) fn finish(self, order: &[String]) -> Option<Vec<String>> {
        if !self.active {
            return None;
        }
        reorder_result_type_slice(order, self.src_idx, self.drop_idx)
    }
}

/// 纯函数：根据起始行索引与垂直位移计算精确插入槽位 (`0..=len`)，与滚动容器偏移完全解耦零漂移
pub(super) fn compute_result_order_drop_index(
    src_idx: usize,
    len: usize,
    start_y: f32,
    cur_y: f32,
) -> usize {
    if len == 0 {
        return 0;
    }
    let rel_y = (src_idx as f32 + 0.5) * RESULT_ORDER_ROW_H + (cur_y - start_y);
    let slot = (rel_y / RESULT_ORDER_ROW_H).round() as isize;
    slot.clamp(0, len as isize) as usize
}

/// 纯函数：将 `src_idx` 移动到插入槽位 `drop_idx` (`0..=len`)；若顺序未实质变化返回 `None`
pub(super) fn reorder_result_type_slice(
    order: &[String],
    src_idx: usize,
    drop_idx: usize,
) -> Option<Vec<String>> {
    let len = order.len();
    if src_idx >= len || drop_idx > len {
        return None;
    }
    if drop_idx == src_idx || drop_idx == src_idx + 1 {
        return None;
    }
    let mut next = order.to_vec();
    let item = next.remove(src_idx);
    let target = if drop_idx > src_idx {
        drop_idx - 1
    } else {
        drop_idx
    };
    next.insert(target.min(next.len()), item);
    if next == order {
        None
    } else {
        Some(next)
    }
}

/// 判断用户是否将「网页搜索」排在文件与文件夹之前（决定列表直达条置顶还是垫底）
pub fn is_web_prioritized_before_files(order: &[String]) -> bool {
    let norm = normalize_result_type_order(order);
    let web_pos = norm.iter().position(|x| x == "web").unwrap_or(norm.len());
    let file_pos = norm
        .iter()
        .position(|x| x == "file" || x == "folder")
        .unwrap_or(norm.len());
    web_pos < file_pos
}

/// RFC 3986 UTF-8 URL 参数编码（完美转义中文、空格、+、&、#、? 等特殊符号）
pub fn percent_encode_uri_component(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(*b as char);
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

/// 校验自定义搜索引擎 URL 模板安全性（仅放行 http/https 且必须包含 `{query}` 或 `%s`）
pub fn is_valid_web_search_template(tmpl: &str) -> bool {
    let trimmed = tmpl.trim();
    if trimmed.is_empty() || trimmed.len() > 512 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if !(low.starts_with("https://") || low.starts_with("http://")) {
        return false;
    }
    trimmed.contains("{query}") || trimmed.contains("%s")
}

/// 使用指定模板与关键词生成安全的浏览器搜索 URL
pub fn build_web_search_url(template: &str, query: &str) -> Option<String> {
    let trimmed = template.trim();
    if !is_valid_web_search_template(trimmed) {
        return None;
    }
    let encoded = percent_encode_uri_component(query.trim());
    let url = if trimmed.contains("{query}") {
        trimmed.replace("{query}", &encoded)
    } else {
        trimmed.replace("%s", &encoded)
    };
    Some(url)
}

/// 解析输入开头的搜索引擎触发词：支持 `<keyword> <query>`（含刚敲完空格触发胶囊）与 `<keyword>:<query>`
pub fn detect_web_engine_trigger<'a>(
    raw_query: &str,
    cfg: &'a WebSearchConfig,
) -> Option<(&'a WebSearchEngine, String)> {
    if !cfg.enabled {
        return None;
    }
    let trimmed_start = raw_query.trim_start();
    if trimmed_start.is_empty() {
        return None;
    }

    // 1. 空格触发（如 `bi rust`、`g `、`bd 环境变量`），绝不误触普通英文单词
    if let Some(sp_idx) = trimmed_start.find(|c: char| c == ' ' || c == '\t') {
        let head = &trimmed_start[..sp_idx];
        let rest = trimmed_start[sp_idx + 1..].trim_start();
        if !head.is_empty() && !head.contains(':') && !head.contains('\\') && !head.contains('/') {
            let head_low = head.to_ascii_lowercase();
            if let Some(eng) = cfg
                .engines
                .iter()
                .find(|e| e.enabled && !e.keyword.is_empty() && e.keyword == head_low)
            {
                return Some((eng, rest.to_string()));
            }
        }
    }

    // 2. 冒号显式触发（如 `g:rust`、`bd:天气`），避开 Everything 内置算子与盘符 `C:\`
    let norm_colon = trimmed_start.replace('\u{FF1A}', ":");
    if let Some(c_idx) = norm_colon.find(':') {
        let head = &norm_colon[..c_idx];
        let rest = &norm_colon[c_idx + 1..];
        if !rest.starts_with('\\') && !rest.starts_with('/') && !head.is_empty() {
            let head_low = head.to_ascii_lowercase();
            // 严禁抢占 Everything/Tools3000 保留算子前缀
            const RESERVED_OPS: &[&str] = &[
                "app", "bm", "bookmark", "cmd", "set", "setting", "settings", "ws", "workspace",
                "content", "ext", "dm", "dc", "size", "path", "parent", "folder", "file", "doc",
                "pic", "video", "audio", "zip", "code", "depth", "len", "empty", "wfn", "ww",
                "exact", "startwith", "endwith", "sort", "regex", "http", "https",
            ];
            if !RESERVED_OPS.contains(&head_low.as_str()) {
                if let Some(eng) = cfg
                    .engines
                    .iter()
                    .find(|e| e.enabled && !e.keyword.is_empty() && e.keyword == head_low)
                {
                    return Some((eng, rest.trim_start().to_string()));
                }
            }
        }
    }

    None
}

/// 搜索引擎品牌点缀色（高辨识度，零 Emoji）
pub fn engine_brand_hex(engine_id: &str) -> u32 {
    match engine_id {
        "bing" => 0x008373,
        "baidu" => 0x2932E1,
        "google" => 0x4285F4,
        "ddg" => 0xDE5833,
        "github" => 0x6E40C9,
        "stackoverflow" => 0xF48024,
        "mdn" => 0x0EA5E9,
        "zhihu" => 0x0066FF,
        "bilibili" => 0xFB7299,
        "wikipedia" => 0x64748B,
        "xiaohongshu" => 0xFF2442,
        "jd" => 0xE1251B,
        "taobao" => 0xFF5000,
        _ => 0x2563EB,
    }
}

#[derive(Debug, Clone)]
pub struct WebEngineEditorState {
    pub editing_id: Option<String>, // None = 新建自定义引擎
}

// ─────────────────────────────────────────────────────────────────────────────
// SearchAppView 方法扩展：网页搜索动作、结果排序调优与设置弹窗 UI 渲染
// ─────────────────────────────────────────────────────────────────────────────

impl SearchAppView {
    /// 获取当前正在生效的显式搜索引擎（输入框胶囊锁定）
    pub(super) fn active_web_engine(&self) -> Option<WebSearchEngine> {
        let eid = self.active_web_engine_id.as_deref()?;
        self.settings
            .web_search
            .engine_by_id(eid)
            .filter(|e| e.enabled)
            .cloned()
    }

    /// 获取默认搜索引擎（默认 Bing）
    pub(super) fn default_web_engine(&self) -> Option<WebSearchEngine> {
        self.settings.web_search.default_engine().cloned()
    }

    /// 清除搜索框激活的搜索引擎胶囊
    pub(super) fn clear_active_web_engine(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_web_engine_id.take().is_some() {
            self.query_input.update(cx, |st, cx| st.focus(window, cx));
            self.trigger_search(cx);
        }
    }

    /// 用指定搜索引擎（或默认引擎）在默认浏览器打开关键词搜索
    pub(super) fn open_web_search_with_engine(
        &mut self,
        engine_id: Option<&str>,
        raw_query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let q = raw_query.trim();
        if q.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("请输入要搜索的关键词后再执行网页搜索"));
            cx.notify();
            return false;
        }
        let engine = engine_id
            .and_then(|id| self.settings.web_search.engine_by_id(id))
            .or_else(|| self.settings.web_search.default_engine())
            .cloned();
        let Some(eng) = engine else {
            self.action_notice = Some(i18n::tr_zh_str("未找到可用的搜索引擎，请在搜索设置中启用"));
            cx.notify();
            return false;
        };
        let eng_disp = i18n::tr_zh_str(&eng.name);
        let Some(url) = build_web_search_url(&eng.url_template, q) else {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "搜索引擎「{{name}}」URL 模板无效（需以 http(s):// 开头并含 {query}）",
                &[("name", &eng_disp)],
            ));
            cx.notify();
            return false;
        };

        let hist_entry = if eng.keyword.is_empty() {
            q.to_string()
        } else {
            format!("{} {}", eng.keyword, q)
        };
        self.record_search_history(&hist_entry, cx);
        self.open_external_https_url(
            &url,
            i18n::tr_zh_fmt_str(
                "已在浏览器使用 {{engine}} 搜索：{{query}}",
                &[("engine", &eng_disp), ("query", q)],
            ),
            window,
            cx,
        );
        true
    }

    /// 安全打开已校验的 http(s) URL（联机经 `system.openUrl` -> `WinUtils::openUrl`，离线走 `explorer.exe` 无 cmd 注入风险）
    pub(super) fn open_external_https_url(
        &mut self,
        url: &str,
        notice: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let low = url.to_ascii_lowercase();
        if !(low.starts_with("https://") || low.starts_with("http://")) {
            return;
        }
        if crate::host_router::is_ipc_connected() {
            tools3000_ipc_client::call_rpc_fire_and_forget(
                "search",
                "system.openUrl",
                json!({ "url": url }),
            );
        } else {
            let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
        }
        self.web_quick_picker_open = false;
        self.action_notice = Some(notice);
        self.maybe_hide_after_open(window, cx);
        cx.notify();
    }

    /// 持久化结果类型排序与启停配置并同步单一事实源底层开关，零竞态立即重搜
    pub(super) fn persist_result_type_ranking(&mut self, cx: &mut Context<Self>) {
        self.settings.result_type_order =
            normalize_result_type_order(&self.settings.result_type_order);
        self.settings.disabled_result_types =
            normalize_disabled_result_types(&self.settings.disabled_result_types);
        let app_dis = self.settings.disabled_result_types.iter().any(|x| x == "app");
        let cmd_dis = self.settings.disabled_result_types.iter().any(|x| x == "command");
        let bm_dis = self.settings.disabled_result_types.iter().any(|x| x == "bookmark");
        self.settings.enable_apps_and_commands = !(app_dis && cmd_dis);
        self.settings.include_bookmarks = !bm_dis;
        self.save_settings_patch(json!({
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": self.settings.disabled_result_types,
            "enableAppsAndCommands": self.settings.enable_apps_and_commands,
            "includeBookmarks": self.settings.include_bookmarks,
            "webSearch": self.settings.web_search.to_json(),
        }));
        self.trigger_search(cx);
    }

    pub(super) fn move_result_type_order(
        &mut self,
        type_id: &str,
        delta: isize,
        cx: &mut Context<Self>,
    ) {
        let mut order = normalize_result_type_order(&self.settings.result_type_order);
        let Some(idx) = order.iter().position(|x| x == type_id) else {
            return;
        };
        let target = (idx as isize + delta).clamp(0, (order.len() - 1) as isize) as usize;
        if target == idx {
            return;
        }
        let item = order.remove(idx);
        order.insert(target, item);
        self.settings.result_type_order = order;
        self.persist_result_type_ranking(cx);
        if let Some(spec) = result_type_spec(type_id) {
            let lbl = i18n::tr_zh_str(spec.label);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已将「{{label}}」调至第 {{rank}} 优先级",
                &[("label", &lbl), ("rank", &(target + 1).to_string())],
            ));
        }
        cx.notify();
    }

    pub(super) fn begin_result_order_drag(
        &mut self,
        type_id: String,
        src_idx: usize,
        cur_x: f32,
        cur_y: f32,
        cx: &mut Context<Self>,
    ) {
        self.result_order_drag = Some(ResultOrderDrag::start(type_id, src_idx, cur_x, cur_y));
        cx.notify();
    }

    pub(super) fn handle_result_order_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.result_order_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_result_order_drag(cx);
            return;
        }
        let Some(mut drag) = self.result_order_drag.clone() else {
            return;
        };
        let cur_x = f32::from(ev.position.x);
        let cur_y = f32::from(ev.position.y);
        let len = normalize_result_type_order(&self.settings.result_type_order).len();
        let changed = drag.update_pointer(cur_x, cur_y, len);
        self.result_order_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn finish_result_order_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.result_order_drag.take() else {
            return;
        };
        let type_id = drag.type_id.clone();
        let order = normalize_result_type_order(&self.settings.result_type_order);
        if let Some(next_order) = drag.finish(&order) {
            let final_rank = next_order
                .iter()
                .position(|x| x == &type_id)
                .map(|i| i + 1)
                .unwrap_or(1);
            self.settings.result_type_order = next_order;
            self.persist_result_type_ranking(cx);
            if let Some(spec) = result_type_spec(&type_id) {
                let lbl = i18n::tr_zh_str(spec.label);
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已将「{{label}}」调至第 {{rank}} 优先级",
                    &[("label", &lbl), ("rank", &final_rank.to_string())],
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_result_order_drag(&mut self, cx: &mut Context<Self>) {
        if self.result_order_drag.take().is_some() {
            cx.notify();
        }
    }

    /// 渲染结果排序拖拽时的全窗透明接管遮罩与跟随鼠标悬浮预览行（未跨 4px 死区时仅轻捕获不闪幽灵卡）
    pub(super) fn render_result_order_drag_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(drag) = self.result_order_drag.as_ref() else {
            return div().into_any_element();
        };
        let is_active = drag.active;
        let ghost = is_active.then(|| {
            let spec = result_type_spec(&drag.type_id).unwrap_or(&RESULT_TYPE_SPECS[0]);
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(320.0);
            let vp_h = f32::from(vp.height).max(240.0);
            let ghost_w = 248.0f32;
            let ghost_h = 34.0f32;
            let gx = (drag.cur_x - 36.0).clamp(8.0, (vp_w - ghost_w - 8.0).max(8.0));
            let gy = (drag.cur_y - ghost_h * 0.5).clamp(8.0, (vp_h - ghost_h - 8.0).max(8.0));
            let display_rank = if drag.drop_idx > drag.src_idx {
                drag.drop_idx
            } else {
                drag.drop_idx + 1
            };

            h_dir()
                .absolute()
                .left(px(gx))
                .top(px(gy))
                .w(px(ghost_w))
                .h(px(ghost_h))
                .px(px(10.0))
                .gap(px(7.0))
                .rounded(px(R_CONTROL + 2.0))
                .items_center()
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .occlude()
                .child(lucide_svg("grip-vertical", 12.5).text_color(pal.accent_text))
                .child(
                    div()
                        .size(px(19.0))
                        .flex_shrink_0()
                        .rounded(px(99.0))
                        .bg(pal.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(cached_mono_font_family())
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .child(ltr_isolate(&format!("{display_rank}"))),
                )
                .child(lucide_svg(spec.icon, 13.5).text_color(pal.accent_text))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(i18n::tr_zh(spec.label)),
                )
        });

        div()
            .id("result-order-drag-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .when(is_active, |d| d.cursor_grabbing())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_result_order_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_result_order_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    this.finish_result_order_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_result_order_drag(cx);
                }),
            )
            .when_some(ghost, |root, card| root.child(card))
            .into_any_element()
    }

    pub(super) fn toggle_result_type_enabled(&mut self, type_id: &str, cx: &mut Context<Self>) {
        if !is_known_result_type(type_id) {
            return;
        }
        let currently_disabled = self
            .settings
            .disabled_result_types
            .iter()
            .any(|x| x == type_id);
        if currently_disabled {
            self.settings
                .disabled_result_types
                .retain(|x| x != type_id);
            sync_web_search_from_result_type_toggle(type_id, true, &mut self.settings.web_search);
        } else {
            // 保护至少保留 1 类参与「全部」综合检索，防止列表永久空白
            let active_count = RESULT_TYPE_SPECS
                .len()
                .saturating_sub(self.settings.disabled_result_types.len());
            if active_count <= 1 {
                self.action_notice = Some(i18n::tr_zh_str("至少需保留 1 类结果参与综合搜索"));
                cx.notify();
                return;
            }
            self.settings.disabled_result_types.push(type_id.to_string());
            sync_web_search_from_result_type_toggle(type_id, false, &mut self.settings.web_search);
        }
        self.persist_result_type_ranking(cx);
        cx.notify();
    }

    pub(super) fn apply_result_order_preset(
        &mut self,
        preset_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(preset) = RESULT_ORDER_PRESETS.iter().find(|p| p.id == preset_id) else {
            return;
        };
        self.settings.result_type_order = preset.order.iter().map(|s| (*s).to_string()).collect();
        self.settings.disabled_result_types.clear();
        // 同步对应底层 rankingProfile 与 webSearch 可见性，确保全链路协同
        let next_profile = ranking_profile_for_preset(preset.id);
        self.settings.ranking_profile = next_profile.into();
        self.settings.enable_apps_and_commands = true;
        self.settings.include_bookmarks = true;
        self.settings.web_search.enabled = true;
        self.settings.web_search.show_in_results = true;
        self.save_settings_patch(json!({
            "rankingProfile": next_profile,
            "resultTypeOrder": self.settings.result_type_order,
            "disabledResultTypes": [],
            "enableAppsAndCommands": true,
            "includeBookmarks": true,
            "webSearch": self.settings.web_search.to_json(),
        }));
        let preset_lbl = localized_preset_label(preset);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已套用排序预设：{{label}}",
            &[("label", &preset_lbl)],
        ));
        self.trigger_search(cx);
    }

    /// 持久化整个 `webSearch` 配置到后端，并同步维护 `disabledResultTypes` 中的 `"web"`
    pub(super) fn persist_web_search_config(&mut self, cx: &mut Context<Self>) {
        sync_web_disabled_from_web_search(
            &self.settings.web_search,
            &mut self.settings.disabled_result_types,
        );
        self.save_settings_patch(json!({
            "webSearch": self.settings.web_search.to_json(),
            "disabledResultTypes": self.settings.disabled_result_types,
        }));
        cx.notify();
    }

    pub(super) fn open_web_engine_editor(
        &mut self,
        editing_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(ref eid) = editing_id {
            if let Some(eng) = self.settings.web_search.engine_by_id(eid).cloned() {
                self.web_eng_name_input
                    .update(cx, |st, cx| st.set_value(eng.name, window, cx));
                self.web_eng_kw_input
                    .update(cx, |st, cx| st.set_value(eng.keyword, window, cx));
                self.web_eng_url_input
                    .update(cx, |st, cx| st.set_value(eng.url_template, window, cx));
            }
        } else {
            self.web_eng_name_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.web_eng_kw_input
                .update(cx, |st, cx| st.set_value(String::new(), window, cx));
            self.web_eng_url_input.update(cx, |st, cx| {
                st.set_value("https://example.com/search?q={query}", window, cx)
            });
        }
        self.web_engine_editor = Some(WebEngineEditorState { editing_id });
        cx.notify();
    }

    pub(super) fn save_web_engine_from_editor(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = self.web_eng_name_input.read(cx).value().trim().to_string();
        let keyword = self
            .web_eng_kw_input
            .read(cx)
            .value()
            .trim()
            .to_ascii_lowercase();
        let url_tmpl = self.web_eng_url_input.read(cx).value().trim().to_string();

        if name.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("请填写搜索引擎名称"));
            cx.notify();
            return;
        }
        if !is_valid_web_search_template(&url_tmpl) {
            self.action_notice = Some(i18n::tr_zh_str(
                "URL 模板需以 https:// 或 http:// 开头，且包含 {query} 或 %s 占位符",
            ));
            cx.notify();
            return;
        }
        if keyword.contains(char::is_whitespace) || keyword.contains(':') {
            self.action_notice = Some(i18n::tr_zh_str("触发关键词不能包含空格或冒号"));
            cx.notify();
            return;
        }

        let editing_id = self
            .web_engine_editor
            .as_ref()
            .and_then(|e| e.editing_id.clone());

        if !keyword.is_empty() {
            let dup = self.settings.web_search.engines.iter().any(|e| {
                e.keyword == keyword
                    && editing_id
                        .as_deref()
                        .map(|eid| !e.id.eq_ignore_ascii_case(eid))
                        .unwrap_or(true)
            });
            if dup {
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "触发关键词「{{keyword}}」已被其他引擎占用",
                    &[("keyword", &keyword)],
                ));
                cx.notify();
                return;
            }
        }

        if let Some(eid) = editing_id {
            if let Some(target) = self
                .settings
                .web_search
                .engines
                .iter_mut()
                .find(|e| e.id.eq_ignore_ascii_case(&eid))
            {
                target.name = name.clone();
                target.keyword = keyword;
                target.url_template = url_tmpl;
            }
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已更新搜索引擎：{{name}}",
                &[("name", &name)],
            ));
        } else {
            if self.settings.web_search.engines.len() >= MAX_WEB_SEARCH_ENGINES {
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "最多支持配置 {{max}} 个搜索引擎",
                    &[("max", &MAX_WEB_SEARCH_ENGINES.to_string())],
                ));
                cx.notify();
                return;
            }
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            let new_id = format!("custom_{ts}");
            self.settings.web_search.engines.push(WebSearchEngine {
                id: new_id,
                name: name.clone(),
                keyword,
                url_template: url_tmpl,
                enabled: true,
                builtin: false,
            });
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已新增自定义搜索引擎：{{name}}",
                &[("name", &name)],
            ));
        }

        self.web_engine_editor = None;
        self.web_eng_name_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.web_eng_kw_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.web_eng_url_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.persist_web_search_config(cx);
    }

    /// 渲染主界面纯引擎胶囊态专属「浏览器网页搜索」舞台（敲 `bi ` / `g ` / `bd ` / `gh ` 时呈现）
    pub(super) fn render_web_search_stage(
        &self,
        active_eng: &WebSearchEngine,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.query.trim().to_string();
        let enabled_engines: Vec<WebSearchEngine> = self
            .settings
            .web_search
            .engines
            .iter()
            .filter(|e| e.enabled)
            .cloned()
            .collect();
        let preview_url = if q.is_empty() {
            active_eng.url_template.clone()
        } else {
            build_web_search_url(&active_eng.url_template, &q)
                .unwrap_or_else(|| active_eng.url_template.clone())
        };
        let brand_color = crate::theme_bridge::calibrated_rgb(engine_brand_hex(&active_eng.id));
        let eng_id_open = active_eng.id.clone();
        let eng_disp = i18n::tr_zh_str(&active_eng.name);
        let q_open = q.clone();

        v_flex()
            .size_full()
            .p(px(20.0))
            .gap(px(14.0))
            .child(
                // 顶部主直达卡片
                h_dir()
                    .id("web-stage-primary-card")
                    .w_full()
                    .flex_wrap()
                    .p(px(16.0))
                    .rounded(px(R_CARD))
                    .bg(pal.accent_soft)
                    .border_1()
                    .border_color(pal.accent_border)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_web_search_with_engine(Some(&eng_id_open), &q_open, window, cx);
                    }))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .gap(px(12.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(38.0))
                                    .flex_shrink_0()
                                    .rounded(px(9.0))
                                    .bg(hex_alpha(
                                        engine_brand_hex(&active_eng.id),
                                        if pal.dark { 0x36 } else { 0x1E },
                                    ))
                                    .border_1()
                                    .border_color(hex_alpha(
                                        engine_brand_hex(&active_eng.id),
                                        if pal.dark { 0x70 } else { 0x45 },
                                    ))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("globe", 18.0).text_color(brand_color)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(3.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(if q.is_empty() {
                                                        i18n::tr_zh_fmt(
                                                            "输入关键词，按 {{key}} 在 {{engine}} 中搜索",
                                                            &[("key", "Enter"), ("engine", &eng_disp)],
                                                        )
                                                    } else {
                                                        i18n::tr_zh_fmt(
                                                            "在 {{engine}} 中搜索「{{query}}」",
                                                            &[("engine", &eng_disp), ("query", &q)],
                                                        )
                                                    }),
                                            )
                                            .when(!active_eng.keyword.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px(px(6.0))
                                                        .py(px(1.0))
                                                        .rounded(px(R_CHIP))
                                                        .bg(pal.surface_bg)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .font_family(cached_mono_font_family())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_secondary)
                                                        .child(ltr_isolate(&format!(
                                                            "{} ",
                                                            active_eng.keyword
                                                        ))),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(ltr_isolate(&preview_url)),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(kbd_cap_compact("Enter", pal))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(i18n::tr_zh("浏览器打开")),
                            ),
                    ),
            )
            // 下方全量已启用引擎速切网格
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("一键切换或直达其他搜索引擎")),
                            )
                            .child(
                                div()
                                    .id("web-stage-open-settings")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prefs_active_tab = "web";
                                        this.prefs_drawer_open = true;
                                        cx.notify();
                                    }))
                                    .child(i18n::tr_zh("管理与自定义引擎…")),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_wrap()
                            .gap(px(7.0))
                            .children(enabled_engines.into_iter().enumerate().map(|(idx, eng)| {
                                let is_cur = eng.id == active_eng.id;
                                let eid = eng.id.clone();
                                let q_click = q.clone();
                                let dot_col =
                                    crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                                h_dir()
                                    .id(SharedString::from(format!("web-stage-eng-{idx}")))
                                    .h(px(32.0))
                                    .px(px(10.0))
                                    .gap(px(6.5))
                                    .items_center()
                                    .rounded(px(R_CONTROL))
                                    .bg(if is_cur {
                                        pal.accent_soft
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if is_cur {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if q_click.is_empty() {
                                            this.active_web_engine_id = Some(eid.clone());
                                            this.query_input
                                                .update(cx, |st, cx| st.focus(window, cx));
                                            cx.notify();
                                        } else {
                                            this.open_web_search_with_engine(
                                                Some(&eid),
                                                &q_click,
                                                window,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(div().size(px(7.0)).flex_shrink_0().rounded(px(99.0)).bg(dot_col))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if is_cur {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if is_cur {
                                                pal.accent_text
                                            } else {
                                                pal.text_primary
                                            })
                                            .child(i18n::tr_zh(&eng.name)),
                                    )
                                    .when(!eng.keyword.is_empty(), |row| {
                                        row.child(
                                            div()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(ltr_isolate(&eng.keyword)),
                                        )
                                    })
                            })),
                    ),
            )
    }

    /// 渲染结果列表顶部/底部的紧凑「浏览器网页搜索直达条」（按 `resultTypeOrder` 中 `"web"` 优先级动态定位）
    pub(super) fn render_web_result_strip(
        &self,
        pal: GpuiPalette,
        at_top: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if !self.settings.web_search.enabled || !self.settings.web_search.show_in_results {
            return None;
        }
        if self
            .settings
            .disabled_result_types
            .iter()
            .any(|x| x == "web")
        {
            return None;
        }
        let q = self.query.trim().to_string();
        if q.is_empty() || self.active_web_engine_id.is_some() {
            return None;
        }
        let def_eng = self.default_web_engine()?;
        let def_id = def_eng.id.clone();
        let def_name = i18n::tr_zh_str(&def_eng.name);
        let q_def = q.clone();

        // 挑选最多 4 个快捷切换引擎（排除默认引擎本身）
        let alt_engines: Vec<WebSearchEngine> = self
            .settings
            .web_search
            .engines
            .iter()
            .filter(|e| e.enabled && e.id != def_eng.id)
            .take(4)
            .cloned()
            .collect();

        Some(
            h_dir()
                .w_full()
                .flex_wrap()
                .flex_shrink_0()
                .px(px(14.0))
                .py(px(6.0))
                .gap(px(8.0))
                .items_center()
                .justify_between()
                .bg(pal.surface_bg)
                .when(at_top, |r| r.border_b_1().border_color(pal.border_hairline))
                .when(!at_top, |r| r.border_t_1().border_color(pal.border_hairline))
                .child(
                    h_dir()
                        .id("web-strip-default-open")
                        .flex_1()
                        .min_w(px(180.0))
                        .h(px(28.0))
                        .px(px(9.0))
                        .gap(px(7.0))
                        .items_center()
                        .rounded(px(R_CONTROL))
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.open_web_search_with_engine(Some(&def_id), &q_def, window, cx);
                        }))
                        .child(
                            lucide_svg("globe", 13.5)
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .child(i18n::tr_zh_fmt(
                                    "在 {{engine}} 中搜索「{{query}}」",
                                    &[("engine", &def_name), ("query", &q)],
                                )),
                        )
                        .child(kbd_combo_compact("Shift+Enter", pal)),
                )
                .child(
                    h_dir()
                        .flex_wrap()
                        .flex_shrink_0()
                        .gap(px(4.5))
                        .items_center()
                        .children(alt_engines.into_iter().enumerate().map(|(i, eng)| {
                            let eid = eng.id.clone();
                            let q_alt = q.clone();
                            let dot_c =
                                crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                            h_dir()
                                .id(SharedString::from(format!("web-strip-alt-{i}")))
                                .h(px(24.0))
                                .px(px(7.5))
                                .gap(px(4.5))
                                .items_center()
                                .rounded(px(R_CHIP))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong).border_color(pal.border_strong))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_web_search_with_engine(
                                        Some(&eid),
                                        &q_alt,
                                        window,
                                        cx,
                                    );
                                }))
                                .child(div().size(px(5.5)).flex_shrink_0().rounded(px(99.0)).bg(dot_c))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh(&eng.name)),
                                )
                        })),
                )
                .into_any_element(),
        )
    }

    /// 渲染搜索设置弹窗 -> 「视图与排序」内的 7 类搜索结果来源优先级配置卡片
    pub(super) fn render_result_type_order_section(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let order = normalize_result_type_order(&self.settings.result_type_order);
        let active_preset = active_result_order_preset(&order);

        v_flex()
            .w_full()
            .gap(px(7.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("搜索结果排序顺序（综合「全部」视图）")),
                    )
                    .child(
                        segmented_track(pal).flex_wrap().children(RESULT_ORDER_PRESETS.iter().map(
                            |preset| {
                                let pid = preset.id;
                                segmented_item(
                                    SharedString::from(format!("prefs-rord-pre-{pid}")),
                                    localized_preset_label(preset),
                                    active_preset == Some(pid),
                                    22.0,
                                    pal,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.apply_result_order_preset(pid, cx);
                                }))
                            },
                        )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "拖拽调整显示优先级，右侧开关控制是否参与「全部」混排",
                        "Drag rows to set priority; toggle switches to include in All",
                    )),
            )
            .child({
                let active_drag = self.result_order_drag.as_ref().filter(|d| d.active);
                let drag_src_idx = active_drag.map(|d| d.src_idx);
                let drag_drop_idx = active_drag.map(|d| d.drop_idx);
                let total_rows = order.len();
                let render_drop_line = || {
                    h_dir()
                        .w_full()
                        .h(px(2.0))
                        .items_center()
                        .bg(pal.accent)
                        .child(
                            div()
                                .size(px(6.0))
                                .rounded(px(99.0))
                                .bg(pal.accent)
                                .flex_shrink_0(),
                        )
                };

                v_flex()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .children(order.iter().enumerate().map(|(idx, tid)| {
                        let spec = result_type_spec(tid).unwrap_or(&RESULT_TYPE_SPECS[0]);
                        let enabled = !self
                            .settings
                            .disabled_result_types
                            .iter()
                            .any(|x| x == tid);
                        let is_first = idx == 0;
                        let is_last = idx + 1 >= total_rows;
                        let is_dragging_self = drag_src_idx == Some(idx);
                        let show_drop_before = drag_drop_idx == Some(idx)
                            && drag_src_idx.is_some_and(|s| idx != s && idx != s + 1);
                        let show_drop_after_last = is_last
                            && drag_drop_idx == Some(total_rows)
                            && drag_src_idx.is_some_and(|s| s + 1 != total_rows);
                        let tid_drag = tid.clone();
                        let tid_up = tid.clone();
                        let tid_dn = tid.clone();
                        let tid_tg = tid.clone();
                        let row_group: SharedString = format!("rord-grp-{tid}").into();

                        let spec_label = i18n::tr_zh(spec.label);
                        let spec_sample = if spec.id == "app" {
                            SharedString::from(self.region.app_sample(&i18n::locale_code()))
                        } else {
                            i18n::tr_zh(spec.sample)
                        };

                        v_flex()
                            .w_full()
                            .when(show_drop_before, |col| col.child(render_drop_line()))
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("rord-row-{tid}")))
                                    .group(row_group.clone())
                                    .w_full()
                                    .h(px(RESULT_ORDER_ROW_H))
                                    .px(px(9.0))
                                    .gap(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .cursor_grab()
                                    .when(idx > 0 && !show_drop_before, |r| {
                                        r.border_t_1().border_color(pal.border_hairline)
                                    })
                                    .when(!enabled && !is_dragging_self, |r| r.opacity(0.56))
                                    .when(is_dragging_self, |r| r.opacity(0.32).bg(pal.control_track))
                                    .when(active_drag.is_none(), |r| r.hover(|s| s.bg(pal.wash)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.begin_result_order_drag(
                                                tid_drag.clone(),
                                                idx,
                                                f32::from(ev.position.x),
                                                f32::from(ev.position.y),
                                                cx,
                                            );
                                        }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("grip-vertical", 12.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .size(px(19.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(99.0))
                                                    .bg(if enabled && idx < 2 {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if enabled && idx < 2 {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .child(ltr_isolate(&format!("{}", idx + 1))),
                                            )
                                            .child(
                                                lucide_svg(spec.icon, 13.5)
                                                    .flex_shrink_0()
                                                    .text_color(if enabled {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .max_w(px(155.0))
                                                    .truncate()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(spec_label),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(spec_sample),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(4.0))
                                            .items_center()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            // 悬停轻浮现微调箭头（常态隐身让右侧视觉 100% 干净）
                                            .child(
                                                h_dir()
                                                    .gap(px(2.0))
                                                    .items_center()
                                                    .invisible()
                                                    .when(active_drag.is_none(), |el| {
                                                        el.group_hover(row_group.clone(), |s| {
                                                            s.visible()
                                                        })
                                                    })
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "rord-up-{tid}"
                                                            )))
                                                            .size(px(20.0))
                                                            .rounded(px(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(!is_first, |el| {
                                                                el.cursor_pointer()
                                                                    .hover(|s| s.bg(pal.wash_strong))
                                                            })
                                                            .when(is_first, |el| el.opacity(0.28))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if !is_first {
                                                                        this.move_result_type_order(
                                                                            &tid_up, -1, cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(
                                                                lucide_svg("chevron-up", 12.5)
                                                                    .text_color(pal.text_secondary),
                                                            ),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(SharedString::from(format!(
                                                                "rord-dn-{tid}"
                                                            )))
                                                            .size(px(20.0))
                                                            .rounded(px(4.0))
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(!is_last, |el| {
                                                                el.cursor_pointer()
                                                                    .hover(|s| s.bg(pal.wash_strong))
                                                            })
                                                            .when(is_last, |el| el.opacity(0.28))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    if !is_last {
                                                                        this.move_result_type_order(
                                                                            &tid_dn, 1, cx,
                                                                        );
                                                                    }
                                                                },
                                                            ))
                                                            .child(
                                                                lucide_svg("chevron-down", 12.5)
                                                                    .text_color(pal.text_secondary),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id(SharedString::from(format!("rord-tg-{tid}")))
                                                    .w(px(30.0))
                                                    .h(px(17.0))
                                                    .p(px(2.0))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .justify_end()
                                                    .when(!enabled, |el| el.justify_start())
                                                    .cursor_pointer()
                                                    .bg(if enabled {
                                                        pal.accent
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.toggle_result_type_enabled(&tid_tg, cx);
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(13.0))
                                                            .rounded(px(99.0))
                                                            .bg(gpui_kit::white())
                                                            .shadow(pill_shadows(pal.dark)),
                                                    ),
                                            ),
                                    ),
                            )
                            .when(show_drop_after_last, |col| col.child(render_drop_line()))
                    }))
            })
    }

    /// 渲染搜索设置弹窗 -> 「网页搜索」独立页签（总开关 + 列表快捷条 + 内置/自定义引擎全量 CRUD）
    pub(super) fn render_web_search_prefs_tab(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ws = &self.settings.web_search;
        let def_name = ws
            .default_engine()
            .map(|e| i18n::tr_zh_str(&e.name))
            .unwrap_or_else(|| "Bing".into());
        let engines_snap = ws.engines.clone();
        let def_id = ws.default_engine_id.clone();
        let editor_open = self.web_engine_editor.is_some();
        let editor_is_edit = self
            .web_engine_editor
            .as_ref()
            .and_then(|e| e.editing_id.as_ref())
            .is_some();

        let toggle_pill = |id: &'static str, on: bool| {
            h_dir()
                .id(id)
                .w(px(34.0))
                .h(px(19.0))
                .p(px(2.0))
                .flex_shrink_0()
                .rounded(px(99.0))
                .items_center()
                .justify_end()
                .when(!on, |el| el.justify_start())
                .cursor_pointer()
                .bg(if on { pal.accent } else { pal.control_track })
                .child(div().size(px(15.0)).rounded(px(99.0)).bg(gpui_kit::white()))
        };

        v_flex()
            .w_full()
            .gap(px(10.0))
            // 1. 总开关与默认引擎状态卡
            .child(
                v_flex()
                    .w_full()
                    .p(px(10.0))
                    .gap(px(8.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("启用浏览器网页搜索与触发关键词")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt(
                                                "当前默认：{{engine}} · 任意时刻 {{shortcut}} 网页直搜，或敲「前缀+空格」（如 {{examples}}）指定引擎",
                                                &[
                                                    ("engine", &def_name),
                                                    ("shortcut", "Shift+Enter"),
                                                    ("examples", "bi / bd / g / gh"),
                                                ],
                                            )),
                                    ),
                            )
                            .child(toggle_pill("prefs-ws-enabled", ws.enabled).on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.settings.web_search.enabled =
                                        !this.settings.web_search.enabled;
                                    if !this.settings.web_search.enabled {
                                        this.active_web_engine_id = None;
                                    }
                                    this.persist_web_search_config(cx);
                                }),
                            )),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("结果列表显示「浏览器网页搜索」快捷直达条")),
                            )
                            .child(
                                toggle_pill("prefs-ws-show-strip", ws.show_in_results).on_click(
                                    cx.listener(|this, _, _, cx| {
                                        this.settings.web_search.show_in_results =
                                            !this.settings.web_search.show_in_results;
                                        this.persist_web_search_config(cx);
                                    }),
                                ),
                            ),
                    ),
            )
            // 2. 操作栏：新增自定义引擎 + 恢复内置默认
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_fmt(
                                "搜索引擎列表 ({{count}} 项)",
                                &[("count", &engines_snap.len().to_string())],
                            )),
                    )
                    .child(
                        h_dir()
                            .flex_wrap()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                t3k_button(
                                    "prefs-ws-add-btn",
                                    if editor_open && !editor_is_edit {
                                        i18n::tr_zh("收起表单")
                                    } else {
                                        i18n::tr_zh("新增搜索引擎")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .px(spx(10.0))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if editor_open && !editor_is_edit {
                                        this.web_engine_editor = None;
                                        cx.notify();
                                    } else {
                                        this.open_web_engine_editor(None, window, cx);
                                    }
                                })),
                            )
                            .child(
                                t3k_button(
                                    "prefs-ws-reset-btn",
                                    i18n::tr_zh("恢复内置"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .text_size(fpx(TYPE_CAPTION))
                                .px(spx(9.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings.web_search = WebSearchConfig::default();
                                    this.web_engine_editor = None;
                                    this.action_notice = Some(i18n::tr_zh_str(
                                        "已恢复 13 款内置搜索引擎（默认 Bing）",
                                    ));
                                    this.persist_web_search_config(cx);
                                })),
                            ),
                    ),
            )
            // 3. 内嵌新建 / 编辑表单
            .when(editor_open, |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .p(px(10.0))
                        .gap(px(8.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.accent_border)
                        .child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.accent_text)
                                .child(if editor_is_edit {
                                    i18n::tr_zh("编辑搜索引擎")
                                } else {
                                    i18n::tr_zh("新增自定义搜索引擎")
                                }),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w(px(150.0))
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::t("common.name")),
                                        )
                                        .child(t3k_input(&self.web_eng_name_input, BTN_H_STANDARD).cleanable(true)),
                                )
                                .child(
                                    v_flex()
                                        .min_w(px(140.0))
                                        .flex_shrink_0()
                                        .gap(px(3.0))
                                        .child(
                                            div()
                                                .w_full()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("触发关键词（可选）")),
                                        )
                                        .child(t3k_input(&self.web_eng_kw_input, BTN_H_STANDARD).cleanable(true)),
                                ),
                        )
                        .child(
                            v_flex()
                                .w_full()
                                .gap(px(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh(
                                            "URL 模板（使用 {query} 或 %s 代表搜索关键词）",
                                        )),
                                )
                                .child(t3k_input(&self.web_eng_url_input, BTN_H_STANDARD).cleanable(true)),
                        )
                        .child(
                            h_dir()
                                .w_full()
                                .flex_wrap()
                                .justify_end()
                                .gap(px(6.0))
                                .child(
                                    t3k_button(
                                        "prefs-ws-ed-cancel",
                                        i18n::t("common.cancel"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .px(spx(10.0))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.web_engine_editor = None;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    t3k_button(
                                        "prefs-ws-ed-save",
                                        i18n::tr_zh("保存引擎"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .px(spx(12.0))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.save_web_engine_from_editor(window, cx);
                                    })),
                                ),
                        ),
                )
            })
            // 4. 全部搜索引擎列表（设默认 / 编辑 / 启停 / 删除）
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .children(engines_snap.into_iter().enumerate().map(|(idx, eng)| {
                        let is_default = eng.id.eq_ignore_ascii_case(&def_id);
                        let dot_col =
                            crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                        let eid_def = eng.id.clone();
                        let ename_disp = i18n::tr_zh_str(&eng.name);
                        let ename_def = ename_disp.clone();
                        let eid_ed = eng.id.clone();
                        let eid_tg = eng.id.clone();
                        let eid_del = eng.id.clone();
                        let ename_del = ename_disp.clone();

                        h_dir()
                            .w_full()
                            .px(px(9.0))
                            .py(px(6.5))
                            .gap(px(8.0))
                            .items_center()
                            .justify_between()
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.border_hairline))
                            .when(!eng.enabled, |r| r.opacity(0.56))
                            .hover(|s| s.bg(pal.wash))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(7.5))
                                    .items_center()
                                    .child(div().size(px(7.0)).flex_shrink_0().rounded(px(99.0)).bg(dot_col))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(1.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .min_w_0()
                                                            .truncate()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(ename_disp.clone()),
                                                    )
                                                    .when(!eng.keyword.is_empty(), |r| {
                                                        r.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.0))
                                                                .py(px(0.5))
                                                                .rounded(px(R_CHIP))
                                                                .bg(pal.control_track)
                                                                .font_family(cached_mono_font_family())
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child(ltr_isolate(&eng.keyword)),
                                                        )
                                                    })
                                                    .when(is_default, |r| {
                                                        r.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.5))
                                                                .py(px(0.5))
                                                                .rounded(px(R_CHIP))
                                                                .bg(pal.accent_soft)
                                                                .border_1()
                                                                .border_color(pal.accent_border)
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(i18n::tr_zh("默认")),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_start_dir()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(ltr_isolate(&eng.url_template)),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(4.5))
                                    .items_center()
                                    .when(!is_default && eng.enabled, |r| {
                                        r.child(
                                            div()
                                                .id(SharedString::from(format!("ws-def-{idx}")))
                                                .h(px(22.0))
                                                .px(px(7.0))
                                                .rounded(px(4.5))
                                                .flex()
                                                .items_center()
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .cursor_pointer()
                                                .hover(|s| {
                                                    s.bg(pal.accent_soft)
                                                        .border_color(pal.accent_border)
                                                })
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.settings.web_search.default_engine_id =
                                                        eid_def.clone();
                                                    this.action_notice = Some(i18n::tr_zh_fmt_str(
                                                        "已将 {{engine}} 设为默认搜索引擎",
                                                        &[("engine", &ename_def)],
                                                    ));
                                                    this.persist_web_search_config(cx);
                                                }))
                                                .child(i18n::tr_zh("设为默认")),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("ws-ed-{idx}")))
                                            .size(px(22.0))
                                            .rounded(px(4.5))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_web_engine_editor(
                                                    Some(eid_ed.clone()),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                lucide_svg("pencil", 12.0)
                                                    .text_color(pal.text_secondary),
                                            ),
                                    )
                                    .when(!eng.builtin, |r| {
                                        r.child(
                                            div()
                                                .id(SharedString::from(format!("ws-del-{idx}")))
                                                .size(px(22.0))
                                                .rounded(px(4.5))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.settings
                                                        .web_search
                                                        .engines
                                                        .retain(|e| e.id != eid_del);
                                                    if this
                                                        .settings
                                                        .web_search
                                                        .default_engine_id
                                                        .eq_ignore_ascii_case(&eid_del)
                                                    {
                                                        if let Some(f) = this
                                                            .settings
                                                            .web_search
                                                            .engines
                                                            .iter()
                                                            .find(|e| e.enabled)
                                                        {
                                                            this.settings
                                                                .web_search
                                                                .default_engine_id = f.id.clone();
                                                        }
                                                    }
                                                    this.action_notice = Some(i18n::tr_zh_fmt_str(
                                                        "已删除自定义搜索引擎：{{engine}}",
                                                        &[("engine", &ename_del)],
                                                    ));
                                                    this.persist_web_search_config(cx);
                                                }))
                                                .child(
                                                    lucide_svg("trash-2", 12.0)
                                                        .text_color(pal.danger),
                                                ),
                                        )
                                    })
                                    .child(
                                        h_dir()
                                            .id(SharedString::from(format!("ws-tg-{idx}")))
                                            .w(px(30.0))
                                            .h(px(17.0))
                                            .p(px(2.0))
                                            .rounded(px(99.0))
                                            .items_center()
                                            .justify_end()
                                            .when(!eng.enabled, |el| el.justify_start())
                                            .cursor_pointer()
                                            .bg(if eng.enabled {
                                                pal.accent
                                            } else {
                                                pal.control_track
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let enabled_cnt = this
                                                    .settings
                                                    .web_search
                                                    .engines
                                                    .iter()
                                                    .filter(|e| e.enabled)
                                                    .count();
                                                if let Some(target) = this
                                                    .settings
                                                    .web_search
                                                    .engines
                                                    .iter_mut()
                                                    .find(|e| e.id == eid_tg)
                                                {
                                                    if target.enabled && enabled_cnt <= 1 {
                                                        this.action_notice = Some(
                                                            i18n::tr_zh_str("至少需保留 1 个已启用的搜索引擎"),
                                                        );
                                                        cx.notify();
                                                        return;
                                                    }
                                                    target.enabled = !target.enabled;
                                                }
                                                if !this
                                                    .settings
                                                    .web_search
                                                    .engines
                                                    .iter()
                                                    .any(|e| {
                                                        e.enabled
                                                            && e.id.eq_ignore_ascii_case(
                                                                &this
                                                                    .settings
                                                                    .web_search
                                                                    .default_engine_id,
                                                            )
                                                    })
                                                {
                                                    if let Some(f) = this
                                                        .settings
                                                        .web_search
                                                        .engines
                                                        .iter()
                                                        .find(|e| e.enabled)
                                                    {
                                                        this.settings
                                                            .web_search
                                                            .default_engine_id = f.id.clone();
                                                    }
                                                }
                                                this.persist_web_search_config(cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(13.0))
                                                    .rounded(px(99.0))
                                                    .bg(gpui_kit::white()),
                                            ),
                                    ),
                            )
                    })),
            )
    }

    /// 渲染点击搜索框末端网页搜索下拉按钮时弹出的引擎速选浮卡（支持 RTL 自动锚定左侧）
    pub(super) fn render_web_quick_picker_overlay(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let q = self.query.trim().to_string();
        let enabled = self.settings.web_search.enabled_engines();
        let def_id = self.settings.web_search.default_engine_id.clone();
        let rtl = is_rtl();

        div()
            .id("search-web-picker-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.web_quick_picker_open = false;
                    this.query_input.update(cx, |st, cx| st.focus(window, cx));
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-web-picker-card")
                    .absolute()
                    .when(!rtl, |d| d.right(px(18.0)))
                    .when(rtl, |d| d.left(px(18.0)))
                    .top(px(86.0))
                    .w(px(264.0))
                    .max_h(px(380.0))
                    .p(px(6.0))
                    .gap(px(2.0))
                    .rounded(px(R_CARD))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(crate::ui_primitives::floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .px(px(8.0))
                            .py(px(5.0))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .child(
                                truncated_text_with_tooltip(
                                    "web-picker-hdr-title",
                                    i18n::tr_zh_str("选择浏览器搜索引擎"),
                                    crate::typography::TYPE_CAPTION,
                                    FontWeight::SEMIBOLD,
                                    pal.text_muted,
                                )
                                .flex_1()
                                .text_start_dir(),
                            )
                            .child(
                                div()
                                    .id("web-picker-cfg-link")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .hover(|s| s.underline())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.web_quick_picker_open = false;
                                        this.prefs_active_tab = "web";
                                        this.prefs_drawer_open = true;
                                        cx.notify();
                                    }))
                                    .child(i18n::tr_zh("配置…")),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .id("search-web-picker-list")
                            .w_full()
                            .max_h(px(320.0))
                            .gap(px(2.0))
                            .overflow_y_scrollbar()
                            .children(enabled.into_iter().enumerate().map(|(i, eng)| {
                        let eid = eng.id.clone();
                        let q_go = q.clone();
                        let is_def = eng.id.eq_ignore_ascii_case(&def_id);
                        let dot_c =
                            crate::theme_bridge::calibrated_rgb(engine_brand_hex(&eng.id));
                        h_dir()
                            .id(SharedString::from(format!("web-pick-row-{i}")))
                            .flex_shrink_0()
                            .h(px(28.0))
                            .px(px(8.0))
                            .gap(px(7.0))
                            .items_center()
                            .justify_between()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.web_quick_picker_open = false;
                                if q_go.is_empty() {
                                    this.active_web_engine_id = Some(eid.clone());
                                    this.query_input
                                        .update(cx, |st, cx| st.focus(window, cx));
                                    cx.notify();
                                } else {
                                    this.open_web_search_with_engine(
                                        Some(&eid),
                                        &q_go,
                                        window,
                                        cx,
                                    );
                                }
                            }))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(div().size(px(6.5)).flex_shrink_0().rounded(px(99.0)).bg(dot_c))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if is_def {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh(&eng.name)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .flex_shrink_0()
                                    .gap(px(4.0))
                                    .items_center()
                                    .when(is_def, |r| {
                                        r.child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.accent_text)
                                                .child(i18n::tr_zh("默认")),
                                        )
                                    })
                                    .when(!eng.keyword.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .child(ltr_isolate(&eng.keyword)),
                                        )
                                    }),
                            )
                    })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_web_search_uses_bing_and_builds_rfc3986_encoded_urls() {
        let cfg = WebSearchConfig::default();
        assert!(cfg.enabled);
        assert_eq!(cfg.default_engine_id, "bing");
        assert_eq!(cfg.default_engine().unwrap().name, "Bing");
        assert!(cfg.engines.len() >= 13);

        let url = build_web_search_url(
            "https://www.bing.com/search?q={query}",
            "C++ 环境变量 & test#1",
        )
        .unwrap();
        assert!(url.starts_with("https://www.bing.com/search?q="));
        assert!(url.contains("C%2B%2B"));
        assert!(url.contains("%26"));
        assert!(url.contains("%23"));
        assert!(!url.contains(' '));

        // 兼容 %s 占位符，并拒绝非 http(s) 协议防注入
        let pct_s = build_web_search_url("https://example.com/?s=%s", "rust").unwrap();
        assert_eq!(pct_s, "https://example.com/?s=rust");
        assert!(build_web_search_url("javascript:alert({query})", "x").is_none());
        assert!(build_web_search_url("file:///C:/{query}", "x").is_none());
        assert!(build_web_search_url("https://example.com/no-placeholder", "x").is_none());
    }

    #[test]
    fn web_engine_prefix_trigger_matches_space_and_colon_without_false_positives() {
        let cfg = WebSearchConfig::default();
        let (eng, rest) = detect_web_engine_trigger("g rust gpui", &cfg).unwrap();
        assert_eq!(eng.id, "google");
        assert_eq!(rest, "rust gpui");

        let (eng2, rest2) = detect_web_engine_trigger("bi ", &cfg).unwrap();
        assert_eq!(eng2.id, "bing");
        assert_eq!(rest2, "");

        let (eng3, rest3) = detect_web_engine_trigger("bd:天气", &cfg).unwrap();
        assert_eq!(eng3.id, "baidu");
        assert_eq!(rest3, "天气");

        // 普通英文词与 Everything 保留前缀绝不误触
        assert!(detect_web_engine_trigger("google", &cfg).is_none());
        assert!(detect_web_engine_trigger("git status", &cfg).is_none());
        assert!(detect_web_engine_trigger("app:wechat", &cfg).is_none());
        assert!(detect_web_engine_trigger("C:\\Users", &cfg).is_none());
    }

    #[test]
    fn result_type_order_normalization_and_web_priority_guard() {
        let def = default_result_type_order();
        assert_eq!(
            def,
            vec!["app", "command", "shortcut", "folder", "file", "bookmark", "web"]
        );
        assert!(!is_web_prioritized_before_files(&def));

        let custom = normalize_result_type_order(&[
            "web".into(),
            "file".into(),
            "invalid".into(),
            "file".into(),
        ]);
        assert_eq!(custom.len(), 7);
        assert_eq!(custom[0], "web");
        assert_eq!(custom[1], "file");
        assert!(custom.iter().any(|x| x == "shortcut"));
        assert!(is_web_prioritized_before_files(&custom));

        // 向下兼容旧版 6 类持久化配置：自动补齐新增第 7 类 "shortcut"
        let legacy_6: Vec<String> = ["app", "command", "folder", "file", "bookmark", "web"]
            .into_iter()
            .map(String::from)
            .collect();
        let migrated = normalize_result_type_order(&legacy_6);
        assert_eq!(migrated.len(), 7);
        assert_eq!(migrated[6], "shortcut");
    }

    #[test]
    fn result_type_drag_reorder_computes_slots_and_moves_cleanly() {
        let base = default_result_type_order();
        assert_eq!(reorder_result_type_slice(&base, 2, 2), None);
        assert_eq!(reorder_result_type_slice(&base, 2, 3), None);
        assert_eq!(
            reorder_result_type_slice(&base, 6, 0),
            Some(vec![
                "web".into(),
                "app".into(),
                "command".into(),
                "shortcut".into(),
                "folder".into(),
                "file".into(),
                "bookmark".into(),
            ])
        );
        assert_eq!(
            reorder_result_type_slice(&base, 0, 7),
            Some(vec![
                "command".into(),
                "shortcut".into(),
                "folder".into(),
                "file".into(),
                "bookmark".into(),
                "web".into(),
                "app".into(),
            ])
        );
        let slot_down =
            compute_result_order_drop_index(0, 7, 100.0, 100.0 + RESULT_ORDER_ROW_H * 2.0);
        assert_eq!(slot_down, 3);
        let slot_up =
            compute_result_order_drop_index(6, 7, 300.0, 300.0 - RESULT_ORDER_ROW_H * 7.0);
        assert_eq!(slot_up, 0);
    }

    #[test]
    fn result_order_presets_align_one_to_one_with_settings_schema() {
        assert_eq!(RESULT_ORDER_PRESETS.len(), 3);
        assert_eq!(ranking_profile_for_preset("launcher"), "balanced_frecency");
        assert_eq!(ranking_profile_for_preset("files"), "files_first");
        assert_eq!(ranking_profile_for_preset("knowledge"), "launcher_first");

        assert_eq!(
            active_result_order_preset(&default_result_type_order()),
            Some("launcher")
        );
        let files_ord: Vec<String> = [
            "folder", "file", "shortcut", "app", "command", "bookmark", "web",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(active_result_order_preset(&files_ord), Some("files"));
        let know_ord: Vec<String> = [
            "app", "command", "shortcut", "bookmark", "file", "folder", "web",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(active_result_order_preset(&know_ord), Some("knowledge"));

        let custom_ord: Vec<String> = [
            "web", "file", "folder", "shortcut", "app", "command", "bookmark",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(active_result_order_preset(&custom_ord), None);

        // 与 settings_model 的 SEARCH_RANKING_CHOICES 1:1 对齐校验
        let srch_rank = tools3000_settings_model::find_setting_by_id("srch-ranking")
            .expect("srch-ranking must exist");
        assert_eq!(srch_rank.choices.len(), RESULT_ORDER_PRESETS.len());
        for (choice, preset) in srch_rank.choices.iter().zip(RESULT_ORDER_PRESETS.iter()) {
            assert_eq!(choice.value, preset.ranking_profile);
            assert_eq!(choice.fallback_zh, preset.label_zh);
            assert_eq!(choice.fallback_en, preset.label_en);
        }
    }

    #[test]
    fn web_search_and_disabled_result_types_stay_bidirectionally_synchronized() {
        let mut cfg = WebSearchConfig::default();
        let mut disabled: Vec<String> = Vec::new();

        // 关闭网页搜索总开关 -> 自动写入 disabled_result_types["web"]
        cfg.enabled = false;
        sync_web_disabled_from_web_search(&cfg, &mut disabled);
        assert!(disabled.iter().any(|x| x == "web"));

        // 仅重新打开总开关（show_in_results 仍为 true）-> 自动移除 "web"
        cfg.enabled = true;
        sync_web_disabled_from_web_search(&cfg, &mut disabled);
        assert!(!disabled.iter().any(|x| x == "web"));

        // 关闭列表直达条 -> 写入 "web"
        cfg.show_in_results = false;
        sync_web_disabled_from_web_search(&cfg, &mut disabled);
        assert!(disabled.iter().any(|x| x == "web"));

        // 反向：在「视图与排序」重新打开 "web" -> 同时激活 enabled 与 show_in_results
        cfg.enabled = false;
        cfg.show_in_results = false;
        sync_web_search_from_result_type_toggle("web", true, &mut cfg);
        assert!(cfg.enabled);
        assert!(cfg.show_in_results);

        // 反向：在「视图与排序」关闭 "web" -> 关闭列表直达条（保留显式引擎触发能力）
        sync_web_search_from_result_type_toggle("web", false, &mut cfg);
        assert!(cfg.enabled);
        assert!(!cfg.show_in_results);
    }

    #[test]
    fn result_order_drag_state_machine_covers_deadzone_activation_and_drop_lifecycle() {
        let base = default_result_type_order();
        let len = base.len();

        // 1. 死区内微动 (< 4px)：不激活、不重绘、松手不改序
        let mut click_only = ResultOrderDrag::start("folder".into(), 2, 180.0, 200.0);
        assert!(!click_only.active);
        assert_eq!(click_only.drop_idx, 2);
        assert!(!click_only.update_pointer(182.0, 203.9, len));
        assert!(!click_only.active);
        assert_eq!(click_only.finish(&base), None);

        // 2. 完整拖拽生命周期：active=false -> move >= 4px 激活 -> 拖至顶部 -> drop 重排
        let mut drag_up = ResultOrderDrag::start("web".into(), 6, 160.0, 300.0);
        assert!(!drag_up.active);
        // 死区边界内 (< 4px) 保持未激活
        assert!(!drag_up.update_pointer(160.0, 296.5, len));
        assert!(!drag_up.active);
        // 恰好跨越 4px 阈值 -> 立即激活
        assert!(drag_up.update_pointer(160.0, 296.0, len));
        assert!(drag_up.active);
        // 相同坐标重复事件（双保险冒泡幂等去重）-> 返回 false 不做多余重绘
        assert!(!drag_up.update_pointer(160.0, 296.0, len));
        // 向上拖动至第 0 行中线（插在第 0 行下方 -> drop_idx = 1），继续越过中线至顶部（drop_idx = 0）
        assert!(drag_up.update_pointer(162.0, 300.0 - RESULT_ORDER_ROW_H * 6.0, len));
        assert_eq!(drag_up.drop_idx, 1);
        assert!(drag_up.update_pointer(162.0, 300.0 - RESULT_ORDER_ROW_H * 6.5, len));
        assert_eq!(drag_up.drop_idx, 0);
        let reordered_up = drag_up.finish(&base).expect("must reorder web to top");
        assert_eq!(
            reordered_up,
            vec!["web", "app", "command", "shortcut", "folder", "file", "bookmark"]
        );

        // 3. 向下拖拽完整生命周期：第 0 行 ("app") 拖至最底槽位 (drop_idx = 7)
        let mut drag_down = ResultOrderDrag::start("app".into(), 0, 140.0, 120.0);
        assert!(drag_down.update_pointer(140.0, 124.0, len));
        assert!(drag_down.active);
        assert!(drag_down.update_pointer(140.0, 120.0 + RESULT_ORDER_ROW_H * 7.0, len));
        assert_eq!(drag_down.drop_idx, len);
        let reordered_down = drag_down.finish(&base).expect("must reorder app to bottom");
        assert_eq!(
            reordered_down,
            vec!["command", "shortcut", "folder", "file", "bookmark", "web", "app"]
        );

        // 4. 激活后拖回原位松手 -> 槽位落在原项相邻边 (src_idx 或 src_idx + 1)，finish 返回 None 不触发冗余持久化
        let mut drag_back = ResultOrderDrag::start("file".into(), 4, 150.0, 220.0);
        assert!(drag_back.update_pointer(150.0, 220.0 + RESULT_ORDER_ROW_H * 2.0, len));
        assert!(drag_back.active);
        assert!(drag_back.update_pointer(150.0, 220.0, len));
        assert_eq!(drag_back.drop_idx, 5);
        assert_eq!(drag_back.finish(&base), None);
    }
}
