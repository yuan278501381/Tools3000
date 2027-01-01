// ─────────────────────────────────────────────────────────────────────────────
// settings_domain_sync.rs — 配置层自动脏域推送消费与局部刷新路由 (SSOT)
//
// 职责：
//   1. 将 C++ ConfigDomainSyncBridge 下发的 "settings:domainsInvalidated" 脏域列表
//      规范化并映射到消费该域的设置页面集合；
//   2. 当前停留在消费页时触发增量 RPC 刷新；不在消费页时立刻清除 self.domains 陈旧缓存，
//      杜绝任何子窗口/托盘/快捷键改配置后设置界面显示陈旧值。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;

use gpui_kit::Context;
use serde_json::{json, Value};

use super::{is_ipc_connected, SettingsAppView};

/// 全局搜索 (`Ctrl+K`) 与「仅看已修改」跨页检索时按需水合的全量只读配置域清单 (SSOT)。
/// 严格遵守 `DEMAND_START` 铁律：仅执行只读 `*.getSettings` / `*.getConfig` / `*.getState`，
/// 绝不触发 `search.warmup` 等重型后台服务启动。
pub(super) const GLOBAL_QUERY_HYDRATION_DOMAINS: &[&str] = &[
    "general",
    "capture",
    "recording",
    "ocr",
    "translate",
    "clipboard",
    "gesture",
    "hotcorner",
    "text_expander",
    "window_manager",
    "keyboard_remapper",
    "search",
    "dialog",
    "file_locksmith",
    "picasa",
    "keycast",
    "spotlight",
    "screenAnnotator",
    "remote",
];

fn hydration_flag_key(canon: &str) -> String {
    format!("_dom_req:{canon}")
}

fn is_global_query_domain(canon: &str) -> bool {
    GLOBAL_QUERY_HYDRATION_DOMAINS.contains(&canon)
}

impl SettingsAppView {
    /// 当用户处于「全局搜索 (`Ctrl+K`)」或「仅看已修改」跨页视图时，按需只读拉取尚未加载的配置域，
    /// 彻底消除未访问页面在搜索结果中显示 `schema.rs` 假默认值的问题。
    pub(super) fn ensure_domains_hydrated_for_global_query(
        &mut self,
        searching: bool,
        modified_only: bool,
        cx: &mut Context<Self>,
    ) {
        if (!searching && !modified_only) || !is_ipc_connected() {
            return;
        }
        for &canon in GLOBAL_QUERY_HYDRATION_DOMAINS {
            let primary_key = sync_domain_cache_keys(canon).first().copied().unwrap_or(canon);
            if self.domains.contains_key(primary_key) {
                continue;
            }
            let flag_key = hydration_flag_key(canon);
            if *self.ui_flags.get(&flag_key).unwrap_or(&false) {
                continue;
            }
            self.ui_flags.insert(flag_key, true);
            self.fetch_sync_domain_read_only(canon, cx);
        }
    }

    /// 清除全部域水合防重入标记（用于全量 `config:changed` 或设置窗重新打开时重新拉取真实配置）
    pub(super) fn clear_domain_hydration_flags(&mut self) {
        self.ui_flags.retain(|k, _| !k.starts_with("_dom_req:"));
    }

