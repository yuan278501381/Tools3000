// ─────────────────────────────────────────────────────────────────────────────
// AutoThemeScheduler.cpp — 自动深浅色主题调度引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/AutoThemeScheduler.h"

#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <windows.h>
#include <shellapi.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <limits>
#include <string>
#include <utility>

namespace tools3000::core {

namespace {

constexpr wchar_t kPersonalizeSubKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";
constexpr wchar_t kSystemUsesLightThemeValue[] = L"SystemUsesLightTheme";
constexpr wchar_t kAppsUseLightThemeValue[] = L"AppsUseLightTheme";
constexpr UINT kBroadcastTimeoutMs = 500u;

// 配置路径常量（单一事实源，统一归属 /general/autoTheme/*）
constexpr const char* kCfgEnabled = "/general/autoTheme/enabled";
constexpr const char* kCfgMode = "/general/autoTheme/mode";
constexpr const char* kCfgLightTime = "/general/autoTheme/lightTime";
constexpr const char* kCfgDarkTime = "/general/autoTheme/darkTime";
constexpr const char* kCfgCityId = "/general/autoTheme/cityId";
constexpr const char* kCfgLatitude = "/general/autoTheme/latitude";
constexpr const char* kCfgLongitude = "/general/autoTheme/longitude";
constexpr const char* kCfgSunriseOffsetMin = "/general/autoTheme/sunriseOffsetMin";
constexpr const char* kCfgSunsetOffsetMin = "/general/autoTheme/sunsetOffsetMin";
constexpr const char* kCfgScope = "/general/autoTheme/scope";
constexpr const char* kCfgDeferInFullscreen = "/general/autoTheme/deferInFullscreen";

constexpr const char* kDefaultMode = "schedule";
constexpr const char* kDefaultLightTime = "07:00";
constexpr const char* kDefaultDarkTime = "19:00";
constexpr const char* kDefaultCityId = "beijing";
constexpr double kDefaultLatitude = 39.9042;
constexpr double kDefaultLongitude = 116.4074;
constexpr int kDefaultSunOffsetMin = 0;
constexpr const char* kDefaultScope = "system_and_apps";
constexpr int kDefaultLightMinute = 7 * 60;
constexpr int kDefaultDarkMinute = 19 * 60;

constexpr double kPi = 3.14159265358979323846;
constexpr double kDegToRad = kPi / 180.0;
constexpr double kRadToDeg = 180.0 / kPi;
constexpr double kOfficialSolarZenithDeg = 90.833;  // 标准大气折射 34' + 太阳视半径 16'

std::string toLowerAscii(std::string_view input) {
    std::string out;
    out.reserve(input.size());
    for (unsigned char ch : input) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

std::string trimAscii(std::string_view input) {
    size_t begin = 0;
    size_t end = input.size();
    while (begin < end && std::isspace(static_cast<unsigned char>(input[begin]))) {
        ++begin;
    }
    while (end > begin && std::isspace(static_cast<unsigned char>(input[end - 1]))) {
        --end;
    }
    return std::string(input.substr(begin, end - begin));
}

bool isValidGregorianDate(int year, int month, int day) noexcept {
    if (year < 1900 || year > 2200 || month < 1 || month > 12 || day < 1) {
        return false;
    }
    static constexpr std::array<int, 12> kDaysInMonth = {
        31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31
    };
    int maxDay = kDaysInMonth[static_cast<size_t>(month - 1)];
    if (month == 2) {
        const bool isLeap = ((year % 4 == 0) && (year % 100 != 0)) || (year % 400 == 0);
        if (isLeap) {
            maxDay = 29;
        }
    }
    return day <= maxDay;
}

double normalizeDegrees360(double deg) noexcept {
    double r = std::fmod(deg, 360.0);
    if (r < 0.0) {
        r += 360.0;
    }
    return r;
}

/// 格里高利历转 UTC 00:00 儒略日（Meeus 公式）
double gregorianToJulianDayUtc0(int year, int month, int day) noexcept {
    int y = year;
    int m = month;
    if (m <= 2) {
        y -= 1;
        m += 12;
    }
    const int a = y / 100;
    const int b = 2 - a + (a / 4);
    return std::floor(365.25 * static_cast<double>(y + 4716))
        + std::floor(30.6001 * static_cast<double>(m + 1))
        + static_cast<double>(day + b) - 1524.5;
}

struct SolarEphemeris {
    double declinationRad = 0.0;
    double equationOfTimeMin = 0.0;
};

/// 计算指定儒略日处的太阳赤纬（弧度）与均时差（分钟）— NOAA Solar Calculations
SolarEphemeris computeSolarEphemeris(double julianDay) noexcept {
    const double t = (julianDay - 2451545.0) / 36525.0;

    // 太阳几何平黄经 (度)
    const double geomMeanLongDeg =
        normalizeDegrees360(280.46646 + t * (36000.76983 + 0.0003032 * t));
    // 太阳几何平近点角 (度)
    const double geomMeanAnomDeg =
        357.52911 + t * (35999.05029 - 0.0001537 * t);
    const double geomMeanAnomRad = geomMeanAnomDeg * kDegToRad;
    // 地球轨道偏心率
    const double eccent = 0.016708634 - t * (0.000042037 + 0.0000001267 * t);

    // 太阳中心差 (度)
    const double sunEqOfCtr =
        std::sin(geomMeanAnomRad) * (1.914602 - t * (0.004817 + 0.000014 * t))
        + std::sin(2.0 * geomMeanAnomRad) * (0.019993 - 0.000101 * t)
        + std::sin(3.0 * geomMeanAnomRad) * 0.000289;

    const double sunTrueLongDeg = geomMeanLongDeg + sunEqOfCtr;
    const double omegaRad = (125.04 - 1934.136 * t) * kDegToRad;
    const double sunAppLongDeg = sunTrueLongDeg - 0.00569 - 0.00478 * std::sin(omegaRad);

    // 平黄赤交角与修正黄赤交角 (度)
    const double meanObliqDeg =
        23.0 + (26.0 + (21.448 - t * (46.815 + t * (0.00059 - t * 0.001813))) / 60.0) / 60.0;
    const double obliqCorrDeg = meanObliqDeg + 0.00256 * std::cos(omegaRad);
    const double obliqCorrRad = obliqCorrDeg * kDegToRad;

    // 太阳赤纬 (弧度)
    const double sinDecl = std::clamp(
        std::sin(obliqCorrRad) * std::sin(sunAppLongDeg * kDegToRad), -1.0, 1.0);
    const double declRad = std::asin(sinDecl);

    // 均时差 (分钟)
    const double tanHalfObliq = std::tan(obliqCorrRad / 2.0);
    const double varY = tanHalfObliq * tanHalfObliq;
    const double geomMeanLongRad = geomMeanLongDeg * kDegToRad;

    const double eqOfTimeRad =
        varY * std::sin(2.0 * geomMeanLongRad)
        - 2.0 * eccent * std::sin(geomMeanAnomRad)
        + 4.0 * eccent * varY * std::sin(geomMeanAnomRad) * std::cos(2.0 * geomMeanLongRad)
        - 0.5 * varY * varY * std::sin(4.0 * geomMeanLongRad)
        - 1.25 * eccent * eccent * std::sin(2.0 * geomMeanAnomRad);

    return SolarEphemeris{declRad, 4.0 * eqOfTimeRad * kRadToDeg};
}

struct HourAngleEvaluation {
    PolarState polarState = PolarState::Normal;
    double hourAngleDeg = 0.0;
};

/// 零除零风险求取日出/日落时角（自动识别极昼与极夜）
HourAngleEvaluation evaluateSolarHourAngle(double latRad, double declRad) noexcept {
    const double cosZenith = std::cos(kOfficialSolarZenithDeg * kDegToRad);
    const double sinLatSinDecl = std::sin(latRad) * std::sin(declRad);
    const double cosLatCosDecl = std::cos(latRad) * std::cos(declRad);

    if (std::fabs(cosLatCosDecl) <= 1e-12) {
        // 南北极点处太阳全天高度角恒等于 ±decl，直接与地平折射角比较
        return HourAngleEvaluation{
            sinLatSinDecl > cosZenith ? PolarState::PolarDay : PolarState::PolarNight,
            0.0
        };
    }

    const double cosHa = (cosZenith - sinLatSinDecl) / cosLatCosDecl;
    if (cosHa < -1.0) {
        return HourAngleEvaluation{PolarState::PolarDay, 0.0};
    }
    if (cosHa > 1.0) {
        return HourAngleEvaluation{PolarState::PolarNight, 0.0};
    }
    return HourAngleEvaluation{
        PolarState::Normal,
        std::acos(std::clamp(cosHa, -1.0, 1.0)) * kRadToDeg
    };
}

std::optional<bool> readPersonalizeDwordAsLight(const wchar_t* valueName) noexcept {
    DWORD data = 0;
    DWORD dataSize = sizeof(data);
    const LONG res = ::RegGetValueW(
        HKEY_CURRENT_USER,
        kPersonalizeSubKey,
        valueName,
        RRF_RT_REG_DWORD,
        nullptr,
        &data,
        &dataSize);
    if (res != ERROR_SUCCESS) {
        return std::nullopt;
    }
    return (data != 0u);
}

bool writePersonalizeRegistryAndBroadcast(std::optional<bool> setSystemLight,
                                          std::optional<bool> setAppsLight,
                                          bool broadcast) noexcept {
    if (!setSystemLight.has_value() && !setAppsLight.has_value()) {
        return true;
    }

    HKEY hKey = nullptr;
    const LONG openRes = ::RegCreateKeyExW(
        HKEY_CURRENT_USER,
        kPersonalizeSubKey,
        0,
        nullptr,
        REG_OPTION_NON_VOLATILE,
        KEY_SET_VALUE,
        nullptr,
        &hKey,
        nullptr);
    if (openRes != ERROR_SUCCESS || !hKey) {
        LOG_ERROR_L(
            "自动深浅色切换打开系统主题注册表失败: error={}",
            "AutoThemeScheduler failed to open Personalize registry key: error={}",
            static_cast<unsigned long>(openRes));
        return false;
    }

    bool ok = true;
    if (setSystemLight.has_value()) {
        const DWORD dwordVal = *setSystemLight ? 1u : 0u;
        const LONG r = ::RegSetValueExW(
            hKey,
            kSystemUsesLightThemeValue,
            0,
            REG_DWORD,
            reinterpret_cast<const BYTE*>(&dwordVal),
            sizeof(dwordVal));
        if (r != ERROR_SUCCESS) {
            LOG_ERROR_L(
                "自动深浅色切换写入 SystemUsesLightTheme 失败: error={}",
                "AutoThemeScheduler failed to write SystemUsesLightTheme: error={}",
                static_cast<unsigned long>(r));
            ok = false;
        }
    }
    if (setAppsLight.has_value()) {
        const DWORD dwordVal = *setAppsLight ? 1u : 0u;
        const LONG r = ::RegSetValueExW(
            hKey,
            kAppsUseLightThemeValue,
            0,
            REG_DWORD,
            reinterpret_cast<const BYTE*>(&dwordVal),
            sizeof(dwordVal));
        if (r != ERROR_SUCCESS) {
            LOG_ERROR_L(
                "自动深浅色切换写入 AppsUseLightTheme 失败: error={}",
                "AutoThemeScheduler failed to write AppsUseLightTheme: error={}",
                static_cast<unsigned long>(r));
            ok = false;
        }
    }
    ::RegCloseKey(hKey);

    if (ok && broadcast) {
        // 严格采用 SMTO_ABORTIFHUNG 非阻塞广播（500ms 上限），严禁使用阻塞 SendMessage
        DWORD_PTR broadcastResult = 0;
        ::SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            reinterpret_cast<LPARAM>(L"ImmersiveColorSet"),
            SMTO_ABORTIFHUNG | SMTO_NORMAL,
            kBroadcastTimeoutMs,
            &broadcastResult);
    }
    return ok;
}

AutoThemeLocalDateTime queryOsLocalDateTime() noexcept {
    SYSTEMTIME localSt{};
    SYSTEMTIME utcSt{};
    ::GetLocalTime(&localSt);
    ::GetSystemTime(&utcSt);

    FILETIME localFt{};
    FILETIME utcFt{};
    int tzOffsetMin = 0;
    if (::SystemTimeToFileTime(&localSt, &localFt) &&
        ::SystemTimeToFileTime(&utcSt, &utcFt)) {
        ULARGE_INTEGER locUli{};
        locUli.LowPart = localFt.dwLowDateTime;
        locUli.HighPart = localFt.dwHighDateTime;
        ULARGE_INTEGER utcUli{};
        utcUli.LowPart = utcFt.dwLowDateTime;
        utcUli.HighPart = utcFt.dwHighDateTime;
        const int64_t diff100Ns =
            static_cast<int64_t>(locUli.QuadPart) - static_cast<int64_t>(utcUli.QuadPart);
        // 60 秒 = 600,000,000 * 100ns，四舍五入至最近分钟（精确包含 DST 与半小时时区）
        constexpr int64_t kTicksPerMinute = 600'000'000LL;
        const int64_t roundedMin = (diff100Ns >= 0)
            ? ((diff100Ns + (kTicksPerMinute / 2)) / kTicksPerMinute)
            : ((diff100Ns - (kTicksPerMinute / 2)) / kTicksPerMinute);
        tzOffsetMin = static_cast<int>(std::clamp<int64_t>(roundedMin, -720, 840));
    }

    AutoThemeLocalDateTime out{};
    out.year = static_cast<int>(localSt.wYear);
    out.month = static_cast<int>(localSt.wMonth);
    out.day = static_cast<int>(localSt.wDay);
    out.hour = static_cast<int>(localSt.wHour);
    out.minute = static_cast<int>(localSt.wMinute);
    out.tzOffsetMinutes = tzOffsetMin;
    return out;
}

bool queryD3dExclusiveFullscreen() noexcept {
    QUERY_USER_NOTIFICATION_STATE quns = QUNS_NOT_PRESENT;
    if (SUCCEEDED(::SHQueryUserNotificationState(&quns))) {
        return quns == QUNS_RUNNING_D3D_FULL_SCREEN;
    }
    return false;
}

void notifyTools3000AppearanceSync(const std::string& effectiveTheme) {
    auto& cfg = ConfigManager::instance();
    WinUtils::applyNativeMenuTheme(effectiveTheme);
    EventBus::instance().publish(ThemeChangedEvent{
        effectiveTheme,
        cfg.get<std::string>("/general/accentColor", "blue"),
        cfg.get<std::string>("/general/trayIconTheme", "system")
    });
    MessageBridge::instance().broadcastAppearanceChanged(true);
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 纯函数实现
// ─────────────────────────────────────────────────────────────────────────────

std::optional<int> parseAutoThemeHhMm(std::string_view text) noexcept {
    const std::string trimmed = trimAscii(text);
    const size_t colon = trimmed.find(':');
    if (colon == std::string::npos || colon == 0 || colon + 1 >= trimmed.size()) {
        return std::nullopt;
    }
    if (trimmed.find(':', colon + 1) != std::string::npos) {
        return std::nullopt;
    }
    const std::string_view hPart(trimmed.data(), colon);
    const std::string_view mPart(trimmed.data() + colon + 1, trimmed.size() - colon - 1);
    if (hPart.size() > 2 || mPart.size() != 2) {
        return std::nullopt;
    }
    for (char ch : hPart) {
        if (ch < '0' || ch > '9') return std::nullopt;
    }
    for (char ch : mPart) {
        if (ch < '0' || ch > '9') return std::nullopt;
    }
    int hour = 0;
    for (char ch : hPart) {
        hour = hour * 10 + (ch - '0');
    }
    const int minute = (mPart[0] - '0') * 10 + (mPart[1] - '0');
    if (hour < 0 || hour > 23 || minute < 0 || minute > 59) {
        return std::nullopt;
    }
    return hour * 60 + minute;
}

int wrapMinuteOfDay(int minuteOfDay) noexcept {
    int m = minuteOfDay % 1440;
    if (m < 0) {
        m += 1440;
    }
    return m;
}

std::string formatAutoThemeHhMm(int minuteOfDay) {
    const int norm = wrapMinuteOfDay(minuteOfDay);
    const int hour = norm / 60;
    const int minute = norm % 60;
    char buf[8]{};
    std::snprintf(buf, sizeof(buf), "%02d:%02d", hour, minute);
    return std::string(buf);
}

std::optional<AutoThemeMode> parseAutoThemeMode(std::string_view text) noexcept {
    const std::string lower = toLowerAscii(trimAscii(text));
    if (lower == "schedule") return AutoThemeMode::Schedule;
    if (lower == "sun") return AutoThemeMode::Sun;
    return std::nullopt;
}

const char* autoThemeModeToString(AutoThemeMode mode) noexcept {
    switch (mode) {
        case AutoThemeMode::Sun:
            return "sun";
        case AutoThemeMode::Schedule:
        default:
            return "schedule";
    }
}

std::optional<AutoThemeScope> parseAutoThemeScope(std::string_view text) noexcept {
    const std::string lower = toLowerAscii(trimAscii(text));
    if (lower == "system_and_apps") return AutoThemeScope::SystemAndApps;
    if (lower == "apps_only") return AutoThemeScope::AppsOnly;
    if (lower == "tools3000_only") return AutoThemeScope::Tools3000Only;
    return std::nullopt;
}

const char* autoThemeScopeToString(AutoThemeScope scope) noexcept {
    switch (scope) {
        case AutoThemeScope::AppsOnly:
            return "apps_only";
        case AutoThemeScope::Tools3000Only:
            return "tools3000_only";
        case AutoThemeScope::SystemAndApps:
        default:
            return "system_and_apps";
    }
}

const char* polarStateToString(PolarState state) noexcept {
    switch (state) {
        case PolarState::PolarDay:
            return "polar_day";
        case PolarState::PolarNight:
            return "polar_night";
        case PolarState::Normal:
        default:
            return "normal";
    }
}

const std::vector<AutoThemeCityPreset>& builtinAutoThemeCityPresets() {
    static const std::vector<AutoThemeCityPreset> kPresets = {
        {"beijing",       "北京",   "Beijing",       39.9042,  116.4074},
        {"shanghai",      "上海",   "Shanghai",      31.2304,  121.4737},
        {"guangzhou",     "广州",   "Guangzhou",     23.1291,  113.2644},
        {"shenzhen",      "深圳",   "Shenzhen",      22.5431,  114.0579},
        {"chengdu",       "成都",   "Chengdu",       30.5728,  104.0668},
        {"hangzhou",      "杭州",   "Hangzhou",      30.2741,  120.1551},
        {"hong_kong",     "香港",   "Hong Kong",     22.3193,  114.1694},
        {"taipei",        "台北",   "Taipei",        25.0330,  121.5654},
        {"tokyo",         "东京",   "Tokyo",         35.6762,  139.6503},
        {"seoul",         "首尔",   "Seoul",         37.5665,  126.9780},
        {"singapore",     "新加坡", "Singapore",      1.3521,  103.8198},
        {"london",        "伦敦",   "London",        51.5074,   -0.1278},
        {"berlin",        "柏林",   "Berlin",        52.5200,   13.4050},
        {"new_york",      "纽约",   "New York",      40.7128,  -74.0060},
        {"san_francisco", "旧金山", "San Francisco", 37.7749, -122.4194},
        {"sydney",        "悉尼",   "Sydney",       -33.8688,  151.2093},
    };
    return kPresets;
}

const AutoThemeCityPreset* findAutoThemeCityPreset(std::string_view cityId) noexcept {
    const std::string lower = toLowerAscii(trimAscii(cityId));
    if (lower.empty() || lower == "custom") {
        return nullptr;
    }
    for (const auto& city : builtinAutoThemeCityPresets()) {
        if (lower == city.id) {
            return &city;
        }
    }
    return nullptr;
}

SunTimesResult computeLocalSunTimes(int year,
                                    int month,
                                    int day,
                                    double latDeg,
                                    double lonDeg,
                                    int tzOffsetMinutes) noexcept {
    SunTimesResult res{};
    if (!isValidGregorianDate(year, month, day) ||
        !std::isfinite(latDeg) || !std::isfinite(lonDeg) ||
        latDeg < -90.0 || latDeg > 90.0 ||
        lonDeg < -180.0 || lonDeg > 180.0 ||
        tzOffsetMinutes < -720 || tzOffsetMinutes > 840) {
        return res;
    }

    const double jdUtc0 = gregorianToJulianDayUtc0(year, month, day);
    const double jdLocalNoon = jdUtc0 + 0.5 - (static_cast<double>(tzOffsetMinutes) / 1440.0);
    const double latRad = latDeg * kDegToRad;

    const SolarEphemeris noonEphem = computeSolarEphemeris(jdLocalNoon);
    const double solarNoonMin =
        720.0 - 4.0 * lonDeg - noonEphem.equationOfTimeMin + static_cast<double>(tzOffsetMinutes);
    const HourAngleEvaluation noonHa = evaluateSolarHourAngle(latRad, noonEphem.declinationRad);

    res.valid = true;
    res.solarNoonMinute = solarNoonMin;
    res.polarState = noonHa.polarState;

    if (noonHa.polarState != PolarState::Normal) {
        res.polarDayOrNight = true;
        return res;
    }

    double riseMin = solarNoonMin - 4.0 * noonHa.hourAngleDeg;
    double setMin = solarNoonMin + 4.0 * noonHa.hourAngleDeg;

    // 二次精化：分别在初算日出、日落时刻重估太阳赤纬与均时差（精度提升至 <10 秒）
    const double jdRise = jdUtc0 + (riseMin - static_cast<double>(tzOffsetMinutes)) / 1440.0;
    const SolarEphemeris riseEphem = computeSolarEphemeris(jdRise);
    const HourAngleEvaluation riseHa = evaluateSolarHourAngle(latRad, riseEphem.declinationRad);
    if (riseHa.polarState == PolarState::Normal) {
        const double riseNoon =
            720.0 - 4.0 * lonDeg - riseEphem.equationOfTimeMin + static_cast<double>(tzOffsetMinutes);
        riseMin = riseNoon - 4.0 * riseHa.hourAngleDeg;
    } else {
        res.polarState = riseHa.polarState;
        res.polarDayOrNight = true;
        return res;
    }

    const double jdSet = jdUtc0 + (setMin - static_cast<double>(tzOffsetMinutes)) / 1440.0;
    const SolarEphemeris setEphem = computeSolarEphemeris(jdSet);
    const HourAngleEvaluation setHa = evaluateSolarHourAngle(latRad, setEphem.declinationRad);
    if (setHa.polarState == PolarState::Normal) {
        const double setNoon =
            720.0 - 4.0 * lonDeg - setEphem.equationOfTimeMin + static_cast<double>(tzOffsetMinutes);
        setMin = setNoon + 4.0 * setHa.hourAngleDeg;
    } else {
        res.polarState = setHa.polarState;
        res.polarDayOrNight = true;
        return res;
    }

    if (!std::isfinite(riseMin) || !std::isfinite(setMin)) {
        res.valid = false;
        return res;
    }

    res.polarDayOrNight = false;
    res.polarState = PolarState::Normal;
    res.sunriseMinute = wrapMinuteOfDay(static_cast<int>(std::llround(riseMin)));
    res.sunsetMinute = wrapMinuteOfDay(static_cast<int>(std::llround(setMin)));
    return res;
}

bool evaluateDesiredDarkForMinutes(int nowMinuteOfDay,
                                   int lightMinuteOfDay,
                                   int darkMinuteOfDay) noexcept {
    const int nowMin = wrapMinuteOfDay(nowMinuteOfDay);
    const int lightMin = wrapMinuteOfDay(lightMinuteOfDay);
    const int darkMin = wrapMinuteOfDay(darkMinuteOfDay);

    if (lightMin == darkMin) {
        return false;
    }
    if (lightMin < darkMin) {
        // 常规昼夜：[lightMin, darkMin) 浅色，其余深色
        return !(nowMin >= lightMin && nowMin < darkMin);
    }
    // 跨午夜时段（如 light=20:00, dark=06:00）：[darkMin, lightMin) 深色，其余浅色
    return (nowMin >= darkMin && nowMin < lightMin);
}

AutoThemeScheduleEvaluation evaluateAutoThemeSchedule(
    const AutoThemeConfig& config,
    const AutoThemeLocalDateTime& localNow) {
    AutoThemeScheduleEvaluation eval{};
    const int nowMin = wrapMinuteOfDay(localNow.hour * 60 + localNow.minute);
    const int fallbackLightMin =
        parseAutoThemeHhMm(config.lightTime).value_or(kDefaultLightMinute);
    const int fallbackDarkMin =
        parseAutoThemeHhMm(config.darkTime).value_or(kDefaultDarkMinute);

    // 无论当前是否处于 sun 模式，都提前计算今日天文日出/日落，便于 UI 预览与切换零闪烁
    const SunTimesResult sun = computeLocalSunTimes(
        localNow.year,
        localNow.month,
        localNow.day,
        config.latitude,
        config.longitude,
        localNow.tzOffsetMinutes);

    if (sun.valid && !sun.polarDayOrNight) {
        eval.todaySunrise = formatAutoThemeHhMm(sun.sunriseMinute);
        eval.todaySunset = formatAutoThemeHhMm(sun.sunsetMinute);
    }
    eval.polarDayOrNight = sun.valid && sun.polarDayOrNight;
    eval.polarState = sun.valid ? sun.polarState : PolarState::Normal;

    if (config.mode == AutoThemeMode::Sun && sun.valid && !sun.polarDayOrNight) {
        const int riseOffset = std::clamp(
            config.sunriseOffsetMin,
            AutoThemeScheduler::kMinSunOffsetMinutes,
            AutoThemeScheduler::kMaxSunOffsetMinutes);
        const int setOffset = std::clamp(
            config.sunsetOffsetMin,
            AutoThemeScheduler::kMinSunOffsetMinutes,
            AutoThemeScheduler::kMaxSunOffsetMinutes);
        eval.effectiveLightMinute = wrapMinuteOfDay(sun.sunriseMinute + riseOffset);
        eval.effectiveDarkMinute = wrapMinuteOfDay(sun.sunsetMinute + setOffset);
    } else {
        // 固定时段模式，或极昼/极夜/非法坐标安全回退至 lightTime / darkTime
        eval.effectiveLightMinute = fallbackLightMin;
        eval.effectiveDarkMinute = fallbackDarkMin;
    }

    eval.effectiveLightTime = formatAutoThemeHhMm(eval.effectiveLightMinute);
    eval.effectiveDarkTime = formatAutoThemeHhMm(eval.effectiveDarkMinute);
    eval.effectiveDesiredDark = evaluateDesiredDarkForMinutes(
        nowMin, eval.effectiveLightMinute, eval.effectiveDarkMinute);
    return eval;
}

bool shouldDeferAutoThemeSwitch(bool deferInFullscreen,
                                bool forceApply,
                                bool isRecordingActive,
                                FullscreenScene foregroundScene,
                                FullscreenPolicyMode fullscreenPolicyMode,
                                bool isD3dExclusiveFullscreen) noexcept {
    if (forceApply || !deferInFullscreen) {
        return false;
    }
    if (isRecordingActive || isD3dExclusiveFullscreen) {
        return true;
    }
    if (fullscreenPolicyMode == FullscreenPolicyMode::StrictAll) {
        return foregroundScene != FullscreenScene::None;
    }
    return foregroundScene == FullscreenScene::Game ||
           foregroundScene == FullscreenScene::MediaOrBrowser ||
           foregroundScene == FullscreenScene::Presentation;
}

bool isAutoThemeDryRunEnvEnabled() {
    wchar_t buf[32]{};
    const DWORD len = ::GetEnvironmentVariableW(
        L"TOOLS3000_AUTO_THEME_DRY_RUN",
        buf,
        static_cast<DWORD>(std::size(buf)));
    if (len == 0 || len >= std::size(buf)) {
        return false;
    }
    const std::string val = toLowerAscii(trimAscii(WinUtils::wstringToUtf8(std::wstring(buf, len))));
    return val == "1" || val == "true" || val == "yes" || val == "on";
}

// ─────────────────────────────────────────────────────────────────────────────
// AutoThemeScheduler 控制器实现
// ─────────────────────────────────────────────────────────────────────────────

AutoThemeScheduler::AutoThemeScheduler() = default;

AutoThemeScheduler::~AutoThemeScheduler() {
    shutdown();
}

AutoThemeScheduler& AutoThemeScheduler::instance() {
    static AutoThemeScheduler inst;
    return inst;
}

void AutoThemeScheduler::initialize() {
    const AutoThemeConfig cfg = loadConfig();
    uint64_t existingSubId = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_enabledAtomicCache = cfg.enabled;
        m_lastHeartbeatMs = 0;
        if (m_initialized) {
            existingSubId = m_recordingSubId;
        }
    }
    if (existingSubId == 0) {
        const SubscriptionId subId = EventBus::instance().subscribe<RecordingStateChangedEvent>(
            [this](const RecordingStateChangedEvent& ev) {
                // state: 0=Idle, 1=Recording, 2=Paused
                this->setRecordingActive(ev.state == 1 || ev.state == 2);
            });
        std::lock_guard<std::mutex> lock(m_mutex);
        m_recordingSubId = static_cast<uint64_t>(subId);
        m_initialized = true;
    }

    if (cfg.enabled) {
        LOG_INFO_L(
            "自动深浅色调度器启动校准: mode={}, scope={}",
            "AutoThemeScheduler startup calibration: mode={}, scope={}",
            autoThemeModeToString(cfg.mode),
            autoThemeScopeToString(cfg.scope));
        (void)evaluateAndApply(/*forceApply=*/false, /*dryRun=*/false);
    }
}

void AutoThemeScheduler::shutdown() {
    uint64_t subIdToUnsub = 0;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        subIdToUnsub = m_recordingSubId;
        m_recordingSubId = 0;
        m_initialized = false;
        m_enabledAtomicCache = false;
        m_deferredByFullscreen = false;
        m_recordingActive = false;
        m_lastHeartbeatMs = 0;
    }
    if (subIdToUnsub != 0) {
        EventBus::instance().unsubscribeAndWait(static_cast<SubscriptionId>(subIdToUnsub));
    }
}

void AutoThemeScheduler::setRecordingActive(bool active) noexcept {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_recordingActive = active;
}

AutoThemeLocalDateTime AutoThemeScheduler::currentLocalDateTime() const {
    std::function<AutoThemeLocalDateTime()> clockFn;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        clockFn = m_clockOverrideForTesting;
    }
    if (clockFn) {
        return clockFn();
    }
    return queryOsLocalDateTime();
}

