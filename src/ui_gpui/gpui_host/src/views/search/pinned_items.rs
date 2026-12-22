// ─────────────────────────────────────────────────────────────────────────────
// search/pinned_items.rs — 快捷启动页「常用固定 & 本地启动项」融合工作台 (#342 + #215)
//
// 职责：
//   1. 单一事实源管理 `/search/pinnedItems`（融合搜索结果一键固定与手动添加便携 .exe/.lnk + 自定义关键词精确置顶）；
//   2. 快捷启动页 3 区块（「常用固定」「固定搜索」「搜索历史」）开关 + 鼠标拖拽重排顺序；
//   3. 常用固定卡片原生高分图标网格、单击即开、卡片间鼠标拖拽排序、Alt+1..9 盲打秒启、右键编辑/重定位/取消固定；
//   4. 独立弹窗编辑显示名、目标路径（FOS_NODEREFERENCELINKS 保留 .lnk）、自定义直达关键词与可选启动参数。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use super::query_pipeline::resolve_icon_request_fields;
use super::search_overlays::parse_browsed_folder_path;
use crate::ui_primitives::{pill_shadows, TYPE_SUBHEAD};

fn switch_pill(checked: bool, pal: GpuiPalette) -> impl IntoElement {
    h_dir()
        .flex_shrink_0()
        .w(spx(30.0))
        .h(spx(17.0))
        .p(px(2.0))
        .rounded(px(99.0))
        .items_center()
        .justify_end()
        .when(!checked, |s| s.justify_start())
        .bg(if checked { pal.accent } else { pal.control_track })
        .child(
            div()
                .size(spx(13.0))
                .rounded(px(99.0))
                .bg(gpui_kit::white())
                .shadow(pill_shadows(pal.dark)),
        )
}

pub(super) const PINNED_ITEMS_MAX: usize = 200;
pub(super) const HOME_SECTION_ROW_H: f32 = 34.0;
const HOME_SECTION_DRAG_THRESHOLD_PX: f32 = 4.0;
const PINNED_CARD_DRAG_THRESHOLD_PX: f32 = 6.0;

pub(super) const DEFAULT_HOME_SECTIONS: [&str; 3] = ["pinnedItems", "pinnedSearches", "history"];

/// 归一化快捷启动页 3 个区块顺序（确保 3 项完整不重复）
pub(super) fn normalize_home_section_order(raw: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(3);
    for id in raw {
        let trimmed = id.trim();
        if DEFAULT_HOME_SECTIONS.contains(&trimmed) && !out.iter().any(|x| x == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    for def in DEFAULT_HOME_SECTIONS {
        if !out.iter().any(|x| x == def) {
            out.push(def.to_string());
        }
    }
    out
}

/// 归一化目标路径去重键（与 C++ `SearchPinnedItems.h` 100% 一致）
pub(super) fn normalize_pinned_target_key(raw: &str) -> String {
    let mut out = raw.trim().to_ascii_lowercase();
    let is_uri = out.contains("://") || out.starts_with("shell:");
    if !is_uri {
        out = out.replace('/', "\\");
        while out.len() > 3 && out.ends_with('\\') {
            out.pop();
        }
    }
    out
}

pub(super) fn infer_pinned_item_kind(target: &str, is_dir: bool) -> String {
    let low = target.trim().to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return "bookmark".to_string();
    }
    if low.starts_with("cmd://") || low.starts_with("ws://") {
        return "command".to_string();
    }
    if low.starts_with("shell:appsfolder") {
        return "app".to_string();
    }
    if is_dir {
        return "folder".to_string();
    }
    if low.ends_with(".lnk") || low.ends_with(".url") || low.ends_with(".appref-ms") {
        return "shortcut".to_string();
    }
    if low.ends_with(".exe")
        || low.ends_with(".bat")
        || low.ends_with(".cmd")
        || low.ends_with(".msc")
    {
        return "app".to_string();
    }
    "file".to_string()
}

pub(super) fn parse_pinned_items_from_value(val: &Value) -> Vec<PinnedLaunchItem> {
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len().min(PINNED_ITEMS_MAX));
    let mut seen_targets = HashSet::new();
    for (idx, item) in arr.iter().enumerate() {
        if out.len() >= PINNED_ITEMS_MAX {
            break;
        }
        let target = item
            .get("target")
            .or_else(|| item.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        if target.is_empty() {
            continue;
        }
        let tkey = normalize_pinned_target_key(target);
        if !seen_targets.insert(tkey) {
            continue;
        }
        let is_directory = item
            .get("isDirectory")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let kind = item
            .get("kind")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|k| {
                matches!(
                    k.as_str(),
                    "app" | "shortcut" | "file" | "folder" | "bookmark" | "command"
                )
            })
            .unwrap_or_else(|| infer_pinned_item_kind(target, is_directory));
        let title = item
            .get("title")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| derive_pinned_title_from_target(target));
        let args = item
            .get("args")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let keywords: Vec<String> = item
            .get("keywords")
            .and_then(Value::as_array)
            .map(|ka| {
                ka.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .take(8)
                    .collect()
            })
            .unwrap_or_default();
        let show_on_home = item
            .get("showOnHome")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let missing = item
            .get("missing")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("pitem_{}", idx + 1));
        let category_id = item
            .get("categoryId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let launch_count = item
            .get("launchCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let last_launched_at = item
            .get("lastLaunchedAt")
            .and_then(Value::as_u64)
            .unwrap_or(0);

        out.push(PinnedLaunchItem {
            id,
            kind: kind.clone(),
            title,
            target: target.to_string(),
            args,
            keywords,
            show_on_home,
            is_directory: is_directory || kind == "folder",
            missing,
            category_id,
            launch_count,
            last_launched_at,
        });
    }
    out
}

pub(super) fn pinned_items_to_json(items: &[PinnedLaunchItem]) -> Value {
    Value::Array(
        items
            .iter()
            .take(PINNED_ITEMS_MAX)
            .map(|p| {
                json!({
                    "id": p.id,
                    "kind": p.kind,
                    "title": p.title,
                    "target": p.target,
                    "args": p.args,
                    "keywords": p.keywords,
                    "showOnHome": p.show_on_home,
                    "isDirectory": p.is_directory,
                    "categoryId": p.category_id,
                    "launchCount": p.launch_count,
                    "lastLaunchedAt": p.last_launched_at,
                })
            })
            .collect(),
    )
}

pub(super) fn reorder_string_slice(order: &[String], src_idx: usize, drop_idx: usize) -> Option<Vec<String>> {
    if src_idx >= order.len() || order.len() < 2 {
        return None;
    }
    let clamped = drop_idx.min(order.len());
    if clamped == src_idx || clamped == src_idx + 1 {
        return None;
    }
    let mut next = order.to_vec();
    let moved = next.remove(src_idx);
    let insert_at = if clamped > src_idx { clamped - 1 } else { clamped };
    next.insert(insert_at.min(next.len()), moved);
    if next == order {
        None
    } else {
        Some(next)
    }
}

/// 快捷启动页 3 区块垂直拖拽排序状态
#[derive(Debug, Clone)]
pub(super) struct HomeSectionDrag {
    pub section_id: String,
    pub src_idx: usize,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
    pub drop_idx: usize,
}

impl HomeSectionDrag {
    pub(super) fn start(section_id: String, src_idx: usize, x: f32, y: f32) -> Self {
        Self {
            section_id,
            src_idx,
            start_y: y,
            cur_x: x,
            cur_y: y,
            active: false,
            drop_idx: src_idx,
        }
    }

