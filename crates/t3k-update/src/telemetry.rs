//! 三槽物理隔离零隐私预览模型（`/v1/latest`, `/v1/env`, `/v1/mod`）。
//!
//! 核心隐私红线：
//! 1. 三个槽位互不携带跨槽关联键，零设备 ID、零账号、零 MAC/主机名、零用户内容；
//! 2. 预览严格只读：绝不唤醒 `Tools3000_Service.exe`、绝不加载 OCR 模型、绝不写入配置；
//! 3. 槽 3 (`/v1/mod`) 严格受 72 小时稳态门控保护，且模块短码严格白名单过滤排序去重。

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_system::is_whitelisted_feature_usage_code;

use crate::constants::{
    BUILTIN_MODULE_CATALOG_REV, CFG_ANONYMOUS_UPDATE_PING, CFG_CHECK_UPDATES, CFG_FIRST_SEEN_UNIX,
    CFG_LAST_ENV_PING_MONTH, CFG_LAST_MOD_PING_CATALOG_REV, CFG_LAST_MOD_PING_MONTH,
    CFG_LAST_PING_DAY, CFG_LAST_PING_DAY_VERSION, CFG_LAST_PING_MONTH, CFG_LAST_PING_WEEK,
    CFG_RECEIVE_BETA_UPDATES, CURRENT_APP_VERSION, GATEWAY_ORIGIN, MIN_PLAUSIBLE_FIRST_SEEN_UNIX,
    STEADY_STATE_MIN_AGE_SECS,
};
use crate::rollout_policy::{is_strict_prerelease_semver, parse_strict_release_semver};

/// UTC 日 / ISO 周 / 月分桶标识（仅存本地日期，零设备 ID）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UtcCalendarBuckets {
    /// `YYYY-MM-DD`
    pub day: String,
    /// `YYYY-Www` (ISO-8601)
    pub week: String,
    /// `YYYY-MM`
    pub month: String,
}

/// 槽 1 (`/v1/latest`) 请求路径与本地去重提交标记。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GatewayPingSpec {
    pub query_path: String,
    pub count_day: bool,
    pub count_week: bool,
    pub count_month: bool,
    pub count_version_upgrade: bool,
    pub previous_day_version: String,
}

/// 槽 2 (`/v1/env`) 低熵硬件与系统环境粗桶（严禁包含版本/OS/语言/架构/模块）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvInsightSnapshot {
    /// `"ssd"` | `"hdd"` | `"mix"` | `""`
    pub disk_topology: String,
    /// `"1"` | `"2"` | `"3p"`
    pub monitor_bucket: String,
    /// `"100"` | `"125_150"` | `"175p"`
    pub dpi_bucket: String,
    /// `"le8"` | `"16"` | `"32"` | `"gt32"`
    pub ram_bucket: String,
    /// `"light"` | `"dark"` | `"system"`
    pub theme: String,
    pub elevated: bool,
}

/// 槽 3 (`/v1/mod`) 72h 稳态内置模块与引擎粗桶（严禁包含版本/硬件/OS/语言）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModInsightSnapshot {
    pub enabled_module_codes: Vec<String>,
    /// `"none"` | `"winml_gpu"` | `"winml_cpu"` | `"opencv"`
    pub ocr_backend: String,
    /// `"off"` | `"lt500k"` | `"500k_2m"` | `"gt2m"`
    pub index_scale: String,
    pub catalog_rev: u32,
}

impl Default for ModInsightSnapshot {
    fn default() -> Self {
        Self {
            enabled_module_codes: Vec::new(),
            ocr_backend: "none".to_string(),
            index_scale: "off".to_string(),
            catalog_rev: BUILTIN_MODULE_CATALOG_REV,
        }
    }
}

/// 槽 1 请求构建输入。
#[derive(Debug, Clone)]
pub struct LatestRequestInput<'a> {
    pub current_version: &'a str,
    pub arch: &'a str,
    pub os_class: &'a str,
    pub ui_lang: &'a str,
    pub pkg_channel: &'a str,
    pub allow_anonymous_ping: bool,
    pub today_buckets: &'a UtcCalendarBuckets,
    pub last_ping_day: &'a str,
    pub last_ping_week: &'a str,
    pub last_ping_month: &'a str,
    pub last_ping_day_version: &'a str,
    pub os_primary_lang: &'a str,
    pub receive_beta_updates: bool,
}