uint64_t AutoThemeScheduler::currentMonotonicMs() const noexcept {
    std::function<uint64_t()> monoFn;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        monoFn = m_monotonicMsOverrideForTesting;
    }
    if (monoFn) {
        return monoFn();
    }
    return static_cast<uint64_t>(::GetTickCount64());
}

AutoThemeConfig AutoThemeScheduler::loadConfig() const {
    auto& cfg = ConfigManager::instance();
    AutoThemeConfig out{};
    out.enabled = cfg.get<bool>(kCfgEnabled, false);
    out.mode = parseAutoThemeMode(cfg.get<std::string>(kCfgMode, kDefaultMode))
                   .value_or(AutoThemeMode::Schedule);

    const std::string rawLight = cfg.get<std::string>(kCfgLightTime, kDefaultLightTime);
    out.lightTime = parseAutoThemeHhMm(rawLight).has_value()
        ? formatAutoThemeHhMm(*parseAutoThemeHhMm(rawLight))
        : std::string(kDefaultLightTime);

    const std::string rawDark = cfg.get<std::string>(kCfgDarkTime, kDefaultDarkTime);
    out.darkTime = parseAutoThemeHhMm(rawDark).has_value()
        ? formatAutoThemeHhMm(*parseAutoThemeHhMm(rawDark))
        : std::string(kDefaultDarkTime);

    const std::string rawCity = toLowerAscii(trimAscii(cfg.get<std::string>(kCfgCityId, kDefaultCityId)));
    const double rawLat = cfg.get<double>(kCfgLatitude, kDefaultLatitude);
    const double rawLon = cfg.get<double>(kCfgLongitude, kDefaultLongitude);
    if (const auto* preset = findAutoThemeCityPreset(rawCity)) {
        out.cityId = preset->id;
        out.latitude = preset->latitude;
        out.longitude = preset->longitude;
    } else if (rawCity == "custom") {
        out.cityId = "custom";
        out.latitude = (std::isfinite(rawLat) && rawLat >= -90.0 && rawLat <= 90.0)
            ? rawLat : kDefaultLatitude;
        out.longitude = (std::isfinite(rawLon) && rawLon >= -180.0 && rawLon <= 180.0)
            ? rawLon : kDefaultLongitude;
    } else {
        out.cityId = kDefaultCityId;
        out.latitude = kDefaultLatitude;
        out.longitude = kDefaultLongitude;
    }

    out.sunriseOffsetMin = std::clamp(
        cfg.get<int>(kCfgSunriseOffsetMin, kDefaultSunOffsetMin),
        kMinSunOffsetMinutes,
        kMaxSunOffsetMinutes);
    out.sunsetOffsetMin = std::clamp(
        cfg.get<int>(kCfgSunsetOffsetMin, kDefaultSunOffsetMin),
        kMinSunOffsetMinutes,
        kMaxSunOffsetMinutes);
    out.scope = parseAutoThemeScope(cfg.get<std::string>(kCfgScope, kDefaultScope))
                    .value_or(AutoThemeScope::SystemAndApps);
    out.deferInFullscreen = cfg.get<bool>(kCfgDeferInFullscreen, true);
    return out;
}

