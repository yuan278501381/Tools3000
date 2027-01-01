//! 自动深浅色主题调度纯离线 NOAA 天文引擎与四元快照无损回滚策略（GitHub Issue `#535`）。
//!
//! 100% 移植原 C++ `AutoThemeScheduler.h/.cpp`：
//! 1. 纯离线 NOAA 天文日出日落公式（含二次精化，精度 `<10s`），完整处理南北半球、东西经、夏令时偏移与
//!    高纬度极昼 (`PolarDay`) / 极夜 (`PolarNight`) 安全回退至固定时段；
//! 2. 16 个国内外代表城市经纬度预设 (SSOT)；
//! 3. 四元注册表快照 (`SystemUsesLightTheme`, `AppsUseLightTheme`, `ColorPrevalence`, `tools3000Theme`)
//!    无损回滚纯策略（含 Win11 彩色任务栏 `ColorPrevalence` 暗坑防御，且绝不覆盖用户手动干预过的项）；
//! 4. `TOOLS3000_AUTO_THEME_DRY_RUN=1` 防连坐守卫与基于 `windows-registry 0.101.0` 的只读系统主题探针。

use std::f64::consts::PI;

use serde::{Deserialize, Serialize};

use crate::constants::{
    AUTO_THEME_DEFAULT_DARK_MINUTE, AUTO_THEME_DEFAULT_LIGHT_MINUTE, AUTO_THEME_MAX_SUN_OFFSET_MIN,
    AUTO_THEME_MIN_SUN_OFFSET_MIN, ENV_AUTO_THEME_DRY_RUN, REG_APPS_USE_LIGHT_THEME_VALUE,
    REG_COLOR_PREVALENCE_VALUE, REG_PERSONALIZE_SUBKEY, REG_SYSTEM_USES_LIGHT_THEME_VALUE,
};

const DEG_TO_RAD: f64 = PI / 180.0;
const RAD_TO_DEG: f64 = 180.0 / PI;
/// 官方日出日落天顶角（标准大气折射 34' + 太阳视半径 16'）。
const OFFICIAL_SOLAR_ZENITH_DEG: f64 = 90.833;

/// 自动深浅色切换模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoThemeMode {
    #[default]
    Schedule,
    Sun,
}

impl AutoThemeMode {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "schedule" => Some(Self::Schedule),
            "sun" => Some(Self::Sun),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Schedule => "schedule",
            Self::Sun => "sun",
        }
    }
}

/// 主题切换生效范围。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoThemeScope {
    SystemAndApps,
    AppsOnly,
    #[default]
    Tools3000Only,
}

impl AutoThemeScope {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "system_and_apps" => Some(Self::SystemAndApps),
            "apps_only" => Some(Self::AppsOnly),
            "tools3000_only" => Some(Self::Tools3000Only),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemAndApps => "system_and_apps",
            Self::AppsOnly => "apps_only",
            Self::Tools3000Only => "tools3000_only",
        }
    }

    pub const fn writes_windows_registry(self) -> bool {
        matches!(self, Self::SystemAndApps | Self::AppsOnly)
    }
}

/// 高纬度极昼/极夜状态枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolarState {
    #[default]
    Normal,
    PolarDay,
    PolarNight,
}

impl PolarState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::PolarDay => "polar_day",
            Self::PolarNight => "polar_night",
        }
    }
}

/// 内置城市经纬度预设条目（16 城 SSOT）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemeCityPreset {
    pub id: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub latitude: f64,
    pub longitude: f64,
}

