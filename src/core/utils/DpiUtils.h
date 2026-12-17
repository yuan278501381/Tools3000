#pragma once

#include <ShellScalingApi.h>
#include <windows.h>

#include <algorithm>
#include <cmath>
#include <cstdlib>
#include <string>
#include <string_view>

namespace tools3000::core::dpi {

inline constexpr UINT DefaultDpi = 96;
inline constexpr float MinimumScale = 1.0f;
inline constexpr float MaximumScale = 5.0f;

/// 用户全局界面缩放倍率常量边界（SSOT，全栈 C++/GPUI/Slint/WindowKit 严格一致）
inline constexpr float MinUserUiScale = 0.85f;
inline constexpr float MaxUserUiScale = 1.50f;
inline constexpr float DefaultUserUiScale = 1.0f;
inline constexpr float MaxEffectiveUiScale = 6.0f;

inline constexpr int kAutoHiDpiMinLongEdgePx = 2500;
inline constexpr int kAutoHiDpiMinShortEdgePx = 1400;
inline constexpr float kAutoHiDpiMinDpiScale = 1.49f;  // 150%+
inline constexpr float kAutoHiDpiMaxDpiScale = 1.99f;  // < 200%（4K@200% 逻辑宽仅 1920，严防 224% 过度放大）
inline constexpr float kAutoHiDpiLaptopScale = 1.08f;

inline constexpr float kAutoLogical4kRawLongDip = 3400.0f;
inline constexpr float kAutoLogical4kRawShortDip = 1800.0f;
inline constexpr float kAutoLogical4kRawScale = 1.18f;

inline constexpr float kAutoLogicalHighLongDip = 2400.0f;
inline constexpr float kAutoLogicalHighShortDip = 1350.0f;
inline constexpr float kAutoLogicalHighScale = 1.12f;

inline constexpr float kAutoLogicalMidLongDip = 2000.0f;
inline constexpr float kAutoLogicalMidShortDip = 1120.0f;
inline constexpr float kAutoLogicalMidScale = 1.08f;

inline constexpr UINT kMinSystemTextScalePct = 100;
inline constexpr UINT kMaxSystemTextScalePct = 225;
inline constexpr float kMaxAutoTextScaleBoost = 1.30f;

inline float clampUserUiScale(float factor) noexcept {
    if (!std::isfinite(factor)) return DefaultUserUiScale;
    return std::clamp(factor, MinUserUiScale, MaxUserUiScale);
}

/// 读取 Windows 系统「辅助功能 -> 文本大小 (TextScaleFactor)」百分比（100..225，失败安全回退 100）
inline UINT querySystemTextScalePercent() noexcept {
    DWORD val = kMinSystemTextScalePct;
    DWORD cb = sizeof(val);
    const LSTATUS st = RegGetValueW(
        HKEY_CURRENT_USER,
        L"Software\\Microsoft\\Accessibility",
        L"TextScaleFactor",
        RRF_RT_REG_DWORD,
        nullptr,
        &val,
        &cb);
    if (st == ERROR_SUCCESS && val >= kMinSystemTextScalePct && val <= kMaxSystemTextScalePct) {
        return static_cast<UINT>(val);
    }
    return kMinSystemTextScalePct;
}

/// 世界级高分屏 + Windows 缩放 + 系统文本大小自适应策略（纯策略函数，与 Rust SSOT 字节级等价）：
/// - 基于「有效逻辑工作区 (physical / OS_DPI)」而非盲目按 DPI 倍增：
///   * 4K@100%（逻辑宽 >= 3400）-> 1.18x，彻底改善无缩放超密小字；
///   * 4K@125%~150%（逻辑宽 >= 2400）-> 1.12x；
///   * 2K/2.5K@100%~125%（逻辑宽 >= 2000）-> 1.08x；
///   * 2.5K/3K 高 PPI 笔记本 @150%~175% -> 1.08x（Issue #289 舒适可读，且不挤爆窗口）；
///   * 4K@200%+（逻辑宽 = 1920）-> 1.00x（尊重 Windows 200% 缩放，严防 224% 过度放大）；
///   * 1080p 及以下（无论 100%/125%/150%）-> 1.00x；
/// - 温和融合 Windows 辅助功能「文本大小」(TextScaleFactor)，自动封顶 1.30x 防撑爆布局。
inline float autoUiScaleForMonitorMetrics(int physicalWidth,
                                          int physicalHeight,
                                          UINT dpi,
                                          UINT systemTextScalePct = kMinSystemTextScalePct) noexcept {
    const float dpiScale = std::clamp(
        dpi > 0 ? static_cast<float>(dpi) / static_cast<float>(DefaultDpi) : MinimumScale,
        MinimumScale,
        MaximumScale);
    const int longEdge = (std::max)(physicalWidth, physicalHeight);
    const int shortEdge = (std::min)(physicalWidth, physicalHeight);
    const float logicalLong = static_cast<float>(longEdge) / dpiScale;
    const float logicalShort = static_cast<float>(shortEdge) / dpiScale;

    float displayScale = DefaultUserUiScale;
    if (logicalLong >= kAutoLogical4kRawLongDip && logicalShort >= kAutoLogical4kRawShortDip) {
        displayScale = kAutoLogical4kRawScale;
    } else if (logicalLong >= kAutoLogicalHighLongDip && logicalShort >= kAutoLogicalHighShortDip) {
        displayScale = kAutoLogicalHighScale;
    } else if (logicalLong >= kAutoLogicalMidLongDip && logicalShort >= kAutoLogicalMidShortDip) {
        displayScale = kAutoLogicalMidScale;
    } else if (longEdge >= kAutoHiDpiMinLongEdgePx &&
               shortEdge >= kAutoHiDpiMinShortEdgePx &&
               dpiScale >= kAutoHiDpiMinDpiScale &&
               dpiScale < kAutoHiDpiMaxDpiScale) {
        displayScale = kAutoHiDpiLaptopScale;
    }

    const UINT safeTextPct = std::clamp(systemTextScalePct, kMinSystemTextScalePct, kMaxSystemTextScalePct);
    const float textBoost = std::clamp(
        static_cast<float>(safeTextPct) / 100.0f,
        DefaultUserUiScale,
        kMaxAutoTextScaleBoost);
    return clampUserUiScale((std::max)(displayScale, textBoost));
}

/// 解析 `/general/uiScale` 配置串（支持 "auto"、"90".."150"、"115%" 或浮点 "1.15"）
inline bool parseUiScalePreference(std::string_view raw, bool& outIsAuto, float& outFixedScale) noexcept {
    outIsAuto = true;
    outFixedScale = DefaultUserUiScale;
    size_t b = 0;
    size_t e = raw.size();
    while (b < e && (raw[b] == ' ' || raw[b] == '\t' || raw[b] == '\r' || raw[b] == '\n')) ++b;
    while (e > b && (raw[e - 1] == ' ' || raw[e - 1] == '\t' || raw[e - 1] == '\r' || raw[e - 1] == '\n' || raw[e - 1] == '%')) --e;
    if (b >= e) return true; // 空串视为 auto

    std::string lower;
    lower.reserve(e - b);
    for (size_t i = b; i < e; ++i) {
        const unsigned char c = static_cast<unsigned char>(raw[i]);
        lower.push_back((c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : static_cast<char>(c));
    }
    if (lower == "auto" || lower == "system" || lower == "default") {
        outIsAuto = true;
        outFixedScale = DefaultUserUiScale;
        return true;
    }

    char* endPtr = nullptr;
    const double parsed = std::strtod(lower.c_str(), &endPtr);
    if (endPtr == lower.c_str() || (endPtr && *endPtr != '\0') || !std::isfinite(parsed) || parsed <= 0.0) {
        return false;
    }
    const double ratio = (parsed > 3.0) ? (parsed / 100.0) : parsed;
    if (ratio < static_cast<double>(MinUserUiScale) - 0.001 ||
        ratio > static_cast<double>(MaxUserUiScale) + 0.001) {
        return false;
    }
    outIsAuto = false;
    outFixedScale = clampUserUiScale(static_cast<float>(ratio));
    return true;
}

inline std::string normalizeUiScaleSetting(std::string_view raw) {
    bool isAuto = true;
    float fixedScale = DefaultUserUiScale;
    if (!parseUiScalePreference(raw, isAuto, fixedScale) || isAuto) {
        return "auto";
    }
    const int pct = std::clamp(static_cast<int>(std::lround(fixedScale * 100.0f)), 85, 150);
    return std::to_string(pct);
}

inline bool isValidUiScaleSetting(std::string_view raw) noexcept {
    bool isAuto = true;
    float fixedScale = DefaultUserUiScale;
    return parseUiScalePreference(raw, isAuto, fixedScale);
}

inline void queryMonitorPhysicalSize(HMONITOR monitor, int& outWidth, int& outHeight) noexcept {
    MONITORINFO info{sizeof(info)};
    if (monitor && GetMonitorInfoW(monitor, &info)) {
        outWidth = (std::max)(1, static_cast<int>(info.rcMonitor.right - info.rcMonitor.left));
        outHeight = (std::max)(1, static_cast<int>(info.rcMonitor.bottom - info.rcMonitor.top));
        return;
    }
    outWidth = (std::max)(1, GetSystemMetrics(SM_CXSCREEN));
    outHeight = (std::max)(1, GetSystemMetrics(SM_CYSCREEN));
}

inline float scaleForDpi(UINT dpi) noexcept {
    const float normalized = dpi > 0
        ? static_cast<float>(dpi) / static_cast<float>(DefaultDpi)
        : MinimumScale;
    return std::clamp(normalized, MinimumScale, MaximumScale);
}

inline int scaleMetric(int logicalPixels, float scale) noexcept {
    return std::max(1, static_cast<int>(std::lround(
        logicalPixels * std::clamp(scale, MinimumScale, MaximumScale))));
}

/// WebView2 RasterizationScale 与窗口 DPI 必须是同一倍率（96 DPI = 1.0）。
inline double rasterizationScaleForDpi(UINT dpi) noexcept {
    return static_cast<double>(scaleForDpi(dpi));
}

/// 把期望的物理像素尺寸钳进工作区，供 1080p@150% 这类「黄金尺寸比桌面还高」的屏。
inline SIZE fitSizeToWorkArea(SIZE desired, RECT work, int margin) noexcept {
    const int inset = (std::max)(0, margin);
    const int maxW = (std::max)(1, static_cast<int>(work.right - work.left) - inset * 2);
    const int maxH = (std::max)(1, static_cast<int>(work.bottom - work.top) - inset * 2);
    return SIZE{
        (std::min)((std::max)(1, static_cast<int>(desired.cx)), maxW),
        (std::min)((std::max)(1, static_cast<int>(desired.cy)), maxH)
    };
}

inline UINT effectiveDpiForMonitor(HMONITOR monitor) noexcept {
    UINT dpiX = DefaultDpi;
    UINT dpiY = DefaultDpi;
    if (!monitor || FAILED(GetDpiForMonitor(
            monitor, MDT_EFFECTIVE_DPI, &dpiX, &dpiY))) {
        dpiX = GetDpiForSystem();
    }
    return std::max(DefaultDpi, dpiX);
}

inline float scaleForMonitor(HMONITOR monitor) noexcept {
    return scaleForDpi(effectiveDpiForMonitor(monitor));
}

inline UINT effectiveDpiForWindow(HWND hwnd) noexcept {
    if (hwnd && IsWindow(hwnd)) {
        const UINT dpi = GetDpiForWindow(hwnd);
        if (dpi > 0) return std::max(DefaultDpi, dpi);
        return effectiveDpiForMonitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST));
    }
    return GetDpiForSystem();
}

