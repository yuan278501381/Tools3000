#include "ui/ExplorerTypeToSearchBridge.h"

#include "common/search_protocol/ExplorerTypeToSearchPolicy.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/DirectoryOpusHelper.h"
#include "core/utils/WinUtils.h"
#include "ui/NativeUiHostClient.h"

#include <nlohmann/json.hpp>
#include <string_view>
#include <thread>

namespace tools3000::ui {

namespace {
HWND resolveRootWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd)) {
        return nullptr;
    }
    HWND root = GetAncestor(hwnd, GA_ROOT);
    return (root && IsWindow(root)) ? root : hwnd;
}

bool isDirectoryOpusHostWindowClass(std::wstring_view rootClassName) noexcept {
    return tools3000::search_protocol::equalsIgnoreCaseAsciiWide(rootClassName, L"dopus.lister");
}

bool isDirectoryOpusNonListControlClass(std::wstring_view className) noexcept {
    using tools3000::search_protocol::equalsIgnoreCaseAsciiWide;
    using tools3000::search_protocol::startsWithIgnoreCaseAsciiWide;
    return tools3000::search_protocol::isExplorerTextInputOrPopupClass(className) ||
           tools3000::core::isDirectoryOpusPathControlClass(className) ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.tree") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.viewpane") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.metapane") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.findfield") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.searchfield") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.fayt") ||
           startsWithIgnoreCaseAsciiWide(className, L"dopus.inlinerename") ||
           equalsIgnoreCaseAsciiWide(className, L"dopus.utilitypanel");
}

/// 严格白名单判定焦点位于 Directory Opus 文件列表区（`dopus.filedisplay`、无文本插入符、非菜单态），
/// 100% 保护 DOpus 内联重命名 Edit、地址栏编辑态、FAYT 快速过滤框、搜索框与左侧目录树。
bool isDirectoryOpusFileListFocus(
    std::wstring_view focusClassName,
    const std::wstring_view* ancestorClasses,
    size_t ancestorCount,
    bool hasActiveCaret,
    bool inMenuMode) noexcept {
    if (hasActiveCaret || inMenuMode) {
        return false;
    }
    if (!tools3000::search_protocol::equalsIgnoreCaseAsciiWide(focusClassName, L"dopus.filedisplay")) {
        return false;
    }
    if (ancestorClasses != nullptr) {
        for (size_t i = 0; i < ancestorCount; ++i) {
            if (isDirectoryOpusNonListControlClass(ancestorClasses[i])) {
                return false;
            }
        }
    }
    return true;
}
} // namespace

ExplorerTypeToSearchBridge& ExplorerTypeToSearchBridge::instance() {
    static ExplorerTypeToSearchBridge s_inst;
    return s_inst;
}

ExplorerTypeToSearchBridge::~ExplorerTypeToSearchBridge() {
    uninstall();
}

void ExplorerTypeToSearchBridge::install(bool searchFeatureEnabledAtLaunch) {
    m_featureEnabled.store(searchFeatureEnabledAtLaunch, std::memory_order_release);
    syncConfigFromManager();

    if (m_installed.exchange(true, std::memory_order_acq_rel)) {
        return;
    }

    for (auto& slot : m_suppressedVks) {
        slot.store(0, std::memory_order_release);
    }

    tools3000::core::EventBus::instance().subscribe<tools3000::core::SearchStateChangedEvent>(
        [this](const tools3000::core::SearchStateChangedEvent& e) {
            setFeatureEnabled(e.enabled);
        });

    tools3000::core::EventBus::instance().subscribe<tools3000::core::ConfigChangedEvent>(
        [this](const tools3000::core::ConfigChangedEvent& e) {
            if (e.key == "*" || e.key == "/search" ||
                e.key == "/search/explorerTypeToSearch" || e.key == "/search/autoBypassFullscreen") {
                syncConfigFromManager();
            }
        });

    // 直连 ConfigManager::onChange：保证 mergePatch("*")、热加载磁盘配置与单键 set 均 0ms 原子热同步，
    // 彻底杜绝 UI 切换关闭后仅落盘但钩子内存缓存仍残留旧值的问题。
    m_configChangeListenerId = tools3000::core::ConfigManager::instance().onChange(
        [this](const std::string& key) {
            if (key.empty() || key == "*" || key == "/search" ||
                key == "/search/explorerTypeToSearch" || key == "/search/autoBypassFullscreen") {
                syncConfigFromManager();
            }
        });

    (void)tools3000::core::KeyboardHook::instance().install();
    tools3000::core::InputArbitrator::instance().setKeyboardSlot(
        tools3000::core::KeyboardSlotId::ExplorerDirectType,
        [this](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey) -> bool {
            return handleLowLevelKey(data, wParam);
        });
}