/// 16 个国内外代表城市内置经纬度预设（与原 C++ `AutoThemeScheduler.cpp` 1:1 对齐）。
pub const BUILTIN_AUTO_THEME_CITY_PRESETS: &[AutoThemeCityPreset] = &[
    AutoThemeCityPreset { id: "beijing",       name_zh: "北京",   name_en: "Beijing",       latitude: 39.9042,  longitude: 116.4074 },
    AutoThemeCityPreset { id: "shanghai",      name_zh: "上海",   name_en: "Shanghai",      latitude: 31.2304,  longitude: 121.4737 },
    AutoThemeCityPreset { id: "guangzhou",     name_zh: "广州",   name_en: "Guangzhou",     latitude: 23.1291,  longitude: 113.2644 },
    AutoThemeCityPreset { id: "shenzhen",      name_zh: "深圳",   name_en: "Shenzhen",      latitude: 22.5431,  longitude: 114.0579 },
    AutoThemeCityPreset { id: "chengdu",       name_zh: "成都",   name_en: "Chengdu",       latitude: 30.5728,  longitude: 104.0668 },
    AutoThemeCityPreset { id: "hangzhou",      name_zh: "杭州",   name_en: "Hangzhou",      latitude: 30.2741,  longitude: 120.1551 },
    AutoThemeCityPreset { id: "hong_kong",     name_zh: "香港",   name_en: "Hong Kong",     latitude: 22.3193,  longitude: 114.1694 },
    AutoThemeCityPreset { id: "taipei",        name_zh: "台北",   name_en: "Taipei",        latitude: 25.0330,  longitude: 121.5654 },
    AutoThemeCityPreset { id: "tokyo",         name_zh: "东京",   name_en: "Tokyo",         latitude: 35.6762,  longitude: 139.6503 },
    AutoThemeCityPreset { id: "seoul",         name_zh: "首尔",   name_en: "Seoul",         latitude: 37.5665,  longitude: 126.9780 },
    AutoThemeCityPreset { id: "singapore",     name_zh: "新加坡", name_en: "Singapore",     latitude: 1.3521,   longitude: 103.8198 },
    AutoThemeCityPreset { id: "london",        name_zh: "伦敦",   name_en: "London",        latitude: 51.5074,  longitude: -0.1278  },
    AutoThemeCityPreset { id: "berlin",        name_zh: "柏林",   name_en: "Berlin",        latitude: 52.5200,  longitude: 13.4050  },
    AutoThemeCityPreset { id: "new_york",      name_zh: "纽约",   name_en: "New York",      latitude: 40.7128,  longitude: -74.0060 },
    AutoThemeCityPreset { id: "san_francisco", name_zh: "旧金山", name_en: "San Francisco", latitude: 37.7749,  longitude: -122.4194 },
    AutoThemeCityPreset { id: "sydney",        name_zh: "悉尼",   name_en: "Sydney",        latitude: -33.8688, longitude: 151.2093 },
];

/// 按城市 ID 查找内置预设（大小写不敏感，`"custom"` 与未知 ID 返回 `None`）。
pub fn find_auto_theme_city_preset(city_id: &str) -> Option<&'static AutoThemeCityPreset> {
    let lower = city_id.trim().to_ascii_lowercase();
    if lower.is_empty() || lower == "custom" {
        return None;
    }
    BUILTIN_AUTO_THEME_CITY_PRESETS
        .iter()
        .find(|preset| preset.id == lower)
}

/// 本地公历日期时间与相对 UTC 时区偏移（分钟）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemeLocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub tz_offset_minutes: i32,
}

/// 纯离线 NOAA 天文日出日落计算结果。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SunTimesResult {
    pub valid: bool,
    pub polar_day_or_night: bool,
    pub polar_state: PolarState,
    pub sunrise_minute: i32,
    pub sunset_minute: i32,
    pub solar_noon_minute: f64,
}

impl Default for SunTimesResult {
    fn default() -> Self {
        Self {
            valid: false,
            polar_day_or_night: false,
            polar_state: PolarState::Normal,
            sunrise_minute: AUTO_THEME_DEFAULT_LIGHT_MINUTE,
            sunset_minute: AUTO_THEME_DEFAULT_DARK_MINUTE,
            solar_noon_minute: 720.0,
        }
    }
}

/// 自动深浅色调度完整配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemeConfig {
    pub enabled: bool,
    pub mode: AutoThemeMode,
    pub light_time: String,
    pub dark_time: String,
    pub city_id: String,
    pub latitude: f64,
    pub longitude: f64,
    pub sunrise_offset_min: i32,
    pub sunset_offset_min: i32,
    pub scope: AutoThemeScope,
    pub defer_in_fullscreen: bool,
    pub system_registry_confirmed: bool,
}

