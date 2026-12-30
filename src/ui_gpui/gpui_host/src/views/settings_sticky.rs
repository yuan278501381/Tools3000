// ─────────────────────────────────────────────────────────────────────────────
// settings_sticky.rs — 设置中心会话级原地保活 (Anti-Evaporation) 与可见项归组引擎
//
// 职责：
//   - 管理用户在当前页/子页签/视图/筛选作用域下修改或重置过的设置项 ID 集合，
//     防止高级项改回默认或在「仅看已修改」态重置时从鼠标下瞬间蒸发跳行；
//   - 当页面、子页签、视图模式、筛选态或搜索态变化时自动清空保活集合；
//   - 封装当前页有效已修改计数、已停用模块搜索命中提示与按 Schema 原序稳定归组逻辑。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use tools3000_settings_model::{
    count_modified_settings_for_page, is_page_visible_in_sidebar, page_search_aliases,
    query_settings, PageDef, QueryFilter, SettingDef, SettingsI18n, SettingsViewMode, PAGES,
    SETTINGS_SCHEMA,
};

use crate::i18n;

/// 会话级原地保活追踪器（Anti-Evaporation Sticky Pinning）
pub(super) struct SettingsStickyTracker {
    ids: HashSet<&'static str>,
    scope_page: String,
    scope_sub_tab: String,
    scope_view_mode: SettingsViewMode,
    scope_modified_only: bool,
    scope_searching: bool,
}

impl SettingsStickyTracker {
    pub(super) fn new(page: &str, sub_tab: &str) -> Self {
        Self {
            ids: HashSet::new(),
            scope_page: page.to_string(),
            scope_sub_tab: sub_tab.to_string(),
            scope_view_mode: SettingsViewMode::Standard,
            scope_modified_only: false,
            scope_searching: false,
        }
    }

    pub(super) fn reset(&mut self, page: &str, sub_tab: &str, view_mode: SettingsViewMode) {
        self.ids.clear();
        self.scope_page.clear();
        self.scope_page.push_str(page);
        self.scope_sub_tab.clear();
        self.scope_sub_tab.push_str(sub_tab);
        self.scope_view_mode = view_mode;
        self.scope_modified_only = false;
        self.scope_searching = false;
    }

    pub(super) fn pin(&mut self, setting_id: &'static str) {
        self.ids.insert(setting_id);
    }

    pub(super) fn pin_by_hotkey_name(&mut self, hotkey_name: &str) {
        for def in SETTINGS_SCHEMA {
            if def.hotkey_or_action == hotkey_name {
                self.ids.insert(def.id);
            }
        }
    }

    pub(super) fn clear(&mut self) {
        self.ids.clear();
    }

    /// 作用域自校验守卫：切页、切子页签、切简洁/标准/高级视图、进出「仅看已修改」或搜索态切换时自动清空
    pub(super) fn sync_scope(
        &mut self,
        page: &str,
        sub_tab: &str,
        view_mode: SettingsViewMode,
        modified_only: bool,
        searching: bool,
    ) {
        if self.scope_page != page
            || self.scope_sub_tab != sub_tab
            || self.scope_view_mode != view_mode
            || self.scope_modified_only != modified_only
            || self.scope_searching != searching
        {
            self.ids.clear();
            self.scope_page = page.to_string();
            self.scope_sub_tab = sub_tab.to_string();
            self.scope_view_mode = view_mode;
            self.scope_modified_only = modified_only;
            self.scope_searching = searching;
        }
    }

    pub(super) fn ids(&self) -> &HashSet<&'static str> {
        &self.ids
    }
}

/// 方案 B（极简克制 · 局部页内精确化）：
/// - 非搜索态严格按当前页面/子页签统计真实已修改项数，纯信息/工具页与 0 修改页完全隐身，零跨页数字串联；
/// - 全局搜索态严格统计当前搜索结果中的已修改项数，确保按钮计数与筛选结果 1:1 对齐。
pub(super) fn compute_effective_modified_count(
    domains: &HashMap<String, Value>,
    settings_i18n: &SettingsI18n,
    page_id: &str,
    sub_tab: &str,
    search_query: &str,
    view_mode: SettingsViewMode,
    searching: bool,
) -> usize {
    if searching {
        let mod_search_filter = QueryFilter {
            page_id,
            sub_tab,
            search_query,
            modified_only: true,
            view_mode,
            page_advanced_expanded: true,
            sticky_ids: None,
        };
        query_settings(domains, settings_i18n, &mod_search_filter)
            .ordered_visible_items
            .len()
    } else {
        count_modified_settings_for_page(domains, page_id, sub_tab)
    }
}

