// ─────────────────────────────────────────────────────────────────────────────
// TrayIcon.cpp — 系统托盘图标实现
// ─────────────────────────────────────────────────────────────────────────────

#include "tray/TrayIcon.h"
#include "tray/TrayPlacement.h"
#include "core/Tools3000Version.h"
#include "core/logger/Logger.h"
#include "core/config/ConfigManager.h"
#include "core/config/TrayClickPolicy.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "ui/NativeUiHostClient.h"
#include <algorithm>
#include <chrono>
#include <cmath>
#include <format>
#include <thread>
#include <windowsx.h>

#ifndef GET_X_LPARAM
#define GET_X_LPARAM(lp) ((int)(short)LOWORD(lp))
#endif
#ifndef GET_Y_LPARAM
#define GET_Y_LPARAM(lp) ((int)(short)HIWORD(lp))
#endif

namespace tools3000::tray {

static void hideGpuiTrayIfConnected() {
    auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
    if (gpui.isConnected()) {
        (void)gpui.sendCommand("tray", "hide", nlohmann::json::object());
    }
}

static HICON loadThemeAppropriateIcon(UINT* outIconId = nullptr, HWND hwnd = nullptr) {
    const std::string themePref = tools3000::core::ConfigManager::instance().get<std::string>("/general/trayIconTheme", "system");
    UINT iconId = 102;
    if (themePref == "light") {
        // 浅色模式（微晶黑/曜石，高反差适配浅色任务栏）
        iconId = 103;
    } else if (themePref == "dark") {
        // 深色模式（微晶白，高反差适配深色任务栏）
        iconId = 102;
    } else if (themePref == "color") {
        // 原图彩色（基于 t-ribbon-color.svg 制作的原彩 ICO 图标）
        iconId = 104;
    } else {
        // 跟随系统（默认）：自适应当前任务栏深浅
        const bool isDark = tools3000::core::WinUtils::isSystemTaskbarDark();
        iconId = isDark ? 102 : 103;
    }
    if (outIconId) *outIconId = iconId;

    int cx = GetSystemMetrics(SM_CXSMICON);
    int cy = GetSystemMetrics(SM_CYSMICON);
    HWND hTargetWnd = FindWindowW(L"Shell_TrayWnd", nullptr);
    if (!hTargetWnd || !IsWindow(hTargetWnd)) {
        hTargetWnd = hwnd;
    }
    if (hTargetWnd && IsWindow(hTargetWnd)) {
        UINT dpi = GetDpiForWindow(hTargetWnd); // dpi-ssot: system-icon-metric
        if (dpi == 0 && hwnd && hwnd != hTargetWnd) {
            dpi = GetDpiForWindow(hwnd); // dpi-ssot: system-icon-metric
        }
        if (dpi > 0) {
            typedef int(WINAPI* PFN_GetSystemMetricsForDpi)(int, UINT);
            static auto pfnGetMetrics = (PFN_GetSystemMetricsForDpi)GetProcAddress(
                GetModuleHandleW(L"user32.dll"), "GetSystemMetricsForDpi");
            if (pfnGetMetrics) {
                cx = pfnGetMetrics(SM_CXSMICON, dpi);
                cy = pfnGetMetrics(SM_CYSMICON, dpi);
            }
        }
    }
    if (cx <= 0) cx = 16;
    if (cy <= 0) cy = 16;

    HICON hIcon = (HICON)LoadImageW(
        GetModuleHandleW(nullptr),
        MAKEINTRESOURCEW(iconId),
        IMAGE_ICON,
        cx,
        cy,
        LR_DEFAULTCOLOR | LR_SHARED
    );
    if (!hIcon) {
        hIcon = LoadIconW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(iconId));
    }
    // 若原彩图标 104 加载失败，回退至主程序图标 101 (亦为原彩)
    if (!hIcon && iconId == 104) {
        hIcon = (HICON)LoadImageW(
            GetModuleHandleW(nullptr),
            MAKEINTRESOURCEW(101),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED
        );
        if (!hIcon) {
            hIcon = LoadIconW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(101));
        }
    }
    // 回退尝试默认托盘图标 102
    if (!hIcon) {
        if (outIconId) *outIconId = 102;
        hIcon = (HICON)LoadImageW(
            GetModuleHandleW(nullptr),
            MAKEINTRESOURCEW(102),
            IMAGE_ICON,
            cx,
            cy,
            LR_DEFAULTCOLOR | LR_SHARED
        );
    }
    if (!hIcon) {
        if (outIconId) *outIconId = 101;
        hIcon = LoadIconW(GetModuleHandleW(nullptr), MAKEINTRESOURCEW(101));
    }
    if (!hIcon) {
        if (outIconId) *outIconId = 0;
        hIcon = LoadIconW(nullptr, IDI_APPLICATION);
    }
    return hIcon;
}