impl Default for AutoThemeConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: AutoThemeMode::Schedule,
            light_time: "07:00".to_string(),
            dark_time: "19:00".to_string(),
            city_id: "beijing".to_string(),
            latitude: 39.9042,
            longitude: 116.4074,
            sunrise_offset_min: 0,
            sunset_offset_min: 0,
            scope: AutoThemeScope::Tools3000Only,
            defer_in_fullscreen: true,
            system_registry_confirmed: false,
        }
    }
}

/// 时段与日出日落纯函数评估快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemeScheduleEvaluation {
    pub effective_desired_dark: bool,
    pub polar_day_or_night: bool,
    pub polar_state: PolarState,
    pub effective_light_minute: i32,
    pub effective_dark_minute: i32,
    pub today_sunrise: Option<String>,
    pub today_sunset: Option<String>,
    pub effective_light_time: String,
    pub effective_dark_time: String,
}

/// 开启自动深浅色前的四元系统与软件原始主题快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoThemePreEnableSnapshot {
    pub valid: bool,
    pub system_light: Option<bool>,
    pub apps_light: Option<bool>,
    pub color_prevalence: Option<bool>,
    pub tools3000_theme: String,
    pub last_written_system_light: Option<bool>,
    pub last_written_apps_light: Option<bool>,
    pub last_written_color_prevalence: Option<bool>,
    pub last_written_tools3000_theme: Option<String>,
}

/// 当前 Windows Personalize 注册表三键只读探测快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemThemeProbe {
    pub system_light: Option<bool>,
    pub apps_light: Option<bool>,
    pub color_prevalence: Option<bool>,
}

/// 关闭自动深浅色时的四元无损回滚计划（仅含未被用户手动修改、确需还原的键）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThemeRestorePlan {
    pub restore_system_light: Option<bool>,
    pub restore_apps_light: Option<bool>,
    pub restore_color_prevalence: Option<bool>,
    pub restore_tools3000_theme: Option<String>,
}

impl ThemeRestorePlan {
    pub fn has_registry_changes(&self) -> bool {
        self.restore_system_light.is_some()
            || self.restore_apps_light.is_some()
            || self.restore_color_prevalence.is_some()
    }

    pub fn is_empty(&self) -> bool {
        !self.has_registry_changes() && self.restore_tools3000_theme.is_none()
    }
}

/// 将任意分钟数折叠到 `[0, 1439]`。
#[inline]
pub const fn wrap_minute_of_day(minute_of_day: i32) -> i32 {
    minute_of_day.rem_euclid(1440)
}

/// 解析 `"HH:MM"` 时间串为当日分钟数 `[0, 1439]`（严格校验 `00..=23` 与 `00..=59`）。
pub fn parse_auto_theme_hh_mm(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let (h_part, m_part) = trimmed.split_once(':')?;
    if h_part.is_empty() || h_part.len() > 2 || m_part.len() != 2 || m_part.contains(':') {
        return None;
    }
    if !h_part.bytes().all(|b| b.is_ascii_digit()) || !m_part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hour: i32 = h_part.parse().ok()?;
    let minute: i32 = m_part.parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    Some(hour * 60 + minute)
}

/// 将当日分钟数规范化到 `[0, 1439]` 并格式化为 `"HH:MM"`。
pub fn format_auto_theme_hh_mm(minute_of_day: i32) -> String {
    let norm = wrap_minute_of_day(minute_of_day);
    format!("{:02}:{:02}", norm / 60, norm % 60)
}

fn is_valid_gregorian_date(year: i32, month: u32, day: u32) -> bool {
    if !(1900..=2200).contains(&year) || !(1..=12).contains(&month) || day < 1 {
        return false;
    }
    const DAYS: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let mut max_day = DAYS[(month - 1) as usize];
    if month == 2 && ((year % 4 == 0 && year % 100 != 0) || year % 400 == 0) {
        max_day = 29;
    }
    day <= max_day
}

fn normalize_degrees_360(deg: f64) -> f64 {
    let r = deg % 360.0;
    if r < 0.0 { r + 360.0 } else { r }
}

