// ─────────────────────────────────────────────────────────────────────────────
// settings_system/auto_theme.rs — 自动深浅色主题调度设置卡片（GitHub Issue #535 克制 MVP）
//
// 职责：
//   1. 作为「常规设置 -> 外观与材质」下的二级可折叠行低调收纳，默认完全关闭；
//   2. 支持两挡模式：「固定时段切换」与「纯离线 NOAA 天文日出日落切换」
//      （内置 16 个全球/中国常见城市预设 + 手动经纬度 + 日出/日落 ±60 分钟偏移）；
//   3. 支持 3 挡生效范围（系统任务栏与应用 / 仅 Windows 应用 / 仅 Tools3000）；
//   4. 接入全屏独占与录屏自动避让开关，展示今日预计日出/日落实时预览，提供「立即应用当前时段」测试按钮；
//   5. 100% 零 Unicode Emoji、字号 >= TYPE_CAPTION (11.8px+)、字重 >= MEDIUM (500)、完整 RTL 支持。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(in crate::views::settings_view) const AUTO_THEME_UI_KEY: &str = "_auto_theme_state";
pub(in crate::views::settings_view) const AUTO_THEME_DOMAIN_CHANNEL: &str = "__auto_theme_state";
const AUTO_THEME_FETCHED_FLAG: &str = "auto_theme_initial_fetched";
const AUTO_THEME_EXPANDED_FLAG: &str = "gen_auto_theme_open";
const AUTO_THEME_CITY_PICKER_FLAG: &str = "gen_auto_theme_city_picker_open";
const AUTO_THEME_APPLYING_FLAG: &str = "gen_auto_theme_applying";
pub(super) const PERSONALIZE_REGISTRY_DISPLAY_PATH: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// 待确认的自动深浅色 Windows 系统注册表操作类型
#[derive(Debug, Clone, PartialEq)]
pub(in crate::views) enum AutoThemeRegistryConfirmAction {
    /// 开启总开关（当前选定范围为 system_and_apps 或 apps_only）
    EnableWithScope { scope: String },
    /// 已开启状态下将范围切换至 system_and_apps 或 apps_only
    SwitchScopeWhileEnabled { scope: String },
    /// 点击「立即应用当前时段」（当前选定范围为 system_and_apps 或 apps_only）
    ApplyNow { scope: String },
}

/// 显式修改 Windows 注册表确认弹窗状态载荷
#[derive(Debug, Clone, PartialEq)]
pub(in crate::views) struct AutoThemeRegistryConfirmModalState {
    pub action: AutoThemeRegistryConfirmAction,
    pub target_scope: String,
    pub color_prevalence_active: bool,
}

/// 判断给定生效范围是否会写入 Windows Personalize 注册表
pub(crate) fn scope_writes_windows_registry(scope: &str) -> bool {
    matches!(
        scope.trim().to_ascii_lowercase().as_str(),
        "system_and_apps" | "apps_only"
    )
}

/// 判断操作是否需要弹出显式确认框拦截注册表修改
pub(crate) fn needs_system_registry_confirmation(
    target_scope: &str,
    system_registry_confirmed: bool,
) -> bool {
    scope_writes_windows_registry(target_scope) && !system_registry_confirmed
}

const MIN_SUN_OFFSET_MIN: i32 = -60;
const MAX_SUN_OFFSET_MIN: i32 = 60;
const SUN_OFFSET_STEP_MIN: i32 = 5;

/// 内置 16 个常见国内外代表城市坐标预设（与 C++ `builtinAutoThemeCityPresets()` 1:1 对齐）
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AutoThemeCitySpec {
    pub id: &'static str,
    pub latitude: f64,
    pub longitude: f64,
}

pub(crate) const AUTO_THEME_CITY_PRESETS: &[AutoThemeCitySpec] = &[
    AutoThemeCitySpec { id: "beijing", latitude: 39.9042, longitude: 116.4074 },
    AutoThemeCitySpec { id: "shanghai", latitude: 31.2304, longitude: 121.4737 },
    AutoThemeCitySpec { id: "guangzhou", latitude: 23.1291, longitude: 113.2644 },
    AutoThemeCitySpec { id: "shenzhen", latitude: 22.5431, longitude: 114.0579 },
    AutoThemeCitySpec { id: "chengdu", latitude: 30.5728, longitude: 104.0668 },
    AutoThemeCitySpec { id: "hangzhou", latitude: 30.2741, longitude: 120.1551 },
    AutoThemeCitySpec { id: "hong_kong", latitude: 22.3193, longitude: 114.1694 },
    AutoThemeCitySpec { id: "taipei", latitude: 25.0330, longitude: 121.5654 },
    AutoThemeCitySpec { id: "tokyo", latitude: 35.6762, longitude: 139.6503 },
    AutoThemeCitySpec { id: "seoul", latitude: 37.5665, longitude: 126.9780 },
    AutoThemeCitySpec { id: "singapore", latitude: 1.3521, longitude: 103.8198 },
    AutoThemeCitySpec { id: "london", latitude: 51.5074, longitude: -0.1278 },
    AutoThemeCitySpec { id: "berlin", latitude: 52.5200, longitude: 13.4050 },
    AutoThemeCitySpec { id: "new_york", latitude: 40.7128, longitude: -74.0060 },
    AutoThemeCitySpec { id: "san_francisco", latitude: 37.7749, longitude: -122.4194 },
    AutoThemeCitySpec { id: "sydney", latitude: -33.8688, longitude: 151.2093 },
];

/// 按城市 ID 查找预设坐标（未知 ID 或 "custom" 返回 None）
pub(crate) fn find_auto_theme_city(city_id: &str) -> Option<AutoThemeCitySpec> {
    let norm = city_id.trim().to_ascii_lowercase();
    AUTO_THEME_CITY_PRESETS
        .iter()
        .copied()
        .find(|c| c.id == norm)
}

/// 返回城市 ID 的当前语种名称（100% 走 `i18n::tr_zh_str`，零裸中文泄漏）
pub(crate) fn localized_city_label(city_id: &str) -> String {
    match city_id.trim().to_ascii_lowercase().as_str() {
        "beijing" => i18n::tr_zh_str("北京"),
        "shanghai" => i18n::tr_zh_str("上海"),
        "guangzhou" => i18n::tr_zh_str("广州"),
        "shenzhen" => i18n::tr_zh_str("深圳"),
        "chengdu" => i18n::tr_zh_str("成都"),
        "hangzhou" => i18n::tr_zh_str("杭州"),
        "hong_kong" => i18n::tr_zh_str("香港"),
        "taipei" => i18n::tr_zh_str("台北"),
        "tokyo" => i18n::tr_zh_str("东京"),
        "seoul" => i18n::tr_zh_str("首尔"),
        "singapore" => i18n::tr_zh_str("新加坡"),
        "london" => i18n::tr_zh_str("伦敦"),
        "berlin" => i18n::tr_zh_str("柏林"),
        "new_york" => i18n::tr_zh_str("纽约"),
        "san_francisco" => i18n::tr_zh_str("旧金山"),
        "sydney" => i18n::tr_zh_str("悉尼"),
        _ => i18n::tr_zh_str("手动经纬度"),
    }
}

/// 规范化后的自动深浅色视图状态快照
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AutoThemeViewState {
    pub enabled: bool,
    pub mode: String, // "schedule" | "sun"
    pub light_time: String,
    pub dark_time: String,
    pub city_id: String,
    pub latitude: f64,
    pub longitude: f64,
    pub sunrise_offset_min: i32,
    pub sunset_offset_min: i32,
    pub scope: String, // "tools3000_only" | "apps_only" | "system_and_apps"
    pub defer_in_fullscreen: bool,
    pub system_registry_confirmed: bool,
    pub effective_desired_dark: bool,
    pub today_sunrise: String,
    pub today_sunset: String,
    pub effective_light_time: String,
    pub effective_dark_time: String,
    pub polar_day_or_night: bool,
    pub deferred_by_fullscreen: bool,
    pub last_applied_dark: Option<bool>,
    pub current_system_apps_light: Option<bool>,
    pub current_system_shell_light: Option<bool>,
    pub current_system_color_prevalence: Option<bool>,
    pub has_pre_enable_snapshot: bool,
    pub restored_previous_theme: bool,
    pub restored_apps_light: Option<bool>,
    pub restored_system_light: Option<bool>,
    pub restored_color_prevalence: Option<bool>,
}

