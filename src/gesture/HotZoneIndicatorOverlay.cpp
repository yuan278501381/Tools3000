#include "gesture/HotZoneIndicatorOverlay.h"

#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <cmath>
#include <cstdint>

namespace tools3000::gesture {

namespace {

constexpr UINT kMsgSyncIndicator = WM_APP + 0x41;
constexpr UINT_PTR kPulseTimerId = 1u;
constexpr UINT kPulseDurationMs = 150u;

float sdfRoundedBox(float px, float py, float halfW, float halfH, float radius) noexcept {
    const float qx = std::abs(px) - (halfW - radius);
    const float qy = std::abs(py) - (halfH - radius);
    const float ox = (std::max)(qx, 0.0f);
    const float oy = (std::max)(qy, 0.0f);
    return std::sqrt(ox * ox + oy * oy) + (std::min)((std::max)(qx, qy), 0.0f) - radius;
}

uint8_t toByte(float v) noexcept {
    const int iv = static_cast<int>(std::lround(std::clamp(v, 0.0f, 1.0f) * 255.0f));
    return static_cast<uint8_t>(std::clamp(iv, 0, 255));
}

}  // namespace

HotZoneIndicatorOverlay& HotZoneIndicatorOverlay::instance() {
    static HotZoneIndicatorOverlay inst;
    return inst;
}

HotZoneIndicatorOverlay::~HotZoneIndicatorOverlay() {
    shutdown();
}

void HotZoneIndicatorOverlay::ensureThreadStarted() {
    if (m_threadRunning.load(std::memory_order_acquire)) {
        return;
    }
    std::lock_guard lock(m_mutex);
    if (m_threadRunning.load(std::memory_order_acquire)) {
        return;
    }
    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {
        return;
    }
    m_threadRunning.store(true, std::memory_order_release);
    m_uiThread = std::jthread([this, readyEvent]() {
        uiThreadMain(readyEvent);
    });
    WaitForSingleObject(readyEvent, 2000);
    CloseHandle(readyEvent);
}

void HotZoneIndicatorOverlay::showAt(HotZone zone, const RECT& physRect, double dpiScale) {
    if (zone == HotZone::None || physRect.right <= physRect.left || physRect.bottom <= physRect.top) {
        hide();
        return;
    }
    ensureThreadStarted();
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd) {
        return;
    }
    bool changed = false;
    {
        std::lock_guard lock(m_mutex);
        if (!m_desired.visible ||
            m_desired.zone != zone ||
            m_desired.rect.left != physRect.left ||
            m_desired.rect.top != physRect.top ||
            m_desired.rect.right != physRect.right ||
            m_desired.rect.bottom != physRect.bottom ||
            std::abs(m_desired.dpiScale - dpiScale) > 0.01) {
            m_desired.visible = true;
            m_desired.zone = zone;
            m_desired.rect = physRect;
            m_desired.dpiScale = (dpiScale > 0.25 && dpiScale < 8.0) ? dpiScale : 1.0;
            ++m_desired.generation;
            changed = true;
        }
    }
    if (changed) {
        PostMessageW(hwnd, kMsgSyncIndicator, 0, 0);
    }
}

void HotZoneIndicatorOverlay::pulseTrigger() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd) {
        return;
    }
    bool needNotify = false;
    {
        std::lock_guard lock(m_mutex);
        if (m_desired.visible) {
            m_desired.pulsed = true;
            ++m_desired.generation;
            needNotify = true;
        }
    }
    if (needNotify) {
        PostMessageW(hwnd, kMsgSyncIndicator, 1, 0);
    }
}

void HotZoneIndicatorOverlay::hide() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    bool changed = false;
    {
        std::lock_guard lock(m_mutex);
        if (m_desired.visible || m_desired.pulsed) {
            m_desired.visible = false;
            m_desired.pulsed = false;
            m_desired.zone = HotZone::None;
            ++m_desired.generation;
            changed = true;
        }
    }
    m_visible.store(false, std::memory_order_release);
    if (changed && hwnd) {
        PostMessageW(hwnd, kMsgSyncIndicator, 0, 0);
    }
}

void HotZoneIndicatorOverlay::reloadThemeColors() {
    m_themeDirty.store(true, std::memory_order_release);
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (hwnd && m_visible.load(std::memory_order_acquire)) {
        PostMessageW(hwnd, kMsgSyncIndicator, 0, 0);
    }
}