    pub(super) fn update_pointer(&mut self, cur_x: f32, cur_y: f32, list_len: usize) -> bool {
        let prev_active = self.active;
        let prev_drop = self.drop_idx;
        let moved = (cur_x - self.cur_x).abs() >= 0.01 || (cur_y - self.cur_y).abs() >= 0.01;
        self.cur_x = cur_x;
        self.cur_y = cur_y;
        if !self.active && (cur_y - self.start_y).abs() >= HOME_SECTION_DRAG_THRESHOLD_PX {
            self.active = true;
        }
        if self.active && list_len > 0 {
            let rel_y = (self.src_idx as f32 + 0.5) * HOME_SECTION_ROW_H + (cur_y - self.start_y);
            let slot = (rel_y / HOME_SECTION_ROW_H).round() as isize;
            self.drop_idx = slot.clamp(0, list_len as isize) as usize;
        }
        self.active != prev_active || self.drop_idx != prev_drop || (self.active && moved)
    }
}

/// 快捷启动页「常用固定」卡片拖拽重排状态
#[derive(Debug, Clone)]
pub(super) struct PinnedItemCardDrag {
    pub item_id: String,
    #[allow(dead_code)]
    pub title: String,
    pub src_idx: usize,
    pub hover_idx: usize,
    pub drop_category_id: Option<String>,
    pub start_x: f32,
    pub start_y: f32,
    pub cur_x: f32,
    pub cur_y: f32,
    pub active: bool,
}

impl PinnedItemCardDrag {
    pub(super) fn start(item_id: String, title: String, src_idx: usize, x: f32, y: f32) -> Self {
        Self {
            item_id,
            title,
            src_idx,
            hover_idx: src_idx,
            drop_category_id: None,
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
            && ((cur_x - self.start_x).hypot(cur_y - self.start_y) >= PINNED_CARD_DRAG_THRESHOLD_PX)
        {
            self.active = true;
        }
        self.active != prev_active || (self.active && moved)
    }
}

/// 本地启动项 / 常用固定项 编辑弹窗状态
#[derive(Debug, Clone)]
pub(super) struct PinnedItemEditorModalState {
    pub editing_id: Option<String>,
    pub kind: String,
    pub is_directory: bool,
    pub show_on_home: bool,
    pub category_id: String,
}

/// 快捷启动页「常用固定」卡片右键菜单状态
#[derive(Debug, Clone)]
pub(super) struct PinnedItemContextMenuState {
    pub x: f32,
    pub y: f32,
    pub item: PinnedLaunchItem,
}

fn home_section_label(section_id: &str) -> SharedString {
    match section_id {
        "pinnedItems" => i18n::tr_zh("快速启动（软件、快捷方式与文件）"),
        "pinnedSearches" => i18n::tr_zh("常用搜索"),
        "history" => i18n::tr_zh("搜索历史"),
        _ => SharedString::from(section_id.to_string()),
    }
}

fn home_section_icon(section_id: &str) -> &'static str {
    match section_id {
        "pinnedItems" => "pin",
        "pinnedSearches" => "star",
        "history" => "history",
        _ => "layers",
    }
}

fn pinned_item_fallback_icon(item: &PinnedLaunchItem) -> &'static str {
    match item.kind.as_str() {
        "app" => "app-window",
        "shortcut" => "arrow-up-right",
        "folder" => "folder",
        "bookmark" => "globe",
        "command" => "terminal",
        _ => "file",
    }
}

impl SearchAppView {
    pub(super) fn is_home_section_enabled(&self, section_id: &str) -> bool {
        match section_id {
            "pinnedItems" => self.settings.show_pinned_items_on_empty,
            "pinnedSearches" => self.settings.show_pinned_on_empty,
            "history" => self.settings.show_history_on_empty,
            _ => false,
        }
    }