static HICON createBadgedUpdateIcon(HICON baseIcon, HWND hwnd, bool readyToInstall) {
    if (!baseIcon) return nullptr;

    int cx = GetSystemMetrics(SM_CXSMICON);
    int cy = GetSystemMetrics(SM_CYSMICON);
    HWND hTargetWnd = FindWindowW(L"Shell_TrayWnd", nullptr);
    if (!hTargetWnd || !IsWindow(hTargetWnd)) hTargetWnd = hwnd;
    if (hTargetWnd && IsWindow(hTargetWnd)) {
        const UINT dpi = GetDpiForWindow(hTargetWnd); // dpi-ssot: system-icon-metric
        if (dpi > 0) {
            typedef int(WINAPI* PFN_GetSystemMetricsForDpi)(int, UINT);
            static auto pfnGetMetrics = (PFN_GetSystemMetricsForDpi)GetProcAddress(
                GetModuleHandleW(L"user32.dll"), "GetSystemMetricsForDpi");
            if (pfnGetMetrics) {
                cx = pfnGetMetrics(SM_CXSMICON, dpi);
                cy = pfnGetMetrics(SM_CYSMICON, dpi);
            }
        }
    }
    cx = std::clamp(cx, 16, 64);
    cy = std::clamp(cy, 16, 64);

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = cx;
    bmi.bmiHeader.biHeight = -cy; // top-down 32bpp BGRA
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HDC screenDc = GetDC(nullptr);
    HDC memDc = CreateCompatibleDC(screenDc);
    HBITMAP colorBmp = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    HBITMAP maskBmp = CreateBitmap(cx, cy, 1, 1, nullptr);
    if (!memDc || !colorBmp || !maskBmp || !bits) {
        if (colorBmp) DeleteObject(colorBmp);
        if (maskBmp) DeleteObject(maskBmp);
        if (memDc) DeleteDC(memDc);
        if (screenDc) ReleaseDC(nullptr, screenDc);
        return nullptr;
    }

    ZeroMemory(bits, static_cast<size_t>(cx) * static_cast<size_t>(cy) * 4u);
    HGDIOBJ oldBmp = SelectObject(memDc, colorBmp);
    DrawIconEx(memDc, 0, 0, baseIcon, cx, cy, 0, nullptr, DI_NORMAL);
    SelectObject(memDc, oldBmp);

    // 在图标右上角以亚像素抗锯齿合成双态高对比角标 + 纯白描边环：
    //   - 发现新版本: 朱砂红 (#EF4444)
    //   - 已下载就绪: 翡翠绿 (#10B981) + 内部亮绿高光核心 (#34D399)
    auto* px = static_cast<uint8_t*>(bits);
    const float radiusOuter = (std::max)(3.2f, static_cast<float>(cx) * 0.24f);
    const float radiusInner = (std::max)(2.1f, radiusOuter - (std::max)(1.0f, static_cast<float>(cx) * 0.06f));
    const float radiusCore = radiusInner * 0.56f;
    const float centerX = static_cast<float>(cx) - radiusOuter - 0.5f;
    const float centerY = radiusOuter + 0.5f;
    const uint8_t dotR = readyToInstall ? 16 : 239;
    const uint8_t dotG = readyToInstall ? 185 : 68;
    const uint8_t dotB = readyToInstall ? 129 : 68;

    auto blendOver = [](uint8_t* dst, uint8_t sr, uint8_t sg, uint8_t sb, float alpha) {
        const float a = std::clamp(alpha, 0.0f, 1.0f);
        if (a <= 0.001f) return;
        const float da = static_cast<float>(dst[3]) / 255.0f;
        const float outA = a + da * (1.0f - a);
        if (outA <= 0.001f) return;
        const float dr = static_cast<float>(dst[2]);
        const float dg = static_cast<float>(dst[1]);
        const float db = static_cast<float>(dst[0]);
        dst[2] = static_cast<uint8_t>(std::clamp((sr * a + dr * da * (1.0f - a)) / outA, 0.0f, 255.0f));
        dst[1] = static_cast<uint8_t>(std::clamp((sg * a + dg * da * (1.0f - a)) / outA, 0.0f, 255.0f));
        dst[0] = static_cast<uint8_t>(std::clamp((sb * a + db * da * (1.0f - a)) / outA, 0.0f, 255.0f));
        dst[3] = static_cast<uint8_t>(std::clamp(outA * 255.0f, 0.0f, 255.0f));
    };

    for (int y = 0; y < cy; ++y) {
        for (int x = 0; x < cx; ++x) {
            const float dx = (static_cast<float>(x) + 0.5f) - centerX;
            const float dy = (static_cast<float>(y) + 0.5f) - centerY;
            const float dist = std::hypot(dx, dy);
            if (dist > radiusOuter + 0.8f) continue;
            uint8_t* cell = px + (static_cast<size_t>(y) * static_cast<size_t>(cx) + static_cast<size_t>(x)) * 4u;
            const float ringAlpha = std::clamp(radiusOuter + 0.5f - dist, 0.0f, 1.0f);
            blendOver(cell, 255, 255, 255, ringAlpha * 0.96f);
            if (dist <= radiusInner + 0.6f) {
                const float dotAlpha = std::clamp(radiusInner + 0.5f - dist, 0.0f, 1.0f);
                blendOver(cell, dotR, dotG, dotB, dotAlpha);
                if (readyToInstall && dist <= radiusCore + 0.5f) {
                    const float coreAlpha = std::clamp(radiusCore + 0.4f - dist, 0.0f, 1.0f) * 0.55f;
                    blendOver(cell, 110, 231, 183, coreAlpha);
                }
            }
        }
    }

    ICONINFO ii{};
    ii.fIcon = TRUE;
    ii.hbmMask = maskBmp;
    ii.hbmColor = colorBmp;
    HICON resultIcon = CreateIconIndirect(&ii);

    DeleteObject(colorBmp);
    DeleteObject(maskBmp);
    DeleteDC(memDc);
    ReleaseDC(nullptr, screenDc);
    return resultIcon;
}

TrayIcon::TrayIcon() {
    ensureEventSubscriptions();
}

TrayIcon::~TrayIcon() {
    uint64_t gestureSub = 0;
    uint64_t themeSub = 0;
    uint64_t updateSub = 0;
    uint64_t configSub = 0;
    {
        std::lock_guard lock(m_mutex);
        gestureSub = std::exchange(m_gesturePauseSubId, 0);
        themeSub = std::exchange(m_themeChangedSubId, 0);
        updateSub = std::exchange(m_updateStatusSubId, 0);
        configSub = std::exchange(m_configChangedSubId, 0);
        releaseBadgedIconLocked();
    }
    auto& bus = tools3000::core::EventBus::instance();
    if (gestureSub != 0) bus.unsubscribeAndWait(gestureSub);
    if (themeSub != 0) bus.unsubscribeAndWait(themeSub);
    if (updateSub != 0) bus.unsubscribeAndWait(updateSub);
    if (configSub != 0) bus.unsubscribeAndWait(configSub);
}

TrayIcon& TrayIcon::instance() {
    static TrayIcon inst;
    inst.ensureEventSubscriptions();
    return inst;
}

