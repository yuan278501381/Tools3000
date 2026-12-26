#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// OcrResultWindowHelpers.h — OcrResultWindow 内部主题色板、选词与剪贴板辅助
// ─────────────────────────────────────────────────────────────────────────────

#include "core/config/ConfigManager.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"

#include <d2d1.h>
#include <windows.h>
#include <cwctype>
#include <string>

namespace tools3000::ocr::detail {

struct OcrThemePalette {
    bool isDark = true;
    bool isHighContrast = false;
    D2D1_COLOR_F bg{};
    D2D1_COLOR_F innerHighlight{};
    D2D1_COLOR_F border{};
    D2D1_COLOR_F text{};
    D2D1_COLOR_F muted{};
    D2D1_COLOR_F btn{};
    D2D1_COLOR_F btnHover{};
    D2D1_COLOR_F accent{};
    D2D1_COLOR_F accentSubtle{};
    D2D1_COLOR_F selection{};
};

/// 纯函数解析 OCR 结果窗主题色板（支持无环境依赖单测；高对比度强制 1.0 不透明实底与 WCAG AAA >= 7:1 对比度）
inline OcrThemePalette resolveOcrThemePaletteFor(
    bool isDark,
    bool highContrast,
    const tools3000::core::AccentColorRGB& rgb) noexcept {
    OcrThemePalette pal{};
    pal.isDark = isDark;
    pal.isHighContrast = highContrast;

    if (highContrast) {
        if (isDark) {
            pal.bg = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            pal.innerHighlight = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            pal.border = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            pal.text = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            pal.muted = D2D1::ColorF(0.90f, 0.90f, 0.90f, 1.0f);
            pal.btn = D2D1::ColorF(0.12f, 0.12f, 0.12f, 1.0f);
            pal.btnHover = D2D1::ColorF(0.22f, 0.22f, 0.22f, 1.0f);
            pal.accent = D2D1::ColorF(1.0f, 0.90f, 0.0f, 1.0f);
            pal.accentSubtle = D2D1::ColorF(0.22f, 0.20f, 0.0f, 1.0f);
            pal.selection = D2D1::ColorF(0.0f, 0.44f, 0.92f, 0.58f);
        } else {
            pal.bg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
            pal.innerHighlight = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            pal.border = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            pal.text = D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f);
            pal.muted = D2D1::ColorF(0.12f, 0.12f, 0.12f, 1.0f);
            pal.btn = D2D1::ColorF(0.90f, 0.90f, 0.90f, 1.0f);
            pal.btnHover = D2D1::ColorF(0.80f, 0.80f, 0.80f, 1.0f);
            pal.accent = D2D1::ColorF(0.0f, 0.20f, 0.60f, 1.0f);
            pal.accentSubtle = D2D1::ColorF(0.86f, 0.91f, 1.0f, 1.0f);
            pal.selection = D2D1::ColorF(0.0f, 0.45f, 0.95f, 0.36f);
        }
        return pal;
    }

    const float ar = rgb.r;
    const float ag = rgb.g;
    const float ab = rgb.b;
    pal.accent = D2D1::ColorF(ar, ag, ab, 1.0f);
    if (isDark) {
        pal.bg = D2D1::ColorF(15.0f / 255.0f, 18.0f / 255.0f, 25.0f / 255.0f, 0.96f);
        pal.innerHighlight = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.09f);
        pal.border = D2D1::ColorF(ar, ag, ab, 0.52f);
        pal.text = D2D1::ColorF(248.0f / 255.0f, 250.0f / 255.0f, 252.0f / 255.0f, 1.0f);
        pal.muted = D2D1::ColorF(148.0f / 255.0f, 163.0f / 255.0f, 184.0f / 255.0f, 0.92f);
        pal.btn = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f);
        pal.btnHover = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f);
        pal.accentSubtle = D2D1::ColorF(ar, ag, ab, 0.22f);
        pal.selection = D2D1::ColorF(ar, ag, ab, 0.38f);
    } else {
        pal.bg = D2D1::ColorF(250.0f / 255.0f, 251.0f / 255.0f, 253.0f / 255.0f, 0.97f);
        pal.innerHighlight = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.92f);
        pal.border = D2D1::ColorF(ar * 0.65f + 0.06f, ag * 0.65f + 0.09f, ab * 0.65f + 0.16f, 0.28f);
        pal.text = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f);
        pal.muted = D2D1::ColorF(100.0f / 255.0f, 116.0f / 255.0f, 139.0f / 255.0f, 0.95f);
        pal.btn = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.055f);
        pal.btnHover = D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.115f);
        pal.accentSubtle = D2D1::ColorF(ar, ag, ab, 0.14f);
        pal.selection = D2D1::ColorF(ar, ag, ab, 0.24f);
    }
    return pal;
}

