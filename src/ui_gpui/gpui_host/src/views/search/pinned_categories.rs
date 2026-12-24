// ─────────────────────────────────────────────────────────────────────────────
// search/pinned_categories.rs — 常用固定项「自定义分类、拖拽归类与排序模式」子模块
//
// 核心能力：
//   1. 渐进式分类胶囊栏（0 分类零干扰，新建 >=1 分类自动展开「全部 | 分类们 | 未分类 | + 分类」）；
//   2. 分类胶囊支持左键水平拖拽调序、右键「重命名与配色 / 删除分类（保留固定项）」；
//   3. 支持将常用固定卡片直接拖到任意分类胶囊上跨分类归类；
//   4. 支持一键切换「手动排序 / 按使用频次」（每次打开卡片自动记录频次与最近启动时间）；
//   5. 支持从资源管理器直接拖入本地 .exe/.lnk/文件夹到常用固定区并自动归入当前分类。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::TYPE_SUBHEAD;

pub(super) const PINNED_CATEGORIES_MAX: usize = 24;
pub(super) const UNCATEGORIZED_FILTER_ID: &str = "__uncategorized__";
const CATEGORY_DRAG_THRESHOLD_PX: f32 = 6.0;
const EXTERNAL_DROP_DEDUP_WINDOW_MS: u64 = 160;
const PINNED_HIGHLIGHT_DURATION_MS: u64 = 2200;

/// 外部文件拖拽悬停全窗状态（Capture 阶段捕获，绕过 GPUI 0.3.16 `last_input_modality == Keyboard` 导致
/// `.drag_over`/`.on_drop` 哑火的缺陷，同时驱动全窗高亮与分类胶囊直拖归类）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingExternalDropState {
    pub paths: Vec<PathBuf>,
    /// 当光标悬停在某个具体分类胶囊上时记录目标分类 ID（`Some("")` 表示「未分类」，`Some(cid)` 表示对应分类）
    pub hover_category_id: Option<String>,
}

/// 原子防重闸门：防止同一次拖放释放瞬间被多层路由（如 OLE + Capture 兜底或 UIPI 竞态）重复消费
#[derive(Debug, Default)]
pub(super) struct ExternalDropDedupGate {
    last_fingerprint: Option<(Vec<String>, Instant)>,
}

impl ExternalDropDedupGate {
    /// 返回 `true` 表示放行消费；若在去重窗口内收到完全相同的规范化路径集合则返回 `false`
    pub(super) fn try_accept(&mut self, paths: &[PathBuf], now: Instant) -> bool {
        let mut fp: Vec<String> = paths
            .iter()
            .map(|p| super::pinned_items::normalize_pinned_target_key(&p.to_string_lossy()))
            .collect();
        fp.sort();
        if let Some((ref prev_fp, prev_at)) = self.last_fingerprint {
            if prev_fp == &fp
                && now.saturating_duration_since(prev_at)
                    < Duration::from_millis(EXTERNAL_DROP_DEDUP_WINDOW_MS)
            {
                return false;
            }
        }
        self.last_fingerprint = Some((fp, now));
        true
    }
}

/// 全窗外部拖放落点路由决策（单一事实源纯函数，便于单测全分支覆盖）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ExternalDropRoute {
    /// 添加/编辑本地启动项弹窗正处于打开态：优先将拖入目标填入弹窗表单
    FillEditorModal,
    /// 直接固定到启动页快速启动区（携带归属分类 ID，空串表示未分类）
    PinToQuickLaunch { category_id: String },
}

/// 纯策略路由函数：根据弹窗状态、显式胶囊落点、悬停胶囊与当前激活分类确定外部文件落点
pub(super) fn resolve_external_drop_route(
    editor_modal_open: bool,
    explicit_category_id: Option<&str>,
    hover_category_id: Option<&str>,
    active_category_id: &str,
) -> ExternalDropRoute {
    if editor_modal_open {
        return ExternalDropRoute::FillEditorModal;
    }
    let chosen = explicit_category_id.or(hover_category_id).unwrap_or(active_category_id);
    let category_id = if chosen.is_empty() || chosen == UNCATEGORIZED_FILTER_ID {
        String::new()
    } else {
        chosen.to_string()
    };
    ExternalDropRoute::PinToQuickLaunch { category_id }
}

/// 本次外部拖入解析与入库统计
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct DropIngestStats {
    pub added: usize,
    pub moved_existing: usize,
    pub skipped_existing: usize,
    pub skipped_limit: usize,
    pub skipped_invalid: usize,
}

pub(super) const CATEGORY_COLOR_PALETTE: [&str; 8] = [
    "#3B82F6", // 蓝
    "#10B981", // 绿
    "#F59E0B", // 琥珀
    "#EF4444", // 红
    "#8B5CF6", // 紫
    "#EC4899", // 粉
    "#06B6D4", // 青
    "#64748B", // 石板灰
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinnedCategory {
    pub id: String,
    pub name: String,
    pub color: String,
}

#[derive(Debug, Clone)]
pub(super) struct PinnedCategoryDrag {
    pub category_id: String,
    pub src_idx: usize,
    pub hover_idx: usize,
    pub start_x: f32,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
}

impl PinnedCategoryDrag {
    pub(super) fn start(category_id: String, src_idx: usize, x: f32, y: f32) -> Self {
        Self {
            category_id,
            src_idx,
            hover_idx: src_idx,
            start_x: x,
            start_y: y,
            cur_x: x,
            cur_y: y,
            active: false,
        }
    }

    pub(super) fn update_pointer(&mut self, cur_x: f32, cur_y: f32) -> bool {
        let prev_active = self.active;
        let moved = (cur_x - self.cur_x).abs() >= 0.5 || (cur_y - self.cur_y).abs() >= 0.5;
        self.cur_x = cur_x;
        self.cur_y = cur_y;
        if !self.active
            && (cur_x - self.start_x).hypot(cur_y - self.start_y) >= CATEGORY_DRAG_THRESHOLD_PX
        {
            self.active = true;
        }
        self.active != prev_active || (self.active && moved)
    }
}

#[derive(Debug, Clone)]
pub(super) struct PinnedCategoryContextMenuState {
    pub x: f32,
    pub y: f32,
    pub category: PinnedCategory,
}

#[derive(Debug, Clone)]
pub(super) struct PinnedCategoryModalState {
    pub editing_id: Option<String>,
    pub color: String,
}

pub(super) fn normalize_pinned_sort_mode(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("frequency") {
        "frequency".to_string()
    } else {
        "manual".to_string()
    }
}

pub(super) fn sanitize_category_color(raw: &str) -> String {
    let s = raw.trim();
    if s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        s.to_string()
    } else {
        String::new()
    }
}

pub(super) fn parse_hex_color_u32(hex: &str) -> Option<u32> {
    let s = hex.trim().strip_prefix('#')?;
    if s.len() != 6 {
        return None;
    }
    u32::from_str_radix(s, 16).ok()
}

pub(super) fn derive_pinned_title_from_target(target: &str) -> String {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("cmd://")
        || low.starts_with("ws://")
        || low.starts_with("shell:")
    {
        return trimmed.chars().take(64).collect();
    }
    let stripped = trimmed.trim_end_matches(['\\', '/']);
    let leaf = stripped
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    let leaf_low = leaf.to_ascii_lowercase();
    for ext in [".lnk", ".exe", ".url", ".appref-ms"] {
        if leaf.len() > ext.len() && leaf_low.ends_with(ext) {
            return leaf[..leaf.len() - ext.len()].to_string();
        }
    }
    leaf.to_string()
}