void TrayIcon::ensureEventSubscriptions() {
    std::lock_guard lock(m_mutex);
    auto& bus = tools3000::core::EventBus::instance();
    if (m_gesturePauseSubId == 0 ||
        bus.subscriberCount<tools3000::core::GesturePauseChangedEvent>() == 0) {
        m_gesturePauseSubId = bus.subscribe<tools3000::core::GesturePauseChangedEvent>(
            [this](const tools3000::core::GesturePauseChangedEvent& ev) {
                setGesturePaused(ev.paused);
            });
    }
    if (m_themeChangedSubId == 0 ||
        bus.subscriberCount<tools3000::core::ThemeChangedEvent>() == 0) {
        m_themeChangedSubId = bus.subscribe<tools3000::core::ThemeChangedEvent>(
            [this](const tools3000::core::ThemeChangedEvent&) {
                refreshThemeIcon();
            });
    }
    if (m_updateStatusSubId == 0 ||
        bus.subscriberCount<tools3000::core::UpdateStatusChangedEvent>() == 0) {
        m_updateStatusSubId = bus.subscribe<tools3000::core::UpdateStatusChangedEvent>(
            [this](const tools3000::core::UpdateStatusChangedEvent& ev) {
                setUpdateBadge(ev.badgeVisible, ev.readyToInstall, ev.latestVersion);
            });
    }
    if (m_configChangedSubId == 0 ||
        bus.subscriberCount<tools3000::core::ConfigChangedEvent>() == 0) {
        m_configChangedSubId = bus.subscribe<tools3000::core::ConfigChangedEvent>(
            [this](const tools3000::core::ConfigChangedEvent& ev) {
                if (ev.key == "/general/language" || ev.key == "*") {
                    refreshThemeIcon();
                }
            });
    }
}

void TrayIcon::releaseBadgedIconLocked() {
    if (m_badgedIcon) {
        DestroyIcon(m_badgedIcon);
        m_badgedIcon = nullptr;
    }
}

std::wstring TrayIcon::computeResolvedTooltipLocked() const {
    const char* verPtr = tools3000::core::UpdateChecker::currentVersion();
    const std::string curVer = (verPtr && verPtr[0] != '\0')
        ? std::string(verPtr)
        : std::string(tools3000::version::string());
    const bool isBetaBuild = tools3000::core::UpdateChecker::isPreReleaseVersion(curVer);
    const std::wstring betaTitle = isBetaBuild
        ? (L"Tools3000 v" + tools3000::core::WinUtils::utf8ToWstring(curVer) + L" [BETA]")
        : std::wstring{};

    if (m_updateAvailable) {
        const std::wstring verW = tools3000::core::WinUtils::utf8ToWstring(m_updateLatestVersion);
        if (verW.empty()) {
            const std::wstring suffix = m_updateReadyToInstall
                ? tools3000::core::trW(L" — 新版本已下载就绪，点击安装", L" - Update ready to install")
                : tools3000::core::trW(L" — 发现新版本可更新", L" - Update available");
            return (isBetaBuild ? betaTitle : L"Tools3000") + suffix;
        }
        const std::wstring suffix = m_updateReadyToInstall
            ? tools3000::core::trFmtW(L" — 新版本 {0} 已就绪，点击安装", L" - Update {0} ready to install", {verW})
            : tools3000::core::trFmtW(L" — 发现新版本 {0}，右键查看更新", L" - Update {0} available", {verW});
        return (isBetaBuild ? betaTitle : L"Tools3000") + suffix;
    }
    if (m_gesturePaused.load(std::memory_order_acquire)) {
        return (isBetaBuild ? betaTitle : L"Tools3000") +
               tools3000::core::trW(L" — 手势已暂停", L" - Gesture Paused");
    }
    if (isBetaBuild) {
        return betaTitle;
    }
    return tools3000::core::trW(L"Tools3000 — 桌面效率工具", L"Tools3000 - Desktop Utility");
}

void TrayIcon::applyResolvedIconAndTooltipLocked() {
    releaseBadgedIconLocked();
    HICON displayIcon = m_icon;
    if (m_updateAvailable && m_icon) {
        m_badgedIcon = createBadgedUpdateIcon(m_icon, m_hwnd, m_updateReadyToInstall);
        if (m_badgedIcon) {
            displayIcon = m_badgedIcon;
        }
    }
    if (displayIcon) {
        m_nid.hIcon = displayIcon;
    }

    const std::wstring tip = computeResolvedTooltipLocked();
    wcsncpy_s(m_nid.szTip, tip.c_str(), _TRUNCATE);

    if (m_created.load(std::memory_order_acquire) && m_hwnd) {
        m_nid.uFlags = NIF_ICON | NIF_TIP;
        if (!Shell_NotifyIconW(NIM_MODIFY, &m_nid)) {
            Shell_NotifyIconW(NIM_ADD, &m_nid);
        }
        m_nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    }
}

void TrayIcon::setUpdateBadge(bool badgeVisible, bool readyToInstall, const std::string& latestVersion) {
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred(
            [this, badgeVisible, readyToInstall, latestVersion]() {
                setUpdateBadge(badgeVisible, readyToInstall, latestVersion);
            });
        return;
    }
    std::lock_guard lock(m_mutex);
    m_updateAvailable = badgeVisible;
    m_updateReadyToInstall = badgeVisible && readyToInstall;
    m_updateLatestVersion = latestVersion;
    applyResolvedIconAndTooltipLocked();
}

std::wstring TrayIcon::tooltip() const {
    std::lock_guard lock(m_mutex);
    return m_nid.szTip;
}

void TrayIcon::refreshThemeIcon() {
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this]() {
            refreshThemeIcon();
        });
        return;
    }

    std::lock_guard lock(m_mutex);
    const std::wstring expectedTip = computeResolvedTooltipLocked();
    const bool tipChanged = (expectedTip != m_nid.szTip);
    if (!m_hwnd) {
        if (tipChanged) {
            wcsncpy_s(m_nid.szTip, expectedTip.c_str(), _TRUNCATE);
        }
        return;
    }
    UINT targetId = 0;
    HICON newIcon = loadThemeAppropriateIcon(&targetId, m_hwnd);
    const bool iconChanged = (newIcon && (newIcon != m_icon || targetId != m_currentIconId));
    if (iconChanged) {
        m_icon = newIcon;
        m_currentIconId = targetId;
    }
    if (iconChanged || tipChanged) {
        applyResolvedIconAndTooltipLocked();
    }
}

