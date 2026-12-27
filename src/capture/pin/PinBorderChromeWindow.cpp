// ─────────────────────────────────────────────────────────────────────────────
// PinBorderChromeWindow.cpp — 每张贴图独立外扩幽灵光环与 360° 悬浮投影框架实现
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/pin/PinBorderChromeWindow.h"
#include "capture/pin/PinContextMenu.h"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstring>
#include <vector>

namespace tools3000::capture {

namespace {
constexpr const wchar_t* kBorderChromeWndClass = L"Tools3000_PinBorderChromeWindow";
constexpr DWORD kWdaExcludeFromCapture = 0x00000011u;

HINSTANCE currentModuleInstance() noexcept {
    HMODULE hMod = nullptr;
    if (GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            reinterpret_cast<LPCWSTR>(&currentModuleInstance),
            &hMod) && hMod) {
        return static_cast<HINSTANCE>(hMod);
    }
    return GetModuleHandleW(nullptr);
}

inline uint8_t toByte(float v) noexcept {
    return static_cast<uint8_t>(std::lround(std::clamp(v, 0.0f, 1.0f) * 255.0f));
}

inline bool sameColor(const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept {
    return std::abs(a.r - b.r) <= 0.004f &&
           std::abs(a.g - b.g) <= 0.004f &&
           std::abs(a.b - b.b) <= 0.004f &&
           std::abs(a.a - b.a) <= 0.004f;
}

inline bool isWindowTopmost(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    return (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
}

/// 检查窗口 candidate 是否在 Win32 Z-Order 上严格位于 target 之上
inline bool isWindowAbove(HWND candidate, HWND target) noexcept {
    if (!candidate || !target || candidate == target) return false;
    HWND cur = GetWindow(candidate, GW_HWNDNEXT);
    int guard = 0;
    while (cur && guard++ < 512) {
        if (cur == target) return true;
        cur = GetWindow(cur, GW_HWNDNEXT);
    }
    return false;
}

inline float resolveEffectiveGlowPx(float reqGlowPx, float dpiScale) noexcept {
    const float safeScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    if (reqGlowPx >= 0.0f) {
        return std::clamp(reqGlowPx, 0.0f, 14.0f * safeScale);
    }
    return std::clamp(4.5f * safeScale, 2.5f, 12.0f * safeScale);
}

inline float resolveEffectiveShadowRadiusPx(float reqShadowPx, float shadowIntensity, float dpiScale) noexcept {
    if (shadowIntensity <= 0.002f) return 0.0f;
    const float safeScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    if (reqShadowPx >= 0.0f) {
        return std::clamp(reqShadowPx, 0.0f, 16.0f * safeScale);
    }
    return std::clamp(8.5f * safeScale, 4.0f, 14.0f * safeScale);
}

inline float computeRequiredBandExtentPx(
    float strokeWidthPx,
    float glowPx,
    float glowIntensity,
    float shadowRadiusPx,
    float shadowIntensity,
    float dpiScale) noexcept {
    const float safeScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(strokeWidthPx, 0.0f, 6.0f * safeScale);
    float extent = safeStroke + 1.0f;
    if (glowIntensity > 0.002f && glowPx > 0.1f) {
        extent = (std::max)(extent, safeStroke + glowPx);
    }
    if (shadowIntensity > 0.002f && shadowRadiusPx > 0.1f) {
        const float gravOffset = 1.5f * safeScale;
        extent = (std::max)(extent, shadowRadiusPx + gravOffset);
    }
    return std::clamp(extent, 4.0f, 20.0f * safeScale);
}

/// 三层光学合成（360° 悬浮柔影 -> 柔和外发光 -> 锐利抗锯齿核心描边），输出预乘 BGRA
inline void writeOpticalChromePixel(
    uint8_t* px,
    float distPx,
    float shadowDistPx,
    float strokeWidthPx,
    float glowPx,
    float glowIntensity,
    float shadowRadiusPx,
    float shadowIntensity,
    const D2D1_COLOR_F& col,
    float opacityScale,
    bool isDarkTheme) noexcept {
    if (distPx <= 0.0f) {
        px[0] = px[1] = px[2] = px[3] = 0;
        return;
    }

    const float opMul = std::clamp(opacityScale, 0.1f, 1.0f);

    // 1. 底层：360° 物理悬浮光学柔影（带极轻微自然下方重力偏置）
    float dstR = 0.0f, dstG = 0.0f, dstB = 0.0f, dstA = 0.0f;
    if (shadowIntensity > 0.002f && shadowRadiusPx > 0.5f && shadowDistPx < shadowRadiusPx) {
        const float u = std::clamp(shadowDistPx / shadowRadiusPx, 0.0f, 1.0f);
        const float inv = 1.0f - u;
        // 双阶柔化曲线：贴近边沿略实，外沿顺滑羽化至 0，无任何硬截断边
        const float falloff = inv * inv * (0.45f + 0.55f * inv);
        const float sa = std::clamp(shadowIntensity * opMul * falloff, 0.0f, 0.85f);
        if (sa > 0.001f) {
            const float sr = isDarkTheme ? 0.015f : 0.045f;
            const float sg = isDarkTheme ? 0.025f : 0.065f;
            const float sb = isDarkTheme ? 0.050f : 0.120f;
            dstR = sr * sa;
            dstG = sg * sa;
            dstB = sb * sa;
            dstA = sa;
        }
    }

    auto blendOver = [&](float sr, float sg, float sb, float sa) noexcept {
        if (sa <= 0.001f) return;
        const float invA = 1.0f - sa;
        dstR = sr * sa + dstR * invA;
        dstG = sg * sa + dstG * invA;
        dstB = sb * sa + dstB * invA;
        dstA = sa + dstA * invA;
    };

    // 2. 中层：柔和扩散主题/分组外发光 (Outer Glow)
    if (glowIntensity > 0.002f && glowPx > 0.5f && col.a > 0.002f) {
        const float glowStart = (std::max)(0.0f, strokeWidthPx * 0.55f);
        const float glowEnd = strokeWidthPx + glowPx;
        if (distPx > glowStart && distPx < glowEnd) {
            const float t = std::clamp((distPx - glowStart) / (std::max)(0.5f, glowEnd - glowStart), 0.0f, 1.0f);
            const float inv = 1.0f - t;
            const float ga = std::clamp(glowIntensity * opMul * inv * inv, 0.0f, 0.90f);
            blendOver(col.r, col.g, col.b, ga);
        }
    }

    // 3. 顶层：紧贴图片外缘 0 侵占的抗锯齿核心描边（外沿 0.85px 柔滑羽化）
    if (strokeWidthPx > 0.05f && col.a > 0.002f) {
        const float core = std::clamp((strokeWidthPx + 0.35f - distPx) / 0.85f, 0.0f, 1.0f);
        const float ca = std::clamp(col.a * opMul * core, 0.0f, 1.0f);
        blendOver(col.r, col.g, col.b, ca);
    }

    if (dstA <= 0.002f) {
        px[0] = px[1] = px[2] = px[3] = 0;
    } else {
        px[0] = toByte(dstB);
        px[1] = toByte(dstG);
        px[2] = toByte(dstR);
        px[3] = toByte(dstA);
    }
}

} // namespace

PinBorderStyle parsePinBorderStyle(std::string_view raw) noexcept {
    if (raw.empty()) return PinBorderStyle::SoftGlow;
    std::string lower;
    lower.reserve(raw.size());
    for (unsigned char ch : raw) {
        if (!std::isspace(ch)) {
            lower.push_back(static_cast<char>(std::tolower(ch)));
        }
    }
    if (lower == "vivid_glow" || lower == "vivid" || lower == "glow") {
        return PinBorderStyle::VividGlow;
    }
    if (lower == "shadow_only" || lower == "shadow" || lower == "minimal") {
        return PinBorderStyle::ShadowOnly;
    }
    if (lower == "none" || lower == "borderless") {
        return PinBorderStyle::None;
    }
    return PinBorderStyle::SoftGlow;
}

const char* pinBorderStyleToString(PinBorderStyle style) noexcept {
    switch (style) {
        case PinBorderStyle::VividGlow:  return "vivid_glow";
        case PinBorderStyle::ShadowOnly: return "shadow_only";
        case PinBorderStyle::None:       return "none";
        case PinBorderStyle::SoftGlow:
        default:                         return "soft_glow";
    }
}

bool PinBorderChromeWindow::s_classRegistered = false;

PinBorderChromeWindow& PinBorderChromeWindow::instance() {
    static PinBorderChromeWindow inst;
    return inst;
}

PinBorderChromeWindow::~PinBorderChromeWindow() {
    shutdown();
}

PinBorderStripGeometry PinBorderChromeWindow::computeStripGeometry(
    const RECT& pinScreenRect,
    float strokeWidthPx,
    float dpiScale,
    float extraExtentPx) noexcept {
    PinBorderStripGeometry out{};
    const float safeScale = std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(strokeWidthPx, 0.0f, 6.0f * safeScale);
    const float glowPx = std::clamp(4.5f * safeScale, 2.5f, 12.0f * safeScale);
    const float extent = (extraExtentPx > 0.0f)
        ? std::clamp(extraExtentPx, 4.0f, 20.0f * safeScale)
        : (std::max)(safeStroke + glowPx, 8.5f * safeScale + 1.5f * safeScale);
    const int band = (std::max)(4, static_cast<int>(std::ceil(extent)));
    out.bandPx = band;

    // 4 条边严格位于 pinScreenRect 外部，且彼此 0 像素重叠：
    //   0 = Top    (横跨含左右角)
    //   1 = Bottom (横跨含左右角)
    //   2 = Left   (夹在 pin.top..pin.bottom)
    //   3 = Right  (夹在 pin.top..pin.bottom)
    out.strips[0] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.top - band,
        pinScreenRect.right + band,
        pinScreenRect.top
    };
    out.strips[1] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.bottom,
        pinScreenRect.right + band,
        pinScreenRect.bottom + band
    };
    out.strips[2] = RECT{
        pinScreenRect.left - band,
        pinScreenRect.top,
        pinScreenRect.left,
        pinScreenRect.bottom
    };
    out.strips[3] = RECT{
        pinScreenRect.right,
        pinScreenRect.top,
        pinScreenRect.right + band,
        pinScreenRect.bottom
    };
    return out;
}