void HotZoneIndicatorOverlay::shutdown() {
    if (!m_threadRunning.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    {
        std::lock_guard lock(m_mutex);
        m_desired.visible = false;
        m_desired.pulsed = false;
        m_desired.zone = HotZone::None;
        ++m_desired.generation;
    }
    m_visible.store(false, std::memory_order_release);
    const DWORD tid = m_uiThreadId.load(std::memory_order_acquire);
    if (tid != 0) {
        PostThreadMessageW(tid, WM_QUIT, 0, 0);
    }
    if (m_uiThread.joinable()) {
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_uiThread, 2000);
    }
    m_hwnd.store(nullptr, std::memory_order_release);
    m_uiThreadId.store(0, std::memory_order_release);
}

void HotZoneIndicatorOverlay::uiThreadMain(HANDLE readyEvent) {
    m_uiThreadId.store(GetCurrentThreadId(), std::memory_order_release);

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = windowProc;
    wc.hInstance = hInst;
    wc.lpszClassName = kWindowClassName;
    RegisterClassExW(&wc);

    constexpr DWORD kExStyle =
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
    HWND hwnd = CreateWindowExW(
        kExStyle,
        kWindowClassName,
        L"Tools3000 HotZone Indicator",
        WS_POPUP,
        0, 0, 16, 16,
        nullptr, nullptr, hInst, this);

    if (hwnd) {
        SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        m_hwnd.store(hwnd, std::memory_order_release);
    } else {
        LOG_WARN("HotZoneIndicatorOverlay: failed to create layered indicator window, err={}", GetLastError());
    }

    SetEvent(readyEvent);

    if (!hwnd) {
        m_threadRunning.store(false, std::memory_order_release);
        m_uiThreadId.store(0, std::memory_order_release);
        return;
    }

    MSG msg{};
    while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }

    if (IsWindow(hwnd)) {
        KillTimer(hwnd, kPulseTimerId);
        DestroyWindow(hwnd);
    }
    m_hwnd.store(nullptr, std::memory_order_release);
    m_visible.store(false, std::memory_order_release);
    m_uiThreadId.store(0, std::memory_order_release);
}

void HotZoneIndicatorOverlay::applyDesiredStateOnUiThread() {
    HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || !IsWindow(hwnd)) {
        return;
    }

    DesiredState target{};
    {
        std::lock_guard lock(m_mutex);
        target = m_desired;
    }

    if (m_themeDirty.exchange(false, std::memory_order_acq_rel)) {
        const auto rgb = tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
        m_accentR = rgb.r;
        m_accentG = rgb.g;
        m_accentB = rgb.b;
        const std::string theme = tools3000::core::ConfigManager::instance().get<std::string>("/general/theme", "system");
        if (theme == "dark") {
            m_isDarkTheme = true;
        } else if (theme == "light") {
            m_isDarkTheme = false;
        } else {
            m_isDarkTheme = tools3000::core::WinUtils::isSystemDarkMode();
        }
        m_applied.generation = 0;  // 强制重绘新强调色
    }

    if (!target.visible) {
        KillTimer(hwnd, kPulseTimerId);
        if (IsWindowVisible(hwnd)) {
            ShowWindow(hwnd, SW_HIDE);
        }
        m_visible.store(false, std::memory_order_release);
        m_applied = target;
        return;
    }

    const int width = (std::max)(1, static_cast<int>(target.rect.right - target.rect.left));
    const int height = (std::max)(1, static_cast<int>(target.rect.bottom - target.rect.top));

    if (target.generation != m_applied.generation) {
        renderLayeredSurface(hwnd, target.zone, width, height, target.dpiScale, target.pulsed);
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            target.rect.left,
            target.rect.top,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER);
        m_visible.store(true, std::memory_order_release);
        if (target.pulsed) {
            SetTimer(hwnd, kPulseTimerId, kPulseDurationMs, nullptr);
        }
        m_applied = target;
    }
}

