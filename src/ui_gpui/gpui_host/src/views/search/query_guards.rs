// ─────────────────────────────────────────────────────────────────────────────
// search/query_guards.rs — 搜索查询解析、空态/冷启/首次提示守卫与 Singleflight 纯策略
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// `search.getSettings` 轻量 Singleflight 合并器（Issue #326 补强 B）：
/// 在途仅保留 1 次远端配置请求，在途期间并发触发的多次请求折叠为结束后最多尾随 1 次补拉，
/// 彻底消除 `search.saveSettings` 后的 8 连发 RPC 风暴。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SettingsFetchSingleflight {
    settings_fetch_in_flight: bool,
    settings_fetch_pending_rerun: bool,
}

impl SettingsFetchSingleflight {
    pub(super) fn begin_or_coalesce(&mut self) -> bool {
        if self.settings_fetch_in_flight {
            self.settings_fetch_pending_rerun = true;
            return false;
        }
        self.settings_fetch_in_flight = true;
        self.settings_fetch_pending_rerun = false;
        true
    }

    pub(super) fn finish_and_take_pending(&mut self) -> bool {
        self.settings_fetch_in_flight = false;
        let pending = self.settings_fetch_pending_rerun;
        self.settings_fetch_pending_rerun = false;
        pending
    }

    pub(super) fn is_in_flight(&self) -> bool {
        self.settings_fetch_in_flight
    }
}

/// Issue #318：联机冷启且空输入无目录作用域时，在首次 `search.getSettings` 落定前暂缓发起全盘首搜，
/// 避免默认 `empty_query_show_all = true` 抢跑拉回全盘文件并覆盖用户已保存的「快捷启动页」偏好。
pub(super) fn should_defer_initial_empty_search(
    ipc_online: bool,
    query: &str,
    has_folder_scope: bool,
    initial_settings_loaded: bool,
) -> bool {
    ipc_online && !initial_settings_loaded && query.trim().is_empty() && !has_folder_scope
}

/// Issue #318：`ViewportOpened` 异步回包空态守卫——若用户在途切回快捷启动页或首次配置已落定为
/// `empty_query_show_all == false`，则拒绝安装过时的全盘浏览会话并通知后端关闭句柄。
pub(super) fn should_reject_viewport_open_for_empty_start_page(
    query: &str,
    has_folder_scope: bool,
    category: &str,
    empty_query_show_all: bool,
) -> bool {
    !empty_query_show_all && query.trim().is_empty() && !has_folder_scope && category == "all"
}

/// 本地切换 `empty_query_show_all` 后的短窗防闪回仲裁（2s 内忽略滞后旧 `getSettings` 回包；一旦远端追平立即清除）。
pub(super) fn resolve_empty_query_show_all_with_override(
    remote_value: bool,
    local_override: &mut Option<(bool, Instant)>,
    now: Instant,
) -> bool {
    const LOCAL_EMPTY_QUERY_OVERRIDE_TTL: Duration = Duration::from_secs(2);
    if let Some((desired, set_at)) = *local_override {
        if remote_value == desired
            || now.saturating_duration_since(set_at) >= LOCAL_EMPTY_QUERY_OVERRIDE_TTL
        {
            *local_override = None;
            return remote_value;
        }
        return desired;
    }
    remote_value
}

/// 搜索设置入口首次发现高亮判定（方案 C）：
/// - 联机时等待首次 `search.getSettings` 落定，杜绝已点过设置的老用户冷启 5ms 闪烁高亮；
/// - 尚未打开过设置且抽屉未展开时亮起主题色胶囊与呼吸指示点，打开一次后永久收敛为低调常驻「设置」胶囊。
pub(super) fn should_show_prefs_first_run_hint(
    ipc_online: bool,
    initial_settings_loaded: bool,
    prefs_hint_seen: bool,
    prefs_drawer_open: bool,
) -> bool {
    (!ipc_online || initial_settings_loaded) && !prefs_hint_seen && !prefs_drawer_open
}

pub(super) fn is_index_phase_active(phase: &str) -> bool {
    let norm = phase.trim().to_ascii_lowercase();
    !norm.is_empty() && norm != "idle" && norm != "ready"
}