    pub(super) fn toggle_home_section_enabled(&mut self, section_id: &str, cx: &mut Context<Self>) {
        match section_id {
            "pinnedItems" => {
                self.settings.show_pinned_items_on_empty = !self.settings.show_pinned_items_on_empty;
                let v = self.settings.show_pinned_items_on_empty;
                self.save_settings_patch(json!({ "uiPreferences": { "showPinnedItemsOnEmpty": v } }));
            }
            "pinnedSearches" => {
                self.settings.show_pinned_on_empty = !self.settings.show_pinned_on_empty;
                let v = self.settings.show_pinned_on_empty;
                self.save_settings_patch(json!({ "uiPreferences": { "showPinnedOnEmpty": v } }));
            }
            "history" => {
                self.settings.show_history_on_empty = !self.settings.show_history_on_empty;
                let v = self.settings.show_history_on_empty;
                self.save_settings_patch(json!({ "uiPreferences": { "showHistoryOnEmpty": v } }));
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn persist_home_section_order(&mut self, cx: &mut Context<Self>) {
        self.settings.home_section_order =
            normalize_home_section_order(&self.settings.home_section_order);
        self.save_settings_patch(json!({
            "homeSectionOrder": self.settings.home_section_order,
            "uiPreferences": {
                "homeSectionOrder": self.settings.home_section_order,
            }
        }));
        cx.notify();
    }

    pub(super) fn persist_pinned_items(&mut self, cx: &mut Context<Self>) {
        let payload = pinned_items_to_json(&self.settings.pinned_items);
        self.save_settings_patch(json!({
            "pinnedItems": payload,
            "uiPreferences": {
                "pinnedItems": payload,
            }
        }));
        self.prefetch_pinned_item_native_icons(cx);
        cx.notify();
    }

    pub(super) fn find_pinned_item_by_target(&self, target: &str) -> Option<&PinnedLaunchItem> {
        let key = normalize_pinned_target_key(target);
        if key.is_empty() {
            return None;
        }
        self.settings
            .pinned_items
            .iter()
            .find(|p| normalize_pinned_target_key(&p.target) == key)
    }

    pub(super) fn is_hit_pinned_to_home(&self, hit: &SearchHit) -> bool {
        self.find_pinned_item_by_target(&hit.path).is_some()
    }

    pub(super) fn pin_hit_to_home(&mut self, hit: &SearchHit, cx: &mut Context<Self>) {
        if hit.path.trim().is_empty() {
            return;
        }
        if self.is_hit_pinned_to_home(hit) {
            self.action_notice = Some(i18n::tr_zh_fmt_str(
                "「{{name}}」已在快捷启动页中",
                &[("name", hit.name.as_str())],
            ));
            cx.notify();
            return;
        }
        if self.settings.pinned_items.len() >= PINNED_ITEMS_MAX {
            self.action_notice = Some(i18n::tr_zh_str("快速启动数量已达上限（最多 200 项）"));
            cx.notify();
            return;
        }
        let kind = match hit.result_type.as_str() {
            "app" => "app".to_string(),
            "shortcut" => "shortcut".to_string(),
            "bookmark" => "bookmark".to_string(),
            "command" => "command".to_string(),
            _ if hit.is_dir => "folder".to_string(),
            _ => infer_pinned_item_kind(&hit.path, hit.is_dir),
        };
        let title = if hit.name.trim().is_empty() {
            derive_pinned_title_from_target(&hit.path)
        } else {
            hit.name.trim().to_string()
        };
        let id = format!(
            "pitem_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(1)
        );
        let target_cat = if self.active_pinned_category_id.is_empty()
            || self.active_pinned_category_id == super::pinned_categories::UNCATEGORIZED_FILTER_ID
        {
            String::new()
        } else {
            self.active_pinned_category_id.clone()
        };
        self.settings.pinned_items.push(PinnedLaunchItem {
            id,
            kind,
            title: title.clone(),
            target: hit.path.clone(),
            args: String::new(),
            keywords: Vec::new(),
            show_on_home: true,
            is_directory: hit.is_dir,
            missing: false,
            category_id: target_cat,
            launch_count: 0,
            last_launched_at: 0,
        });
        if !self.settings.show_pinned_items_on_empty {
            self.settings.show_pinned_items_on_empty = true;
            self.save_settings_patch(json!({ "uiPreferences": { "showPinnedItemsOnEmpty": true } }));
        }
        self.persist_pinned_items(cx);
        self.action_notice = Some(if self.settings.empty_query_show_all {
            i18n::tr_zh_fmt_str(
                "已固定「{{name}}」到启动页（可在设置切换为快捷启动页查看）",
                &[("name", title.as_str())],
            )
        } else {
            i18n::tr_zh_fmt_str("已固定「{{name}}」到快捷启动页", &[("name", title.as_str())])
        });
        cx.notify();
    }

    pub(super) fn unpin_target_from_home(&mut self, target: &str, cx: &mut Context<Self>) {
        let key = normalize_pinned_target_key(target);
        if key.is_empty() {
            return;
        }
        let removed_title = self
            .settings
            .pinned_items
            .iter()
            .find(|p| normalize_pinned_target_key(&p.target) == key)
            .map(|p| p.title.clone());
        let before = self.settings.pinned_items.len();
        self.settings
            .pinned_items
            .retain(|p| normalize_pinned_target_key(&p.target) != key);
        if self.settings.pinned_items.len() != before {
            self.persist_pinned_items(cx);
            if let Some(t) = removed_title {
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已从启动页取消固定：{{name}}",
                    &[("name", t.as_str())],
                ));
            }
            cx.notify();
        }
    }

    pub(super) fn remove_pinned_item_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        let removed_title = self
            .settings
            .pinned_items
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.title.clone());
        let before = self.settings.pinned_items.len();
        self.settings.pinned_items.retain(|p| p.id != id);
        if self.settings.pinned_items.len() != before {
            self.persist_pinned_items(cx);
            if let Some(t) = removed_title {
                self.action_notice = Some(i18n::tr_zh_fmt_str(
                    "已从启动页取消固定：{{name}}",
                    &[("name", t.as_str())],
                ));
            }
            cx.notify();
        }
    }

    pub(super) fn open_pinned_item_editor_new(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pinned_item_ctx_menu = None;
        let init_cat = if self.active_pinned_category_id.is_empty()
            || self.active_pinned_category_id == super::pinned_categories::UNCATEGORIZED_FILTER_ID
        {
            String::new()
        } else {
            self.active_pinned_category_id.clone()
        };
        self.pinned_item_editor_modal = Some(PinnedItemEditorModalState {
            editing_id: None,
            kind: "app".to_string(),
            is_directory: false,
            show_on_home: true,
            category_id: init_cat,
        });
        self.pitem_title_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.pitem_target_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.pitem_keywords_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.pitem_args_input
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));
        self.pitem_target_input
            .update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    pub(super) fn open_pinned_item_editor_for_item(
        &mut self,
        item: &PinnedLaunchItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.pinned_item_ctx_menu = None;
        self.pinned_item_editor_modal = Some(PinnedItemEditorModalState {
            editing_id: Some(item.id.clone()),
            kind: item.kind.clone(),
            is_directory: item.is_directory,
            show_on_home: item.show_on_home,
            category_id: item.category_id.clone(),
        });
        self.pitem_title_input
            .update(cx, |st, cx| st.set_value(item.title.clone(), window, cx));
        self.pitem_target_input
            .update(cx, |st, cx| st.set_value(item.target.clone(), window, cx));
        self.pitem_keywords_input.update(cx, |st, cx| {
            st.set_value(item.keywords.join(", "), window, cx)
        });
        self.pitem_args_input
            .update(cx, |st, cx| st.set_value(item.args.clone(), window, cx));
        self.pitem_keywords_input
            .update(cx, |st, cx| st.focus(window, cx));
        cx.notify();
    }

    pub(super) fn open_pinned_item_editor_for_hit(
        &mut self,
        hit: &SearchHit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(existing) = self.find_pinned_item_by_target(&hit.path).cloned() {
            self.open_pinned_item_editor_for_item(&existing, window, cx);
            return;
        }
        self.pin_hit_to_home(hit, cx);
        if let Some(created) = self.find_pinned_item_by_target(&hit.path).cloned() {
            self.open_pinned_item_editor_for_item(&created, window, cx);
        }
    }

    pub(super) fn save_pinned_item_editor(&mut self, cx: &mut Context<Self>) {
        let Some(modal) = self.pinned_item_editor_modal.clone() else {
            return;
        };
        let target = self
            .pitem_target_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if target.is_empty() {
            self.action_notice = Some(i18n::tr_zh_str("请先填写或选择本地程序、快捷方式或文件路径"));
            cx.notify();
            return;
        }
        let raw_title = self.pitem_title_input.read(cx).value().trim().to_string();
        let title = if raw_title.is_empty() {
            derive_pinned_title_from_target(&target)
        } else {
            raw_title
        };
        let keywords = parse_keywords_input(self.pitem_keywords_input.read(cx).value().as_ref());
        let args = self.pitem_args_input.read(cx).value().trim().to_string();
        let is_dir = modal.is_directory
            || std::path::Path::new(&target).is_dir();
        let kind = infer_pinned_item_kind(&target, is_dir);
        let id = modal.editing_id.clone().unwrap_or_else(|| {
            format!(
                "pitem_{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(1)
            )
        });
        let existing_stats = self
            .settings
            .pinned_items
            .iter()
            .find(|p| p.id == id)
            .map(|p| (p.launch_count, p.last_launched_at))
            .unwrap_or((0, 0));
        let updated = PinnedLaunchItem {
            id: id.clone(),
            kind,
            title: title.clone(),
            target: target.clone(),
            args,
            keywords,
            show_on_home: modal.show_on_home,
            is_directory: is_dir,
            missing: false,
            category_id: modal.category_id,
            launch_count: existing_stats.0,
            last_launched_at: existing_stats.1,
        };

        if let Some(pos) = self.settings.pinned_items.iter().position(|p| p.id == id) {
            self.settings.pinned_items[pos] = updated;
        } else {
            let tkey = normalize_pinned_target_key(&target);
            if let Some(pos) = self
                .settings
                .pinned_items
                .iter()
                .position(|p| normalize_pinned_target_key(&p.target) == tkey)
            {
                self.settings.pinned_items[pos] = updated;
            } else {
                if self.settings.pinned_items.len() >= PINNED_ITEMS_MAX {
                    self.action_notice =
                        Some(i18n::tr_zh_str("快速启动数量已达上限（最多 200 项）"));
                    cx.notify();
                    return;
                }
                self.settings.pinned_items.push(updated);
            }
        }
        self.pinned_item_editor_modal = None;
        self.persist_pinned_items(cx);
        self.action_notice = Some(i18n::tr_zh_fmt_str(
            "已保存快速启动项：{{name}}",
            &[("name", title.as_str())],
        ));
        cx.notify();
    }

    pub(super) fn browse_local_launch_target(
        &mut self,
        relocate_item_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.action_notice = Some(i18n::tr_zh_str("选择本地程序需联机主引擎运行"));
            cx.notify();
            return;
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc("search", "search.browseLocalLaunchTarget", json!({}), move |v| {
            if let Some(path) = parse_browsed_folder_path(&v) {
                Self::push_async(
                    &q,
                    AsyncUiUpdate::LocalLaunchTargetPicked {
                        path,
                        relocate_item_id,
                    },
                );
            }
        });
    }

    pub(super) fn open_pinned_launch_item(
        &mut self,
        item: &PinnedLaunchItem,
        reveal_in_folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !try_acquire_pinned_launch_guard(
            &mut self.last_pinned_launch_guard,
            &item.id,
            reveal_in_folder,
            Instant::now(),
        ) {
            return;
        }
        let result_type = if item.kind == "folder" {
            "file".to_string()
        } else {
            item.kind.clone()
        };
        let hit = SearchHit {
            name: item.title.clone(),
            path: item.target.clone(),
            parent_dir: String::new(),
            is_dir: item.is_directory,
            size_bytes: 0,
            last_write_time: 0,
            creation_time: 0,
            last_access_time: 0,
            modified_label: String::new(),
            created_label: String::new(),
            accessed_label: String::new(),
            attributes: 0,
            category: "app",
            result_type,
            ext_label: String::new(),
            browser_source: None,
            bookmark_folder: None,
            command_hint: None,
            icon_hint: None,
            is_system_setting: false,
            run_count: 0,
            top_hit_pinned: true,
            pinned_keyword_match: false,
            matched_keyword: None,
            launch_args: if item.args.is_empty() {
                None
            } else {
                Some(item.args.clone())
            },
            match_rank: 0,
            content_relevance_tier: None,
            content_relevance_score: 0.0,
            snippets: Vec::new(),
            icon_cache_key: String::new(),
            icon_ext: String::new(),
            icon_request_path: None,
        };
        if !reveal_in_folder {
            self.record_pinned_item_launch(&item.id, cx);
        }
        self.open_hit(hit, reveal_in_folder, window, cx);
    }

    /// 预拉取快捷启动页「常用固定」卡片的 Windows 原生高分图标
    pub(super) fn prefetch_pinned_item_native_icons(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected()
            || self.settings.icon_style != "native"
            || self.settings.pinned_items.is_empty()
        {
            return;
        }
        let mut batch = Vec::new();
        let mut requested_keys = Vec::new();
        for item in &self.settings.pinned_items {
            if !item.show_on_home {
                continue;
            }
            let rt = if item.kind == "folder" {
                "file"
            } else {
                item.kind.as_str()
            };
            let (key, ext, req_path) =
                resolve_icon_request_fields(&item.title, &item.target, item.is_directory, rt, None);
            if self.icon_cache.contains_key(&key)
                || self.icon_in_flight.contains(&key)
                || requested_keys.contains(&key)
            {
                continue;
            }
            requested_keys.push(key.clone());
            let mut obj = json!({
                "key": key,
                "ext": ext,
                "isDirectory": item.is_directory,
                "resultType": rt,
            });
            if let Some(p) = req_path {
                obj["path"] = json!(p);
            }
            batch.push(obj);
        }
        if batch.is_empty() {
            return;
        }
        for k in &requested_keys {
            self.icon_in_flight.insert(k.clone());
        }
        let q = self.async_queue.clone();
        self.ensure_async_pump(cx);
        call_rpc(
            "search",
            "search.batchGetIcons",
            json!({ "items": batch }),
            move |val| {
                let mut decoded = Vec::new();
                if let Some(icons_obj) = val.get("icons").and_then(Value::as_object) {
                    for k in &requested_keys {
                        if let Some(raw_uri) = icons_obj.get(k).and_then(Value::as_str) {
                            decoded.push((k.clone(), decode_icon_data_uri(raw_uri)));
                        } else {
                            decoded.push((k.clone(), None));
                        }
                    }
                } else {
                    for k in requested_keys {
                        decoded.push((k, None));
                    }
                }
                Self::push_async(&q, AsyncUiUpdate::IconsLoaded(decoded));
            },
        );
    }

    // ── 快捷启动页 3 区块垂直拖拽排序生命周期 ────────────────────────────────

    pub(super) fn begin_home_section_drag(
        &mut self,
        section_id: String,
        src_idx: usize,
        cur_x: f32,
        cur_y: f32,
        cx: &mut Context<Self>,
    ) {
        self.home_section_drag = Some(HomeSectionDrag::start(section_id, src_idx, cur_x, cur_y));
        cx.notify();
    }

    pub(super) fn handle_home_section_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.home_section_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_home_section_drag(cx);
            return;
        }
        let Some(mut drag) = self.home_section_drag.clone() else {
            return;
        };
        let len = normalize_home_section_order(&self.settings.home_section_order).len();
        let changed = drag.update_pointer(f32::from(ev.position.x), f32::from(ev.position.y), len);
        self.home_section_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn finish_home_section_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.home_section_drag.take() else {
            return;
        };
        let order = normalize_home_section_order(&self.settings.home_section_order);
        if drag.active {
            if let Some(next_order) = reorder_string_slice(&order, drag.src_idx, drag.drop_idx) {
                self.settings.home_section_order = next_order;
                self.persist_home_section_order(cx);
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn cancel_home_section_drag(&mut self, cx: &mut Context<Self>) {
        if self.home_section_drag.take().is_some() {
            cx.notify();
        }
    }

    // ── 常用固定卡片拖拽排序生命周期 ────────────────────────────────────────

    pub(super) fn handle_pinned_item_card_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        if self.pinned_item_card_drag.is_none() {
            return;
        }
        if ev.pressed_button != Some(MouseButton::Left) {
            self.finish_pinned_item_card_drag(cx);
            return;
        }
        let Some(mut drag) = self.pinned_item_card_drag.clone() else {
            return;
        };
        let changed = drag.update_pointer(f32::from(ev.position.x), f32::from(ev.position.y));
        self.pinned_item_card_drag = Some(drag);
        if changed {
            cx.notify();
        }
    }

    pub(super) fn finish_pinned_item_card_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.pinned_item_card_drag.take() else {
            return;
        };
        if drag.active {
            if let Some(target_cat) = drag.drop_category_id {
                self.assign_pinned_item_category(&drag.item_id, &target_cat, cx);
                return;
            }
            if drag.src_idx != drag.hover_idx {
                let visible_ids: Vec<String> = super::pinned_categories::filter_and_sort_pinned_items(
                    &self.settings.pinned_items,
                    &self.settings.pinned_categories,
                    &self.active_pinned_category_id,
                    &self.settings.pinned_sort_mode,
                )
                .into_iter()
                .map(|p| p.id)
                .collect();
                if drag.src_idx < visible_ids.len() && drag.hover_idx < visible_ids.len() {
                    let src_id = &visible_ids[drag.src_idx];
                    let dst_id = &visible_ids[drag.hover_idx];
                    if let (Some(a), Some(b)) = (
                        self.settings.pinned_items.iter().position(|p| &p.id == src_id),
                        self.settings.pinned_items.iter().position(|p| &p.id == dst_id),
                    ) {
                        let moved = self.settings.pinned_items.remove(a);
                        let target = b.min(self.settings.pinned_items.len());
                        self.settings.pinned_items.insert(target, moved);
                        if self.settings.pinned_sort_mode == "frequency" {
                            self.settings.pinned_sort_mode = "manual".to_string();
                            self.save_settings_patch(json!({
                                "pinnedSortMode": "manual",
                                "uiPreferences": { "pinnedSortMode": "manual" }
                            }));
                        }
                        self.persist_pinned_items(cx);
                        return;
                    }
                }
            }
        }
        cx.notify();
    }

    // ── 1. 设置抽屉「快捷启动页」3 复选项可拖拽排序卡片 ─────────────────────

    pub(super) fn render_prefs_home_sections_list(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let order = normalize_home_section_order(&self.settings.home_section_order);
        let active_drag = self.home_section_drag.as_ref().filter(|d| d.active);
        let drag_src_idx = active_drag.map(|d| d.src_idx);
        let drag_drop_idx = active_drag.map(|d| d.drop_idx);
        let total = order.len();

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
            .gap(px(5.0))
            .child(
                div()
                    .w_full()
                    .text_start_dir()
                    .text_size(fpx(TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("拖拽调整启动页模块上下顺序，右侧开关控制显示")),
            )
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .overflow_hidden()
                    .children(order.iter().enumerate().map(|(idx, sid)| {
                        let enabled = self.is_home_section_enabled(sid);
                        let is_last = idx + 1 >= total;
                        let is_dragging_self = drag_src_idx == Some(idx);
                        let show_drop_before = drag_drop_idx == Some(idx)
                            && drag_src_idx.is_some_and(|s| idx != s && idx != s + 1);
                        let show_drop_after_last = is_last
                            && drag_drop_idx == Some(total)
                            && drag_src_idx.is_some_and(|s| s + 1 != total);
                        let sid_drag = sid.clone();
                        let sid_toggle = sid.clone();

                        v_flex()
                            .w_full()
                            .when(show_drop_before, |col| col.child(render_drop_line()))
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("prefs-home-sec-{sid}")))
                                    .w_full()
                                    .h(px(HOME_SECTION_ROW_H))
                                    .px(px(9.0))
                                    .gap(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .cursor_grab()
                                    .when(idx > 0 && !show_drop_before, |r| {
                                        r.border_t_1().border_color(pal.border_hairline)
                                    })
                                    .when(!enabled && !is_dragging_self, |r| r.opacity(0.58))
                                    .when(is_dragging_self, |r| r.opacity(0.32).bg(pal.control_track))
                                    .when(active_drag.is_none(), |r| r.hover(|s| s.bg(pal.wash)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.begin_home_section_drag(
                                                sid_drag.clone(),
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
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("grip-vertical", 12.5)
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(
                                                div()
                                                    .w(px(16.0))
                                                    .h(px(16.0))
                                                    .rounded(px(4.0))
                                                    .bg(if enabled {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.control_track
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if enabled {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    })
                                                    .child(format!("{}", idx + 1)),
                                            )
                                            .child(
                                                lucide_svg(home_section_icon(sid), 13.0)
                                                    .text_color(if enabled {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_muted
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .truncate()
                                                    .child(home_section_label(sid)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!("prefs-home-tg-{sid}")))
                                            .flex_shrink_0()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.toggle_home_section_enabled(&sid_toggle, cx);
                                            }))
                                            .child(switch_pill(enabled, pal)),
                                    ),
                            )
                            .when(show_drop_after_last, |col| col.child(render_drop_line()))
                    })),
            )
    }

    pub(super) fn render_home_section_drag_scrim(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let drag = self.home_section_drag.clone();
        let active = drag.as_ref().is_some_and(|d| d.active);
        let label = drag
            .as_ref()
            .map(|d| home_section_label(&d.section_id))
            .unwrap_or_default();
        let icon = drag
            .as_ref()
            .map(|d| home_section_icon(&d.section_id))
            .unwrap_or("layers");
        let cur_x = drag.as_ref().map(|d| d.cur_x).unwrap_or(0.0);
        let cur_y = drag.as_ref().map(|d| d.cur_y).unwrap_or(0.0);

        div()
            .id("home-section-drag-scrim")
            .absolute()
            .inset_0()
            .cursor_grabbing()
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_home_section_drag_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_home_section_drag(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_home_section_drag(cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.cancel_home_section_drag(cx);
                }),
            )
            .when(active, |root| {
                root.child(
                    h_dir()
                        .absolute()
                        .left(px((cur_x - 100.0).max(8.0)))
                        .top(px((cur_y - 16.0).max(8.0)))
                        .h(px(32.0))
                        .px(px(11.0))
                        .gap(px(7.0))
                        .items_center()
                        .rounded(px(R_CONTROL))
                        .bg(pal.popover_bg)
                        .border_1()
                        .border_color(pal.accent)
                        .shadow(floating_shadows(pal.dark))
                        .child(lucide_svg(icon, 13.0).text_color(pal.accent_text))
                        .child(
                            div()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(label),
                        ),
                )
            })
    }

    // ── 2. 快捷启动页「常用固定」原生图标网格卡片区 ────────────────────────

    pub(super) fn render_home_pinned_items_section(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible_items = super::pinned_categories::filter_and_sort_pinned_items(
            &self.settings.pinned_items,
            &self.settings.pinned_categories,
            &self.active_pinned_category_id,
            &self.settings.pinned_sort_mode,
        );
        let sort_is_freq = self.settings.pinned_sort_mode == "frequency";
        let active_card_drag = self.pinned_item_card_drag.as_ref().filter(|d| d.active);
        let drag_src_id = active_card_drag.map(|d| d.item_id.as_str());
        let drag_hover_idx = active_card_drag
            .filter(|d| d.drop_category_id.is_none())
            .map(|d| d.hover_idx);
        let native_icons = self.settings.icon_style == "native";

        let drop_hl_bg = pal.accent_soft;
        let drop_hl_border = pal.accent;
        v_flex()
            .id("home-pinned-items-dropzone")
            .gap(spx(8.0))
            .rounded(spx(R_CARD))
            .border_1()
            .border_color(gpui_kit::transparent_black())
            .drag_over::<gpui_kit::ExternalPaths>(move |s, _, _, _| {
                s.bg(drop_hl_bg).border_color(drop_hl_border)
            })
            .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                this.ingest_dropped_pinned_paths(paths.paths(), cx);
            }))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(spx(8.0))
                    .child(
                        h_dir()
                            .gap(spx(6.0))
                            .items_center()
                            .child(
                                lucide_svg("pin", scale_dim(14.0))
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .text_size(fpx(TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("快速启动")),
                            )
                            .when(!visible_items.is_empty(), |r| {
                                r.child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("单击打开 · 拖入应用/快捷方式 · 拖拽调序 · Alt+1~9 快启")),
                                )
                            }),
                    )
                    .child(
                        h_dir()
                            .gap(spx(6.0))
                            .items_center()
                            .when(!self.settings.pinned_items.is_empty(), |row| {
                                row.child(
                                    h_dir()
                                        .id("home-pitem-sort-toggle")
                                        .h(spx(25.0))
                                        .px(spx(8.5))
                                        .gap(spx(4.5))
                                        .rounded(spx(R_CONTROL))
                                        .bg(if sort_is_freq {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .border_1()
                                        .border_color(if sort_is_freq {
                                            pal.accent
                                        } else {
                                            pal.border_subtle
                                        })
                                        .items_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_pinned_sort_mode(cx);
                                        }))
                                        .child(
                                            lucide_svg(
                                                if sort_is_freq { "flame" } else { "arrow-up-down" },
                                                scale_dim(12.0),
                                            )
                                            .text_color(if sort_is_freq {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        )
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if sort_is_freq {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_primary
                                                })
                                                .child(if sort_is_freq {
                                                    i18n::tr_zh("按频次")
                                                } else {
                                                    i18n::tr_zh("手动排序")
                                                }),
                                        ),
                                )
                            })
                            .child(
                                h_dir()
                                    .id("home-add-pinned-category")
                                    .h(spx(25.0))
                                    .px(spx(8.5))
                                    .gap(spx(4.5))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_pinned_category_modal(None, window, cx);
                                    }))
                                    .child(
                                        lucide_svg("folder-plus", scale_dim(12.5))
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("新建分类")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("home-add-local-launch")
                                    .h(spx(25.0))
                                    .px(spx(9.0))
                                    .gap(spx(5.0))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.open_pinned_item_editor_new(window, cx);
                                    }))
                                    .child(
                                        lucide_svg("plus", scale_dim(12.5))
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("添加本地启动")),
                                    ),
                            ),
                    ),
            )
            .children(self.render_pinned_categories_bar(pal, cx))
            .child(if visible_items.is_empty() {
                h_dir()
                    .px(spx(12.0))
                    .py(spx(10.0))
                    .rounded(spx(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(spx(8.0))
                    .items_center()
                    .child(
                        lucide_svg("pin", scale_dim(14.0))
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(fpx(TYPE_CAPTION))
                            .text_color(pal.text_secondary)
                            .text_start_dir()
                            .child(i18n::tr_zh(
                                "暂无启动项 — 可直接拖入软件、快捷方式、文件或文件夹，在搜索结果右键「固定到启动页」，或点击右上角手动添加并设置直达关键词",
                            )),
                    )
                    .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .gap(spx(8.0))
                    .flex_wrap()
                    .children(visible_items.iter().enumerate().map(|(idx, item)| {
                        let item_open = item.clone();
                        let item_ctx = item.clone();
                        let drag_id = item.id.clone();
                        let drag_title = item.title.clone();
                        let is_dragging_self = drag_src_id == Some(item.id.as_str());
                        let is_drop_target =
                            drag_hover_idx == Some(idx) && !is_dragging_self && active_card_drag.is_some();

                        let rt = if item.kind == "folder" {
                            "file"
                        } else {
                            item.kind.as_str()
                        };
                        let (icon_key, _, _) = resolve_icon_request_fields(
                            &item.title,
                            &item.target,
                            item.is_directory,
                            rt,
                            None,
                        );
                        let native_img = if native_icons {
                            self.icon_cache.get(&icon_key).and_then(|o| o.clone())
                        } else {
                            None
                        };
                        let kw_badge = item.keywords.first().cloned();
                        let hotkey_num = if idx < 9 { Some(idx + 1) } else { None };
                        let fallback_icon = pinned_item_fallback_icon(item);
                        let tooltip_text = {
                            let mut parts = vec![item.title.clone()];
                            if !item.keywords.is_empty() {
                                let kws = item.keywords.join(", ");
                                parts.push(i18n::tr_zh_fmt_str("关键词: {{kw}}", &[("kw", &kws)]));
                            }
                            if item.missing {
                                parts.push(i18n::tr_zh_str("目标路径不存在，右键可重新定位"));
                            } else {
                                parts.push(item.target.clone());
                            }
                            parts.join("\n")
                        };

                        h_dir()
                            .id(SharedString::from(format!("home-pitem-{idx}")))
                            .w(spx(158.0))
                            .h(spx(46.0))
                            .px(spx(9.5))
                            .gap(spx(8.5))
                            .rounded(spx(R_CARD))
                            .bg(if is_drop_target {
                                pal.accent_soft
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if is_drop_target {
                                pal.accent
                            } else if item.missing {
                                pal.warning
                            } else {
                                pal.border_subtle
                            })
                            .items_center()
                            .cursor_pointer()
                            .when(is_dragging_self, |c| c.opacity(0.35))
                            .when(!is_dragging_self, |c| {
                                c.hover(|s| s.bg(pal.wash).border_color(pal.border_strong))
                            })
                            .tooltip(move |w, cx| {
                                gpui_kit::component::tooltip::Tooltip::new(tooltip_text.clone())
                                    .build(w, cx)
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    this.pinned_item_card_drag = Some(PinnedItemCardDrag::start(
                                        drag_id.clone(),
                                        drag_title.clone(),
                                        idx,
                                        f32::from(ev.position.x),
                                        f32::from(ev.position.y),
                                    ));
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                if let Some(ref mut d) = this.pinned_item_card_drag {
                                    if d.active && (d.hover_idx != idx || d.drop_category_id.is_some()) {
                                        d.hover_idx = idx;
                                        d.drop_category_id = None;
                                        cx.notify();
                                    }
                                }
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this
                                    .pinned_item_card_drag
                                    .as_ref()
                                    .is_some_and(|d| d.active)
                                {
                                    return;
                                }
                                this.pinned_item_card_drag = None;
                                this.open_pinned_launch_item(&item_open, false, window, cx);
                            }))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.context_menu = None;
                                    this.pinned_item_ctx_menu = Some(PinnedItemContextMenuState {
                                        x: f32::from(ev.position.x),
                                        y: f32::from(ev.position.y),
                                        item: item_ctx.clone(),
                                    });
                                    cx.notify();
                                }),
                            )
                            .child(
                                div()
                                    .size(spx(26.0))
                                    .rounded(spx(6.0))
                                    .bg(pal.surface_elevated)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(if let Some(img_arc) = native_img {
                                        gpui_kit::img(img_arc)
                                            .size(spx(20.0))
                                            .into_any_element()
                                    } else {
                                        lucide_svg(fallback_icon, scale_dim(15.0))
                                            .text_color(if item.missing {
                                                pal.warning
                                            } else {
                                                pal.accent_text
                                            })
                                            .into_any_element()
                                    }),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(spx(1.5))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .text_start_dir()
                                            .truncate()
                                            .child(item.title.clone()),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(spx(4.0))
                                            .items_center()
                                            .when_some(kw_badge, |r, kw| {
                                                r.child(
                                                    div()
                                                        .px(spx(4.5))
                                                        .rounded(spx(3.5))
                                                        .bg(pal.accent_soft)
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .truncate()
                                                        .child(ltr_isolate(&kw)),
                                                )
                                            })
                                            .when(item.missing, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .text_color(pal.warning)
                                                        .child(i18n::tr_zh("路径失效")),
                                                )
                                            })
                                            .when(!item.missing && item.keywords.is_empty(), |r| {
                                                r.when_some(hotkey_num, |rr, n| {
                                                    rr.child(
                                                        div()
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(format!("Alt+{n}")),
                                                    )
                                                })
                                            }),
                                    ),
                            )
                    }))
                    .child(
                        h_dir()
                            .id("home-pitem-drop-ghost-card")
                            .min_w(spx(148.0))
                            .h(spx(46.0))
                            .px(spx(11.0))
                            .gap(spx(7.0))
                            .rounded(spx(R_CARD))
                            .bg(gpui_kit::transparent_black())
                            .border_1()
                            .border_color(pal.border_subtle)
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash).border_color(pal.accent))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_pinned_item_editor_new(window, cx);
                            }))
                            .child(
                                lucide_svg("plus", scale_dim(13.5))
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("拖入程序 / 快捷方式")),
                            ),
                    )
                    .into_any_element()
            })
    }

    // ── 3. 启动页固定卡片右键菜单 ────────────────────────────────────────────

    pub(super) fn render_pinned_item_context_menu(
        &self,
        menu: &PinnedItemContextMenuState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let item_open = menu.item.clone();
        let item_edit = menu.item.clone();
        let item_relocate_id = menu.item.id.clone();
        let item_folder = menu.item.clone();
        let item_del_id = menu.item.id.clone();
        let can_open_folder =
            !menu.item.target.starts_with("http://")
                && !menu.item.target.starts_with("https://")
                && !menu.item.target.starts_with("cmd://")
                && !menu.item.target.starts_with("ws://");

        let menu_row = |id: &'static str, icon: &'static str, label: SharedString, danger: bool| {
            h_dir()
                .id(id)
                .w_full()
                .h(spx(29.0))
                .px(spx(9.0))
                .gap(spx(8.0))
                .rounded(spx(R_CONTROL))
                .items_center()
                .cursor_pointer()
                .hover(|s| s.bg(pal.wash_strong))
                .child(
                    lucide_svg(icon, scale_dim(13.0))
                        .text_color(if danger { pal.danger } else { pal.text_secondary }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if danger { pal.danger } else { pal.text_primary })
                        .text_start_dir()
                        .truncate()
                        .child(label),
                )
        };

        div()
            .id("pitem-ctx-backdrop")
            .absolute()
            .inset_0()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.pinned_item_ctx_menu = None;
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _, _, cx| {
                    this.pinned_item_ctx_menu = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pitem-ctx-card")
                    .absolute()
                    .left(px(menu.x.max(8.0)))
                    .top(px(menu.y.max(8.0)))
                    .min_w(spx(210.0))
                    .max_w(spx(280.0))
                    .p(spx(5.0))
                    .rounded(spx(R_OVERLAY))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .gap(spx(2.0))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(
                        menu_row("pitem-ctx-open", "external-link", i18n::tr_zh("打开"), false)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pinned_item_ctx_menu = None;
                                this.open_pinned_launch_item(&item_open, false, window, cx);
                            })),
                    )
                    .child(
                        menu_row(
                            "pitem-ctx-edit",
                            "pencil",
                            i18n::tr_zh("编辑名称与启动关键词..."),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pinned_item_ctx_menu = None;
                            this.open_pinned_item_editor_for_item(&item_edit, window, cx);
                        })),
                    )
                    .child(
                        menu_row(
                            "pitem-ctx-relocate",
                            "folder-search",
                            i18n::tr_zh("重新定位目标..."),
                            false,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pinned_item_ctx_menu = None;
                            this.browse_local_launch_target(Some(item_relocate_id.clone()), cx);
                        })),
                    )
                    .when(can_open_folder, |col| {
                        col.child(
                            menu_row(
                                "pitem-ctx-folder",
                                "folder-open",
                                i18n::tr_zh("打开所在文件夹"),
                                false,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.pinned_item_ctx_menu = None;
                                this.open_pinned_launch_item(&item_folder, true, window, cx);
                            })),
                        )
                    })
                    .when(!self.settings.pinned_categories.is_empty(), |col| {
                        let item_id_cat = menu.item.id.clone();
                        let cur_cat_id = menu.item.category_id.clone();
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .px(spx(8.0))
                                .py(spx(5.0))
                                .gap(spx(5.0))
                                .child(
                                    div()
                                        .text_size(fpx(TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("移动到分类")),
                                )
                                .child(
                                    h_dir()
                                        .flex_wrap()
                                        .gap(spx(4.0))
                                        .child({
                                            let iid = item_id_cat.clone();
                                            let is_cur = cur_cat_id.is_empty();
                                            div()
                                                .id("pitem-ctx-cat-none")
                                                .px(spx(7.0))
                                                .py(spx(2.0))
                                                .rounded(px(99.0))
                                                .cursor_pointer()
                                                .bg(if is_cur {
                                                    pal.accent_soft
                                                } else {
                                                    pal.surface_elevated
                                                })
                                                .border_1()
                                                .border_color(if is_cur {
                                                    pal.accent
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .text_size(fpx(TYPE_CAPTION))
                                                .text_color(if is_cur {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.pinned_item_ctx_menu = None;
                                                    this.assign_pinned_item_category(&iid, "", cx);
                                                }))
                                                .child(i18n::tr_zh("未分类"))
                                        })
                                        .children(self.settings.pinned_categories.iter().enumerate().map(
                                            |(ci, cat)| {
                                                let iid = item_id_cat.clone();
                                                let cid = cat.id.clone();
                                                let is_cur = cur_cat_id == cat.id;
                                                div()
                                                    .id(SharedString::from(format!("pitem-ctx-cat-{ci}")))
                                                    .px(spx(7.0))
                                                    .py(spx(2.0))
                                                    .rounded(px(99.0))
                                                    .cursor_pointer()
                                                    .bg(if is_cur {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.surface_elevated
                                                    })
                                                    .border_1()
                                                    .border_color(if is_cur {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(if is_cur {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.pinned_item_ctx_menu = None;
                                                        this.assign_pinned_item_category(&iid, &cid, cx);
                                                    }))
                                                    .child(cat.name.clone())
                                            },
                                        )),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    .child(
                        menu_row(
                            "pitem-ctx-unpin",
                            "pin-off",
                            i18n::tr_zh("从启动页取消固定"),
                            true,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pinned_item_ctx_menu = None;
                            this.remove_pinned_item_by_id(&item_del_id, cx);
                        })),
                    ),
            )
    }

    // ── 4. 新建 / 编辑「本地启动与关键词」模态窗 ─────────────────────────────

    pub(super) fn render_pinned_item_editor_modal(
        &self,
        modal: &PinnedItemEditorModalState,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_edit = modal.editing_id.is_some();
        let show_on_home = modal.show_on_home;

        let modern_field_box = |p: GpuiPalette| {
            h_dir()
                .w_full()
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .bg(p.surface_elevated)
                .border_1()
                .border_color(p.border_subtle)
                .items_center()
                .gap(px(6.0))
        };

        div()
            .id("pitem-editor-backdrop")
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
                    this.pinned_item_editor_modal = None;
                    cx.notify();
                }),
            )
            .child(
                v_flex()
                    .id("pitem-editor-card")
                    .w(px(504.0))
                    .max_w(px(540.0))
                    .rounded(px(14.0))
                    .bg(pal.popover_bg)
                    .border_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
                    .overflow_hidden()
                    .occlude()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_drop(cx.listener(|this, paths: &gpui_kit::ExternalPaths, window, cx| {
                        if let Some(first) = paths.paths().first() {
                            let target = first.to_string_lossy().trim().to_string();
                            if !target.is_empty() {
                                let title = super::pinned_categories::derive_pinned_title_from_target(&target);
                                this.pitem_target_input.update(cx, |s, cx| s.set_value(target, window, cx));
                                let empty_title = this.pitem_title_input.read(cx).value().trim().is_empty();
                                if empty_title {
                                    this.pitem_title_input.update(cx, |s, cx| s.set_value(title, window, cx));
                                }
                                cx.notify();
                            }
                        }
                    }))
                    // 1. 高定 Header（柔光图标徽章 + 主副标题 + 规范关闭钮）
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
                                    .flex_1()
                                    .min_w_0()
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
                                            .child(lucide_svg("pin", 15.5).text_color(pal.accent_text)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(1.5))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_SUBHEAD))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(if is_edit {
                                                        i18n::tr_zh("编辑快速启动项与直达关键词")
                                                    } else {
                                                        i18n::tr_zh("添加本地启动项")
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh("支持直接拖入 .exe / .lnk / 文件夹，或点击浏览选择")),
                                            ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("pitem-editor-close")
                                    .size(px(28.0))
                                    .flex_shrink_0()
                                    .rounded(px(8.0))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pinned_item_editor_modal = None;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                            ),
                    )
                    .child(flat_divider(pal))
                    // 2. 主体表单区（现代 8px 微圆角矩形输入槽 + 双列紧凑栅格）
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(18.0))
                            .py(px(14.0))
                            .gap(px(12.0))
                            // 目标路径 + 浏览
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("目标程序、快捷方式 (.lnk) 或文件夹")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                modern_field_box(pal)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        lucide_svg("file-code", 13.5)
                                                            .flex_shrink_0()
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .child(Input::new(&self.pitem_target_input).appearance(false)),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("pitem-editor-browse")
                                                    .h(px(34.0))
                                                    .px(px(12.0))
                                                    .gap(px(5.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(8.0))
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_subtle)
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.browse_local_launch_target(None, cx);
                                                    }))
                                                    .child(lucide_svg("folder-open", 13.0).text_color(pal.text_secondary))
                                                    .child(i18n::tr_zh("浏览...")),
                                            ),
                                    ),
                            )
                            // 显示名称
                            .child(
                                v_flex()
                                    .gap(px(5.0))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("显示名称（留空自动取文件名）")),
                                    )
                                    .child(
                                        modern_field_box(pal).child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(Input::new(&self.pitem_title_input).appearance(false)),
                                        ),
                                    ),
                            )
                            // 双列紧凑栅格：自定义直达关键词 + 启动参数
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("直达关键词（可选，逗号分隔）")),
                                            )
                                            .child(
                                                modern_field_box(pal).child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(Input::new(&self.pitem_keywords_input).appearance(false)),
                                                ),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(fpx(TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("启动参数（可选）")),
                                            )
                                            .child(
                                                modern_field_box(pal).child(
                                                    div()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .child(Input::new(&self.pitem_args_input).appearance(false)),
                                                ),
                                            ),
                                    ),
                            )
                            // 所属分类
                            .when(!self.settings.pinned_categories.is_empty(), |col| {
                                let sel_cat = modal.category_id.clone();
                                col.child(
                                    v_flex()
                                        .gap(px(6.0))
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh("所属分类")),
                                        )
                                        .child(
                                            h_dir()
                                                .flex_wrap()
                                                .gap(px(6.0))
                                                .child({
                                                    let picked = sel_cat.is_empty();
                                                    div()
                                                        .id("pitem-ed-cat-none")
                                                        .px(px(10.0))
                                                        .py(px(4.5))
                                                        .rounded(px(8.0))
                                                        .cursor_pointer()
                                                        .bg(if picked {
                                                            pal.accent_soft
                                                        } else {
                                                            pal.surface_elevated
                                                        })
                                                        .border_1()
                                                        .border_color(if picked {
                                                            pal.accent
                                                        } else {
                                                            pal.border_subtle
                                                        })
                                                        .text_size(fpx(TYPE_CAPTION))
                                                        .font_weight(if picked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                        .text_color(if picked {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            if let Some(ref mut m) = this.pinned_item_editor_modal {
                                                                m.category_id.clear();
                                                                cx.notify();
                                                            }
                                                        }))
                                                        .child(i18n::tr_zh("未分类"))
                                                })
                                                .children(self.settings.pinned_categories.iter().enumerate().map(
                                                    |(ci, cat)| {
                                                        let cid = cat.id.clone();
                                                        let picked = sel_cat == cat.id;
                                                        let dot_c = super::pinned_categories::parse_hex_color_u32(&cat.color)
                                                            .map(|c| hex_alpha(c, 0xFF))
                                                            .unwrap_or(pal.accent);
                                                        h_dir()
                                                            .id(SharedString::from(format!("pitem-ed-cat-{ci}")))
                                                            .px(px(10.0))
                                                            .py(px(4.5))
                                                            .gap(px(5.5))
                                                            .items_center()
                                                            .rounded(px(8.0))
                                                            .cursor_pointer()
                                                            .bg(if picked {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_elevated
                                                            })
                                                            .border_1()
                                                            .border_color(if picked {
                                                                pal.accent
                                                            } else {
                                                                pal.border_subtle
                                                            })
                                                            .text_size(fpx(TYPE_CAPTION))
                                                            .font_weight(if picked { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                            .text_color(if picked {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_primary
                                                            })
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                if let Some(ref mut m) = this.pinned_item_editor_modal {
                                                                    m.category_id = cid.clone();
                                                                    cx.notify();
                                                                }
                                                            }))
                                                            .child(div().size(px(7.0)).rounded(px(99.0)).bg(dot_c))
                                                            .child(cat.name.clone())
                                                    },
                                                )),
                                        ),
                                )
                            })
                            // 在启动页显示开关（独立微晶浅底行）
                            .child(
                                h_dir()
                                    .id("pitem-editor-show-home")
                                    .w_full()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .rounded(px(9.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .items_center()
                                    .justify_between()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(ref mut m) = this.pinned_item_editor_modal {
                                            m.show_on_home = !m.show_on_home;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("在快捷启动页中显示此卡片")),
                                    )
                                    .child(switch_pill(show_on_home, pal)),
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
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(fpx(TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("输入直达关键词时自动置顶第 1 位")),
                            )
                            .child(
                                h_dir()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .id("pitem-editor-cancel")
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
                                                this.pinned_item_editor_modal = None;
                                                cx.notify();
                                            }))
                                            .child(i18n::t("common.cancel")),
                                    )
                                    .child(
                                        div()
                                            .id("pitem-editor-save")
                                            .h(px(32.0))
                                            .px(px(18.0))
                                            .rounded(px(8.0))
                                            .bg(pal.accent)
                                            .flex()
                                            .items_center()
                                            .cursor_pointer()
                                            .text_size(fpx(TYPE_CAPTION))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(gpui_kit::white())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_pinned_item_editor(cx);
                                            }))
                                            .child(i18n::tr_zh("保存")),
                                    ),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_section_order_normalizes_missing_and_duplicates() {
        let out = normalize_home_section_order(&[
            "history".into(),
            "bogus".into(),
            "history".into(),
            "pinnedItems".into(),
        ]);
        assert_eq!(out, vec!["history", "pinnedItems", "pinnedSearches"]);
    }

    #[test]
    fn reorder_string_slice_moves_across_bounds() {
        let base = vec![
            "pinnedItems".to_string(),
            "pinnedSearches".to_string(),
            "history".to_string(),
        ];
        assert_eq!(
            reorder_string_slice(&base, 2, 0),
            Some(vec![
                "history".to_string(),
                "pinnedItems".to_string(),
                "pinnedSearches".to_string()
            ])
        );
        assert_eq!(reorder_string_slice(&base, 1, 1), None);
        assert_eq!(reorder_string_slice(&base, 1, 2), None);
    }

    #[test]
    fn parse_keywords_input_dedups_and_supports_cn_comma() {
        let kws = parse_keywords_input(" edit , EP，edit;  代码编辑器 ");
        assert_eq!(kws, vec!["edit", "EP", "代码编辑器"]);
    }

    #[test]
    fn parse_pinned_items_preserves_lnk_and_dedups_case_insensitive_paths() {
        let raw = json!([
            {
                "title": "EditPlus",
                "target": "D:/Portable/EditPlus/editplus.lnk",
                "keywords": ["edit", "ep"]
            },
            {
                "title": "Duplicate",
                "target": "d:\\portable\\editplus\\editplus.lnk",
                "keywords": ["dup"]
            }
        ]);
        let parsed = parse_pinned_items_from_value(&raw);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].kind, "shortcut");
        assert_eq!(parsed[0].keywords, vec!["edit", "ep"]);
        assert!(parsed[0].show_on_home);
    }
}