fn gregorian_to_julian_day_utc0(year: i32, month: u32, day: u32) -> f64 {
    let (mut y, mut m) = (year, month as i32);
    if m <= 2 {
        y -= 1;
        m += 12;
    }
    let a = y / 100;
    let b = 2 - a + (a / 4);
    (365.25 * f64::from(y + 4716)).floor()
        + (30.6001 * f64::from(m + 1)).floor()
        + f64::from(day as i32 + b)
        - 1524.5
}

struct SolarEphemeris {
    declination_rad: f64,
    equation_of_time_min: f64,
}

fn compute_solar_ephemeris(julian_day: f64) -> SolarEphemeris {
    let t = (julian_day - 2451545.0) / 36525.0;
    let geom_mean_long_deg = normalize_degrees_360(280.46646 + t * (36000.76983 + 0.0003032 * t));
    let geom_mean_anom_deg = 357.52911 + t * (35999.05029 - 0.0001537 * t);
    let geom_mean_anom_rad = geom_mean_anom_deg * DEG_TO_RAD;
    let eccent = 0.016708634 - t * (0.000042037 + 0.0000001267 * t);

    let sun_eq_of_ctr = geom_mean_anom_rad.sin() * (1.914602 - t * (0.004817 + 0.000014 * t))
        + (2.0 * geom_mean_anom_rad).sin() * (0.019993 - 0.000101 * t)
        + (3.0 * geom_mean_anom_rad).sin() * 0.000289;

    let sun_true_long_deg = geom_mean_long_deg + sun_eq_of_ctr;
    let omega_rad = (125.04 - 1934.136 * t) * DEG_TO_RAD;
    let sun_app_long_deg = sun_true_long_deg - 0.00569 - 0.00478 * omega_rad.sin();

    let mean_obliq_deg =
        23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001813))) / 60.0) / 60.0;
    let obliq_corr_deg = mean_obliq_deg + 0.00256 * omega_rad.cos();
    let obliq_corr_rad = obliq_corr_deg * DEG_TO_RAD;

    let sin_decl = (obliq_corr_rad.sin() * (sun_app_long_deg * DEG_TO_RAD).sin()).clamp(-1.0, 1.0);
    let decl_rad = sin_decl.asin();

    let tan_half_obliq = (obliq_corr_rad / 2.0).tan();
    let var_y = tan_half_obliq * tan_half_obliq;
    let geom_mean_long_rad = geom_mean_long_deg * DEG_TO_RAD;

    let eq_of_time_rad = var_y * (2.0 * geom_mean_long_rad).sin()
        - 2.0 * eccent * geom_mean_anom_rad.sin()
        + 4.0 * eccent * var_y * geom_mean_anom_rad.sin() * (2.0 * geom_mean_long_rad).cos()
        - 0.5 * var_y * var_y * (4.0 * geom_mean_long_rad).sin()
        - 1.25 * eccent * eccent * (2.0 * geom_mean_anom_rad).sin();

    SolarEphemeris {
        declination_rad: decl_rad,
        equation_of_time_min: 4.0 * eq_of_time_rad * RAD_TO_DEG,
    }
}

fn evaluate_solar_hour_angle(lat_rad: f64, decl_rad: f64) -> (PolarState, f64) {
    let cos_zenith = (OFFICIAL_SOLAR_ZENITH_DEG * DEG_TO_RAD).cos();
    let sin_lat_sin_decl = lat_rad.sin() * decl_rad.sin();
    let cos_lat_cos_decl = lat_rad.cos() * decl_rad.cos();

    if cos_lat_cos_decl.abs() <= 1e-12 {
        return if sin_lat_sin_decl > cos_zenith {
            (PolarState::PolarDay, 0.0)
        } else {
            (PolarState::PolarNight, 0.0)
        };
    }

    let cos_ha = (cos_zenith - sin_lat_sin_decl) / cos_lat_cos_decl;
    if cos_ha < -1.0 {
        return (PolarState::PolarDay, 0.0);
    }
    if cos_ha > 1.0 {
        return (PolarState::PolarNight, 0.0);
    }
    (
        PolarState::Normal,
        cos_ha.clamp(-1.0, 1.0).acos() * RAD_TO_DEG,
    )
}

