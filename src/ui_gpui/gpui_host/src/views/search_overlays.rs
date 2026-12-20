// ─────────────────────────────────────────────────────────────────────────────
// search_overlays.rs — 搜索分类栏拖拽重排、固定常用搜索弹窗、全文暂停续扫条与全量视图偏好抽屉
//
// 1:1 对齐旧版 WebView2 全部 P0/P1 能力（0 Emoji、高内聚、物理双轴安全）：
//   1. 分类栏（左侧锁定「全部」+ 右侧 11 个可自由拖拽排序分类含「系统」）：
//      - 5px 防误触死区、浮空胶囊幽灵、插入亮线、磁吸首位、右键恢复默认顺序、单行受控横滚与溢出箭头；
//      - 右侧同步呈现排序复位胶囊（`排序: <列> ↑/↓ ×`）、绿点命中统计与一键「导出 CSV (N)」按钮；
//   2. 固定常用搜索浮卡 + 新建/编辑弹窗（含 `search.browseFolder` 原生目录选择、上下排序、24 条上限）；
//   3. 非阻断全文深扫暂停/继续横幅 + 右键排除目录一键撤销 (Undo) 提示条；
//   4. 完整视图与索引偏好抽屉（模式/密度/窗口预设与重置位置/驱动器与快照卡片/排除目录管理/全文格式定制）。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::Ordering as AtomicOrdering;
use std::time::Instant;

use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, Context, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, ScrollDelta,
    ScrollEvent, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_settings_model::SEARCH_CONTENT_FORMAT_CATEGORIES;

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, floating_shadows, inset_grouped_card, inset_switch_row, neutral_checkbox_tile,
    segmented_item, segmented_track, R_CARD, R_CONTROL, R_OVERLAY,
};

use super::search_table::{format_bytes_compact, SearchColumn, TableColId};
use super::{
    format_thousands_u64, AsyncUiUpdate, CategorySpec, PinnedSearchItem, SearchAppView,
    SEARCH_CATEGORIES,
};

const CAT_DRAG_THRESHOLD_PX: f32 = 5.0;
pub const PINNED_SEARCHES_MAX_ITEMS: usize = 24;
pub const EXCLUDED_PATHS_MAX_ITEMS: usize = 48;

#[derive(Debug, Clone)]
pub struct CategoryReorderDrag {
    pub cat_id: &'static str,
    pub cat_label: &'static str,
    pub cat_icon: &'static str,
    pub from_movable_idx: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub current_x: f32,
    pub current_y: f32,
    pub active: bool,
    pub target_movable_slot: usize,
    pub track_origin_x: f32,
    pub track_origin_y: f32,
    pub track_width: f32,
    pub scroll_x: f32,
    pub movable_edges: Vec<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct CategoryContextMenu {
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct PinnedEditorModalState {
    pub editing_id: Option<String>,
    pub category: &'static str,
    pub search_mode: &'static str,
}

#[derive(Debug, Clone)]
pub struct ContentScanPausedState {
    pub scanned: u64,
    pub total: u64,
    pub reason: String,
    pub next_cursor: usize,
    pub plan_id: u64,
}

/// 5-Tab 浮动搜索设置面板页签定义（SSOT）
pub const PREFS_POPOVER_TABS: &[(&str, &str, &str)] = &[
    ("view", "view", "sliders-horizontal"),
    ("web", "web", "globe"),
    ("index", "index", "hard-drive"),
    ("bookmarks", "bookmarks", "bookmark"),
    ("formats", "formats", "file-text"),
];

fn prefs_popover_tab_label(tid: &str) -> SharedString {
    match tid {
        "view" => i18n::tr_zh("视图与排序"),
        "web" => i18n::tr_zh("网页搜索"),
        "index" => i18n::tr_zh("索引与排除"),
        "bookmarks" => i18n::tr_zh("书签来源"),
        "formats" => i18n::tr_zh("全文格式"),
        _ => i18n::tr_zh(tid),
    }
}

pub(super) fn localized_category_label(cat_id: &str, fallback_zh: &str) -> SharedString {
    match cat_id {
        "all" => i18n::t("search.catAll"),
        "app" => i18n::t("search.catApps"),
        "bookmark" => i18n::t("search.catBookmarks"),
        "system" => i18n::tr_zh("系统"),
        "shortcut" => i18n::tr_zh("快捷方式"),
        "content" => i18n::t("search.catContent"),
        "folder" => i18n::t("search.catFolders"),
        "doc" => i18n::t("search.catDocs"),
        "image" => i18n::t("search.catImages"),
        "code" => i18n::t("search.catCode"),
        "video" => i18n::t("search.catVideos"),
        "audio" => i18n::t("search.catAudio"),
        "archive" => i18n::t("search.catArchives"),
        _ => i18n::tr_zh(fallback_zh),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxCompletionItem {
    pub insert_text: String,
    pub display_token: String,
    pub desc: SharedString,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxCompletionState {
    pub header: SharedString,
    pub token_start_byte: usize,
    pub items: Vec<SyntaxCompletionItem>,
}

/// 纯函数：根据当前搜索框尾部令牌动态推演智能语法补全候选（零硬编码死板下拉，对齐 Everything + Raycast 交互）
pub fn compute_syntax_completions(raw_query: &str) -> Option<SyntaxCompletionState> {
    if raw_query.is_empty() || raw_query.ends_with(char::is_whitespace) {
        return None;
    }
    let token_start_byte = raw_query
        .rfind(char::is_whitespace)
        .map(|i| i + raw_query[i..].chars().next().map_or(1, char::len_utf8))
        .unwrap_or(0);
    let token = &raw_query[token_start_byte..];
    if token.is_empty() {
        return None;
    }

    // 规范化全角冒号 `：` -> `:`（仅检查逻辑，保留前缀原样便于平滑替换）
    let norm = token.replace('\u{FF1A}', ":");
    let colon_pos = norm.find(':')?;
    let raw_op = &norm[..colon_pos];
    let op_lower = raw_op.trim_start_matches('!').to_ascii_lowercase();
    let val_partial = &norm[colon_pos + 1..];
    let val_lower = val_partial.to_ascii_lowercase();
    let neg_prefix = if raw_op.starts_with('!') { "!" } else { "" };

    // 1. 裸 `:` 弹出高频算子速选菜单
    if op_lower.is_empty() && val_lower.is_empty() {
        let ops: &[(&str, SharedString)] = &[
            ("dm:", i18n::tr_zh("修改日期 (today/lastweek/past7days)")),
            ("dc:", i18n::tr_zh("创建日期 (today/thismonth/2026)")),
            ("size:", i18n::tr_zh("文件体积 (>10mb/large/gigantic)")),
            ("ext:", i18n::tr_zh("扩展名过滤 (pdf;docx;xlsx)")),
            ("lnk:", i18n::tr_zh("快捷方式 (.lnk / .url)")),
            ("content:", i18n::tr_zh("穿透正文内容检索")),
            ("path:", i18n::tr_zh("完整路径匹配")),
            ("depth:", i18n::tr_zh("目录层级 (<=3 / >=5)")),
            ("empty:", i18n::tr_zh("空文件或空文件夹")),
            ("wfn:", i18n::tr_zh("精确完整文件名")),
            ("ww:", i18n::tr_zh("完整单词匹配")),
        ];
        return Some(SyntaxCompletionState {
            header: i18n::tr_zh("快捷筛选算子 · Tab 填入"),
            token_start_byte,
            items: ops
                .iter()
                .map(|(op, desc)| SyntaxCompletionItem {
                    insert_text: format!("{neg_prefix}{op}"),
                    display_token: format!("{neg_prefix}{op}"),
                    desc: desc.clone(),
                })
                .collect(),
        });
    }

    let make_state = |header: SharedString,
                      canonical_op: &str,
                      candidates: &[(&str, SharedString)],
                      append_space: bool|
     -> Option<SyntaxCompletionState> {
        let filtered: Vec<SyntaxCompletionItem> = candidates
            .iter()
            .filter(|(cand, _)| {
                let c_low = cand.to_ascii_lowercase();
                val_lower.is_empty()
                    || (c_low.starts_with(&val_lower) && c_low != val_lower)
                    || (val_lower.len() >= 2 && c_low.contains(&val_lower) && c_low != val_lower)
            })
            .take(8)
            .map(|(cand, desc)| {
                let trailing = if append_space && !cand.ends_with('-') && !cand.ends_with('>') && !cand.ends_with('<') {
                    " "
                } else {
                    ""
                };
                SyntaxCompletionItem {
                    insert_text: format!("{neg_prefix}{canonical_op}:{cand}{trailing}"),
                    display_token: format!("{canonical_op}:{cand}"),
                    desc: desc.clone(),
                }
            })
            .collect();
        if filtered.is_empty() {
            None
        } else {
            Some(SyntaxCompletionState {
                header,
                token_start_byte,
                items: filtered,
            })
        }
    };

    match op_lower.as_str() {
        "dm" | "date" | "modified" | "datemodified" | "日期" | "修改日期" => {
            let canonical = if matches!(op_lower.as_str(), "日期" | "修改日期") {
                raw_op.trim_start_matches('!')
            } else {
                "dm"
            };
            make_state(
                i18n::tr_zh("修改日期快速预设 · Tab 填入"),
                canonical,
                &[
                    ("today", i18n::tr_zh("今天")),
                    ("yesterday", i18n::tr_zh("昨天")),
                    ("thisweek", i18n::tr_zh("本周")),
                    ("lastweek", i18n::tr_zh("上周")),
                    ("past7days", i18n::tr_zh("近 7 天")),
                    ("thismonth", i18n::tr_zh("本月")),
                    ("lastmonth", i18n::tr_zh("上月")),
                    ("past30days", i18n::tr_zh("近 30 天")),
                    ("thisyear", i18n::tr_zh("今年")),
                    ("lastyear", i18n::tr_zh("去年")),
                ],
                true,
            )
        }
        "dc" | "created" | "datecreated" | "创建日期" => {
            let canonical = if op_lower == "创建日期" { "创建日期" } else { "dc" };
            make_state(
                i18n::tr_zh("创建日期快速预设 · Tab 填入"),
                canonical,
                &[
                    ("today", i18n::tr_zh("今天创建")),
                    ("yesterday", i18n::tr_zh("昨天创建")),
                    ("thisweek", i18n::tr_zh("本周创建")),
                    ("lastweek", i18n::tr_zh("上周创建")),
                    ("past7days", i18n::tr_zh("近 7 天")),
                    ("thismonth", i18n::tr_zh("本月创建")),
                    ("lastmonth", i18n::tr_zh("上月创建")),
                    ("thisyear", i18n::tr_zh("今年创建")),
                ],
                true,
            )
        }
        "size" | "大小" => {
            let canonical = if op_lower == "大小" { "大小" } else { "size" };
            make_state(
                i18n::tr_zh("体积筛选预设 · Tab 填入"),
                canonical,
                &[
                    (">100mb", i18n::tr_zh("超大 >100MB")),
                    (">10mb", i18n::tr_zh("大文件 >10MB")),
                    (">1mb", i18n::ltr_isolate(">1MB")),
                    ("<100kb", i18n::tr_zh("小文件 <100KB")),
                    ("1mb..50mb", i18n::tr_zh("1~50MB 区间")),
                    ("gigantic", i18n::tr_zh("特大 >128MB")),
                    ("huge", i18n::tr_zh("极大 16~128MB")),
                    ("large", i18n::tr_zh("大 1~16MB")),
                    ("medium", i18n::tr_zh("中 100KB~1MB")),
                    ("empty", i18n::tr_zh("0 字节空文件")),
                ],
                true,
            )
        }
        "ext" | "extension" | "后缀" => {
            let canonical = if op_lower == "后缀" { "后缀" } else { "ext" };
            make_state(
                i18n::tr_zh("常用扩展名组合 · Tab 填入"),
                canonical,
                &[
                    ("pdf", i18n::tr_zh("PDF 文档")),
                    ("docx;doc;wps", SharedString::from("Word / WPS")),
                    ("xlsx;xls;csv", i18n::tr_zh("Excel / 表格")),
                    ("pptx;ppt", i18n::tr_zh("PPT 演示")),
                    ("png;jpg;webp", i18n::tr_zh("常用图片")),
                    ("rs;cpp;ts;py", i18n::tr_zh("源代码")),
                    ("zip;7z;rar", i18n::tr_zh("压缩包")),
                    ("mp4;mkv;mov", i18n::tr_zh("视频文件")),
                ],
                true,
            )
        }
        "depth" | "parents" => make_state(
            i18n::tr_zh("目录层级深度 · Tab 填入"),
            raw_op.trim_start_matches('!'),
            &[
                ("<=2", i18n::tr_zh("根目录 2 层内")),
                ("<=3", i18n::tr_zh("浅层 <=3 层")),
                ("=1", i18n::tr_zh("磁盘根目录直属")),
                (">=5", i18n::tr_zh("深层目录 >=5 层")),
                ("2..4", i18n::tr_zh("第 2~4 层")),
            ],
            true,
        ),
        "len" => make_state(
            i18n::tr_zh("文件名字符长度 · Tab 填入"),
            "len",
            &[
                (">30", i18n::tr_zh("超长文件名 >30")),
                (">16", i18n::tr_zh("较长文件名 >16")),
                ("<=8", i18n::tr_zh("短文件名 <=8")),
                ("4..12", i18n::tr_zh("4~12 字符区间")),
            ],
            true,
        ),
        _ => None,
    }
}

/// 纯函数：将选中的补全项无缝替换当前查询尾部令牌
pub fn apply_syntax_completion_to_query(
    raw_query: &str,
    state: &SyntaxCompletionState,
    item: &SyntaxCompletionItem,
) -> String {
    let prefix = if state.token_start_byte <= raw_query.len() {
        &raw_query[..state.token_start_byte]
    } else {
        raw_query
    };
    format!("{prefix}{}", item.insert_text)
}

/// 纯函数：解析 `search.browseExcludeDirectory` / `search.browseFolder` 的宿主回包
/// 兼容 C++ `MessageBridge` 返回的裸 JSON 字符串，以及历史 `{"path": ...}` / `{"folder": ...}` 对象形态
pub(super) fn parse_browsed_folder_path(v: &Value) -> Option<String> {
    let raw = v
        .as_str()
        .or_else(|| v.get("path").and_then(Value::as_str))
        .or_else(|| v.get("folder").and_then(Value::as_str))
        .unwrap_or("")
        .trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

/// 纯函数：重排可移动分类序列（锁定 `"all"` 在第 0 位，其余自由排布）
pub fn reorder_category_order_list(
    ordered_ids: &[String],
    moving_id: &str,
    target_movable_slot: usize,
) -> Option<Vec<String>> {
    if moving_id == "all" {
        return None;
    }
    let mut movable: Vec<String> = ordered_ids
        .iter()
        .filter(|id| id.as_str() != "all")
        .cloned()
        .collect();
    let from_idx = movable.iter().position(|id| id == moving_id)?;
    let clamped_slot = target_movable_slot.min(movable.len());
    if clamped_slot == from_idx || clamped_slot == from_idx + 1 {
        return None;
    }
    let item = movable.remove(from_idx);
    let insert_idx = if clamped_slot > from_idx {
        clamped_slot - 1
    } else {
        clamped_slot
    };
    movable.insert(insert_idx, item);
    let mut out = Vec::with_capacity(movable.len() + 1);
    out.push("all".to_string());
    out.extend(movable);
    Some(out)
}

pub fn estimate_category_pill_width(label: &str) -> f32 {
    // 图标 13 + 间距 5 + 左右内边距 18 + 多语言字符宽度自适应估算（CJK 12.5px / 拉丁·阿文·西里尔 7.5~8px）
    let text_w: f32 = label
        .chars()
        .map(|c| {
            if c.is_ascii() || ('\u{0600}'..='\u{06FF}').contains(&c) {
                7.5
            } else if ('\u{0400}'..='\u{052F}').contains(&c) {
                8.0
            } else {
                12.5
            }
        })
        .sum();
    36.0 + text_w
}

pub fn format_compact_count_zh(n: u64) -> String {
    if i18n::locale_code().starts_with("zh") {
        if n >= 100_000 {
            format!("{:.1}万", (n as f64) / 10_000.0)
        } else {
            format_thousands_u64(n)
        }
    } else if n >= 1_000_000 {
        format!("{:.1}M", (n as f64) / 1_000_000.0)
    } else if n >= 100_000 {
        format!("{:.0}K", (n as f64) / 1_000.0)
    } else {
        format_thousands_u64(n)
    }
}

impl SearchAppView {
    // ── 1. 分类栏纯指针拖拽重排状态机 ────────────────────────────────────────

    pub(super) fn begin_category_drag_candidate(
        &mut self,
        spec: CategorySpec,
        start_x: f32,
        start_y: f32,
        track_width: f32,
        cx: &mut Context<Self>,
    ) {
        if spec.id == "all" {
            return;
        }
        let ordered = self.ordered_categories();
        let movable: Vec<CategorySpec> = ordered.into_iter().filter(|c| c.id != "all").collect();
        let Some(from_idx) = movable.iter().position(|c| c.id == spec.id) else {
            return;
        };

        // 估算所有可移动分类在轨道坐标系内的边界前缀和（按当前语言实际译文宽度估算）
        let pinned_label = localized_category_label("all", "全部");
        let pinned_w = estimate_category_pill_width(pinned_label.as_ref()) + 11.0;
        let mut edges = Vec::with_capacity(movable.len() + 1);
        let mut acc = pinned_w;
        edges.push(acc);
        for c in &movable {
            let lbl = localized_category_label(c.id, c.label);
            acc += estimate_category_pill_width(lbl.as_ref()) + 3.0;
            edges.push(acc);
        }

        let track_origin_x = f32::from_bits(self.measured_cat_x.load(AtomicOrdering::Relaxed));
        let track_origin_y = f32::from_bits(self.measured_cat_y.load(AtomicOrdering::Relaxed));
        self.cat_context_menu = None;
        self.column_menu = None;
        self.context_menu = None;
        self.cat_reorder_drag = Some(CategoryReorderDrag {
            cat_id: spec.id,
            cat_label: spec.label,
            cat_icon: spec.icon,
            from_movable_idx: from_idx,
            start_x,
            start_y,
            current_x: start_x,
            current_y: start_y,
            active: false,
            target_movable_slot: from_idx,
            track_origin_x: if track_origin_x.is_finite() { track_origin_x } else { 14.0 },
            track_origin_y: if track_origin_y.is_finite() && track_origin_y > 0.0 {
                track_origin_y
            } else {
                86.0
            },
            track_width: track_width.max(160.0),
            scroll_x: self.cat_scroll_x,
            movable_edges: edges,
        });
        cx.notify();
    }

    pub(super) fn handle_category_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.cat_reorder_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            if let Some(drag) = self.cat_reorder_drag.take() {
                if drag.active {
                    self.commit_category_reorder_drop(&drag);
                }
                cx.notify();
            }
            return;
        }
        let Some(ref mut drag) = self.cat_reorder_drag else {
            return;
        };
        let cur_x: f32 = ev.position.x.into();
        let cur_y: f32 = ev.position.y.into();
        let dx = cur_x - drag.start_x;
        let dy = cur_y - drag.start_y;
        if !drag.active && (dx.abs() >= CAT_DRAG_THRESHOLD_PX || dy.abs() >= 12.0) {
            drag.active = true;
        }
        if drag.active {
            drag.current_x = cur_x;
            drag.current_y = cur_y;
            let content_x = if is_rtl() {
                (drag.track_origin_x + drag.track_width) - cur_x + drag.scroll_x
            } else {
                cur_x - drag.track_origin_x + drag.scroll_x
            };
            // 拖至起始固定区（「全部」）上方时智能磁吸到可移动首位 (slot 0)
            drag.target_movable_slot =
                super::search_table::compute_reorder_target_slot(content_x, &drag.movable_edges);
            cx.notify();
        }
    }

    fn commit_category_reorder_drop(&mut self, drag: &CategoryReorderDrag) {
        let cur_ids: Vec<String> = self
            .ordered_categories()
            .into_iter()
            .map(|c| c.id.to_string())
            .collect();
        if let Some(next_order) =
            reorder_category_order_list(&cur_ids, drag.cat_id, drag.target_movable_slot)
        {
            self.settings.category_order = next_order.clone();
            self.save_settings_patch(json!({
                "uiPreferences": { "categoryOrder": next_order }
            }));
            let cat_disp = localized_category_label(drag.cat_id, drag.cat_label);
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已调整分类顺序：「{{name}}」",
                &[("name", cat_disp.as_ref())],
            ));
        }
    }

    pub(super) fn finish_category_drag(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.cat_reorder_drag.take() else {
            return;
        };
        if !drag.active {
            // 移动距离 < 5px -> 精准切换分类
            self.set_category(drag.cat_id, window, cx);
            return;
        }
        self.commit_category_reorder_drop(&drag);
        cx.notify();
    }

    pub(super) fn cancel_category_drag(&mut self, cx: &mut Context<Self>) {
        if self.cat_reorder_drag.take().is_some() {
            cx.notify();
        }
    }

    pub(super) fn reset_category_order(&mut self, cx: &mut Context<Self>) {
        let default_order: Vec<String> = SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect();
        self.settings.category_order = default_order.clone();
        self.cat_context_menu = None;
        self.save_settings_patch(json!({
            "uiPreferences": { "categoryOrder": default_order }
        }));
        self.action_notice = Some(i18n::t_or_str(
            "search.toastCategoryOrderReset",
            "已恢复默认分类顺序",
            "Default category order restored",
        ));
        cx.notify();
    }

    pub(super) fn render_category_reorder_scrim(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let vp_w: f32 = window.viewport_size().width.into();
        let ghost = self.cat_reorder_drag.as_ref().filter(|d| d.active).map(|d| {
            let disp_label = localized_category_label(d.cat_id, d.cat_label);
            let pill_w = estimate_category_pill_width(disp_label.as_ref()).max(74.0);
            let left_x = (d.current_x - pill_w * 0.5).clamp(8.0, (vp_w - pill_w - 8.0).max(8.0));
            let top_y = (d.track_origin_y - 2.0).max(40.0);
            h_dir()
                .absolute()
                .left(px(left_x))
                .top(px(top_y))
                .h(px(28.0))
                .px(px(10.0))
                .gap(px(5.0))
                .items_center()
                .rounded(px(7.0))
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.accent_border)
                .shadow(floating_shadows(pal.dark))
                .child(lucide_svg(d.cat_icon, 13.0).text_color(pal.accent_text))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(disp_label),
                )
        });

        let is_active = ghost.is_some();

        div()
            .id("search-cat-reorder-scrim")
            .absolute()
            .inset_0()
            .when(is_active, |d| d.cursor_grabbing())
            .occlude()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_category_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.finish_category_drag(window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, window, cx| {
                    this.finish_category_drag(window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.cancel_category_drag(cx);
                }),
            )
            .when_some(ghost, |r, pill| r.child(pill))
    }