    /// 以只读方式增量拉取单个规范化同步域（遵循 `DEMAND_START` 零重型预热原则）
    fn fetch_sync_domain_read_only(&self, canon: &str, cx: &mut Context<Self>) {
        let active_page = self.active_page.as_str();
        match canon {
            "capture" => {
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                if active_page == "capture" {
                    self.fetch_rpc_into("_editable_layers_stats", "capture.getEditableLayersStats", json!({}), cx);
                }
            }
            "recording" => {
                self.fetch_rpc_into("recording", "recording.getSettings", json!({}), cx);
            }
            "ocr" => {
                self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                if active_page == "ocr" {
                    self.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                }
            }
            "translate" => {
                self.fetch_rpc_into("translate", "translate.getSettings", json!({}), cx);
            }
            "search" => {
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                if active_page == "search" {
                    self.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                }
            }
            "dialog" => {
                self.fetch_rpc_into("dialog", "dialog.getConfig", json!({}), cx);
                if active_page == "dialog_enhancer" {
                    self.fetch_rpc_into("_dlg_favs", "dialog.getFavorites", json!({}), cx);
                    self.fetch_rpc_into("_dlg_mems", "dialog.getAppMemories", json!({}), cx);
                    self.fetch_rpc_into("_dlg_black", "dialog.getBlacklist", json!({}), cx);
                }
            }
            "clipboard" => {
                self.fetch_rpc_into("clipboard", "clipboard.getSettings", json!({}), cx);
                if active_page == "clipboard" {
                    self.fetch_rpc_into("_clip_stats", "clipboard.getStats", json!({}), cx);
                }
            }
            "keycast" => {
                self.fetch_rpc_into("keycast", "keycast.getSettings", json!({}), cx);
            }
            "spotlight" => {
                self.fetch_rpc_into("spotlight", "spotlight.getSettings", json!({}), cx);
            }
            "screenAnnotator" => {
                self.fetch_rpc_into("screenAnnotator", "screenAnnotator.getSettings", json!({}), cx);
            }
            "picasa" => {
                self.fetch_rpc_into("picasa", "picasaViewer.getStatus", json!({}), cx);
            }
            "file_locksmith" => {
                self.fetch_rpc_into("file_locksmith", "system.getShellMenuConfig", json!({}), cx);
            }
            "keyboard_remapper" => {
                self.fetch_rpc_into("keyboard_remapper", "keyboardRemapper.getSettings", json!({}), cx);
            }
            "mouse_remapper" => {
                self.fetch_rpc_into("_mouse_remapper", "mouseRemapper.getSettings", json!({}), cx);
                if active_page == "keyboard_remapper" {
                    self.fetch_rpc_into("_mouse_devices", "mouseRemapper.listDevices", json!({}), cx);
                }
            }
            "window_manager" => {
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                if matches!(active_page, "window_manager" | "performance") {
                    self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                }
            }
            "text_expander" => {
                self.fetch_rpc_into("text_expander", "textExpander.getSettings", json!({}), cx);
                if active_page == "text_expander" {
                    self.fetch_rpc_into("_te_rules", "textExpander.listRules", json!({}), cx);
                }
            }
            "gesture" => {
                self.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                if active_page == "gesture" {
                    self.fetch_rpc_into("_gesture_profiles", "gesture.getProfiles", json!({}), cx);
                    self.fetch_rpc_into("_gesture_scopes", "gesture.getScopeRules", json!({}), cx);
                }
            }
            "hotcorner" => {
                self.fetch_rpc_into("hotcorner", "hotcorner.getSettings", json!({}), cx);
            }
            "remote" => {
                self.fetch_rpc_into("remote", "remote.getSettings", json!({}), cx);
                if active_page == "remote_boost" {
                    self.fetch_rpc_into("_remote_state", "remote.getState", json!({}), cx);
                }
            }
            "quicklook" => {
                self.fetch_rpc_into("_quicklook", "quicklook.getSettings", json!({}), cx);
            }
            "backup" => {
                self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
            }
            "workflows" => {
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "hotkeys" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
            }
            "plugins" => {
                self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
            }
            "general" => {
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
            }
            "autoTheme" => {
                self.fetch_rpc_into("__auto_theme_state", "general.getAutoThemeState", json!({}), cx);
            }
            "features" => {
                self.fetch_rpc_into("_features_cfg", "config.get", json!({ "key": "/features" }), cx);
            }
            "network" => {
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("_policy_locks", "general.getPolicyStatus", json!({}), cx);
            }
            "todo" => {
                self.fetch_rpc_into("todo", "config.get", json!({ "key": "/todo" }), cx);
            }
            "update" => {
                self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
            }
            "stats" => {
                self.fetch_rpc_into("_stats_settings", "stats.getSettings", json!({}), cx);
            }
            _ => {}
        }
    }