/// 100% 纯离线 NOAA 天文日出日落公式（含二次精化与极昼/极夜安全边界）。
pub fn compute_local_sun_times(
    year: i32,
    month: u32,
    day: u32,
    lat_deg: f64,
    lon_deg: f64,
    tz_offset_minutes: i32,
) -> SunTimesResult {
    let mut res = SunTimesResult::default();
    if !is_valid_gregorian_date(year, month, day)
        || !lat_deg.is_finite()
        || !lon_deg.is_finite()
        || !(-90.0..=90.0).contains(&lat_deg)
        || !(-180.0..=180.0).contains(&lon_deg)
        || !(-720..=840).contains(&tz_offset_minutes)
    {
        return res;
    }

    let tz_min = f64::from(tz_offset_minutes);
    let jd_utc0 = gregorian_to_julian_day_utc0(year, month, day);
    let jd_local_noon = jd_utc0 + 0.5 - (tz_min / 1440.0);
    let lat_rad = lat_deg * DEG_TO_RAD;

    let noon_ephem = compute_solar_ephemeris(jd_local_noon);
    let solar_noon_min = 720.0 - 4.0 * lon_deg - noon_ephem.equation_of_time_min + tz_min;
    let (noon_polar, noon_ha_deg) = evaluate_solar_hour_angle(lat_rad, noon_ephem.declination_rad);

    res.valid = true;
    res.solar_noon_minute = solar_noon_min;
    res.polar_state = noon_polar;
    if noon_polar != PolarState::Normal {
        res.polar_day_or_night = true;
        return res;
    }

    let mut rise_min = solar_noon_min - 4.0 * noon_ha_deg;
    let mut set_min = solar_noon_min + 4.0 * noon_ha_deg;

    // 二次精化日出
    let jd_rise = jd_utc0 + (rise_min - tz_min) / 1440.0;
    let rise_ephem = compute_solar_ephemeris(jd_rise);
    let (rise_polar, rise_ha_deg) = evaluate_solar_hour_angle(lat_rad, rise_ephem.declination_rad);
    if rise_polar != PolarState::Normal {
        res.polar_state = rise_polar;
        res.polar_day_or_night = true;
        return res;
    }
    let rise_noon = 720.0 - 4.0 * lon_deg - rise_ephem.equation_of_time_min + tz_min;
    rise_min = rise_noon - 4.0 * rise_ha_deg;

    // 二次精化日落
    let jd_set = jd_utc0 + (set_min - tz_min) / 1440.0;
    let set_ephem = compute_solar_ephemeris(jd_set);
    let (set_polar, set_ha_deg) = evaluate_solar_hour_angle(lat_rad, set_ephem.declination_rad);
    if set_polar != PolarState::Normal {
        res.polar_state = set_polar;
        res.polar_day_or_night = true;
        return res;
    }
    let set_noon = 720.0 - 4.0 * lon_deg - set_ephem.equation_of_time_min + tz_min;
    set_min = set_noon + 4.0 * set_ha_deg;

    if !rise_min.is_finite() || !set_min.is_finite() {
        res.valid = false;
        return res;
    }

    res.polar_day_or_night = false;
    res.polar_state = PolarState::Normal;
    res.sunrise_minute = wrap_minute_of_day(rise_min.round() as i32);
    res.sunset_minute = wrap_minute_of_day(set_min.round() as i32);
    res
}

/// 按当前分钟数与浅/深色切换分钟点（支持跨午夜时段）判定当前应否处于深色模式。
pub const fn evaluate_desired_dark_for_minutes(
    now_minute_of_day: i32,
    light_minute_of_day: i32,
    dark_minute_of_day: i32,
) -> bool {
    let now_min = wrap_minute_of_day(now_minute_of_day);
    let light_min = wrap_minute_of_day(light_minute_of_day);
    let dark_min = wrap_minute_of_day(dark_minute_of_day);

    if light_min == dark_min {
        return false;
    }
    if light_min < dark_min {
        !(now_min >= light_min && now_min < dark_min)
    } else {
        now_min >= dark_min && now_min < light_min
    }
}