void HotZoneIndicatorOverlay::renderLayeredSurface(
    HWND hwnd, HotZone zone, int width, int height, double dpiScale, bool pulsed) {
    HDC screenDc = GetDC(nullptr);
    if (!screenDc) {
        return;
    }
    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) {
        ReleaseDC(nullptr, screenDc);
        return;
    }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;  // top-down ARGB32
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(memDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (dib && bits) {
        HGDIOBJ prevBmp = SelectObject(memDc, dib);
        auto* pixels = static_cast<uint32_t*>(bits);

        const float fw = static_cast<float>(width);
        const float fh = static_cast<float>(height);
        const float halfW = fw * 0.5f;
        const float halfH = fh * 0.5f;
        const float radius = isCornerZone(zone)
            ? (std::min)(halfW, halfH) * 0.65f
            : (std::min)(halfW, halfH) * 0.92f;
        const float baseAlpha = pulsed ? 0.92f : (m_isDarkTheme ? 0.72f : 0.78f);
        const float glowBoost = pulsed ? 0.28f : 0.08f;

        // 结合主题强调色 + 轻度高亮提纯，保证深浅桌面背景下都一眼清晰而不刺眼
        const float coreR = std::clamp(m_accentR + glowBoost * (1.0f - m_accentR), 0.0f, 1.0f);
        const float coreG = std::clamp(m_accentG + glowBoost * (1.0f - m_accentG), 0.0f, 1.0f);
        const float coreB = std::clamp(m_accentB + glowBoost * (1.0f - m_accentB), 0.0f, 1.0f);
        const float rimMix = pulsed ? 0.48f : 0.26f;
        const float edgeHighlightPx = (std::max)(1.0f, static_cast<float>(dpiScale));

        for (int y = 0; y < height; ++y) {
            const float py = (static_cast<float>(y) + 0.5f) - halfH;
            for (int x = 0; x < width; ++x) {
                const float px = (static_cast<float>(x) + 0.5f) - halfW;
                const float dist = sdfRoundedBox(px, py, halfW - 0.5f, halfH - 0.5f, radius);
                const float cov = std::clamp(0.5f - dist, 0.0f, 1.0f);
                if (cov <= 0.001f) {
                    pixels[y * width + x] = 0u;
                    continue;
                }
                const float rimFactor = (dist > -edgeHighlightPx) ? rimMix : 0.0f;
                const float r = std::clamp(coreR + rimFactor * (1.0f - coreR), 0.0f, 1.0f);
                const float g = std::clamp(coreG + rimFactor * (1.0f - coreG), 0.0f, 1.0f);
                const float b = std::clamp(coreB + rimFactor * (1.0f - coreB), 0.0f, 1.0f);
                const float a = std::clamp(cov * baseAlpha, 0.0f, 1.0f);

                // Premultiplied BGRA
                const uint8_t pb = toByte(b * a);
                const uint8_t pg = toByte(g * a);
                const uint8_t pr = toByte(r * a);
                const uint8_t pa = toByte(a);
                pixels[y * width + x] =
                    (static_cast<uint32_t>(pa) << 24) |
                    (static_cast<uint32_t>(pr) << 16) |
                    (static_cast<uint32_t>(pg) << 8) |
                    static_cast<uint32_t>(pb);
            }
        }

        POINT ptSrc{0, 0};
        SIZE sz{width, height};
        BLENDFUNCTION bf{};
        bf.BlendOp = AC_SRC_OVER;
        bf.SourceConstantAlpha = 255;
        bf.AlphaFormat = AC_SRC_ALPHA;
        UpdateLayeredWindow(hwnd, screenDc, nullptr, &sz, memDc, &ptSrc, 0, &bf, ULW_ALPHA);

        SelectObject(memDc, prevBmp);
        DeleteObject(dib);
    }

    DeleteDC(memDc);
    ReleaseDC(nullptr, screenDc);
}

LRESULT CALLBACK HotZoneIndicatorOverlay::windowProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto* self = reinterpret_cast<HotZoneIndicatorOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lParam);
        self = reinterpret_cast<HotZoneIndicatorOverlay*>(cs ? cs->lpCreateParams : nullptr);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
        return TRUE;
    }

    switch (msg) {
        case WM_MOUSEACTIVATE:
            return MA_NOACTIVATE;
        case WM_NCHITTEST:
            return HTTRANSPARENT;
        case kMsgSyncIndicator:
            if (self) {
                self->applyDesiredStateOnUiThread();
            }
            return 0;
        case WM_TIMER:
            if (wParam == kPulseTimerId && self) {
                KillTimer(hwnd, kPulseTimerId);
                {
                    std::lock_guard lock(self->m_mutex);
                    if (self->m_desired.pulsed) {
                        self->m_desired.pulsed = false;
                        ++self->m_desired.generation;
                    }
                }
                self->applyDesiredStateOnUiThread();
                return 0;
            }
            break;
        default:
            break;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::gesture
