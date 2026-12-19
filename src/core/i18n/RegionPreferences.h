#pragma once

#include <windows.h>
#include <string>
#include <string_view>

namespace tools3000::core::regions {

// Region profiles affect recommendations only. Do not use them to route requests.
inline bool isPreference(std::string_view value) noexcept {
    return value == "auto" || value == "global" || value == "CN" || value == "JP";
}

inline std::string_view automatic(std::wstring_view country, std::string_view language) noexcept {
    if (country == L"CN") return "CN";
    if (country == L"JP") return "JP";
    if (!country.empty() && country != L"XX" && country != L"ZZ") return "global";
    if (language == "zh-CN" || language == "zh-Hans" || language == "zh") return "CN";
    if (language == "ja" || language == "ja-JP") return "JP";
    return "global";
}

inline std::string systemProfile(std::string_view language) {
    wchar_t country[8]{};
    const auto geo = GetUserGeoID(GEOCLASS_NATION);
    if (geo == GEOID_NOT_AVAILABLE ||
        GetGeoInfoW(geo, GEO_ISO2, country, 8, 0) <= 1 ||
        std::wstring_view(country) == L"XX" || std::wstring_view(country) == L"ZZ") {
        if (GetLocaleInfoEx(LOCALE_NAME_USER_DEFAULT, LOCALE_SISO3166CTRYNAME, country, 8) <= 1)
            country[0] = 0;
    }
    return std::string(automatic(country, language));
}

struct Snapshot {
    std::string preference;
    std::string automaticRegion;

    const std::string& resolved() const noexcept {
        return preference == "auto" ? automaticRegion : preference;
    }
};

inline Snapshot snapshot(std::string preference, std::string_view language) {
    if (!isPreference(preference)) preference = "auto";
    return {preference, systemProfile(language)};
}

} // namespace tools3000::core::regions