/// 根据配置与本地日期时间计算完整时段评估快照（极昼/极夜自动安全回退至 `light_time` / `dark_time`）。
pub fn evaluate_auto_theme_schedule(
    config: &AutoThemeConfig,
    local_now: &AutoThemeLocalDateTime,
) -> AutoThemeScheduleEvaluation {
    let now_min = wrap_minute_of_day((local_now.hour as i32) * 60 + (local_now.minute as i32));
    let fallback_light =
        parse_auto_theme_hh_mm(&config.light_time).unwrap_or(AUTO_THEME_DEFAULT_LIGHT_MINUTE);
    let fallback_dark =
        parse_auto_theme_hh_mm(&config.dark_time).unwrap_or(AUTO_THEME_DEFAULT_DARK_MINUTE);

    let sun = compute_local_sun_times(
        local_now.year,
        local_now.month,
        local_now.day,
        config.latitude,
        config.longitude,
        local_now.tz_offset_minutes,
    );

    let (today_sunrise, today_sunset) = if sun.valid && !sun.polar_day_or_night {
        (
            Some(format_auto_theme_hh_mm(sun.sunrise_minute)),
            Some(format_auto_theme_hh_mm(sun.sunset_minute)),
        )
    } else {
        (None, None)
    };

    let (eff_light, eff_dark) =
        if config.mode == AutoThemeMode::Sun && sun.valid && !sun.polar_day_or_night {
            let rise_off = config
                .sunrise_offset_min
                .clamp(AUTO_THEME_MIN_SUN_OFFSET_MIN, AUTO_THEME_MAX_SUN_OFFSET_MIN);
            let set_off = config
                .sunset_offset_min
                .clamp(AUTO_THEME_MIN_SUN_OFFSET_MIN, AUTO_THEME_MAX_SUN_OFFSET_MIN);
            (
                wrap_minute_of_day(sun.sunrise_minute + rise_off),
                wrap_minute_of_day(sun.sunset_minute + set_off),
            )
        } else {
            (fallback_light, fallback_dark)
        };

    AutoThemeScheduleEvaluation {
        effective_desired_dark: evaluate_desired_dark_for_minutes(now_min, eff_light, eff_dark),
        polar_day_or_night: sun.valid && sun.polar_day_or_night,
        polar_state: if sun.valid {
            sun.polar_state
        } else {
            PolarState::Normal
        },
        effective_light_minute: eff_light,
        effective_dark_minute: eff_dark,
        today_sunrise,
        today_sunset,
        effective_light_time: format_auto_theme_hh_mm(eff_light),
        effective_dark_time: format_auto_theme_hh_mm(eff_dark),
    }
}

