// ─────────────────────────────────────────────────────────────────────────────
// SeasonalDecorations.cpp — 离线公历/农历查表 (2024–2035) 与文化中立解析实现
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/SeasonalDecorations.h"

#include "core/config/ConfigManager.h"
#include "core/i18n/RegionPreferences.h"
#include "core/i18n/UiI18n.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>

namespace tools3000::core {

namespace {

struct LunarYearAnchors {
    int year;
    int cnyMonth;
    int cnyDay;
    int midAutumnMonth;
    int midAutumnDay;
};

// 2024–2035 农历正月初一（春节）与八月十五（中秋）公历锚点
// 已通过中国农历标准表与系统 ChineseLunisolarCalendar 逐年精确核验
constexpr std::array<LunarYearAnchors, 12> kLunarAnchors = {{
    {2024, 2, 10, 9, 17},
    {2025, 1, 29, 10, 6},
    {2026, 2, 17, 9, 25},
    {2027, 2, 6, 9, 15},
    {2028, 1, 26, 10, 3},
    {2029, 2, 13, 9, 22},
    {2030, 2, 3, 9, 12},
    {2031, 1, 23, 10, 1},
    {2032, 2, 11, 9, 19},
    {2033, 1, 31, 9, 8},
    {2034, 2, 19, 9, 27},
    {2035, 2, 8, 9, 16},
}};

std::string trimAndLowerAscii(std::string_view raw) {
    size_t start = 0;
    size_t end = raw.size();
    while (start < end && std::isspace(static_cast<unsigned char>(raw[start]))) {
        ++start;
    }
    while (end > start && std::isspace(static_cast<unsigned char>(raw[end - 1]))) {
        --end;
    }
    std::string out;
    out.reserve(end - start);
    for (size_t i = start; i < end; ++i) {
        out.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(raw[i]))));
    }
    return out;
}

std::string extractPrimaryLanguageSubtag(std::string_view tag) {
    const std::string lower = trimAndLowerAscii(tag);
    const size_t sep = lower.find_first_of("-_");
    return (sep == std::string::npos) ? lower : lower.substr(0, sep);
}

bool isValidCivilDate(const SeasonalDate& d) noexcept {
    if (d.year < 1970 || d.year > 2100 || d.month < 1 || d.month > 12 || d.day < 1 || d.day > 31) {
        return false;
    }
    static constexpr int kDaysInMonth[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    const bool leap = (d.year % 4 == 0 && d.year % 100 != 0) || (d.year % 400 == 0);
    const int maxDay = (d.month == 2 && leap) ? 29 : kDaysInMonth[d.month - 1];
    return d.day <= maxDay;
}

/// Howard Hinnant 公历日期转历元整数天数（精确支持跨月与闰年差值）
int64_t daysFromCivil(int y, int m, int d) noexcept {
    y -= (m <= 2) ? 1 : 0;
    const int64_t era = (y >= 0 ? y : y - 399) / 400;
    const uint64_t yoe = static_cast<uint64_t>(y - era * 400);
    const uint64_t doy = (153ULL * static_cast<uint64_t>(m + (m > 2 ? -3 : 9)) + 2ULL) / 5ULL +
                         static_cast<uint64_t>(d) - 1ULL;
    const uint64_t doe = yoe * 365ULL + yoe / 4ULL - yoe / 100ULL + doy;
    return era * 146097LL + static_cast<int64_t>(doe) - 719468LL;
}

bool isDisabledModeString(std::string_view raw) noexcept {
    const std::string norm = trimAndLowerAscii(raw);
    return norm == "off" || norm == "false" || norm == "0" || norm == "disabled" || norm == "none";
}

}  // namespace

std::string normalizeSeasonalDecorationsSetting(std::string_view raw) {
    return isDisabledModeString(raw) ? "off" : "auto";
}

std::string normalizeSeasonalMotionModeSetting(std::string_view raw) {
    const std::string norm = trimAndLowerAscii(raw);
    if (norm == "static") return "static";
    if (norm == "gentle_snow") return "gentle_snow";
    return "entrance";
}

std::string normalizeSeasonalPreviewThemeSetting(std::string_view raw) {
    const std::string norm = trimAndLowerAscii(raw);
    if (norm == "christmas") return "christmas";
    if (norm == "winter_snow") return "winter_snow";
    if (norm == "new_year") return "new_year";
    if (norm == "spring_festival") return "spring_festival";
    if (norm == "mid_autumn") return "mid_autumn";
    return "auto";
}

bool isValidSeasonalDecorationsSetting(std::string_view raw) noexcept {
    return raw == "auto" || raw == "off";
}

bool isValidSeasonalMotionModeSetting(std::string_view raw) noexcept {
    return raw == "static" || raw == "entrance" || raw == "gentle_snow";
}

bool isValidSeasonalPreviewThemeSetting(std::string_view raw) noexcept {
    return raw == "auto" || raw == "christmas" || raw == "winter_snow" ||
           raw == "new_year" || raw == "spring_festival" || raw == "mid_autumn";
}

const char* seasonalThemeToString(SeasonalTheme theme) noexcept {
    switch (theme) {
        case SeasonalTheme::Christmas:
            return "christmas";
        case SeasonalTheme::WinterSnow:
            return "winter_snow";
        case SeasonalTheme::NewYear:
            return "new_year";
        case SeasonalTheme::SpringFestival:
            return "spring_festival";
        case SeasonalTheme::MidAutumn:
            return "mid_autumn";
        case SeasonalTheme::None:
        default:
            return "none";
    }
}