/// 槽 1/2/3 解耦隐私预览结构（供设置页只读展示）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivacyPingPreview {
    pub check_updates_enabled: bool,
    pub anonymous_ping_enabled: bool,
    pub rollout_seed_local_only: bool,
    pub current_month: String,
    pub steady_state_min_hours: i64,
    pub steady_state_ready: bool,
    pub steady_state_remaining_hours: i64,
    pub latest_url: String,
    pub env_url: String,
    pub mod_url: String,
    pub slots: Value,
}

/// 纯算术 Howard Hinnant 算法将 Unix 秒转为 UTC `(year, month, day, day_of_year, weekday_mon0)`。
fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// 纯函数计算 UTC 日 / ISO-8601 周 / 月分桶。
pub fn compute_utc_calendar_buckets(unix_seconds: i64) -> UtcCalendarBuckets {
    if unix_seconds < 0 {
        return UtcCalendarBuckets::default();
    }
    let days = unix_seconds.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);

    // 1970-01-01 为周四 (mon=0 -> thu=3)
    let dow = (days + 3).rem_euclid(7);
    let thu_days = days + (3 - dow);
    let (iso_year, _, _) = civil_from_civil_days(thu_days);
    let jan1_iso_days = days_from_civil(iso_year, 1, 1);
    let iso_week = ((thu_days - jan1_iso_days) / 7) + 1;

    UtcCalendarBuckets {
        day: format!("{year:04}-{month:02}-{day:02}"),
        week: format!("{iso_year:04}-W{iso_week:02}"),
        month: format!("{year:04}-{month:02}"),
    }
}

fn civil_from_civil_days(days: i64) -> (i32, u32, u32) {
    civil_from_days(days)
}

/// 校验服务端返回的 `X-T3K-UTC-Buckets` 头（格式：`YYYY-MM-DD,YYYY-Www,YYYY-MM`）。
pub fn parse_server_utc_buckets_header(header_value: &str) -> Option<UtcCalendarBuckets> {
    let parts: Vec<&str> = header_value.trim().split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let (day, week, month) = (parts[0], parts[1], parts[2]);
    let db = day.as_bytes();
    let wb = week.as_bytes();
    let mb = month.as_bytes();
    if db.len() != 10 || db[4] != b'-' || db[7] != b'-' {
        return None;
    }
    if wb.len() != 8 || wb[4] != b'-' || wb[5] != b'W' {
        return None;
    }
    if mb.len() != 7 || mb[4] != b'-' {
        return None;
    }
    Some(UtcCalendarBuckets {
        day: day.to_string(),
        week: week.to_string(),
        month: month.to_string(),
    })
}

/// 校验合法网关 OS 粗桶分类码 (`ws` 或 `w10`..`w29`)。
pub fn is_valid_gateway_os_class(os_class: &str) -> bool {
    if os_class == "ws" {
        return true;
    }
    let bytes = os_class.as_bytes();
    if bytes.len() != 3 || bytes[0] != b'w' || !bytes[1].is_ascii_digit() || !bytes[2].is_ascii_digit()
    {
        return false;
    }
    let ver = (bytes[1] - b'0') * 10 + (bytes[2] - b'0');
    (10..=29).contains(&ver)
}

/// 根据 Windows 版本信息分类为网关 OS 粗桶。
pub fn classify_windows_os_class(
    major: u32,
    build: u32,
    is_workstation: bool,
    product_name: &str,
) -> String {
    if !is_workstation {
        return "ws".to_string();
    }
    if (12..=29).contains(&major) {
        return format!("w{major}");
    }
    let low = product_name.trim().to_ascii_lowercase();
    if let Some(pos) = low.find("windows ") {
        let rest = low[pos + 8..].trim_start();
        let b = rest.as_bytes();
        if b.len() >= 2 && b[0].is_ascii_digit() && b[1].is_ascii_digit() {
            let boundary_ok = b.len() == 2 || !b[2].is_ascii_digit();
            let parsed = (b[0] - b'0') * 10 + (b[1] - b'0');
            if boundary_ok && (12..=29).contains(&parsed) {
                return format!("w{parsed}");
            }
        }
    }
    if major >= 11 || build >= 22_000 {
        "w11".to_string()
    } else {
        "w10".to_string()
    }
}