impl Default for AutoThemeViewState {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: "schedule".to_string(),
            light_time: "07:00".to_string(),
            dark_time: "19:00".to_string(),
            city_id: "beijing".to_string(),
            latitude: 39.9042,
            longitude: 116.4074,
            sunrise_offset_min: 0,
            sunset_offset_min: 0,
            scope: "tools3000_only".to_string(),
            defer_in_fullscreen: true,
            system_registry_confirmed: false,
            effective_desired_dark: false,
            today_sunrise: String::new(),
            today_sunset: String::new(),
            effective_light_time: "07:00".to_string(),
            effective_dark_time: "19:00".to_string(),
            polar_day_or_night: false,
            deferred_by_fullscreen: false,
            last_applied_dark: None,
            current_system_apps_light: None,
            current_system_shell_light: None,
            current_system_color_prevalence: None,
            has_pre_enable_snapshot: false,
            restored_previous_theme: false,
            restored_apps_light: None,
            restored_system_light: None,
            restored_color_prevalence: None,
        }
    }
}

/// 校验并规范化 "HH:MM" 时间输入（支持单数字小时如 "7:00" -> "07:00"，拦截非法小时/分钟）
pub(crate) fn validate_and_normalize_hhmm(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    if m_str.contains(':') || h_str.is_empty() || h_str.len() > 2 || m_str.len() != 2 {
        return None;
    }
    if !h_str.bytes().all(|b| b.is_ascii_digit()) || !m_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: u32 = h_str.parse().ok()?;
    let minute: u32 = m_str.parse().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some(format!("{hour:02}:{minute:02}"))
}

/// 校验纬度（-90.0 ..= 90.0）与经度（-180.0 ..= 180.0）文本输入
pub(crate) fn parse_lat_lon_inputs(lat_raw: &str, lon_raw: &str) -> Option<(f64, f64)> {
    let lat: f64 = lat_raw.trim().parse().ok()?;
    let lon: f64 = lon_raw.trim().parse().ok()?;
    if !lat.is_finite() || !lon.is_finite() {
        return None;
    }
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some((lat, lon))
}

/// 安全夹紧日出/日落偏移分钟数到 [-60, 60]
pub(crate) fn clamp_sun_offset_minutes(raw: i32) -> i32 {
    raw.clamp(MIN_SUN_OFFSET_MIN, MAX_SUN_OFFSET_MIN)
}

/// 格式化偏移分钟数为人类可读紧凑标签（如 "+0 分钟" / "-15 分钟" / "+30 分钟"）
pub(crate) fn format_offset_minutes_label(offset_min: i32) -> String {
    let clamped = clamp_sun_offset_minutes(offset_min);
    if clamped == 0 {
        i18n::tr_zh_str("不偏移")
    } else if clamped > 0 {
        let val = format!("+{clamped}");
        i18n::tr_zh_fmt_str("延后 {{min}} 分钟", &[("min", &val)])
    } else {
        let val = clamped.unsigned_abs().to_string();
        i18n::tr_zh_fmt_str("提前 {{min}} 分钟", &[("min", &val)])
    }
}

/// 格式化坐标简明展示文本（如 "39.90°N, 116.41°E"）
pub(crate) fn format_coordinates_brief(lat: f64, lon: f64) -> String {
    let ns = if lat >= 0.0 { "N" } else { "S" };
    let ew = if lon >= 0.0 { "E" } else { "W" };
    format!("{:.2}°{}, {:.2}°{}", lat.abs(), ns, lon.abs(), ew)
}

/// 从后端 `general.getAutoThemeState` / `updateAutoThemeSettings` JSON 解析强类型状态
pub(crate) fn parse_auto_theme_state(raw: &Value) -> AutoThemeViewState {
    let def = AutoThemeViewState::default();
    let enabled = raw
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(def.enabled);
    let mode = match raw
        .get("mode")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("sun") => "sun".to_string(),
        _ => "schedule".to_string(),
    };
    let light_time = raw
        .get("lightTime")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_else(|| def.light_time.clone());
    let dark_time = raw
        .get("darkTime")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_else(|| def.dark_time.clone());

    let raw_city = raw
        .get("cityId")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_else(|| def.city_id.clone());
    let (city_id, latitude, longitude) = if let Some(preset) = find_auto_theme_city(&raw_city) {
        (preset.id.to_string(), preset.latitude, preset.longitude)
    } else if raw_city == "custom" {
        let lat = raw
            .get("latitude")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && (-90.0..=90.0).contains(v))
            .unwrap_or(def.latitude);
        let lon = raw
            .get("longitude")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite() && (-180.0..=180.0).contains(v))
            .unwrap_or(def.longitude);
        ("custom".to_string(), lat, lon)
    } else {
        (def.city_id.clone(), def.latitude, def.longitude)
    };

    let sunrise_offset_min = raw
        .get("sunriseOffsetMin")
        .and_then(Value::as_i64)
        .map(|v| clamp_sun_offset_minutes(v as i32))
        .unwrap_or(def.sunrise_offset_min);
    let sunset_offset_min = raw
        .get("sunsetOffsetMin")
        .and_then(Value::as_i64)
        .map(|v| clamp_sun_offset_minutes(v as i32))
        .unwrap_or(def.sunset_offset_min);

    let scope = match raw
        .get("scope")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("system_and_apps") => "system_and_apps".to_string(),
        Some("apps_only") => "apps_only".to_string(),
        _ => "tools3000_only".to_string(),
    };

    let defer_in_fullscreen = raw
        .get("deferInFullscreen")
        .and_then(Value::as_bool)
        .unwrap_or(def.defer_in_fullscreen);
    let system_registry_confirmed = raw
        .get("systemRegistryConfirmed")
        .and_then(Value::as_bool)
        .unwrap_or(def.system_registry_confirmed);
    let effective_desired_dark = raw
        .get("effectiveDesiredDark")
        .and_then(Value::as_bool)
        .unwrap_or(def.effective_desired_dark);
    let today_sunrise = raw
        .get("todaySunrise")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_default();
    let today_sunset = raw
        .get("todaySunset")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_default();
    let effective_light_time = raw
        .get("effectiveLightTime")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_else(|| {
            if mode == "sun" && !today_sunrise.is_empty() {
                today_sunrise.clone()
            } else {
                light_time.clone()
            }
        });
    let effective_dark_time = raw
        .get("effectiveDarkTime")
        .and_then(Value::as_str)
        .and_then(validate_and_normalize_hhmm)
        .unwrap_or_else(|| {
            if mode == "sun" && !today_sunset.is_empty() {
                today_sunset.clone()
            } else {
                dark_time.clone()
            }
        });
    let polar_day_or_night = raw
        .get("polarDayOrNight")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let deferred_by_fullscreen = raw
        .get("deferredByFullscreen")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let last_applied_dark = raw.get("lastAppliedDark").and_then(Value::as_bool);
    let current_system_apps_light = raw.get("currentSystemAppsLight").and_then(Value::as_bool);
    let current_system_shell_light = raw.get("currentSystemShellLight").and_then(Value::as_bool);
    let current_system_color_prevalence = raw
        .get("currentSystemColorPrevalence")
        .and_then(Value::as_bool);
    let has_pre_enable_snapshot = raw
        .get("hasPreEnableSnapshot")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let restored_previous_theme = raw
        .get("restoredPreviousTheme")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let restored_apps_light = raw.get("restoredAppsLight").and_then(Value::as_bool);
    let restored_system_light = raw.get("restoredSystemLight").and_then(Value::as_bool);
    let restored_color_prevalence = raw
        .get("restoredColorPrevalence")
        .and_then(Value::as_bool);

    AutoThemeViewState {
        enabled,
        mode,
        light_time,
        dark_time,
        city_id,
        latitude,
        longitude,
        sunrise_offset_min,
        sunset_offset_min,
        scope,
        defer_in_fullscreen,
        system_registry_confirmed,
        effective_desired_dark,
        today_sunrise,
        today_sunset,
        effective_light_time,
        effective_dark_time,
        polar_day_or_night,
        deferred_by_fullscreen,
        last_applied_dark,
        current_system_apps_light,
        current_system_shell_light,
        current_system_color_prevalence,
        has_pre_enable_snapshot,
        restored_previous_theme,
        restored_apps_light,
        restored_system_light,
        restored_color_prevalence,
    }
}

