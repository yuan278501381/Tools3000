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

/// 纯函数：根据本次拖入新增与已存在跳过的数量生成启动页反馈提示（零裸中文）
pub(super) fn format_dropped_pinned_notice(
    added: usize,
    skipped_existing: usize,
) -> Option<String> {
    if added > 0 {
        let cnt = added.to_string();
        Some(i18n::tr_zh_fmt_str(
            "已拖入并固定 {{count}} 个项目到启动页",
            &[("count", cnt.as_str())],
        ))
    } else if skipped_existing > 0 {
        Some(i18n::t_or_str(
            "",
            "所拖入项目已在快速启动中",
            "Dropped items are already pinned in Quick Launch",
        ))
    } else {
        None
    }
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

    /// 外部从资源管理器拖入 .exe / .lnk / 文件夹到启动页常用固定区
    pub(super) fn ingest_dropped_pinned_paths(
        &mut self,
        paths: &[std::path::PathBuf],
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        let target_cat = if self.active_pinned_category_id.is_empty()
            || self.active_pinned_category_id == UNCATEGORIZED_FILTER_ID
        {
            String::new()
        } else {
            self.active_pinned_category_id.clone()
        };
        let mut added = 0usize;
        let mut skipped_existing = 0usize;
        let base_ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(1);

        for (offset, p) in paths.iter().enumerate() {
            if self.settings.pinned_items.len() >= super::pinned_items::PINNED_ITEMS_MAX {
                break;
            }
            let target = p.to_string_lossy().trim().to_string();
            if target.is_empty() {
                continue;
            }
            if self.find_pinned_item_by_target(&target).is_some() {
                skipped_existing += 1;
                continue;
            }
            let is_dir = p.is_dir();
            let kind = infer_pinned_item_kind(&target, is_dir);
            let title = derive_pinned_title_from_target(&target);
            self.settings.pinned_items.push(PinnedLaunchItem {
                id: format!("pitem_{}_{}", base_ts, offset),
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
            added += 1;
        }
        if let Some(notice) = format_dropped_pinned_notice(added, skipped_existing) {
            if added > 0 {
                if !self.settings.show_pinned_items_on_empty {
                    self.settings.show_pinned_items_on_empty = true;
                    self.save_settings_patch(
                        json!({ "uiPreferences": { "showPinnedItemsOnEmpty": true } }),
                    );
                }
                self.persist_pinned_items(cx);
            }
            self.action_notice = Some(notice);
            cx.notify();
        }
    }

    pub(super) fn handle_pinned_category_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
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

        let all_selected = self.active_pinned_category_id.is_empty();
        let all_drop_hot = card_drag_active && card_drop_cat == Some("");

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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_pinned_category_id.clear();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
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
            let cid = cat.id.clone();
            let cid_click = cat.id.clone();
            let cid_hover = cat.id.clone();
            let cid_drag = cat.id.clone();
            let cat_ctx = cat.clone();
            let selected = self.active_pinned_category_id == cat.id;
            let drop_hot = card_drag_active && card_drop_cat == Some(cat.id.as_str());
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
                    .tooltip(|w, cx| {
                        gpui_kit::component::tooltip::Tooltip::new(i18n::tr_zh(
                            "左键拖拽调序 · 拖入卡片归类 · 右键编辑",
                        ))
                        .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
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
            let _ = cid;
        }

        if uncategorized_cnt > 0 {
            let uncat_sel = self.active_pinned_category_id == UNCATEGORIZED_FILTER_ID;
            let uncat_drop = card_drag_active && card_drop_cat == Some("");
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_pinned_category_id = UNCATEGORIZED_FILTER_ID.to_string();
                        cx.notify();
                    }))
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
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
    fn dropped_pinned_notice_gives_gentle_feedback_when_all_items_already_exist() {
        assert_eq!(format_dropped_pinned_notice(0, 0), None);
        let added_notice = format_dropped_pinned_notice(2, 1)
            .expect("should produce added notice when at least one item added");
        assert!(added_notice.contains('2'));

        let dup_notice = format_dropped_pinned_notice(0, 3)
            .expect("should produce duplicate feedback when all dropped items exist");
        assert!(
            dup_notice.contains("已在快速启动中")
                || dup_notice.contains("already pinned in Quick Launch"),
            "unexpected duplicate notice: {dup_notice}"
        );
    }
}
