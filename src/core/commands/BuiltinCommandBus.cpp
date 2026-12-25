// ─────────────────────────────────────────────────────────────────────────────
// BuiltinCommandBus.cpp — 全进程统一内置命令总线实现 (Tools3000Core.dll)
// ─────────────────────────────────────────────────────────────────────────────

#include "core/commands/BuiltinCommandBus.h"
#include "core/commands/SmartScrollController.h"
#include "core/audio/AppVolumeController.h"
#include "core/config/ConfigManager.h"
#include "core/display/MonitorBrightnessController.h"
#include "core/events/EventBus.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/utils/TraceId.h"
#include "core/utils/VirtualDesktopController.h"
#include "core/utils/WinUtils.h"

#include <mmsystem.h>
#include <shellapi.h>

#include <algorithm>
#include <cctype>
#include <chrono>
#include <cwctype>
#include <mutex>
#include <thread>
#include <unordered_map>
#include <vector>

namespace tools3000::core {

namespace {

struct LayeredWindowStateRecord {
    bool originallyLayered = false;
    COLORREF originalColorKey = 0;
    DWORD originalFlags = 0;
};

std::mutex g_layeredStateMutex;
std::unordered_map<HWND, LayeredWindowStateRecord> g_layeredStateMap;

void pruneStaleLayeredRecordsLocked() {
    std::erase_if(g_layeredStateMap, [](const auto& kv) {
        return !kv.first || !IsWindow(kv.first);
    });
}

bool isExtendedVkCore(uint16_t vk) noexcept {
    switch (vk) {
        case VK_UP:
        case VK_DOWN:
        case VK_LEFT:
        case VK_RIGHT:
        case VK_HOME:
        case VK_END:
        case VK_PRIOR:
        case VK_NEXT:
        case VK_INSERT:
        case VK_DELETE:
        case VK_LWIN:
        case VK_RWIN:
        case VK_APPS:
        case VK_SNAPSHOT:
            return true;
        default:
            return false;
    }
}

INPUT makeCoreKeyInput(uint16_t vk, bool isUp) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = (isUp ? KEYEVENTF_KEYUP : 0u) |
                    (isExtendedVkCore(vk) ? KEYEVENTF_EXTENDEDKEY : 0u);
    in.ki.dwExtraInfo = KeyboardHook::kInternalKeyboardExtraInfoTag;
    return in;
}

void toggleTopmostSafe(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd) || isProtectedSystemShellWindow(hwnd)) return;
    const LONG_PTR exBefore = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    const bool wasTopmost = (exBefore & WS_EX_TOPMOST) != 0;
    const BOOL setOk = SetWindowPos(
        hwnd,
        wasTopmost ? HWND_NOTOPMOST : HWND_TOPMOST,
        0,
        0,
        0,
        0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    const LONG_PTR exAfter = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    const bool isNowTopmost = (exAfter & WS_EX_TOPMOST) != 0;
    LOG_DEBUG("窗口置顶切换: {} -> {}", wasTopmost, isNowTopmost);

    try {
        std::wstring toastMessage;
        if (!wasTopmost && setOk && isNowTopmost) {
            toastMessage = UiI18n::trW(L"窗口已置顶", L"Window pinned on top");
        } else if (wasTopmost && setOk && !isNowTopmost) {
            toastMessage = UiI18n::trW(L"已取消窗口置顶", L"Window unpinned");
        } else {
            toastMessage = UiI18n::trW(
                L"无法置顶该窗口（可能为管理员权限）",
                L"Cannot pin this window (requires elevation)");
        }
        EventBus::instance().publish(ShowToastEvent{std::move(toastMessage)});
    } catch (...) {
    }
}

void toggleTransparencySafe(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd) || isProtectedSystemShellWindow(hwnd)) return;

    try {
        std::lock_guard lock(g_layeredStateMutex);
        pruneStaleLayeredRecordsLocked();

        const LONG_PTR ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ((ex & WS_EX_LAYERED) == 0) {
            g_layeredStateMap[hwnd] = LayeredWindowStateRecord{false, 0, 0};
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED);
            SetLayeredWindowAttributes(hwnd, 0, 180, LWA_ALPHA);
            LOG_DEBUG("窗口透明度切换: 开启 (70%)");
            return;
        }

        COLORREF colorKey = 0;
        BYTE alpha = 255;
        DWORD flags = 0;
        const BOOL queryOk = GetLayeredWindowAttributes(hwnd, &colorKey, &alpha, &flags);
        const auto recIt = g_layeredStateMap.find(hwnd);
        const bool hasAlphaUnder255 = queryOk && ((flags & LWA_ALPHA) != 0) && (alpha < 255);

        if (hasAlphaUnder255) {
            const bool wasOriginallyLayered = (recIt != g_layeredStateMap.end())
                ? recIt->second.originallyLayered
                : true;
            if (wasOriginallyLayered) {
                const DWORD restoreFlags = (recIt != g_layeredStateMap.end() && recIt->second.originalFlags != 0)
                    ? (recIt->second.originalFlags | LWA_ALPHA)
                    : ((flags != 0 ? flags : LWA_ALPHA) | LWA_ALPHA);
                const COLORREF restoreKey = (recIt != g_layeredStateMap.end())
                    ? recIt->second.originalColorKey
                    : colorKey;
                SetLayeredWindowAttributes(hwnd, restoreKey, 255, restoreFlags);
            } else {
                SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & ~static_cast<LONG_PTR>(WS_EX_LAYERED));
                RedrawWindow(hwnd, nullptr, nullptr, RDW_ERASE | RDW_INVALIDATE | RDW_FRAME | RDW_ALLCHILDREN);
            }
            if (recIt != g_layeredStateMap.end()) {
                g_layeredStateMap.erase(recIt);
            }
            LOG_DEBUG("窗口透明度切换: 关闭 (不透明)");
        } else {
            if (recIt == g_layeredStateMap.end()) {
                g_layeredStateMap[hwnd] = LayeredWindowStateRecord{true, colorKey, flags};
            }
            const DWORD applyFlags = (queryOk && flags != 0) ? (flags | LWA_ALPHA) : LWA_ALPHA;
            SetLayeredWindowAttributes(hwnd, queryOk ? colorKey : 0, 180, applyFlags);
            LOG_DEBUG("窗口透明度切换: 开启 (70%)");
        }
    } catch (...) {
    }
}