pub(super) fn parse_keywords_input(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for part in raw.split([',', ';', '，', '；', '\n', '\r']) {
        let tok = part.trim();
        if tok.is_empty() || tok.len() > 64 {
            continue;
        }
        let key = tok.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(tok.to_string());
            if out.len() >= 8 {
                break;
            }
        }
    }
    out
}

pub(super) fn parse_pinned_categories_from_value(val: &Value) -> Vec<PinnedCategory> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len().min(PINNED_CATEGORIES_MAX));
    let mut seen_ids = HashSet::new();
    let mut seen_names = HashSet::new();
    for (idx, item) in arr.iter().enumerate() {
        if out.len() >= PINNED_CATEGORIES_MAX {
            break;
        }
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        if name.is_empty() {
            continue;
        }
        let nkey = name.to_ascii_lowercase();
        if !seen_names.insert(nkey) {
            continue;
        }
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("pcat_{}", idx + 1));
        if !seen_ids.insert(id.clone()) {
            continue;
        }
        let color = item
            .get("color")
            .and_then(Value::as_str)
            .map(sanitize_category_color)
            .unwrap_or_default();
        out.push(PinnedCategory {
            id,
            name: name.chars().take(24).collect(),
            color,
        });
    }
    out
}

pub(super) fn pinned_categories_to_json(cats: &[PinnedCategory]) -> Value {
    Value::Array(
        cats.iter()
            .take(PINNED_CATEGORIES_MAX)
            .map(|c| {
                json!({
                    "id": c.id,
                    "name": c.name,
                    "color": c.color,
                })
            })
            .collect(),
    )
}

/// 按当前分类筛选并按排序模式（手动 / 使用频次）返回首页可见的常用固定项列表
pub(super) fn filter_and_sort_pinned_items(
    all_items: &[PinnedLaunchItem],
    categories: &[PinnedCategory],
    active_category_id: &str,
    sort_mode: &str,
) -> Vec<PinnedLaunchItem> {
    let valid_cat_ids: HashSet<&str> = categories.iter().map(|c| c.id.as_str()).collect();
    let mut list: Vec<(usize, PinnedLaunchItem)> = all_items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            if !item.show_on_home {
                return false;
            }
            if active_category_id.is_empty() {
                true
            } else if active_category_id == UNCATEGORIZED_FILTER_ID {
                item.category_id.is_empty() || !valid_cat_ids.contains(item.category_id.as_str())
            } else {
                item.category_id == active_category_id
            }
        })
        .map(|(i, item)| (i, item.clone()))
        .collect();

    if sort_mode.eq_ignore_ascii_case("frequency") {
        list.sort_by(|(idx_a, a), (idx_b, b)| {
            b.launch_count
                .cmp(&a.launch_count)
                .then_with(|| b.last_launched_at.cmp(&a.last_launched_at))
                .then_with(|| idx_a.cmp(idx_b))
        });
    }

    list.into_iter().map(|(_, item)| item).collect()
}

/// 纯函数：根据本次拖入统计生成明确清晰的底栏反馈提示（覆盖全分支，绝不静默返回空）
pub(super) fn format_dropped_pinned_notice(
    stats: DropIngestStats,
    category_name: Option<&str>,
    in_search_view: bool,
) -> String {
    let added_s = stats.added.to_string();
    let existing_s = stats.skipped_existing.to_string();
    let limit_s = stats.skipped_limit.to_string();
    let moved_s = stats.moved_existing.to_string();
    let max_s = super::pinned_items::PINNED_ITEMS_MAX.to_string();

    if stats.added > 0 {
        let mut msg = if stats.skipped_existing > 0 && stats.skipped_limit > 0 {
            i18n::t_or_str(
                "",
                "已固定 {{added}} 项到快速启动（{{existing}} 项已存在，{{limit}} 项超上限）",
                "Pinned {{added}} item(s) ({{existing}} already existed, {{limit}} over limit)",
            )
            .replace("{{added}}", added_s.as_str())
            .replace("{{existing}}", existing_s.as_str())
            .replace("{{limit}}", limit_s.as_str())
        } else if stats.skipped_existing > 0 {
            i18n::t_or_str(
                "",
                "已新增固定 {{added}} 项到快速启动，{{existing}} 项已存在",
                "Pinned {{added}} new item(s) to Quick Launch ({{existing}} already existed)",
            )
            .replace("{{added}}", added_s.as_str())
            .replace("{{existing}}", existing_s.as_str())
        } else if stats.skipped_limit > 0 {
            i18n::t_or_str(
                "",
                "已新增固定 {{added}} 项，其余 {{limit}} 项因达到上限（{{max}}）未添加",
                "Pinned {{added}} item(s); {{limit}} skipped (Quick Launch limit {{max}} reached)",
            )
            .replace("{{added}}", added_s.as_str())
            .replace("{{limit}}", limit_s.as_str())
            .replace("{{max}}", max_s.as_str())
        } else if let Some(cat) = category_name.filter(|s| !s.is_empty()) {
            i18n::t_or_str(
                "",
                "已拖入并固定 {{count}} 个项目到分类「{{category}}」",
                "Pinned {{count}} dropped item(s) to \"{{category}}\"",
            )
            .replace("{{count}}", added_s.as_str())
            .replace("{{category}}", cat)
        } else {
            i18n::tr_zh_fmt_str(
                "已拖入并固定 {{count}} 个项目到启动页",
                &[("count", added_s.as_str())],
            )
        };
        if in_search_view {
            let suffix = i18n::t_or_str(
                "",
                "（清空搜索即可查看快速启动）",
                " (clear query to view Quick Launch)",
            );
            msg.push_str(&suffix);
        }
        return msg;
    }

    if stats.moved_existing > 0 {
        if let Some(cat) = category_name.filter(|s| !s.is_empty()) {
            return i18n::t_or_str(
                "",
                "所拖入的 {{count}} 个已有项目已归入分类「{{category}}」",
                "Moved {{count}} existing item(s) into \"{{category}}\"",
            )
            .replace("{{count}}", moved_s.as_str())
            .replace("{{category}}", cat);
        }
        return i18n::t_or_str(
            "",
            "所拖入的 {{count}} 个已有项目已归入「未分类」",
            "Moved {{count}} existing item(s) to Uncategorized",
        )
        .replace("{{count}}", moved_s.as_str());
    }

    if stats.skipped_limit > 0 {
        return i18n::t_or_str(
            "",
            "快速启动已达上限（最多 {{max}} 项），未能添加拖入项目",
            "Quick Launch reached its limit (max {{max}} items); dropped items were not added",
        )
        .replace("{{max}}", max_s.as_str());
    }

    if stats.skipped_existing > 0 {
        return i18n::t_or_str(
            "",
            "所拖入项目已在快速启动中",
            "Dropped items are already pinned in Quick Launch",
        );
    }

    if stats.skipped_invalid > 0 {
        return i18n::t_or_str(
            "",
            "拖入路径无效，未能添加到快速启动",
            "Dropped path is invalid and could not be pinned",
        );
    }

    i18n::t_or_str(
        "",
        "未检测到可固定的本地文件或文件夹",
        "No local files or folders detected to pin",
    )
}