/// 诚实空库状态判定纯函数：
/// 仅当服务在线、已成功拿到有效 `getDbStats` 回包、非初始化/非搜索/非重建/非冷扫中，
/// 且全盘索引记录总数为 0 时返回 `true`，彻底避免刚开窗未回包时的误闪烁。
#[allow(clippy::too_many_arguments)]
pub(super) fn is_honest_empty_index_state(
    ipc_online: bool,
    db_stats_loaded: bool,
    service_initializing: bool,
    searching: bool,
    rebuilding_index: bool,
    db_indexing: bool,
    db_rebuild_in_progress: bool,
    db_phase: &str,
    total_indexed_display: u64,
) -> bool {
    ipc_online
        && db_stats_loaded
        && !service_initializing
        && !searching
        && !rebuilding_index
        && !db_indexing
        && !db_rebuild_in_progress
        && !is_index_phase_active(db_phase)
        && total_indexed_display == 0
}

/// 严格对齐 src/service/main.cpp 的 searchMode 协议值（绝不传非法 "filename"）
pub fn canonical_backend_search_mode(ui_mode: &str) -> &'static str {
    match ui_mode {
        "content" => "content",
        "both" => "both",
        _ => "name",
    }
}

/// 判断查询是否显式带有路径分隔符（例如 `项目\设计稿`），自动触发后端 matchPath
pub fn query_requests_path_match(query: &str) -> bool {
    query.contains('\\') || query.contains('/')
}

/// 判断按键是否为无修饰键的 Esc
pub fn should_dismiss_on_escape(key: &str, ctrl: bool, alt: bool, platform: bool) -> bool {
    key.eq_ignore_ascii_case("escape") && !ctrl && !alt && !platform
}

/// 判断触发新查询前是否应显式发送 `search.cancel`
pub fn should_dispatch_explicit_cancel_before_query(
    was_running: bool,
    next_backend_query_empty: bool,
) -> bool {
    was_running && next_backend_query_empty
}

/// 自适应键盘输入防抖（毫秒）：空串 0ms 瞬回首页，文件名/路径 65ms 合并连击，全文/混合 180ms 护航
pub fn resolve_search_debounce_ms(
    backend_query: &str,
    category: &str,
    search_mode: &str,
) -> u64 {
    if backend_query.trim().is_empty() {
        return 0;
    }
    if is_effective_content_search(backend_query, category, search_mode) {
        180
    } else {
        65
    }
}

/// 将多词 / 反斜杠路径拆分为标准化词元
pub fn tokenize_search_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || c == '\\' || c == '/')
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

pub(super) fn tokenize_quote_aware(query: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = query.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    while i < n {
        while i < n && chars[i].is_whitespace() {
            i += 1;
        }
        if i >= n {
            break;
        }
        if chars[i] == '|' {
            tokens.push("|".into());
            i += 1;
            continue;
        }
        let start = i;
        let mut in_quotes = false;
        while i < n {
            let ch = chars[i];
            if ch == '"' {
                in_quotes = !in_quotes;
                i += 1;
                continue;
            }
            if !in_quotes && (ch.is_whitespace() || ch == '|') {
                break;
            }
            i += 1;
        }
        if i > start {
            tokens.push(chars[start..i].iter().collect());
        }
    }
    tokens
}

pub(super) fn query_has_content_syntax(query: &str) -> bool {
    for tok in tokenize_quote_aware(query) {
        let norm = normalize_fullwidth_colon(&tok);
        let body = norm.strip_prefix('!').unwrap_or(&norm);
        let lower = body.to_ascii_lowercase();
        if lower.starts_with("content:")
            || body.starts_with("内容:")
            || body.starts_with("文档内容:")
            || (lower.starts_with("c:")
                && body.len() > 2
                && !body[2..].starts_with('\\')
                && !body[2..].starts_with('/'))
        {
            return true;
        }
    }
    false
}

pub(super) fn is_text_content_compatible_category(category: &str) -> bool {
    matches!(category, "all" | "doc" | "code" | "content")
}

pub(super) fn is_effective_content_search(
    query: &str,
    category: &str,
    search_mode: &str,
) -> bool {
    if category == "content" || query_has_content_syntax(query) {
        return true;
    }
    let trimmed = query.trim();
    if trimmed.is_empty() || !is_text_content_compatible_category(category) {
        return false;
    }
    if strip_leading_category_prefix(trimmed).trim().is_empty() {
        return false;
    }
    search_mode == "content" || search_mode == "both"
}