bool isTools3000TransientPassThrough(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    wchar_t cls[128]{};
    if (GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls))) <= 0) return false;
    const std::wstring_view v(cls);
    return v == L"Tools3000_GestureTrailOverlay" ||
           v == L"Tools3000_GestureToastOverlay" ||
           v == L"Tools3000_ShortcutHintOverlay" ||
           v == L"Tools3000_KeycastOverlay";
}

HWND normalizeRootHwnd(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return nullptr;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root || !IsWindow(root)) root = hwnd;
    if (isTools3000TransientPassThrough(root)) return nullptr;
    return root;
}

HWND resolveCloseableWindowCore(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return nullptr;
    auto isBlocked = [](HWND h) noexcept -> bool {
        if (!h || !IsWindow(h)) return false;
        const std::wstring cls = WinUtils::getWindowClassName(h);
        return isSystemDesktopOrShellClassNameCore(cls);
    };
    if (isBlocked(hwnd)) return nullptr;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (root && isBlocked(root)) return nullptr;
    HWND ownerRoot = GetAncestor(hwnd, GA_ROOTOWNER);
    if (ownerRoot && isBlocked(ownerRoot)) return nullptr;
    HWND closeTarget = ownerRoot ? ownerRoot : (root ? root : hwnd);
    if (!closeTarget || !IsWindow(closeTarget)) return nullptr;

    const std::string exe = WinUtils::toLower(WinUtils::getProcessNameFromWindow(closeTarget));
    if (exe == "explorer.exe") {
        const std::wstring cls = WinUtils::getWindowClassName(closeTarget);
        if (cls != L"CabinetWClass") {
            return nullptr;
        }
    }
    return closeTarget;
}