impl SearchAppView {
    pub(super) fn persist_pinned_categories(&mut self, cx: &mut Context<Self>) {
        let payload = pinned_categories_to_json(&self.settings.pinned_categories);
        self.save_settings_patch(json!({
            "pinnedCategories": payload,
            "uiPreferences": {
                "pinnedCategories": payload,
            }
        }));
        cx.notify();
    }

    pub(super) fn toggle_pinned_sort_mode(&mut self, cx: &mut Context<Self>) {
        self.settings.pinned_sort_mode = if self.settings.pinned_sort_mode == "frequency" {
            "manual".to_string()
        } else {
            "frequency".to_string()
        };
        let mode = self.settings.pinned_sort_mode.clone();
        self.save_settings_patch(json!({
            "pinnedSortMode": mode,
            "uiPreferences": {
                "pinnedSortMode": mode,
            }
        }));
        self.action_notice = Some(if mode == "frequency" {
            i18n::tr_zh_str("已切换为按使用频次自动排序")
        } else {
            i18n::tr_zh_str("已切换为手动拖拽排序")
        });
        cx.notify();
    }

    pub(super) fn open_pinned_category_modal(
        &mut self,
        editing: Option<&PinnedCategory>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pinned_item_ctx_menu = None;
        self.pinned_category_ctx_menu = None;
        let default_color = CATEGORY_COLOR_PALETTE
            [self.settings.pinned_categories.len() % CATEGORY_COLOR_PALETTE.len()]
        .to_string();
        let (editing_id, init_name, color) = if let Some(cat) = editing {
            (
                Some(cat.id.clone()),
                cat.name.clone(),
                if cat.color.is_empty() {
                    default_color
                } else {
                    cat.color.clone()
                },
            )
        } else {
            (None, String::new(), default_color)
        };
        self.pinned_category_modal = Some(PinnedCategoryModalState { editing_id, color });
        self.pcat_name_input
            .update(cx, |st, cx| st.set_value(init_name, window, cx));
        self.pcat_name_input
            .update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    pub(super) fn save_pinned_category_modal(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.pinned_category_modal.clone() else {
            return;
        };
        let name: String = self
            .pcat_name_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(24)
            .collect();
        if name.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("请输入分类名称"));
            cx.notify();
            return;
        }
        let nkey = name.to_ascii_lowercase();
        let dup = self.settings.pinned_categories.iter().any(|c| {
            c.name.to_ascii_lowercase() == nkey
                && modal.editing_id.as_deref() != Some(c.id.as_str())
        });
        if dup {
            self.action_notice = Some(i18n::tr_zh_str("已存在同名分类，请更换名称"));
            cx.notify();
            return;
        }
        let color = sanitize_category_color(&modal.color);
        if let Some(eid) = modal.editing_id {
            if let Some(cat) = self
                .settings
                .pinned_categories
                .iter_mut()
                .find(|c| c.id == eid)
            {
                cat.name = name.clone();
                cat.color = color;
            }
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已更新分类「{{name}}」",
                &[("name", name.as_str())],
            ));
        } else {
            if self.settings.pinned_categories.len() >= PINNED_CATEGORIES_MAX {
                self.action_notice = Some(i18n::tr_zh_str("自定义分类数量已达上限（最多 24 个）"));
                cx.notify();
                return;
            }
            let new_id = format!(
                "pcat_{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(1)
            );
            self.settings.pinned_categories.push(PinnedCategory {
                id: new_id.clone(),
                name: name.clone(),
                color,
            });
            self.active_pinned_category_id = new_id;
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已新建分类「{{name}}」",
                &[("name", name.as_str())],
            ));
        }
        self.pinned_category_modal = None;
        self.persist_pinned_categories(cx);
    }

    pub(super) fn delete_pinned_category(&mut self, cat_id: &str, cx: &mut Context<Self>) {
        let removed_name = self
            .settings
            .pinned_categories
            .iter()
            .find(|c| c.id == cat_id)
            .map(|c| c.name.clone());
        let before = self.settings.pinned_categories.len();
        self.settings.pinned_categories.retain(|c| c.id != cat_id);
        if self.settings.pinned_categories.len() == before {
            return;
        }
        // 删除分类绝不删除其下固定项，安全归回未分类
        let mut items_touched = false;
        for item in &mut self.settings.pinned_items {
            if item.category_id == cat_id {
                item.category_id.clear();
                items_touched = true;
            }
        }
        if self.active_pinned_category_id == cat_id {
            self.active_pinned_category_id.clear();
        }
        self.persist_pinned_categories(cx);
        if items_touched {
            self.persist_pinned_items(cx);
        }
        if let Some(name) = removed_name {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已删除分类「{{name}}」（分类下固定项已保留）",
                &[("name", name.as_str())],
            ));
        }
        cx.notify();
    }

    pub(super) fn assign_pinned_item_category(
        &mut self,
        item_id: &str,
        category_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut item_title = None;
        let mut changed = false;
        for item in &mut self.settings.pinned_items {
            if item.id == item_id {
                if item.category_id != category_id {
                    item.category_id = category_id.to_string();
                    changed = true;
                }
                item_title = Some(item.title.clone());
                break;
            }
        }
        if !changed {
            return;
        }
        self.persist_pinned_items(cx);
        if let Some(title) = item_title {
            let cat_name = if category_id.is_empty() {
                i18n::tr_zh_str("未分类")
            } else {
                self.settings
                    .pinned_categories
                    .iter()
                    .find(|c| c.id == category_id)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| i18n::tr_zh_str("未分类"))
            };
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "已将「{{name}}」归入分类「{{category}}」",
                &[("name", title.as_str()), ("category", cat_name.as_str())],
            ));
        }
        cx.notify();
    }

    pub(super) fn record_pinned_item_launch(&mut self, item_id: &str, cx: &mut Context<Self>) {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let mut touched = false;
        for item in &mut self.settings.pinned_items {
            if item.id == item_id {
                item.launch_count = item.launch_count.saturating_add(1);
                item.last_launched_at = now_ms;
                touched = true;
                break;
            }
        }
        if touched {
            self.persist_pinned_items(cx);
        }
    }

    /// 取消可能残留的内部拖拽状态，避免与外部文件拖入（ExternalPaths）状态机互掐
    pub(super) fn cancel_internal_pinned_drags(&mut self) {
        self.pinned_item_card_drag = None;
        self.pinned_category_drag = None;
        self.home_section_drag = None;
    }

    /// 外部文件拖拽进入/滑过搜索窗（路径未变化时的零分配快路径：仅清理残留内部拖拽并重置本帧分类悬停）
    pub(super) fn handle_external_drag_move_keep_paths(
        &mut self,
        hover_category_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let had_internal_drag = self.pinned_item_card_drag.is_some()
            || self.pinned_category_drag.is_some()
            || self.home_section_drag.is_some();
        if had_internal_drag {
            self.cancel_internal_pinned_drags();
        }
        let mut changed = had_internal_drag;
        if let Some(ref mut state) = self.pending_external_drop {
            if state.hover_category_id != hover_category_override {
                state.hover_category_id = hover_category_override;
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// 外部文件拖拽进入/滑过搜索窗（Capture 阶段驱动，绕过 GPUI 0.3.16 键盘模态盲区）
    pub(super) fn handle_external_drag_move(
        &mut self,
        paths: &[PathBuf],
        hover_category_override: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let had_internal_drag = self.pinned_item_card_drag.is_some()
            || self.pinned_category_drag.is_some()
            || self.home_section_drag.is_some();
        if had_internal_drag {
            self.cancel_internal_pinned_drags();
        }
        let mut changed = had_internal_drag;
        match &mut self.pending_external_drop {
            Some(state) => {
                if state.paths.as_slice() != paths {
                    state.paths = paths.to_vec();
                    changed = true;
                }
                if state.hover_category_id != hover_category_override {
                    state.hover_category_id = hover_category_override;
                    changed = true;
                }
            }
            None => {
                self.pending_external_drop = Some(PendingExternalDropState {
                    paths: paths.to_vec(),
                    hover_category_id: hover_category_override,
                });
                changed = true;
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// 更新当前悬停的具体分类胶囊（在根容器 `on_drag_move` 清零后由命中的分类胶囊覆盖）
    pub(super) fn set_external_drag_hover_category(
        &mut self,
        category_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.pinned_item_editor_modal.is_some() {
            return;
        }
        if let Some(ref mut state) = self.pending_external_drop {
            if state.hover_category_id.as_deref() != Some(category_id.as_str()) {
                state.hover_category_id = Some(category_id);
                cx.notify();
            }
        }
    }

    pub(super) fn clear_pending_external_drop(&mut self, cx: &mut Context<Self>) {
        if self.pending_external_drop.take().is_some() {
            cx.notify();
        }
    }

    /// 原子一次性消费外部文件拖入（兼容标准 `.on_drop` 与 GPUI 0.3.16 键盘态/`occlude` `on_mouse_up_out` 兜底）
    pub(super) fn consume_external_file_drop(
        &mut self,
        fallback_paths: Option<&[PathBuf]>,
        explicit_category_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let pending = self.pending_external_drop.take();
        let hover_category_id = pending.as_ref().and_then(|s| s.hover_category_id.clone());
        let paths: Vec<PathBuf> = match fallback_paths.filter(|p| !p.is_empty()) {
            Some(p) => p.to_vec(),
            None => pending.map(|s| s.paths).unwrap_or_default(),
        };
        if paths.is_empty() {
            cx.notify();
            return false;
        }
        if !self.external_drop_dedup.try_accept(&paths, Instant::now()) {
            cx.notify();
            return false;
        }
        self.handle_external_file_drop(&paths, explicit_category_id, hover_category_id, window, cx);
        true
    }

    /// 全窗外部文件拖放单一事实源路由（原生 OLE `.on_drop`、键盘态兜底与管理员 UIPI 桥 100% 共享）
    pub(super) fn handle_external_file_drop(
        &mut self,
        paths: &[PathBuf],
        explicit_category_id: Option<String>,
        hover_category_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_internal_pinned_drags();
        self.pending_external_drop = None;
        match resolve_external_drop_route(
            self.pinned_item_editor_modal.is_some(),
            explicit_category_id.as_deref(),
            hover_category_id.as_deref(),
            &self.active_pinned_category_id,
        ) {
            ExternalDropRoute::FillEditorModal => {
                self.fill_pinned_item_editor_from_dropped_paths(paths, window, cx);
            }
            ExternalDropRoute::PinToQuickLaunch { category_id } => {
                let explicit_cat = explicit_category_id.or(hover_category_id).is_some();
                self.ingest_dropped_pinned_paths_into_category(
                    paths,
                    Some(category_id),
                    explicit_cat,
                    cx,
                );
            }
        }
    }

    fn fill_pinned_item_editor_from_dropped_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = paths.iter().find_map(|p| {
            let s = super::pinned_items::sanitize_dropped_target_path(&p.to_string_lossy());
            (!s.is_empty()).then_some(s)
        }) else {
            self.action_notice = Some(format_dropped_pinned_notice(
                DropIngestStats {
                    skipped_invalid: paths.len().max(1),
                    ..Default::default()
                },
                None,
                false,
            ));
            cx.notify();
            return;
        };
        let is_dir = std::path::Path::new(&first).is_dir();
        let kind = infer_pinned_item_kind(&first, is_dir);
        let title = derive_pinned_title_from_target(&first);
        self.pitem_target_input
            .update(cx, |s, cx| s.set_value(first.clone(), window, cx));
        let empty_title = self.pitem_title_input.read(cx).value().trim().is_empty();
        if empty_title && !title.is_empty() {
            self.pitem_title_input
                .update(cx, |s, cx| s.set_value(title.clone(), window, cx));
        }
        if let Some(ref mut modal) = self.pinned_item_editor_modal {
            modal.is_directory = is_dir;
            modal.kind = kind;
        }
        self.action_notice = Some(
            i18n::t_or_str(
                "",
                "已填入拖入目标：{{name}}",
                "Filled dropped target: {{name}}",
            )
            .replace("{{name}}", if title.is_empty() { first.as_str() } else { title.as_str() }),
        );
        cx.notify();
    }

    fn flash_highlight_pinned_items(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.highlighted_pinned_item_ids.clear();
        for id in ids {
            self.highlighted_pinned_item_ids.insert(id);
        }
        let until = Instant::now() + Duration::from_millis(PINNED_HIGHLIGHT_DURATION_MS);
        self.highlighted_pinned_until = Some(until);
        cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(PINNED_HIGHLIGHT_DURATION_MS + 60))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this
                    .highlighted_pinned_until
                    .is_some_and(|t| Instant::now() >= t)
                {
                    this.highlighted_pinned_item_ids.clear();
                    this.highlighted_pinned_until = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 外部从资源管理器拖入 .exe / .lnk / 文件夹到启动页常用固定区
    #[allow(dead_code)]
    pub(super) fn ingest_dropped_pinned_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) {
        self.ingest_dropped_pinned_paths_into_category(paths, None, false, cx);
    }

    pub(super) fn ingest_dropped_pinned_paths_into_category(
        &mut self,
        paths: &[std::path::PathBuf],
        target_category_override: Option<String>,
        explicit_category_drop: bool,
        cx: &mut Context<Self>,
    ) {
        let target_cat = match target_category_override {
            Some(c) if c == UNCATEGORIZED_FILTER_ID => String::new(),
            Some(c) => c,
            None => {
                if self.active_pinned_category_id.is_empty()
                    || self.active_pinned_category_id == UNCATEGORIZED_FILTER_ID
                {
                    String::new()
                } else {
                    self.active_pinned_category_id.clone()
                }
            }
        };

        let mut stats = DropIngestStats::default();
        let mut highlight_ids: Vec<String> = Vec::new();
        let mut mutated = false;
        let base_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(1);

        for (offset, p) in paths.iter().enumerate() {
            let target = super::pinned_items::sanitize_dropped_target_path(&p.to_string_lossy());
            if target.is_empty() {
                stats.skipped_invalid += 1;
                continue;
            }
            let norm_key = super::pinned_items::normalize_pinned_target_key(&target);
            if let Some(pos) = self.settings.pinned_items.iter().position(|item| {
                super::pinned_items::normalize_pinned_target_key(&item.target) == norm_key
            }) {
                let item_id = self.settings.pinned_items[pos].id.clone();
                highlight_ids.push(item_id);
                if !self.settings.pinned_items[pos].show_on_home {
                    self.settings.pinned_items[pos].show_on_home = true;
                    mutated = true;
                }
                if explicit_category_drop && self.settings.pinned_items[pos].category_id != target_cat {
                    self.settings.pinned_items[pos].category_id = target_cat.clone();
                    stats.moved_existing += 1;
                    mutated = true;
                } else {
                    stats.skipped_existing += 1;
                }
                continue;
            }
            if self.settings.pinned_items.len() >= super::pinned_items::PINNED_ITEMS_MAX {
                stats.skipped_limit += 1;
                continue;
            }
            let is_dir = std::path::Path::new(&target).is_dir();
            let kind = infer_pinned_item_kind(&target, is_dir);
            let title = derive_pinned_title_from_target(&target);
            let id = format!("pitem_{}_{}", base_ts, offset);
            highlight_ids.push(id.clone());
            self.settings.pinned_items.push(PinnedLaunchItem {
                id,
                kind,
                title,
                target,
                args: String::new(),
                keywords: Vec::new(),
                show_on_home: true,
                is_directory: is_dir,
                missing: false,
                category_id: target_cat.clone(),
                launch_count: 0,
                last_launched_at: 0,
            });
            stats.added += 1;
            mutated = true;
        }

        if mutated {
            if !self.settings.show_pinned_items_on_empty {
                self.settings.show_pinned_items_on_empty = true;
                self.save_settings_patch(
                    json!({ "uiPreferences": { "showPinnedItemsOnEmpty": true } }),
                );
            }
            self.persist_pinned_items(cx);
        }

        // 若拖入的是已有项但当前过滤分类看不到它，自动切到「全部」确保高亮卡片可见
        if !highlight_ids.is_empty() && !self.active_pinned_category_id.is_empty() {
            let visible_now = filter_and_sort_pinned_items(
                &self.settings.pinned_items,
                &self.settings.pinned_categories,
                &self.active_pinned_category_id,
                &self.settings.pinned_sort_mode,
            );
            let any_visible = visible_now
                .iter()
                .any(|it| highlight_ids.iter().any(|hid| hid == &it.id));
            if !any_visible {
                self.active_pinned_category_id.clear();
            }
        }
        self.flash_highlight_pinned_items(highlight_ids, cx);

        let target_cat_name = if target_cat.is_empty() {
            None
        } else {
            self.settings
                .pinned_categories
                .iter()
                .find(|c| c.id == target_cat)
                .map(|c| c.name.clone())
        };
        let in_search_view = !self.query.trim().is_empty()
            || self.folder_scope.is_some()
            || self.settings.empty_query_show_all;
        self.action_notice = Some(format_dropped_pinned_notice(
            stats,
            if explicit_category_drop || !target_cat.is_empty() {
                target_cat_name.as_deref()
            } else {
                None
            },
            in_search_view,
        ));
        cx.notify();
    }

    /// 全窗外部文件拖入高亮光环与底部克制微晶引导胶囊（零 `.occlude()`，不拦截任何鼠标/Drop 命中）
    pub(super) fn render_external_file_drop_overlay(
        &self,
        pal: GpuiPalette,
    ) -> Option<gpui_kit::AnyElement> {
        let state = self.pending_external_drop.as_ref()?;
        let count = state.paths.len().max(1);
        let cnt_s = count.to_string();

        let (icon_name, hint_text) = if self.pinned_item_editor_modal.is_some() {
            (
                "file-input",
                i18n::t_or_str("", "松手即可填入目标路径", "Release to fill target path"),
            )
        } else {
            let route = resolve_external_drop_route(
                false,
                None,
                state.hover_category_id.as_deref(),
                &self.active_pinned_category_id,
            );
            let target_cat_id = match route {
                ExternalDropRoute::PinToQuickLaunch { category_id } => category_id,
                ExternalDropRoute::FillEditorModal => String::new(),
            };
            if state.hover_category_id.as_deref() == Some("") {
                (
                    "folder-input",
                    i18n::t_or_str(
                        "",
                        "松手固定 {{count}} 项到「未分类」",
                        "Release to pin {{count}} item(s) to Uncategorized",
                    )
                    .replace("{{count}}", cnt_s.as_str()),
                )
            } else if let Some(cat) = self
                .settings
                .pinned_categories
                .iter()
                .find(|c| c.id == target_cat_id)
            {
                (
                    "folder-input",
                    i18n::t_or_str(
                        "",
                        "松手固定 {{count}} 项到分类「{{category}}」",
                        "Release to pin {{count}} item(s) into \"{{category}}\"",
                    )
                    .replace("{{count}}", cnt_s.as_str())
                    .replace("{{category}}", cat.name.as_str()),
                )
            } else {
                (
                    "pin",
                    i18n::t_or_str(
                        "",
                        "松手固定 {{count}} 项到快速启动",
                        "Release to pin {{count}} item(s) to Quick Launch",
                    )
                    .replace("{{count}}", cnt_s.as_str()),
                )
            }
        };

        let tint_bg = if pal.dark {
            hex_alpha(0x3B82F6, 0x14)
        } else {
            hex_alpha(0x3B82F6, 0x0E)
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .bg(tint_bg)
                .border_2()
                .border_color(pal.accent)
                .flex()
                .items_end()
                .justify_center()
                .pb(spx(38.0))
                .child(
                    h_dir()
                        .h(spx(34.0))
                        .px(spx(14.0))
                        .gap(spx(7.5))
                        .items_center()
                        .rounded(px(99.0))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.accent)
                        .shadow(floating_shadows(pal.dark))
                        .child(lucide_svg(icon_name, scale_dim(14.0)).text_color(pal.accent_text))
                        .child(
                            div()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(hint_text),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn handle_pinned_category_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.pending_external_drop.is_some() {
            if self.pinned_category_drag.take().is_some() {
                cx.notify();
            }
            return;
        }
        if self.pinned_category_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_pinned_category_drag(cx);
            return;
        }
        let Some(mut drag) = self.pinned_category_drag.clone() else {
            return;
        };
        let changed = drag.update_pointer(f32::from(ev.position.x), f32::from(ev.position.y));
        self.pinned_category_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn finish_pinned_category_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.pinned_category_drag.take() else {
            return;
        };
        if drag.active
            && drag.src_idx != drag.hover_idx
            && drag.src_idx < self.settings.pinned_categories.len()
            && drag.hover_idx < self.settings.pinned_categories.len()
        {
            let moved = self.settings.pinned_categories.remove(drag.src_idx);
            let dst = drag.hover_idx.min(self.settings.pinned_categories.len());
            self.settings.pinned_categories.insert(dst, moved);
            self.persist_pinned_categories(cx);
            return;
        }
        cx.notify();
    }

    /// 渐进式顶部分类胶囊栏：有分类时展开「全部 | 分类胶囊（可拖序/可接卡跨类/右键管理）| 未分类」
    pub(super) fn render_pinned_categories_bar(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if self.settings.pinned_categories.is_empty() {
            return None;
        }
        let valid_ids: HashSet<&str> = self
            .settings
            .pinned_categories
            .iter()
            .map(|c| c.id.as_str())
            .collect();
        let total_home = self
            .settings
            .pinned_items
            .iter()
            .filter(|p| p.show_on_home)
            .count();
        let uncategorized_cnt = self
            .settings
            .pinned_items
            .iter()
            .filter(|p| {
                p.show_on_home
                    && (p.category_id.is_empty() || !valid_ids.contains(p.category_id.as_str()))
            })
            .count();

        let card_drag_active = self
            .pinned_item_card_drag
            .as_ref()
            .is_some_and(|d| d.active);
        let card_drop_cat = self
            .pinned_item_card_drag
            .as_ref()
            .filter(|d| d.active)
            .and_then(|d| d.drop_category_id.as_deref());
        let cat_drag = self.pinned_category_drag.as_ref().filter(|d| d.active);
        let ext_drop_cat = self
            .pending_external_drop
            .as_ref()
            .filter(|_| self.pinned_item_editor_modal.is_none())
            .and_then(|d| d.hover_category_id.as_deref());

        let all_selected = self.active_pinned_category_id.is_empty();
        let all_drop_hot = (card_drag_active && card_drop_cat == Some(""))
            || ext_drop_cat == Some("");

        let mut bar = h_dir()
            .w_full()
            .flex_wrap()
            .items_center()
            .gap(spx(6.0))
            .child(
                h_dir()
                    .id("pcat-tab-all")
                    .h(spx(25.0))
                    .px(spx(9.5))
                    .gap(spx(5.0))
                    .rounded(px(99.0))
                    .items_center()
                    .cursor_pointer()
                    .bg(if all_drop_hot || all_selected {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border_1()
                    .border_color(if all_drop_hot || all_selected {
                        pal.accent
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                        s.bg(pal.accent_soft).border_color(pal.accent)
                    })
                    .on_drag_move::<gpui_kit::ExternalPaths>(cx.listener(
                        |this, ev: &gpui_kit::DragMoveEvent<gpui_kit::ExternalPaths>, _, cx| {
                            if ev.bounds.contains(&ev.event.position) {
                                this.set_external_drag_hover_category(String::new(), cx);
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                        this.consume_external_file_drop(
                            Some(paths.paths()),
                            Some(String::new()),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_pinned_category_id.clear();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                        if cx.has_active_drag() || this.pending_external_drop.is_some() {
                            return;
                        }
                        if let Some(ref mut d) = this.pinned_item_card_drag {
                            if d.active && d.drop_category_id.as_deref() != Some("") {
                                d.drop_category_id = Some(String::new());
                                cx.notify();
                            }
                        }
                    }))
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(if all_selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if all_selected {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            })
                            .child(i18n::tr_zh("全部")),
                    )
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(if all_selected {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            })
                            .child(total_home.to_string()),
                    ),
            );

        for (idx, cat) in self.settings.pinned_categories.iter().enumerate() {
            let cid_ext_move = cat.id.clone();
            let cid_ext_drop = cat.id.clone();
            let cid_click = cat.id.clone();
            let cid_hover = cat.id.clone();
            let cid_drag = cat.id.clone();
            let cat_ctx = cat.clone();
            let selected = self.active_pinned_category_id == cat.id;
            let drop_hot = (card_drag_active && card_drop_cat == Some(cat.id.as_str()))
                || ext_drop_cat == Some(cat.id.as_str());
            let is_dragging_cat = cat_drag.is_some_and(|d| d.category_id == cat.id);
            let is_cat_drop_target =
                cat_drag.is_some_and(|d| d.hover_idx == idx && d.category_id != cat.id);
            let cnt = self
                .settings
                .pinned_items
                .iter()
                .filter(|p| p.show_on_home && p.category_id == cat.id)
                .count();
            let dot_color = parse_hex_color_u32(&cat.color)
                .map(|c| hex_alpha(c, 0xFF))
                .unwrap_or(pal.accent);

            bar = bar.child(
                h_dir()
                    .id(SharedString::from(format!("pcat-tab-{idx}")))
                    .h(spx(25.0))
                    .px(spx(9.5))
                    .gap(spx(5.0))
                    .rounded(px(99.0))
                    .items_center()
                    .cursor_pointer()
                    .bg(if drop_hot || is_cat_drop_target || selected {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border_1()
                    .border_color(if drop_hot || is_cat_drop_target || selected {
                        pal.accent
                    } else {
                        pal.border_hairline
                    })
                    .when(is_dragging_cat, |el| el.opacity(0.4))
                    .when(!is_dragging_cat, |el| el.hover(|s| s.bg(pal.wash_strong)))
                    .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                        s.bg(pal.accent_soft).border_color(pal.accent)
                    })
                    .on_drag_move::<gpui_kit::ExternalPaths>(cx.listener(
                        move |this, ev: &gpui_kit::DragMoveEvent<gpui_kit::ExternalPaths>, _, cx| {
                            if ev.bounds.contains(&ev.event.position) {
                                this.set_external_drag_hover_category(cid_ext_move.clone(), cx);
                            }
                        },
                    ))
                    .on_drop(cx.listener(
                        move |this, paths: &gpui_kit::ExternalPaths, window, cx| {
                            this.consume_external_file_drop(
                                Some(paths.paths()),
                                Some(cid_ext_drop.clone()),
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        },
                    ))
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                            "左键拖拽调序 · 拖入卡片归类 · 右键编辑",
                        ))
                        .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            if cx.has_active_drag() || this.pending_external_drop.is_some() {
                                return;
                            }
                            this.pinned_category_drag = Some(PinnedCategoryDrag::start(
                                cid_drag.clone(),
                                idx,
                                f32::from(ev.position.x),
                                f32::from(ev.position.y),
                            ));
                            cx.notify();
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if cx.has_active_drag() || this.pending_external_drop.is_some() {
                            return;
                        }
                        if let Some(ref mut d) = this.pinned_item_card_drag {
                            if d.active && d.drop_category_id.as_deref() != Some(cid_hover.as_str())
                            {
                                d.drop_category_id = Some(cid_hover.clone());
                                cx.notify();
                            }
                        }
                        if let Some(ref mut d) = this.pinned_category_drag {
                            if d.active && d.hover_idx != idx {
                                d.hover_idx = idx;
                                cx.notify();
                            }
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this
                            .pinned_category_drag
                            .as_ref()
                            .is_some_and(|d| d.active)
                        {
                            return;
                        }
                        this.pinned_category_drag = None;
                        this.active_pinned_category_id = cid_click.clone();
                        cx.notify();
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.context_menu = None;
                            this.pinned_item_ctx_menu = None;
                            this.pinned_category_ctx_menu = Some(PinnedCategoryContextMenuState {
                                x: f32::from(ev.position.x),
                                y: f32::from(ev.position.y),
                                category: cat_ctx.clone(),
                            });
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .size(px(6.5))
                            .rounded(px(99.0))
                            .flex_shrink_0()
                            .bg(dot_color),
                    )
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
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
                            .child(cat.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(if selected {
                                pal.accent_text
                            } else {
                                pal.text_muted
                            })
                            .child(cnt.to_string()),
                    ),
            );
        }

        if uncategorized_cnt > 0 {
            let uncat_sel = self.active_pinned_category_id == UNCATEGORIZED_FILTER_ID;
            let uncat_drop = (card_drag_active && card_drop_cat == Some(""))
                || ext_drop_cat == Some("");
            bar = bar.child(
                h_dir()
                    .id("pcat-tab-uncategorized")
                    .h(spx(25.0))
                    .px(spx(9.5))
                    .gap(spx(5.0))
                    .rounded(px(99.0))
                    .items_center()
                    .cursor_pointer()
                    .bg(if uncat_drop || uncat_sel {
                        pal.accent_soft
                    } else {
                        pal.surface_elevated
                    })
                    .border_1()
                    .border_color(if uncat_drop || uncat_sel {
                        pal.accent
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                        s.bg(pal.accent_soft).border_color(pal.accent)
                    })
                    .on_drag_move::<gpui_kit::ExternalPaths>(cx.listener(
                        |this, ev: &gpui_kit::DragMoveEvent<gpui_kit::ExternalPaths>, _, cx| {
                            if ev.bounds.contains(&ev.event.position) {
                                this.set_external_drag_hover_category(String::new(), cx);
                            }
                        },
                    ))
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                        this.consume_external_file_drop(
                            Some(paths.paths()),
                            Some(String::new()),
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_pinned_category_id = UNCATEGORIZED_FILTER_ID.to_string();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                        if cx.has_active_drag() || this.pending_external_drop.is_some() {
                            return;
                        }
                        if let Some(ref mut d) = this.pinned_item_card_drag {
                            if d.active && d.drop_category_id.as_deref() != Some("") {
                                d.drop_category_id = Some(String::new());
                                cx.notify();
                            }
                        }
                    }))
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(if uncat_sel {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if uncat_sel {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            })
                            .child(i18n::tr_zh("未分类")),
                    )
                    .child(
                        div()
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(uncategorized_cnt.to_string()),
                    ),
            );
        }

        Some(bar.into_any_element())
    }

    pub(super) fn render_pinned_category_context_menu(
        &self,
        menu: &PinnedCategoryContextMenuState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let cat_edit = menu.category.clone();
        let cat_del_id = menu.category.id.clone();

        div()
            .id("pcat-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_category_ctx_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.pinned_category_ctx_menu = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pcat-ctx-card")
                    .absolute()
                    .left(px(menu.x.max(8.0)))
                    .top(px(menu.y.max(8.0)))
                    .min_w(spx(184.0))
                    .p(spx(5.0))
                    .rounded(spx(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .gap(spx(2.0))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_dir()
                            .id("pcat-ctx-edit")
                            .w_full()
                            .h(spx(29.0))
                            .px(spx(9.0))
                            .gap(spx(8.0))
                            .rounded(spx(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_pinned_category_modal(Some(&cat_edit), window, cx);
                            }))
                            .child(lucide_svg("pencil", scale_dim(13.0)).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("重命名与配色...")),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .id("pcat-ctx-delete")
                            .w_full()
                            .h(spx(29.0))
                            .px(spx(9.0))
                            .gap(spx(8.0))
                            .rounded(spx(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pinned_category_ctx_menu = None;
                                this.delete_pinned_category(&cat_del_id, cx);
                            }))
                            .child(lucide_svg("trash-2", scale_dim(13.0)).text_color(pal.danger))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.danger)
                                    .child(i18n::tr_zh("删除分类（保留项目）")),
                            ),
                    ),
            )
    }

    pub(super) fn render_pinned_category_modal(
        &self,
        modal: &PinnedCategoryModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_edit = modal.editing_id.is_some();
        let active_color = modal.color.clone();

        let preview_name = {
            let v = self.pcat_name_input.read(cx).value().trim().to_string();
            if v.is_empty() {
                i18n::tr_zh_str("未命名分类")
            } else {
                v
            }
        };
        let preview_dot = parse_hex_color_u32(&active_color)
            .map(|c| hex_alpha(c, 0xFF))
            .unwrap_or(pal.accent);

        div()
            .id("pcat-modal-backdrop")
            .absolute()
            .inset_0()
            .bg(hex_alpha(
                if pal.dark { 0x000000 } else { 0x0F172A },
                if pal.dark { 0x73 } else { 0x38 },
            ))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_category_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pcat-modal-card")
                    .w(px(396.0))
                    .rounded(px(14.0))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // 1. 高定 Header
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(18.0))
                            .py(px(14.0))
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(32.0))
                                            .flex_shrink_0()
                                            .rounded(px(9.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(hex_alpha(0x3B82F6, if pal.dark { 0x45 } else { 0x2E }))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(lucide_svg("folder-plus", 15.5).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        v_flex()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(if is_edit {
                                                        i18n::tr_zh("编辑固定项分类")
                                                    } else {
                                                        i18n::tr_zh("新建固定项分类")
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh("用于归类常用应用、快捷方式与高频目录")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pcat-modal-close")
                                    .size(px(28.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_category_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 2. 主体内容区（现代 8px 输入槽 + 实时预览胶囊 + 柔光勾选色珠）
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(18.0))
                            .py(px(14.0))
                            .gap(px(14.0))
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("分类名称")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .h(px(34.0))
                                            .px(px(10.0))
                                            .rounded(px(8.0))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(t3k_input_bare(&self.pcat_name_input)),
                                            ),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("标识色")),
                                            )
                                            // 所见即所得实时预览胶囊
                                            .child(
                                                h_dir()
                                                    .px(px(9.0))
                                                    .py(px(3.0))
                                                    .gap(px(5.5))
                                                    .rounded(px(99.0))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .size(px(7.5))
                                                            .rounded(px(99.0))
                                                            .bg(preview_dot),
                                                    )
                                                    .child(
                                                        div()
                                                            .max_w(px(130.0))
                                                            .truncate()
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(preview_name),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        h_dir().gap(px(9.0)).items_center().children(
                                            CATEGORY_COLOR_PALETTE.iter().enumerate().map(|(i, &hex)| {
                                                let picked = active_color.eq_ignore_ascii_case(hex);
                                                let swatch_u32 = parse_hex_color_u32(hex).unwrap_or(0x3B82F6);
                                                let swatch = hex_alpha(swatch_u32, 0xFF);
                                                let ring_col = hex_alpha(swatch_u32, 0x55);
                                                let hex_s = hex.to_string();
                                                div()
                                                    .id(SharedString::from(format!("pcat-swatch-{i}")))
                                                    .size(px(28.0))
                                                    .rounded(px(99.0))
                                                    .p(px(2.5))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .bg(if picked { ring_col } else { gpui_kit::transparent_black() })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Some(ref mut m) = this.pinned_category_modal
                                                        {
                                                            m.color = hex_s.clone();
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .child(
                                                        div()
                                                            .size(px(22.0))
                                                            .rounded(px(99.0))
                                                            .bg(swatch)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .when(picked, |dot| {
                                                                dot.child(
                                                                    lucide_svg("check", 12.5)
                                                                        .text_color(gpui_kit::white()),
                                                                )
                                                            }),
                                                    )
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 3. 规范微灰 Footer 托盘（显式圆角贴合外层 14px 卡片内壁防直角穿帮）
                    .child(
                        h_dir()
                            .w_full()
                            .px(px(18.0))
                            .py(px(12.0))
                            .bg(pal.surface_elevated)
                            .rounded_b(px(13.0))
                            .justify_end()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .id("pcat-modal-cancel")
                                    .h(px(32.0))
                                    .px(px(14.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_category_modal = None;
                                        cx.notify();
                                    }))
                                    .child(i18n::tr_zh("取消")),
                            )
                            .child(
                                div()
                                    .id("pcat-modal-save")
                                    .h(px(32.0))
                                    .px(px(18.0))
                                    .rounded(px(8.0))
                                    .bg(pal.accent)
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.92))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui_kit::white())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.save_pinned_category_modal(cx);
                                    }))
                                    .child(i18n::tr_zh("保存")),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(id: &str, cat: &str, count: u64, ts: u64) -> PinnedLaunchItem {
        PinnedLaunchItem {
            id: id.into(),
            kind: "app".into(),
            title: id.into(),
            target: format!("C:\\Tools\\{id}.exe"),
            args: String::new(),
            keywords: Vec::new(),
            show_on_home: true,
            is_directory: false,
            missing: false,
            category_id: cat.into(),
            launch_count: count,
            last_launched_at: ts,
        }
    }

    #[test]
    fn categories_parse_dedup_and_filter_frequency_sort() {
        let raw = json!([
            { "id": "c1", "name": "开发", "color": "#3B82F6" },
            { "id": "c2", "name": "开发", "color": "#EF4444" },
            { "id": "c3", "name": "办公", "color": "invalid" },
        ]);
        let cats = parse_pinned_categories_from_value(&raw);
        assert_eq!(cats.len(), 2);
        assert_eq!(cats[0].id, "c1");
        assert_eq!(cats[0].color, "#3B82F6");
        assert_eq!(cats[1].color, "");

        let items = vec![
            mk_item("a", "c1", 2, 100),
            mk_item("b", "c1", 9, 50),
            mk_item("c", "", 5, 200),
            mk_item("d", "c3", 9, 300),
        ];

        // 手动序：保留原始顺序
        let c1_manual = filter_and_sort_pinned_items(&items, &cats, "c1", "manual");
        assert_eq!(
            c1_manual.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b"]
        );

        // 频次序：次数降序 + 最近启动时间降序
        let all_freq = filter_and_sort_pinned_items(&items, &cats, "", "frequency");
        assert_eq!(
            all_freq.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            vec!["d", "b", "c", "a"]
        );

        // 未分类过滤
        let uncat = filter_and_sort_pinned_items(&items, &cats, UNCATEGORIZED_FILTER_ID, "manual");
        assert_eq!(uncat.len(), 1);
        assert_eq!(uncat[0].id, "c");
    }

    #[test]
    fn dropped_pinned_notice_covers_all_branches_and_never_silent() {
        // 1. 纯新增
        let added_only = format_dropped_pinned_notice(
            DropIngestStats {
                added: 2,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(added_only.contains('2'), "added_only: {added_only}");

        // 2. 纯新增 + 归入指定分类 + 非空搜索视图指引
        let added_cat_search = format_dropped_pinned_notice(
            DropIngestStats {
                added: 1,
                ..Default::default()
            },
            Some("开发工具"),
            true,
        );
        assert!(added_cat_search.contains('1') && added_cat_search.contains("开发工具"));
        assert!(
            added_cat_search.contains("清空搜索") || added_cat_search.contains("clear query"),
            "missing search-view guidance: {added_cat_search}"
        );

        // 3. 部分新增 + 部分已存在
        let partial_dup = format_dropped_pinned_notice(
            DropIngestStats {
                added: 2,
                skipped_existing: 1,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(partial_dup.contains('2') && partial_dup.contains('1'));
        assert!(
            partial_dup.contains("已存在") || partial_dup.contains("already existed"),
            "unexpected partial dup notice: {partial_dup}"
        );

        // 4. 部分新增 + 触达上限
        let partial_limit = format_dropped_pinned_notice(
            DropIngestStats {
                added: 1,
                skipped_limit: 3,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(partial_limit.contains('1') && partial_limit.contains('3'));
        assert!(
            partial_limit.contains("上限") || partial_limit.contains("limit"),
            "unexpected partial limit notice: {partial_limit}"
        );

        // 5. 全部已存在
        let dup_notice = format_dropped_pinned_notice(
            DropIngestStats {
                skipped_existing: 3,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(
            dup_notice.contains("已在快速启动中")
                || dup_notice.contains("already pinned in Quick Launch"),
            "unexpected duplicate notice: {dup_notice}"
        );

        // 6. 已有项直拖归类移动
        let moved_notice = format_dropped_pinned_notice(
            DropIngestStats {
                moved_existing: 2,
                ..Default::default()
            },
            Some("办公"),
            false,
        );
        assert!(moved_notice.contains('2') && moved_notice.contains("办公"));

        // 7. 达到 PINNED_ITEMS_MAX 上限
        let limit_notice = format_dropped_pinned_notice(
            DropIngestStats {
                skipped_limit: 1,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(
            limit_notice.contains("上限") || limit_notice.contains("limit"),
            "unexpected limit notice: {limit_notice}"
        );

        // 8. 无效空路径 & 全零输入（绝不返回空串）
        let invalid_notice = format_dropped_pinned_notice(
            DropIngestStats {
                skipped_invalid: 2,
                ..Default::default()
            },
            None,
            false,
        );
        assert!(
            invalid_notice.contains("无效") || invalid_notice.contains("invalid"),
            "unexpected invalid notice: {invalid_notice}"
        );

        let empty_notice = format_dropped_pinned_notice(DropIngestStats::default(), None, false);
        assert!(!empty_notice.trim().is_empty());
    }

    #[test]
    fn external_drop_route_and_dedup_gate_prevent_duplicates_and_prioritize_modal() {
        // 1. 添加/编辑弹窗打开时优先回填弹窗，忽略分类胶囊
        assert_eq!(
            resolve_external_drop_route(true, Some("cat_dev"), Some("cat_work"), "cat_other"),
            ExternalDropRoute::FillEditorModal
        );

        // 2. 显式分类胶囊落点 > 悬停分类胶囊 > 当前激活分类
        assert_eq!(
            resolve_external_drop_route(false, Some("cat_explicit"), Some("cat_hover"), "cat_active"),
            ExternalDropRoute::PinToQuickLaunch {
                category_id: "cat_explicit".into()
            }
        );
        assert_eq!(
            resolve_external_drop_route(false, None, Some("cat_hover"), "cat_active"),
            ExternalDropRoute::PinToQuickLaunch {
                category_id: "cat_hover".into()
            }
        );
        assert_eq!(
            resolve_external_drop_route(false, None, None, "cat_active"),
            ExternalDropRoute::PinToQuickLaunch {
                category_id: "cat_active".into()
            }
        );
        // 未分类过滤令牌归一化为空串
        assert_eq!(
            resolve_external_drop_route(false, None, None, UNCATEGORIZED_FILTER_ID),
            ExternalDropRoute::PinToQuickLaunch {
                category_id: String::new()
            }
        );
        assert_eq!(
            resolve_external_drop_route(false, Some(""), Some("cat_hover"), "cat_active"),
            ExternalDropRoute::PinToQuickLaunch {
                category_id: String::new()
            }
        );

        // 3. 原子防重闸门：窗口期内相同路径（即便大小写/斜杠/引号不同）只放行 1 次
        let mut gate = ExternalDropDedupGate::default();
        let t0 = Instant::now();
        let p1 = vec![PathBuf::from("D:\\Tools\\App.exe")];
        let p1_dup = vec![PathBuf::from("\"d:/tools/app.exe\"")];
        let p2 = vec![PathBuf::from("D:\\Tools\\Other.exe")];

        assert!(gate.try_accept(&p1, t0));
        assert!(!gate.try_accept(&p1_dup, t0 + Duration::from_millis(20)));
        assert!(gate.try_accept(&p2, t0 + Duration::from_millis(30)));
        assert!(gate.try_accept(&p1, t0 + Duration::from_millis(200)));
    }
}