bool TrayIcon::create(HWND hwnd, HICON icon) {
    ensureEventSubscriptions();
    std::lock_guard lock(m_mutex);
    if (hwnd) m_hwnd = hwnd;
    if (icon) m_icon = icon;
    m_created.store(false, std::memory_order_release);

    ZeroMemory(&m_nid, sizeof(m_nid));
    m_nid.cbSize = sizeof(NOTIFYICONDATAW);
    m_nid.hWnd = m_hwnd;
    m_nid.uID = 1;
    m_nid.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
    m_nid.uCallbackMessage = WM_TRAYICON;

    // 自适应当前 Windows 系统任务栏明暗加载双态托盘图标
    if (!m_icon) {
        m_icon = loadThemeAppropriateIcon(&m_currentIconId, m_hwnd);
    }
    // 终极安全保底：若因任何系统环境原因未获取到定制图标，使用系统标准应用图标
    if (!m_icon) {
        m_icon = LoadIconW(nullptr, IDI_APPLICATION);
    }
    m_nid.hIcon = m_icon;

    const std::wstring tip = computeResolvedTooltipLocked();
    wcsncpy_s(m_nid.szTip, tip.c_str(), _TRUNCATE);

    m_nid.cbSize = sizeof(NOTIFYICONDATAW);
    // 先行清理可能存在的旧残留
    Shell_NotifyIconW(NIM_DELETE, &m_nid);

    bool added = Shell_NotifyIconW(NIM_ADD, &m_nid);
    if (!added) {
        m_nid.cbSize = NOTIFYICONDATAW_V3_SIZE;
        added = Shell_NotifyIconW(NIM_ADD, &m_nid);
    }
    if (!added) {
        m_nid.cbSize = sizeof(NOTIFYICONDATAW);
        added = Shell_NotifyIconW(NIM_MODIFY, &m_nid);
    }

    static int s_failCount = 0;
    if (!added) {
        s_failCount++;
        if (s_failCount <= 3 || s_failCount % 10 == 0) {
            LOG_WARN("创建/更新托盘图标未成功(第{}次尝试)，启动自愈定时器, error={}, hwnd=0x{:X}",
                     s_failCount, GetLastError(), reinterpret_cast<uintptr_t>(m_hwnd));
        }
        if (m_hwnd && IsWindow(m_hwnd)) {
            SetTimer(m_hwnd, TIMER_ID_TRAY_RETRY, 2000, nullptr);
        }
        return false;
    }
    if (s_failCount > 0) {
        LOG_INFO("系统托盘图标自愈重试成功！(历经{}次重试)", s_failCount);
        s_failCount = 0;
    }

    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, TIMER_ID_TRAY_RETRY);
    }
    m_created.store(true, std::memory_order_release);
    if (m_updateAvailable) {
        applyResolvedIconAndTooltipLocked();
    }
    NOTIFYICONDATAW nidVer = m_nid;
    nidVer.uVersion = NOTIFYICON_VERSION_4;
    Shell_NotifyIconW(NIM_SETVERSION, &nidVer);
    LOG_INFO("系统托盘图标已成功创建并显示 (cbSize={})", m_nid.cbSize);
    return true;
}

bool TrayIcon::ensureCreated(HWND hwnd) {
    std::lock_guard lock(m_mutex);
    if (m_created.load(std::memory_order_acquire)) return true;
    return create(hwnd ? hwnd : m_hwnd, m_icon);
}

void TrayIcon::recreate() {
    std::lock_guard lock(m_mutex);
    m_created.store(false, std::memory_order_release);
    create(m_hwnd, m_icon);
}

void TrayIcon::destroy() {
    uint64_t gestureSub = 0;
    uint64_t themeSub = 0;
    uint64_t updateSub = 0;
    uint64_t configSub = 0;
    {
        std::lock_guard lock(m_mutex);
        gestureSub = std::exchange(m_gesturePauseSubId, 0);
        themeSub = std::exchange(m_themeChangedSubId, 0);
        updateSub = std::exchange(m_updateStatusSubId, 0);
        configSub = std::exchange(m_configChangedSubId, 0);
    }
    auto& bus = tools3000::core::EventBus::instance();
    if (gestureSub != 0) bus.unsubscribeAndWait(gestureSub);
    if (themeSub != 0) bus.unsubscribeAndWait(themeSub);
    if (updateSub != 0) bus.unsubscribeAndWait(updateSub);
    if (configSub != 0) bus.unsubscribeAndWait(configSub);

    EndMenu();
    {
        std::lock_guard lock(m_mutex);
        if (m_hwnd && IsWindow(m_hwnd)) {
            KillTimer(m_hwnd, TIMER_ID_TRAY_RETRY);
        }
        Shell_NotifyIconW(NIM_DELETE, &m_nid);
        releaseBadgedIconLocked();
        m_created.store(false, std::memory_order_release);
    }
    LOG_INFO("系统托盘图标已销毁");
}

void TrayIcon::fastDestroyForOsShutdown() noexcept {
    EndMenu();
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, TIMER_ID_TRAY_RETRY);
    }
    Shell_NotifyIconW(NIM_DELETE, &m_nid);
    m_created.store(false, std::memory_order_release);
}

void TrayIcon::showNotification(const std::wstring& title, const std::wstring& message,
                                 DWORD iconType, UINT timeoutMs) {
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred(
            [this, title, message, iconType, timeoutMs]() {
                showNotification(title, message, iconType, timeoutMs);
            });
        return;
    }

    std::lock_guard lock(m_mutex);
    NOTIFYICONDATAW nid = m_nid;
    nid.uFlags = NIF_INFO;
    nid.dwInfoFlags = iconType;
    nid.uTimeout = timeoutMs;
    wcsncpy_s(nid.szInfoTitle, title.c_str(), _TRUNCATE);
    wcsncpy_s(nid.szInfo, message.c_str(), _TRUNCATE);

    if (m_created.load(std::memory_order_acquire) && m_hwnd) {
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

void TrayIcon::setIcon(HICON icon) {
    {
        std::lock_guard lock(m_mutex);
        m_nid.hIcon = icon;
    }
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this, icon]() {
            setIcon(icon);
        });
        return;
    }

    std::lock_guard lock(m_mutex);
    if (m_created.load(std::memory_order_acquire) && m_hwnd) {
        NOTIFYICONDATAW nid = m_nid;
        nid.uFlags = NIF_ICON;
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

void TrayIcon::setTooltip(const std::wstring& tooltip) {
    {
        std::lock_guard lock(m_mutex);
        wcsncpy_s(m_nid.szTip, tooltip.c_str(), _TRUNCATE);
    }
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this, tooltip]() {
            setTooltip(tooltip);
        });
        return;
    }

    std::lock_guard lock(m_mutex);
    if (m_created.load(std::memory_order_acquire) && m_hwnd) {
        NOTIFYICONDATAW nid = m_nid;
        nid.uFlags = NIF_TIP;
        Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

void TrayIcon::setGesturePaused(bool paused) {
    m_gesturePaused.store(paused, std::memory_order_release);
    if (tools3000::core::MainThreadDispatcher::instance().isInitialized() &&
        !tools3000::core::MainThreadDispatcher::instance().isOwnerThread()) {
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this]() {
            std::lock_guard lock(m_mutex);
            applyResolvedIconAndTooltipLocked();
        });
        return;
    }
    std::lock_guard lock(m_mutex);
    applyResolvedIconAndTooltipLocked();
}