/// 归一化网关语言代码（白名单 16 语种）。
pub fn normalize_gateway_lang_code(raw: &str) -> &'static str {
    let low = raw.trim().to_ascii_lowercase();
    if low.starts_with("zh-tw") || low.starts_with("zh-hk") || low.starts_with("zh-hant") {
        "zh-TW"
    } else if low.starts_with("zh") {
        "zh-CN"
    } else if low.starts_with("ja") {
        "ja"
    } else if low.starts_with("ko") {
        "ko"
    } else if low.starts_with("ru") {
        "ru"
    } else if low.starts_with("pt") {
        "pt-BR"
    } else if low.starts_with("es") {
        "es"
    } else if low.starts_with("de") {
        "de"
    } else if low.starts_with("fr") {
        "fr"
    } else if low.starts_with("pl") {
        "pl"
    } else if low.starts_with("tr") {
        "tr"
    } else if low.starts_with("vi") {
        "vi"
    } else if low.starts_with("it") {
        "it"
    } else if low.starts_with("id") {
        "id"
    } else if low.starts_with("ar") {
        "ar"
    } else {
        "en"
    }
}

/// 构造槽 1 (`/v1/latest`) 请求路径（严禁携带任何硬件/模块字段）。
pub fn build_gateway_latest_request(input: &LatestRequestInput<'_>) -> GatewayPingSpec {
    let mut spec = GatewayPingSpec::default();
    let use_beta =
        input.receive_beta_updates || is_strict_prerelease_semver(input.current_version);
    let base_path = format!(
        "/v1/latest?ch={}&cap=rollout1",
        if use_beta { "beta" } else { "stable" }
    );
    if !input.allow_anonymous_ping {
        spec.query_path = base_path;
        return spec;
    }

    let ver = parse_strict_release_semver(input.current_version);
    if ver.is_empty() {
        spec.query_path = base_path;
        return spec;
    }

    let safe_arch = if input.arch == "arm64" { "arm64" } else { "x64" };
    let norm_os = input.os_class.trim().to_ascii_lowercase();
    let safe_os = if is_valid_gateway_os_class(&norm_os) {
        norm_os
    } else {
        "w10".to_string()
    };
    let safe_lang = normalize_gateway_lang_code(input.ui_lang);
    let safe_pkg = match input.pkg_channel {
        "portable" | "scoop" | "winget" => input.pkg_channel,
        _ => "setup",
    };

    spec.count_day =
        !input.today_buckets.day.is_empty() && input.today_buckets.day != input.last_ping_day;
    spec.count_week =
        !input.today_buckets.week.is_empty() && input.today_buckets.week != input.last_ping_week;
    spec.count_month =
        !input.today_buckets.month.is_empty() && input.today_buckets.month != input.last_ping_month;

    if !spec.count_day
        && !input.today_buckets.day.is_empty()
        && input.today_buckets.day == input.last_ping_day
    {
        let prev_ver = parse_strict_release_semver(input.last_ping_day_version);
        if !prev_ver.is_empty() && prev_ver != ver {
            spec.count_version_upgrade = true;
            spec.previous_day_version = prev_ver;
        }
    }

    let mut path = format!(
        "{base_path}&v={ver}&a={safe_arch}&o={safe_os}&l={safe_lang}&p={safe_pkg}&d={}&w={}&m={}",
        u8::from(spec.count_day),
        u8::from(spec.count_week),
        u8::from(spec.count_month),
    );
    if spec.count_month && !input.os_primary_lang.trim().is_empty() {
        path.push_str("&ol=");
        path.push_str(normalize_gateway_lang_code(input.os_primary_lang));
    }
    if spec.count_version_upgrade {
        path.push_str("&vu=1&pv=");
        path.push_str(&spec.previous_day_version);
    }
    spec.query_path = path;
    spec
}

/// 磁盘拓扑分类。
pub fn classify_disk_topology(has_ssd: bool, has_hdd: bool) -> &'static str {
    match (has_ssd, has_hdd) {
        (true, true) => "mix",
        (true, false) => "ssd",
        (false, true) => "hdd",
        (false, false) => "",
    }
}