    pub(super) fn render_category_context_menu(
        &self,
        menu: CategoryContextMenu,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        div()
            .id("search-cat-ctx-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.cat_context_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.cat_context_menu = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("search-cat-ctx-card")
                    .absolute()
                    .left(px(menu.x))
                    .top(px(menu.y))
                    .min_w(px(210.0))
                    .max_w(px(290.0))
                    .p(px(5.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(9.0))
                            .py(px(4.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .text_start_dir()
                            .child(i18n::tr_zh("除「全部」外均可直接拖拽排序")),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .id("cat-ctx-reset-order")
                            .min_h(px(28.0))
                            .px(px(9.0))
                            .py(px(4.0))
                            .gap(px(8.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reset_category_order(cx);
                            }))
                            .child(lucide_svg("rotate-ccw", 12.5).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .truncate()
                                    .child(i18n::t_or(
                                        "search.resetCategoryOrder",
                                        "恢复默认分类顺序",
                                        "Reset category order",
                                    )),
                            ),
                    ),
            )
    }

    /// 渲染旧版图 2 级单行分类栏（左侧固定「全部」+ 11 个可自由拖拽分类 + 溢出滚动箭头 + 右侧排序复位胶囊/命中数/导出 CSV）
    pub(super) fn render_category_bar_v2(
        &mut self,
        ordered_cats: &[CategorySpec],
        results_len: usize,
        total_indexed: u64,
        vp_w: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let subbar_bg = if pal.dark {
            hsla(0.0, 0.0, 1.0, 0.016)
        } else {
            hsla(240.0 / 360.0, 0.08, 0.968, 1.0)
        };
        let pinned_cat = ordered_cats.iter().find(|c| c.id == "all").copied();
        let movable_cats: Vec<CategorySpec> = ordered_cats
            .iter()
            .copied()
            .filter(|c| c.id != "all")
            .collect();

        let rtl = is_rtl();
        let show_sort_chip = self.settings.sort_field != "relevance";
        let show_on_demand_content_btn = !self.query.trim().is_empty()
            && !self.searching
            && self.calc_result.is_none()
            && !super::is_effective_content_search(&self.query, self.category, self.search_mode)
            && !super::is_local_only_prefix_query(&self.query, self.category);
        let right_reserve = (if show_sort_chip { 350.0 } else { 255.0 })
            + if show_on_demand_content_btn { 96.0 } else { 0.0 };
        let track_w = (vp_w - 32.0 - right_reserve).max(240.0);

        let pinned_label_all = localized_category_label("all", "全部");
        let mut content_w = estimate_category_pill_width(pinned_label_all.as_ref()) + 14.0;
        for c in &movable_cats {
            let lbl = localized_category_label(c.id, c.label);
            content_w += estimate_category_pill_width(lbl.as_ref()) + 3.0;
        }
        let max_cat_scroll = (content_w - track_w).max(0.0);
        self.cat_scroll_x = self.cat_scroll_x.clamp(0.0, max_cat_scroll);
        let can_scroll_start = self.cat_scroll_x > 2.0;
        let can_scroll_end = max_cat_scroll > 2.0 && self.cat_scroll_x < max_cat_scroll - 2.0;

        let active_drag = self.cat_reorder_drag.as_ref().filter(|d| d.active);
        let drag_src_id = active_drag.map(|d| d.cat_id);
        let drag_insert_x = active_drag.and_then(|d| {
            if d.target_movable_slot == d.from_movable_idx
                || d.target_movable_slot == d.from_movable_idx + 1
            {
                None
            } else {
                d.movable_edges.get(d.target_movable_slot).copied()
            }
        });

        let measured_cat_x = self.measured_cat_x.clone();
        let measured_cat_y = self.measured_cat_y.clone();
        let sort_label = TableColId::from_raw_id(&self.settings.sort_field)
            .map(|c| c.label_zh())
            .unwrap_or_else(|| self.settings.sort_field.clone());
        let sort_dir_sym = if self.settings.sort_direction == "asc" {
            "↑"
        } else {
            "↓"
        };

        h_dir()
            .w_full()
            .h(px(40.0))
            .px(px(14.0))
            .gap(px(8.0))
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .bg(subbar_bg)
            .border_b_1()
            .border_color(pal.border_hairline)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let vp = window.viewport_size();
                    let x = f32::from(ev.position.x)
                        .min((f32::from(vp.width) - 260.0).max(10.0))
                        .max(10.0);
                    let y = f32::from(ev.position.y)
                        .min((f32::from(vp.height) - 96.0).max(40.0))
                        .max(40.0);
                    this.cat_context_menu = Some(CategoryContextMenu { x, y });
                    this.column_menu = None;
                    this.context_menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // 起始侧：单行分类轨道 + 溢出逻辑起止微晶滚动按钮
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .items_center()
                    .gap(px(3.0))
                    .when(can_scroll_start, |row| {
                        row.child(
                            div()
                                .id("cat-scroll-left")
                                .w(px(20.0))
                                .h(px(24.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cat_scroll_x = (this.cat_scroll_x - 160.0).max(0.0);
                                    cx.notify();
                                }))
                                .child(
                                    lucide_svg(
                                        if rtl { "chevron-right" } else { "chevron-left" },
                                        12.0,
                                    )
                                    .text_color(pal.text_secondary),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("search-cat-viewport")
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                                if max_cat_scroll <= 1.0 {
                                    return;
                                }
                                cx.stop_propagation();
                                let delta = match ev.delta {
                                    ScrollDelta::Lines(pt) => {
                                        let raw = if pt.x.abs() > pt.y.abs() { pt.x } else { pt.y };
                                        -raw * 40.0
                                    }
                                    ScrollDelta::Pixels(pt) => {
                                        let px_x: f32 = pt.x.into();
                                        let px_y: f32 = pt.y.into();
                                        if px_x.abs() > px_y.abs() { -px_x } else { -px_y }
                                    }
                                };
                                let next = (this.cat_scroll_x + delta).clamp(0.0, max_cat_scroll);
                                if (next - this.cat_scroll_x).abs() >= 0.5 {
                                    this.cat_scroll_x = next;
                                    cx.notify();
                                }
                            }))
                            .child(
                                canvas(
                                    move |bounds, _, _| {
                                        let ox: f32 = bounds.origin.x.into();
                                        let oy: f32 = bounds.origin.y.into();
                                        if ox.is_finite() {
                                            measured_cat_x.store(ox.to_bits(), AtomicOrdering::Relaxed);
                                        }
                                        if oy.is_finite() {
                                            measured_cat_y.store(oy.to_bits(), AtomicOrdering::Relaxed);
                                        }
                                    },
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(
                                h_dir()
                                    .relative()
                                    .h_full()
                                    .when(!rtl, |el| el.ml(px(-self.cat_scroll_x)))
                                    .when(rtl, |el| el.mr(px(-self.cat_scroll_x)))
                                    .items_center()
                                    .gap(px(3.0))
                                    // 1) 起始侧固定「全部」
                                    .when_some(pinned_cat, |row, cat| {
                                        let active = self.category == cat.id;
                                        row.child(
                                            h_dir()
                                                .id("cat-pill-all")
                                                .flex_shrink_0()
                                                .h(px(27.0))
                                                .px(px(9.0))
                                                .gap(px(5.0))
                                                .rounded(px(7.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if active {
                                                    pal.surface_elevated
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .border_1()
                                                .border_color(if active {
                                                    pal.border_strong
                                                } else {
                                                    gpui_kit::transparent_black()
                                                })
                                                .when(!active, |el| el.hover(|s| s.bg(pal.wash)))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.set_category("all", window, cx);
                                                }))
                                                .child(lucide_svg(cat.icon, 13.0).text_color(if active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                }))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                                        .child(localized_category_label(cat.id, cat.label)),
                                                ),
                                        )
                                    })
                                    // 物理区隔竖线
                                    .child(
                                        div()
                                            .w(px(1.0))
                                            .h(px(14.0))
                                            .mx(px(3.0))
                                            .flex_shrink_0()
                                            .bg(pal.border_hairline),
                                    )
                                    // 2) 11 个可自由拖拽重排分类（含「系统」）
                                    .children(movable_cats.into_iter().map(|cat| {
                                        let active = self.category == cat.id;
                                        let dragging_self = drag_src_id == Some(cat.id);
                                        let is_content_active = active && cat.id == "content";
                                        let label_txt = if is_content_active {
                                            match self.content_sub_scope {
                                                Some("doc") => i18n::tr_zh("全文 · 文档"),
                                                Some("code") => i18n::tr_zh("全文 · 代码"),
                                                _ => localized_category_label(cat.id, cat.label),
                                            }
                                        } else {
                                            localized_category_label(cat.id, cat.label)
                                        };
                                        h_dir()
                                            .id(SharedString::from(format!("cat-pill-{}", cat.id)))
                                            .flex_shrink_0()
                                            .h(px(27.0))
                                            .px(px(9.0))
                                            .gap(px(5.0))
                                            .rounded(px(7.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .when(dragging_self, |el| el.opacity(0.36))
                                            .bg(if active {
                                                if cat.id == "content" {
                                                    pal.accent_soft
                                                } else {
                                                    pal.surface_elevated
                                                }
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if active {
                                                if cat.id == "content" {
                                                    pal.accent_border
                                                } else {
                                                    pal.border_strong
                                                }
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .when(!active, |el| el.hover(|s| s.bg(pal.wash)))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                    cx.stop_propagation();
                                                    this.begin_category_drag_candidate(
                                                        cat,
                                                        f32::from(ev.position.x),
                                                        f32::from(ev.position.y),
                                                        track_w,
                                                        cx,
                                                    );
                                                }),
                                            )
                                            .child(lucide_svg(cat.icon, 13.0).text_color(if active {
                                                pal.accent_text
                                            } else {
                                                pal.text_muted
                                            }))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(if active {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if active {
                                                        if cat.id == "content" {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_primary
                                                        }
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .child(label_txt),
                                            )
                                    }))
                                    // 拖拽插入光学亮线
                                    .when_some(drag_insert_x, |row, ix| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .top(px(6.0))
                                                .bottom(px(6.0))
                                                .when(!rtl, |d| d.left(px((ix - 1.5).max(0.0))))
                                                .when(rtl, |d| d.right(px((ix - 1.5).max(0.0))))
                                                .w(px(2.5))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    }),
                            ),
                    )
                    .when(can_scroll_end, |row| {
                        row.child(
                            div()
                                .id("cat-scroll-right")
                                .w(px(20.0))
                                .h(px(24.0))
                                .flex_shrink_0()
                                .rounded(px(6.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.cat_scroll_x =
                                        (this.cat_scroll_x + 160.0).min(max_cat_scroll);
                                    cx.notify();
                                }))
                                .child(
                                    lucide_svg(icon_chevron_forward(), 12.0)
                                        .text_color(pal.text_secondary),
                                ),
                        )
                    }),
            )
            // 逻辑末端：按需「搜正文」一键穿透 + 排序复位胶囊 + 绿点命中数统计 + 一键导出 CSV 按钮
            .child(
                h_dir()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(7.0))
                    .when(show_on_demand_content_btn, |r| {
                        r.child(
                            h_dir()
                                .id("cat-bar-search-content-now")
                                .h(px(24.0))
                                .px(px(8.0))
                                .gap(px(4.0))
                                .rounded(px(6.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.accent_soft).border_color(pal.accent_border))
                                .tooltip(|w, cx| {
                                    gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                        "仅本次按需穿透检索文件内容（默认仅极速搜文件名）",
                                    ))
                                    .build(w, cx)
                                })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_category("content", window, cx);
                                }))
                                .child(lucide_svg("file-text", 11.5).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh("搜正文")),
                                ),
                        )
                    })
                    .when(show_sort_chip, |r| {
                        r.child(
                            h_dir()
                                .id("cat-bar-sort-reset")
                                .h(px(24.0))
                                .px(px(8.0))
                                .gap(px(4.0))
                                .rounded(px(6.0))
                                .bg(pal.accent_soft)
                                .border_1()
                                .border_color(pal.accent_border)
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.reset_sort_to_relevance(cx);
                                }))
                                .child(
                                    div()
                                        .max_w(px(140.0))
                                        .truncate()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.accent_text)
                                        .child(i18n::tr_zh_fmt(
                                            "排序: {{label}} {{dir}}",
                                            &[("label", sort_label.as_str()), ("dir", sort_dir_sym)],
                                        )),
                                )
                                .child(lucide_svg("x", 11.0).text_color(pal.accent_text)),
                        )
                    })
                    .when(results_len > 0, |r| {
                        let count_s = format_thousands_u64(results_len as u64);
                        let ms_s = self.elapsed_ms.to_string();
                        let summary = if total_indexed > 0 {
                            let total_s = format_compact_count_zh(total_indexed);
                            i18n::tr_zh_fmt(
                                "{{count}} / 总计 {{total}} · {{ms}}ms",
                                &[("count", &count_s), ("total", &total_s), ("ms", &ms_s)],
                            )
                        } else {
                            i18n::tr_zh_fmt(
                                "{{count}} 项 · {{ms}}ms",
                                &[("count", &count_s), ("ms", &ms_s)],
                            )
                        };
                        let csv_count = format_compact_count_zh(results_len as u64);
                        let excluded_drives_slice: &[String] =
                            if !self.db_stats.excluded_drives.is_empty() {
                                &self.db_stats.excluded_drives
                            } else {
                                &self.settings.index_exclude_drives
                            };
                        let excluded_drives_label = if excluded_drives_slice.is_empty() {
                            None
                        } else {
                            Some(
                                excluded_drives_slice
                                    .iter()
                                    .map(|d| format!("{d}:"))
                                    .collect::<Vec<_>>()
                                    .join(", "),
                            )
                        };
                        r.child(
                            h_dir()
                                .gap(px(5.0))
                                .items_center()
                                .child(div().size(px(6.0)).rounded(px(99.0)).bg(pal.success))
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(summary),
                                ),
                        )
                        .when_some(excluded_drives_label, |row, drives_txt| {
                            row.child(
                                h_dir()
                                    .id("cat-bar-excluded-drives")
                                    .h(px(23.0))
                                    .px(px(7.0))
                                    .gap(px(4.0))
                                    .rounded(px(6.0))
                                    .bg(hex_alpha(0xD97706, if pal.dark { 0x33 } else { 0x1F }))
                                    .border_1()
                                    .border_color(hex_alpha(0xD97706, 0x59))
                                    .items_center()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.prefs_active_tab = "index";
                                        this.prefs_drawer_open = true;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("hard-drive", 11.0).text_color(pal.warning))
                                    .child(
                                        div()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.warning)
                                            .child(i18n::tr_zh_fmt(
                                                "已排除 {{drives}}",
                                                &[("drives", drives_txt.as_str())],
                                            )),
                                    ),
                            )
                        })
                        .child(
                            h_dir()
                                .id("cat-bar-export-csv")
                                .h(px(25.0))
                                .px(px(8.0))
                                .gap(px(5.0))
                                .rounded(px(6.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.export_results_csv(cx);
                                }))
                                .child(lucide_svg("download", 11.5).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tf("search.exportCsvBtn", &[("count", &csv_count)])),
                                ),
                        )
                    }),
            )
    }

    // ── 2. 非阻断全文深扫暂停/继续横幅 + 右键排除目录 Undo 提示横幅 ─────────

    pub(super) fn render_content_paused_banner(
        &self,
        paused: &ContentScanPausedState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let scanned_s = format_thousands_u64(paused.scanned);
        let total_s = format_thousands_u64(paused.total);
        let reason_localized = i18n::tr_zh_str(&paused.reason);
        h_dir()
            .w_full()
            .min_h(px(34.0))
            .px(px(14.0))
            .py(px(4.0))
            .gap(px(8.0))
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .bg(hex_alpha(pal.accent_hex, if pal.dark { 0x1F } else { 0x12 }))
            .border_t_1()
            .border_color(pal.accent_border)
            .child(
                h_dir()
                    .flex_1()
                    .gap(px(8.0))
                    .items_center()
                    .min_w_0()
                    .child(lucide_svg("pause", 13.0).text_color(pal.accent_text))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .truncate()
                            .child(i18n::tr_zh_fmt(
                                "全文深度扫描已暂停（{{reason}} · 已扫 {{scanned}}/{{total}} 候选文件，当前结果仍可随时操作）",
                                &[
                                    ("reason", reason_localized.as_str()),
                                    ("scanned", &scanned_s),
                                    ("total", &total_s),
                                ],
                            )),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .flex_wrap()
                    .child(
                        h_dir()
                            .id("content-scan-resume-btn")
                            .h(px(24.0))
                            .px(px(10.0))
                            .gap(px(5.0))
                            .rounded(px(6.0))
                            .bg(pal.accent)
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.resume_paused_content_scan(cx);
                            }))
                            .child(lucide_svg("play", 11.0).text_color(gpui_kit::white()))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .child(i18n::t_or(
                                        "search.resumeDeepScan",
                                        "继续深扫",
                                        "Resume deep scan",
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .id("content-scan-dismiss-btn")
                            .h(px(24.0))
                            .px(px(8.0))
                            .rounded(px(6.0))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.content_scan_paused = None;
                                cx.notify();
                            }))
                            .child(i18n::tr_zh("结束")),
                    ),
            )
    }

    pub(super) fn render_exclude_undo_banner(
        &self,
        excluded_path: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p_show = excluded_path.to_string();
        h_dir()
            .w_full()
            .min_h(px(32.0))
            .px(px(14.0))
            .py(px(4.0))
            .gap(px(8.0))
            .flex_wrap()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .bg(pal.control_track)
            .border_t_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .flex_1()
                    .gap(px(8.0))
                    .items_center()
                    .min_w_0()
                    .child(lucide_svg("folder-minus", 13.0).text_color(pal.warning))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .truncate()
                            .child(i18n::tr_zh_fmt(
                                "已从搜索中排除目录：{{path}}",
                                &[("path", p_show.as_str())],
                            )),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(6.0))
                    .flex_shrink_0()
                    .child(
                        h_dir()
                            .id("undo-exclude-folder-btn")
                            .h(px(22.0))
                            .px(px(8.0))
                            .gap(px(4.0))
                            .rounded(px(5.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .items_center()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.undo_last_excluded_folder(cx);
                            }))
                            .child(lucide_svg("undo-2", 11.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent_text)
                                    .child(i18n::tr_zh("撤销排除")),
                            ),
                    )
                    .child(
                        div()
                            .id("dismiss-exclude-undo-btn")
                            .size(px(22.0))
                            .rounded(px(5.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.last_excluded_undo_path = None;
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 11.5).text_color(pal.text_muted)),
                    ),
            )
    }

    // ── 3. 固定常用搜索浮卡 & 新建/编辑弹窗 ──────────────────────────────────

    pub(super) fn open_pinned_editor_modal(
        &mut self,
        editing: Option<&PinnedSearchItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pinned_popover_open = false;
        let (edit_id, init_name, init_q, init_folder, init_cat, init_mode) = match editing {
            Some(item) => {
                let cat_static = item
                    .category
                    .as_deref()
                    .and_then(|c| SEARCH_CATEGORIES.iter().find(|s| s.id == c).map(|s| s.id))
                    .unwrap_or("all");
                let mode_static = match item.search_mode.as_deref() {
                    Some("content") => "content",
                    Some("both") => "both",
                    _ => "name",
                };
                (
                    Some(item.id.clone()),
                    item.name.clone(),
                    item.query.clone(),
                    item.folder_scope.clone().unwrap_or_default(),
                    cat_static,
                    mode_static,
                )
            }
            None => (
                None,
                if !self.query.trim().is_empty() {
                    self.query.trim().to_string()
                } else {
                    String::new()
                },
                self.query.clone(),
                self.folder_scope.clone().unwrap_or_default(),
                self.category,
                self.search_mode,
            ),
        };
        self.pin_name_input.update(cx, |st, cx| {
            st.set_value(init_name, window, cx);
            st.focus(window, cx);
        });
        self.pin_query_input
            .update(cx, |st, cx| st.set_value(init_q, window, cx));
        self.pin_folder_input
            .update(cx, |st, cx| st.set_value(init_folder, window, cx));
        self.pinned_editor_modal = Some(PinnedEditorModalState {
            editing_id: edit_id,
            category: init_cat,
            search_mode: init_mode,
        });
        cx.notify();
    }

    pub(super) fn render_pinned_searches_popover(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let items = self.settings.pinned_searches.clone();
        let can_pin_now = !self.query.trim().is_empty()
            || self.folder_scope.is_some()
            || self.category != "all";
        let already_pinned = self.is_current_search_pinned();
        let reached_max = items.len() >= PINNED_SEARCHES_MAX_ITEMS;
        let rtl = is_rtl();
        let card_w = (vp_w - 24.0).clamp(280.0, 380.0);
        let side_inset = if vp_w < card_w + 160.0 { 12.0 } else { 148.0 };
        let max_card_h = (vp_h - 60.0).clamp(200.0, 440.0);

        div()
            .id("pinned-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_popover_open = false;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pinned-popover-card")
                    .absolute()
                    .top(px(38.0))
                    .when(!rtl, |d| d.right(px(side_inset)))
                    .when(rtl, |d| d.left(px(side_inset)))
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .overflow_hidden()
                    .p(px(10.0))
                    .gap(px(8.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("star", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt(
                                                "固定常用搜索 ({{count}}/{{max}})",
                                                &[
                                                    ("count", &items.len().to_string()),
                                                    ("max", &PINNED_SEARCHES_MAX_ITEMS.to_string()),
                                                ],
                                            )),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .flex_wrap()
                                    .when(can_pin_now && !already_pinned && !reached_max, |r| {
                                        r.child(
                                            h_dir()
                                                .id("pin-pop-quick-pin")
                                                .h(px(24.0))
                                                .px(px(8.0))
                                                .gap(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .items_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_pin_current_search(cx);
                                                }))
                                                .child(lucide_svg("pin", 11.0).text_color(pal.accent_text))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.accent_text)
                                                        .child(i18n::tr_zh("固定当前")),
                                                ),
                                        )
                                    })
                                    .when(!reached_max, |r| {
                                        r.child(
                                            h_dir()
                                                .id("pin-pop-add-new")
                                                .h(px(24.0))
                                                .px(px(8.0))
                                                .gap(px(4.0))
                                                .rounded(px(6.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.open_pinned_editor_modal(None, window, cx);
                                                }))
                                                .child(lucide_svg("plus", 11.5).text_color(pal.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh("新建")),
                                                ),
                                        )
                                    }),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(if items.is_empty() {
                        div()
                            .w_full()
                            .min_w_0()
                            .py(px(24.0))
                            .px(px(12.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_center()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh(
                                        "暂无固定搜索，可点击「新建」保存常用目录/关键词方案",
                                    )),
                            )
                            .into_any_element()
                    } else {
                        let total_items = items.len();
                        let list_max_h = (max_card_h - 62.0).max(140.0);
                        v_flex()
                            .id("pinned-popover-list")
                            .w_full()
                            .max_h(px(list_max_h))
                            .gap(px(4.0))
                            .overflow_y_scrollbar()
                            .children(items.into_iter().enumerate().map(|(idx, item)| {
                                let item_apply = item.clone();
                                let item_edit = item.clone();
                                let del_id = item.id.clone();
                                let cat_badge = item.category.as_deref().and_then(|cid| {
                                    if cid == "all" {
                                        None
                                    } else {
                                        SEARCH_CATEGORIES
                                            .iter()
                                            .find(|c| c.id == cid)
                                            .map(|c| localized_category_label(c.id, c.label))
                                    }
                                });
                                h_dir()
                                    .id(SharedString::from(format!("pin-row-{idx}")))
                                    .w_full()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .gap(px(6.0))
                                    .rounded(px(7.0))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.pinned_popover_open = false;
                                        this.apply_pinned_search(&item_apply, window, cx);
                                    }))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .gap(px(5.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .text_start_dir()
                                                            .truncate()
                                                            .child(item.name.clone()),
                                                    )
                                                    .when_some(cat_badge, |r, cl| {
                                                        r.child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(4.5))
                                                                .rounded(px(4.0))
                                                                .bg(pal.accent_soft)
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.accent_text)
                                                                .child(cl),
                                                        )
                                                    }),
                                            )
                                            .when_some(item.folder_scope.clone(), |c, dir| {
                                                c.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .text_start_dir()
                                                        .truncate()
                                                        .child(ltr_isolate(&dir)),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(2.0))
                                            .when(idx > 0, |r| {
                                                r.child(
                                                    div()
                                                        .id(SharedString::from(format!("pin-up-{idx}")))
                                                        .size(px(22.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|s| s.bg(pal.control_track))
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                            cx.stop_propagation();
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.reorder_pinned_search(idx, idx - 1, cx);
                                                        }))
                                                        .child(lucide_svg("arrow-up", 11.0).text_color(pal.text_muted)),
                                                )
                                            })
                                            .when(idx + 1 < total_items, |r| {
                                                r.child(
                                                    div()
                                                        .id(SharedString::from(format!("pin-dn-{idx}")))
                                                        .size(px(22.0))
                                                        .rounded(px(4.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .hover(|s| s.bg(pal.control_track))
                                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                            cx.stop_propagation();
                                                        })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.reorder_pinned_search(idx, idx + 1, cx);
                                                        }))
                                                        .child(lucide_svg("arrow-down", 11.0).text_color(pal.text_muted)),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("pin-edit-{idx}")))
                                                    .size(px(22.0))
                                                    .rounded(px(4.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(pal.control_track))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, window, cx| {
                                                        this.open_pinned_editor_modal(
                                                            Some(&item_edit),
                                                            window,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(lucide_svg("pencil", 11.0).text_color(pal.text_secondary)),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("pin-del-{idx}")))
                                                    .size(px(22.0))
                                                    .rounded(px(4.0))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .hover(|s| s.bg(pal.control_track))
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_pinned_search(&del_id, cx);
                                                    }))
                                                    .child(lucide_svg("trash-2", 11.0).text_color(pal.text_muted)),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
    }

    pub(super) fn render_pinned_editor_modal(
        &self,
        modal: &PinnedEditorModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_edit = modal.editing_id.is_some();
        let active_cat = modal.category;
        let active_mode = modal.search_mode;

        div()
            .id("pin-editor-backdrop")
            .absolute()
            .inset_0()
            .bg(pal.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_editor_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pin-editor-card")
                    .w(px(460.0))
                    .p(px(16.0))
                    .gap(px(10.0))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.overlay_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .child(if is_edit {
                                        i18n::t("search.pinnedModalEditTitle")
                                    } else {
                                        i18n::tr_zh("新建固定搜索")
                                    }),
                            )
                            .child(
                                div()
                                    .id("pin-editor-close")
                                    .size(px(24.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_editor_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(i18n::t("search.pinnedNameLabel")),
                            )
                            .child(Input::new(&self.pin_name_input).cleanable(true)),
                    )
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("搜索关键词（可留空仅固定目录或分类）")),
                            )
                            .child(Input::new(&self.pin_query_input).cleanable(true)),
                    )
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(i18n::t("search.pinnedFolderLabel")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.pin_folder_input).cleanable(true)))
                                    .child(
                                        h_dir()
                                            .id("pin-editor-browse-folder")
                                            .flex_shrink_0()
                                            .h(px(30.0))
                                            .px(px(10.0))
                                            .gap(px(5.0))
                                            .rounded(px(R_CONTROL))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.browse_folder_for_pinned_editor(cx);
                                            }))
                                            .child(lucide_svg("folder-open", 12.5).text_color(pal.text_secondary))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t("search.pinnedBrowseFolder")),
                                            ),
                                    ),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(5.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(i18n::t("search.pinnedCategoryLabel")),
                            )
                            .child(
                                h_dir()
                                    .flex_wrap()
                                    .gap(px(4.0))
                                    .children(SEARCH_CATEGORIES.iter().map(|cat| {
                                        let sel = cat.id == active_cat;
                                        let cid = cat.id;
                                        div()
                                            .id(SharedString::from(format!("pin-ed-cat-{cid}")))
                                            .h(px(24.0))
                                            .px(px(8.0))
                                            .rounded(px(6.0))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if sel { pal.accent_soft } else { pal.control_track })
                                            .border_1()
                                            .border_color(if sel { pal.accent_border } else { pal.border_hairline })
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(if sel { pal.accent_text } else { pal.text_secondary })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(ref mut m) = this.pinned_editor_modal {
                                                    m.category = cid;
                                                    cx.notify();
                                                }
                                            }))
                                            .child(localized_category_label(cat.id, cat.label))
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
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t("search.pinnedModeLabel")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("name", i18n::t_str("search.pinnedModeName")),
                                        ("both", i18n::tr_zh_str("智能混合")),
                                        ("content", i18n::t_str("search.pinnedModeContent")),
                                    ]
                                    .into_iter()
                                    .map(|(mid, ml)| {
                                        segmented_item(
                                            SharedString::from(format!("pin-ed-mode-{mid}")),
                                            ml,
                                            active_mode == mid,
                                            22.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(ref mut m) = this.pinned_editor_modal {
                                                m.search_mode = mid;
                                                cx.notify();
                                            }
                                        }))
                                    }),
                                ),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .justify_end()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("pin-editor-cancel")
                                    .h(px(30.0))
                                    .px(px(14.0))
                                    .rounded(px(R_CONTROL))
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_editor_modal = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::t("common.cancel")),
                            )
                            .child(
                                div()
                                    .id("pin-editor-save")
                                    .h(px(30.0))
                                    .px(px(16.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_pinned_editor_modal(cx);
                                    }))
                                    .child(i18n::tr_zh("保存方案")),
                            ),
                    ),
            )
    }

    pub(super) fn browse_folder_for_pinned_editor(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.browseFolder", json!({}), move |v| {
            if let Some(path) = parse_browsed_folder_path(&v) {
                Self::push_async(&q, AsyncUiUpdate::PinnedBrowseFolderPicked(path));
            }
        });
    }

    pub(super) fn browse_folder_for_scope(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.action_notice = Some(i18n::tr_zh_str("选择限定文件夹需联机主引擎运行"));
            cx.notify();
            return;
        }
        self.folder_picker_open = true;
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.browseFolder", json!({}), move |v| {
            let picked = parse_browsed_folder_path(&v).unwrap_or_default();
            Self::push_async(&q, AsyncUiUpdate::ScopeBrowseFolderPicked(picked));
        });
    }

    pub(super) fn browse_exclude_folder_for_settings(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.browseExcludeDirectory",
            json!({}),
            move |v| {
                if let Some(path) = parse_browsed_folder_path(&v) {
                    Self::push_async(&q, AsyncUiUpdate::ExcludeBrowseFolderPicked(path));
                }
            },
        );
    }

    pub(super) fn save_pinned_editor_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.pinned_editor_modal.take() else {
            return;
        };
        let raw_name = self.pin_name_input.read(cx).value().trim().to_string();
        let raw_query = self.pin_query_input.read(cx).value().trim().to_string();
        let raw_folder = self.pin_folder_input.read(cx).value().trim().to_string();
        let folder_opt = if raw_folder.is_empty() {
            None
        } else {
            super::normalize_folder_scope_path(&raw_folder)
        };
        if raw_query.is_empty() && folder_opt.is_none() && modal.category == "all" {
            self.action_notice = Some(i18n::tr_zh_str("请至少填写关键词、限定目录或选择分类"));
            cx.notify();
            return;
        }
        let name = if !raw_name.is_empty() {
            raw_name
        } else if !raw_query.is_empty() {
            raw_query.clone()
        } else if let Some(ref f) = folder_opt {
            f.rsplit('\\').next().unwrap_or(f).to_string()
        } else {
            SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == modal.category)
                .map(|c| localized_category_label(c.id, c.label).to_string())
                .unwrap_or_else(|| i18n::tr_zh_str("固定搜索"))
        };

        let item = PinnedSearchItem {
            id: modal.editing_id.clone().unwrap_or_else(|| {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                format!("pin-{ts}")
            }),
            name,
            query: raw_query,
            folder_scope: folder_opt,
            category: Some(modal.category.to_string()),
            search_mode: Some(modal.search_mode.to_string()),
        };

        if let Some(ref edit_id) = modal.editing_id {
            if let Some(slot) = self
                .settings
                .pinned_searches
                .iter_mut()
                .find(|p| &p.id == edit_id)
            {
                *slot = item;
            } else {
                self.settings.pinned_searches.push(item);
            }
        } else {
            if self.settings.pinned_searches.len() >= PINNED_SEARCHES_MAX_ITEMS {
                self.action_notice = Some(i18n::tf_str(
                    "search.pinnedLimitReached",
                    &[("max", &PINNED_SEARCHES_MAX_ITEMS.to_string())],
                ));
                cx.notify();
                return;
            }
            self.settings.pinned_searches.insert(0, item);
        }

        self.persist_pinned_searches(cx);
        self.action_notice = Some(i18n::tr_zh_str("已保存固定常用搜索方案"));
        cx.notify();
    }

    pub(super) fn reorder_pinned_search(
        &mut self,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        if from >= self.settings.pinned_searches.len() || to >= self.settings.pinned_searches.len()
        {
            return;
        }
        self.settings.pinned_searches.swap(from, to);
        self.persist_pinned_searches(cx);
        cx.notify();
    }

    pub(super) fn remove_pinned_search(&mut self, id: &str, cx: &mut Context<Self>) {
        let before = self.settings.pinned_searches.len();
        self.settings.pinned_searches.retain(|p| p.id != id);
        if self.settings.pinned_searches.len() != before {
            self.persist_pinned_searches(cx);
            cx.notify();
        }
    }

    pub(super) fn persist_pinned_searches(&self, _cx: &mut Context<Self>) {
        let arr: Vec<serde_json::Value> = self
            .settings
            .pinned_searches
            .iter()
            .map(|p| {
                json!({
                    "id": p.id,
                    "name": p.name,
                    "query": p.query,
                    "folderScope": p.folder_scope,
                    "category": p.category,
                    "searchMode": p.search_mode,
                })
            })
            .collect();
        self.save_settings_patch(json!({ "uiPreferences": { "pinnedSearches": arr } }));
    }

    // ── 4. 智能语法补全悬浮条（输入框下方轻盈单行胶囊，Tab 一键填入，Esc 退场）──

    pub(super) fn render_syntax_autocomplete_bar(
        &self,
        comp: &SyntaxCompletionState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active_idx = self
            .syntax_completion_idx
            .min(comp.items.len().saturating_sub(1));
        let mono_font = cached_mono_font_family();
        let comp_for_click = comp.clone();
        h_dir()
            .id("search-syntax-autocomplete-bar")
            .w_full()
            .px(px(14.0))
            .py(px(6.0))
            .gap(px(6.0))
            .items_center()
            .justify_between()
            .bg(pal.surface_elevated)
            .border_b_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(px(5.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .flex_shrink_0()
                            .px(px(2.0))
                            .child(lucide_svg("sparkles", 12.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(comp.header.clone()),
                            ),
                    )
                    .children(comp.items.iter().enumerate().map(|(i, item)| {
                        let is_active = i == active_idx;
                        let item_c = item.clone();
                        let state_c = comp_for_click.clone();
                        h_dir()
                            .id(SharedString::from(format!("syn-ac-item-{i}")))
                            .h(px(24.0))
                            .px(px(8.0))
                            .gap(px(5.0))
                            .rounded(px(6.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if is_active {
                                pal.accent_soft
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if is_active {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.apply_syntax_completion_item(&state_c, &item_c, window, cx);
                            }))
                            .child(
                                div()
                                    .font_family(mono_font.clone())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_active {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    })
                                    .child(ltr_isolate(&item.display_token)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(item.desc.clone()),
                            )
                    })),
            )
            .child(
                div()
                    .id("syn-ac-dismiss")
                    .flex_shrink_0()
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.syntax_completion_dismissed_query = this.query.clone();
                        cx.notify();
                    }))
                    .child(i18n::tr_zh("Esc 隐藏")),
            )
    }

    // ── 5. 旗舰级 4-Tab 右上角浮动搜索设置弹窗（响应式零裁切 + 153 种全文格式手风琴）──

    pub(super) fn render_prefs_popover_overlay(
        &self,
        vp_w: f32,
        vp_h: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let cur_win_size = crate::window_shell::get_own_window_dip_size("Tools3000 搜索");
        let is_max = crate::window_shell::is_own_window_maximized("Tools3000 搜索");
        let card_w = (vp_w - 24.0).clamp(360.0, 560.0);
        let (max_card_h, body_max_h) = compute_prefs_popover_heights(vp_h);

        let active_tab = self.prefs_active_tab;
        let tab_body = match active_tab {
            "web" => self.render_web_search_prefs_tab(pal, cx).into_any_element(),
            "index" => {
                let all_enabled = self.settings.enabled_drives.is_empty();
                let total_rec = self.db_stats.total_records.max(self.total_indexed);
                let db_status_str = if self.db_stats.db_size_bytes > 0 {
                    let sz = format_bytes_compact(self.db_stats.db_size_bytes);
                    i18n::tr_zh_fmt_str("已落盘 ({{size}})", &[("size", sz.as_str())])
                } else {
                    i18n::tr_zh_str("就绪（空闲/退出自动持久化）")
                };
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    // 1. 全盘 NTFS 索引维护与 Tools3000.db 快照状态卡
                    .child(
                        v_flex()
                            .p(px(10.0))
                            .gap(px(8.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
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
                                            .child(lucide_svg("hard-drive", 13.0).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("全盘索引与磁盘快照")),
                                            )
                                            .child(
                                                div()
                                                    .px(px(5.5))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(pal.control_track)
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate("Tools3000.db")),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("prefs-pop-rebuild-idx")
                                            .flex_shrink_0()
                                            .h(px(26.0))
                                            .px(px(9.0))
                                            .gap(px(5.0))
                                            .rounded(px(6.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.rebuild_search_index(cx);
                                            }))
                                            .child(lucide_svg("refresh-cw", 11.5).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .child(if self.rebuilding_index {
                                                        i18n::tr_zh("扫描重建中…")
                                                    } else {
                                                        i18n::tr_zh("重新扫描 (F5)")
                                                    }),
                                            ),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .child(
                                        div()
                                            .text_color(pal.text_muted)
                                            .text_start_dir()
                                            .child(i18n::tr_zh_fmt(
                                                "快照状态：{{status}}",
                                                &[("status", db_status_str.as_str())],
                                            )),
                                    )
                                    .child(
                                        div()
                                            .font_family(cached_mono_font_family())
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(if total_rec > 0 {
                                                let cnt = format_thousands_u64(total_rec);
                                                i18n::tr_zh_fmt("{{count}} 条记录", &[("count", &cnt)])
                                            } else {
                                                i18n::tr_zh("按需就绪")
                                            }),
                                    ),
                            ),
                    )
                    // 2. 检索驱动器与磁盘容量（含全选 / 仅主盘）
                    .when(!self.drives.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("检索驱动器与磁盘位置")),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .id("prefs-drv-all")
                                                        .px(px(5.0))
                                                        .py(px(1.5))
                                                        .rounded(px(4.0))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.select_all_drives(cx);
                                                        }))
                                                        .child(i18n::t("common.selectAll")),
                                                )
                                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child("/"))
                                                .child(
                                                    div()
                                                        .id("prefs-drv-primary-only")
                                                        .px(px(5.0))
                                                        .py(px(1.5))
                                                        .rounded(px(4.0))
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.deselect_all_drives_except_first(cx);
                                                        }))
                                                        .child(i18n::tr_zh("仅保留首盘")),
                                                ),
                                        ),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(5.0))
                                        .children(self.drives.iter().map(|d| {
                                            let letter = d.letter.clone();
                                            let active = all_enabled
                                                || self
                                                    .settings
                                                    .enabled_drives
                                                    .iter()
                                                    .any(|x| x.eq_ignore_ascii_case(&letter));
                                            let drive_tag = format!("{letter}:");
                                            let lbl = if d.volume_label.is_empty() {
                                                i18n::tr_zh_fmt(
                                                    "本地磁盘 ({{drive}})",
                                                    &[("drive", drive_tag.as_str())],
                                                )
                                            } else {
                                                SharedString::from(format!(
                                                    "{} ({})",
                                                    d.volume_label,
                                                    ltr_isolate(&drive_tag)
                                                ))
                                            };
                                            let fs_tag = if d.file_system.is_empty() {
                                                "NTFS".to_string()
                                            } else {
                                                d.file_system.clone()
                                            };
                                            let cap_str = if d.total_bytes > 0 {
                                                let total_b = format_bytes_compact(d.total_bytes);
                                                let free_b = format_bytes_compact(d.free_bytes);
                                                i18n::tr_zh_fmt(
                                                    "{{total}} · 可用 {{free}}",
                                                    &[("total", total_b.as_str()), ("free", free_b.as_str())],
                                                )
                                            } else {
                                                i18n::tr_zh("本地卷")
                                            };
                                            let lt = letter.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("prefs-drv-{letter}")))
                                                .w_full()
                                                .px(px(9.0))
                                                .py(px(6.5))
                                                .gap(px(8.0))
                                                .rounded(px(6.0))
                                                .items_center()
                                                .justify_between()
                                                .cursor_pointer()
                                                .bg(if active { pal.surface_bg } else { pal.control_track })
                                                .border_1()
                                                .border_color(if active { pal.border_subtle } else { pal.border_hairline })
                                                .hover(|s| s.bg(pal.wash))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_drive_filter(&lt, cx);
                                                }))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .min_w_0()
                                                        .child(
                                                            div()
                                                                .size(px(14.0))
                                                                .flex_shrink_0()
                                                                .rounded(px(4.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .bg(if active { pal.accent } else { pal.surface_elevated })
                                                                .border_1()
                                                                .border_color(if active { pal.accent } else { pal.border_strong })
                                                                .when(active, |b| {
                                                                    b.child(lucide_svg("check", 9.5).text_color(gpui_kit::white()))
                                                                }),
                                                        )
                                                        .child(
                                                            lucide_svg("hard-drive", 13.0).text_color(if active {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_muted
                                                            }),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                                                .text_start_dir()
                                                                .truncate()
                                                                .child(lbl),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(5.0))
                                                                .py(px(0.5))
                                                                .rounded(px(4.0))
                                                                .bg(pal.control_track)
                                                                .font_family(cached_mono_font_family())
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_muted)
                                                                .child(ltr_isolate(&fs_tag)),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .font_family(cached_mono_font_family())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(cap_str),
                                                )
                                        })),
                                ),
                        )
                    })
                    // 3. 系统噪声排除开关（世界级 Inset Grouped Switch 卡片）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(i18n::t("search.excludeRules")),
                            )
                            .child(
                                inset_grouped_card(pal)
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-git-nm",
                                            i18n::tr_zh("排除 node_modules / .git / 回收站"),
                                            self.settings.exclude_git_and_modules,
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.exclude_git_and_modules =
                                                !this.settings.exclude_git_and_modules;
                                            let v = this.settings.exclude_git_and_modules;
                                            this.save_settings_patch(json!({ "uiPreferences": { "excludeGitAndModules": v } }));
                                            this.trigger_search(cx);
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-hidden",
                                            i18n::tr_zh("排除隐藏文件"),
                                            self.settings.exclude_hidden,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.exclude_hidden = !this.settings.exclude_hidden;
                                            let v = this.settings.exclude_hidden;
                                            this.save_settings_patch(json!({ "excludeHidden": v }));
                                            this.trigger_search(cx);
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-system",
                                            i18n::tr_zh("排除系统文件"),
                                            self.settings.exclude_system,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.exclude_system = !this.settings.exclude_system;
                                            let v = this.settings.exclude_system;
                                            this.save_settings_patch(json!({ "excludeSystem": v }));
                                            this.trigger_search(cx);
                                        })),
                                    ),
                            ),
                    )
                    // 4. 自定义排除目录（手动输入回车 + 系统目录选择双入口）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .p(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt(
                                                "自定义排除目录 ({{count}}/{{max}})",
                                                &[
                                                    ("count", &self.settings.custom_excluded_paths.len().to_string()),
                                                    ("max", &EXCLUDED_PATHS_MAX_ITEMS.to_string()),
                                                ],
                                            )),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                h_dir()
                                                    .id("prefs-excl-browse")
                                                    .h(px(24.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.0))
                                                    .rounded(px(5.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.browse_exclude_folder_for_settings(cx);
                                                    }))
                                                    .child(lucide_svg("folder-plus", 11.5).text_color(pal.accent_text))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(i18n::tr_zh("选择目录…")),
                                                    ),
                                            )
                                            .when(!self.settings.custom_excluded_paths.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .id("prefs-excl-clear")
                                                        .h(px(24.0))
                                                        .px(px(7.0))
                                                        .rounded(px(5.0))
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.settings.custom_excluded_paths.clear();
                                                            this.save_settings_patch(json!({ "customExcludedPaths": [] }));
                                                            this.trigger_search(cx);
                                                        }))
                                                        .child(i18n::t("common.clear")),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.excl_folder_input).cleanable(true)))
                                    .child(
                                        div()
                                            .id("prefs-excl-add-manual")
                                            .flex_shrink_0()
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .rounded(px(6.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_excluded_folder_from_input(window, cx);
                                            }))
                                            .child(i18n::t("common.add")),
                                    ),
                            )
                            .child(if self.settings.custom_excluded_paths.is_empty() {
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh(
                                        "未添加排除目录；也可在搜索结果右键「排除所在文件夹」随时加入",
                                    ))
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .children(self.settings.custom_excluded_paths.iter().enumerate().map(|(i, p)| {
                                        let p_rem = p.clone();
                                        h_dir()
                                            .id(SharedString::from(format!("prefs-excl-item-{i}")))
                                            .h(px(24.0))
                                            .px(px(7.0))
                                            .gap(px(5.0))
                                            .rounded(px(5.0))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .child(
                                                div()
                                                    .max_w(px((card_w - 110.0).max(160.0)))
                                                    .truncate()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(p)),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("prefs-excl-rm-{i}")))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_excluded_folder(&p_rem, cx);
                                                    }))
                                                    .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            "bookmarks" => {
                // 合并本机发现的浏览器与用户手动排除表，确保已排除浏览器始终可见且可一键恢复
                let mut browser_rows: Vec<(String, usize)> = self.settings.discovered_bookmark_browsers.clone();
                for ex_b in &self.settings.excluded_bookmark_browsers {
                    if !browser_rows
                        .iter()
                        .any(|(b, _)| b.eq_ignore_ascii_case(ex_b))
                    {
                        browser_rows.push((ex_b.clone(), 0));
                    }
                }
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    // 1. 常规搜索混排开关（Inset Grouped Switch 卡片）
                    .child(
                        inset_grouped_card(pal).child(
                            inset_switch_row(
                                "prefs-bm-mix-general",
                                i18n::tr_zh("常规搜索混排高置信浏览器书签"),
                                self.settings.include_bookmarks,
                                false,
                                pal,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings.include_bookmarks = !this.settings.include_bookmarks;
                                let v = this.settings.include_bookmarks;
                                if v {
                                    this.settings
                                        .disabled_result_types
                                        .retain(|x| x != "bookmark");
                                } else if !this
                                    .settings
                                    .disabled_result_types
                                    .iter()
                                    .any(|x| x == "bookmark")
                                {
                                    this.settings
                                        .disabled_result_types
                                        .push("bookmark".to_string());
                                }
                                this.save_settings_patch(json!({
                                    "includeBookmarks": v,
                                    "disabledResultTypes": this.settings.disabled_result_types,
                                }));
                                this.trigger_search(cx);
                            })),
                        ),
                    )
                    // 2. 按浏览器来源开关（点击启用/隐藏整套浏览器书签）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .p(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .child(i18n::tr_zh("按浏览器来源过滤（点击切换启用/隐藏）")),
                                    )
                                    .when(!self.settings.excluded_bookmark_browsers.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .id("prefs-bm-browsers-restore")
                                                .flex_shrink_0()
                                                .h(px(22.0))
                                                .px(px(7.0))
                                                .rounded(px(5.0))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.accent_text)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings.excluded_bookmark_browsers.clear();
                                                    this.save_settings_patch(json!({ "excludedBookmarkBrowsers": [] }));
                                                    this.action_notice = Some(i18n::tr_zh_str("已恢复全部浏览器书签来源"));
                                                    this.trigger_search(cx);
                                                }))
                                                .child(i18n::tr_zh("全部恢复")),
                                        )
                                    }),
                            )
                            .child(if browser_rows.is_empty() {
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh(
                                        "暂未扫描到本地浏览器书签；切换至「书签」分类后自动发现本机 Edge / Chrome / Brave / Firefox",
                                    ))
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .children(browser_rows.into_iter().enumerate().map(|(i, (browser, count))| {
                                        let is_excluded = self
                                            .settings
                                            .excluded_bookmark_browsers
                                            .iter()
                                            .any(|x| x.eq_ignore_ascii_case(&browser));
                                        let b_toggle = browser.clone();
                                        let count_label = if count > 0 {
                                            ltr_isolate(&format!("{browser} · {count}"))
                                        } else {
                                            ltr_isolate(&browser)
                                        };
                                        h_dir()
                                            .id(SharedString::from(format!("prefs-bm-browser-{i}")))
                                            .h(px(29.0))
                                            .px(px(9.0))
                                            .gap(px(6.0))
                                            .rounded(px(R_CONTROL))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if is_excluded { pal.control_track } else { pal.surface_bg })
                                            .border_1()
                                            .border_color(if is_excluded { pal.border_hairline } else { pal.border_subtle })
                                            .hover(|s| s.bg(pal.wash))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_excluded_bookmark_browser(&b_toggle, cx);
                                            }))
                                            .child(
                                                lucide_svg(
                                                    if is_excluded { "eye-off" } else { "globe" },
                                                    12.0,
                                                )
                                                .text_color(if is_excluded { pal.text_muted } else { pal.accent_text }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if is_excluded { pal.text_muted } else { pal.text_primary })
                                                    .child(count_label),
                                            )
                                            .when(is_excluded, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh("(已隐藏)")),
                                                )
                                            })
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // 3. 按书签文件夹排除（支持 `文件夹路径` 或 `Browser:文件夹路径`）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .p(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_fmt(
                                                "排除的书签文件夹 ({{count}})",
                                                &[("count", &self.settings.excluded_bookmark_folders.len().to_string())],
                                            )),
                                    )
                                    .when(!self.settings.excluded_bookmark_folders.is_empty(), |r| {
                                        r.child(
                                            div()
                                                .id("prefs-bm-folders-clear")
                                                .flex_shrink_0()
                                                .h(px(22.0))
                                                .px(px(7.0))
                                                .rounded(px(5.0))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(pal.text_muted)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.settings.excluded_bookmark_folders.clear();
                                                    this.save_settings_patch(json!({ "excludedBookmarkFolders": [] }));
                                                    this.action_notice = Some(i18n::tr_zh_str("已清空排除的书签文件夹"));
                                                    this.trigger_search(cx);
                                                }))
                                                .child(i18n::t("common.clear")),
                                        )
                                    }),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.bm_folder_exclude_input).cleanable(true)))
                                    .child(
                                        div()
                                            .id("prefs-bm-folder-add")
                                            .flex_shrink_0()
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .rounded(px(6.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_excluded_bookmark_folder_from_input(window, cx);
                                            }))
                                            .child(i18n::tr_zh("添加排除")),
                                    ),
                            )
                            .child(if self.settings.excluded_bookmark_folders.is_empty() {
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh(
                                        "提示：支持填写「书签栏/工作」或「Edge:临时收藏」，也可在书签结果右键一键排除",
                                    ))
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .flex_wrap()
                                    .gap(px(5.0))
                                    .children(self.settings.excluded_bookmark_folders.iter().enumerate().map(|(i, rule)| {
                                        let rule_rm = rule.clone();
                                        h_dir()
                                            .id(SharedString::from(format!("prefs-bm-fld-{i}")))
                                            .h(px(24.0))
                                            .px(px(7.0))
                                            .gap(px(5.0))
                                            .rounded(px(5.0))
                                            .bg(pal.control_track)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .child(
                                                div()
                                                    .max_w(px((card_w - 110.0).max(160.0)))
                                                    .truncate()
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(rule)),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("prefs-bm-fld-rm-{i}")))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.remove_excluded_bookmark_folder(&rule_rm, cx);
                                                    }))
                                                    .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                                            )
                                    }))
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            "formats" => {
                let total_builtin: usize = SEARCH_CONTENT_FORMAT_CATEGORIES
                    .iter()
                    .map(|cat| cat.extensions.len())
                    .sum();
                let enabled_builtin: usize = SEARCH_CONTENT_FORMAT_CATEGORIES
                    .iter()
                    .flat_map(|cat| cat.extensions.iter())
                    .filter(|ext| {
                        !self
                            .settings
                            .disabled_content_formats
                            .iter()
                            .any(|d| d.eq_ignore_ascii_case(ext))
                    })
                    .count();
                let all_cats_expanded =
                    self.prefs_expanded_format_cats.len() >= SEARCH_CONTENT_FORMAT_CATEGORIES.len();
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    // 顶部说明 + 全部展开/收起 + 重置格式
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("支持的全文格式")),
                                    )
                                    .child(
                                        div()
                                            .px(px(5.5))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.accent_soft)
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent_text)
                                            .child(ltr_isolate(&format!(
                                                "content: {enabled_builtin}/{total_builtin}"
                                            ))),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .id("prefs-fmt-toggle-expand-all")
                                            .h(px(22.0))
                                            .px(px(7.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.accent_text)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if all_cats_expanded {
                                                    this.prefs_expanded_format_cats.clear();
                                                } else {
                                                    for cat in SEARCH_CONTENT_FORMAT_CATEGORIES {
                                                        this.prefs_expanded_format_cats.insert(cat.id);
                                                    }
                                                }
                                                cx.notify();
                                            }))
                                            .child(if all_cats_expanded {
                                                i18n::t_or("changelog.collapseAll", "全部收起", "Collapse all")
                                            } else {
                                                i18n::t_or("changelog.expandAll", "全部展开", "Expand all")
                                            }),
                                    )
                                    .child(
                                        div()
                                            .id("prefs-fmt-reset")
                                            .h(px(22.0))
                                            .px(px(7.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.disabled_content_formats.clear();
                                                this.settings.custom_content_formats.clear();
                                                this.save_settings_patch(json!({
                                                    "disabledContentFormats": [],
                                                    "customContentFormats": [],
                                                    "uiPreferences": {
                                                        "disabledContentFormats": [],
                                                        "customContentFormats": []
                                                    }
                                                }));
                                                this.action_notice = Some(i18n::tr_zh_str(
                                                    "已恢复全部 153 种内置全文检索格式",
                                                ));
                                                cx.notify();
                                            }))
                                            .child(i18n::tr_zh("重置默认")),
                                    ),
                            ),
                    )
                    // 4 大分类折叠手风琴（带分类级开关 + 精确计数，彻底告别铺屏挤截断）
                    .children(SEARCH_CONTENT_FORMAT_CATEGORIES.iter().map(|cat| {
                        let gid = cat.id;
                        let glabel_key = cat.label_key;
                        let gicon = cat.icon_id;
                        let exts = cat.extensions;
                        let enabled_cnt = exts
                            .iter()
                            .filter(|ext| {
                                !self
                                    .settings
                                    .disabled_content_formats
                                    .iter()
                                    .any(|d| d.eq_ignore_ascii_case(ext))
                            })
                            .count();
                        let cat_any_on = enabled_cnt > 0;
                        let is_expanded = self.prefs_expanded_format_cats.contains(gid);
                        v_flex()
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(9.0))
                                    .py(px(7.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .id(SharedString::from(format!("prefs-fmt-cat-head-{gid}")))
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if this.prefs_expanded_format_cats.contains(gid) {
                                                    this.prefs_expanded_format_cats.remove(gid);
                                                } else {
                                                    this.prefs_expanded_format_cats.insert(gid);
                                                }
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg(
                                                    if is_expanded { "chevron-down" } else { icon_chevron_forward() },
                                                    13.0,
                                                )
                                                .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .size(px(22.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(5.5))
                                                    .bg(pal.accent_soft)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(lucide_svg(gicon, 12.0).text_color(pal.accent_text)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .truncate()
                                                    .child(i18n::t(glabel_key)),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(6.0))
                                                    .py(px(0.5))
                                                    .rounded(px(99.0))
                                                    .bg(pal.control_track)
                                                    .font_family(cached_mono_font_family())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(ltr_isolate(&format!("{enabled_cnt} / {}", exts.len()))),
                                            ),
                                    )
                                    // 分类级一键启停胶囊开关
                                    .child(
                                        h_dir()
                                            .id(SharedString::from(format!("prefs-fmt-cat-toggle-{gid}")))
                                            .flex_shrink_0()
                                            .w(px(34.0))
                                            .h(px(19.0))
                                            .p(px(2.0))
                                            .rounded(px(99.0))
                                            .items_center()
                                            .justify_end()
                                            .when(!cat_any_on, |el| el.justify_start())
                                            .cursor_pointer()
                                            .bg(if cat_any_on { pal.accent } else { pal.control_track })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_content_format_category(exts, !cat_any_on, cx);
                                            }))
                                            .child(
                                                div()
                                                    .size(px(15.0))
                                                    .rounded(px(99.0))
                                                    .bg(gpui_kit::white()),
                                            ),
                                    ),
                            )
                            .when(is_expanded, |card| {
                                card.child(
                                    h_dir()
                                        .flex_wrap()
                                        .gap(px(4.5))
                                        .px(px(9.0))
                                        .pb(px(9.0))
                                        .pt(px(4.0))
                                        .border_t_1()
                                        .border_color(pal.border_hairline)
                                        .children(exts.iter().map(|&ext| {
                                            let disabled = self
                                                .settings
                                                .disabled_content_formats
                                                .iter()
                                                .any(|e| e.eq_ignore_ascii_case(ext));
                                            let ext_s = ext.to_string();
                                            h_dir()
                                                .id(SharedString::from(format!("prefs-fmt-{gid}-{ext}")))
                                                .h(px(23.0))
                                                .px(px(7.0))
                                                .gap(px(4.5))
                                                .rounded(px(5.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .bg(if disabled { pal.control_track } else { pal.surface_bg })
                                                .border_1()
                                                .border_color(if disabled { pal.border_hairline } else { pal.accent_border })
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.toggle_content_format(&ext_s, cx);
                                                }))
                                                .child(
                                                    div()
                                                        .size(px(5.5))
                                                        .rounded(px(99.0))
                                                        .bg(if disabled { pal.text_muted } else { pal.accent }),
                                                )
                                                .child(
                                                    div()
                                                        .font_family(cached_mono_font_family())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(if disabled { pal.text_muted } else { pal.text_primary })
                                                        .child(ltr_isolate(&format!(".{ext}"))),
                                                )
                                        })),
                                )
                            })
                    }))
                    // 用户自定义格式区（批量输入 + 独立启停 + 删除）
                    .child(
                        v_flex()
                            .gap(px(7.0))
                            .p(px(9.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("sparkles", 12.5).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::tr_zh("自定义扩展格式")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt(
                                                "{{count}} 项",
                                                &[("count", &self.settings.custom_content_formats.len().to_string())],
                                            )),
                                    ),
                            )
                            .when(!self.settings.custom_content_formats.is_empty(), |col| {
                                col.child(
                                    h_dir()
                                        .flex_wrap()
                                        .gap(px(5.0))
                                        .children(self.settings.custom_content_formats.iter().enumerate().map(|(i, ext)| {
                                            let disabled = self
                                                .settings
                                                .disabled_content_formats
                                                .iter()
                                                .any(|d| d.eq_ignore_ascii_case(ext));
                                            let ext_toggle = ext.clone();
                                            let ext_rm = ext.clone();
                                            h_dir()
                                                .id(SharedString::from(format!("prefs-cfmt-{i}")))
                                                .h(px(24.0))
                                                .px(px(7.0))
                                                .gap(px(5.0))
                                                .rounded(px(5.0))
                                                .bg(if disabled { pal.control_track } else { pal.accent_soft })
                                                .border_1()
                                                .border_color(if disabled { pal.border_hairline } else { pal.accent_border })
                                                .items_center()
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("prefs-cfmt-tg-{i}")))
                                                        .cursor_pointer()
                                                        .font_family(cached_mono_font_family())
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(if disabled { pal.text_muted } else { pal.accent_text })
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.toggle_content_format(&ext_toggle, cx);
                                                        }))
                                                        .child(ltr_isolate(&format!(".{ext}"))),
                                                )
                                                .child(
                                                    div()
                                                        .id(SharedString::from(format!("prefs-cfmt-rm-{i}")))
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.remove_custom_content_format(&ext_rm, cx);
                                                        }))
                                                        .child(lucide_svg("x", 10.5).text_color(pal.text_muted)),
                                                )
                                        })),
                                )
                            })
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(div().flex_1().min_w_0().child(Input::new(&self.custom_fmt_input).cleanable(true)))
                                    .child(
                                        div()
                                            .id("prefs-fmt-add-custom")
                                            .flex_shrink_0()
                                            .h(px(28.0))
                                            .px(px(10.0))
                                            .rounded(px(6.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.add_custom_content_format_from_input(window, cx);
                                            }))
                                            .child(i18n::tr_zh("添加后缀")),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("支持用逗号或空格一次批量添加多个后缀，回车即可保存")),
                            ),
                    )
                    .into_any_element()
            }
            _ => {
                // 默认 Tab: "view" (视图与检索体验，完整补齐原版设置项并移除冗余窗口预设)
                let cur_name_w = self.columns_config.width_for_col(&TableColId::Builtin(SearchColumn::Name));
                let cur_path_w = self.columns_config.width_for_col(&TableColId::Builtin(SearchColumn::Path));
                let quick_cols: &[SearchColumn] = &[
                    SearchColumn::Name,
                    SearchColumn::Path,
                    SearchColumn::Size,
                    SearchColumn::Extension,
                    SearchColumn::RunCount,
                    SearchColumn::DateModified,
                    SearchColumn::DateCreated,
                ];
                v_flex()
                    .w_full()
                    .gap(px(10.0))
                    // 1. 默认检索模式（默认极速文件名，仅显式指定时才扫正文）
                    .child(
                        v_flex()
                            .gap(px(4.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("默认检索模式")),
                                    )
                                    .child(
                                        segmented_track(pal).children(
                                            [
                                                ("name", i18n::tr_zh_str("仅文件名")),
                                                ("both", i18n::tr_zh_str("同步扫正文")),
                                                ("content", i18n::tr_zh_str("仅全文")),
                                            ]
                                            .into_iter()
                                            .map(|(id, lbl)| {
                                                segmented_item(
                                                    SharedString::from(format!("prefs-mode-{id}")),
                                                    lbl,
                                                    self.search_mode == id,
                                                    23.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.set_search_mode(id, window, cx);
                                                }))
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(match self.search_mode {
                                        "both" => i18n::tr_zh(
                                            "每次输入同时扫描文档正文（磁盘 I/O 较慢，仅建议深度文档检索时临时开启）",
                                        ),
                                        "content" => i18n::tr_zh("专注穿透检索文档、表格、PDF、代码与图纸正文"),
                                        _ => i18n::tr_zh(
                                            "推荐：<5ms 极速检索文件名、应用、系统设置与书签；搜正文可点「全文」/「搜正文」或输入 content:",
                                        ),
                                    }),
                            ),
                    )
                    // 2. 未输入时显示（高频启动体验前置：全部文件 vs 快捷启动页 + 条件子开关）
                    .child({
                        let empty_all_on = self.settings.empty_query_show_all;
                        v_flex()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("未输入时显示")),
                                    )
                                    .child(
                                        segmented_track(pal)
                                            .child(
                                                segmented_item(
                                                    SharedString::from("prefs-empty-mode-all"),
                                                    i18n::tr_zh("全部文件"),
                                                    empty_all_on,
                                                    23.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !this.settings.empty_query_show_all {
                                                        this.settings.empty_query_show_all = true;
                                                        this.local_empty_query_override = Some((true, Instant::now()));
                                                        this.save_settings_patch(json!({ "uiPreferences": { "emptyQueryShowAll": true } }));
                                                        this.trigger_search(cx);
                                                    }
                                                })),
                                            )
                                            .child(
                                                segmented_item(
                                                    SharedString::from("prefs-empty-mode-start"),
                                                    i18n::tr_zh("快捷启动页"),
                                                    !empty_all_on,
                                                    23.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.settings.empty_query_show_all {
                                                        this.settings.empty_query_show_all = false;
                                                        this.local_empty_query_override = Some((false, Instant::now()));
                                                        this.save_settings_patch(json!({ "uiPreferences": { "emptyQueryShowAll": false } }));
                                                        this.trigger_search(cx);
                                                    }
                                                })),
                                            ),
                                    ),
                            )
                            .when(!empty_all_on, |col| {
                                col.child(
                                    inset_grouped_card(pal)
                                        .child(
                                            inset_switch_row(
                                                "prefs-toggle-home-pinned",
                                                i18n::tr_zh("启动页显示固定搜索"),
                                                self.settings.show_pinned_on_empty,
                                                false,
                                                pal,
                                            )
                                            .tooltip(|w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                                    "清空搜索框时在快捷启动页直接展示固定常用搜索",
                                                ))
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.show_pinned_on_empty =
                                                    !this.settings.show_pinned_on_empty;
                                                let v = this.settings.show_pinned_on_empty;
                                                this.save_settings_patch(
                                                    json!({ "uiPreferences": { "showPinnedOnEmpty": v } }),
                                                );
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            inset_switch_row(
                                                "prefs-toggle-home-history",
                                                i18n::tr_zh("启动页显示搜索历史"),
                                                self.settings.show_history_on_empty,
                                                true,
                                                pal,
                                            )
                                            .tooltip(|w, cx| {
                                                gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                                    "清空搜索框时在快捷启动页直接展示最近搜索历史",
                                                ))
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings.show_history_on_empty =
                                                    !this.settings.show_history_on_empty;
                                                let v = this.settings.show_history_on_empty;
                                                this.save_settings_patch(
                                                    json!({ "uiPreferences": { "showHistoryOnEmpty": v } }),
                                                );
                                                cx.notify();
                                            })),
                                        ),
                                )
                            })
                    })
                    // 3. 7 类搜索结果来源排序顺序（默认：应用 -> 系统设置与命令 -> 快捷方式 -> 文件夹 -> 文件 -> 书签 -> 网页搜索）
                    .child(self.render_result_type_order_section(pal, cx))
                    .child(flat_divider(pal))
                    // 4. 检索与交互偏好（「匹配完整路径」置顶为第 1 项）
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("检索与交互偏好")),
                            )
                            .child(
                                inset_grouped_card(pal)
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-match-path",
                                            i18n::tr_zh("匹配完整路径"),
                                            self.settings.match_path,
                                            false,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.match_path = !this.settings.match_path;
                                            let v = this.settings.match_path;
                                            this.save_settings_patch(json!({ "matchPath": v }));
                                            this.trigger_search(cx);
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-inline-snip",
                                            i18n::tr_zh("行内展开多行全文代码块"),
                                            self.settings.show_inline_snippets,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.show_inline_snippets =
                                                !this.settings.show_inline_snippets;
                                            let v = this.settings.show_inline_snippets;
                                            this.save_settings_patch(
                                                json!({ "uiPreferences": { "showInlineSnippets": v } }),
                                            );
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-pinyin",
                                            i18n::tr_zh("拼音首字母与全拼"),
                                            self.settings.pinyin_enabled,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.pinyin_enabled = !this.settings.pinyin_enabled;
                                            let v = this.settings.pinyin_enabled;
                                            this.save_settings_patch(json!({ "pinyinEnabled": v }));
                                            this.trigger_search(cx);
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-case",
                                            i18n::t_or("searchPage.caseTitle", "区分大小写", "Case sensitive"),
                                            self.settings.case_sensitive,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.case_sensitive = !this.settings.case_sensitive;
                                            let v = this.settings.case_sensitive;
                                            this.save_settings_patch(json!({ "caseSensitive": v }));
                                            this.trigger_search(cx);
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-auto-scope",
                                            i18n::tr_zh("自动限定当前活动文件夹"),
                                            self.settings.auto_scope_active_folder,
                                            true,
                                            pal,
                                        )
                                        .tooltip(|w, cx| {
                                            gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                                                "在资源管理器或第三方文件管理器前台呼出搜索时，自动挂载当前文件夹作用域胶囊",
                                            ))
                                            .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.auto_scope_active_folder =
                                                !this.settings.auto_scope_active_folder;
                                            let v = this.settings.auto_scope_active_folder;
                                            this.save_settings_patch(json!({ "autoScopeActiveFolder": v }));
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        inset_switch_row(
                                            "prefs-toggle-hide-open",
                                            i18n::tr_zh("打开结果后自动隐藏"),
                                            self.settings.hide_on_open,
                                            true,
                                            pal,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings.hide_on_open = !this.settings.hide_on_open;
                                            let v = this.settings.hide_on_open;
                                            this.save_settings_patch(json!({ "hideOnOpen": v }));
                                            cx.notify();
                                        })),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 5. 行高密度 + 文件图标风格
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t("search.density")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("compact", i18n::t_str("search.densityCompact")),
                                        ("standard", i18n::t_str("search.densityStandard")),
                                        ("comfortable", i18n::t_str("search.densityComfortable")),
                                    ]
                                    .into_iter()
                                    .map(|(id, lbl)| {
                                        segmented_item(
                                            SharedString::from(format!("prefs-dens-{id}")),
                                            lbl,
                                            self.settings.density == id,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_density(id, cx);
                                        }))
                                    }),
                                ),
                            ),
                    )
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::t("search.iconStyle")),
                            )
                            .child(
                                segmented_track(pal).children(
                                    [
                                        ("native", i18n::t_str("search.iconStyleNative")),
                                        ("vector", i18n::t_str("search.iconStyleVector")),
                                    ]
                                    .into_iter()
                                    .map(|(id, lbl)| {
                                        segmented_item(
                                            SharedString::from(format!("prefs-ico-{id}")),
                                            lbl,
                                            self.settings.icon_style == id,
                                            23.0,
                                            pal,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.settings.icon_style = id.to_string();
                                            this.save_settings_patch(json!({ "iconStyle": id }));
                                            cx.notify();
                                        }))
                                    }),
                                ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 4. 快捷可见列勾选 + 名称:路径列宽比例（1:1 复刻原版最常用能力）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("可见列与列宽比例")),
                                    )
                                    .child(
                                        h_dir()
                                            .id("prefs-v2-columns-mgr")
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .gap(px(4.0))
                                            .rounded(px(4.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.prefs_drawer_open = false;
                                                this.open_column_manager_modal(cx);
                                            }))
                                            .child(lucide_svg("columns-3", 11.5).text_color(pal.accent_text))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent_text)
                                                    .child(i18n::tr_zh("管理 48+ 扩展列…")),
                                            ),
                                    ),
                            )
                            .child({
                                // 等宽 3 列高克制中性复选网格（彻底消灭犬牙交错的大面积蓝底药丸墙）
                                let mut grid = v_flex().w_full().gap(px(5.0));
                                for chunk in quick_cols.chunks(3) {
                                    let mut row = h_dir().w_full().gap(px(5.0));
                                    for &col in chunk {
                                        let col_id = TableColId::Builtin(col);
                                        let visible = self.columns_config.is_visible(col);
                                        let required = col_id.is_required();
                                        let c_toggle = col_id.clone();
                                        row = row.child(
                                            neutral_checkbox_tile(
                                                SharedString::from(format!("prefs-qcol-{:?}", col)),
                                                col.label_zh(),
                                                visible,
                                                required,
                                                pal,
                                            )
                                            .flex_1()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if !required {
                                                    this.columns_config.toggle_col(&c_toggle);
                                                    this.columns_config.save_to_default_path();
                                                    cx.notify();
                                                }
                                            })),
                                        );
                                    }
                                    for _ in chunk.len()..3 {
                                        row = row.child(div().flex_1().min_w_0());
                                    }
                                    grid = grid.child(row);
                                }
                                grid
                            })
                            .child(
                                h_dir()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(6.0))
                                    .pt(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child({
                                                let ratio = format!("{:.0}px : {:.0}px", cur_name_w, cur_path_w);
                                                i18n::tr_zh_fmt(
                                                    "名称 / 路径占比 ({{ratio}})",
                                                    &[("ratio", ratio.as_str())],
                                                )
                                            }),
                                    )
                                    .child(
                                        segmented_track(pal).children(
                                            [
                                                ("narrow", i18n::tr_zh_str("窄名宽径"), 210.0f32, 460.0f32),
                                                ("balanced", i18n::tr_zh_str("均衡"), 270.0f32, 360.0f32),
                                                ("wide", i18n::tr_zh_str("宽名"), 360.0f32, 280.0f32),
                                            ]
                                            .into_iter()
                                            .map(|(pid, plbl, nw, pw)| {
                                                let active = (cur_name_w - nw).abs() < 35.0;
                                                segmented_item(
                                                    SharedString::from(format!("prefs-col-ratio-{pid}")),
                                                    plbl,
                                                    active,
                                                    22.0,
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.apply_name_path_width_preset(nw, pw, cx);
                                                }))
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 5. 极简窗口位置管理（首次自适应舒适尺寸，后续永久记忆用户自由拖拽）
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(6.0))
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .flex_wrap()
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("窗口位置与大小")),
                                    )
                                    .child(
                                        div()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.control_track)
                                            .font_family(cached_mono_font_family())
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(if is_max {
                                                i18n::tr_zh("已最大化")
                                            } else if let Some((w, h)) = cur_win_size {
                                                let dim = format!("{:.0}×{:.0}", w, h);
                                                i18n::tr_zh_fmt("{{dim}} · 自动记忆", &[("dim", dim.as_str())])
                                            } else {
                                                i18n::tr_zh("自适应 · 自动记忆")
                                            }),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("prefs-win-reset-pos")
                                    .h(px(24.0))
                                    .px(px(7.0))
                                    .gap(px(4.0))
                                    .rounded(px(5.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.reset_search_window_placement_async(cx);
                                    }))
                                    .child(lucide_svg("rotate-ccw", 11.0).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent_text)
                                            .child(i18n::tr_zh("重置自适应居中")),
                                    ),
                            ),
                    )
                    .into_any_element()
            }
        };

        div()
            .id("search-prefs-popover-backdrop")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.result_order_drag = None;
                this.prefs_drawer_open = false;
                this.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, _, window, cx| {
                this.result_order_drag = None;
                this.prefs_drawer_open = false;
                this.query_input.update(cx, |st, cx| st.focus(window, cx));
                cx.notify();
            }))
            // 双保险防丢事件：即便遮罩挂载前同一帧出现移动/松手，也能完整转发至 7 类排序拖拽状态机
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.result_order_drag.is_some() {
                    this.handle_result_order_drag_move(ev, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    if this.result_order_drag.is_some() {
                        this.finish_result_order_drag(cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                    if this.result_order_drag.is_some() {
                        this.finish_result_order_drag(cx);
                    }
                }),
            )
            .child(
                v_flex()
                    .id("search-prefs-popover-card")
                    .absolute()
                    .top(px(44.0))
                    .when(!rtl, |d| d.right(px(12.0)))
                    .when(rtl, |d| d.left(px(12.0)))
                    .w(px(card_w))
                    .max_h(px(max_card_h))
                    .rounded(px(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if this.result_order_drag.is_some() {
                            this.handle_result_order_drag_move(ev, cx);
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _ev: &MouseUpEvent, _, cx| {
                            if this.result_order_drag.is_some() {
                                this.finish_result_order_drag(cx);
                            }
                        }),
                    )
                    // 顶部标题栏
                    .child(
                        h_dir()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(12.0))
                            .py(px(9.0))
                            .items_center()
                            .justify_between()
                            .border_b_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(lucide_svg("sliders-horizontal", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("搜索设置")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        h_dir()
                                            .id("prefs-v2-reset-all")
                                            .h(px(24.0))
                                            .px(px(7.0))
                                            .gap(px(4.0))
                                            .rounded(px(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.reset_all_view_preferences(window, cx);
                                            }))
                                            .child(lucide_svg("rotate-ccw", 11.0).text_color(pal.text_muted))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("恢复默认")),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("prefs-v2-close")
                                            .size(px(24.0))
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.result_order_drag = None;
                                                this.prefs_drawer_open = false;
                                                this.query_input.update(cx, |st, cx| st.focus(window, cx));
                                                cx.notify();
                                            }))
                                            .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                                    ),
                            ),
                    )
                    // 5-Tab 导航栏
                    .child(
                        h_dir()
                            .w_full()
                            .flex_shrink_0()
                            .px(px(10.0))
                            .py(px(7.0))
                            .gap(px(4.0))
                            .bg(pal.control_track)
                            .border_b_1()
                            .border_color(pal.border_hairline)
                            .children(PREFS_POPOVER_TABS.iter().map(|&(tid, _, ticon)| {
                                let selected = active_tab == tid;
                                let tlabel = prefs_popover_tab_label(tid);
                                let tlabel_tip = tlabel.clone();
                                let extra_badge = if tid == "bookmarks" {
                                    let ex_cnt = self.settings.excluded_bookmark_browsers.len()
                                        + self.settings.excluded_bookmark_folders.len();
                                    if ex_cnt > 0 { Some(ex_cnt) } else { None }
                                } else if tid == "index" && !self.settings.custom_excluded_paths.is_empty() {
                                    Some(self.settings.custom_excluded_paths.len())
                                } else {
                                    None
                                };
                                h_dir()
                                    .id(SharedString::from(format!("prefs-pop-tab-{tid}")))
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(27.0))
                                    .px(px(6.0))
                                    .gap(px(4.0))
                                    .rounded(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if selected {
                                        pal.surface_bg
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        pal.border_subtle
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .when(!selected, |el| el.hover(|s| s.bg(pal.wash)))
                                    .tooltip(move |w, cx| {
                                        gpui_kit::component::tooltip::Tooltip::new(tlabel_tip.clone())
                                            .build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.prefs_active_tab = tid;
                                        this.prefs_scroll_handle.set_offset(point(px(0.0), px(0.0)));
                                        if tid == "bookmarks" {
                                            this.fetch_remote_settings(false, cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg(ticon, 12.0).text_color(if selected {
                                        pal.accent_text
                                    } else {
                                        pal.text_muted
                                    }))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if selected {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .truncate()
                                            .child(tlabel),
                                    )
                                    .when_some(extra_badge, |r, cnt| {
                                        r.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(4.5))
                                                .rounded(px(99.0))
                                                .bg(pal.accent_soft)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.accent_text)
                                                .child(cnt.to_string()),
                                        )
                                    })
                            })),
                    )
                    // 独立滚动画布 + 右侧原生可见滚动条（显式确定高度 h(body_max_h)，切换 5-Tab 零高度抖动且 100% 激活滚动条与滚轮）
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .h(px(body_max_h))
                            .overflow_hidden()
                            .child(
                                v_flex()
                                    .id("search-prefs-popover-body")
                                    .size_full()
                                    .pl(px(12.0))
                                    .pr(px(16.0))
                                    .pt(px(12.0))
                                    .pb(px(18.0))
                                    .overflow_y_scroll()
                                    .track_scroll(&self.prefs_scroll_handle)
                                    .child(tab_body),
                            )
                            .vertical_scrollbar(&self.prefs_scroll_handle),
                    ),
            )
    }
}