bool TrayIcon::isCursorOnTrayIcon() const {
    HWND hwnd = nullptr;
    UINT uId = 0;
    {
        std::lock_guard lock(m_mutex);
        if (!m_hwnd || !m_created.load(std::memory_order_acquire)) return false;
        hwnd = m_hwnd;
        uId = m_nid.uID;
    }
    POINT pt{};
    if (!GetCursorPos(&pt)) return false;
    NOTIFYICONIDENTIFIER nidId{};
    nidId.cbSize = sizeof(NOTIFYICONIDENTIFIER);
    nidId.hWnd = hwnd;
    nidId.uID = uId;
    RECT rc{};
    if (SUCCEEDED(Shell_NotifyIconGetRect(&nidId, &rc))) {
        // 留出 12px 容差边界，确保在现代高分屏 (High-DPI) 与边缘快速点击时精准捕获
        InflateRect(&rc, 12, 12);
        if (PtInRect(&rc, pt) != FALSE) return true;
    }

    // 容灾双保险：当光标物理位于任务栏或托盘溢出区时，结合最近一次托盘唤起锚点 64px 物理半径作为保底判定
    HWND ptWnd = WindowFromPoint(pt);
    if (isTaskbarOrOverflowWindow(ptWnd)) {
        POINT anchor{};
        uint64_t showTick = 0;
        {
            std::lock_guard lock(m_mutex);
            anchor = m_lastMenuAnchor;
            showTick = m_lastMenuShowTick;
        }
        if (showTick != 0 && (GetTickCount64() - showTick <= 500)) {
            if (anchor.x != 0 || anchor.y != 0) {
                const int dx = pt.x - anchor.x;
                const int dy = pt.y - anchor.y;
                if (dx * dx + dy * dy <= 64 * 64) {
                    return true;
                }
            }
        }
    }

    return false;
}

void TrayIcon::handleMessage(WPARAM wParam, LPARAM lParam) {
    UINT msg = LOWORD(lParam);
    const uint64_t now = GetTickCount64();

    switch (msg) {
        case WM_MOUSEMOVE: {
            if (now - m_lastThemeRefreshTick >= 2000) {
                m_lastThemeRefreshTick = now;
                refreshThemeIcon();
            }
            break;
        }

        case WM_CONTEXTMENU: {
            // NOTIFYICON_VERSION_4 现代协议：右键单击触发 WM_CONTEXTMENU
            // 鼠标物理坐标通过 wParam 传递 (X: LOWORD, Y: HIWORD)
            int x = GET_X_LPARAM(wParam);
            int y = GET_Y_LPARAM(wParam);

            // 防闪烁孪生消息去重（350ms 窗口）：
            // 若在操作系统调度周期内刚刚由旧版兼容消息 WM_RBUTTONUP 触发了处理，
            // 则本次 WM_CONTEXTMENU 为同源配对消息，刷新时戳后直接跳过，防止污染后续独立的右键点击。
            if (m_lastRightClickMsg == WM_RBUTTONUP && (now - m_lastRightClickTick <= 350)) {
                m_lastRightClickTick = now;
                break;
            }

            m_lastRightClickMsg = WM_CONTEXTMENU;
            m_lastRightClickTick = now;
            showContextMenu(x, y);
            break;
        }

        case NIN_SELECT:
        case WM_LBUTTONUP: {
            m_lastRightClickMsg = 0;
            m_lastRightClickTick = 0;

            // 防同一次点击产生的孪生消息 (WM_LBUTTONUP + NIN_SELECT) 误判为连击
            const bool isTwinLeftMsg =
                (m_lastLeftClickMsg != 0 && m_lastLeftClickMsg != msg &&
                 (now - m_lastLeftClickTick <= 50));
            if (isTwinLeftMsg) {
                break;
            }

            const std::string leftAction =
                tools3000::core::ConfigManager::instance().get<std::string>(
                    "/general/trayLeftClickAction", "double_click");

            if (leftAction == "open_settings") {
                if (now - m_lastLeftClickActionTick <= 180) {
                    break;
                }
                m_lastLeftClickMsg = msg;
                m_lastLeftClickTick = now;
                m_lastLeftClickActionTick = now;
                hideGpuiTrayIfConnected();
                fireCallback(TrayMenuId::OpenSettings);
                break;
            }

            if (leftAction == "open_menu") {
                if (now - m_lastLeftClickActionTick <= 180) {
                    break;
                }
                m_lastLeftClickMsg = msg;
                m_lastLeftClickTick = now;
                m_lastLeftClickActionTick = now;
                const int lx = (msg == NIN_SELECT) ? GET_X_LPARAM(wParam) : -1;
                const int ly = (msg == NIN_SELECT) ? GET_Y_LPARAM(wParam) : -1;
                showContextMenu(lx, ly);
                break;
            }

            if (leftAction == "trigger_feature") {
                if (now - m_lastLeftClickActionTick <= 220) {
                    break;
                }
                m_lastLeftClickMsg = msg;
                m_lastLeftClickTick = now;
                m_lastLeftClickActionTick = now;
                const std::string feature = tools3000::core::normalizeTrayLeftClickFeature(
                    tools3000::core::ConfigManager::instance().get<std::string>(
                        "/general/trayLeftClickFeature",
                        std::string(tools3000::core::kDefaultTrayLeftClickFeature)));
                fireQuickFeature(feature);
                break;
            }

            // 若 GPUI 托盘卡片当前展开，左键单击平滑收起
            hideGpuiTrayIfConnected();

            // 默认模式 ("double_click")：
            //   - 单次左键点击严格保持静默，不弹出菜单；
            //   - 兼容仅转发 WM_LBUTTONUP / NIN_SELECT 而不发 WM_LBUTTONDBLCLK 的第三方 Dock（如 RustFiles Dock）：
            //     当两次独立同源左键单击落在系统双击时间窗口 [55ms, dblClickMs] 内时自动合成双击唤起主设置窗口。
            const UINT sysDblMs = GetDoubleClickTime();
            const uint64_t maxDblGapMs = static_cast<uint64_t>(std::clamp<UINT>(sysDblMs, 250u, 800u));
            const uint64_t gap = (m_lastLeftClickTick > 0 && now >= m_lastLeftClickTick)
                ? (now - m_lastLeftClickTick)
                : 0;
            if (m_lastLeftClickMsg == msg && gap >= 55 && gap <= maxDblGapMs) {
                m_lastLeftClickMsg = 0;
                m_lastLeftClickTick = 0;
                m_lastLeftClickActionTick = now;
                fireCallback(TrayMenuId::OpenSettings);
                break;
            }

            m_lastLeftClickMsg = msg;
            m_lastLeftClickTick = now;
            break;
        }

        case NIN_KEYSELECT:
        case WM_LBUTTONDBLCLK: {
            m_lastRightClickMsg = 0;
            m_lastRightClickTick = 0;
            m_lastLeftClickMsg = 0;
            m_lastLeftClickTick = 0;
            m_lastLeftClickActionTick = now;
            if (msg == WM_LBUTTONDBLCLK) {
                const std::string leftAction =
                    tools3000::core::ConfigManager::instance().get<std::string>(
                        "/general/trayLeftClickAction", "double_click");
                // 当左键单击已绑定「触发功能」时，忽略紧随其后的双击消息，防止误弹设置页打断刚进入的截图/录屏
                if (leftAction == "trigger_feature") {
                    break;
                }
            }
            // 键盘回车选择或鼠标双击：直接唤起主设置窗口
            hideGpuiTrayIfConnected();
            fireCallback(TrayMenuId::OpenSettings);
            break;
        }

        case WM_MBUTTONUP: {
            // 中键单击托盘图标：快速唤起主设置窗口（方便左键单击绑定截图/功能的用户纯鼠标直达设置）
            hideGpuiTrayIfConnected();
            fireCallback(TrayMenuId::OpenSettings);
            break;
        }

        case WM_RBUTTONUP: {
            // 防闪烁孪生消息去重（350ms 窗口）：若刚刚由 WM_CONTEXTMENU 触发，跳过同源配对消息
            if (m_lastRightClickMsg == WM_CONTEXTMENU && (now - m_lastRightClickTick <= 350)) {
                m_lastRightClickTick = now;
                break;
            }

            m_lastRightClickMsg = WM_RBUTTONUP;
            m_lastRightClickTick = now;
            // 旧版协议右键单击兼容保底
            showContextMenu();
            break;
        }

        default:
            break;
    }
}