void AutoThemeScheduler::onHeartbeatTick() {
    const uint64_t nowMs = currentMonotonicMs();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        if (!m_enabledAtomicCache) {
            return;
        }
        if (m_lastHeartbeatMs != 0 &&
            nowMs >= m_lastHeartbeatMs &&
            (nowMs - m_lastHeartbeatMs) < kHeartbeatIntervalMs) {
            return;
        }
        m_lastHeartbeatMs = nowMs;
    }
    (void)evaluateAndApply(/*forceApply=*/false, /*dryRun=*/false);
}

void AutoThemeScheduler::onPowerResume() {
    const AutoThemeConfig cfg = loadConfig();
    const uint64_t nowMs = currentMonotonicMs();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_enabledAtomicCache = cfg.enabled;
        m_lastHeartbeatMs = nowMs;
    }
    if (!cfg.enabled) {
        return;
    }
    LOG_INFO_L(
        "检测到系统休眠唤醒，立即校准自动深浅色主题状态",
        "System power resume detected; calibrating auto light/dark theme immediately");
    (void)evaluateAndApply(/*forceApply=*/false, /*dryRun=*/false);
}

AutoThemeApplyResult AutoThemeScheduler::evaluateAndApply(bool forceApply, bool dryRun) {
    AutoThemeApplyResult result{};
    result.config = loadConfig();
    const AutoThemeLocalDateTime localNow = currentLocalDateTime();
    result.evaluation = evaluateAutoThemeSchedule(result.config, localNow);

    bool effectiveDryRun = dryRun || isAutoThemeDryRunEnvEnabled();
    std::optional<AutoThemeSystemHooks> hooksCopy;
    bool recordingActiveCopy = false;
    std::function<bool(bool, bool)> fullscreenProbeCopy;

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_enabledAtomicCache = result.config.enabled;
        if (m_dryRunOverrideForTesting.has_value()) {
            effectiveDryRun = dryRun || *m_dryRunOverrideForTesting;
        }
        hooksCopy = m_systemThemeHooksForTesting;
        recordingActiveCopy = m_recordingActive;
        fullscreenProbeCopy = m_fullscreenProbeOverrideForTesting;
        result.lastAppliedDark = m_lastAppliedDark;
    }
    result.dryRun = effectiveDryRun;

    // 关闭态且非强制手动测试：仅计算快照，绝不写入任何系统或应用设置
    if (!result.config.enabled && !forceApply) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_deferredByFullscreen = false;
        result.deferredByFullscreen = false;
        return result;
    }

    // 全屏独占/录屏避让检查（须在释放 m_mutex 后执行 Win32 探测，防死锁）
    bool shouldDefer = false;
    if (!forceApply && result.config.deferInFullscreen) {
        if (fullscreenProbeCopy) {
            shouldDefer = fullscreenProbeCopy(result.config.deferInFullscreen, forceApply);
        } else if (recordingActiveCopy) {
            shouldDefer = true;
        } else {
            const HWND fg = ::GetForegroundWindow();
            const FullscreenScene scene = fg ? WinUtils::classifyWindowScene(fg) : FullscreenScene::None;
            const FullscreenPolicyMode policy = WinUtils::getFullscreenPolicyMode();
            const bool d3dExclusive = queryD3dExclusiveFullscreen();
            shouldDefer = shouldDeferAutoThemeSwitch(
                result.config.deferInFullscreen,
                forceApply,
                recordingActiveCopy,
                scene,
                policy,
                d3dExclusive);
        }
    }

    if (shouldDefer) {
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_deferredByFullscreen = true;
            result.lastAppliedDark = m_lastAppliedDark;
        }
        result.deferredByFullscreen = true;
        result.applied = false;
        result.changed = false;
        LOG_DEBUG_L(
            "全屏独占或录屏进行中，延后自动深浅色切换（退出后下一次心跳自动补切）",
            "Fullscreen exclusive app or screen recording active; deferring auto theme switch");
        return result;
    }

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_deferredByFullscreen = false;
    }
    result.deferredByFullscreen = false;

    const bool desiredDark = result.evaluation.effectiveDesiredDark;
    const bool desiredLight = !desiredDark;

    if (result.config.scope == AutoThemeScope::Tools3000Only) {
        const std::string targetTheme = desiredDark ? "dark" : "light";
        auto& cfg = ConfigManager::instance();
        const std::string curTheme = cfg.get<std::string>("/general/theme", "system");
        const bool needChange = (curTheme != targetTheme);

        if (effectiveDryRun) {
            result.applied = false;
            result.changed = needChange;
            return result;
        }

        if (needChange) {
            (void)cfg.set<std::string>("/general/theme", targetTheme);
            notifyTools3000AppearanceSync(targetTheme);
            LOG_INFO_L(
                "自动深浅色切换已更新 Tools3000 主题: theme={}",
                "AutoThemeScheduler updated Tools3000 theme: theme={}",
                targetTheme);
        } else if (forceApply) {
            notifyTools3000AppearanceSync(targetTheme);
        }

        {
            std::lock_guard<std::mutex> lock(m_mutex);
            m_lastAppliedDark = desiredDark;
            result.lastAppliedDark = m_lastAppliedDark;
        }
        result.applied = true;
        result.changed = needChange;
        return result;
    }

    // Windows 注册表范围（system_and_apps 或 apps_only）：先读取当前值，严格幂等写前去重
    const bool touchSystem = (result.config.scope == AutoThemeScope::SystemAndApps);
    const std::optional<bool> curSystemLight = touchSystem
        ? (hooksCopy && hooksCopy->readSystemLight
               ? hooksCopy->readSystemLight()
               : readPersonalizeDwordAsLight(kSystemUsesLightThemeValue))
        : std::nullopt;
    const std::optional<bool> curAppsLight =
        (hooksCopy && hooksCopy->readAppsLight
             ? hooksCopy->readAppsLight()
             : readPersonalizeDwordAsLight(kAppsUseLightThemeValue));

    std::optional<bool> writeSystemLight;
    std::optional<bool> writeAppsLight;
    if (touchSystem && (!curSystemLight.has_value() || *curSystemLight != desiredLight)) {
        writeSystemLight = desiredLight;
    }
    if (!curAppsLight.has_value() || *curAppsLight != desiredLight) {
        writeAppsLight = desiredLight;
    }
    const bool needRegWrite = writeSystemLight.has_value() || writeAppsLight.has_value();

    if (effectiveDryRun) {
        result.applied = false;
        result.changed = needRegWrite;
        return result;
    }

    bool writeOk = true;
    if (needRegWrite) {
        if (hooksCopy && hooksCopy->writeSystemTheme) {
            writeOk = hooksCopy->writeSystemTheme(writeSystemLight, writeAppsLight, true);
        } else {
            writeOk = writePersonalizeRegistryAndBroadcast(writeSystemLight, writeAppsLight, true);
        }
        if (writeOk) {
            LOG_INFO_L(
                "自动深浅色切换已应用 Windows 主题: dark={}, scope={}",
                "AutoThemeScheduler applied Windows theme: dark={}, scope={}",
                desiredDark,
                autoThemeScopeToString(result.config.scope));
            // 同步通知 Tools3000 自身（不覆盖用户手动锁定的 /general/theme，遵循 system 联动与托盘即时变色）
            const std::string appTheme =
                ConfigManager::instance().get<std::string>("/general/theme", "system");
            notifyTools3000AppearanceSync(appTheme);
        }
    }

    if (writeOk) {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_lastAppliedDark = desiredDark;
        result.lastAppliedDark = m_lastAppliedDark;
    }
    result.applied = writeOk;
    result.changed = writeOk && needRegWrite;
    return result;
}