SeasonalTheme parseSeasonalTheme(std::string_view raw) noexcept {
    const std::string norm = trimAndLowerAscii(raw);
    if (norm == "christmas") return SeasonalTheme::Christmas;
    if (norm == "winter_snow") return SeasonalTheme::WinterSnow;
    if (norm == "new_year") return SeasonalTheme::NewYear;
    if (norm == "spring_festival") return SeasonalTheme::SpringFestival;
    if (norm == "mid_autumn") return SeasonalTheme::MidAutumn;
    return SeasonalTheme::None;
}

bool isNonChristmasCulture(std::string_view languageTag) noexcept {
    const std::string primary = extractPrimaryLanguageSubtag(languageTag);
    return primary == "ar" || primary == "tr" || primary == "id";
}

bool isEastAsianLunarCulture(
    std::string_view languageTag,
    std::string_view resolvedRegion) noexcept {
    const std::string primary = extractPrimaryLanguageSubtag(languageTag);
    if (primary == "zh" || primary == "ko" || primary == "vi") {
        return true;
    }
    const std::string reg = trimAndLowerAscii(resolvedRegion);
    return reg == "cn" || reg == "tw" || reg == "hk" || reg == "mo" ||
           reg == "sg" || reg == "kr" || reg == "vn";
}

SeasonalTheme resolveSeasonalTheme(const SeasonalResolveInput& input) noexcept {
    // 1. 用户显式关闭时，任何日期和预览均保持彻底静默
    if (isDisabledModeString(input.decorationsMode)) {
        return SeasonalTheme::None;
    }

    // 2. 仅当编译期/测试期允许调试预览且指定具体主题时生效
    if (input.allowDebugPreview) {
        const SeasonalTheme preview = parseSeasonalTheme(input.previewTheme);
        if (preview != SeasonalTheme::None) {
            return preview;
        }
    }

    if (!isValidCivilDate(input.localDate)) {
        return SeasonalTheme::None;
    }

    const int year = input.localDate.year;
    const int month = input.localDate.month;
    const int day = input.localDate.day;

    // 3. 圣诞窗口（公历 12-23 ~ 12-26）：按文化圈分层
    if (month == 12 && day >= 23 && day <= 26) {
        return isNonChristmasCulture(input.languageTag)
                   ? SeasonalTheme::WinterSnow
                   : SeasonalTheme::Christmas;
    }

    // 4. 跨年窗口（公历 12-31 ~ 01-02）：全球通用
    if ((month == 12 && day == 31) || (month == 1 && (day == 1 || day == 2))) {
        return SeasonalTheme::NewYear;
    }

    // 5. 农历窗口（春节：除夕 ~ 正月初七；中秋：八月十四 ~ 八月十六）
    if (isEastAsianLunarCulture(input.languageTag, input.resolvedRegion)) {
        const int64_t curDays = daysFromCivil(year, month, day);
        for (const auto& anchor : kLunarAnchors) {
            if (anchor.year != year) {
                continue;
            }
            const int64_t cnyDays = daysFromCivil(anchor.year, anchor.cnyMonth, anchor.cnyDay);
            const int64_t cnyDelta = curDays - cnyDays;
            if (cnyDelta >= -1 && cnyDelta <= 6) {
                return SeasonalTheme::SpringFestival;
            }
            const int64_t midDays =
                daysFromCivil(anchor.year, anchor.midAutumnMonth, anchor.midAutumnDay);
            const int64_t midDelta = curDays - midDays;
            if (midDelta >= -1 && midDelta <= 1) {
                return SeasonalTheme::MidAutumn;
            }
            break;
        }
    }

    return SeasonalTheme::None;
}

SeasonalDate currentLocalSeasonalDate() noexcept {
    SYSTEMTIME st{};
    GetLocalTime(&st);
    return SeasonalDate{
        static_cast<int>(st.wYear),
        static_cast<int>(st.wMonth),
        static_cast<int>(st.wDay),
    };
}

std::string readSeasonalDecorationsSetting() {
    auto& config = ConfigManager::instance();
    if (config.has("/general/seasonalDecorations")) {
        const auto raw = config.get<nlohmann::json>("/general/seasonalDecorations", nlohmann::json{});
        if (raw.is_boolean()) {
            return raw.get<bool>() ? "auto" : "off";
        }
        if (raw.is_string()) {
            return normalizeSeasonalDecorationsSetting(raw.get<std::string>());
        }
    }
    return "auto";
}

std::string readSeasonalMotionModeSetting() {
    auto& config = ConfigManager::instance();
    return normalizeSeasonalMotionModeSetting(
        config.get<std::string>("/general/seasonalMotionMode", "entrance"));
}

std::string readSeasonalPreviewThemeSetting() {
    auto& config = ConfigManager::instance();
    return normalizeSeasonalPreviewThemeSetting(
        config.get<std::string>("/general/seasonalPreviewTheme", "auto"));
}

SeasonalTheme resolveCurrentSeasonalTheme() {
    auto& config = ConfigManager::instance();
    const std::string mode = readSeasonalDecorationsSetting();
    if (mode == "off") {
        return SeasonalTheme::None;
    }
    const std::string preview =
        EXPOSE_SEASONAL_DEBUG_CONTROLS ? readSeasonalPreviewThemeSetting() : std::string("auto");
    const std::string langTag = UiI18n::getEffectiveLanguageTag();
    const auto regionSnap = regions::snapshot(
        config.get<std::string>("/general/regionPreference", "auto"),
        langTag);

    SeasonalResolveInput input{};
    input.localDate = currentLocalSeasonalDate();
    input.languageTag = langTag;
    input.resolvedRegion = regionSnap.resolved();
    input.decorationsMode = mode;
    input.previewTheme = preview;
    input.allowDebugPreview = EXPOSE_SEASONAL_DEBUG_CONTROLS;
    return resolveSeasonalTheme(input);
}

}  // namespace tools3000::core