/// 显示器数量分桶。
pub fn classify_monitor_count_bucket(monitor_count: i32) -> &'static str {
    if monitor_count >= 3 {
        "3p"
    } else if monitor_count == 2 {
        "2"
    } else {
        "1"
    }
}

/// DPI 缩放分桶。
pub fn classify_dpi_scale_bucket(max_dpi_percent: i32) -> &'static str {
    if max_dpi_percent >= 151 {
        "175p"
    } else if max_dpi_percent >= 101 {
        "125_150"
    } else {
        "100"
    }
}

/// 物理内存容量粗桶。
pub fn classify_ram_bucket(total_phys_bytes: u64) -> &'static str {
    if total_phys_bytes == 0 {
        return "";
    }
    const GIB: u64 = 1024 * 1024 * 1024;
    if total_phys_bytes <= 8 * GIB + GIB / 2 {
        "le8"
    } else if total_phys_bytes <= 17 * GIB {
        "16"
    } else if total_phys_bytes <= 34 * GIB {
        "32"
    } else {
        "gt32"
    }
}

/// 搜索索引规模粗桶。
pub fn classify_index_scale_bucket(search_enabled: bool, total_records: u64) -> &'static str {
    if !search_enabled || total_records == 0 {
        "off"
    } else if total_records < 500_000 {
        "lt500k"
    } else if total_records < 2_000_000 {
        "500k_2m"
    } else {
        "gt2m"
    }
}

/// OCR 后端粗桶归一化。
pub fn normalize_ocr_backend_bucket(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "winml_gpu" | "winml_dml_gpu" => "winml_gpu",
        "winml_cpu" => "winml_cpu",
        "opencv" | "opencv_dnn_cpu" => "opencv",
        _ => "none",
    }
}

/// 是否已达到 72 小时稳态门控。
pub const fn is_steady_state_reached(now_unix: i64, first_seen_unix: i64) -> bool {
    first_seen_unix > 0
        && now_unix >= first_seen_unix
        && (now_unix - first_seen_unix) >= STEADY_STATE_MIN_AGE_SECS
}

/// 距离 72 小时稳态门控剩余秒数。
pub const fn steady_state_remaining_seconds(now_unix: i64, first_seen_unix: i64) -> i64 {
    if first_seen_unix <= 0 || now_unix < first_seen_unix {
        return STEADY_STATE_MIN_AGE_SECS;
    }
    let elapsed = now_unix - first_seen_unix;
    if elapsed >= STEADY_STATE_MIN_AGE_SECS {
        0
    } else {
        STEADY_STATE_MIN_AGE_SECS - elapsed
    }
}

/// 首次装机时间安全归一化。
pub const fn resolve_initial_first_seen_unix(now_unix: i64, config_created_unix: i64) -> i64 {
    if now_unix <= 0 {
        return 0;
    }
    if config_created_unix >= MIN_PLAUSIBLE_FIRST_SEEN_UNIX && config_created_unix <= now_unix {
        config_created_unix
    } else {
        now_unix
    }
}

/// 构造槽 2 (`/v1/env`) 物理脱钩路径（仅 `s/m/dpi/ram/th/adm`，零版本/OS/模块字段）。
pub fn build_gateway_env_request(env: &EnvInsightSnapshot, allow_anonymous_ping: bool) -> String {
    if !allow_anonymous_ping {
        return String::new();
    }
    let mut params: Vec<(&str, &str)> = Vec::with_capacity(6);
    if matches!(env.disk_topology.as_str(), "ssd" | "hdd" | "mix") {
        params.push(("s", env.disk_topology.as_str()));
    }
    if matches!(env.monitor_bucket.as_str(), "1" | "2" | "3p") {
        params.push(("m", env.monitor_bucket.as_str()));
    }
    if matches!(env.dpi_bucket.as_str(), "100" | "125_150" | "175p") {
        params.push(("dpi", env.dpi_bucket.as_str()));
    }
    if matches!(env.ram_bucket.as_str(), "le8" | "16" | "32" | "gt32") {
        params.push(("ram", env.ram_bucket.as_str()));
    }
    let safe_theme = match env.theme.as_str() {
        "light" => "light",
        "dark" => "dark",
        _ => "system",
    };
    params.push(("th", safe_theme));
    params.push(("adm", if env.elevated { "1" } else { "0" }));

    let query: String = params
        .into_iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");
    format!("/v1/env?{query}")
}