pub(super) fn is_local_only_prefix_query(query: &str, category: &str) -> bool {
    if category == "app" || category == "bookmark" || category == "system" {
        return true;
    }
    let norm = normalize_fullwidth_colon(query.trim()).to_ascii_lowercase();
    norm.starts_with("app:")
        || norm.starts_with("bm:")
        || (norm.starts_with("b:")
            && !norm[2..].starts_with('\\')
            && !norm[2..].starts_with('/'))
        || norm.starts_with("cmd:")
        || norm.starts_with("set:")
        || norm.starts_with("setting:")
        || norm.starts_with("settings:")
}

pub(super) fn detect_explicit_category_from_query(raw: &str) -> Option<&'static str> {
    let norm = normalize_fullwidth_colon(raw.trim()).to_ascii_lowercase();
    if norm.starts_with("app:") {
        return Some("app");
    }
    if norm.starts_with("bm:")
        || (norm.starts_with("b:")
            && !norm[2..].starts_with('\\')
            && !norm[2..].starts_with('/'))
    {
        return Some("bookmark");
    }
    if norm.starts_with("cmd:")
        || norm.starts_with("set:")
        || norm.starts_with("setting:")
        || norm.starts_with("settings:")
    {
        return Some("system");
    }
    if norm.starts_with("lnk:")
        || norm.starts_with("shortcut:")
        || norm.starts_with("shortcuts:")
        || norm.starts_with("快捷方式:")
    {
        return Some("shortcut");
    }
    if norm.starts_with("content:") {
        return Some("content");
    }
    if norm.starts_with("folder:") || norm.starts_with("dir:") {
        return Some("folder");
    }
    if norm.starts_with("doc:") {
        return Some("doc");
    }
    if norm.starts_with("pic:") || norm.starts_with("img:") || norm.starts_with("image:") {
        return Some("image");
    }
    if norm.starts_with("code:") {
        return Some("code");
    }
    if norm.starts_with("video:") {
        return Some("video");
    }
    if norm.starts_with("audio:") {
        return Some("audio");
    }
    if norm.starts_with("archive:") || norm.starts_with("zip:") {
        return Some("archive");
    }
    None
}

pub(super) fn strip_leading_category_prefix(raw: &str) -> String {
    let trimmed = raw.trim_start();
    let norm = normalize_fullwidth_colon(trimmed);
    let lower = norm.to_ascii_lowercase();
    for pfx in [
        "settings:", "shortcuts:", "shortcut:", "setting:", "content:", "archive:", "folder:",
        "video:", "audio:", "image:", "code:", "app:", "cmd:", "set:", "doc:", "pic:", "img:",
        "dir:", "zip:", "lnk:", "bm:", "快捷方式:",
    ] {
        if lower.starts_with(pfx) {
            return norm[pfx.len()..].trim_start().to_string();
        }
    }
    if lower.starts_with("b:")
        && !lower[2..].starts_with('\\')
        && !lower[2..].starts_with('/')
    {
        return norm[2..].trim_start().to_string();
    }
    raw.to_string()
}

pub(super) fn extract_sort_directive_from_query(raw: &str) -> Option<(String, &'static str)> {
    for tok in tokenize_quote_aware(raw) {
        let norm = normalize_fullwidth_colon(&tok).to_ascii_lowercase();
        let Some(rest) = norm.strip_prefix("sort:") else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let (field_raw, dir_override) = if let Some(f) = rest.strip_suffix("-asc") {
            (f, Some("asc"))
        } else if let Some(f) = rest.strip_suffix("-desc") {
            (f, Some("desc"))
        } else if let Some(f) = rest.strip_suffix(":asc") {
            (f, Some("asc"))
        } else if let Some(f) = rest.strip_suffix(":desc") {
            (f, Some("desc"))
        } else {
            (rest, None)
        };
        let canonical = canonical_sort_field(field_raw);
        let dir = dir_override.unwrap_or_else(|| default_sort_direction_for_field(&canonical));
        return Some((canonical, dir));
    }
    None
}