nlohmann::json AutoThemeScheduler::buildStateJsonFromResult(const AutoThemeApplyResult& res,
                                                            bool includeApplyFlags) const {
    nlohmann::json out = {
        {"success", true},
        {"enabled", res.config.enabled},
        {"mode", autoThemeModeToString(res.config.mode)},
        {"lightTime", res.config.lightTime},
        {"darkTime", res.config.darkTime},
        {"cityId", res.config.cityId},
        {"latitude", res.config.latitude},
        {"longitude", res.config.longitude},
        {"sunriseOffsetMin", res.config.sunriseOffsetMin},
        {"sunsetOffsetMin", res.config.sunsetOffsetMin},
        {"scope", autoThemeScopeToString(res.config.scope)},
        {"deferInFullscreen", res.config.deferInFullscreen},
        {"effectiveDesiredDark", res.evaluation.effectiveDesiredDark},
        {"todaySunrise", res.evaluation.todaySunrise},
        {"todaySunset", res.evaluation.todaySunset},
        {"effectiveLightTime", res.evaluation.effectiveLightTime},
        {"effectiveDarkTime", res.evaluation.effectiveDarkTime},
        {"polarDayOrNight", res.evaluation.polarDayOrNight},
        {"polarState", polarStateToString(res.evaluation.polarState)},
        {"deferredByFullscreen", res.deferredByFullscreen},
        {"lastAppliedDark", res.lastAppliedDark.has_value()
            ? nlohmann::json(*res.lastAppliedDark)
            : nlohmann::json(nullptr)},
    };
    if (includeApplyFlags) {
        out["applied"] = res.applied;
        out["changed"] = res.changed;
        out["dryRun"] = res.dryRun;
    }
    return out;
}