/// 将主题明暗布尔值映射为当前语种的浅色/深色/未知标签
fn localized_theme_polarity_label(is_light: Option<bool>) -> String {
    match is_light {
        Some(true) => i18n::tr_zh_str("浅色"),
        Some(false) => i18n::tr_zh_str("深色"),
        None => i18n::tr_zh_str("未知"),
    }
}

/// 格式化当前 Windows 系统真实主题只读状态行（双轨透明呈现：应用、任务栏与主题色状态）
pub(crate) fn format_current_system_theme_status(
    apps_light: Option<bool>,
    shell_light: Option<bool>,
    color_prevalence: Option<bool>,
) -> Option<String> {
    if apps_light.is_none() && shell_light.is_none() {
        return None;
    }
    let apps_label = localized_theme_polarity_label(apps_light);
    let shell_label = localized_theme_polarity_label(shell_light);
    if color_prevalence == Some(true) {
        return Some(i18n::tr_zh_fmt_str(
            "当前系统主题：应用 {{apps}} · 任务栏 {{shell}}（已开启主题色）",
            &[
                ("apps", apps_label.as_str()),
                ("shell", shell_label.as_str()),
            ],
        ));
    }
    Some(i18n::tr_zh_fmt_str(
        "当前系统主题：应用 {{apps}} · 任务栏 {{shell}}",
        &[
            ("apps", apps_label.as_str()),
            ("shell", shell_label.as_str()),
        ],
    ))
}

/// 根据开启/关闭总开关 RPC 回包生成精准 Toast 反馈（关闭且触发快照回滚时提示恢复结果）
pub(crate) fn format_auto_theme_toggle_toast(next_enabled: bool, resp: &Value) -> String {
    if next_enabled {
        return i18n::tr_zh_str("已启用自动深浅色切换");
    }
    let restored = resp
        .get("restoredPreviousTheme")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !restored {
        return i18n::tr_zh_str("已关闭自动深浅色切换");
    }
    match resp.get("restoredAppsLight").and_then(Value::as_bool) {
        Some(true) => i18n::tr_zh_str("已关闭自动深浅色切换，并已恢复开启前的浅色主题"),
        Some(false) => i18n::tr_zh_str("已关闭自动深浅色切换，并已恢复开启前的深色主题"),
        None => i18n::tr_zh_str("已关闭自动深浅色切换，并已恢复开启前的主题"),
    }
}

/// 判断切回 `tools3000_only` 且发生 Windows 主题还原时的精准提示文案
pub(crate) fn format_scope_switch_restore_toast(
    target_scope: Option<&str>,
    resp: &Value,
) -> Option<String> {
    let is_t3k_only = target_scope
        .map(|s| s.eq_ignore_ascii_case("tools3000_only"))
        .unwrap_or(false);
    let restored = resp
        .get("restoredPreviousTheme")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_t3k_only && restored {
        return Some(i18n::tr_zh_str(
            "已切回「仅 Tools3000」，并已恢复开启前的 Windows 主题",
        ));
    }
    None
}

/// 生成折叠行右侧实时状态摘要徽章文案
pub(crate) fn format_auto_theme_summary_badge(state: &AutoThemeViewState) -> String {
    if !state.enabled {
        return i18n::tr_zh_str("已关闭");
    }
    if state.deferred_by_fullscreen {
        return i18n::tr_zh_str("全屏避让延后中");
    }
    if state.mode == "sun" {
        if state.polar_day_or_night {
            return i18n::tr_zh_fmt_str(
                "日出日落 · 回退 {{light}} / {{dark}}",
                &[
                    ("light", state.light_time.as_str()),
                    ("dark", state.dark_time.as_str()),
                ],
            );
        }
        let rise = if state.effective_light_time.is_empty() {
            "--:--"
        } else {
            state.effective_light_time.as_str()
        };
        let set = if state.effective_dark_time.is_empty() {
            "--:--"
        } else {
            state.effective_dark_time.as_str()
        };
        return i18n::tr_zh_fmt_str(
            "日出日落 · {{rise}} / {{set}}",
            &[("rise", rise), ("set", set)],
        );
    }
    i18n::tr_zh_fmt_str(
        "固定时段 · {{light}} / {{dark}}",
        &[
            ("light", state.light_time.as_str()),
            ("dark", state.dark_time.as_str()),
        ],
    )
}