pub(super) fn compose_backend_query(
    raw_trimmed: &str,
    category: &str,
    folder_scope: Option<&str>,
    content_sub_scope: Option<&str>,
) -> String {
    if category == "app" || category == "bookmark" || category == "system" {
        let norm = normalize_fullwidth_colon(raw_trimmed).to_ascii_lowercase();
        let already = (category == "app"
            && (norm.starts_with("app:")
                || norm.starts_with("cmd:")
                || norm.starts_with("set:")
                || norm.starts_with("settings:")))
            || (category == "bookmark"
                && (norm.starts_with("bm:")
                    || (norm.starts_with("b:")
                        && !norm[2..].starts_with('\\')
                        && !norm[2..].starts_with('/'))))
            || (category == "system"
                && (norm.starts_with("cmd:")
                    || norm.starts_with("set:")
                    || norm.starts_with("setting:")
                    || norm.starts_with("settings:")));
        if already {
            return raw_trimmed.to_string();
        }
        let prefix = match category {
            "app" => "app:",
            "bookmark" => "b:",
            _ => "cmd:",
        };
        return if raw_trimmed.is_empty() {
            prefix.to_string()
        } else {
            format!("{prefix}{raw_trimmed}")
        };
    }

    if raw_trimmed.is_empty() {
        if let Some(scope) = folder_scope {
            let prefix = SEARCH_CATEGORIES
                .iter()
                .find(|c| c.id == category)
                .map(|c| c.prefix)
                .unwrap_or("");
            let base = if category == "content" { "" } else { prefix };
            return apply_folder_scope_to_query(base, scope);
        }
        return String::new();
    }

    if is_local_only_prefix_query(raw_trimmed, "all") {
        return raw_trimmed.to_string();
    }

    let has_cat_prefix = has_category_or_type_prefix(raw_trimmed);
    let base = if category == "content" {
        if let Some(sub) = content_sub_scope {
            let sub_pfx = match sub {
                "doc" => "doc:",
                "code" => "code:",
                _ => "",
            };
            if !sub_pfx.is_empty() && !has_cat_prefix {
                format!("{sub_pfx} {raw_trimmed}")
            } else {
                raw_trimmed.to_string()
            }
        } else {
            raw_trimmed.to_string()
        }
    } else if has_cat_prefix || category == "all" {
        raw_trimmed.to_string()
    } else if let Some(spec) = SEARCH_CATEGORIES.iter().find(|c| c.id == category) {
        if spec.prefix.is_empty() {
            raw_trimmed.to_string()
        } else {
            format!("{} {}", spec.prefix, raw_trimmed)
        }
    } else {
        raw_trimmed.to_string()
    };

    if let Some(scope) = folder_scope {
        apply_folder_scope_to_query(&base, scope)
    } else {
        base
    }
}

/// 判定用户是否在综合「全部」视图中关闭了全盘文件与文件夹结果且默认检索模式非正文全文
pub(super) fn is_file_service_disabled_in_all_view(settings: &SearchUserSettings) -> bool {
    let dis_folder = settings
        .disabled_result_types
        .iter()
        .any(|t| t == "folder");
    let dis_file = settings
        .disabled_result_types
        .iter()
        .any(|t| t == "file");
    let default_is_content =
        settings.default_search_mode == "content" || settings.default_search_mode == "both";
    dis_folder && dis_file && !default_is_content
}

/// 判定输入是否包含显式文件/全文/快捷方式限定语法或路径分隔符
pub(super) fn has_explicit_file_service_syntax(query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains('\\') || trimmed.contains('/') {
        return true;
    }
    let norm = normalize_fullwidth_colon(trimmed).to_ascii_lowercase();
    const FILE_PREFIXES: &[&str] = &[
        "content:", "ext:", "folder:", "dir:", "doc:", "pic:", "img:", "image:", "audio:",
        "code:", "video:", "archive:", "zip:", "lnk:", "shortcut:", "shortcuts:", "快捷方式:",
        "size:", "dm:", "dc:", "regex:", "r:", "path:", "file:",
    ];
    FILE_PREFIXES.iter().any(|pfx| {
        norm.starts_with(pfx) || norm.contains(&format!(" {pfx}"))
    })
}

/// 搜索服务两级惰性唤醒 · 第一级（窗口呼出守卫）：
/// - 快捷启动页 (`empty_query_show_all == false`) 且空输入时，绝不拉起 `Tools3000_Service.exe`；
/// - 文件夹+文件全关且非全文模式时，绝不拉起 `Tools3000_Service.exe`；
/// - 仅当「全部文件」模式、或带有需要扫盘的初始查询/目录作用域/文件分类时才预热唤醒服务。
pub(super) fn should_warmup_service_on_window_show(
    settings: &SearchUserSettings,
    query: &str,
    has_folder_scope: bool,
    category: &str,
    search_mode: &str,
) -> bool {
    let trimmed = query.trim();
    let mode = if category == "content" {
        "content"
    } else {
        canonical_backend_search_mode(search_mode)
    };
    if !trimmed.is_empty() || has_folder_scope || category != "all" {
        return query_requires_file_service(
            settings,
            trimmed,
            trimmed,
            category,
            mode,
            has_folder_scope,
            trimmed.starts_with('=') || trimmed.starts_with('\u{FF1D}'),
        );
    }
    settings.empty_query_show_all && !is_file_service_disabled_in_all_view(settings)
}