void TrayIcon::showContextMenu(int x, int y) {
    TrayAnchorInput anchorInput{};
    anchorInput.fallbackPt = {
        GetSystemMetrics(SM_CXSCREEN) - 100,
        GetSystemMetrics(SM_CYSCREEN) - 100
    };

    if ((x != -1 || y != -1) && (x != 0 || y != 0)) {
        anchorInput.requestedPt = { x, y };
        HMONITOR reqMon = MonitorFromPoint(anchorInput.requestedPt, MONITOR_DEFAULTTONULL);
        if (reqMon != nullptr) {
            anchorInput.hasRequestedCoords = true;
            anchorInput.requestedMonitorId = reinterpret_cast<uintptr_t>(reqMon);
        }
    }

    POINT cursorPt{};
    if (GetCursorPos(&cursorPt)) {
        HMONITOR curMon = MonitorFromPoint(cursorPt, MONITOR_DEFAULTTONULL);
        if (curMon != nullptr) {
            anchorInput.cursorPt = cursorPt;
            anchorInput.hasCursorPt = true;
            anchorInput.cursorMonitorId = reinterpret_cast<uintptr_t>(curMon);
        }
    }

    HWND hwnd = nullptr;
    UINT uId = 0;
    {
        std::lock_guard lock(m_mutex);
        hwnd = m_hwnd;
        uId = m_nid.uID;
    }
    if (hwnd) {
        RECT rc{};
        NOTIFYICONIDENTIFIER nidId{};
        nidId.cbSize = sizeof(NOTIFYICONIDENTIFIER);
        nidId.hWnd = hwnd;
        nidId.uID = uId;
        if (SUCCEEDED(Shell_NotifyIconGetRect(&nidId, &rc)) &&
            rc.right > rc.left && rc.bottom > rc.top) {
            POINT iconCenter{ (rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2 };
            HMONITOR iconMon = MonitorFromPoint(iconCenter, MONITOR_DEFAULTTONULL);
            if (iconMon != nullptr) {
                anchorInput.iconRect = rc;
                anchorInput.hasIconRect = true;
                anchorInput.iconMonitorId = reinterpret_cast<uintptr_t>(iconMon);
            }
        }
    }

    const ResolvedTrayAnchor resolvedAnchor = resolveTrayMenuAnchor(anchorInput);
    POINT pt = resolvedAnchor.anchor;

    // 1. 如果用户按住 Shift 键，显式呼出 Windows 原生右键菜单
    if (GetAsyncKeyState(VK_SHIFT) & 0x8000) {
        hideGpuiTrayIfConnected();
        showNativeContextMenu(pt);
        return;
    }

    // 2. 直连纯原生 GPUI 托盘菜单卡片（失败或宿主不可用时 0ms 自动平滑降级原生菜单）
    if (tools3000::ui::NativeUiHostClient::isGpuiHostAvailable()) {
        const HMONITOR mon = resolveMonitorForTrayAnchor(pt);
        const RECT workArea = tools3000::core::dpi::workArea(mon);
        // dpi-ssot: physical-coord (GPUI tray anchor scale)
        const double scale = static_cast<double>(tools3000::core::dpi::scaleForMonitor(mon));
        HWND invokerDock = WindowFromPoint(pt);
        auto& gpui = tools3000::ui::NativeUiHostClient::gpuiInstance();
        if (gpui.ensureConnected(4000)) {
            gpui.grantForegroundToHost();
            if (gpui.sendCommand("tray", "toggle", {
                    {"anchorX", pt.x},
                    {"anchorY", pt.y},
                    {"workLeft", workArea.left},
                    {"workTop", workArea.top},
                    {"workRight", workArea.right},
                    {"workBottom", workArea.bottom},
                    {"scale", scale},
                    {"invokerDockHwnd", reinterpret_cast<int64_t>(invokerDock)}
                })) {
                {
                    std::lock_guard lock(m_mutex);
                    m_lastMenuAnchor = pt;
                    m_lastMenuShowTick = GetTickCount64();
                }
                if (m_hwnd) {
                    PostMessageW(m_hwnd, WM_NULL, 0, 0);
                }
                return;
            }
        }
    }

    // 3. 兜底降级链路：GPUI 宿主不可用或连接失败时 0ms 自动平滑降级 Windows 原生右键菜单
    showNativeContextMenu(pt);
}

void TrayIcon::showNativeContextMenu(POINT pt) {
    m_lastRightClickMsg = 0;
    m_lastRightClickTick = 0;
    tools3000::core::WinUtils::applyNativeMenuTheme();
    HMENU hMenu = CreatePopupMenu();
    if (!hMenu) return;

    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::OpenSettings), tools3000::core::trWCstr(L"设置", L"Settings"));
    AppendMenuW(hMenu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::Screenshot), tools3000::core::trWCstr(L"截图", L"Capture"));
    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::Recording), tools3000::core::trWCstr(L"录屏", L"Recording"));

    auto& bridge = tools3000::core::MessageBridge::instance();
    int activePinFilter = -1;
    if (bridge.hasHandler("capture.pinGroupControl")) {
        const auto pinState = bridge.invokeHandler("capture.pinGroupControl");
        const int totalCount = pinState.value("totalCount", 0);
        const int ungroupedCount = pinState.value("ungroupedCount", 0);
        const bool allHidden = pinState.value("allHidden", false);
        const int nextFreeGroup = pinState.value("nextAvailableGroupId", 1);
        activePinFilter = pinState.value("activeFilter", -1);

        HMENU pinSubMenu = CreatePopupMenu();
        if (pinSubMenu) {
            const std::string pinShortcut =
                tools3000::core::HotkeyManager::instance().resolveHotkeyDisplayString("Pin Paste", "F3");
            std::wstring pinPasteLabel = tools3000::core::trW(L"剪贴板贴图", L"Paste as Pin");
            if (!pinShortcut.empty()) {
                pinPasteLabel += L"  (" + tools3000::core::WinUtils::utf8ToWstring(pinShortcut) + L")";
            }
            AppendMenuW(pinSubMenu, MF_STRING, 2001, pinPasteLabel.c_str());
            if (nextFreeGroup > 0) {
                const std::wstring grpNum = std::to_wstring(nextFreeGroup);
                const std::wstring newGrpText = tools3000::core::trFmtW(
                    L"+ 新建贴图组 (组 {0})", L"+ New Pin Group (G{0})", {grpNum});
                AppendMenuW(pinSubMenu, MF_STRING, 2002, newGrpText.c_str());
            }
            if (ungroupedCount >= 1) {
                const std::wstring cntStr = std::to_wstring(ungroupedCount);
                const std::wstring autoText = tools3000::core::trFmtW(
                    L"一键编组未分组贴图 ({0} 张)", L"Auto-Group Ungrouped ({0})", {cntStr});
                AppendMenuW(pinSubMenu, MF_STRING, 2003, autoText.c_str());
            }

            const bool hasGroupsArray = pinState.contains("groups") && pinState["groups"].is_array() && !pinState["groups"].empty();
            if (totalCount > 0 || hasGroupsArray) {
                AppendMenuW(pinSubMenu, MF_SEPARATOR, 0, nullptr);
                const UINT allFlags = ((activePinFilter == -1) ? MF_CHECKED : MF_UNCHECKED) | MF_STRING;
                const std::wstring totalStr = std::to_wstring(totalCount);
                const std::wstring allLabel = tools3000::core::trFmtW(
                    L"查看全部贴图 ({0} 张)", L"View All Pins ({0})", {totalStr});
                AppendMenuW(pinSubMenu, allFlags, 2100, allLabel.c_str());

                if (hasGroupsArray) {
                    for (const auto& grp : pinState["groups"]) {
                        const int gid = grp.value("id", 0);
                        if (gid <= 0 || gid > 64) continue;
                        const int gcnt = grp.value("count", 0);
                        const std::wstring gname = tools3000::core::WinUtils::utf8ToWstring(grp.value("fullLabel", ""));
                        const std::wstring gcntStr = std::to_wstring(gcnt);
                        const std::wstring gItem = tools3000::core::trFmtW(
                            L"仅查看{0} [{1} 张]", L"View {0} [{1}]", {gname, gcntStr});
                        const UINT gFlags = ((activePinFilter == gid) ? MF_CHECKED : MF_UNCHECKED) | MF_STRING;
                        AppendMenuW(pinSubMenu, gFlags, static_cast<UINT_PTR>(2100 + gid), gItem.c_str());
                    }
                }

                if (ungroupedCount > 0 || activePinFilter == 0) {
                    const UINT uFlags = ((activePinFilter == 0) ? MF_CHECKED : MF_UNCHECKED) | MF_STRING;
                    const std::wstring uCntStr = std::to_wstring(ungroupedCount);
                    const std::wstring uLabel = tools3000::core::trFmtW(
                        L"仅查看未分组 ({0} 张)", L"View Ungrouped ({0})", {uCntStr});
                    AppendMenuW(pinSubMenu, uFlags, 2199, uLabel.c_str());
                }
            }

            if (activePinFilter >= 1) {
                AppendMenuW(pinSubMenu, MF_SEPARATOR, 0, nullptr);
                AppendMenuW(pinSubMenu, MF_STRING, 2201, tools3000::core::trWCstr(L"网格整理当前组", L"Arrange Current Group"));
                AppendMenuW(pinSubMenu, MF_STRING, 2202, tools3000::core::trWCstr(L"解散当前组（保留贴图）", L"Ungroup Current Group (Keep Pins)"));
                AppendMenuW(pinSubMenu, MF_STRING, 2203, tools3000::core::trWCstr(L"关闭当前组全部贴图", L"Close Current Group"));
            }

            if (totalCount > 0) {
                AppendMenuW(pinSubMenu, MF_SEPARATOR, 0, nullptr);
                AppendMenuW(pinSubMenu, MF_STRING, 2010, tools3000::core::trWCstr(L"整理全部贴图", L"Arrange All Pins"));
                AppendMenuW(pinSubMenu, MF_STRING, 2011,
                            allHidden ? tools3000::core::trWCstr(L"显示全部贴图", L"Show All Pins")
                                      : tools3000::core::trWCstr(L"隐藏全部贴图", L"Hide All Pins"));
                AppendMenuW(pinSubMenu, MF_STRING, 2012, tools3000::core::trWCstr(L"关闭全部贴图", L"Close All Pins"));
            }

            const std::wstring pinRootTitle = (totalCount > 0)
                ? tools3000::core::trFmtW(L"贴图与分组管理 ({0})", L"Pin Groups ({0})", {std::to_wstring(totalCount)})
                : tools3000::core::trW(L"贴图与分组管理", L"Pin Groups");
            AppendMenuW(hMenu, MF_POPUP, reinterpret_cast<UINT_PTR>(pinSubMenu), pinRootTitle.c_str());
        }
    }

    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::Search), tools3000::core::trWCstr(L"文件搜索", L"File Search"));
    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::Clipboard), tools3000::core::trWCstr(L"历史剪贴板", L"Clipboard History"));
    AppendMenuW(hMenu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::PauseGesture),
                m_gesturePaused.load(std::memory_order_acquire)
                    ? tools3000::core::trWCstr(L"恢复手势", L"Resume Gesture")
                    : tools3000::core::trWCstr(L"暂停手势", L"Pause Gesture"));
    if (!tools3000::core::WinUtils::isProcessElevated()) {
        AppendMenuW(hMenu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::RestartElevated),
                    tools3000::core::trWCstr(L"以管理员身份重启", L"Restart as Administrator"));
    }
    AppendMenuW(hMenu, MF_SEPARATOR, 0, nullptr);
    AppendMenuW(hMenu, MF_STRING, static_cast<UINT_PTR>(TrayMenuId::Exit), tools3000::core::trWCstr(L"退出 Tools3000", L"Exit Tools3000"));

    LOG_INFO("呼出 Windows 原生托盘快捷菜单 (自愈降级/Shift直通管线)");
    SetForegroundWindow(m_hwnd);
    const HMONITOR menuMon = resolveMonitorForTrayAnchor(pt);
    MONITORINFO menuMi{};
    menuMi.cbSize = sizeof(menuMi);
    const bool openDown =
        (menuMon && GetMonitorInfoW(menuMon, &menuMi))
            ? shouldTrayMenuOpenDownward(pt, menuMi.rcWork)
            : false;
    const UINT alignFlag = openDown ? TPM_TOPALIGN : TPM_BOTTOMALIGN;
    const UINT horizAlign = tools3000::core::resolvePopupMenuAlignFlags(TPM_LEFTALIGN);
    UINT selected = TrackPopupMenuEx(hMenu, horizAlign | alignFlag | TPM_RIGHTBUTTON | TPM_RETURNCMD, pt.x, pt.y, m_hwnd, nullptr);
    PostMessageW(m_hwnd, WM_NULL, 0, 0);
    DestroyMenu(hMenu);

    if (selected >= 2000 && selected < 2300) {
        if (selected == 2001) {
            bridge.invokeHandler("capture.pasteAsPin");
        } else if (selected == 2002) {
            bridge.invokeHandler("capture.pinGroupControl", {{"createNewGroup", true}});
        } else if (selected == 2003) {
            bridge.invokeHandler("capture.pinGroupControl", {{"autoGroupUngrouped", true}});
        } else if (selected == 2010) {
            bridge.invokeHandler("capture.pinGroupControl", {{"arrangeAll", true}});
        } else if (selected == 2011) {
            bridge.invokeHandler("capture.pinGroupControl", {{"toggleHideAll", true}});
        } else if (selected == 2012) {
            bridge.invokeHandler("capture.pinGroupControl", {{"closeAll", true}});
        } else if (selected == 2100) {
            bridge.invokeHandler("capture.pinGroupControl", {{"filterGroup", -1}});
        } else if (selected == 2199) {
            bridge.invokeHandler("capture.pinGroupControl", {{"filterGroup", (activePinFilter == 0) ? -1 : 0}});
        } else if (selected > 2100 && selected <= 2164) {
            const int targetG = static_cast<int>(selected - 2100);
            bridge.invokeHandler("capture.pinGroupControl", {{"filterGroup", (activePinFilter == targetG) ? -1 : targetG}});
        } else if (selected == 2201 && activePinFilter >= 1) {
            bridge.invokeHandler("capture.pinGroupControl", {{"arrangeGroup", activePinFilter}});
        } else if (selected == 2202 && activePinFilter >= 1) {
            bridge.invokeHandler("capture.pinGroupControl", {{"dissolveGroup", activePinFilter}});
        } else if (selected == 2203 && activePinFilter >= 1) {
            bridge.invokeHandler("capture.pinGroupControl", {{"closeGroup", activePinFilter}});
        }
        return;
    }

    if (selected != 0) {
        fireCallback(static_cast<TrayMenuId>(selected));
    }
}

