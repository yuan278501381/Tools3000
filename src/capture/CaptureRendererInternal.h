#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererInternal.h — 截图渲染器私有跨编译单元协作声明
//
// 职责:
//   仅供 CaptureRenderer*.cpp 内部拆分编译单元共享：
//   - 色彩格式换算条目、取色格式化辅助与 DirectWrite TextFormatScope RAII 守卫
//   - 工具栏 UI 缩放倍率解析辅助与美化套壳渐变配色辅助声明（唯一定义位于 CaptureRendererBeautyPreview.cpp）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CAPTURE_CAPTURERENDERERINTERNAL_H
#define TOOLS3000_CAPTURE_CAPTURERENDERERINTERNAL_H

#include "capture/CaptureRenderer.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteLayoutUtils.h"
#include <algorithm>
#include <dwrite.h>
#include <string>
#include <vector>

namespace tools3000::capture::renderer_detail {

inline float resolveToolbarUiRenderScale(const CaptureState& state) noexcept {
    if (state.toolbarLayoutScale > 0.1f) {
        return std::clamp(state.toolbarLayoutScale,
                          tools3000::core::dpi::MinUserUiScale,
                          tools3000::core::dpi::MaxEffectiveUiScale);
    }
    return std::clamp(state.dpiScale > 0.0f ? state.dpiScale : 1.0f,
                      tools3000::core::dpi::MinUserUiScale,
                      tools3000::core::dpi::MaxEffectiveUiScale);
}

bool isCaptureUiChinese();
void rgbToHsl(int r, int g, int b, int& h, int& s, int& l);
void rgbToHsv(int r, int g, int b, int& h, int& s, int& v);
void rgbToCmyk(int r, int g, int b, int& c, int& m, int& y, int& k);

struct ColorFormatEntry {
    ColorFormatType type;
    const wchar_t* tag;
    std::wstring value;
    std::string clipText;
};

std::vector<ColorFormatEntry> getAllColorFormats(int r, int g, int b);
ColorFormatEntry formatSingleColorFormat(ColorFormatType type, int r, int g, int b);

/// DirectWrite 文本格式作用域保护 RAII（单一事实源收敛至 core/utils/DWriteLayoutUtils.h）
using TextFormatScope = tools3000::core::DWriteTextFormatScope;

void getBeautyColors(BeautyBackgroundType type, D2D1_COLOR_F& c1, D2D1_COLOR_F& c2, D2D1_COLOR_F& c3);

inline int64_t queryQpcNow() noexcept {
    LARGE_INTEGER li{};
    QueryPerformanceCounter(&li);
    return li.QuadPart;
}

inline double qpcElapsedMs(int64_t startQpc, int64_t endQpc) noexcept {
    if (startQpc <= 0 || endQpc <= startQpc) return 0.0;
    static const double kInvFreqMs = []() noexcept {
        LARGE_INTEGER freq{};
        QueryPerformanceFrequency(&freq);
        return (freq.QuadPart > 0) ? (1000.0 / static_cast<double>(freq.QuadPart)) : 0.0;
    }();
    return static_cast<double>(endQpc - startQpc) * kInvFreqMs;
}

inline uint32_t queryMonitorRefreshHz(HWND hwnd) noexcept {
    HMONITOR hMon = hwnd ? MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) : nullptr;
    if (!hMon) return 60u;
    MONITORINFOEXW mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(hMon, &mi)) return 60u;
    DEVMODEW dm{};
    dm.dmSize = sizeof(dm);
    if (EnumDisplaySettingsW(mi.szDevice, ENUM_CURRENT_SETTINGS, &dm) &&
        dm.dmDisplayFrequency >= 30u && dm.dmDisplayFrequency <= 480u) {
        return dm.dmDisplayFrequency;
    }
    return 60u;
}

} // namespace tools3000::capture::renderer_detail

#endif // TOOLS3000_CAPTURE_CAPTURERENDERERINTERNAL_H