/// 白名单校验槽 3 内置模块短码（兼容模块短码与 `t3k_system` 白名单行为码）。
pub fn is_whitelisted_module_shortcode(code: &str) -> bool {
    matches!(
        code,
        "clip"
            | "gst"
            | "cap"
            | "sch"
            | "kbd"
            | "wk"
            | "todo"
            | "trn"
            | "ql"
            | "te"
            | "sp"
            | "wf"
            | "bak"
            | "ocr"
            | "keycast"
            | "use_sch_pin"
            | "use_cli_mcp"
            | "use_backup"
    ) || is_whitelisted_feature_usage_code(code)
}

/// 构造槽 3 (`/v1/mod`) 物理脱钩路径（仅 `f/ocr/idx/c[/cu]`，零版本/OS/硬件字段）。
pub fn build_gateway_mod_request(
    mod_snap: &ModInsightSnapshot,
    allow_anonymous_ping: bool,
    catalog_upgrade_only: bool,
) -> String {
    if !allow_anonymous_ping {
        return String::new();
    }
    let mut clean: Vec<String> = mod_snap
        .enabled_module_codes
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| is_whitelisted_module_shortcode(s))
        .collect();
    clean.sort();
    clean.dedup();

    let joined = clean.join(",");
    let safe_ocr = normalize_ocr_backend_bucket(&mod_snap.ocr_backend);
    let safe_idx = match mod_snap.index_scale.as_str() {
        "lt500k" | "500k_2m" | "gt2m" => mod_snap.index_scale.as_str(),
        _ => "off",
    };
    let safe_rev = if (1..=99).contains(&mod_snap.catalog_rev) {
        mod_snap.catalog_rev
    } else {
        BUILTIN_MODULE_CATALOG_REV
    };

    let mut req = format!("/v1/mod?f={joined}&ocr={safe_ocr}&idx={safe_idx}&c={safe_rev}");
    if catalog_upgrade_only && safe_rev >= 2 {
        req.push_str("&cu=1");
    }
    req
}

/// 构建三槽零隐私预览模型所需的只读运行环境上下文。
#[derive(Debug, Clone)]
pub struct PrivacyPingPreviewContext<'a> {
    pub now_unix: i64,
    pub arch: &'a str,
    pub os_class: &'a str,
    pub ui_lang: &'a str,
    pub os_primary_lang: &'a str,
    pub pkg_channel: &'a str,
    pub env_snap: &'a EnvInsightSnapshot,
    pub mod_snap: &'a ModInsightSnapshot,
}