void ExplorerTypeToSearchBridge::uninstall() {
    if (!m_installed.exchange(false, std::memory_order_acq_rel)) {
        return;
    }
    if (m_configChangeListenerId != 0) {
        tools3000::core::ConfigManager::instance().removeOnChange(m_configChangeListenerId);
        m_configChangeListenerId = 0;
    }
    tools3000::core::InputArbitrator::instance().clearKeyboardSlot(
        tools3000::core::KeyboardSlotId::ExplorerDirectType);
    for (auto& slot : m_suppressedVks) {
        slot.store(0, std::memory_order_release);
    }
    std::lock_guard lock(m_burstMutex);
    m_pendingBurstChars.clear();
    m_pendingExplorerHwnd = nullptr;
}

void ExplorerTypeToSearchBridge::setFeatureEnabled(bool enabled) noexcept {
    m_featureEnabled.store(enabled, std::memory_order_release);
}

void ExplorerTypeToSearchBridge::syncConfigFromManager() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    m_settingEnabled.store(
        cfg.get<bool>(
            "/search/explorerTypeToSearch",
            tools3000::search_protocol::kDefaultExplorerTypeToSearchEnabled),
        std::memory_order_release);
    m_autoBypassFullscreen.store(cfg.get<bool>("/search/autoBypassFullscreen", true), std::memory_order_release);
}

void ExplorerTypeToSearchBridge::recordSuppressedVk(DWORD vk) noexcept {
    if (vk == 0) {
        return;
    }
    for (auto& slot : m_suppressedVks) {
        if (slot.load(std::memory_order_acquire) == vk) {
            return;
        }
    }
    for (auto& slot : m_suppressedVks) {
        DWORD expected = 0;
        if (slot.compare_exchange_strong(expected, vk, std::memory_order_acq_rel)) {
            return;
        }
    }
    m_suppressedVks[0].store(vk, std::memory_order_release);
}

bool ExplorerTypeToSearchBridge::consumeSuppressedVk(DWORD vk) noexcept {
    if (vk == 0) {
        return false;
    }
    for (auto& slot : m_suppressedVks) {
        DWORD expected = vk;
        if (slot.compare_exchange_strong(expected, 0, std::memory_order_acq_rel)) {
            return true;
        }
    }
    return false;
}