bool postedCloseStillPendingCore(HWND hwnd, DWORD timeoutMs) noexcept {
    if (!hwnd) return false;
    const auto deadline = std::chrono::steady_clock::now() +
                          std::chrono::milliseconds(timeoutMs);
    while (IsWindow(hwnd) != FALSE && IsWindowVisible(hwnd) != FALSE) {
        MSG msg{};
        while (PeekMessageW(&msg, hwnd, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if (IsWindow(hwnd) == FALSE || IsWindowVisible(hwnd) == FALSE) {
            return false;
        }
        if (std::chrono::steady_clock::now() >= deadline) {
            return true;
        }
        std::this_thread::sleep_for(std::chrono::milliseconds(5));
    }
    return false;
}

/// Windows Shell 原生桌面视图命令 ID：切换“查看 -> 显示桌面图标”
constexpr WPARAM kIdmViewShowDesktopIcons = 0x7402u;

/// 查找承载 Windows 桌面图标视图的 SHELLDLL_DefView（兼容 Win10 与 Win11 23H2/24H2 多层 WorkerW 拓扑）
HWND findDesktopDefViewForToggleIcons() noexcept {
    if (HWND progman = FindWindowW(L"Progman", nullptr); progman && IsWindow(progman)) {
        if (HWND defView = FindWindowExW(progman, nullptr, L"SHELLDLL_DefView", nullptr)) {
            return defView;
        }
        int childWorkers = 0;
        for (HWND childWorker = FindWindowExW(progman, nullptr, L"WorkerW", nullptr);
             childWorker != nullptr && childWorkers < 16;
             childWorker = FindWindowExW(progman, childWorker, L"WorkerW", nullptr), ++childWorkers) {
            if (HWND defView = FindWindowExW(childWorker, nullptr, L"SHELLDLL_DefView", nullptr)) {
                return defView;
            }
        }
    }

    int topWorkers = 0;
    for (HWND worker = FindWindowExW(nullptr, nullptr, L"WorkerW", nullptr);
         worker != nullptr && topWorkers < 64;
         worker = FindWindowExW(nullptr, worker, L"WorkerW", nullptr), ++topWorkers) {
        if (HWND defView = FindWindowExW(worker, nullptr, L"SHELLDLL_DefView", nullptr)) {
            return defView;
        }
    }
    return nullptr;
}

/// 原生切换 Windows 桌面图标显隐并同步更新资源管理器右键菜单勾选态
bool toggleDesktopIconsNative() noexcept {
    HWND defView = findDesktopDefViewForToggleIcons();
    if (!defView || !IsWindow(defView)) {
        LOG_WARN("BuiltinCommandBus: ToggleDesktopIcons failed to locate SHELLDLL_DefView");
        return false;
    }
    const BOOL posted = PostMessageW(defView, WM_COMMAND, kIdmViewShowDesktopIcons, 0);
    if (!posted) {
        LOG_WARN("BuiltinCommandBus: ToggleDesktopIcons PostMessageW failed, err={}", GetLastError());
        return false;
    }
    LOG_DEBUG("BuiltinCommandBus: ToggleDesktopIcons dispatched WM_COMMAND 0x7402 to SHELLDLL_DefView");
    return true;
}

}  // namespace

std::string urlEncodeUtf8(std::string_view utf8) {
    static constexpr char kHex[] = "0123456789ABCDEF";
    std::string encoded;
    encoded.reserve(utf8.size() * 3);
    for (const unsigned char ch : utf8) {
        const bool unreserved =
            (ch >= 'A' && ch <= 'Z') ||
            (ch >= 'a' && ch <= 'z') ||
            (ch >= '0' && ch <= '9') ||
            ch == '-' || ch == '_' || ch == '.' || ch == '~';
        if (unreserved) {
            encoded.push_back(static_cast<char>(ch));
        } else {
            encoded.push_back('%');
            encoded.push_back(kHex[(ch >> 4) & 0x0F]);
            encoded.push_back(kHex[ch & 0x0F]);
        }
    }
    return encoded;
}

std::wstring buildWebSearchUrl(std::wstring_view rawText, std::string_view engine) {
    size_t first = 0;
    while (first < rawText.size() && std::iswspace(rawText[first])) {
        ++first;
    }
    size_t last = rawText.size();
    while (last > first && std::iswspace(rawText[last - 1])) {
        --last;
    }
    const std::wstring_view trimmed = rawText.substr(first, last - first);
    if (trimmed.empty()) {
        return {};
    }

    const bool hasInternalWhitespace = [&]() noexcept {
        for (const wchar_t ch : trimmed) {
            if (std::iswspace(ch)) return true;
        }
        return false;
    }();

    if (!hasInternalWhitespace &&
        (_wcsnicmp(trimmed.data(), L"http://", 7) == 0 ||
         _wcsnicmp(trimmed.data(), L"https://", 8) == 0)) {
        return std::wstring(trimmed);
    }

    std::string resolvedEngine(engine);
    if (resolvedEngine.empty()) {
        resolvedEngine = ConfigManager::instance().get<std::string>(
            "/gesture/webSearchEngine", "bing");
    }
    std::transform(resolvedEngine.begin(), resolvedEngine.end(), resolvedEngine.begin(),
                   [](unsigned char c) { return static_cast<char>(std::tolower(c)); });

    std::wstring prefix = L"https://www.bing.com/search?q=";
    if (resolvedEngine == "google") {
        prefix = L"https://www.google.com/search?q=";
    } else if (resolvedEngine == "baidu") {
        prefix = L"https://www.baidu.com/s?wd=";
    } else if (resolvedEngine == "duckduckgo") {
        prefix = L"https://duckduckgo.com/?q=";
    }

    const std::string utf8Query = WinUtils::wstringToUtf8(std::wstring(trimmed));
    const std::string encodedQuery = urlEncodeUtf8(utf8Query);
    return prefix + WinUtils::utf8ToWstring(encodedQuery);
}

bool isProtectedSystemShellWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return true;
    HWND root = GetAncestor(hwnd, GA_ROOT);
    if (!root) root = hwnd;
    wchar_t cls[128]{};
    const int len = GetClassNameW(root, cls, static_cast<int>(std::size(cls)));
    if (len <= 0) return false;
    const std::wstring_view c(cls, static_cast<size_t>(len));
    if (c == L"Progman" ||
        c == L"WorkerW" ||
        c == L"Shell_TrayWnd" ||
        c == L"Shell_SecondaryTrayWnd" ||
        c == L"NotifyIconOverflowWindow" ||
        c == L"TopLevelWindowForOverflowXamlIsland" ||
        c == L"Windows.UI.Core.CoreWindow") {
        // 允许 UWP 设置等独立 CoreWindow 关闭/最小化，但拦截纯桌面和任务栏外壳类
        if (c == L"Windows.UI.Core.CoreWindow") {
            return false;
        }
        return true;
    }
    return false;
}

void executeCoreStagedDesktopSwitch(bool next) noexcept {
    // 统一委托至多代 Windows 原生 COM 虚拟桌面直切引擎（支持首尾循环与防 VM 吞键兜底）
    VirtualDesktopController::instance().switchDesktop(next);
}

void sendCoreCommandKeyCombo(uint8_t modifiers, uint16_t vk, void* targetWindow) noexcept {
    if (vk == 0) return;
    try {
        HWND target = normalizeRootHwnd(static_cast<HWND>(targetWindow));
        if (target && target != GetForegroundWindow()) {
            SetForegroundWindow(target);
        }

        std::vector<INPUT> seq;
        seq.reserve(10);
        if (modifiers & MOD_CONTROL) seq.push_back(makeCoreKeyInput(VK_LCONTROL, false));
        if (modifiers & MOD_ALT)     seq.push_back(makeCoreKeyInput(VK_LMENU, false));
        if (modifiers & MOD_SHIFT)   seq.push_back(makeCoreKeyInput(VK_LSHIFT, false));
        if (modifiers & MOD_WIN)     seq.push_back(makeCoreKeyInput(VK_LWIN, false));

        seq.push_back(makeCoreKeyInput(vk, false));
        seq.push_back(makeCoreKeyInput(vk, true));

        if (modifiers & MOD_WIN)     seq.push_back(makeCoreKeyInput(VK_LWIN, true));
        if (modifiers & MOD_SHIFT)   seq.push_back(makeCoreKeyInput(VK_LSHIFT, true));
        if (modifiers & MOD_ALT)     seq.push_back(makeCoreKeyInput(VK_LMENU, true));
        if (modifiers & MOD_CONTROL) seq.push_back(makeCoreKeyInput(VK_LCONTROL, true));

        SendInput(static_cast<UINT>(seq.size()), seq.data(), sizeof(INPUT));
    } catch (...) {
    }
}