/// 计算搜索设置浮窗外框与可滚动正文区的确定最大高度（扣除顶部标题 44px + 5-Tab 栏 42px + 边框余量 4px）
fn compute_prefs_popover_heights(vp_h: f32) -> (f32, f32) {
    const PREFS_CHROME_H: f32 = 90.0;
    let max_card_h = (vp_h - 58.0).clamp(320.0, 740.0);
    let body_max_h = (max_card_h - PREFS_CHROME_H).max(180.0);
    (max_card_h, body_max_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_popover_body_max_height_is_bounded_for_scroll_activation() {
        for vp_h in [480.0_f32, 620.0, 780.0, 1080.0] {
            let (card_h, body_h) = compute_prefs_popover_heights(vp_h);
            assert!(card_h >= 320.0 && card_h <= 740.0);
            assert!(body_h >= 180.0);
            assert!(card_h - body_h >= 88.0);
        }
    }

    #[test]
    fn category_reorder_locks_all_and_moves_system_and_other_categories_cleanly() {
        let orig: Vec<String> = SEARCH_CATEGORIES.iter().map(|c| c.id.to_string()).collect();
        // 「全部」不可拖动
        assert!(reorder_category_order_list(&orig, "all", 2).is_none());
        // 将「系统」移到「应用」之前 (movable slot 0)
        let moved = reorder_category_order_list(&orig, "system", 0).expect("moved");
        assert_eq!(moved[0], "all");
        assert_eq!(moved[1], "system");
        assert_eq!(moved[2], "app");
        // 原位不动返回 None
        let idx = moved.iter().position(|x| x == "system").unwrap() - 1;
        assert!(reorder_category_order_list(&moved, "system", idx).is_none());
        assert!(reorder_category_order_list(&moved, "system", idx + 1).is_none());
    }

    #[test]
    fn syntax_autocomplete_suggests_and_applies_dates_sizes_and_bare_operators() {
        let dm = compute_syntax_completions("report dm:").expect("dm presets");
        assert_eq!(dm.token_start_byte, 7);
        assert!(dm.items.iter().any(|i| i.display_token == "dm:today"));
        assert!(dm.items.iter().any(|i| i.display_token == "dm:lastweek"));
        let applied = apply_syntax_completion_to_query("report dm:", &dm, &dm.items[0]);
        assert_eq!(applied, "report dm:today ");

        let dm_partial = compute_syntax_completions("dm:la").expect("dm partial");
        assert!(dm_partial.items.iter().any(|i| i.display_token == "dm:lastweek"));
        assert!(dm_partial.items.iter().any(|i| i.display_token == "dm:lastmonth"));

        // 完整输入完成后自动收起补全条，避免挡视线
        assert!(compute_syntax_completions("dm:today").is_none());
        assert!(compute_syntax_completions("dm:today ").is_none());

        let sz = compute_syntax_completions("size:>").expect("size presets");
        assert!(sz.items.iter().any(|i| i.display_token == "size:>100mb"));

        let zh = compute_syntax_completions("创建日期：").expect("zh fullwidth colon");
        assert!(zh.items.iter().any(|i| i.display_token == "创建日期:today"));

        let bare = compute_syntax_completions(":").expect("bare operator menu");
        assert!(bare.items.iter().any(|i| i.display_token == "dm:"));
        assert!(bare.items.iter().any(|i| i.display_token == "depth:"));
    }

    #[test]
    fn content_format_groups_cover_full_153_extensions_without_duplicates() {
        let mut seen = std::collections::HashSet::new();
        let mut total = 0usize;
        for cat in SEARCH_CONTENT_FORMAT_CATEGORIES {
            for &ext in cat.extensions {
                assert!(seen.insert(ext), "duplicate content format extension: {ext}");
                total += 1;
            }
        }
        assert!(total >= 153, "expected >=153 built-in content formats, got {total}");
        for must_have in ["ch", "pld", "prc", "fnc", "trg", "ofd", "wgsl", "json5", "xmind", "dwg", "cdr", "wps", "et", "dps"] {
            assert!(seen.contains(must_have), "missing expected content format .{must_have}");
        }
    }

    #[test]
    fn parse_browsed_folder_path_handles_bare_string_and_object_payloads() {
        assert_eq!(
            parse_browsed_folder_path(&json!("  D:\\Work\\Cache  ")).as_deref(),
            Some("D:\\Work\\Cache")
        );
        assert_eq!(
            parse_browsed_folder_path(&json!({ "path": "C:\\Temp" })).as_deref(),
            Some("C:\\Temp")
        );
        assert_eq!(
            parse_browsed_folder_path(&json!({ "folder": "E:\\Media" })).as_deref(),
            Some("E:\\Media")
        );
        assert_eq!(parse_browsed_folder_path(&json!(null)), None);
        assert_eq!(parse_browsed_folder_path(&json!("   ")), None);
        assert_eq!(parse_browsed_folder_path(&json!({})), None);
    }
}