namespace {

void syncSlotBandWithOwner(HWND slotHwnd, HWND ownerHwnd) noexcept {
    if (!slotHwnd || !IsWindow(slotHwnd) || !ownerHwnd || !IsWindow(ownerHwnd)) {
        return;
    }
    const bool ownerTopmost = (GetWindowLongPtrW(ownerHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    const bool slotTopmost = (GetWindowLongPtrW(slotHwnd, GWL_EXSTYLE) & WS_EX_TOPMOST) != 0;
    if (ownerTopmost != slotTopmost) {
        SetWindowPos(slotHwnd, ownerTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
                     0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

}  // namespace

HWND PinBorderChromeWindow::resolveInsertAfter(HWND ownerHwnd, HWND activeMenuRootHwnd) noexcept {
    const bool menuValidTopmost = isWindowTopmost(activeMenuRootHwnd);
    if (ownerHwnd && IsWindow(ownerHwnd)) {
        if (isWindowTopmost(ownerHwnd)) {
            // 极端兜底：若置顶宿主意外排在当前打开的右键菜单之上，则锚定到菜单根窗紧下方，绝不越过菜单
            if (menuValidTopmost && isWindowAbove(ownerHwnd, activeMenuRootHwnd)) {
                return activeMenuRootHwnd;
            }
            // 置顶帯单图紧锚：严格位于宿主贴图 ownerHwnd 正下方，上层贴图叠放时光边 100% 完整连贯
            return ownerHwnd;
        }
        // 非置顶普通帯单图紧锚（#204 电子相框模式）：配合 syncSlotBandWithOwner 切至 HWND_NOTOPMOST 后紧贴宿主下方
        return ownerHwnd;
    }
    if (menuValidTopmost) {
        return activeMenuRootHwnd;
    }
    return HWND_TOPMOST;
}

HWND PinBorderChromeWindow::resolveInsertAfterInPinPool(
    HWND ownerHwnd,
    HWND /*lowestPinHwnd*/,
    HWND activeMenuRootHwnd) noexcept {
    // 单图紧锚真实物理分层：[贴图 i 本体] > [贴图 i 自身光边/阴影] > [下层贴图 j 本体]，
    // 既恢复上层激活贴图接触边缘的完整光边与景深边界，又天然隔离置顶帯与非置顶普通帯。
    return resolveInsertAfter(ownerHwnd, activeMenuRootHwnd);
}

void PinBorderChromeWindow::setLowestPinAnchor(HWND lowestPinHwnd) noexcept {
    m_lowestPinAnchorHwnd = lowestPinHwnd;
}

HWND PinBorderChromeWindow::resolveEffectivePoolAnchor(HWND ownerHwnd) const noexcept {
    std::vector<HWND> candidates;
    candidates.reserve(m_entries.size() + 2);
    auto pushUnique = [&](HWND h) {
        if (!h || !IsWindow(h) || !IsWindowVisible(h) || !isWindowTopmost(h)) return;
        for (HWND existing : candidates) {
            if (existing == h) return;
        }
        candidates.push_back(h);
    };
    pushUnique(ownerHwnd);
    pushUnique(m_lowestPinAnchorHwnd);
    for (const auto& [h, entry] : m_entries) {
        if (entry.visible) {
            pushUnique(h);
        }
    }
    if (candidates.empty()) return ownerHwnd;
    if (candidates.size() == 1) return candidates[0];

    // 单次遍历 TOPMOST 帯，定位 Win32 真实 Z-Order 中最靠底部的贴图窗口（最后一个命中的候选）
    HWND lowest = nullptr;
    int guard = 0;
    for (HWND cur = GetTopWindow(nullptr); cur && guard++ < 512; cur = GetWindow(cur, GW_HWNDNEXT)) {
        if (!isWindowTopmost(cur)) break;
        for (HWND cand : candidates) {
            if (cur == cand) {
                lowest = cur;
                break;
            }
        }
    }
    return lowest ? lowest : ownerHwnd;
}

void PinBorderChromeWindow::syncAllChromeZOrder(HWND lowestPinHwnd) noexcept {
    m_lowestPinAnchorHwnd = lowestPinHwnd;
    if (m_suspendedForCapture || m_entries.empty()) {
        return;
    }
    const HWND activeMenuRoot = PinContextMenu::instance().activeRootHwnd();
    const UINT swpFlags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;

    int visibleSlotCount = 0;
    for (const auto& [ownerHwnd, entry] : m_entries) {
        if (!entry.visible || !ownerHwnd || !IsWindow(ownerHwnd) || !IsWindowVisible(ownerHwnd)) continue;
        visibleSlotCount += entry.usingRoundedRing ? 1 : 4;
    }
    if (visibleSlotCount <= 0) return;

    // 跨帯预处理：若某张贴图刚刚在置顶 / 非置顶之间切换，先将其 chrome slot 同步切帯再统一紧锚，避免 DeferWindowPos 跨帯失效
    for (auto& [ownerHwnd, entry] : m_entries) {
        if (!entry.visible || !ownerHwnd || !IsWindow(ownerHwnd) || !IsWindowVisible(ownerHwnd)) continue;
        if (entry.usingRoundedRing) {
            syncSlotBandWithOwner(entry.roundedRing.hwnd, ownerHwnd);
        } else {
            for (const auto& slot : entry.strips) {
                syncSlotBandWithOwner(slot.hwnd, ownerHwnd);
            }
        }
    }

    HDWP hdwp = BeginDeferWindowPos(visibleSlotCount);
    for (auto& [ownerHwnd, entry] : m_entries) {
        if (!entry.visible || !ownerHwnd || !IsWindow(ownerHwnd) || !IsWindowVisible(ownerHwnd)) continue;
        const HWND insertAfter = resolveInsertAfter(ownerHwnd, activeMenuRoot);
        auto placeSlot = [&](HWND chromeHwnd) {
            if (!chromeHwnd || !IsWindow(chromeHwnd)) return;
            if (hdwp) {
                hdwp = DeferWindowPos(hdwp, chromeHwnd, insertAfter, 0, 0, 0, 0, swpFlags);
            } else {
                SetWindowPos(chromeHwnd, insertAfter, 0, 0, 0, 0, swpFlags);
            }
        };
        if (entry.usingRoundedRing) {
            placeSlot(entry.roundedRing.hwnd);
        } else {
            for (const auto& slot : entry.strips) {
                placeSlot(slot.hwnd);
            }
        }
    }
    if (hdwp) {
        EndDeferWindowPos(hdwp);
    }
}

bool PinBorderChromeWindow::ensureClassRegistered() noexcept {
    if (s_classRegistered) return true;
    HINSTANCE hInst = currentModuleInstance();
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = wndProc;
    wc.hInstance = hInst;
    wc.lpszClassName = kBorderChromeWndClass;
    if (!RegisterClassExW(&wc) && GetLastError() == ERROR_CLASS_ALREADY_EXISTS) {
        UnregisterClassW(kBorderChromeWndClass, hInst);
        RegisterClassExW(&wc);
    }
    s_classRegistered = true;
    return true;
}

void PinBorderChromeWindow::applyCaptureExclusion(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return;
    if (SetWindowDisplayAffinity(hwnd, kWdaExcludeFromCapture) != FALSE) {
        m_captureExcluded = true;
    }
}

bool PinBorderChromeWindow::ensureLayerWindow(LayerSlot& slot) noexcept {
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        return true;
    }
    if (!ensureClassRegistered()) return false;
    HINSTANCE hInst = currentModuleInstance();
    slot.hwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kBorderChromeWndClass,
        L"",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!slot.hwnd) {
        return false;
    }
    SetPropW(slot.hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    applyCaptureExclusion(slot.hwnd);
    return true;
}

bool PinBorderChromeWindow::ensureLayerSurface(LayerSlot& slot, int w, int h) noexcept {
    const int safeW = (std::max)(1, w);
    const int safeH = (std::max)(1, h);
    if (slot.memDc && slot.dib && slot.bits && slot.w == safeW && slot.h == safeH) {
        return true;
    }
    releaseLayerSurface(slot);
    HDC screenDc = GetDC(nullptr);
    slot.memDc = CreateCompatibleDC(screenDc);
    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = safeW;
    bmi.bmiHeader.biHeight = -safeH;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    void* bits = nullptr;
    slot.dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, screenDc);
    if (!slot.memDc || !slot.dib || !bits) {
        releaseLayerSurface(slot);
        return false;
    }
    slot.oldBmp = SelectObject(slot.memDc, slot.dib);
    slot.bits = bits;
    slot.w = safeW;
    slot.h = safeH;
    return true;
}

void PinBorderChromeWindow::releaseLayerSurface(LayerSlot& slot) noexcept {
    if (slot.memDc) {
        if (slot.oldBmp) {
            SelectObject(slot.memDc, slot.oldBmp);
            slot.oldBmp = nullptr;
        }
        DeleteDC(slot.memDc);
        slot.memDc = nullptr;
    }
    if (slot.dib) {
        DeleteObject(slot.dib);
        slot.dib = nullptr;
    }
    slot.bits = nullptr;
    slot.w = 0;
    slot.h = 0;
}

void PinBorderChromeWindow::hideSlot(LayerSlot& slot) noexcept {
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        ShowWindow(slot.hwnd, SW_HIDE);
    }
    slot.screenRect = {};
    releaseLayerSurface(slot);
}

void PinBorderChromeWindow::destroySlot(LayerSlot& slot) noexcept {
    hideSlot(slot);
    if (slot.hwnd && IsWindow(slot.hwnd)) {
        DestroyWindow(slot.hwnd);
    }
    slot.hwnd = nullptr;
}

void PinBorderChromeWindow::hideEntry(PinChromeEntry& entry) noexcept {
    entry.visible = false;
    entry.pinScreenRect = {};
    for (auto& slot : entry.strips) {
        hideSlot(slot);
    }
    hideSlot(entry.roundedRing);
}

void PinBorderChromeWindow::destroyEntry(PinChromeEntry& entry) noexcept {
    entry.visible = false;
    entry.pinScreenRect = {};
    for (auto& slot : entry.strips) {
        destroySlot(slot);
    }
    destroySlot(entry.roundedRing);
}

void PinBorderChromeWindow::pruneDeadOwners() noexcept {
    for (auto it = m_entries.begin(); it != m_entries.end(); ) {
        if (!it->first || !IsWindow(it->first)) {
            if (m_lastOwnerHwnd == it->first) {
                m_lastOwnerHwnd = nullptr;
            }
            destroyEntry(it->second);
            it = m_entries.erase(it);
        } else {
            ++it;
        }
    }
}

void PinBorderChromeWindow::paintEdgePixelBand(
    LayerSlot& slot,
    const RECT& stripRect,
    const RECT& pinRect,
    float strokeWidthPx,
    float glowPx,
    float glowIntensity,
    float shadowRadiusPx,
    float shadowIntensity,
    float dpiScale,
    bool isDarkTheme,
    const D2D1_COLOR_F& col) noexcept {
    const int W = stripRect.right - stripRect.left;
    const int H = stripRect.bottom - stripRect.top;
    if (W <= 0 || H <= 0 || !ensureLayerSurface(slot, W, H)) return;

    auto* dst = static_cast<uint8_t*>(slot.bits);
    const float pinL = static_cast<float>(pinRect.left);
    const float pinT = static_cast<float>(pinRect.top);
    const float pinR = static_cast<float>(pinRect.right);
    const float pinB = static_cast<float>(pinRect.bottom);
    const float baseL = static_cast<float>(stripRect.left);
    const float baseT = static_cast<float>(stripRect.top);
    const float gravOffsetY = 1.5f * std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float shPinT = pinT + gravOffsetY;
    const float shPinB = pinB + gravOffsetY;

    for (int y = 0; y < H; ++y) {
        const float sy = baseT + static_cast<float>(y) + 0.5f;
        const float dy = (std::max)(0.0f, (std::max)(pinT - sy, sy - pinB));
        const float sdy = (std::max)(0.0f, (std::max)(shPinT - sy, sy - shPinB));
        uint8_t* row = dst + static_cast<size_t>(y) * static_cast<size_t>(W) * 4u;
        for (int x = 0; x < W; ++x) {
            const float sx = baseL + static_cast<float>(x) + 0.5f;
            const float dx = (std::max)(0.0f, (std::max)(pinL - sx, sx - pinR));
            const float dist = (dx > 0.0f && dy > 0.0f) ? std::hypot(dx, dy) : (dx + dy);
            const float shDist = (dx > 0.0f && sdy > 0.0f) ? std::hypot(dx, sdy) : (dx + sdy);
            writeOpticalChromePixel(
                row + static_cast<size_t>(x) * 4u,
                dist, shDist, strokeWidthPx, glowPx, glowIntensity,
                shadowRadiusPx, shadowIntensity, col, 1.0f, isDarkTheme);
        }
    }
}

void PinBorderChromeWindow::paintRoundedRing(
    LayerSlot& slot,
    const RECT& ringRect,
    const RECT& pinRect,
    float cornerRadiusPx,
    float strokeWidthPx,
    float glowPx,
    float glowIntensity,
    float shadowRadiusPx,
    float shadowIntensity,
    float dpiScale,
    bool isDarkTheme,
    const D2D1_COLOR_F& col) noexcept {
    const int W = ringRect.right - ringRect.left;
    const int H = ringRect.bottom - ringRect.top;
    if (W <= 0 || H <= 0 || !ensureLayerSurface(slot, W, H)) return;

    auto* dst = static_cast<uint8_t*>(slot.bits);
    std::memset(dst, 0, static_cast<size_t>(W) * static_cast<size_t>(H) * 4u);

    const float pinW = static_cast<float>(pinRect.right - pinRect.left);
    const float pinH = static_cast<float>(pinRect.bottom - pinRect.top);
    const float hw = pinW * 0.5f;
    const float hh = pinH * 0.5f;
    const float cx = static_cast<float>(pinRect.left) + hw;
    const float cy = static_cast<float>(pinRect.top) + hh;
    const float gravOffsetY = 1.5f * std::clamp(dpiScale > 0.0f ? dpiScale : 1.0f, 1.0f, 4.0f);
    const float shCy = cy + gravOffsetY;
    const float r = std::clamp(cornerRadiusPx, 1.0f, (std::min)(hw, hh));
    const float innerHw = (std::max)(0.0f, hw - r);
    const float innerHh = (std::max)(0.0f, hh - r);
    const float baseL = static_cast<float>(ringRect.left);
    const float baseT = static_cast<float>(ringRect.top);

    for (int y = 0; y < H; ++y) {
        const float sy = baseT + static_cast<float>(y) + 0.5f;
        const float qy = std::abs(sy - cy) - innerHh;
        const float sqy = std::abs(sy - shCy) - innerHh;
        uint8_t* row = dst + static_cast<size_t>(y) * static_cast<size_t>(W) * 4u;
        for (int x = 0; x < W; ++x) {
            const float sx = baseL + static_cast<float>(x) + 0.5f;
            const float qx = std::abs(sx - cx) - innerHw;
            const float outX = (std::max)(qx, 0.0f);
            const float outY = (std::max)(qy, 0.0f);
            const float sd = std::hypot(outX, outY) + (std::min)((std::max)(qx, qy), 0.0f) - r;
            if (sd <= 0.0f) continue;

            const float shOutY = (std::max)(sqy, 0.0f);
            const float shSd = (std::max)(0.0f, std::hypot(outX, shOutY) + (std::min)((std::max)(qx, sqy), 0.0f) - r);
            writeOpticalChromePixel(
                row + static_cast<size_t>(x) * 4u,
                sd, shSd, strokeWidthPx, glowPx, glowIntensity,
                shadowRadiusPx, shadowIntensity, col, 1.0f, isDarkTheme);
        }
    }
}

void PinBorderChromeWindow::presentSlot(LayerSlot& slot, HWND ownerHwnd, const RECT& screenRect) noexcept {
    if (!slot.hwnd || !IsWindow(slot.hwnd) || !slot.memDc || !slot.dib) return;
    slot.screenRect = screenRect;
    POINT ptSrc{0, 0};
    POINT ptDst{screenRect.left, screenRect.top};
    SIZE wndSz{slot.w, slot.h};
    BLENDFUNCTION bf{};
    bf.BlendOp = AC_SRC_OVER;
    bf.SourceConstantAlpha = 255;
    bf.AlphaFormat = AC_SRC_ALPHA;
    UpdateLayeredWindow(slot.hwnd, nullptr, &ptDst, &wndSz, slot.memDc, &ptSrc, 0, &bf, ULW_ALPHA);

    // 零常驻 CPU 像素缓冲：DWM 已托管分层表面纹理，立即释放 CPU 侧 DIB/DC，10 张贴图同时常驻 0 KB RAM
    const int presentW = slot.w;
    const int presentH = slot.h;
    releaseLayerSurface(slot);

    if (!m_suspendedForCapture) {
        syncSlotBandWithOwner(slot.hwnd, ownerHwnd);
        const HWND insertAfter = resolveInsertAfter(
            ownerHwnd, PinContextMenu::instance().activeRootHwnd());
        SetWindowPos(slot.hwnd, insertAfter,
                     screenRect.left, screenRect.top, presentW, presentH,
                     SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

void PinBorderChromeWindow::renderStripMode(PinChromeEntry& entry, const PinBorderChromeRequest& req) {
    hideSlot(entry.roundedRing);
    entry.usingRoundedRing = false;

    const float safeScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(req.strokeWidthPx, 0.0f, 6.0f * safeScale);
    const float effGlowPx = resolveEffectiveGlowPx(req.glowPx, safeScale);
    const float effShadowPx = resolveEffectiveShadowRadiusPx(req.shadowRadiusPx, req.shadowIntensity, safeScale);
    const float extent = computeRequiredBandExtentPx(
        safeStroke, effGlowPx, req.glowIntensity, effShadowPx, req.shadowIntensity, safeScale);
    const auto geom = computeStripGeometry(req.pinScreenRect, safeStroke, safeScale, extent);
    entry.bandPx = geom.bandPx;

    const float op = std::clamp(req.opacityScale, 0.1f, 1.0f);
    D2D1_COLOR_F effCol = req.color;
    effCol.a = std::clamp(effCol.a * op, 0.0f, 1.0f);
    const float effGlowIntensity = std::clamp(req.glowIntensity * op, 0.0f, 1.0f);
    const float effShadowIntensity = std::clamp(req.shadowIntensity * op, 0.0f, 1.0f);

    for (size_t i = 0; i < entry.strips.size(); ++i) {
        if (!ensureLayerWindow(entry.strips[i])) continue;
        paintEdgePixelBand(
            entry.strips[i], geom.strips[i], req.pinScreenRect,
            safeStroke, effGlowPx, effGlowIntensity,
            effShadowPx, effShadowIntensity, safeScale, req.isDarkTheme, effCol);
        presentSlot(entry.strips[i], req.ownerHwnd, geom.strips[i]);
    }
}

void PinBorderChromeWindow::renderRoundedRingMode(PinChromeEntry& entry, const PinBorderChromeRequest& req) {
    for (auto& slot : entry.strips) {
        hideSlot(slot);
    }
    entry.usingRoundedRing = true;

    const float safeScale = std::clamp(req.dpiScale > 0.0f ? req.dpiScale : 1.0f, 1.0f, 4.0f);
    const float safeStroke = std::clamp(req.strokeWidthPx, 0.0f, 6.0f * safeScale);
    const float effGlowPx = resolveEffectiveGlowPx(req.glowPx, safeScale);
    const float effShadowPx = resolveEffectiveShadowRadiusPx(req.shadowRadiusPx, req.shadowIntensity, safeScale);
    const float extent = computeRequiredBandExtentPx(
        safeStroke, effGlowPx, req.glowIntensity, effShadowPx, req.shadowIntensity, safeScale);
    const int band = (std::max)(4, static_cast<int>(std::ceil(extent)));
    entry.bandPx = band;

    const RECT ringRect{
        req.pinScreenRect.left - band,
        req.pinScreenRect.top - band,
        req.pinScreenRect.right + band,
        req.pinScreenRect.bottom + band
    };
    const float op = std::clamp(req.opacityScale, 0.1f, 1.0f);
    D2D1_COLOR_F effCol = req.color;
    effCol.a = std::clamp(effCol.a * op, 0.0f, 1.0f);
    const float effGlowIntensity = std::clamp(req.glowIntensity * op, 0.0f, 1.0f);
    const float effShadowIntensity = std::clamp(req.shadowIntensity * op, 0.0f, 1.0f);

    if (ensureLayerWindow(entry.roundedRing)) {
        paintRoundedRing(
            entry.roundedRing, ringRect, req.pinScreenRect,
            req.cornerRadiusPx, safeStroke, effGlowPx, effGlowIntensity,
            effShadowPx, effShadowIntensity, safeScale, req.isDarkTheme, effCol);
        presentSlot(entry.roundedRing, req.ownerHwnd, ringRect);
    }
}

void PinBorderChromeWindow::showOrUpdate(const PinBorderChromeRequest& req) {
    pruneDeadOwners();

    const bool hasAnyVisibleEffect =
        (req.strokeWidthPx > 0.05f && req.color.a > 0.002f) ||
        (req.glowIntensity > 0.002f && req.color.a > 0.002f) ||
        (req.shadowIntensity > 0.002f);
    if (!req.ownerHwnd || !IsWindow(req.ownerHwnd) || !IsWindowVisible(req.ownerHwnd) ||
        !hasAnyVisibleEffect ||
        req.pinScreenRect.right <= req.pinScreenRect.left ||
        req.pinScreenRect.bottom <= req.pinScreenRect.top) {
        hideIfOwnedBy(req.ownerHwnd);
        return;
    }

    auto& entry = m_entries[req.ownerHwnd];
    entry.ownerHwnd = req.ownerHwnd;
    m_lastOwnerHwnd = req.ownerHwnd;

    const int newW = req.pinScreenRect.right - req.pinScreenRect.left;
    const int newH = req.pinScreenRect.bottom - req.pinScreenRect.top;
    const int oldW = entry.pinScreenRect.right - entry.pinScreenRect.left;
    const int oldH = entry.pinScreenRect.bottom - entry.pinScreenRect.top;
    const bool wantRounded = (req.cornerRadiusPx > 0.5f && newW <= 1024 && newH <= 1024);

    // 零重绘快路径：同宿主、同尺寸、同光学样式仅平移（或重复刷新）时，直接原子更新位置与安全相对 Z-Order
    if (entry.visible &&
        entry.usingRoundedRing == wantRounded &&
        newW == oldW && newH == oldH &&
        std::abs(entry.dpiScale - req.dpiScale) <= 0.005f &&
        std::abs(entry.strokeWidthPx - req.strokeWidthPx) <= 0.05f &&
        std::abs(entry.cornerRadiusPx - req.cornerRadiusPx) <= 0.25f &&
        std::abs(entry.opacityScale - req.opacityScale) <= 0.01f &&
        std::abs(entry.glowPx - req.glowPx) <= 0.1f &&
        std::abs(entry.glowIntensity - req.glowIntensity) <= 0.008f &&
        std::abs(entry.shadowRadiusPx - req.shadowRadiusPx) <= 0.1f &&
        std::abs(entry.shadowIntensity - req.shadowIntensity) <= 0.008f &&
        entry.isDarkTheme == req.isDarkTheme &&
        sameColor(entry.color, req.color)) {
        syncOwnerPosition(req.ownerHwnd, req.pinScreenRect);
        return;
    }

    entry.pinScreenRect = req.pinScreenRect;
    entry.dpiScale = req.dpiScale;
    entry.strokeWidthPx = req.strokeWidthPx;
    entry.cornerRadiusPx = req.cornerRadiusPx;
    entry.opacityScale = req.opacityScale;
    entry.glowPx = req.glowPx;
    entry.glowIntensity = req.glowIntensity;
    entry.shadowRadiusPx = req.shadowRadiusPx;
    entry.shadowIntensity = req.shadowIntensity;
    entry.isDarkTheme = req.isDarkTheme;
    entry.color = req.color;
    entry.visible = true;

    if (wantRounded) {
        renderRoundedRingMode(entry, req);
    } else {
        renderStripMode(entry, req);
    }
}

void PinBorderChromeWindow::syncOwnerPosition(HWND ownerHwnd, const RECT& pinScreenRect) {
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end() || !it->second.visible) {
        return;
    }
    auto& entry = it->second;
    const int newW = pinScreenRect.right - pinScreenRect.left;
    const int newH = pinScreenRect.bottom - pinScreenRect.top;
    const int oldW = entry.pinScreenRect.right - entry.pinScreenRect.left;
    const int oldH = entry.pinScreenRect.bottom - entry.pinScreenRect.top;

    if (newW <= 0 || newH <= 0) {
        hideEntry(entry);
        return;
    }
    if (newW != oldW || newH != oldH) {
        PinBorderChromeRequest req{};
        req.ownerHwnd = ownerHwnd;
        req.pinScreenRect = pinScreenRect;
        req.dpiScale = entry.dpiScale;
        req.strokeWidthPx = entry.strokeWidthPx;
        req.cornerRadiusPx = entry.cornerRadiusPx;
        req.opacityScale = entry.opacityScale;
        req.glowPx = entry.glowPx;
        req.glowIntensity = entry.glowIntensity;
        req.shadowRadiusPx = entry.shadowRadiusPx;
        req.shadowIntensity = entry.shadowIntensity;
        req.isDarkTheme = entry.isDarkTheme;
        req.color = entry.color;
        showOrUpdate(req);
        return;
    }

    entry.pinScreenRect = pinScreenRect;
    const HWND insertAfter = resolveInsertAfter(
        ownerHwnd, PinContextMenu::instance().activeRootHwnd());
    const UINT swpFlags = SWP_NOSIZE | SWP_NOACTIVATE | (m_suspendedForCapture ? 0u : SWP_SHOWWINDOW);
    if (entry.usingRoundedRing) {
        if (entry.roundedRing.hwnd && IsWindow(entry.roundedRing.hwnd)) {
            syncSlotBandWithOwner(entry.roundedRing.hwnd, ownerHwnd);
            const RECT ringRect{
                pinScreenRect.left - entry.bandPx,
                pinScreenRect.top - entry.bandPx,
                pinScreenRect.right + entry.bandPx,
                pinScreenRect.bottom + entry.bandPx
            };
            entry.roundedRing.screenRect = ringRect;
            SetWindowPos(entry.roundedRing.hwnd, insertAfter,
                         ringRect.left, ringRect.top, 0, 0, swpFlags);
        }
        return;
    }

    for (const auto& slot : entry.strips) {
        syncSlotBandWithOwner(slot.hwnd, ownerHwnd);
    }
    const auto geom = computeStripGeometry(
        pinScreenRect, entry.strokeWidthPx, entry.dpiScale, static_cast<float>(entry.bandPx));
    HDWP hdwp = BeginDeferWindowPos(4);
    for (size_t i = 0; i < entry.strips.size(); ++i) {
        entry.strips[i].screenRect = geom.strips[i];
        if (!entry.strips[i].hwnd || !IsWindow(entry.strips[i].hwnd)) continue;
        if (hdwp) {
            hdwp = DeferWindowPos(
                hdwp, entry.strips[i].hwnd, insertAfter,
                geom.strips[i].left, geom.strips[i].top, 0, 0, swpFlags);
        } else {
            SetWindowPos(
                entry.strips[i].hwnd, insertAfter,
                geom.strips[i].left, geom.strips[i].top, 0, 0, swpFlags);
        }
    }
    if (hdwp) {
        EndDeferWindowPos(hdwp);
    }
}

void PinBorderChromeWindow::hideIfOwnedBy(HWND ownerHwnd) noexcept {
    if (!ownerHwnd) return;
    auto it = m_entries.find(ownerHwnd);
    if (it != m_entries.end()) {
        hideEntry(it->second);
    }
    if (m_lastOwnerHwnd == ownerHwnd) {
        m_lastOwnerHwnd = nullptr;
        for (const auto& [h, e] : m_entries) {
            if (e.visible) {
                m_lastOwnerHwnd = h;
                break;
            }
        }
    }
}

void PinBorderChromeWindow::removeOwner(HWND ownerHwnd) noexcept {
    if (!ownerHwnd) return;
    auto it = m_entries.find(ownerHwnd);
    if (it != m_entries.end()) {
        destroyEntry(it->second);
        m_entries.erase(it);
    }
    if (m_lastOwnerHwnd == ownerHwnd) {
        m_lastOwnerHwnd = nullptr;
        for (const auto& [h, e] : m_entries) {
            if (e.visible) {
                m_lastOwnerHwnd = h;
                break;
            }
        }
    }
}

void PinBorderChromeWindow::hide() noexcept {
    m_lastOwnerHwnd = nullptr;
    m_suspendedForCapture = false;
    for (auto& [h, entry] : m_entries) {
        (void)h;
        hideEntry(entry);
    }
}

void PinBorderChromeWindow::shutdown() noexcept {
    m_lastOwnerHwnd = nullptr;
    m_suspendedForCapture = false;
    for (auto& [h, entry] : m_entries) {
        (void)h;
        destroyEntry(entry);
    }
    m_entries.clear();
    if (s_classRegistered) {
        UnregisterClassW(kBorderChromeWndClass, currentModuleInstance());
        s_classRegistered = false;
    }
}

void PinBorderChromeWindow::suspendForCapture() noexcept {
    if (m_captureExcluded || m_suspendedForCapture || !isVisible()) {
        return;
    }
    m_suspendedForCapture = true;
    for (auto& [h, entry] : m_entries) {
        (void)h;
        if (!entry.visible) continue;
        if (entry.usingRoundedRing) {
            if (entry.roundedRing.hwnd && IsWindow(entry.roundedRing.hwnd)) {
                ShowWindow(entry.roundedRing.hwnd, SW_HIDE);
            }
        } else {
            for (auto& slot : entry.strips) {
                if (slot.hwnd && IsWindow(slot.hwnd)) {
                    ShowWindow(slot.hwnd, SW_HIDE);
                }
            }
        }
    }
}

void PinBorderChromeWindow::resumeAfterCapture() noexcept {
    if (!m_suspendedForCapture) {
        return;
    }
    m_suspendedForCapture = false;
    const HWND activeMenuRoot = PinContextMenu::instance().activeRootHwnd();
    for (auto& [ownerHwnd, entry] : m_entries) {
        if (!entry.visible || !ownerHwnd || !IsWindow(ownerHwnd) || !IsWindowVisible(ownerHwnd)) {
            continue;
        }
        const HWND insertAfter = resolveInsertAfter(ownerHwnd, activeMenuRoot);
        if (entry.usingRoundedRing) {
            if (entry.roundedRing.hwnd && IsWindow(entry.roundedRing.hwnd)) {
                syncSlotBandWithOwner(entry.roundedRing.hwnd, ownerHwnd);
                SetWindowPos(entry.roundedRing.hwnd, insertAfter, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        } else {
            for (auto& slot : entry.strips) {
                if (slot.hwnd && IsWindow(slot.hwnd)) {
                    syncSlotBandWithOwner(slot.hwnd, ownerHwnd);
                    SetWindowPos(slot.hwnd, insertAfter, 0, 0, 0, 0,
                                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
                }
            }
        }
    }
}

bool PinBorderChromeWindow::isVisible() const noexcept {
    if (m_suspendedForCapture) return false;
    for (const auto& [h, entry] : m_entries) {
        (void)h;
        if (entry.visible) return true;
    }
    return false;
}

bool PinBorderChromeWindow::isVisibleFor(HWND ownerHwnd) const noexcept {
    if (m_suspendedForCapture || !ownerHwnd) return false;
    auto it = m_entries.find(ownerHwnd);
    return it != m_entries.end() && it->second.visible;
}

bool PinBorderChromeWindow::isUsingRoundedRing() const noexcept {
    return isUsingRoundedRingFor(m_lastOwnerHwnd);
}

bool PinBorderChromeWindow::isUsingRoundedRingFor(HWND ownerHwnd) const noexcept {
    if (!ownerHwnd) return false;
    auto it = m_entries.find(ownerHwnd);
    return it != m_entries.end() && it->second.usingRoundedRing;
}

bool PinBorderChromeWindow::isChromeWindow(HWND hwnd) const noexcept {
    if (!hwnd) return false;
    for (const auto& [h, entry] : m_entries) {
        (void)h;
        if (entry.roundedRing.hwnd == hwnd) return true;
        for (const auto& slot : entry.strips) {
            if (slot.hwnd == hwnd) return true;
        }
    }
    return false;
}

size_t PinBorderChromeWindow::visibleOwnerCountForTest() const noexcept {
    if (m_suspendedForCapture) return 0;
    size_t count = 0;
    for (const auto& [h, entry] : m_entries) {
        (void)h;
        if (entry.visible) ++count;
    }
    return count;
}

HWND PinBorderChromeWindow::activeWindowForTest(int stripIndex) const noexcept {
    return activeWindowForOwnerForTest(m_lastOwnerHwnd, stripIndex);
}

HWND PinBorderChromeWindow::activeWindowForOwnerForTest(HWND ownerHwnd, int stripIndex) const noexcept {
    if (!ownerHwnd) return nullptr;
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end() || !it->second.visible) return nullptr;
    const auto& entry = it->second;
    if (entry.usingRoundedRing) return entry.roundedRing.hwnd;
    if (stripIndex < 0 || stripIndex >= 4) return nullptr;
    return entry.strips[static_cast<size_t>(stripIndex)].hwnd;
}

RECT PinBorderChromeWindow::activeStripRectForTest(int stripIndex) const noexcept {
    return activeStripRectForOwnerForTest(m_lastOwnerHwnd, stripIndex);
}

RECT PinBorderChromeWindow::activeStripRectForOwnerForTest(HWND ownerHwnd, int stripIndex) const noexcept {
    if (!ownerHwnd) return {};
    auto it = m_entries.find(ownerHwnd);
    if (it == m_entries.end() || !it->second.visible) return {};
    const auto& entry = it->second;
    if (entry.usingRoundedRing) return entry.roundedRing.screenRect;
    if (stripIndex < 0 || stripIndex >= 4) return {};
    return entry.strips[static_cast<size_t>(stripIndex)].screenRect;
}

LRESULT CALLBACK PinBorderChromeWindow::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_NCHITTEST:
            return HTTRANSPARENT;
        default:
            return DefWindowProcW(hwnd, msg, wParam, lParam);
    }
}

} // namespace tools3000::capture