/// 四元注册表快照无损回滚纯策略：
/// - 仅还原「我们上次写过且当前仍等于上次写入值」的项，绝不覆盖用户在运行期间手动改过的主题；
/// - 内置 Win11 `ColorPrevalence` 彩色任务栏暗坑防御：浅色任务栏会清零/隐藏 `ColorPrevalence`，
///   当任务栏还原回深色或 `ColorPrevalence` 丢失且原快照开启了彩色任务栏时，显式补回 `Some(true)`。
pub fn compute_theme_restore_plan(
    snap: &AutoThemePreEnableSnapshot,
    current_registry: &SystemThemeProbe,
    current_tools3000_theme: Option<&str>,
) -> ThemeRestorePlan {
    let mut plan = ThemeRestorePlan::default();
    if !snap.valid {
        return plan;
    }

    if let (Some(last_sys), Some(orig_sys), Some(cur_sys)) = (
        snap.last_written_system_light,
        snap.system_light,
        current_registry.system_light,
    ) && cur_sys == last_sys
        && orig_sys != cur_sys
    {
        plan.restore_system_light = Some(orig_sys);
    }

    if let (Some(last_apps), Some(orig_apps), Some(cur_apps)) = (
        snap.last_written_apps_light,
        snap.apps_light,
        current_registry.apps_light,
    ) && cur_apps == last_apps
        && orig_apps != cur_apps
    {
        plan.restore_apps_light = Some(orig_apps);
    }

    if let Some(orig_prev) = snap.color_prevalence {
        let system_track_untouched_by_user = matches!(
            (snap.last_written_system_light, current_registry.system_light),
            (Some(last), Some(cur)) if last == cur
        );
        if let (Some(last_prev), Some(cur_prev)) = (
            snap.last_written_color_prevalence,
            current_registry.color_prevalence,
        ) && cur_prev == last_prev
            && orig_prev != cur_prev
        {
            plan.restore_color_prevalence = Some(orig_prev);
        } else if system_track_untouched_by_user && orig_prev {
            let lost_prevalence = !current_registry.color_prevalence.unwrap_or(false);
            let restoring_shell_to_dark = matches!(plan.restore_system_light, Some(false));
            if lost_prevalence || restoring_shell_to_dark {
                plan.restore_color_prevalence = Some(true);
            }
        }
    }

    if let (Some(last_t3k), Some(cur_t3k)) = (
        snap.last_written_tools3000_theme.as_deref(),
        current_tools3000_theme,
    ) && cur_t3k == last_t3k
        && !snap.tools3000_theme.is_empty()
        && snap.tools3000_theme != cur_t3k
    {
        plan.restore_tools3000_theme = Some(snap.tools3000_theme.clone());
    }

    plan
}

/// 依赖注入检测 `TOOLS3000_AUTO_THEME_DRY_RUN=1` 防连坐守卫。
pub fn is_auto_theme_dry_run_enabled_with<F>(mut lookup: F) -> bool
where
    F: FnMut(&str) -> Option<String>,
{
    lookup(ENV_AUTO_THEME_DRY_RUN)
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
        .unwrap_or(false)
}

/// 检测当前进程是否开启了 `TOOLS3000_AUTO_THEME_DRY_RUN=1` 防连坐测试守卫（绝不触碰真实 HKCU）。
pub fn is_auto_theme_dry_run_env_enabled() -> bool {
    is_auto_theme_dry_run_enabled_with(|k| std::env::var(k).ok())
}