inline OcrThemePalette resolveOcrThemePalette() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string themePref = cfg.get<std::string>("/general/theme", "system");
    bool isDark = true;
    if (themePref == "light") {
        isDark = false;
    } else if (themePref == "dark") {
        isDark = true;
    } else {
        isDark = tools3000::core::WinUtils::isSystemDarkMode();
    }

    const std::string accentStr = cfg.get<std::string>("/general/accentColor", "blue");
    const tools3000::core::AccentColorRGB rgb =
        (!accentStr.empty() && accentStr.front() == '#')
            ? tools3000::core::parseHexColor(accentStr)
            : tools3000::core::getAccentColorRGB(accentStr == "emerald" ? "mint" : accentStr);
    const bool highContrast = tools3000::core::RuntimeCapabilities::current().highContrast;
    return resolveOcrThemePaletteFor(isDark, highContrast, rgb);
}

inline int classifyWordChar(wchar_t ch) noexcept {
    if (std::iswspace(ch)) return 0;
    if ((ch >= 0x4E00 && ch <= 0x9FFF) || (ch >= 0x3400 && ch <= 0x4DBF) ||
        (ch >= 0x3040 && ch <= 0x30FF) || (ch >= 0xAC00 && ch <= 0xD7AF)) {
        return 2;
    }
    if (std::iswalnum(ch) || ch == L'_' || ch == L'-' || ch == L'.' || ch == L'/') {
        return 1;
    }
    return 3;
}

inline std::wstring readClipboardWideText(HWND owner) {
    std::wstring out;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(owner, 4, 5)) return {};
        HANDLE hData = GetClipboardData(CF_UNICODETEXT);
        if (hData) {
            if (const auto* ptr = static_cast<const wchar_t*>(GlobalLock(hData))) {
                out.assign(ptr);
                GlobalUnlock(hData);
            }
        }
    }
    std::wstring clean;
    clean.reserve(out.size());
    for (size_t i = 0; i < out.size(); ++i) {
        if (out[i] == L'\r') {
            if (i + 1 < out.size() && out[i + 1] == L'\n') continue;
            clean.push_back(L'\n');
        } else {
            clean.push_back(out[i]);
        }
    }
    return clean;
}

inline bool contains(const D2D1_RECT_F& rect, POINT point) noexcept {
    return point.x >= rect.left && point.x <= rect.right &&
           point.y >= rect.top && point.y <= rect.bottom;
}

inline bool containsExpanded(const D2D1_RECT_F& rect, POINT point, float pad) noexcept {
    return rect.right > rect.left && rect.bottom > rect.top &&
           point.x >= rect.left - pad && point.x <= rect.right + pad &&
           point.y >= rect.top - pad && point.y <= rect.bottom + pad;
}

inline const wchar_t* footerHintText(bool chinese, bool compact) noexcept {
    if (chinese) {
        return compact
            ? L"双击选词复制 · 可直接编辑 · Esc"
            : L"拖选/双击复制词 · 点击可微调 · Esc";
    }
    return compact
        ? L"Dbl-click copy · Click edit · Esc"
        : L"Drag/Dbl-click copy · Click to edit · Esc";
}

}  // namespace tools3000::ocr::detail