void playSystemVolumeFeedbackCueNow() noexcept {
    // 优先复用 Windows 系统音量滑块同款轻柔提示音 (Windows Background.wav)，零安装包体积膨胀，
    // 异步非阻塞播放且自动随系统主音量变化，方便用户直观感知调节后的实际响度。
    wchar_t winDir[MAX_PATH] = {};
    const UINT dirLen = GetWindowsDirectoryW(winDir, MAX_PATH);
    if (dirLen > 0 && dirLen < MAX_PATH) {
        std::wstring wavPath(winDir, dirLen);
        if (!wavPath.empty() && wavPath.back() != L'\\') {
            wavPath.push_back(L'\\');
        }
        wavPath += L"Media\\Windows Background.wav";
        const DWORD attrs = GetFileAttributesW(wavPath.c_str());
        if (attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0) {
            if (PlaySoundW(wavPath.c_str(), nullptr, SND_FILENAME | SND_ASYNC | SND_NODEFAULT)) {
                return;
            }
        }
    }
    PlaySoundW(L"SystemDefault", nullptr, SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
}

VOID CALLBACK volumeFeedbackTimerCallback(PTP_CALLBACK_INSTANCE, PVOID, PTP_TIMER) {
    playSystemVolumeFeedbackCueNow();
}

BuiltinCommandBus::BuiltinCommandBus() {
    reloadVolumeFeedbackSoundFromConfig();
    reloadCloseTabFallbackPolicyFromConfig();
}

BuiltinCommandBus::~BuiltinCommandBus() {
    PTP_TIMER timerToClose = nullptr;
    {
        std::lock_guard lock(m_volumeTimerMutex);
        timerToClose = static_cast<PTP_TIMER>(m_volumeSoundTimer);
        m_volumeSoundTimer = nullptr;
    }
    if (timerToClose) {
        SetThreadpoolTimer(timerToClose, nullptr, 0, 0);
        WaitForThreadpoolTimerCallbacks(timerToClose, TRUE);
        CloseThreadpoolTimer(timerToClose);
    }
}

BuiltinCommandBus& BuiltinCommandBus::instance() {
    static BuiltinCommandBus inst;
    return inst;
}

void BuiltinCommandBus::registerHandler(BuiltinCommand cmd, Handler handler) {
    std::unique_lock lock(m_mutex);
    m_handlers[cmd] = std::move(handler);
}

void BuiltinCommandBus::registerParamHandler(BuiltinCommand cmd, ParamHandler handler) {
    std::unique_lock lock(m_mutex);
    m_paramHandlers[cmd] = std::move(handler);
}

void BuiltinCommandBus::registerContextHandler(BuiltinCommand cmd, ContextHandler handler) {
    std::unique_lock lock(m_mutex);
    m_contextHandlers[cmd] = std::move(handler);
}

void BuiltinCommandBus::unregisterHandler(BuiltinCommand cmd) {
    Handler oldHandler;
    ParamHandler oldParamHandler;
    ContextHandler oldContextHandler;
    {
        std::unique_lock lock(m_mutex);
        if (auto it = m_handlers.find(cmd); it != m_handlers.end()) {
            oldHandler = std::move(it->second);
            m_handlers.erase(it);
        }
        if (auto pit = m_paramHandlers.find(cmd); pit != m_paramHandlers.end()) {
            oldParamHandler = std::move(pit->second);
            m_paramHandlers.erase(pit);
        }
        if (auto cit = m_contextHandlers.find(cmd); cit != m_contextHandlers.end()) {
            oldContextHandler = std::move(cit->second);
            m_contextHandlers.erase(cit);
        }
    }
}

void BuiltinCommandBus::clearHandlers() {
    decltype(m_handlers) handlers;
    decltype(m_paramHandlers) paramHandlers;
    decltype(m_contextHandlers) contextHandlers;
    {
        std::unique_lock lock(m_mutex);
        handlers.swap(m_handlers);
        paramHandlers.swap(m_paramHandlers);
        contextHandlers.swap(m_contextHandlers);
    }
}

bool BuiltinCommandBus::hasHandler(BuiltinCommand cmd) const {
    std::shared_lock lock(m_mutex);
    return m_contextHandlers.find(cmd) != m_contextHandlers.end() ||
           m_handlers.find(cmd) != m_handlers.end() ||
           m_paramHandlers.find(cmd) != m_paramHandlers.end();
}

void BuiltinCommandBus::setVolumeFeedbackSoundEnabled(bool enabled) noexcept {
    m_volumeFeedbackSoundEnabled.store(enabled, std::memory_order_release);
}

bool BuiltinCommandBus::isVolumeFeedbackSoundEnabled() const noexcept {
    return m_volumeFeedbackSoundEnabled.load(std::memory_order_acquire);
}

void BuiltinCommandBus::reloadVolumeFeedbackSoundFromConfig() noexcept {
    try {
        const bool enabled = ConfigManager::instance().get<bool>("/general/volumeFeedbackSound", false);
        m_volumeFeedbackSoundEnabled.store(enabled, std::memory_order_release);
    } catch (...) {
    }
}

void BuiltinCommandBus::setCloseTabFallbackPolicy(CloseTabFallbackPolicy policy) noexcept {
    m_closeTabFallbackPolicy.store(policy, std::memory_order_release);
}

CloseTabFallbackPolicy BuiltinCommandBus::closeTabFallbackPolicy() const noexcept {
    return m_closeTabFallbackPolicy.load(std::memory_order_acquire);
}

void BuiltinCommandBus::reloadCloseTabFallbackPolicyFromConfig() noexcept {
    try {
        const std::string raw = ConfigManager::instance().get<std::string>(
            "/gesture/closeTabFallbackPolicy", "passthrough");
        m_closeTabFallbackPolicy.store(parseCloseTabFallbackPolicy(raw), std::memory_order_release);
    } catch (...) {
    }
}

bool BuiltinCommandBus::shouldPlayVolumeFeedbackSound(
    bool enabled,
    bool muted,
    uint64_t nowMs,
    uint64_t lastPlayedMs) noexcept {
    if (!enabled || muted) {
        return false;
    }
    if (lastPlayedMs == 0 || nowMs < lastPlayedMs) {
        return true;
    }
    return (nowMs - lastPlayedMs) >= kVolumeFeedbackSoundMinIntervalMs;
}

void BuiltinCommandBus::scheduleVolumeFeedbackSound(bool muted, bool delayForSystemVolumeKey) const noexcept {
    const bool enabled = m_volumeFeedbackSoundEnabled.load(std::memory_order_acquire);
    const uint64_t nowMs = GetTickCount64();
    uint64_t prevMs = m_lastVolumeSoundTickMs.load(std::memory_order_acquire);
    while (true) {
        if (!shouldPlayVolumeFeedbackSound(enabled, muted, nowMs, prevMs)) {
            return;
        }
        if (m_lastVolumeSoundTickMs.compare_exchange_weak(
                prevMs, nowMs, std::memory_order_acq_rel, std::memory_order_acquire)) {
            break;
        }
    }

    if (!delayForSystemVolumeKey) {
        playSystemVolumeFeedbackCueNow();
        return;
    }

    // 系统音量键 (VK_VOLUME_UP/DOWN) 由 Windows 异步应用新音量：通过系统原生线程池定时器延后 25ms 发声，
    // 零额外常驻线程、零阻塞输入分发，且用户听到的 100% 是调节后的最新音量大小。
    std::lock_guard lock(m_volumeTimerMutex);
    if (!m_volumeSoundTimer) {
        m_volumeSoundTimer = CreateThreadpoolTimer(volumeFeedbackTimerCallback, nullptr, nullptr);
    }
    if (auto* timer = static_cast<PTP_TIMER>(m_volumeSoundTimer)) {
        FILETIME due{};
        const LONGLONG rel100ns = -static_cast<LONGLONG>(kSystemVolumeFeedbackDelayMs) * 10000LL;
        due.dwLowDateTime = static_cast<DWORD>(rel100ns & 0xFFFFFFFFULL);
        due.dwHighDateTime = static_cast<DWORD>((static_cast<ULONGLONG>(rel100ns) >> 32) & 0xFFFFFFFFULL);
        SetThreadpoolTimer(timer, &due, 0, 10);
    } else {
        playSystemVolumeFeedbackCueNow();
    }
}

void BuiltinCommandBus::setFeedbackToastSink(FeedbackToastSink sink) {
    std::unique_lock lock(m_mutex);
    m_toastSink = std::move(sink);
}

void BuiltinCommandBus::clearFeedbackToastSink() {
    FeedbackToastSink oldSink;
    {
        std::unique_lock lock(m_mutex);
        oldSink = std::move(m_toastSink);
        m_toastSink = nullptr;
    }
}

void BuiltinCommandBus::setGestureExecutionHooks(KeySenderHook keySender, TargetWindowResolverHook targetResolver) {
    std::unique_lock lock(m_mutex);
    m_gestureKeySender = std::move(keySender);
    m_gestureTargetResolver = std::move(targetResolver);
}

void BuiltinCommandBus::clearGestureExecutionHooks() {
    KeySenderHook oldKey;
    TargetWindowResolverHook oldTarget;
    {
        std::unique_lock lock(m_mutex);
        oldKey = std::move(m_gestureKeySender);
        oldTarget = std::move(m_gestureTargetResolver);
        m_gestureKeySender = nullptr;
        m_gestureTargetResolver = nullptr;
    }
}

bool BuiltinCommandBus::dispatchRegisteredHandler(
    BuiltinCommand cmd,
    const CommandExecutionContext& ctx) const noexcept {
    ContextHandler contextHandler;
    ParamHandler paramHandler;
    Handler handler;
    {
        std::shared_lock lock(m_mutex);
        if (const auto cit = m_contextHandlers.find(cmd); cit != m_contextHandlers.end()) {
            contextHandler = cit->second;
        } else if (const auto pit = m_paramHandlers.find(cmd); pit != m_paramHandlers.end()) {
            paramHandler = pit->second;
        } else if (const auto it = m_handlers.find(cmd); it != m_handlers.end()) {
            handler = it->second;
        }
    }
    try {
        if (contextHandler) {
            contextHandler(ctx);
            return true;
        }
        if (paramHandler) {
            paramHandler(ctx.param);
            return true;
        }
        if (handler) {
            handler();
            return true;
        }
    } catch (const std::exception& ex) {
        LOG_ERROR("BuiltinCommandBus: handler threw exception (cmd={}): {}", static_cast<int>(cmd), ex.what());
        return true;
    } catch (...) {
        LOG_ERROR("BuiltinCommandBus: handler threw unknown exception (cmd={})", static_cast<int>(cmd));
        return true;
    }
    LOG_WARN("应用级内置命令未注册 Handler: cmd={}", static_cast<int>(cmd));
    return false;
}

void BuiltinCommandBus::emitFeedbackToast(const std::string& utf8Text, int durationMs) const noexcept {
    if (utf8Text.empty()) return;
    FeedbackToastSink sink;
    {
        std::shared_lock lock(m_mutex);
        sink = m_toastSink;
    }
    bool delivered = false;
    if (sink) {
        try {
            delivered = sink(utf8Text, durationMs);
        } catch (...) {
            delivered = false;
        }
    }
    if (!delivered) {
        try {
            EventBus::instance().publish(ShowToastEvent{WinUtils::utf8ToWstring(utf8Text)});
        } catch (...) {
        }
    }
}

HWND BuiltinCommandBus::resolveTargetHwnd(const CommandExecutionContext& ctx) const noexcept {
    if (ctx.preferForegroundWindow) {
        HWND fg = normalizeRootHwnd(static_cast<HWND>(ctx.targetWindow));
        if (!fg) {
            fg = normalizeRootHwnd(GetForegroundWindow());
        }
        return fg;
    }

    TargetWindowResolverHook resolver;
    {
        std::shared_lock lock(m_mutex);
        resolver = m_gestureTargetResolver;
    }
    if (resolver) {
        try {
            HWND h = static_cast<HWND>(resolver(ctx.targetWindow));
            if (h && IsWindow(h)) return h;
        } catch (...) {
        }
    }

    HWND h = normalizeRootHwnd(static_cast<HWND>(ctx.targetWindow));
    if (h) return h;
    return normalizeRootHwnd(GetForegroundWindow());
}

void BuiltinCommandBus::dispatchComboKey(uint8_t modifiers,
                                         uint16_t vk,
                                         const CommandExecutionContext& ctx,
                                         bool globalBroadcast) const noexcept {
    void* targetPtr = globalBroadcast ? nullptr : static_cast<void*>(resolveTargetHwnd(ctx));
    if (!ctx.preferForegroundWindow) {
        KeySenderHook keySender;
        {
            std::shared_lock lock(m_mutex);
            keySender = m_gestureKeySender;
        }
        if (keySender) {
            try {
                keySender(modifiers, vk, targetPtr);
                return;
            } catch (...) {
            }
        }
    }
    sendCoreCommandKeyCombo(modifiers, vk, targetPtr);
}

void BuiltinCommandBus::execute(BuiltinCommand cmd, void* targetWindow, const std::string& param) const noexcept {
    CommandExecutionContext ctx;
    ctx.targetWindow = targetWindow;
    ctx.param = param;
    ctx.preferForegroundWindow = false;
    execute(cmd, ctx);
}

void BuiltinCommandBus::execute(BuiltinCommand cmd, const CommandExecutionContext& ctx) const noexcept {
    try {
        TraceId::Scope scope(TraceId::current());

        if (cmd == BuiltinCommand::QuickTranslate) {
            if (HWND target = resolveTargetHwnd(ctx);
                target && IsWindow(target) && target != GetForegroundWindow()) {
                SetForegroundWindow(target);
                Sleep(15);
            }
        }

        if (hasHandler(cmd)) {
            dispatchRegisteredHandler(cmd, ctx);
            return;
        }

        switch (cmd) {
            // ── 窗口管理（带系统桌面/任务栏保护，绝不误伤外壳） ──────────────────
            case BuiltinCommand::CloseWindow: {
                HWND h = resolveTargetHwnd(ctx);
                if (!h || isProtectedSystemShellWindow(h)) break;
                if (ctx.preferForegroundWindow) {
                    PostMessageW(h, WM_SYSCOMMAND, SC_CLOSE, 0);
                } else {
                    dispatchComboKey(MOD_ALT, VK_F4, ctx, false);
                }
                break;
            }
            case BuiltinCommand::MaximizeWindow: {
                HWND h = resolveTargetHwnd(ctx);
                if (h && !isProtectedSystemShellWindow(h)) {
                    ShowWindow(h, IsZoomed(h) ? SW_RESTORE : SW_MAXIMIZE);
                }
                break;
            }
            case BuiltinCommand::MinimizeWindow: {
                HWND h = resolveTargetHwnd(ctx);
                if (h && !isProtectedSystemShellWindow(h)) {
                    ShowWindow(h, SW_MINIMIZE);
                }
                break;
            }
            case BuiltinCommand::RestoreWindow: {
                HWND h = resolveTargetHwnd(ctx);
                if (h && !isProtectedSystemShellWindow(h)) {
                    ShowWindow(h, SW_RESTORE);
                }
                break;
            }
            case BuiltinCommand::ToggleTopmost: {
                HWND h = resolveTargetHwnd(ctx);
                if (!h || !IsWindow(h) || isProtectedSystemShellWindow(h)) break;
                if (WindowKitController::instance().tryToggleAlwaysOnTop(h)) {
                    break;
                }
                toggleTopmostSafe(h);
                break;
            }
            case BuiltinCommand::ToggleWindowTransparency: {
                toggleTransparencySafe(resolveTargetHwnd(ctx));
                break;
            }

            // ── 标签页 / 编辑 ──────────────────────────────────────────────────
            case BuiltinCommand::CloseTab: {
                HWND target = resolveTargetHwnd(ctx);
                if (!target || !IsWindow(target)) {
                    break;
                }
                const std::wstring targetCls = WinUtils::getWindowClassName(target);
                if (isProtectedSystemShellWindow(target) || isSystemDesktopOrShellClassNameCore(targetCls)) {
                    break;
                }

                // 鼠标手势路径优先委托手势按键注入管线（内部已与 Core 共享同一 CloseTabFallbackPolicy SSOT）
                if (!ctx.preferForegroundWindow) {
                    KeySenderHook keySender;
                    {
                        std::shared_lock lock(m_mutex);
                        keySender = m_gestureKeySender;
                    }
                    if (keySender) {
                        try {
                            keySender(MOD_CONTROL, 'W', static_cast<void*>(target));
                            break;
                        } catch (...) {
                        }
                    }
                }

                // 键盘重映射 / 触发角或无手势钩子直通路径：与 KeyStroke("Ctrl+W") 100% 复用同一策略判定与兜底关窗
                const CloseTabFallbackPolicy policy = m_closeTabFallbackPolicy.load(std::memory_order_acquire);
                std::string targetExeLower;
                if (policy == CloseTabFallbackPolicy::SmartClose) {
                    targetExeLower = WinUtils::toLower(WinUtils::getProcessNameFromWindow(target));
                }
                if (shouldCloseWindowForCloseTabAction(targetCls, policy, targetExeLower)) {
                    HWND closeTarget = resolveCloseableWindowCore(target);
                    if (closeTarget) {
                        PostMessageW(closeTarget, WM_SYSCOMMAND, SC_CLOSE, 0);
                        PostMessageW(closeTarget, WM_CLOSE, 0, 0);
                        if (postedCloseStillPendingCore(closeTarget, kCoreCloseObserveTimeoutMs)) {
                            sendCoreCommandKeyCombo(MOD_ALT, VK_F4, static_cast<void*>(closeTarget));
                        }
                    }
                    break;
                }
                sendCoreCommandKeyCombo(MOD_CONTROL, 'W', static_cast<void*>(target));
                break;
            }
            case BuiltinCommand::RestoreClosedTab:
                dispatchComboKey(MOD_CONTROL | MOD_SHIFT, 'T', ctx, false);
                break;
            case BuiltinCommand::DeleteKey:
                dispatchComboKey(0, VK_DELETE, ctx, false);
                break;
            case BuiltinCommand::BackspaceKey:
                dispatchComboKey(0, VK_BACK, ctx, false);
                break;
            case BuiltinCommand::WebSearch: {
                if (HWND target = resolveTargetHwnd(ctx);
                    target && IsWindow(target) && target != GetForegroundWindow()) {
                    SetForegroundWindow(target);
                    Sleep(15);
                }
                const std::string selectedUtf8 = WinUtils::captureSelectedText();
                if (!selectedUtf8.empty()) {
                    const std::wstring selectedWide = WinUtils::utf8ToWstring(selectedUtf8);
                    const std::wstring url = buildWebSearchUrl(selectedWide);
                    if (!url.empty()) {
                        (void)WinUtils::openUrl(url);
                    }
                }
                break;
            }

            // ── 全局多媒体控制 ─────────────────────────────────────────────────
            case BuiltinCommand::MediaNext:      dispatchComboKey(0, VK_MEDIA_NEXT_TRACK, ctx, true); break;
            case BuiltinCommand::MediaPrev:      dispatchComboKey(0, VK_MEDIA_PREV_TRACK, ctx, true); break;
            case BuiltinCommand::MediaPlayPause: dispatchComboKey(0, VK_MEDIA_PLAY_PAUSE, ctx, true); break;
            case BuiltinCommand::VolumeUp:
                dispatchComboKey(0, VK_VOLUME_UP, ctx, true);
                scheduleVolumeFeedbackSound(/*muted=*/false, /*delayForSystemVolumeKey=*/true);
                break;
            case BuiltinCommand::VolumeDown:
                dispatchComboKey(0, VK_VOLUME_DOWN, ctx, true);
                scheduleVolumeFeedbackSound(/*muted=*/false, /*delayForSystemVolumeKey=*/true);
                break;
            case BuiltinCommand::VolumeMute:     dispatchComboKey(0, VK_VOLUME_MUTE, ctx, true); break;

            // ── 硬件屏幕亮度控制（DDC/CI + WMI 双引擎异步合并） ─────────────────
            case BuiltinCommand::BrightnessUp:
            case BuiltinCommand::BrightnessDown: {
                POINT pt{};
                if (ctx.preferForegroundWindow) {
                    HWND fg = resolveTargetHwnd(ctx);
                    RECT rc{};
                    if (fg && GetWindowRect(fg, &rc) && rc.right > rc.left && rc.bottom > rc.top) {
                        pt = {(rc.left + rc.right) / 2, (rc.top + rc.bottom) / 2};
                    } else {
                        GetCursorPos(&pt);
                    }
                } else {
                    GetCursorPos(&pt);
                }
                const int delta = (cmd == BuiltinCommand::BrightnessUp)
                    ? kDefaultBrightnessStepPercent
                    : -kDefaultBrightnessStepPercent;
                MonitorBrightnessController::instance().adjustAtPointAsync(pt, delta, [this](int percent) {
                    const std::string pctStr = std::to_string(percent);
                    const std::string label = UiI18n::trFmtUtf8(
                        "亮度 {0}%", "Brightness {0}%", {pctStr});
                    emitFeedbackToast(label, 750);
                });
                break;
            }

            // ── 当前应用独立音量控制（WASAPI 多进程会话聚合） ───────────────────
            case BuiltinCommand::AppVolumeUp:
            case BuiltinCommand::AppVolumeDown:
            case BuiltinCommand::AppVolumeMute: {
                HWND target = resolveTargetHwnd(ctx);
                if (!target || !IsWindow(target)) {
                    target = GetForegroundWindow();
                }
                auto emitFeedback = [this](const AppVolumeResult& res) {
                    const std::string label = AppVolumeController::formatFeedbackText(res);
                    emitFeedbackToast(label, 900);
                    if (res.succeeded && !res.wasToggleMute && !res.muted && res.volumePercent > 0) {
                        scheduleVolumeFeedbackSound(/*muted=*/false, /*delayForSystemVolumeKey=*/false);
                    }
                };
                if (cmd == BuiltinCommand::AppVolumeMute) {
                    AppVolumeController::instance().toggleMuteAsync(target, std::move(emitFeedback));
                } else {
                    const int delta = (cmd == BuiltinCommand::AppVolumeUp)
                        ? kDefaultAppVolumeStepPercent
                        : -kDefaultAppVolumeStepPercent;
                    AppVolumeController::instance().adjustVolumeAsync(target, delta, std::move(emitFeedback));
                }
                break;
            }

            // ── 系统 / 桌面 ────────────────────────────────────────────────────
            case BuiltinCommand::ShowDesktop:        dispatchComboKey(MOD_WIN, 'D', ctx, true); break;
            case BuiltinCommand::ToggleDesktopIcons: (void)toggleDesktopIconsNative(); break;
            case BuiltinCommand::TaskView:           dispatchComboKey(MOD_WIN, VK_TAB, ctx, true); break;
            case BuiltinCommand::SwitchDesktop:      executeCoreStagedDesktopSwitch(/*next=*/true); break;
            case BuiltinCommand::PrevVirtualDesktop: executeCoreStagedDesktopSwitch(/*next=*/false); break;
            case BuiltinCommand::NextVirtualDesktop: executeCoreStagedDesktopSwitch(/*next=*/true); break;
            case BuiltinCommand::LockScreen:         LockWorkStation(); break;
            case BuiltinCommand::ShowStartMenu:      dispatchComboKey(0, VK_LWIN, ctx, true); break;
            case BuiltinCommand::ScrollToTop:
                executeSmartScrollToEdge(resolveTargetHwnd(ctx), /*toTop=*/true, ctx.preferForegroundWindow);
                break;
            case BuiltinCommand::ScrollToBottom:
                executeSmartScrollToEdge(resolveTargetHwnd(ctx), /*toTop=*/false, ctx.preferForegroundWindow);
                break;

            // ── 历史废弃槽位安全空操作 ──────────────────────────────────────────
            case BuiltinCommand::ShowRadialMenu:
                LOG_DEBUG("ShowRadialMenu command ignored (deprecated slot)");
                break;

            // ── 应用级（依赖宿主或插件注册 Handler） ────────────────────────────
            case BuiltinCommand::PauseGestures:
            case BuiltinCommand::DisableGesturesForCurrentApp:
            case BuiltinCommand::TakeScreenshot:
            case BuiltinCommand::StartRecording:
            case BuiltinCommand::ToggleSearch:
            case BuiltinCommand::PasteAsPin:
            case BuiltinCommand::QuickTranslate:
            case BuiltinCommand::WindowKitNextZone:
            case BuiltinCommand::WindowKitPrevZone:
            case BuiltinCommand::WindowKitRestoreZone:
            case BuiltinCommand::WindowKitMoveNextMonitor:
            case BuiltinCommand::WindowKitMinimizeToTray:
            case BuiltinCommand::WindowKitQuickSwitch:
            case BuiltinCommand::WindowKitOpenLayoutEditor:
            case BuiltinCommand::WindowKitApplyLayout:
            case BuiltinCommand::WindowKitLaunchWorkspace:
            case BuiltinCommand::WindowKitStartWorkspaceCapture:
            case BuiltinCommand::WindowKitRestoreAllTray:
            case BuiltinCommand::WindowKitRescueOffscreen:
            case BuiltinCommand::TranslateInPlaceReplace:
            case BuiltinCommand::OpenSuperPanel:
            case BuiltinCommand::CaptureRegionOcr:
            case BuiltinCommand::CaptureRegionOcrSilentCopy:
            case BuiltinCommand::CaptureRegionTranslate:
            case BuiltinCommand::ExecuteWorkflow:
            case BuiltinCommand::OpenTodo:
            case BuiltinCommand::ToggleScreenAnnotator:
            case BuiltinCommand::ConvertChineseScript:
            case BuiltinCommand::TakeScreenshotFromGestureBounds:
            case BuiltinCommand::CaptureRegionOcrSilentCopyFromGestureBounds:
                dispatchRegisteredHandler(cmd, ctx);
                break;
        }
    } catch (const std::exception& ex) {
        LOG_ERROR("BuiltinCommandBus: execute caught exception (cmd={}): {}", static_cast<int>(cmd), ex.what());
    } catch (...) {
        LOG_ERROR("BuiltinCommandBus: execute caught unknown exception (cmd={})", static_cast<int>(cmd));
    }
}

}  // namespace tools3000::core