/// 全局搜索命中但所属模块已停用时，收集一键启用提示卡片
pub(super) fn collect_disabled_search_hit_pages(
    searching: bool,
    search_query: &str,
    active_plugins: &HashSet<String>,
    primary_items: &[&'static SettingDef],
) -> Vec<&'static PageDef> {
    if !searching {
        return Vec::new();
    }
    let q_low = search_query.trim().to_ascii_lowercase();
    PAGES
        .iter()
        .filter(|p| !is_page_visible_in_sidebar(p, active_plugins))
        .filter(|p| {
            let loc_title = i18n::t_or_str(p.label_key, p.fallback_zh, p.fallback_en)
                .to_ascii_lowercase();
            let loc_sub = i18n::t_or_str(p.subtitle_key, p.sub_fallback_zh, p.sub_fallback_en)
                .to_ascii_lowercase();
            loc_title.contains(&q_low)
                || loc_sub.contains(&q_low)
                || p.fallback_zh.to_ascii_lowercase().contains(&q_low)
                || p.fallback_en.to_ascii_lowercase().contains(&q_low)
                || p.sub_fallback_zh.to_ascii_lowercase().contains(&q_low)
                || p.sub_fallback_en.to_ascii_lowercase().contains(&q_low)
                || page_search_aliases(p.id).to_ascii_lowercase().contains(&q_low)
                || primary_items.iter().any(|d| d.page_id == p.id)
        })
        .collect()
}

/// 按 `(section_zh, section_en)` 100% 遵循 `SETTINGS_SCHEMA` 原始单调顺序稳定归组：
/// - 彻底根治同卡片跨桶拼接引发的行上下暴跳与同名卡片分裂；
/// - 在「文本识别与翻译 -> 翻译」正常浏览态，工作台已可视化承载通道/Claude/AI 风格与术语表，
///   避免与底部通用 Schema 行上下重复（全局搜索与「仅看已修改」模式下依然完整可检可调）。
pub(super) fn group_visible_settings_into_sections(
    ordered_visible_items: &[&'static SettingDef],
    searching: bool,
    modified_only: bool,
    active_page: &str,
    active_sub_tab: &str,
) -> Vec<(&'static str, &'static str, Vec<&'static SettingDef>)> {
    let suppress_ocr_translate_workbench_ids =
        !searching && !modified_only && active_page == "ocr" && active_sub_tab == "translate";
    let mut grouped_sections: Vec<(&'static str, &'static str, Vec<&'static SettingDef>)> =
        Vec::new();
    for def in ordered_visible_items {
        if suppress_ocr_translate_workbench_ids
            && matches!(
                def.id,
                "tr-provider"
                    | "tr-claude-url"
                    | "tr-claude-model"
                    | "tr-claude-key"
                    | "tr-prompt-preset"
                    | "tr-custom-prompt"
                    | "tr-glossary"
            )
        {
            continue;
        }
        let sec_zh = if def.section_zh.is_empty() {
            "常用配置"
        } else {
            def.section_zh
        };
        let sec_en = if def.section_en.is_empty() {
            "General Options"
        } else {
            def.section_en
        };
        if let Some(existing) = grouped_sections.iter_mut().find(|(zh, _, _)| *zh == sec_zh) {
            existing.2.push(*def);
        } else {
            grouped_sections.push((sec_zh, sec_en, vec![*def]));
        }
    }
    grouped_sections
}

/// 生成「展开更多可调选项」折叠揭示卡的隐藏高级项多语言名预览摘要
#[allow(clippy::too_many_arguments)]
pub(super) fn build_hidden_advanced_preview_summary(
    domains: &HashMap<String, Value>,
    settings_i18n: &SettingsI18n,
    page_id: &str,
    sub_tab: &str,
    search_query: &str,
    modified_only: bool,
    view_mode: SettingsViewMode,
    sticky_ids: &HashSet<&'static str>,
) -> String {
    let preview_filter = QueryFilter {
        page_id,
        sub_tab,
        search_query,
        modified_only,
        view_mode,
        page_advanced_expanded: true,
        sticky_ids: Some(sticky_ids),
    };
    let preview_out = query_settings(domains, settings_i18n, &preview_filter);
    let preview_names: Vec<String> = preview_out
        .advanced_items
        .iter()
        .take(4)
        .map(|d| i18n::t_or_str(d.label_key, d.fallback_zh, d.fallback_en))
        .collect();
    let total_adv = preview_out.advanced_items.len();
    if preview_names.is_empty() {
        i18n::t_or_str(
            "",
            "点击展开查看当前页面的全部进阶与细化配置",
            "Click to reveal all advanced options for this page",
        )
    } else {
        let joined = preview_names.join(" · ");
        if total_adv > 4 {
            let count_s = total_adv.to_string();
            super::fmt_bilingual(
                "包含：{{items}} 等 {{count}} 项",
                "Includes: {{items}} ({{count}} total)",
                &[("items", joined.as_str()), ("count", count_s.as_str())],
            )
        } else {
            super::fmt_bilingual(
                "包含：{{items}}",
                "Includes: {{items}}",
                &[("items", joined.as_str())],
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sticky_tracker_retains_within_scope_and_clears_on_scope_transition() {
        let mut tracker = SettingsStickyTracker::new("general", "");
        tracker.pin("gen-theme");
        assert!(tracker.ids().contains("gen-theme"));

        // 同一作用域不清空
        tracker.sync_scope("general", "", SettingsViewMode::Standard, false, false);
        assert!(tracker.ids().contains("gen-theme"));

        // 切入「仅看已修改」立即清空保活集合
        tracker.sync_scope("general", "", SettingsViewMode::Standard, true, false);
        assert!(tracker.ids().is_empty());

        // 再次保活后切换页面自动清空
        tracker.pin("gen-lang");
        tracker.sync_scope("ocr", "translate", SettingsViewMode::Standard, true, false);
        assert!(tracker.ids().is_empty());
    }
}