nlohmann::json AutoThemeScheduler::getStateJson() const {
    AutoThemeApplyResult snap{};
    snap.config = loadConfig();
    snap.evaluation = evaluateAutoThemeSchedule(snap.config, currentLocalDateTime());
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        snap.deferredByFullscreen = m_deferredByFullscreen;
        snap.lastAppliedDark = m_lastAppliedDark;
    }
    return buildStateJsonFromResult(snap, /*includeApplyFlags=*/false);
}

nlohmann::json AutoThemeScheduler::updateSettingsFromJson(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid autoTheme settings payload"}};
    }

    AutoThemeConfig next = loadConfig();
    bool dryRun = false;
    bool hasCityUpdate = false;
    bool hasCoordUpdate = false;
    std::string requestedCityId;

    if (params.contains("dryRun")) {
        if (!params["dryRun"].is_boolean()) {
            return {{"success", false}, {"error", "dryRun must be boolean"}};
        }
        dryRun = params["dryRun"].get<bool>();
    }
    if (params.contains("enabled")) {
        if (!params["enabled"].is_boolean()) {
            return {{"success", false}, {"error", "enabled must be boolean"}};
        }
        next.enabled = params["enabled"].get<bool>();
    }
    if (params.contains("mode")) {
        if (!params["mode"].is_string()) {
            return {{"success", false}, {"error", "mode must be string"}};
        }
        const auto parsed = parseAutoThemeMode(params["mode"].get<std::string>());
        if (!parsed.has_value()) {
            return {{"success", false}, {"error", "invalid autoTheme mode"}};
        }
        next.mode = *parsed;
    }
    if (params.contains("lightTime")) {
        if (!params["lightTime"].is_string()) {
            return {{"success", false}, {"error", "lightTime must be HH:MM string"}};
        }
        const auto parsed = parseAutoThemeHhMm(params["lightTime"].get<std::string>());
        if (!parsed.has_value()) {
            return {{"success", false}, {"error", "invalid lightTime format"}};
        }
        next.lightTime = formatAutoThemeHhMm(*parsed);
    }
    if (params.contains("darkTime")) {
        if (!params["darkTime"].is_string()) {
            return {{"success", false}, {"error", "darkTime must be HH:MM string"}};
        }
        const auto parsed = parseAutoThemeHhMm(params["darkTime"].get<std::string>());
        if (!parsed.has_value()) {
            return {{"success", false}, {"error", "invalid darkTime format"}};
        }
        next.darkTime = formatAutoThemeHhMm(*parsed);
    }
    if (params.contains("cityId")) {
        if (!params["cityId"].is_string()) {
            return {{"success", false}, {"error", "cityId must be string"}};
        }
        requestedCityId = toLowerAscii(trimAscii(params["cityId"].get<std::string>()));
        if (requestedCityId != "custom" && findAutoThemeCityPreset(requestedCityId) == nullptr) {
            return {{"success", false}, {"error", "unknown cityId"}};
        }
        hasCityUpdate = true;
    }
    if (params.contains("latitude")) {
        if (!params["latitude"].is_number()) {
            return {{"success", false}, {"error", "latitude must be number"}};
        }
        const double lat = params["latitude"].get<double>();
        if (!std::isfinite(lat) || lat < -90.0 || lat > 90.0) {
            return {{"success", false}, {"error", "latitude out of range [-90, 90]"}};
        }
        next.latitude = lat;
        hasCoordUpdate = true;
    }
    if (params.contains("longitude")) {
        if (!params["longitude"].is_number()) {
            return {{"success", false}, {"error", "longitude must be number"}};
        }
        const double lon = params["longitude"].get<double>();
        if (!std::isfinite(lon) || lon < -180.0 || lon > 180.0) {
            return {{"success", false}, {"error", "longitude out of range [-180, 180]"}};
        }
        next.longitude = lon;
        hasCoordUpdate = true;
    }

    if (hasCityUpdate) {
        if (requestedCityId == "custom") {
            next.cityId = "custom";
        } else if (const auto* preset = findAutoThemeCityPreset(requestedCityId)) {
            next.cityId = preset->id;
            next.latitude = preset->latitude;
            next.longitude = preset->longitude;
        }
    } else if (hasCoordUpdate) {
        next.cityId = "custom";
    }

    if (params.contains("sunriseOffsetMin")) {
        if (!params["sunriseOffsetMin"].is_number_integer()) {
            return {{"success", false}, {"error", "sunriseOffsetMin must be integer"}};
        }
        const int off = params["sunriseOffsetMin"].get<int>();
        if (off < kMinSunOffsetMinutes || off > kMaxSunOffsetMinutes) {
            return {{"success", false}, {"error", "sunriseOffsetMin out of range [-60, 60]"}};
        }
        next.sunriseOffsetMin = off;
    }
    if (params.contains("sunsetOffsetMin")) {
        if (!params["sunsetOffsetMin"].is_number_integer()) {
            return {{"success", false}, {"error", "sunsetOffsetMin must be integer"}};
        }
        const int off = params["sunsetOffsetMin"].get<int>();
        if (off < kMinSunOffsetMinutes || off > kMaxSunOffsetMinutes) {
            return {{"success", false}, {"error", "sunsetOffsetMin out of range [-60, 60]"}};
        }
        next.sunsetOffsetMin = off;
    }
    if (params.contains("scope")) {
        if (!params["scope"].is_string()) {
            return {{"success", false}, {"error", "scope must be string"}};
        }
        const auto parsed = parseAutoThemeScope(params["scope"].get<std::string>());
        if (!parsed.has_value()) {
            return {{"success", false}, {"error", "invalid autoTheme scope"}};
        }
        next.scope = *parsed;
    }
    if (params.contains("deferInFullscreen")) {
        if (!params["deferInFullscreen"].is_boolean()) {
            return {{"success", false}, {"error", "deferInFullscreen must be boolean"}};
        }
        next.deferInFullscreen = params["deferInFullscreen"].get<bool>();
    }

    const nlohmann::json autoThemeObj = {
        {"enabled", next.enabled},
        {"mode", autoThemeModeToString(next.mode)},
        {"lightTime", next.lightTime},
        {"darkTime", next.darkTime},
        {"cityId", next.cityId},
        {"latitude", next.latitude},
        {"longitude", next.longitude},
        {"sunriseOffsetMin", next.sunriseOffsetMin},
        {"sunsetOffsetMin", next.sunsetOffsetMin},
        {"scope", autoThemeScopeToString(next.scope)},
        {"deferInFullscreen", next.deferInFullscreen},
    };
    auto& cfg = ConfigManager::instance();
    const bool saved = cfg.mergePatch(
        {{"general", {{"autoTheme", autoThemeObj}}}},
        "/general/autoTheme");
    if (!saved) {
        return {{"success", false}, {"error", "failed to persist autoTheme settings"}};
    }
    (void)cfg.flush();

    const uint64_t nowMs = currentMonotonicMs();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_enabledAtomicCache = next.enabled;
        m_lastHeartbeatMs = nowMs;
        if (!next.enabled) {
            m_deferredByFullscreen = false;
        }
    }

    if (next.enabled) {
        const auto applyRes = evaluateAndApply(/*forceApply=*/false, dryRun);
        return buildStateJsonFromResult(applyRes, /*includeApplyFlags=*/true);
    }
    return getStateJson();
}