bool ExplorerTypeToSearchBridge::handleLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam) {
    if (!m_installed.load(std::memory_order_acquire)) {
        return false;
    }

    const DWORD vk = data.vkCode;
    if (wParam == WM_KEYUP || wParam == WM_SYSKEYUP) {
        return consumeSuppressedVk(vk);
    }

    if (wParam != WM_KEYDOWN) {
        return false;
    }

    if (!m_featureEnabled.load(std::memory_order_acquire) ||
        !m_settingEnabled.load(std::memory_order_acquire)) {
        return false;
    }

    const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool altDown  = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const bool winDown  = ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                          ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
    if (ctrlDown || altDown || winDown) {
        return false;
    }

    const bool shiftDown  = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
    const bool capsLockOn = (GetKeyState(VK_CAPITAL) & 0x0001) != 0;

    // 极速快路径：非可打印起始字符 10ns 内退出，绝不额外调 Win32 窗口查询
    const char quickChar = tools3000::search_protocol::resolveExplorerDirectTypeStarterChar(
        vk, shiftDown, capsLockOn);
    if (quickChar == '\0') {
        return false;
    }

    const HWND fg = GetForegroundWindow();
    const HWND fgRoot = resolveRootWindow(fg);
    if (!fgRoot || IsIconic(fgRoot)) {
        return false;
    }

    wchar_t rootClsBuf[64]{};
    const int rootClsLen = GetClassNameW(fgRoot, rootClsBuf, static_cast<int>(std::size(rootClsBuf)));
    if (rootClsLen <= 0) {
        return false;
    }
    const std::wstring_view rootClsView(rootClsBuf, static_cast<size_t>(rootClsLen));
    const bool isExplorerHost = tools3000::search_protocol::isExplorerHostWindowClass(rootClsView);
    const bool isDopusHost = !isExplorerHost && isDirectoryOpusHostWindowClass(rootClsView);
    if (!isExplorerHost && !isDopusHost) {
        return false;
    }

    const DWORD fgTid = GetWindowThreadProcessId(fgRoot, nullptr);
    if (fgTid == 0) {
        return false;
    }
    GUITHREADINFO gti{};
    gti.cbSize = sizeof(gti);
    if (!GetGUIThreadInfo(fgTid, &gti) || !gti.hwndFocus) {
        return false;
    }

    const bool hasActiveCaret = (gti.hwndCaret != nullptr);
    const bool inMenuMode = (gti.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)) != 0;

    wchar_t focusClsBuf[64]{};
    const int focusLen = GetClassNameW(gti.hwndFocus, focusClsBuf, static_cast<int>(std::size(focusClsBuf)));
    if (focusLen <= 0) {
        return false;
    }

    wchar_t ancBufs[6][64]{};
    std::wstring_view ancViews[6]{};
    size_t ancCount = 0;
    for (HWND cur = GetParent(gti.hwndFocus); cur && cur != fgRoot && ancCount < 6; cur = GetParent(cur)) {
        const int len = GetClassNameW(cur, ancBufs[ancCount], 64);
        if (len > 0) {
            ancViews[ancCount] = std::wstring_view(ancBufs[ancCount], static_cast<size_t>(len));
            ++ancCount;
        }
    }

    const std::wstring_view focusClsView(focusClsBuf, static_cast<size_t>(focusLen));
    tools3000::search_protocol::ExplorerTypeToSearchContext ctx{};
    ctx.featureEnabled = true;
    ctx.settingEnabled = true;
    ctx.isKeyDown = true;
    ctx.isInjected = (data.flags & LLKHF_INJECTED) != 0;
    ctx.ctrlDown = ctrlDown;
    ctx.altDown = altDown;
    ctx.winDown = winDown;
    ctx.shiftDown = shiftDown;
    ctx.capsLockOn = capsLockOn;
    ctx.isExplorerHostWindow = isExplorerHost || isDopusHost;
    ctx.isFileListFocus = isExplorerHost
        ? tools3000::search_protocol::isExplorerFileListFocus(
              focusClsView, ancViews, ancCount, hasActiveCaret, inMenuMode)
        : isDirectoryOpusFileListFocus(
              focusClsView, ancViews, ancCount, hasActiveCaret, inMenuMode);

    const auto decision = tools3000::search_protocol::evaluateExplorerTypeToSearch(vk, ctx);
    if (!decision.shouldTrigger) {
        return false;
    }

    if (!NativeUiHostClient::isGpuiHostAvailable()) {
        return false;
    }

    // 记录配对按键并吞掉此次首击（彻底阻止 Explorer 原生首字母跳选）
    recordSuppressedVk(vk);

    const uint64_t nowMs = GetTickCount64();
    bool needSpawn = false;
    {
        std::lock_guard lock(m_burstMutex);
        const uint64_t prevTick = m_lastBurstTickMs.load(std::memory_order_acquire);
        if (prevTick == 0 || nowMs < prevTick || (nowMs - prevTick) > kBurstJoinWindowMs ||
            m_pendingExplorerHwnd != fgRoot) {
            m_pendingBurstChars.clear();
            m_pendingExplorerHwnd = fgRoot;
        }
        if (m_pendingBurstChars.size() < kMaxBurstChars) {
            m_pendingBurstChars.push_back(decision.starterChar);
        }
        m_lastBurstTickMs.store(nowMs, std::memory_order_release);
        if (!m_dispatchInFlight.exchange(true, std::memory_order_acq_rel)) {
            needSpawn = true;
        }
    }

    if (needSpawn) {
        dispatchBurstAsync(fgRoot);
    }
    return true;
}