/// 严格只读构建三槽解耦零隐私预览模型（供设置页隐私透明展示，绝不触发网络或唤醒外部服务）。
pub fn build_privacy_ping_preview(
    store: &ConfigStore,
    ctx: &PrivacyPingPreviewContext<'_>,
) -> PrivacyPingPreview {
    let now_unix = ctx.now_unix;
    let arch = ctx.arch;
    let os_class = ctx.os_class;
    let ui_lang = ctx.ui_lang;
    let os_primary_lang = ctx.os_primary_lang;
    let pkg_channel = ctx.pkg_channel;
    let env_snap = ctx.env_snap;
    let mod_snap = ctx.mod_snap;
    let check_updates = store.get_or(CFG_CHECK_UPDATES, true);
    let anonymous_ping = store.get_or(CFG_ANONYMOUS_UPDATE_PING, true);
    let receive_beta = store.get_or(CFG_RECEIVE_BETA_UPDATES, false);
    let today = compute_utc_calendar_buckets(now_unix);

    let last_day: String = store.get_or(CFG_LAST_PING_DAY, String::new());
    let last_day_ver: String = store.get_or(CFG_LAST_PING_DAY_VERSION, String::new());
    let last_week: String = store.get_or(CFG_LAST_PING_WEEK, String::new());
    let last_month: String = store.get_or(CFG_LAST_PING_MONTH, String::new());
    let last_env_month: String = store.get_or(CFG_LAST_ENV_PING_MONTH, String::new());
    let last_mod_month: String = store.get_or(CFG_LAST_MOD_PING_MONTH, String::new());
    let last_mod_rev: u32 = store.get_or(CFG_LAST_MOD_PING_CATALOG_REV, 0);
    let first_seen: i64 = store.get_or(CFG_FIRST_SEEN_UNIX, 0);
    let effective_first_seen = if first_seen > 0 { first_seen } else { now_unix };

    let steady_ready = is_steady_state_reached(now_unix, effective_first_seen);
    let remaining_sec = if steady_ready {
        0
    } else {
        steady_state_remaining_seconds(now_unix, effective_first_seen)
    };
    let remaining_hours = (remaining_sec + 3_599) / 3_600;

    let latest_spec = build_gateway_latest_request(&LatestRequestInput {
        current_version: CURRENT_APP_VERSION,
        arch,
        os_class,
        ui_lang,
        pkg_channel,
        allow_anonymous_ping: anonymous_ping,
        today_buckets: &today,
        last_ping_day: &last_day,
        last_ping_week: &last_week,
        last_ping_month: &last_month,
        last_ping_day_version: &last_day_ver,
        os_primary_lang,
        receive_beta_updates: receive_beta,
    });
    let latest_url = if check_updates {
        format!("{GATEWAY_ORIGIN}{}", latest_spec.query_path)
    } else {
        String::new()
    };

    let env_path = build_gateway_env_request(env_snap, check_updates && anonymous_ping);
    let env_url = if env_path.is_empty() {
        String::new()
    } else {
        format!("{GATEWAY_ORIGIN}{env_path}")
    };

    let mod_upgrade_pending = steady_ready
        && !today.month.is_empty()
        && last_mod_month == today.month
        && last_mod_rev < BUILTIN_MODULE_CATALOG_REV
        && BUILTIN_MODULE_CATALOG_REV >= 2;
    let mod_path =
        build_gateway_mod_request(mod_snap, check_updates && anonymous_ping, mod_upgrade_pending);
    let mod_url = if mod_path.is_empty() {
        String::new()
    } else {
        format!("{GATEWAY_ORIGIN}{mod_path}")
    };

    let slots = json!({
        "latest": {
            "active": check_updates,
            "endpoint": "/v1/latest",
            "url": latest_url,
            "parameterFree": !anonymous_ping,
            "osPrimaryLang": os_primary_lang,
            "sentDay": !today.day.is_empty() && last_day == today.day,
            "sentWeek": !today.week.is_empty() && last_week == today.week,
            "sentMonth": !today.month.is_empty() && last_month == today.month,
        },
        "env": {
            "active": check_updates && anonymous_ping,
            "endpoint": "/v1/env",
            "url": env_url,
            "sentThisMonth": !today.month.is_empty() && last_env_month == today.month,
            "fields": {
                "s": env_snap.disk_topology,
                "m": env_snap.monitor_bucket,
                "dpi": env_snap.dpi_bucket,
                "ram": env_snap.ram_bucket,
                "th": env_snap.theme,
                "adm": if env_snap.elevated { "1" } else { "0" },
            },
        },
        "mod": {
            "active": check_updates && anonymous_ping,
            "endpoint": "/v1/mod",
            "url": mod_url,
            "sentThisMonth": !today.month.is_empty() && last_mod_month == today.month,
            "waitingSteadyState": !steady_ready,
            "remainingHours": remaining_hours,
            "fields": {
                "f": mod_snap.enabled_module_codes,
                "ocr": normalize_ocr_backend_bucket(&mod_snap.ocr_backend),
                "idx": mod_snap.index_scale,
            },
        },
    });

    PrivacyPingPreview {
        check_updates_enabled: check_updates,
        anonymous_ping_enabled: anonymous_ping,
        rollout_seed_local_only: true,
        current_month: today.month,
        steady_state_min_hours: STEADY_STATE_MIN_AGE_SECS / 3_600,
        steady_state_ready: steady_ready,
        steady_state_remaining_hours: remaining_hours,
        latest_url,
        env_url,
        mod_url,
        slots,
    }
}