/// 构造局部乐观合并补丁（用于点击开关/模式/城市/范围后零延迟本地预更新）
pub(crate) fn apply_optimistic_patch(base: &mut Value, patch: &Value) {
    if !base.is_object() {
        *base = json!({});
    }
    if let (Some(dst), Some(src)) = (base.as_object_mut(), patch.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
}

impl SettingsAppView {
    /// 消费异步回包的自动深浅色状态并幂等同步至 `ui_values`
    fn consume_auto_theme_state_update(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(incoming) = self.domains.remove(AUTO_THEME_DOMAIN_CHANNEL) {
            self.ui_flags.remove(AUTO_THEME_APPLYING_FLAG);
            let requires_confirm = incoming
                .get("requiresRegistryConfirmation")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if requires_confirm {
                // 后端硬门禁兜底拦截：先同步后端真实未启用状态撤销任何陈旧前端显示，再自动弹出显式确认弹窗
                let parsed = parse_auto_theme_state(&incoming);
                self.sync_auto_theme_inputs_from_state(&parsed, window, cx);
                let requested_scope = incoming
                    .get("requestedScope")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| parsed.scope.clone());
                let pending_kind = incoming
                    .get("_pendingConfirmKind")
                    .and_then(Value::as_str)
                    .unwrap_or("enable");
                let action = match pending_kind {
                    "apply_now" => AutoThemeRegistryConfirmAction::ApplyNow {
                        scope: requested_scope.clone(),
                    },
                    "switch_scope" => AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled {
                        scope: requested_scope.clone(),
                    },
                    _ => AutoThemeRegistryConfirmAction::EnableWithScope {
                        scope: requested_scope.clone(),
                    },
                };
                self.ui_values
                    .insert(AUTO_THEME_UI_KEY.to_string(), incoming);
                self.open_auto_theme_registry_confirm_modal(
                    action,
                    requested_scope,
                    parsed.current_system_color_prevalence == Some(true),
                    cx,
                );
                return;
            }
            if incoming
                .get("success")
                .and_then(Value::as_bool)
                .unwrap_or(true)
            {
                let parsed = parse_auto_theme_state(&incoming);
                self.sync_auto_theme_inputs_from_state(&parsed, window, cx);
                // 若当前应用外观为「跟随系统」，按后端最新系统应用主题实时同步调色板（无需刷新整页）
                if self.theme_mode == "system"
                    && let Some(apps_light) = parsed.current_system_apps_light {
                        let expected_dark = !apps_light;
                        if self.dark != expected_dark {
                            self.dark = expected_dark;
                            crate::apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
                        }
                    }
                // tools3000_only 发生切换或关闭回滚时，增量刷新常规外观字段以同步主题卡片高亮
                let changed = incoming
                    .get("changed")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if parsed.scope == "tools3000_only"
                    && (changed || parsed.restored_previous_theme)
                    && is_ipc_connected()
                {
                    self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                }
                self.ui_values
                    .insert(AUTO_THEME_UI_KEY.to_string(), incoming);
            }
        }
    }

    /// 幂等同步后端时间与经纬度至输入框（仅当后端值变化时覆盖，绝不打断用户正在输入的草稿）
    fn sync_auto_theme_inputs_from_state(
        &mut self,
        state: &AutoThemeViewState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pairs: [(&str, &str, String); 4] = [
            ("auto-theme-light-time", "07:00", state.light_time.clone()),
            ("auto-theme-dark-time", "19:00", state.dark_time.clone()),
            (
                "auto-theme-lat",
                "39.9042",
                format!("{:.4}", state.latitude),
            ),
            (
                "auto-theme-lon",
                "116.4074",
                format!("{:.4}", state.longitude),
            ),
        ];
        for (key, placeholder, backend_val) in pairs {
            let changed = self
                .text_input_last_backend
                .get(key)
                .is_none_or(|prev| prev != &backend_val);
            if changed {
                let inp = self.get_or_create_input(key, placeholder, window, cx);
                inp.update(cx, |st, cx| st.set_value(backend_val.clone(), window, cx));
                self.text_input_last_backend
                    .insert(key.to_string(), backend_val);
            }
        }
    }

    /// 提交自动深浅色配置补丁至后端 `general.updateAutoThemeSettings`
    pub(super) fn submit_auto_theme_patch(
        &mut self,
        patch: Value,
        success_toast: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let toggled_enabled = patch.get("enabled").and_then(Value::as_bool);
        let patched_scope = patch
            .get("scope")
            .and_then(Value::as_str)
            .map(|s| s.to_string());
        let confirm_flag = patch
            .get("confirmSystemRegistry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let pending_confirm_kind = if toggled_enabled == Some(true) {
            "enable"
        } else {
            "switch_scope"
        };

        let entry = self
            .ui_values
            .entry(AUTO_THEME_UI_KEY.to_string())
            .or_insert_with(|| json!({}));
        apply_optimistic_patch(entry, &patch);
        if confirm_flag {
            apply_optimistic_patch(entry, &json!({ "systemRegistryConfirmed": true }));
        }

        if !is_ipc_connected() {
            if let Some(msg) = success_toast.or_else(|| {
                toggled_enabled.map(|next| format_auto_theme_toggle_toast(next, &json!({})))
            }) {
                self.toast_text = Some((msg, false));
            }
            cx.notify();
            return;
        }

        let q_dom = self.pending_domain_updates.clone();
        let q_toast = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "general.updateAutoThemeSettings",
            patch,
            move |mut val| {
                let ok = val
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let requires_confirm = val
                    .get("requiresRegistryConfirmation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if ok {
                    let resolved_toast = success_toast
                        .or_else(|| {
                            toggled_enabled.map(|next| format_auto_theme_toggle_toast(next, &val))
                        })
                        .or_else(|| {
                            format_scope_switch_restore_toast(patched_scope.as_deref(), &val)
                        });
                    if let Ok(mut g) = q_dom.lock() {
                        g.push((AUTO_THEME_DOMAIN_CHANNEL.to_string(), val));
                    }
                    if let Some(msg) = resolved_toast
                        && let Ok(mut g) = q_toast.lock() {
                            g.push((msg, false));
                        }
                } else if requires_confirm {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert(
                            "_pendingConfirmKind".to_string(),
                            json!(pending_confirm_kind),
                        );
                    }
                    if let Ok(mut g) = q_dom.lock() {
                        g.push((AUTO_THEME_DOMAIN_CHANNEL.to_string(), val));
                    }
                } else {
                    let err_raw = val
                        .get("errorMessage")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            val.get("error").and_then(|e| {
                                e.as_str()
                                    .or_else(|| e.get("message").and_then(Value::as_str))
                                    .or_else(|| e.get("code").and_then(Value::as_str))
                            })
                        })
                        .unwrap_or("auto_theme_update_failed");
                    if let Ok(mut g) = q_toast.lock() {
                        g.push((crate::ipc_errors::friendly_backend_error(err_raw), true));
                    }
                }
                dirty.store(true, Ordering::Release);
            },
        );
        cx.notify();
    }

    /// 触发「立即应用当前时段」测试 RPC (`general.applyAutoThemeNow`)
    fn trigger_apply_auto_theme_now(&mut self, cx: &mut Context<Self>) {
        let state = self
            .ui_values
            .get(AUTO_THEME_UI_KEY)
            .map(parse_auto_theme_state)
            .unwrap_or_default();
        let scope = state.scope;
        let confirmed = state.system_registry_confirmed;
        if needs_system_registry_confirmation(&scope, confirmed) {
            self.open_auto_theme_registry_confirm_modal(
                AutoThemeRegistryConfirmAction::ApplyNow {
                    scope: scope.clone(),
                },
                scope,
                state.current_system_color_prevalence == Some(true),
                cx,
            );
            return;
        }
        self.trigger_apply_auto_theme_now_with_options(Some(scope), confirmed, cx);
    }

    pub(super) fn trigger_apply_auto_theme_now_with_options(
        &mut self,
        scope_override: Option<String>,
        confirm_system_registry: bool,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            if confirm_system_registry || scope_override.is_some() {
                let entry = self
                    .ui_values
                    .entry(AUTO_THEME_UI_KEY.to_string())
                    .or_insert_with(|| json!({}));
                if confirm_system_registry {
                    apply_optimistic_patch(entry, &json!({ "systemRegistryConfirmed": true }));
                }
                if let Some(sc) = scope_override {
                    apply_optimistic_patch(entry, &json!({ "scope": sc }));
                }
            }
            self.toast_text = Some((
                i18n::tr_zh_str("当前为独立预览模式，请通过主程序打开以实际应用系统主题"),
                true,
            ));
            cx.notify();
            return;
        }
        if self
            .ui_flags
            .get(AUTO_THEME_APPLYING_FLAG)
            .copied()
            .unwrap_or(false)
        {
            return;
        }
        self.ui_flags
            .insert(AUTO_THEME_APPLYING_FLAG.to_string(), true);

        let mut payload = json!({});
        if confirm_system_registry {
            payload["confirmSystemRegistry"] = json!(true);
        }
        if let Some(sc) = scope_override {
            payload["scope"] = json!(sc);
        }

        let q_dom = self.pending_domain_updates.clone();
        let q_toast = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        call_rpc(
            "settings",
            "general.applyAutoThemeNow",
            payload,
            move |mut val| {
                let ok = val
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let requires_confirm = val
                    .get("requiresRegistryConfirmation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if ok {
                    let desired_dark = val
                        .get("effectiveDesiredDark")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let changed = val
                        .get("changed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let toast = if changed {
                        if desired_dark {
                            i18n::tr_zh_str("已按当前时段切换至深色主题")
                        } else {
                            i18n::tr_zh_str("已按当前时段切换至浅色主题")
                        }
                    } else if desired_dark {
                        i18n::tr_zh_str("当前已处于深色主题，无需重复切换")
                    } else {
                        i18n::tr_zh_str("当前已处于浅色主题，无需重复切换")
                    };
                    if let Ok(mut g) = q_dom.lock() {
                        g.push((AUTO_THEME_DOMAIN_CHANNEL.to_string(), val));
                    }
                    if let Ok(mut g) = q_toast.lock() {
                        g.push((toast, false));
                    }
                } else if requires_confirm {
                    if let Some(obj) = val.as_object_mut() {
                        obj.insert("_pendingConfirmKind".to_string(), json!("apply_now"));
                    }
                    if let Ok(mut g) = q_dom.lock() {
                        g.push((AUTO_THEME_DOMAIN_CHANNEL.to_string(), val));
                    }
                } else {
                    let err_raw = val
                        .get("errorMessage")
                        .and_then(Value::as_str)
                        .or_else(|| {
                            val.get("error").and_then(|e| {
                                e.as_str()
                                    .or_else(|| e.get("message").and_then(Value::as_str))
                                    .or_else(|| e.get("code").and_then(Value::as_str))
                            })
                        })
                        .unwrap_or("auto_theme_apply_failed");
                    if let Ok(mut g) = q_toast.lock() {
                        g.push((crate::ipc_errors::friendly_backend_error(err_raw), true));
                    }
                }
                dirty.store(true, Ordering::Release);
            },
        );
        cx.notify();
    }

    /// 渲染「定时与日出日落自动切换」克制折叠设置卡（挂载于常规设置「外观与材质」下方）
    pub(in crate::views::settings_view) fn render_auto_theme_section(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        // 首次进入常规设置页时惰性拉取后端真实状态（零侵入 settings_view.rs）
        if is_ipc_connected()
            && !self
                .ui_flags
                .get(AUTO_THEME_FETCHED_FLAG)
                .copied()
                .unwrap_or(false)
        {
            self.ui_flags
                .insert(AUTO_THEME_FETCHED_FLAG.to_string(), true);
            self.fetch_rpc_into(
                AUTO_THEME_DOMAIN_CHANNEL,
                "general.getAutoThemeState",
                json!({}),
                cx,
            );
        }
        self.consume_auto_theme_state_update(window, cx);

        let state = self
            .ui_values
            .get(AUTO_THEME_UI_KEY)
            .map(parse_auto_theme_state)
            .unwrap_or_default();

        let expanded = self
            .ui_flags
            .get(AUTO_THEME_EXPANDED_FLAG)
            .copied()
            .unwrap_or(false);
        let summary_badge = format_auto_theme_summary_badge(&state);

        let body_el = expanded.then(|| {
            self.sync_auto_theme_inputs_from_state(&state, window, cx);
            self.render_auto_theme_body(&state, pal, is_narrow, window, cx)
                .into_any_element()
        });

        collapsible_section_card(
            "gen-auto-theme-toggle",
            "sun",
            i18n::tr_zh("定时与日出日落自动切换"),
            Some(i18n::tr_zh(
                "按固定时段或纯离线天文日出日落自动切换 Windows 浅色/深色主题",
            )),
            Some(SharedString::from(summary_badge)),
            expanded,
            pal,
            cx.listener(|this, _, _, cx| {
                let cur = this
                    .ui_flags
                    .get(AUTO_THEME_EXPANDED_FLAG)
                    .copied()
                    .unwrap_or(false);
                this.ui_flags
                    .insert(AUTO_THEME_EXPANDED_FLAG.to_string(), !cur);
                if !cur && is_ipc_connected() {
                    this.fetch_rpc_into(
                        AUTO_THEME_DOMAIN_CHANNEL,
                        "general.getAutoThemeState",
                        json!({}),
                        cx,
                    );
                }
                cx.notify();
            }),
            body_el,
        )
    }

    fn render_auto_theme_body(
        &mut self,
        state: &AutoThemeViewState,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_sun = state.mode == "sun";
        let is_custom_city = state.city_id == "custom";
        let city_picker_open = self
            .ui_flags
            .get(AUTO_THEME_CITY_PICKER_FLAG)
            .copied()
            .unwrap_or(false);
        let applying = self
            .ui_flags
            .get(AUTO_THEME_APPLYING_FLAG)
            .copied()
            .unwrap_or(false);

        let light_inp = self.get_or_create_input("auto-theme-light-time", "07:00", window, cx);
        let dark_inp = self.get_or_create_input("auto-theme-dark-time", "19:00", window, cx);
        let lat_inp = self.get_or_create_input("auto-theme-lat", "39.9042", window, cx);
        let lon_inp = self.get_or_create_input("auto-theme-lon", "116.4074", window, cx);

        let (pill_color, pill_text) = if !state.enabled {
            (pal.text_muted, i18n::tr_zh_str("未启用"))
        } else if state.deferred_by_fullscreen {
            (pal.warning, i18n::tr_zh_str("全屏或录屏中 · 已延后"))
        } else if state.effective_desired_dark {
            (pal.accent, i18n::tr_zh_str("当前时段：深色"))
        } else {
            (pal.success, i18n::tr_zh_str("当前时段：浅色"))
        };

        let cur_rise_off = state.sunrise_offset_min;
        let cur_set_off = state.sunset_offset_min;
        let cur_city_label = localized_city_label(&state.city_id);
        let coord_brief = format_coordinates_brief(state.latitude, state.longitude);

        let mut body = v_flex()
            .w_full()
            .min_w_0()
            .p(px(16.0))
            .gap(px(14.0))
            // ── 1. 总开关行 ──────────────────────────────────────────────────
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(220.0))
                            .items_start_dir()
                            .gap(px(2.5))
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("启用自动深浅色切换")),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "零后台线程、纯离线计算，仅在目标主题与系统不同时静默切换",
                                    )),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(status_pill(pill_color, pill_text, pal))
                            .child(
                                Switch::new("auto-theme-enabled-switch")
                                    .checked(state.enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        let next_enabled = *checked;
                                        if next_enabled {
                                            let cur = this
                                                .ui_values
                                                .get(AUTO_THEME_UI_KEY)
                                                .map(parse_auto_theme_state)
                                                .unwrap_or_default();
                                            if needs_system_registry_confirmation(
                                                &cur.scope,
                                                cur.system_registry_confirmed,
                                            ) {
                                                this.open_auto_theme_registry_confirm_modal(
                                                    AutoThemeRegistryConfirmAction::EnableWithScope {
                                                        scope: cur.scope.clone(),
                                                    },
                                                    cur.scope,
                                                    cur.current_system_color_prevalence
                                                        == Some(true),
                                                    cx,
                                                );
                                                return;
                                            }
                                        }
                                        this.submit_auto_theme_patch(
                                            json!({ "enabled": next_enabled }),
                                            None,
                                            cx,
                                        );
                                    })),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            // ── 2. 切换模式分段器（固定时段 / 离线日出日落）──────────────────
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(200.0))
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("切换触发方式")),
                            )
                            .child(
                                div()
                                    .text_start_dir()
                                    .whitespace_normal()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(if is_sun {
                                        i18n::tr_zh_str(
                                            "纯离线 NOAA 天文公式，零联网、零 IP 定位、零定位权限弹窗",
                                        )
                                    } else {
                                        i18n::tr_zh_str(
                                            "按每日固定时间点在浅色与深色之间自动切换",
                                        )
                                    }),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_shrink_0()
                            .child(
                                segmented_item(
                                    "auto-theme-mode-schedule",
                                    i18n::tr_zh_str("固定时段"),
                                    !is_sun,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_auto_theme_patch(
                                        json!({ "mode": "schedule" }),
                                        None,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                segmented_item(
                                    "auto-theme-mode-sun",
                                    i18n::tr_zh_str("离线日出日落"),
                                    is_sun,
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_auto_theme_patch(
                                        json!({ "mode": "sun" }),
                                        None,
                                        cx,
                                    );
                                })),
                            ),
                    ),
            );

        // ── 3. 模式专属配置区 ────────────────────────────────────────────────
        if !is_sun {
            let light_for_save = light_inp.clone();
            let dark_for_save = dark_inp.clone();
            body = body.child(
                div()
                    .w_full()
                    .p(px(12.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        div()
                            .flex()
                            .when(is_narrow, |d| d.flex_col())
                            .when(!is_narrow, |d| d.flex_row_dir().items_end())
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .gap(px(5.0))
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("sun", 13.0)
                                                    .text_color(pal.warning),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("浅色切换时间")),
                                            ),
                                    )
                                    .child(
                                        t3k_input(&light_inp, BTN_H_COMPACT)
                                            .font_family(cached_mono_font_family()),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w(px(120.0))
                                    .gap(px(5.0))
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("moon", 13.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh_str("深色切换时间")),
                                            ),
                                    )
                                    .child(
                                        t3k_input(&dark_inp, BTN_H_COMPACT)
                                            .font_family(cached_mono_font_family()),
                                    ),
                            )
                            .child(
                                std_button(
                                    "auto-theme-save-schedule",
                                    i18n::tr_zh_str("保存时段"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .flex_shrink_0()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let raw_l = light_for_save.read(cx).value().to_string();
                                    let raw_d = dark_for_save.read(cx).value().to_string();
                                    let Some(norm_l) = validate_and_normalize_hhmm(&raw_l) else {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str(
                                                "时间格式无效，请输入 24 小时制 HH:MM（如 07:00）",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    };
                                    let Some(norm_d) = validate_and_normalize_hhmm(&raw_d) else {
                                        this.toast_text = Some((
                                            i18n::tr_zh_str(
                                                "时间格式无效，请输入 24 小时制 HH:MM（如 07:00）",
                                            ),
                                            true,
                                        ));
                                        cx.notify();
                                        return;
                                    };
                                    light_for_save
                                        .update(cx, |st, cx| st.set_value(norm_l.clone(), window, cx));
                                    dark_for_save
                                        .update(cx, |st, cx| st.set_value(norm_d.clone(), window, cx));
                                    this.text_input_last_backend
                                        .insert("auto-theme-light-time".into(), norm_l.clone());
                                    this.text_input_last_backend
                                        .insert("auto-theme-dark-time".into(), norm_d.clone());
                                    this.submit_auto_theme_patch(
                                        json!({
                                            "lightTime": norm_l,
                                            "darkTime": norm_d,
                                        }),
                                        Some(i18n::tr_zh_str("已保存固定切换时段")),
                                        cx,
                                    );
                                })),
                            ),
                    ),
            );
        } else {
            let lat_for_save = lat_inp.clone();
            let lon_for_save = lon_inp.clone();
            let rise_display = if state.today_sunrise.is_empty() {
                "--:--".to_string()
            } else {
                state.today_sunrise.clone()
            };
            let set_display = if state.today_sunset.is_empty() {
                "--:--".to_string()
            } else {
                state.today_sunset.clone()
            };

            let mut sun_box = v_flex()
                .w_full()
                .p(px(12.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .gap(px(10.0))
                // 3a. 城市预设选择行
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(lucide_svg("compass", 14.0).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(i18n::tr_zh_str("参考城市或坐标")),
                                ),
                        )
                        .child(
                            h_dir()
                                .id("auto-theme-city-trigger")
                                .h(px(BTN_H_COMPACT))
                                .px(px(10.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(move |s| s.border_color(pal.border_strong))
                                .cursor_pointer()
                                .items_center()
                                .gap(px(8.0))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let open = this
                                        .ui_flags
                                        .get(AUTO_THEME_CITY_PICKER_FLAG)
                                        .copied()
                                        .unwrap_or(false);
                                    this.ui_flags
                                        .insert(AUTO_THEME_CITY_PICKER_FLAG.to_string(), !open);
                                    cx.notify();
                                }))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child(cur_city_label),
                                )
                                .child(
                                    div()
                                        .font_family(cached_mono_font_family())
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .tabular_nums()
                                        .text_color(pal.text_muted)
                                        .child(ltr_isolate(&coord_brief)),
                                )
                                .child(
                                    lucide_svg(
                                        if city_picker_open {
                                            "chevron-up"
                                        } else {
                                            "chevron-down"
                                        },
                                        13.0,
                                    )
                                    .text_color(pal.text_muted),
                                ),
                        ),
                );

            // 3b. 展开的 16 城市预设 + 手动经纬度胶囊网格
            if city_picker_open {
                let mut city_chips = h_dir().w_full().flex_wrap().gap(px(6.0));
                for city in AUTO_THEME_CITY_PRESETS {
                    let active = state.city_id == city.id;
                    let cid = city.id;
                    let lat_v = city.latitude;
                    let lon_v = city.longitude;
                    city_chips = city_chips.child(
                        selectable_chip(
                            SharedString::from(format!("auto-theme-city-{cid}")),
                            localized_city_label(cid),
                            active,
                            pal,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.ui_flags
                                .insert(AUTO_THEME_CITY_PICKER_FLAG.to_string(), false);
                            this.submit_auto_theme_patch(
                                json!({
                                    "cityId": cid,
                                    "latitude": lat_v,
                                    "longitude": lon_v,
                                }),
                                None,
                                cx,
                            );
                        })),
                    );
                }
                city_chips = city_chips.child(
                    selectable_chip(
                        "auto-theme-city-custom",
                        i18n::tr_zh_str("手动经纬度"),
                        is_custom_city,
                        pal,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.ui_flags
                            .insert(AUTO_THEME_CITY_PICKER_FLAG.to_string(), false);
                        this.submit_auto_theme_patch(json!({ "cityId": "custom" }), None, cx);
                    })),
                );
                sun_box = sun_box.child(city_chips);
            }

            // 3c. 手动经纬度输入框
            if is_custom_city {
                sun_box = sun_box.child(
                    div()
                        .flex()
                        .when(is_narrow, |d| d.flex_col())
                        .when(!is_narrow, |d| d.flex_row_dir().items_end())
                        .gap(px(10.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(120.0))
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_str("纬度（北纬正、南纬负）")),
                                )
                                .child(
                                    t3k_input(&lat_inp, BTN_H_COMPACT)
                                        .font_family(cached_mono_font_family()),
                                ),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w(px(120.0))
                                .gap(px(4.0))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_str("经度（东经正、西经负）")),
                                )
                                .child(
                                    t3k_input(&lon_inp, BTN_H_COMPACT)
                                        .font_family(cached_mono_font_family()),
                                ),
                        )
                        .child(
                            std_button(
                                "auto-theme-save-coords",
                                i18n::tr_zh_str("保存坐标"),
                                BTN_H_COMPACT,
                            )
                            .outline()
                            .flex_shrink_0()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let raw_lat = lat_for_save.read(cx).value().to_string();
                                let raw_lon = lon_for_save.read(cx).value().to_string();
                                let Some((lat, lon)) = parse_lat_lon_inputs(&raw_lat, &raw_lon)
                                else {
                                    this.toast_text = Some((
                                        i18n::tr_zh_str(
                                            "经纬度范围无效（纬度 -90~90，经度 -180~180）",
                                        ),
                                        true,
                                    ));
                                    cx.notify();
                                    return;
                                };
                                this.submit_auto_theme_patch(
                                    json!({
                                        "cityId": "custom",
                                        "latitude": lat,
                                        "longitude": lon,
                                    }),
                                    Some(i18n::tr_zh_str("已更新自定义经纬度")),
                                    cx,
                                );
                            })),
                        ),
                );
            }

            // 3d. 日出/日落微调偏移（±60 分钟，步进 5 分钟）
            sun_box = sun_box.child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(180.0))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("日出偏移")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(pal.text_primary)
                                            .child(format_offset_minutes_label(cur_rise_off)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .child(
                                        std_button("auto-theme-rise-dec", "-5", 24.0)
                                            .outline()
                                            .compact()
                                            .disabled(cur_rise_off <= MIN_SUN_OFFSET_MIN)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = clamp_sun_offset_minutes(
                                                    cur_rise_off - SUN_OFFSET_STEP_MIN,
                                                );
                                                this.submit_auto_theme_patch(
                                                    json!({ "sunriseOffsetMin": next }),
                                                    None,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("auto-theme-rise-inc", "+5", 24.0)
                                            .outline()
                                            .compact()
                                            .disabled(cur_rise_off >= MAX_SUN_OFFSET_MIN)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = clamp_sun_offset_minutes(
                                                    cur_rise_off + SUN_OFFSET_STEP_MIN,
                                                );
                                                this.submit_auto_theme_patch(
                                                    json!({ "sunriseOffsetMin": next }),
                                                    None,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(180.0))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh_str("日落偏移")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .tabular_nums()
                                            .text_color(pal.text_primary)
                                            .child(format_offset_minutes_label(cur_set_off)),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .child(
                                        std_button("auto-theme-set-dec", "-5", 24.0)
                                            .outline()
                                            .compact()
                                            .disabled(cur_set_off <= MIN_SUN_OFFSET_MIN)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = clamp_sun_offset_minutes(
                                                    cur_set_off - SUN_OFFSET_STEP_MIN,
                                                );
                                                this.submit_auto_theme_patch(
                                                    json!({ "sunsetOffsetMin": next }),
                                                    None,
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        std_button("auto-theme-set-inc", "+5", 24.0)
                                            .outline()
                                            .compact()
                                            .disabled(cur_set_off >= MAX_SUN_OFFSET_MIN)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = clamp_sun_offset_minutes(
                                                    cur_set_off + SUN_OFFSET_STEP_MIN,
                                                );
                                                this.submit_auto_theme_patch(
                                                    json!({ "sunsetOffsetMin": next }),
                                                    None,
                                                    cx,
                                                );
                                            })),
                                    ),
                            ),
                    ),
            );

            // 3e. 今日预计日出/日落实时预览（含极昼/极夜安全回退提示）
            if state.polar_day_or_night {
                sun_box = sun_box.child(notice_banner(
                    "circle-alert",
                    pal.warning,
                    i18n::tr_zh_str("极昼或极夜回退保护已生效"),
                    i18n::tr_zh_fmt_str(
                        "当前纬度今日无常规日出日落，已自动回退至固定时段 {{light}} / {{dark}}。",
                        &[
                            ("light", state.light_time.as_str()),
                            ("dark", state.dark_time.as_str()),
                        ],
                    ),
                    pal,
                ));
            } else {
                let offset_active = cur_rise_off != 0 || cur_set_off != 0;
                sun_box = sun_box.child(
                    h_dir()
                        .w_full()
                        .px(px(10.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(10.0))
                        .child(
                            h_dir()
                                .gap(px(14.0))
                                .items_center()
                                .flex_wrap()
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(lucide_svg("sun", 13.5).text_color(pal.warning))
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("今日日出")),
                                        )
                                        .child(
                                            div()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(pal.text_primary)
                                                .child(ltr_isolate(&rise_display)),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("moon", 13.5).text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(i18n::tr_zh_str("今日日落")),
                                        )
                                        .child(
                                            div()
                                                .font_family(cached_mono_font_family())
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(pal.text_primary)
                                                .child(ltr_isolate(&set_display)),
                                        ),
                                ),
                        )
                        .when(offset_active, |row| {
                            row.child(
                                div()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .tabular_nums()
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str(
                                        "实际切换：{{light}} / {{dark}}",
                                        &[
                                            ("light", state.effective_light_time.as_str()),
                                            ("dark", state.effective_dark_time.as_str()),
                                        ],
                                    )),
                            )
                        }),
                );
            }

            body = body.child(sun_box);
        }

        // ── 4. 生效范围分段器（3 挡）──────────────────────────────────────────
        body = body
            .child(flat_divider(pal))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(10.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w(px(180.0))
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh_str("主题切换范围")),
                            )
                            .child(
                                div()
                                    .text_start_dir()
                                    .whitespace_normal()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_str(
                                        "仅控制标准系统深浅色开关，不改动壁纸、鼠标指针或第三方私有配置",
                                    )),
                            ),
                    )
                    .child(
                        segmented_track(pal)
                            .flex_shrink_0()
                            .flex_wrap()
                            .child(
                                segmented_item(
                                    "auto-theme-scope-t3k",
                                    i18n::tr_zh_str("仅 Tools3000"),
                                    state.scope == "tools3000_only",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_auto_theme_patch(
                                        json!({ "scope": "tools3000_only" }),
                                        None,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                segmented_item(
                                    "auto-theme-scope-apps",
                                    i18n::tr_zh_str("仅 Windows 应用"),
                                    state.scope == "apps_only",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this
                                        .ui_values
                                        .get(AUTO_THEME_UI_KEY)
                                        .map(parse_auto_theme_state)
                                        .unwrap_or_default();
                                    if cur.enabled
                                        && needs_system_registry_confirmation(
                                            "apps_only",
                                            cur.system_registry_confirmed,
                                        )
                                    {
                                        this.open_auto_theme_registry_confirm_modal(
                                            AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled {
                                                scope: "apps_only".to_string(),
                                            },
                                            "apps_only".to_string(),
                                            cur.current_system_color_prevalence == Some(true),
                                            cx,
                                        );
                                        return;
                                    }
                                    this.submit_auto_theme_patch(
                                        json!({ "scope": "apps_only" }),
                                        None,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                segmented_item(
                                    "auto-theme-scope-sys-apps",
                                    i18n::tr_zh_str("系统任务栏与应用"),
                                    state.scope == "system_and_apps",
                                    26.0,
                                    pal,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let cur = this
                                        .ui_values
                                        .get(AUTO_THEME_UI_KEY)
                                        .map(parse_auto_theme_state)
                                        .unwrap_or_default();
                                    if cur.enabled
                                        && needs_system_registry_confirmation(
                                            "system_and_apps",
                                            cur.system_registry_confirmed,
                                        )
                                    {
                                        this.open_auto_theme_registry_confirm_modal(
                                            AutoThemeRegistryConfirmAction::SwitchScopeWhileEnabled {
                                                scope: "system_and_apps".to_string(),
                                            },
                                            "system_and_apps".to_string(),
                                            cur.current_system_color_prevalence == Some(true),
                                            cx,
                                        );
                                        return;
                                    }
                                    this.submit_auto_theme_patch(
                                        json!({ "scope": "system_and_apps" }),
                                        None,
                                        cx,
                                    );
                                })),
                            ),
                    ),
            )
            .when_some(
                format_current_system_theme_status(
                    state.current_system_apps_light,
                    state.current_system_shell_light,
                    state.current_system_color_prevalence,
                ),
                |parent, status_line| {
                    parent.child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                lucide_svg("monitor", 13.0)
                                    .flex_shrink_0()
                                    .text_color(pal.text_secondary),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .line_height(crate::typography::lh_caption_px())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(status_line),
                            ),
                    )
                },
            )
            .child(flat_divider(pal))
            // ── 5. 全屏避让开关 + 立即应用当前时段按钮 ───────────────────────
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w(px(220.0))
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                Switch::new("auto-theme-defer-fullscreen")
                                    .checked(state.defer_in_fullscreen)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.submit_auto_theme_patch(
                                            json!({ "deferInFullscreen": *checked }),
                                            None,
                                            cx,
                                        );
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("全屏游戏、观影或录屏时延后切换")),
                                    )
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .whitespace_normal()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str(
                                                "退出全屏或结束录屏后自动补切，休眠唤醒时立即校准",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        std_button(
                            "auto-theme-apply-now",
                            i18n::tr_zh_str("立即应用当前时段"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .loading(applying)
                        .disabled(applying)
                        .icon(t3k_btn_icon("refresh-cw"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_apply_auto_theme_now(cx);
                        })),
                    ),
            );

        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn city_presets_have_16_unique_entries_with_valid_coordinates() {
        assert_eq!(AUTO_THEME_CITY_PRESETS.len(), 16);
        let mut ids = HashSet::new();
        for city in AUTO_THEME_CITY_PRESETS {
            assert!(ids.insert(city.id), "duplicate city id: {}", city.id);
            assert!(
                (-90.0..=90.0).contains(&city.latitude),
                "invalid lat for {}",
                city.id
            );
            assert!(
                (-180.0..=180.0).contains(&city.longitude),
                "invalid lon for {}",
                city.id
            );
            assert!(!localized_city_label(city.id).trim().is_empty());
        }
        let bj = find_auto_theme_city("BEIJING").expect("beijing found");
        assert!((bj.latitude - 39.9042).abs() < 1e-4);
        assert!((bj.longitude - 116.4074).abs() < 1e-4);
        assert!(find_auto_theme_city("custom").is_none());
        assert!(find_auto_theme_city("atlantis").is_none());
    }

    #[test]
    fn hhmm_and_coordinate_validators_reject_malformed_inputs() {
        assert_eq!(validate_and_normalize_hhmm("7:00"), Some("07:00".into()));
        assert_eq!(validate_and_normalize_hhmm("00:00"), Some("00:00".into()));
        assert_eq!(validate_and_normalize_hhmm("23:59"), Some("23:59".into()));
        assert_eq!(validate_and_normalize_hhmm(" 19:05 "), Some("19:05".into()));

        for bad in ["", "24:00", "12:60", "-1:00", "7:5", "ab:cd", "07:00:00"] {
            assert_eq!(
                validate_and_normalize_hhmm(bad),
                None,
                "expected None for {bad:?}"
            );
        }

        assert_eq!(
            parse_lat_lon_inputs("39.9042", "116.4074"),
            Some((39.9042, 116.4074))
        );
        assert_eq!(
            parse_lat_lon_inputs("-33.8688", "-74.0060"),
            Some((-33.8688, -74.0060))
        );
        assert!(parse_lat_lon_inputs("90.1", "0").is_none());
        assert!(parse_lat_lon_inputs("0", "-180.5").is_none());
        assert!(parse_lat_lon_inputs("NaN", "116.0").is_none());
        assert!(parse_lat_lon_inputs("abc", "116.0").is_none());
    }

    #[test]
    fn parse_state_handles_defaults_sanitization_and_summary_badges() {
        let def = parse_auto_theme_state(&json!({}));
        assert!(!def.enabled);
        assert_eq!(def.mode, "schedule");
        assert_eq!(def.light_time, "07:00");
        assert_eq!(def.dark_time, "19:00");
        assert_eq!(def.city_id, "beijing");
        assert_eq!(def.scope, "tools3000_only");
        assert!(!def.system_registry_confirmed);
        assert!(def.defer_in_fullscreen);
        assert_eq!(format_auto_theme_summary_badge(&def), "已关闭");

        let sun_on = parse_auto_theme_state(&json!({
            "enabled": true,
            "mode": "sun",
            "cityId": "tokyo",
            "sunriseOffsetMin": 120,
            "sunsetOffsetMin": -90,
            "scope": "apps_only",
            "todaySunrise": "05:12",
            "todaySunset": "18:45",
            "effectiveLightTime": "06:12",
            "effectiveDarkTime": "17:45",
            "effectiveDesiredDark": true,
            "lastAppliedDark": true
        }));
        assert!(sun_on.enabled);
        assert_eq!(sun_on.mode, "sun");
        assert_eq!(sun_on.city_id, "tokyo");
        assert_eq!(sun_on.sunrise_offset_min, 60);
        assert_eq!(sun_on.sunset_offset_min, -60);
        assert_eq!(sun_on.scope, "apps_only");
        assert_eq!(sun_on.last_applied_dark, Some(true));
        let badge = format_auto_theme_summary_badge(&sun_on);
        assert!(badge.contains("06:12") && badge.contains("17:45"));

        let polar = parse_auto_theme_state(&json!({
            "enabled": true,
            "mode": "sun",
            "lightTime": "08:00",
            "darkTime": "20:00",
            "polarDayOrNight": true
        }));
        let polar_badge = format_auto_theme_summary_badge(&polar);
        assert!(polar_badge.contains("08:00") && polar_badge.contains("20:00"));

        let deferred = parse_auto_theme_state(&json!({
            "enabled": true,
            "deferredByFullscreen": true
        }));
        assert!(format_auto_theme_summary_badge(&deferred).contains("全屏"));
    }

    #[test]
    fn offset_labels_coordinates_and_optimistic_patch_behave_accurately() {
        assert_eq!(clamp_sun_offset_minutes(100), 60);
        assert_eq!(clamp_sun_offset_minutes(-100), -60);
        assert_eq!(format_offset_minutes_label(0), "不偏移");
        assert!(format_offset_minutes_label(15).contains("+15"));
        assert!(format_offset_minutes_label(-20).contains("20"));

        assert_eq!(
            format_coordinates_brief(39.9042, 116.4074),
            "39.90°N, 116.41°E"
        );
        assert_eq!(
            format_coordinates_brief(-33.8688, -74.0060),
            "33.87°S, 74.01°W"
        );

        let mut base = json!({ "enabled": false, "mode": "schedule" });
        apply_optimistic_patch(&mut base, &json!({ "enabled": true, "scope": "tools3000_only" }));
        assert_eq!(base["enabled"], json!(true));
        assert_eq!(base["mode"], json!("schedule"));
        assert_eq!(base["scope"], json!("tools3000_only"));
    }

    #[test]
    fn parse_system_theme_probes_status_line_and_restore_toasts() {
        let parsed = parse_auto_theme_state(&json!({
            "enabled": false,
            "systemRegistryConfirmed": true,
            "currentSystemAppsLight": true,
            "currentSystemShellLight": false,
            "currentSystemColorPrevalence": true,
            "hasPreEnableSnapshot": false,
            "restoredPreviousTheme": true,
            "restoredAppsLight": true,
            "restoredSystemLight": null,
            "restoredColorPrevalence": true
        }));
        assert!(parsed.system_registry_confirmed);
        assert_eq!(parsed.current_system_apps_light, Some(true));
        assert_eq!(parsed.current_system_shell_light, Some(false));
        assert_eq!(parsed.current_system_color_prevalence, Some(true));
        assert!(!parsed.has_pre_enable_snapshot);
        assert!(parsed.restored_previous_theme);
        assert_eq!(parsed.restored_apps_light, Some(true));
        assert_eq!(parsed.restored_system_light, None);
        assert_eq!(parsed.restored_color_prevalence, Some(true));

        assert!(!scope_writes_windows_registry("tools3000_only"));
        assert!(scope_writes_windows_registry("apps_only"));
        assert!(scope_writes_windows_registry("system_and_apps"));
        assert!(!needs_system_registry_confirmation("tools3000_only", false));
        assert!(needs_system_registry_confirmation("apps_only", false));
        assert!(needs_system_registry_confirmation("system_and_apps", false));
        assert!(!needs_system_registry_confirmation("apps_only", true));
        assert!(!needs_system_registry_confirmation("system_and_apps", true));

        assert_eq!(format_current_system_theme_status(None, None, None), None);
        assert_eq!(
            format_current_system_theme_status(Some(true), Some(false), Some(false)).as_deref(),
            Some("当前系统主题：应用 浅色 · 任务栏 深色")
        );
        assert_eq!(
            format_current_system_theme_status(Some(true), Some(false), Some(true)).as_deref(),
            Some("当前系统主题：应用 浅色 · 任务栏 深色（已开启主题色）")
        );
        assert_eq!(
            format_current_system_theme_status(Some(false), Some(false), None).as_deref(),
            Some("当前系统主题：应用 深色 · 任务栏 深色")
        );
        assert_eq!(
            format_current_system_theme_status(Some(true), None, None).as_deref(),
            Some("当前系统主题：应用 浅色 · 任务栏 未知")
        );

        assert_eq!(
            format_auto_theme_toggle_toast(true, &json!({})),
            "已启用自动深浅色切换"
        );
        assert_eq!(
            format_auto_theme_toggle_toast(false, &json!({ "restoredPreviousTheme": false })),
            "已关闭自动深浅色切换"
        );
        assert_eq!(
            format_auto_theme_toggle_toast(
                false,
                &json!({ "restoredPreviousTheme": true, "restoredAppsLight": true })
            ),
            "已关闭自动深浅色切换，并已恢复开启前的浅色主题"
        );
        assert_eq!(
            format_auto_theme_toggle_toast(
                false,
                &json!({ "restoredPreviousTheme": true, "restoredAppsLight": false })
            ),
            "已关闭自动深浅色切换，并已恢复开启前的深色主题"
        );
        assert_eq!(
            format_auto_theme_toggle_toast(
                false,
                &json!({ "restoredPreviousTheme": true, "restoredAppsLight": null })
            ),
            "已关闭自动深浅色切换，并已恢复开启前的主题"
        );
        assert_eq!(
            format_scope_switch_restore_toast(
                Some("tools3000_only"),
                &json!({ "restoredPreviousTheme": true })
            )
            .as_deref(),
            Some("已切回「仅 Tools3000」，并已恢复开启前的 Windows 主题")
        );
        assert_eq!(
            format_scope_switch_restore_toast(
                Some("apps_only"),
                &json!({ "restoredPreviousTheme": true })
            ),
            None
        );
    }
}