void ExplorerTypeToSearchBridge::dispatchBurstAsync(HWND explorerRootHwnd) {
    std::thread([this, explorerRootHwnd]() {
        // 全屏免打扰校验放到异步线程，杜绝钩子线程阻塞
        if (m_autoBypassFullscreen.load(std::memory_order_acquire) &&
            explorerRootHwnd &&
            tools3000::core::WinUtils::shouldBypassOverlaysForWindow(explorerRootHwnd)) {
            std::lock_guard lock(m_burstMutex);
            m_pendingBurstChars.clear();
            m_dispatchInFlight.store(false, std::memory_order_release);
            return;
        }

        // 在后台线程探测 Explorer / Directory Opus 当前活动目录（优先命中预热缓存，未命中给足有界预算）
        const std::string detectedFolder =
            tools3000::core::detectActiveFolderForSearch(explorerRootHwnd, /*forceCurrentFolderScope=*/true);

        std::string burstQuery;
        {
            std::lock_guard lock(m_burstMutex);
            burstQuery.swap(m_pendingBurstChars);
            m_pendingExplorerHwnd = nullptr;
            m_dispatchInFlight.store(false, std::memory_order_release);
        }

        if (burstQuery.empty() || !m_featureEnabled.load(std::memory_order_acquire)) {
            return;
        }

        auto& gpui = NativeUiHostClient::gpuiInstance();
        if (!gpui.ensureConnected(4000)) {
            return;
        }

        gpui.grantForegroundToHost();
        gpui.sendCommand(
            "search",
            "show",
            {
                {"initialQuery", burstQuery},
                {"folderScope", detectedFolder},
                {"syncFolderScope", true}
            });
        if (detectedFolder.empty()) {
            const DWORD hostPid = gpui.hostPid();
            tools3000::core::resolveActiveFolderAsyncFallback(
                explorerRootHwnd,
                [hostPid](std::string lateFolder) {
                    if (lateFolder.empty() || hostPid == 0) return;
                    const HWND curFg = GetForegroundWindow();
                    DWORD curFgPid = 0;
                    if (curFg) GetWindowThreadProcessId(curFg, &curFgPid);
                    if (curFgPid == hostPid) {
                        (void)NativeUiHostClient::gpuiInstance().sendEvent(
                            "search", "tools3000:setFolderScope", {{"folderScope", lateFolder}});
                    }
                });
        }

        // 严格遵守 DEMAND_START：仅在用户显式在 Explorer 打字呼出搜索时按需唤醒索引服务
        tools3000::core::MessageBridge::instance().handleMessageAsync(
            R"({"id":0,"method":"search.windowShown","params":{}})", [](std::string) {});
        tools3000::core::MessageBridge::instance().handleMessageAsync(
            R"({"id":0,"method":"search.warmup","params":{}})", [](std::string) {});
    }).detach();
}

} // namespace tools3000::ui