inline float scaleForWindow(HWND hwnd) noexcept {
    return scaleForDpi(effectiveDpiForWindow(hwnd));
}

inline HMONITOR monitorAtPoint(POINT screenPoint) noexcept {
    return MonitorFromPoint(screenPoint, MONITOR_DEFAULTTONEAREST);
}

inline float scaleAtPoint(POINT screenPoint) noexcept {
    return scaleForMonitor(monitorAtPoint(screenPoint));
}

inline HMONITOR activeMonitor() noexcept {
    if (const HWND foreground = GetForegroundWindow()) {
        if (const HMONITOR monitor = MonitorFromWindow(
                foreground, MONITOR_DEFAULTTONEAREST)) {
            return monitor;
        }
    }
    POINT cursor{};
    GetCursorPos(&cursor);
    return monitorAtPoint(cursor);
}

inline RECT workArea(HMONITOR monitor) noexcept {
    MONITORINFO info{sizeof(info)};
    if (monitor && GetMonitorInfoW(monitor, &info)) return info.rcWork;
    return RECT{0, 0, GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)};
}

/// 将窗口矩形钳制到工作区内，支持负坐标副屏；尺寸不会超出工作区。
inline RECT clampWindowToWorkArea(RECT window, RECT work) noexcept {
    int width = (std::max)(1, static_cast<int>(window.right - window.left));
    int height = (std::max)(1, static_cast<int>(window.bottom - window.top));
    const int workW = (std::max)(1, static_cast<int>(work.right - work.left));
    const int workH = (std::max)(1, static_cast<int>(work.bottom - work.top));
    width = (std::min)(width, workW);
    height = (std::min)(height, workH);

    int x = window.left;
    int y = window.top;
    if (x + width > work.right) x = work.right - width;
    if (y + height > work.bottom) y = work.bottom - height;
    if (x < work.left) x = work.left;
    if (y < work.top) y = work.top;
    return RECT{x, y, x + width, y + height};
}

}  // namespace tools3000::core::dpi