/// 纯只读探测当前 Windows `HKCU\...\Themes\Personalize` 主题三键（零写入副作用）。
pub fn probe_windows_personalize_theme() -> SystemThemeProbe {
    #[cfg(windows)]
    {
        let Ok(key) = windows_registry::CURRENT_USER.open(REG_PERSONALIZE_SUBKEY) else {
            return SystemThemeProbe::default();
        };
        SystemThemeProbe {
            system_light: key
                .get_u32(REG_SYSTEM_USES_LIGHT_THEME_VALUE)
                .ok()
                .map(|v| v != 0),
            apps_light: key
                .get_u32(REG_APPS_USE_LIGHT_THEME_VALUE)
                .ok()
                .map(|v| v != 0),
            color_prevalence: key
                .get_u32(REG_COLOR_PREVALENCE_VALUE)
                .ok()
                .map(|v| v != 0),
        }
    }
    #[cfg(not(windows))]
    {
        SystemThemeProbe::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noaa_offline_sun_times_match_beijing_equinox_and_polar_safe_fallback() {
        assert_eq!(BUILTIN_AUTO_THEME_CITY_PRESETS.len(), 16);
        let bj = find_auto_theme_city_preset("BEIJING").expect("beijing preset");
        assert!(find_auto_theme_city_preset("custom").is_none());

        // 北京春分 (2026-03-20, UTC+8)：日出约 06:15~06:25，日落约 18:20~18:30
        let sun = compute_local_sun_times(2026, 3, 20, bj.latitude, bj.longitude, 480);
        assert!(sun.valid);
        assert!(!sun.polar_day_or_night);
        assert_eq!(sun.polar_state, PolarState::Normal);
        assert!(
            (365..=395).contains(&sun.sunrise_minute),
            "sunrise={}",
            sun.sunrise_minute
        );
        assert!(
            (1095..=1125).contains(&sun.sunset_minute),
            "sunset={}",
            sun.sunset_minute
        );

        // 北极圈朗伊尔城 (78.22N, 15.63E) 夏至极昼 & 冬至极夜必须安全回退固定时段
        let polar_day = compute_local_sun_times(2026, 6, 21, 78.22, 15.63, 120);
        assert!(polar_day.valid && polar_day.polar_day_or_night);
        assert_eq!(polar_day.polar_state, PolarState::PolarDay);

        let polar_night = compute_local_sun_times(2026, 12, 21, 78.22, 15.63, 60);
        assert!(polar_night.valid && polar_night.polar_day_or_night);
        assert_eq!(polar_night.polar_state, PolarState::PolarNight);

        let cfg = AutoThemeConfig {
            enabled: true,
            mode: AutoThemeMode::Sun,
            light_time: "07:30".to_string(),
            dark_time: "18:45".to_string(),
            city_id: "custom".to_string(),
            latitude: 78.22,
            longitude: 15.63,
            ..AutoThemeConfig::default()
        };
        let eval = evaluate_auto_theme_schedule(
            &cfg,
            &AutoThemeLocalDateTime {
                year: 2026,
                month: 6,
                day: 21,
                hour: 20,
                minute: 0,
                tz_offset_minutes: 120,
            },
        );
        assert!(eval.polar_day_or_night);
        assert_eq!(eval.effective_light_time, "07:30");
        assert_eq!(eval.effective_dark_time, "18:45");
        assert!(eval.effective_desired_dark);
    }

    #[test]
    fn four_tuple_registry_snapshot_restores_losslessly_and_respects_manual_override() {
        // 场景 1：开启前深色任务栏 + ColorPrevalence=1，调度器切到浅色导致 Win11 清零 ColorPrevalence
        let snap = AutoThemePreEnableSnapshot {
            valid: true,
            system_light: Some(false),
            apps_light: Some(false),
            color_prevalence: Some(true),
            tools3000_theme: "system".to_string(),
            last_written_system_light: Some(true),
            last_written_apps_light: Some(true),
            last_written_color_prevalence: None,
            last_written_tools3000_theme: Some("light".to_string()),
        };
        let cur = SystemThemeProbe {
            system_light: Some(true),
            apps_light: Some(true),
            color_prevalence: Some(false), // Win11 浅色任务栏清零了重点色
        };
        let plan = compute_theme_restore_plan(&snap, &cur, Some("light"));
        assert_eq!(plan.restore_system_light, Some(false));
        assert_eq!(plan.restore_apps_light, Some(false));
        assert_eq!(plan.restore_color_prevalence, Some(true));
        assert_eq!(plan.restore_tools3000_theme.as_deref(), Some("system"));

        // 场景 2：用户手动把 Apps 改回深色，则仅还原未动过的 System 与 ColorPrevalence，绝不覆写用户改动
        let cur_user_edited = SystemThemeProbe {
            system_light: Some(true),
            apps_light: Some(false),
            color_prevalence: Some(false),
        };
        let plan2 = compute_theme_restore_plan(&snap, &cur_user_edited, Some("dark"));
        assert_eq!(plan2.restore_system_light, Some(false));
        assert_eq!(plan2.restore_apps_light, None);
        assert_eq!(plan2.restore_color_prevalence, Some(true));
        assert_eq!(plan2.restore_tools3000_theme, None);
    }

    #[test]
    fn dry_run_env_guard_and_cross_midnight_schedule() {
        assert!(is_auto_theme_dry_run_enabled_with(|k| {
            (k == ENV_AUTO_THEME_DRY_RUN).then(|| "1".to_string())
        }));
        assert!(!is_auto_theme_dry_run_enabled_with(|_| None));

        // 跨午夜时段：light=20:00 (1200), dark=06:00 (360) -> [06:00, 20:00) 为深色
        assert!(evaluate_desired_dark_for_minutes(12 * 60, 20 * 60, 6 * 60));
        assert!(!evaluate_desired_dark_for_minutes(23 * 60, 20 * 60, 6 * 60));
        assert!(!evaluate_desired_dark_for_minutes(2 * 60, 20 * 60, 6 * 60));
    }
}
