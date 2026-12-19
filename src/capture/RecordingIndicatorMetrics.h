#pragma once
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"
#include <dwrite.h>
#include <wrl/client.h>
#include <algorithm>
#include <cmath>

namespace tools3000::capture {


inline const wchar_t* resolveIndicatorFontFamily(IDWriteFactory* dwriteFactory) {
    if (dwriteFactory) {
        Microsoft::WRL::ComPtr<IDWriteFontCollection> fontCollection;
        if (SUCCEEDED(dwriteFactory->GetSystemFontCollection(fontCollection.GetAddressOf(), FALSE)) && fontCollection) {
            static constexpr const wchar_t* kCandidates[] = {
                L"Noto Sans SC",
                L"Source Han Sans SC",
                L"Microsoft YaHei UI",
                L"Segoe UI"
            };
            for (const wchar_t* candidate : kCandidates) {
                UINT32 index = 0;
                BOOL exists = FALSE;
                if (SUCCEEDED(fontCollection->FindFamilyName(candidate, &index, &exists)) && exists) {
                    return candidate;
                }
            }
        }
    }
    return L"Microsoft YaHei UI";
}

inline float indicatorDpiScale(HMONITOR monitor) {
    return tools3000::core::WinUtils::getUiScaleForMonitor(monitor);
}

inline int scaledIndicatorMetric(int value, float scale) {
    const float clamped = std::clamp(
        scale,
        tools3000::core::dpi::MinUserUiScale,
        tools3000::core::dpi::MaxEffectiveUiScale);
    return (std::max)(1, static_cast<int>(std::lround(static_cast<float>(value) * clamped)));
}

} // namespace tools3000::capture