    /// 统一处理 C++ 后端下发的 `"settings:domainsInvalidated"` 脏域列表：
    /// - 包含 `"*"` 时触发与 `"config:changed"` 一致的全量缓存失效与当前页重拉；
    /// - 否则按去重后的规范化域名逐项刷新（当前在消费页或处于全局搜索/仅看已修改态 -> 立刻 RPC 刷新 UI；
    ///   不在消费页 -> 移除缓存键与水合标记防止陈旧读）。
    pub(super) fn handle_invalidated_domains(&mut self, domains: &[String], cx: &mut Context<Self>) {
        if domains.is_empty() {
            return;
        }
        if domains.iter().any(|d| d.trim() == "*") {
            self.reload_all_domains_for_config_changed(cx);
            return;
        }
        let mut seen: HashSet<&'static str> = HashSet::with_capacity(domains.len());
        for raw in domains {
            if let Some(canon) = normalize_sync_domain_name(raw)
                && seen.insert(canon) {
                    self.invalidate_single_sync_domain(canon, cx);
                }
        }
    }

    pub(super) fn invalidate_single_sync_domain(&mut self, domain: &str, cx: &mut Context<Self>) {
        let Some(canon) = normalize_sync_domain_name(domain) else {
            return;
        };
        let searching = !self.search_query.trim().is_empty();
        let consumed = is_sync_domain_visible_in_context(
            canon,
            self.active_page.as_str(),
            searching,
            self.modified_only,
        );

        if !consumed {
            for cache_key in sync_domain_cache_keys(canon) {
                self.domains.remove(*cache_key);
            }
            self.ui_flags.remove(&hydration_flag_key(canon));
            return;
        }

        self.ui_flags.insert(hydration_flag_key(canon), true);
        self.fetch_sync_domain_read_only(canon, cx);
    }
}

/// 规范化设置同步脏域名（兼容 camelCase / snake_case 与常见别名）
pub(super) fn normalize_sync_domain_name(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "capture" => Some("capture"),
        "recording" => Some("recording"),
        "ocr" => Some("ocr"),
        "translate" => Some("translate"),
        "search" => Some("search"),
        "dialog" | "dialog_enhancer" | "dialogEnhancer" => Some("dialog"),
        "clipboard" => Some("clipboard"),
        "keycast" => Some("keycast"),
        "spotlight" => Some("spotlight"),
        "screenAnnotator" | "screen_annotator" | "screenannotator" => Some("screenAnnotator"),
        "picasa" | "picasa_viewer" | "picasaViewer" => Some("picasa"),
        "file_locksmith" | "fileLocksmith" | "filelocksmith" => Some("file_locksmith"),
        "keyboard_remapper" | "keyboardRemapper" | "keyboardremapper" => Some("keyboard_remapper"),
        "mouse_remapper" | "mouseRemapper" | "mouseremapper" => Some("mouse_remapper"),
        "window_manager" | "windowManager" | "windowmanager" => Some("window_manager"),
        "text_expander" | "textExpander" | "textexpander" => Some("text_expander"),
        "gesture" => Some("gesture"),
        "hotcorner" | "hot_corner" | "hotCorner" => Some("hotcorner"),
        "remote" | "remote_boost" | "remoteBoost" => Some("remote"),
        "quicklook" | "quick_look" | "quickLook" => Some("quicklook"),
        "backup" => Some("backup"),
        "workflows" | "workflow" => Some("workflows"),
        "hotkeys" | "hotkey" => Some("hotkeys"),
        "plugins" | "plugin" => Some("plugins"),
        "general" => Some("general"),
        "autoTheme" | "auto_theme" | "autotheme" => Some("autoTheme"),
        "features" | "feature" => Some("features"),
        "network" => Some("network"),
        "todo" => Some("todo"),
        "update" | "updates" => Some("update"),
        "stats" => Some("stats"),
        _ => None,
    }
}