void TrayIcon::fireCallback(TrayMenuId id) {
    EndMenu();
    auto it = m_callbacks.find(id);
    if (it != m_callbacks.end() && it->second) {
        try {
            it->second();
        } catch (const std::exception& e) {
            LOG_ERROR("托盘菜单回调异常: menuId={}, error={}", static_cast<UINT>(id), e.what());
        }
    }
}

void TrayIcon::fireQuickFeature(const std::string& feature) {
    EndMenu();
    hideGpuiTrayIfConnected();
    auto cb = m_quickFeatureCallback;
    if (!cb) return;

    const std::string normalized = tools3000::core::normalizeTrayLeftClickFeature(feature);
    auto invokeNow = [cb = std::move(cb), normalized]() {
        try {
            cb(normalized);
        } catch (const std::exception& e) {
            LOG_ERROR("托盘快捷功能回调异常: feature={}, error={}", normalized, e.what());
        }
    };

    if (tools3000::core::trayFeatureNeedsTooltipClearDelay(normalized) &&
        tools3000::core::MainThreadDispatcher::instance().isInitialized()) {
        // 短暂让出系统托盘 Tooltip 消散时间，避免黑色悬浮提示框被冻结进截图/录屏/OCR 桌面底图
        std::thread([invoke = std::move(invokeNow)]() mutable {
            std::this_thread::sleep_for(
                std::chrono::milliseconds(tools3000::core::kTrayTooltipClearDelayMs));
            tools3000::core::MainThreadDispatcher::instance().postDeferred(std::move(invoke));
        }).detach();
        return;
    }

    invokeNow();
}

}  // namespace tools3000::tray