/// 搜索服务两级惰性唤醒 · 第二级（查询路由守卫）：
/// 判定当前查询是否必须唤醒跨进程全盘文件索引服务 `Tools3000_Service.exe`。
#[allow(clippy::too_many_arguments)]
pub(super) fn query_requires_file_service(
    settings: &SearchUserSettings,
    raw_query: &str,
    backend_query: &str,
    category: &str,
    mode: &str,
    has_folder_scope: bool,
    is_explicit_calc: bool,
) -> bool {
    if is_explicit_calc {
        return false;
    }
    if has_folder_scope || is_effective_content_search(backend_query, category, mode) {
        return true;
    }
    if is_local_only_prefix_query(raw_query, category) {
        return false;
    }
    if category != "all" {
        return true;
    }
    if has_explicit_file_service_syntax(raw_query) {
        return true;
    }
    if backend_query.trim().is_empty() {
        return settings.empty_query_show_all && !is_file_service_disabled_in_all_view(settings);
    }
    !is_file_service_disabled_in_all_view(settings)
}

/// 判定状态栏是否应呈现透明的「文件索引待机 · 按需启动」徽章
#[allow(clippy::too_many_arguments)]
pub(super) fn is_service_standby_state(
    ipc_online: bool,
    db_stats_loaded: bool,
    total_indexed_display: u64,
    service_initializing: bool,
    searching: bool,
    rebuilding_index: bool,
    db_indexing: bool,
    db_rebuild_in_progress: bool,
) -> bool {
    ipc_online
        && !db_stats_loaded
        && total_indexed_display == 0
        && !service_initializing
        && !searching
        && !rebuilding_index
        && !db_indexing
        && !db_rebuild_in_progress
}

#[cfg(test)]
mod lazy_service_tests {
    use super::*;

    #[test]
    fn two_stage_lazy_activation_skips_service_for_start_page_and_disabled_files() {
        let mut s = SearchUserSettings::default();
        // 0. 资源管理器直接打字接管默认严格关闭，100% 保留系统原生首字母定位
        assert!(!s.explorer_type_to_search);
        // 1. 默认配置（全部文件 + 文件/文件夹均开启）：开窗即预热，100% 兼容既有契约
        s.empty_query_show_all = true;
        assert!(should_warmup_service_on_window_show(&s, "", false, "all", "name"));

        // 2. 启动页设为「快捷启动页」：开窗绝不唤醒服务，但用户键入文件关键词时按需唤醒
        s.empty_query_show_all = false;
        assert!(!should_warmup_service_on_window_show(&s, "", false, "all", "name"));
        assert!(query_requires_file_service(&s, "report", "report", "all", "name", false, false));
        // 显式计算器算式不唤醒服务
        assert!(!query_requires_file_service(&s, "=1+2", "=1+2", "all", "name", false, true));

        // 3. 关闭「文件夹」与「文件」（纯启动器模式）：即使设为全部文件、即使打字搜 chrome，也绝不唤醒服务
        s.empty_query_show_all = true;
        s.disabled_result_types = vec!["folder".into(), "file".into()];
        assert!(is_file_service_disabled_in_all_view(&s));
        assert!(!should_warmup_service_on_window_show(&s, "", false, "all", "name"));
        assert!(!query_requires_file_service(&s, "chrome", "chrome", "all", "name", false, false));

        // 4. 即便处于纯启动器模式，用户主动点「文档」分类或手打 ext:/content: 时仍精准按需唤醒服务
        assert!(query_requires_file_service(&s, "budget", "doc: budget", "doc", "name", false, false));
        assert!(query_requires_file_service(&s, "ext:pdf", "ext:pdf", "all", "name", false, false));
        assert!(query_requires_file_service(&s, "content:hello", "content:hello", "all", "name", false, false));
        assert!(query_requires_file_service(&s, "readme", "readme", "all", "content", false, false));
        assert!(query_requires_file_service(&s, "", "", "all", "name", true, false));
    }
}