/// 返回消费指定同步脏域的设置页面列表（`"*"` 表示全站常驻全局域，任何页面均立即刷新）
pub(super) fn pages_consuming_sync_domain(domain: &str) -> &'static [&'static str] {
    match normalize_sync_domain_name(domain) {
        Some("capture") => &["capture", "hotkeys"],
        Some("recording") => &["capture"],
        Some("ocr") => &["ocr", "capture"],
        Some("translate") => &["ocr"],
        Some("search") => &["search", "hotkeys", "performance"],
        Some("dialog") => &["dialog_enhancer"],
        Some("clipboard") => &["clipboard"],
        Some("keycast") => &["keycast"],
        Some("spotlight") => &["spotlight"],
        Some("screenAnnotator") => &["spotlight"],
        Some("picasa") => &["picasa_viewer", "plugins"],
        Some("file_locksmith") => &["file_locksmith"],
        Some("keyboard_remapper") => &["keyboard_remapper"],
        Some("mouse_remapper") => &["keyboard_remapper"],
        Some("window_manager") => &[
            "window_manager",
            "performance",
            "gesture",
            "hotcorner",
            "keyboard_remapper",
        ],
        Some("text_expander") => &["text_expander"],
        Some("gesture") => &["gesture"],
        Some("hotcorner") => &["hotcorner"],
        Some("remote") => &["remote_boost"],
        Some("quicklook") => &["plugins"],
        Some("backup") => &["backup"],
        Some("workflows") => &["workflows", "gesture", "hotcorner", "keyboard_remapper"],
        Some("autoTheme") => &["general"],
        Some("features") => &["capture", "ocr", "plugins"],
        Some("network") => &["general", "ocr", "about"],
        Some("todo") => &["todo"],
        Some("update") => &["about", "general"],
        Some("stats") => &["stats"],
        Some("hotkeys") | Some("plugins") | Some("general") => &["*"],
        _ => &[],
    }
}

/// 判断指定设置页是否消费该同步脏域
pub(super) fn is_sync_domain_consumed_on_page(domain: &str, active_page: &str) -> bool {
    let pages = pages_consuming_sync_domain(domain);
    pages.contains(&"*") || pages.contains(&active_page)
}

/// 判断同步脏域在当前视图上下文（含全局搜索 / 仅看已修改跨页模式）下是否正在屏幕展示
pub(super) fn is_sync_domain_visible_in_context(
    domain: &str,
    active_page: &str,
    searching: bool,
    modified_only: bool,
) -> bool {
    let Some(canon) = normalize_sync_domain_name(domain) else {
        return false;
    };
    is_sync_domain_consumed_on_page(canon, active_page)
        || ((searching || modified_only) && is_global_query_domain(canon))
}

/// 返回非消费页下需要移除以防陈旧读的 `self.domains` 缓存键集合
pub(super) fn sync_domain_cache_keys(domain: &str) -> &'static [&'static str] {
    match normalize_sync_domain_name(domain) {
        Some("capture") => &["capture"],
        Some("recording") => &["recording"],
        Some("ocr") => &["ocr", "_ocr_status"],
        Some("translate") => &["translate"],
        Some("search") => &["search", "_search_status"],
        Some("dialog") => &["dialog", "_dlg_favs", "_dlg_mems", "_dlg_black"],
        Some("clipboard") => &["clipboard", "_clip_stats"],
        Some("keycast") => &["keycast"],
        Some("spotlight") => &["spotlight"],
        Some("screenAnnotator") => &["screenAnnotator"],
        Some("picasa") => &["picasa"],
        Some("file_locksmith") => &["file_locksmith"],
        Some("keyboard_remapper") => &["keyboard_remapper"],
        Some("mouse_remapper") => &["_mouse_remapper", "_mouse_devices"],
        Some("window_manager") => &["window_manager", "_wm_stats"],
        Some("text_expander") => &["text_expander", "_te_rules"],
        Some("gesture") => &["gesture", "_gesture_profiles", "_gesture_scopes"],
        Some("hotcorner") => &["hotcorner"],
        Some("remote") => &["remote", "_remote_state"],
        Some("quicklook") => &["_quicklook"],
        Some("backup") => &["_backup_settings"],
        Some("workflows") => &["_workflows"],
        Some("autoTheme") => &["__auto_theme_state"],
        Some("features") => &["features"],
        Some("todo") => &["todo"],
        _ => &[],
    }
}