nlohmann::json AutoThemeScheduler::applyNowFromJson(const nlohmann::json& params) {
    bool dryRun = false;
    if (params.is_object() && params.contains("dryRun")) {
        if (!params["dryRun"].is_boolean()) {
            return {{"success", false}, {"error", "dryRun must be boolean"}};
        }
        dryRun = params["dryRun"].get<bool>();
    }
    const auto applyRes = evaluateAndApply(/*forceApply=*/true, dryRun);
    return buildStateJsonFromResult(applyRes, /*includeApplyFlags=*/true);
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试隔离钩子
// ─────────────────────────────────────────────────────────────────────────────

void AutoThemeScheduler::setDryRunOverrideForTesting(std::optional<bool> dryRunOverride) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_dryRunOverrideForTesting = dryRunOverride;
}

void AutoThemeScheduler::setClockOverrideForTesting(std::function<AutoThemeLocalDateTime()> clockFn) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_clockOverrideForTesting = std::move(clockFn);
}

void AutoThemeScheduler::setMonotonicMsOverrideForTesting(std::function<uint64_t()> monotonicMsFn) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_monotonicMsOverrideForTesting = std::move(monotonicMsFn);
}

void AutoThemeScheduler::setFullscreenProbeOverrideForTesting(
    std::function<bool(bool deferInFullscreen, bool forceApply)> probeFn) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_fullscreenProbeOverrideForTesting = std::move(probeFn);
}

void AutoThemeScheduler::setSystemThemeHooksForTesting(std::optional<AutoThemeSystemHooks> hooks) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_systemThemeHooksForTesting = std::move(hooks);
}

void AutoThemeScheduler::resetRuntimeStateForTesting() {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_enabledAtomicCache = false;
    m_deferredByFullscreen = false;
    m_recordingActive = false;
    m_lastHeartbeatMs = 0;
    m_lastAppliedDark.reset();
    m_dryRunOverrideForTesting.reset();
    m_clockOverrideForTesting = nullptr;
    m_monotonicMsOverrideForTesting = nullptr;
    m_fullscreenProbeOverrideForTesting = nullptr;
    m_systemThemeHooksForTesting.reset();
}

}  // namespace tools3000::core