/// 从 `"settings:domainsInvalidated"` 事件载荷解析脏域数组（兼容 `{"domains": [...]}` 与单字符串 `{"domain": "..."}`）
pub(super) fn parse_invalidated_domains_payload(payload: &Value) -> Vec<String> {
    if let Some(arr) = payload.get("domains").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
    }
    if let Some(single) = payload
        .get("domain")
        .or_else(|| payload.get("domains"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return vec![single.to_string()];
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_domain_consumer_matrix_covers_all_23_domains_and_aliases() {
        assert_eq!(pages_consuming_sync_domain("capture"), &["capture", "hotkeys"]);
        assert_eq!(pages_consuming_sync_domain("recording"), &["capture"]);
        assert_eq!(pages_consuming_sync_domain("ocr"), &["ocr", "capture"]);
        assert_eq!(pages_consuming_sync_domain("translate"), &["ocr"]);
        assert_eq!(
            pages_consuming_sync_domain("search"),
            &["search", "hotkeys", "performance"]
        );
        assert_eq!(pages_consuming_sync_domain("dialog"), &["dialog_enhancer"]);
        assert_eq!(pages_consuming_sync_domain("clipboard"), &["clipboard"]);
        assert_eq!(pages_consuming_sync_domain("keycast"), &["keycast"]);
        assert_eq!(pages_consuming_sync_domain("spotlight"), &["spotlight"]);
        assert_eq!(pages_consuming_sync_domain("screenAnnotator"), &["spotlight"]);
        assert_eq!(pages_consuming_sync_domain("picasa"), &["picasa_viewer", "plugins"]);
        assert_eq!(pages_consuming_sync_domain("file_locksmith"), &["file_locksmith"]);
        assert_eq!(
            pages_consuming_sync_domain("keyboard_remapper"),
            &["keyboard_remapper"]
        );
        assert_eq!(
            pages_consuming_sync_domain("mouse_remapper"),
            &["keyboard_remapper"]
        );
        assert_eq!(
            pages_consuming_sync_domain("window_manager"),
            &[
                "window_manager",
                "performance",
                "gesture",
                "hotcorner",
                "keyboard_remapper"
            ]
        );
        assert_eq!(pages_consuming_sync_domain("text_expander"), &["text_expander"]);
        assert_eq!(pages_consuming_sync_domain("gesture"), &["gesture"]);
        assert_eq!(pages_consuming_sync_domain("hotcorner"), &["hotcorner"]);
        assert_eq!(pages_consuming_sync_domain("remote"), &["remote_boost"]);
        assert_eq!(pages_consuming_sync_domain("quicklook"), &["plugins"]);
        assert_eq!(pages_consuming_sync_domain("hotkeys"), &["*"]);
        assert_eq!(pages_consuming_sync_domain("plugins"), &["*"]);
        assert_eq!(pages_consuming_sync_domain("general"), &["*"]);
        assert!(pages_consuming_sync_domain("unknown_domain").is_empty());

        // 别名兼容校验
        assert_eq!(normalize_sync_domain_name("screen_annotator"), Some("screenAnnotator"));
        assert_eq!(normalize_sync_domain_name("dialogEnhancer"), Some("dialog"));
        assert_eq!(normalize_sync_domain_name("quick_look"), Some("quicklook"));
        assert_eq!(normalize_sync_domain_name("mouseRemapper"), Some("mouse_remapper"));

        // 消费页判定与非消费页陈旧缓存清理键校验
        assert!(is_sync_domain_consumed_on_page("capture", "capture"));
        assert!(is_sync_domain_consumed_on_page("capture", "hotkeys"));
        assert!(!is_sync_domain_consumed_on_page("capture", "general"));
        assert!(is_sync_domain_consumed_on_page("ocr", "capture"));
        assert!(is_sync_domain_consumed_on_page("general", "about"));
        assert!(is_sync_domain_consumed_on_page("hotkeys", "capture"));
        assert!(is_sync_domain_consumed_on_page("plugins", "search"));

        assert_eq!(sync_domain_cache_keys("capture"), &["capture"]);
        assert_eq!(sync_domain_cache_keys("recording"), &["recording"]);
        assert_eq!(sync_domain_cache_keys("mouse_remapper")[0], "_mouse_remapper");
        assert_eq!(sync_domain_cache_keys("quicklook"), &["_quicklook"]);
        assert_eq!(sync_domain_cache_keys("screenAnnotator"), &["screenAnnotator"]);

        // 事件载荷解析校验
        assert_eq!(
            parse_invalidated_domains_payload(&json!({ "domains": ["capture", " recording ", ""] })),
            vec!["capture".to_string(), "recording".to_string()]
        );
        assert_eq!(
            parse_invalidated_domains_payload(&json!({ "domains": ["*"] })),
            vec!["*".to_string()]
        );
        assert_eq!(
            parse_invalidated_domains_payload(&json!({ "domain": "ocr" })),
            vec!["ocr".to_string()]
        );
        assert!(parse_invalidated_domains_payload(&json!({})).is_empty());

        // 新增 backup / workflows / autoTheme / features / network / todo / update 脏域映射校验
        assert_eq!(normalize_sync_domain_name("backup"), Some("backup"));
        assert_eq!(normalize_sync_domain_name("workflows"), Some("workflows"));
        assert_eq!(normalize_sync_domain_name("stats"), Some("stats"));
        assert_eq!(normalize_sync_domain_name("autoTheme"), Some("autoTheme"));
        assert_eq!(normalize_sync_domain_name("auto_theme"), Some("autoTheme"));
        assert_eq!(normalize_sync_domain_name("features"), Some("features"));
        assert_eq!(normalize_sync_domain_name("network"), Some("network"));
        assert_eq!(normalize_sync_domain_name("todo"), Some("todo"));
        assert_eq!(normalize_sync_domain_name("update"), Some("update"));
        assert_eq!(pages_consuming_sync_domain("backup"), &["backup"]);
        assert!(pages_consuming_sync_domain("workflows").contains(&"workflows"));
        assert_eq!(pages_consuming_sync_domain("stats"), &["stats"]);
        assert_eq!(pages_consuming_sync_domain("autoTheme"), &["general"]);
        assert_eq!(pages_consuming_sync_domain("features"), &["capture", "ocr", "plugins"]);
        assert_eq!(pages_consuming_sync_domain("network"), &["general", "ocr", "about"]);
        assert_eq!(pages_consuming_sync_domain("todo"), &["todo"]);
        assert_eq!(pages_consuming_sync_domain("update"), &["about", "general"]);
        assert_eq!(sync_domain_cache_keys("backup"), &["_backup_settings"]);
        assert_eq!(sync_domain_cache_keys("workflows"), &["_workflows"]);
        assert_eq!(sync_domain_cache_keys("autoTheme"), &["__auto_theme_state"]);
        assert_eq!(sync_domain_cache_keys("features"), &["features"]);
        assert_eq!(sync_domain_cache_keys("todo"), &["todo"]);

        assert!(!is_sync_domain_visible_in_context("capture", "general", false, false));
        assert!(is_sync_domain_visible_in_context("capture", "general", true, false));
        assert!(is_sync_domain_visible_in_context("recording", "general", true, false));
        assert!(is_sync_domain_visible_in_context("recording", "general", false, true));

        // 100% 覆盖 schema.rs 全部配置域（杜绝全局搜索显示假默认值）
        for def in tools3000_settings_model::SETTINGS_SCHEMA {
            if matches!(def.domain, "action" | "hotkeys") {
                continue;
            }
            assert!(
                GLOBAL_QUERY_HYDRATION_DOMAINS.contains(&def.domain),
                "schema domain '{}' missing from GLOBAL_QUERY_HYDRATION_DOMAINS",
                def.domain
            );
        }
    }
}
