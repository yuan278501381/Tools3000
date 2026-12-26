// ─────────────────────────────────────────────────────────────────────────────
// SlintClipboardWindow.cpp — 纯原生 GPUI Multi-Call 剪贴板悬浮面板宿主控制器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/SlintClipboardWindow.h"
#include "ui/ClipboardHoverPreviewWindow.h"
#include "ui/ClipboardPinDragSession.h"
#include "ui/ClipboardPopupPolicy.h"
#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"
#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardNativeDrag.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/stats/StatsManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/VirtualDesktopController.h"
#include "core/utils/WinUtils.h"

#include <dwmapi.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <cwctype>
#include <memory>
#include <thread>

using json = nlohmann::json;

namespace tools3000::ui {

namespace {

constexpr uint32_t kClipboardQueryLimit = 5000;
constexpr uint32_t kClipboardFirstPaintLimit = 48;

inline std::vector<uint64_t> extractUint64Array(const json& msg, const char* key) {
    return ClipboardPopupPolicy::extractJsonUint64Array(msg, key);
}

std::wstring extractTextForCaptureEditor(
    tools3000::clipboard::ClipboardManager& mgr,
    const std::vector<uint64_t>& ids,
    const std::string& sep) {
    std::string combined;
    size_t added = 0;
    for (uint64_t id : ids) {
        const auto item = mgr.getItem(id);
        if (!item.is_object()) continue;
        const std::string kind = item.value("kind", "text");
        if (kind == "image" || kind == "files") continue;
        const std::string text = item.value("text", "");
        if (text.empty()) continue;
        if (added++ > 0) combined.append(sep);
        combined.append(text);
    }
    return tools3000::core::WinUtils::utf8ToWstring(combined);
}

std::filesystem::path locateNotoFontWoff2BesideExe() noexcept {
    try {
        const auto exeDir = tools3000::core::WinUtils::getExeDirectory();
        const std::array<std::filesystem::path, 3> dirs = {
            exeDir / L"resources" / L"fonts",
            exeDir.parent_path().parent_path() / L"resources" / L"fonts",
            exeDir.parent_path().parent_path().parent_path() / L"resources" / L"fonts",
        };
        std::error_code ec;
        for (const auto& dir : dirs) {
            if (!std::filesystem::is_directory(dir, ec)) continue;
            for (const auto& entry : std::filesystem::directory_iterator(dir, ec)) {
                if (!entry.is_regular_file(ec)) continue;
                std::wstring name = entry.path().filename().wstring();
                std::transform(name.begin(), name.end(), name.begin(), ::towlower);
                if (name.rfind(L"noto-sans-sc-500", 0) == 0 &&
                    name.size() > 6 && name.compare(name.size() - 6, 6, L".woff2") == 0) {
                    return entry.path();
                }
            }
        }
    } catch (...) {
    }
    return {};
}

std::string queryMonitorDeviceName(HMONITOR mon) {
    if (!mon) return {};
    MONITORINFOEXW mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(mon, &mi)) return {};
    return tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
}

std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> enumerateClipboardMonitors() {
    std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> out;
    struct EnumCtx {
        std::vector<ClipboardPopupPolicy::MonitorLayoutTarget>* list;
    } ctx{&out};

    EnumDisplayMonitors(
        nullptr,
        nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<EnumCtx*>(lp);
            MONITORINFOEXW mi{};
            mi.cbSize = sizeof(mi);
            if (!GetMonitorInfoW(hMon, &mi)) return TRUE;
            ClipboardPopupPolicy::MonitorLayoutTarget item;
            item.deviceName = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
            item.workArea = mi.rcWork;
            item.dpi = tools3000::core::dpi::effectiveDpiForMonitor(hMon);
            item.isPrimary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
            c->list->push_back(std::move(item));
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));
    return out;
}

ClipboardPopupPolicy::ResolvedPlacement resolveLiveClipboardPlacement(
    const tools3000::clipboard::ClipboardSettings& cfg,
    float& outUiScale) {
    POINT cursorPt{};
    const bool hasCursor = (GetCursorPos(&cursorPt) != FALSE);
    const HMONITOR mon = (cfg.windowPositionMode == "follow_mouse" && hasCursor)
        ? tools3000::core::dpi::monitorAtPoint(cursorPt)
        : tools3000::core::dpi::activeMonitor();
    outUiScale = tools3000::core::WinUtils::getUserUiScaleMultiplierForMonitor(mon);
    auto pin = ClipboardPopupPolicy::buildScaledPlacementInput(cfg, outUiScale);
    pin.hasCursorPos = hasCursor;
    pin.cursorX = cursorPt.x;
    pin.cursorY = cursorPt.y;
    return ClipboardPopupPolicy::resolveTargetPlacement(pin, enumerateClipboardMonitors(), queryMonitorDeviceName(mon));
}

void notifyClipboardRuntimeMissingToast() {
    tools3000::core::EventBus::instance().publish(tools3000::core::ShowToastEvent{
        tools3000::core::trW(
            L"剪贴板组件缺失或损坏，请修复或重新安装 Tools3000",
            L"Clipboard UI component is missing or damaged. Please repair or reinstall Tools3000")
    });
}

bool writePlainUtf16ToClipboardBypass(const std::wstring& wtext) {
    if (wtext.empty()) return false;
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    mgr.beginInternalClipboardBypass();
    bool ok = false;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (clipSession.open(nullptr, 5, 10)) {
            EmptyClipboard();
            const size_t bytes = (wtext.size() + 1) * sizeof(wchar_t);
            HGLOBAL hMem = GlobalAlloc(GMEM_MOVEABLE, bytes);
            if (hMem) {
                void* ptr = GlobalLock(hMem);
                if (ptr) {
                    memcpy(ptr, wtext.c_str(), bytes);
                    GlobalUnlock(hMem);
                    ok = (SetClipboardData(CF_UNICODETEXT, hMem) != nullptr);
                }
                if (!ok) GlobalFree(hMem);
            }
        }
    }
    mgr.endInternalClipboardBypass(GetClipboardSequenceNumber());
    return ok;
}

}  // namespace

// ─────────────────────────────────────────────────────────────────────────────
// 全局多态宿主入口 (IClipboardPopupHost.h 实现 — 唯一纯原生 GPUI 后端)
// ─────────────────────────────────────────────────────────────────────────────

IClipboardPopupHost& activeClipboardPopupHost() {
    return SlintClipboardWindow::instance();
}

bool isAnyClipboardPopupVisible() noexcept {
    return SlintClipboardWindow::instance().isVisible();
}

void destroyAllClipboardPopupHosts() {
    SlintClipboardWindow::instance().destroy();
}

// ─────────────────────────────────────────────────────────────────────────────
// SlintClipboardWindow 实现
// ─────────────────────────────────────────────────────────────────────────────

SlintClipboardWindow& SlintClipboardWindow::instance() {
    static SlintClipboardWindow inst;
    return inst;
}

SlintClipboardWindow::~SlintClipboardWindow() {
    destroy();
}

std::filesystem::path SlintClipboardWindow::resolveDllPath() {
    return NativeUiHostClient::resolveHostExePath(kGpuiHostExeName);
}

bool SlintClipboardWindow::isDllAvailable() {
    return NativeUiHostClient::isGpuiHostAvailable();
}

bool SlintClipboardWindow::sendHostCmd(const std::string& method, const json& payload) const {
    auto& client = NativeUiHostClient::clipboardInstance();
    if (!client.isConnected()) {
        return false;
    }
    return client.sendCommand("clipboard", method, payload);
}

tools3000::core::DiskAwarePopupPolicy SlintClipboardWindow::resolveActivePolicy() const noexcept {
    return tools3000::core::currentDiskAwarePopupPolicy(
        tools3000::clipboard::ClipboardManager::instance().getDataDir());
}

void SlintClipboardWindow::prefetchRuntimeAssetsToOsCache(const std::atomic<bool>& cancelled) const noexcept {
    if (cancelled.load(std::memory_order_acquire)) return;
    const auto hostPath = resolveDllPath();
    if (!hostPath.empty()) {
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(hostPath, 32ULL * 1024ULL * 1024ULL);
    }
    if (cancelled.load(std::memory_order_acquire)) return;
    const auto fontPath = locateNotoFontWoff2BesideExe();
    if (!fontPath.empty()) {
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(fontPath, 4ULL * 1024ULL * 1024ULL);
    }
}

void SlintClipboardWindow::scheduleStartupWarmupIfEnabled() {
    if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
        cancelStartupWarmup();
        return;
    }
    if (!isDllAvailable()) {
        return;
    }
    if (m_loadState.load(std::memory_order_acquire) == RuntimeLoadState::Ready &&
        NativeUiHostClient::clipboardInstance().isConnected()) {
        return;
    }

    const auto policy = resolveActivePolicy();
    if (policy.prewarmMode == tools3000::core::DiskAwarePrewarmMode::None) {
        LOG_INFO("SlintClipboardWindow: startup warmup skipped by hardware policy (tier={}, hdd={})",
                 tools3000::core::memoryTierToString(policy.memoryTier),
                 policy.effectiveRotationalStorage);
        return;
    }

    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    const auto mode = policy.prewarmMode;
    LOG_INFO(
        "SlintClipboardWindow: scheduling startup warmup (mode={}, delayMs={}, tier={}, hdd={}, win10={})",
        tools3000::core::prewarmModeToString(mode),
        policy.prewarmDelayMs,
        tools3000::core::memoryTierToString(policy.memoryTier),
        policy.effectiveRotationalStorage,
        policy.isWin10LegacyChrome);

    m_warmupController.schedule(
        policy.prewarmDelayMs,
        [this, gen]() -> bool {
            return gen == m_generation.load(std::memory_order_acquire) &&
                   tools3000::clipboard::ClipboardManager::instance().isEnabled() &&
                   m_loadState.load(std::memory_order_acquire) == RuntimeLoadState::Unloaded;
        },
        [this, gen, mode](const std::atomic<bool>& cancelled) {
            if (cancelled.load(std::memory_order_acquire) ||
                gen != m_generation.load(std::memory_order_acquire)) {
                return;
            }
            prefetchRuntimeAssetsToOsCache(cancelled);

            if (mode == tools3000::core::DiskAwarePrewarmMode::PrefetchAndWarmRuntime &&
                !cancelled.load(std::memory_order_acquire) &&
                gen == m_generation.load(std::memory_order_acquire) &&
                tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
                tools3000::core::MainThreadDispatcher::instance().post([this, gen]() {
                    if (gen != m_generation.load(std::memory_order_acquire)) return;
                    if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) return;
                    if (m_loadState.load(std::memory_order_acquire) == RuntimeLoadState::Unloaded) {
                        beginAsyncRuntimeLoad(true);
                    }
                });
            }
        },
        policy.useBackgroundIoForPrefetch);
}

void SlintClipboardWindow::cancelStartupWarmup() {
    m_pendingShowAfterLoad.store(false, std::memory_order_release);
    m_warmupController.cancel();
}

void SlintClipboardWindow::joinAsyncLoadThread() noexcept {
    m_loadThread.join();
}

void SlintClipboardWindow::registerHostListeners() {
    if (m_hostListenersRegistered) return;
    m_hostListenersRegistered = true;

    auto& client = NativeUiHostClient::clipboardInstance();
    const uint64_t gen = m_generation.load(std::memory_order_acquire);

    client.registerTargetEventListener(
        "clipboard",
        [this, gen](const std::string& method, const json& payload) {
            if (gen != m_generation.load(std::memory_order_acquire)) return;

            if (method == "diagnostics") {
                std::lock_guard<std::mutex> lock(m_diagMutex);
                m_lastDiagnosticsJson = payload.dump(-1, ' ', false, json::error_handler_t::replace);
                return;
            }

            if (method == "nativeDragStarted" || method == "pinDragStarted") {
                m_inNativeDrag.store(true, std::memory_order_release);
                m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
                ClipboardHoverPreviewWindow::instance().setSuppressed(true);
                ClipboardHoverPreviewWindow::instance().cancelAndHideAsync();
                return;
            }

            const uint64_t hoverGen = m_hoverPreviewGeneration.load(std::memory_order_acquire);
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                (void)dispatcher.post([this, gen, hoverGen, method, payload]() {
                    if (gen != m_generation.load(std::memory_order_acquire)) return;
                    handleHostEventOnMainThread(method, payload, hoverGen);
                });
            } else {
                handleHostEventOnMainThread(method, payload, hoverGen);
            }
        });

    client.registerReadyListener(
        "slint_clipboard_window",
        [this, gen](const json& /*hostInfo*/) {
            if (gen != m_generation.load(std::memory_order_acquire)) return;
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                (void)dispatcher.post([this, gen]() {
                    if (gen != m_generation.load(std::memory_order_acquire)) return;
                    if (m_runtimeInitialized && NativeUiHostClient::clipboardInstance().isConnected()) {
                        {
                            std::lock_guard<std::mutex> lock(m_sentAppsMutex);
                            m_sentAppKeys.clear();
                        }
                        pushBootstrapConfigNow();
                        pushAppearanceNow();
                        pushSettingsNow();
                        pushGroupsNow();
                        pushQueueStateNow();
                        pushWindowStateNow();
                    }
                });
            }
        });
}

void SlintClipboardWindow::unregisterHostListeners() {
    if (!m_hostListenersRegistered) return;
    auto& client = NativeUiHostClient::clipboardInstance();
    client.unregisterTargetEventListener("clipboard");
    client.unregisterReadyListener("slint_clipboard_window");
    m_hostListenersRegistered = false;
}

void SlintClipboardWindow::pushBootstrapConfigNow() {
    const std::string blobsDirUtf8 = tools3000::core::WinUtils::pathToUtf8(
        tools3000::clipboard::ClipboardManager::instance().getBlobsDir());
    if (!blobsDirUtf8.empty()) {
        (void)sendHostCmd("setBlobsDir", json{{"blobsDir", blobsDirUtf8}});
    }
    const auto policy = resolveActivePolicy();
    (void)sendHostCmd("configureCacheBudget", json{{"maxThumbs", policy.maxThumbEntries}});
}

void SlintClipboardWindow::onHostReadyOnMainThread() {
    m_runtimeInitialized = true;
    m_loadState.store(RuntimeLoadState::Ready, std::memory_order_release);

    registerHostListeners();
    registerEventPushers();
    pushBootstrapConfigNow();
    pushAppearanceNow();
    pushSettingsNow();
    pushGroupsNow();
    pushQueueStateNow();

    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    (void)m_lowMemoryObserver.start(
        [this, gen]() {
            if (gen != m_generation.load(std::memory_order_acquire)) return;
            cleanupIdleWindowResources(IdleCleanupStage::LowMemory);
        },
        60'000u);

    const auto policy = resolveActivePolicy();
    LOG_INFO(
        "SlintClipboardWindow: GPUI clipboard role host ready (pid={}, maxThumbs={}, hdd={}, purgeIdleMs={})",
        NativeUiHostClient::clipboardInstance().hostPid(),
        policy.maxThumbEntries,
        policy.effectiveRotationalStorage,
        policy.windowPurgeIdleMs);
}

bool SlintClipboardWindow::ensureRuntimeLoadedSync() {
    auto& client = NativeUiHostClient::clipboardInstance();
    if (m_runtimeInitialized && client.isConnected()) {
        m_loadState.store(RuntimeLoadState::Ready, std::memory_order_release);
        return true;
    }
    if (!isDllAvailable()) {
        LOG_WARN("SlintClipboardWindow: Tools3000_GpuiHost.exe not found");
        m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
        return false;
    }
    registerHostListeners();
    if (!client.ensureConnected(4000)) {
        LOG_ERROR("SlintClipboardWindow: failed to connect to GPUI clipboard role host");
        m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
        return false;
    }
    onHostReadyOnMainThread();
    return true;
}

void SlintClipboardWindow::beginAsyncRuntimeLoad(bool lowPriorityIo) {
    RuntimeLoadState expected = RuntimeLoadState::Unloaded;
    if (!m_loadState.compare_exchange_strong(expected, RuntimeLoadState::Loading, std::memory_order_acq_rel)) {
        if (expected == RuntimeLoadState::Failed) {
            if (!m_loadState.compare_exchange_strong(expected, RuntimeLoadState::Loading, std::memory_order_acq_rel)) {
                return;
            }
        } else {
            return;
        }
    }

    joinAsyncLoadThread();
    registerHostListeners();

    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    const auto hostPath = resolveDllPath();

    m_loadThread.start([this, gen, hostPath, lowPriorityIo]() {
        bool connectedOk = false;
        if (!hostPath.empty()) {
            {
                tools3000::core::ScopedBackgroundIoPriority bgIo(lowPriorityIo);
                (void)tools3000::core::WinUtils::prefetchFileToOsCache(hostPath, 32ULL * 1024ULL * 1024ULL);
            }
            if (gen == m_generation.load(std::memory_order_acquire)) {
                connectedOk = NativeUiHostClient::clipboardInstance().ensureConnected(4000);
            }
        }

        if (gen != m_generation.load(std::memory_order_acquire)) {
            return;
        }

        const bool posted = tools3000::core::MainThreadDispatcher::instance().post(
            [this, gen, connectedOk, hostPath]() {
                if (gen != m_generation.load(std::memory_order_acquire)) {
                    return;
                }
                if (!connectedOk) {
                    m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
                    LOG_ERROR(
                        "SlintClipboardWindow: async GPUI clipboard role host connect failed (exe={})",
                        tools3000::core::WinUtils::wstringToUtf8(hostPath.wstring()));
                    if (m_pendingShowAfterLoad.exchange(false, std::memory_order_acq_rel) &&
                        tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
                        notifyClipboardRuntimeMissingToast();
                    }
                    return;
                }

                onHostReadyOnMainThread();

                if (m_pendingShowAfterLoad.exchange(false, std::memory_order_acq_rel) &&
                    tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
                    completeShowOnMainThread();
                }
            });
        if (!posted) {
            m_loadState.store(RuntimeLoadState::Unloaded, std::memory_order_release);
        }
    });
}

void SlintClipboardWindow::registerEventPushers() {
    if (m_eventPusherRegistered) return;
    m_eventPusherRegistered = true;
    const uint64_t gen = m_generation.load();
    tools3000::core::MessageBridge::instance().registerEventPusher(
        "slint_clipboard_window",
        [this, gen](const std::string& eventName, const json& /*data*/) {
            if (gen != m_generation.load() || !m_runtimeInitialized) return;
            if (eventName == "appearance:changed") {
                tools3000::core::MainThreadDispatcher::instance().post([this, gen]() {
                    if (gen != m_generation.load() || !m_runtimeInitialized) return;
                    pushAppearanceNow();
                });
                return;
            }
            if (eventName == "clipboard:settingsChanged" || eventName == "hotkeys:changed") {
                tools3000::core::MainThreadDispatcher::instance().post([this, gen]() {
                    if (gen != m_generation.load() || !m_runtimeInitialized) return;
                    pushSettingsNow();
                    pushWindowStateNow();
                });
                return;
            }
        });
}

void SlintClipboardWindow::unregisterEventPushers() {
    if (!m_eventPusherRegistered) return;
    tools3000::core::MessageBridge::instance().unregisterEventPusher("slint_clipboard_window");
    m_eventPusherRegistered = false;
}

void SlintClipboardWindow::pushAppearanceNow() {
    if (!m_runtimeInitialized) return;
    const bool dark = tools3000::core::NativeThemePalette::isEffectiveDarkMode();
    const std::string accent =
        tools3000::core::ConfigManager::instance().get<std::string>("/general/accentColor", "blue");
    const std::string fontFamily =
        tools3000::core::ConfigManager::instance().get<std::string>("/general/fontFamily", "auto");
    const std::string langTag = tools3000::core::UiI18n::getEffectiveLanguageTag();
    const bool isRtl = tools3000::core::UiI18n::isEffectiveLanguageRtl();
    const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
    HMONITOR mon = (selfHwnd && IsWindow(selfHwnd)) ? MonitorFromWindow(selfHwnd, MONITOR_DEFAULTTONEAREST) : nullptr;
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    const float uiScale = tools3000::core::WinUtils::getUserUiScaleMultiplierForMonitor(mon);

    json customOverrides = json::object();
    const std::string packId = tools3000::core::UiI18n::getActiveCustomPackId();
    if (!packId.empty()) {
        tools3000::core::CustomLanguagePackMeta meta{};
        std::string uiJson;
        bool isOfficialOverride = false;
        std::string officialTag;
        if (tools3000::core::UiI18n::loadCustomLanguagePackUiPayload(
                packId, meta, uiJson, isOfficialOverride, officialTag) && !uiJson.empty()) {
            customOverrides = ClipboardPopupPolicy::extractClipboardCustomLanguageOverrides(uiJson);
        }
    }

    json payload = {
        {"dark", dark},
        {"accentColor", accent},
        {"fontFamily", fontFamily},
        {"languageTag", langTag},
        {"isRtl", isRtl},
        {"uiScale", uiScale},
        {"customOverrides", customOverrides},
    };
    (void)sendHostCmd("setAppearance", payload);
}

void SlintClipboardWindow::pushSettingsNow() {
    if (!m_runtimeInitialized) return;
    const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    json payload = {
        {"autoPaste", s.autoPaste},
        {"plainTextByDefault", s.plainTextByDefault},
        {"hidePinnedInOtherCategories", s.hidePinnedInOtherCategories},
        {"hideOnBlur", s.hideOnBlur},
        {"hideOnPaste", s.hideOnPaste},
        {"hideOnPin", s.hideOnPin},
        {"keepOpenAfterDrag", s.keepOpenAfterDrag},
        {"singleClickPaste", s.singleClickPaste},
        {"listDensity", s.listDensity},
        {"rememberDensityPerCategory", s.rememberDensityPerCategory},
        {"densityScopeHintDismissed", s.densityScopeHintDismissed || s.rememberDensityPerCategory},
        {"listDensityByCategory", tools3000::clipboard::ClipboardManager::listDensityByCategoryToJson(s.listDensityByCategory)},
        {"showPreviewPane", s.showPreviewPane},
        {"minimalMode", s.minimalMode},
        {"hoverPreviewMode", s.hoverPreviewMode},
        {"windowPositionMode", s.windowPositionMode},
        {"lockWindowBounds", s.lockWindowBounds},
        {"pasteQueuePasteHotkey", s.pasteQueuePasteHotkey},
        {"pasteQueueRecordHotkey", s.pasteQueueRecordHotkey},
        {"pasteQueueHijackCtrlV", s.pasteQueueHijackCtrlV},
        {"trashRetentionDays", s.trashRetentionDays},
        {"pinPasteHotkey",
         tools3000::core::HotkeyManager::instance().resolveHotkeyDisplayString("Pin Paste", "F3")},
    };
    (void)sendHostCmd("setSettings", payload);
}

void SlintClipboardWindow::pushGroupsNow() {
    if (!m_runtimeInitialized) return;
    const std::string raw = tools3000::clipboard::ClipboardManager::instance().listGroupsRawJson();
    json parsed = json::parse(raw, nullptr, false);
    if (!parsed.is_discarded()) {
        (void)sendHostCmd("setGroups", parsed);
    }
}

void SlintClipboardWindow::pushQueueStateNow() {
    if (!m_runtimeInitialized) return;
    const auto q = tools3000::clipboard::ClipboardManager::instance().getPasteQueueStateJson();
    (void)sendHostCmd("setQueueState", q);
}

void SlintClipboardWindow::pushWindowStateNow() {
    if (!m_runtimeInitialized) return;
    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    const bool fixedMode = (cfg.windowPositionMode == "fixed");
    json payload = {
        {"pinned", m_pinned},
        {"maximized", m_maximized},
        {"positionMode", cfg.windowPositionMode},
        {"fixedLocked", fixedMode},
        {"lockBounds", fixedMode && cfg.lockWindowBounds},
        {"sizeLocked", cfg.lockWindowBounds},
    };
    (void)sendHostCmd("setWindowState", payload);
}

void SlintClipboardWindow::pushIncrementalAppMeta(
    const std::vector<std::string>& rawSourceApps,
    size_t maxMissingExtractPerCall) {
    if (!m_runtimeInitialized || rawSourceApps.empty()) return;

    std::vector<std::string> unseen;
    {
        std::lock_guard<std::mutex> lock(m_sentAppsMutex);
        for (const auto& raw : rawSourceApps) {
            const std::string key = tools3000::clipboard::ClipboardManager::normalizeProcessKey(raw);
            if (!key.empty() && m_sentAppKeys.find(key) == m_sentAppKeys.end()) {
                unseen.push_back(raw);
            }
        }
    }
    if (unseen.empty()) return;

    const auto resolved = tools3000::clipboard::ClipboardManager::instance().resolveSourceAppsMetadata(
        unseen, maxMissingExtractPerCall);
    if (resolved.empty()) return;

    json map = json::object();
    {
        std::lock_guard<std::mutex> lock(m_sentAppsMutex);
        for (const auto& [key, meta] : resolved) {
            m_sentAppKeys.insert(key);
            map[key] = {
                {"name", meta.displayName},
                {"exePath", meta.exePath},
                {"iconDataUrl", meta.iconDataUrl},
            };
        }
    }
    if (!map.empty()) {
        (void)sendHostCmd("upsertAppMeta", json{{"apps", map}});
    }
}

void SlintClipboardWindow::pushQueryAsync(
    const std::string& query,
    const std::string& kind,
    const std::string& groupId,
    bool excludePinned,
    uint64_t reqSeq) {
    if (!m_runtimeInitialized) return;
    m_lastQuery = query;
    m_lastKind = kind;
    m_lastGroupId = groupId;
    m_lastExcludePinned = excludePinned;
    if (reqSeq != 0) m_lastQuerySeq = reqSeq;

    const uint64_t dispatchEpoch = m_queryDispatchEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    if (!mgr.isStoreReady()) {
        (void)sendHostCmd("setLoading", json{{"loading", true}});
        mgr.triggerDeferredStoreLoad();
        return;
    }

    const std::string firstRaw = mgr.queryItemsRawJson(
        query, kind, kClipboardFirstPaintLimit, 0, groupId, excludePinned);
    json firstParsed = json::parse(firstRaw, nullptr, false);
    if (!firstParsed.is_discarded()) {
        (void)sendHostCmd("setItemsSnapshot", json{{"snapshot", std::move(firstParsed)}, {"requestSeq", reqSeq}});
    }

    const uint64_t matchedCount = ClipboardPopupPolicy::extractJsonUnsignedFieldFast(firstRaw, "\"matched\":");
    const bool needStage2Full = (matchedCount > kClipboardFirstPaintLimit);
    const auto policy = resolveActivePolicy();
    const size_t appMetaLimit = policy.appMetaBatchLimit;
    const uint64_t gen = m_generation.load(std::memory_order_acquire);

    std::thread([this, gen, dispatchEpoch, firstRaw, needStage2Full, query, kind, groupId,
                 excludePinned, reqSeq, appMetaLimit]() {
        tools3000::core::ScopedBackgroundIoPriority bgIo(true);
        if (gen != m_generation.load(std::memory_order_acquire) || !m_runtimeInitialized) return;

        try {
            const auto firstApps = ClipboardPopupPolicy::extractUniqueSourceAppsFast(firstRaw);
            if (!firstApps.empty() && gen == m_generation.load(std::memory_order_acquire)) {
                pushIncrementalAppMeta(firstApps, appMetaLimit);
            }
        } catch (...) {
        }

        if (!needStage2Full) return;
        if (gen != m_generation.load(std::memory_order_acquire) ||
            dispatchEpoch != m_queryDispatchEpoch.load(std::memory_order_acquire) ||
            !m_runtimeInitialized) {
            return;
        }

        const std::string fullRaw = tools3000::clipboard::ClipboardManager::instance().queryItemsRawJson(
            query, kind, kClipboardQueryLimit, 0, groupId, excludePinned);
        if (gen != m_generation.load(std::memory_order_acquire) ||
            dispatchEpoch != m_queryDispatchEpoch.load(std::memory_order_acquire) ||
            !m_runtimeInitialized) {
            return;
        }
        json fullParsed = json::parse(fullRaw, nullptr, false);
        if (!fullParsed.is_discarded()) {
            (void)sendHostCmd("setItemsSnapshot", json{{"snapshot", std::move(fullParsed)}, {"requestSeq", reqSeq}});
        }

        try {
            const auto allApps = ClipboardPopupPolicy::extractUniqueSourceAppsFast(fullRaw);
            if (!allApps.empty() &&
                gen == m_generation.load(std::memory_order_acquire) &&
                dispatchEpoch == m_queryDispatchEpoch.load(std::memory_order_acquire)) {
                pushIncrementalAppMeta(allApps, appMetaLimit);
            }
        } catch (...) {
        }
    }).detach();
}

void SlintClipboardWindow::pushTrashQueryAsync(const std::string& query, uint64_t reqSeq) {
    if (!m_runtimeInitialized) return;
    m_lastTrashQuery = query;
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    if (!mgr.isStoreReady()) {
        (void)sendHostCmd("setLoading", json{{"loading", true}});
        mgr.triggerDeferredStoreLoad();
        return;
    }
    const std::string trashRaw = mgr.queryTrashRawJson(
        query, 0, static_cast<uint32_t>(tools3000::clipboard::kDefaultClipboardTrashMaxItems));
    json parsed = json::parse(trashRaw, nullptr, false);
    if (!parsed.is_discarded()) {
        (void)sendHostCmd("setTrashSnapshot", json{{"snapshot", std::move(parsed)}, {"requestSeq", reqSeq}});
    }
    const size_t appMetaLimit = resolveActivePolicy().appMetaBatchLimit;
    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    std::thread([this, gen, trashRaw, appMetaLimit]() {
        tools3000::core::ScopedBackgroundIoPriority bgIo(true);
        if (gen != m_generation.load(std::memory_order_acquire) || !m_runtimeInitialized) return;
        try {
            const auto apps = ClipboardPopupPolicy::extractUniqueSourceAppsFast(trashRaw);
            if (!apps.empty() && gen == m_generation.load(std::memory_order_acquire)) {
                pushIncrementalAppMeta(apps, appMetaLimit);
            }
        } catch (...) {
        }
    }).detach();
}

void SlintClipboardWindow::pushUndoToastIfTrashed(const std::vector<uint64_t>& trashedIds) {
    if (trashedIds.empty() || !m_runtimeInitialized) return;
    constexpr uint64_t kUndoToastDurationMs = 5000;
    m_undoToastDeadlineTick.store(GetTickCount64() + kUndoToastDurationMs, std::memory_order_release);
    (void)sendHostCmd("showUndoToast", json{{"ids", trashedIds}, {"count", trashedIds.size()}});
}

bool SlintClipboardWindow::isVisible() const noexcept {
    if (!m_visible.load(std::memory_order_acquire) || !m_runtimeInitialized) {
        return false;
    }
    const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (hwnd && IsWindow(hwnd)) {
        return IsWindowVisible(hwnd) != FALSE;
    }
    return true;
}

bool SlintClipboardWindow::isForegroundActive() const noexcept {
    const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }
    return tools3000::clipboard::ClipboardManager::isTargetForegroundActive(hwnd);
}

HWND SlintClipboardWindow::resolvePasteTargetHwnd() const noexcept {
    const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
    const HWND liveFg = GetForegroundWindow();
    if (liveFg && (!selfHwnd || (liveFg != selfHwnd && !IsChild(selfHwnd, liveFg)))) {
        if (HWND validLive = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(liveFg, selfHwnd)) {
            return validLive;
        }
    }
    if (m_previousForegroundHwnd && IsWindow(m_previousForegroundHwnd)) {
        if (HWND validPrev =
                ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(m_previousForegroundHwnd, selfHwnd)) {
            return validPrev;
        }
    }
    if (selfHwnd && IsWindow(selfHwnd)) {
        if (HWND fallback = tools3000::clipboard::ClipboardManager::findFallbackTargetWindowBelow(selfHwnd)) {
            return fallback;
        }
    }
    return nullptr;
}

void SlintClipboardWindow::installForegroundTracker() {
    if (m_fgEventHook != nullptr) return;
    m_fgEventHook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        nullptr,
        &SlintClipboardWindow::foregroundWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT);
}

void SlintClipboardWindow::uninstallForegroundTracker() {
    if (m_fgEventHook != nullptr) {
        UnhookWinEvent(m_fgEventHook);
        m_fgEventHook = nullptr;
    }
}

void SlintClipboardWindow::installOverlayWheelInterceptor() {
    tools3000::core::MouseHook::instance().setOverlayWheelInterceptor(
        [this](int, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            if (wParam != WM_MOUSEWHEEL && wParam != WM_MOUSEHWHEEL) {
                return false;
            }
            const bool visible = m_visible.load(std::memory_order_acquire);
            if (!visible) return false;
            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            if (!hwnd || !IsWindow(hwnd)) return false;
            const bool inSizeMove = m_inSizeMove.load(std::memory_order_acquire);
            const bool inNativeDrag = m_inNativeDrag.load(std::memory_order_acquire);
            if (inSizeMove || inNativeDrag) return false;

            RECT selfRc{};
            if (!GetWindowRect(hwnd, &selfRc) || !PtInRect(&selfRc, data.pt)) {
                return false;
            }

            const HWND fg = GetForegroundWindow();
            const bool fgMatchesSelf = (fg == hwnd) || (fg != nullptr && IsChild(hwnd, fg) != FALSE);

            const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
            const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
            const bool winDown = ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                                 ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
            const bool blockedModifier = ctrlDown || altDown || winDown;

            const bool swappedButtons = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            const int primaryVk = swappedButtons ? VK_RBUTTON : VK_LBUTTON;
            const int secondaryVk = swappedButtons ? VK_LBUTTON : VK_RBUTTON;
            const bool primaryDown = (GetAsyncKeyState(primaryVk) & 0x8000) != 0;
            const bool secondaryDown = (GetAsyncKeyState(secondaryVk) & 0x8000) != 0;
            const bool middleDown = (GetAsyncKeyState(VK_MBUTTON) & 0x8000) != 0;
            const bool x1Down = (GetAsyncKeyState(VK_XBUTTON1) & 0x8000) != 0;
            const bool x2Down = (GetAsyncKeyState(VK_XBUTTON2) & 0x8000) != 0;
            const bool gestureButtonDown = secondaryDown || middleDown || x1Down || x2Down;

            const bool unoccluded = ClipboardHoverPreviewWindow::isPointUnoccludedOnTopLevelWindow(hwnd, data.pt);
            if (!ClipboardPopupPolicy::shouldForwardHoverWheelToPopup(
                    visible,
                    true,
                    inSizeMove,
                    inNativeDrag,
                    fgMatchesSelf,
                    unoccluded,
                    blockedModifier,
                    gestureButtonDown)) {
                return false;
            }

            const bool shiftDown = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
            const WPARAM fwdWParam =
                ClipboardPopupPolicy::buildWheelForwardWParam(data.mouseData, shiftDown, primaryDown);
            const LPARAM fwdLParam = ClipboardPopupPolicy::buildWheelForwardLParam(data.pt);
            return PostMessageW(hwnd, static_cast<UINT>(wParam), fwdWParam, fwdLParam) != FALSE;
        });
}

void SlintClipboardWindow::uninstallOverlayWheelInterceptor() {
    tools3000::core::MouseHook::instance().setOverlayWheelInterceptor(nullptr);
}

void CALLBACK SlintClipboardWindow::foregroundWinEventProc(
    HWINEVENTHOOK,
    DWORD event,
    HWND hwnd,
    LONG idObject,
    LONG,
    DWORD,
    DWORD) {
    if (event != EVENT_SYSTEM_FOREGROUND || !hwnd || idObject != OBJID_WINDOW) return;
    auto& self = SlintClipboardWindow::instance();
    if (!self.m_visible.load(std::memory_order_acquire)) return;
    if (self.m_inSizeMove.load(std::memory_order_acquire) || self.m_inNativeDrag.load(std::memory_order_acquire)) return;
    const HWND validRoot =
        ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(hwnd, self.m_hwnd.load(std::memory_order_acquire));
    if (validRoot) {
        if (ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnForegroundChange(validRoot, self.m_previousForegroundHwnd)) {
            self.m_keyboardNavArmed.store(false, std::memory_order_release);
        }
        self.m_previousForegroundHwnd = validRoot;
    }
}

void SlintClipboardWindow::enterFocusPreservingMode() {
    m_focusActivated.store(false, std::memory_order_release);
    if (m_runtimeInitialized) {
        (void)sendHostCmd("setNoActivate", json{{"noActivate", true}});
    }

    tools3000::core::KeyboardHook::instance().setOverlayNavInterceptor(
        [this](DWORD vk, WPARAM wParam, tools3000::core::ModKey mods) -> bool {
            if (!m_visible.load(std::memory_order_acquire)) return false;
            const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
            const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
            if (!isDown && !isUp) return false;

            if (isUp) {
                std::lock_guard<std::mutex> lock(m_navMutex);
                return ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(vk, m_consumedNavVks);
            }

            if (m_inNativeDrag.load(std::memory_order_acquire) ||
                m_inSizeMove.load(std::memory_order_acquire)) {
                return false;
            }

            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            const HWND fg = GetForegroundWindow();
            const bool fgMatchesSelf =
                (hwnd != nullptr && IsWindow(hwnd) != FALSE) &&
                (fg == hwnd || (fg != nullptr && IsChild(hwnd, fg) != FALSE));
            bool selfHealedFocusDrift = false;
            if (m_focusActivated.load(std::memory_order_acquire)) {
                if (fgMatchesSelf) return false;
                m_focusActivated.store(false, std::memory_order_release);
                selfHealedFocusDrift = true;
            } else if (fgMatchesSelf) {
                return false;
            }

            const bool armedNow = m_keyboardNavArmed.load(std::memory_order_acquire);
            if (!armedNow) return false;

            const UINT rawMods = static_cast<UINT>(mods);
            const bool ctrl = (rawMods & MOD_CONTROL) != 0;
            const bool alt = (rawMods & MOD_ALT) != 0;
            const bool shift = (rawMods & MOD_SHIFT) != 0;
            const bool winDown = (rawMods & MOD_WIN) != 0;
            const uint64_t undoDeadline = m_undoToastDeadlineTick.load(std::memory_order_acquire);
            const auto decision = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
                vk, ctrl, alt, shift, winDown, m_pinned, (undoDeadline > 0 && GetTickCount64() < undoDeadline), armedNow);
            if (!decision.nextArmed) m_keyboardNavArmed.store(false, std::memory_order_release);
            if (!decision.consume) return false;
            const ClipboardPopupPolicy::OverlayNavCommand& cmd = decision.command;
            if (cmd.suppressAltMenu) {
                tools3000::core::KeyboardHook::suppressAltMenuActivation();
            }

            {
                std::lock_guard<std::mutex> lock(m_navMutex);
                m_consumedNavVks.insert(vk);
            }

            const uint64_t gen = m_generation.load();
            const bool isEscapeKey = (std::strcmp(cmd.navKey, "Escape") == 0);
            const bool needInteractiveFocus = cmd.needInteractiveFocus;
            json payload = {{"key", cmd.navKey}, {"shift", shift}, {"digit", cmd.digit}};
            tools3000::core::MainThreadDispatcher::instance().postDeferred(
                [this, gen, payload, needInteractiveFocus, isEscapeKey, selfHealedFocusDrift]() {
                    if (gen != m_generation.load() || !m_visible.load(std::memory_order_acquire)) {
                        return;
                    }
                    if (needInteractiveFocus) {
                        requestInteractiveFocus();
                    } else if (selfHealedFocusDrift && !isForegroundActive() && m_runtimeInitialized) {
                        (void)sendHostCmd("setNoActivate", json{{"noActivate", true}});
                    }
                    if (m_runtimeInitialized && sendHostCmd("dispatchNavKey", payload)) {
                        return;
                    }
                    if (isEscapeKey) {
                        hide();
                    }
                });
            return true;
        });

    if (m_outsideClickSubId == 0) {
        m_outsideClickSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::MouseActivityEvent>(
            [this](const tools3000::core::MouseActivityEvent& e) {
                const bool isMouseDown = (e.button >= 0);
                const bool visible = m_visible.load(std::memory_order_acquire);
                if (!visible || !isMouseDown) return;

                const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
                if (!hwnd || !IsWindow(hwnd)) return;

                RECT rc{};
                const POINT pt{e.x, e.y};
                const bool pointInside = (GetWindowRect(hwnd, &rc) != FALSE) && (PtInRect(&rc, pt) != FALSE);
                const auto navTransition = ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
                    visible, isMouseDown, pointInside,
                    m_inNativeDrag.load(std::memory_order_acquire), m_inSizeMove.load(std::memory_order_acquire));
                if (navTransition != ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep) {
                    m_keyboardNavArmed.store(
                        navTransition == ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Arm,
                        std::memory_order_release);
                }

                const bool focusActivated = m_focusActivated.load(std::memory_order_acquire);
                const HWND fg = GetForegroundWindow();
                const bool fgMatchesSelf = (fg == hwnd) || (fg != nullptr && IsChild(hwnd, fg) != FALSE);

                if (!ClipboardPopupPolicy::shouldTriggerOutsideClickHideCheck(
                        visible, isMouseDown, pointInside, focusActivated, fgMatchesSelf)) {
                    return;
                }

                const uint64_t gen = m_generation.load();
                tools3000::core::MainThreadDispatcher::instance().postDeferred([this, gen]() {
                    if (gen != m_generation.load()) return;
                    const bool hideOnBlur =
                        tools3000::clipboard::ClipboardManager::instance().getSettings().hideOnBlur;
                    if (ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
                            m_visible.load(std::memory_order_acquire),
                            false,
                            m_pinned,
                            m_inSizeMove.load(std::memory_order_acquire),
                            m_inNativeDrag.load(std::memory_order_acquire),
                            GetTickCount64(),
                            m_showTimeTick,
                            m_lastNativeDragEndTick.load(std::memory_order_acquire),
                            m_dragSessionHold,
                            hideOnBlur,
                            m_lastPasteKeepOpenTick.load(std::memory_order_acquire))) {
                        hide();
                    }
                });
            });
    }
}

void SlintClipboardWindow::clearKeyboardNavInterceptor() {
    tools3000::core::KeyboardHook::instance().setOverlayNavInterceptor(nullptr);
    {
        std::lock_guard<std::mutex> lock(m_navMutex);
        m_consumedNavVks.clear();
    }
}

void SlintClipboardWindow::leaveFocusPreservingMode() {
    clearKeyboardNavInterceptor();
    if (m_outsideClickSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribe(m_outsideClickSubId);
        m_outsideClickSubId = 0;
    }
}

void SlintClipboardWindow::scheduleIdleTimers() {
    cancelIdleTimers();
    const auto policy = resolveActivePolicy();
    auto armOne = [this](PTP_TIMER& slot, uint64_t delayMs, PTP_TIMER_CALLBACK cb, DWORD windowMs) {
        if (delayMs == 0) return;
        slot = CreateThreadpoolTimer(cb, this, nullptr);
        if (!slot) return;
        FILETIME ft{};
        const int64_t due = -static_cast<int64_t>(delayMs) * 10'000LL;
        ft.dwLowDateTime = static_cast<DWORD>(due & 0xFFFFFFFFULL);
        ft.dwHighDateTime = static_cast<DWORD>((due >> 32) & 0xFFFFFFFFULL);
        SetThreadpoolTimer(slot, &ft, 0, windowMs);
    };
    armOne(m_previewTrimTimer, policy.previewTrimIdleMs, &SlintClipboardWindow::previewTrimTimerCallback, 1000);
    armOne(m_thumbTrimTimer, policy.thumbTrimIdleMs, &SlintClipboardWindow::thumbTrimTimerCallback, 5000);
    armOne(m_purgeTimer, policy.windowPurgeIdleMs, &SlintClipboardWindow::idlePurgeTimerCallback, 5000);
}

void SlintClipboardWindow::cancelIdleTimers() {
    auto cancelOne = [](PTP_TIMER& t) {
        if (t) {
            SetThreadpoolTimer(t, nullptr, 0, 0);
            WaitForThreadpoolTimerCallbacks(t, TRUE);
            CloseThreadpoolTimer(t);
            t = nullptr;
        }
    };
    cancelOne(m_previewTrimTimer);
    cancelOne(m_thumbTrimTimer);
    cancelOne(m_purgeTimer);
}

void SlintClipboardWindow::cancelPasteTopmostTimer() {
    if (m_pasteTopmostTimer) {
        SetThreadpoolTimer(m_pasteTopmostTimer, nullptr, 0, 0);
        WaitForThreadpoolTimerCallbacks(m_pasteTopmostTimer, TRUE);
        CloseThreadpoolTimer(m_pasteTopmostTimer);
        m_pasteTopmostTimer = nullptr;
    }
}

void CALLBACK SlintClipboardWindow::pasteTopmostReleaseCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
    auto* self = static_cast<SlintClipboardWindow*>(ctx);
    if (!self) return;
    const uint64_t gen = self->m_generation.load();
    tools3000::core::MainThreadDispatcher::instance().post([self, gen]() {
        if (gen != self->m_generation.load()) return;
        if (self->m_pasteTopmostHold && !self->m_pinned && !self->m_dragSessionHold &&
            self->m_focusActivated.load(std::memory_order_acquire)) {
            self->m_pasteTopmostHold = false;
            if (self->m_runtimeInitialized) {
                (void)self->sendHostCmd("setTopmost", json{{"topmost", false}});
            }
        }
    });
}

void CALLBACK SlintClipboardWindow::previewTrimTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
    auto* self = static_cast<SlintClipboardWindow*>(ctx);
    if (self) self->cleanupIdleWindowResources(IdleCleanupStage::PreviewOnly);
}

void CALLBACK SlintClipboardWindow::thumbTrimTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
    auto* self = static_cast<SlintClipboardWindow*>(ctx);
    if (self) self->cleanupIdleWindowResources(IdleCleanupStage::TrimThumbs);
}

void CALLBACK SlintClipboardWindow::idlePurgeTimerCallback(PTP_CALLBACK_INSTANCE, PVOID ctx, PTP_TIMER) {
    auto* self = static_cast<SlintClipboardWindow*>(ctx);
    if (self) self->cleanupIdleWindowResources(IdleCleanupStage::PurgeWindow);
}

void SlintClipboardWindow::cleanupIdleWindowResources(IdleCleanupStage stage) {
    const uint64_t gen = m_generation.load();
    tools3000::core::MainThreadDispatcher::instance().post([this, gen, stage]() {
        if (gen != m_generation.load() || m_visible.load(std::memory_order_acquire) || !m_runtimeInitialized) {
            return;
        }
        const auto policy = resolveActivePolicy();
        switch (stage) {
            case IdleCleanupStage::PreviewOnly:
                (void)sendHostCmd("trimCachesTiered", json{{"clearPreview", true}, {"keepHotThumbs", -1}});
                break;

            case IdleCleanupStage::TrimThumbs:
                (void)sendHostCmd(
                    "trimCachesTiered",
                    json{{"clearPreview", true}, {"keepHotThumbs", static_cast<int32_t>(policy.keepHotThumbsOnTrim)}});
                tools3000::core::WinUtils::compactProcessHeaps();
                break;

            case IdleCleanupStage::PurgeWindow:
            case IdleCleanupStage::LowMemory: {
                if (m_hwnd.load(std::memory_order_acquire) == nullptr) {
                    break;
                }
                (void)sendHostCmd("trimCachesTiered", json{{"clearPreview", true}, {"keepHotThumbs", 0}});
                (void)sendHostCmd("purgeWindow");
                const HWND prev = m_hwnd.exchange(nullptr, std::memory_order_acq_rel);
                if (prev && tools3000::clipboard::ClipboardManager::activeClipboardPopupHwnd() == prev) {
                    tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(nullptr);
                }
                tools3000::core::WinUtils::compactProcessHeaps();
                if (policy.trimWorkingSetOnPurge) {
                    tools3000::core::WinUtils::trimWorkingSet();
                }
                if (stage == IdleCleanupStage::LowMemory) {
                    LOG_INFO("SlintClipboardWindow: low-memory pressure triggered hidden window purge");
                }
                break;
            }
        }
    });
}

void SlintClipboardWindow::toggle(HINSTANCE hInstance) {
    if (m_pendingShowAfterLoad.exchange(false, std::memory_order_acq_rel)) {
        LOG_INFO("SlintClipboardWindow: cancelled pending show during async cold load");
        return;
    }
    const bool focusPreservingNow = !m_focusActivated.load(std::memory_order_acquire);
    if (ClipboardPopupPolicy::shouldHideOnToggle(isVisible(), false, isForegroundActive(), focusPreservingNow)) {
        hide();
        return;
    }
    show(hInstance);
}

void SlintClipboardWindow::show(HINSTANCE /*hInstance*/) {
    if (tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress()) {
        return;
    }
    tools3000::clipboard::ClipboardManager::instance().syncSystemClipboardIfNeeded();

    const HWND fg = GetForegroundWindow();
    const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
    if (fg && (!selfHwnd || (fg != selfHwnd && !IsChild(selfHwnd, fg)))) {
        m_previousForegroundHwnd = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(fg, selfHwnd);
    }

    if (!m_runtimeInitialized || !NativeUiHostClient::clipboardInstance().isConnected()) {
        if (tools3000::core::MainThreadDispatcher::instance().isInitialized()) {
            m_pendingShowAfterLoad.store(true, std::memory_order_release);
            beginAsyncRuntimeLoad(false);
            return;
        }
        if (!ensureRuntimeLoadedSync()) {
            notifyClipboardRuntimeMissingToast();
            return;
        }
    }

    m_pendingShowAfterLoad.store(false, std::memory_order_release);
    completeShowOnMainThread();
}

void SlintClipboardWindow::completeShowOnMainThread() {
    auto& client = NativeUiHostClient::clipboardInstance();
    if (!m_runtimeInitialized || !client.isConnected()) {
        return;
    }

    cancelIdleTimers();
    cancelPasteTopmostTimer();
    m_showTimeTick = GetTickCount64();
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_trashMode = false;
    m_lastTrashQuery.clear();
    m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    m_keyboardNavArmed.store(true, std::memory_order_release);
    m_visible.store(true, std::memory_order_release);
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp");

    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    float uiScale = 1.0f;
    const auto resolved = resolveLiveClipboardPlacement(cfg, uiScale);
    const float splitRatio = static_cast<float>(
        tools3000::core::ConfigManager::instance().get<double>("/clipboard/splitRatio", 0.56));
    const bool fixedMode = (cfg.windowPositionMode == "fixed");
    const bool lockBounds = fixedMode && cfg.lockWindowBounds;
    const bool autoFocusSearch = cfg.autoFocusSearchOnShow;
    const bool preserveFocus = !autoFocusSearch;
    const uint64_t showEpoch = m_showEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    tools3000::clipboard::ClipboardManager::instance().notifyPopupVisibilityHint(true, showEpoch);

    json showPayload = {
        {"rect", {{"left", resolved.rect.left}, {"top", resolved.rect.top}, {"right", resolved.rect.right}, {"bottom", resolved.rect.bottom}}},
        {"dpi", resolved.targetDpi},
        {"preserveFocus", preserveFocus},
        {"autoFocusSearch", autoFocusSearch},
        {"pinned", m_pinned},
        {"maximized", m_maximized},
        {"positionMode", cfg.windowPositionMode},
        {"fixedLocked", fixedMode},
        {"lockBounds", lockBounds},
        {"sizeLocked", cfg.lockWindowBounds},
        {"splitRatio", splitRatio},
        {"showEpoch", showEpoch},
        {"uiScale", uiScale},
    };

    pushAppearanceNow();
    pushSettingsNow();
    pushGroupsNow();
    pushQueueStateNow();
    const bool excludePinned = (m_lastKind != "pinned") && cfg.hidePinnedInOtherCategories;
    pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, excludePinned, 0);
    m_dirtyWhileHidden.store(false, std::memory_order_release);

    if (const HWND existingHwnd = m_hwnd.load(std::memory_order_acquire); existingHwnd && IsWindow(existingHwnd)) {
        (void)tools3000::core::VirtualDesktopController::ensureWindowOnCurrentVirtualDesktop(existingHwnd);
    }

    bool shown = client.sendCommand("clipboard", "show", showPayload);
    if (!shown) {
        LOG_WARN("SlintClipboardWindow: show failed on current GPUI role host; attempting one-shot reconnect");
        m_runtimeInitialized = false;
        m_loadState.store(RuntimeLoadState::Unloaded, std::memory_order_release);
        if (ensureRuntimeLoadedSync()) {
            pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, excludePinned, 0);
            m_dirtyWhileHidden.store(false, std::memory_order_release);
            shown = client.sendCommand("clipboard", "show", showPayload);
        }
    }
    if (!shown) {
        LOG_ERROR("SlintClipboardWindow: show failed even after GPUI role host reconnect");
        m_visible.store(false, std::memory_order_release);
        m_focusActivated.store(false, std::memory_order_release);
        m_keyboardNavArmed.store(false, std::memory_order_release);
        tools3000::clipboard::ClipboardManager::instance().notifyPopupVisibilityHint(
            false, m_showEpoch.load(std::memory_order_acquire));
        leaveFocusPreservingMode();
        uninstallOverlayWheelInterceptor();
        uninstallForegroundTracker();
        return;
    }

    enterFocusPreservingMode();
    installOverlayWheelInterceptor();
    installForegroundTracker();
    if (tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
        (void)sendHostCmd("setTopmost", json{{"topmost", true}});
        if (HWND selfHwnd = m_hwnd.load(std::memory_order_acquire); selfHwnd && IsWindow(selfHwnd)) {
            SetWindowPos(selfHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    if (autoFocusSearch) {
        requestInteractiveFocus();
        (void)sendHostCmd("focusSearch");
    }
    LOG_INFO(
        "SlintClipboardWindow: GPUI clipboard show initiated (pinned={}, maximized={}, mode={}, targetRect=({},{},{}x{}), dpi={}, monitor={}, fallback={})",
        m_pinned,
        m_maximized,
        cfg.windowPositionMode,
        resolved.rect.left,
        resolved.rect.top,
        resolved.rect.right - resolved.rect.left,
        resolved.rect.bottom - resolved.rect.top,
        resolved.targetDpi,
        resolved.targetMonitorDevice,
        resolved.usedFallbackMonitor);
}

void SlintClipboardWindow::hide() {
    m_pendingShowAfterLoad.store(false, std::memory_order_release);
    const bool wasVisible = m_visible.exchange(false, std::memory_order_acq_rel);
    tools3000::clipboard::ClipboardManager::instance().notifyPopupVisibilityHint(
        false, m_showEpoch.load(std::memory_order_acquire));
    cancelPasteTopmostTimer();
    m_activeSelectedImageId.store(0, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    m_keyboardNavArmed.store(false, std::memory_order_release);
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_trashMode = false;
    m_lastTrashQuery.clear();
    m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    m_lastPasteKeepOpenTick.store(0, std::memory_order_release);
    m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
    ClipboardHoverPreviewWindow::instance().hide();
    leaveFocusPreservingMode();
    uninstallOverlayWheelInterceptor();
    uninstallForegroundTracker();

    if (m_runtimeInitialized) {
        (void)sendHostCmd("hide");
        scheduleIdleTimers();
    }
    if (wasVisible) {
        LOG_INFO("SlintClipboardWindow: hidden (pinned={})", m_pinned);
        if (tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
            if (!m_pinned) {
                (void)sendHostCmd("setTopmost", json{{"topmost", false}});
            }
            tools3000::core::HotkeyManager::instance().restoreActiveCaptureTextTargetFocus();
        }
    }
}

void SlintClipboardWindow::destroy() {
    ++m_generation;
    m_pendingShowAfterLoad.store(false, std::memory_order_release);
    m_warmupController.cancel();
    m_lowMemoryObserver.stop();
    cancelIdleTimers();
    cancelPasteTopmostTimer();
    unregisterEventPushers();
    unregisterHostListeners();
    leaveFocusPreservingMode();
    uninstallOverlayWheelInterceptor();
    uninstallForegroundTracker();
    joinAsyncLoadThread();
    m_sidecarProbeThread.requestStop();
    m_sidecarProbeThread.join();
    m_visible.store(false, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    m_keyboardNavArmed.store(false, std::memory_order_release);
    m_activeSelectedImageId.store(0, std::memory_order_release);
    m_inNativeDrag.store(false, std::memory_order_release);
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_trashMode = false;
    m_lastTrashQuery.clear();
    m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    ClipboardHoverPreviewWindow::instance().destroy();
    PinWindowDropRelocator::instance().shutdown();

    const HWND prev = m_hwnd.exchange(nullptr, std::memory_order_acq_rel);
    if (prev && tools3000::clipboard::ClipboardManager::activeClipboardPopupHwnd() == prev) {
        tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(nullptr);
    }

    if (m_runtimeInitialized || NativeUiHostClient::clipboardInstance().isConnected()) {
        NativeUiHostClient::clipboardInstance().shutdown();
    }
    m_runtimeInitialized = false;
    m_loadState.store(RuntimeLoadState::Unloaded, std::memory_order_release);
    {
        std::lock_guard<std::mutex> lock(m_sentAppsMutex);
        m_sentAppKeys.clear();
    }
    {
        std::lock_guard<std::mutex> lock(m_diagMutex);
        m_lastDiagnosticsJson = "{}";
    }
}

void SlintClipboardWindow::setPinned(bool pinned) {
    m_pinned = pinned;
    if (!m_pinned) {
        m_dragSessionHold = false;
        m_pasteTopmostHold = false;
        cancelPasteTopmostTimer();
    }
    if (m_runtimeInitialized) {
        const bool topmost = m_pinned || !m_focusActivated.load(std::memory_order_acquire);
        (void)sendHostCmd("setTopmost", json{{"topmost", topmost}});
    }
    pushWindowStateNow();
}

void SlintClipboardWindow::toggleMaximize() {
    m_maximized = !m_maximized;
    pushWindowStateNow();
}

void SlintClipboardWindow::requestInteractiveFocus() {
    if (!m_visible.load(std::memory_order_acquire)) return;
    m_focusActivated.store(true, std::memory_order_release);
    m_keyboardNavArmed.store(true, std::memory_order_release);
    NativeUiHostClient::clipboardInstance().grantForegroundToHost();

    const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (hwnd && IsWindow(hwnd)) {
        const LONG_PTR ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ((ex & WS_EX_NOACTIVATE) != 0) {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & ~static_cast<LONG_PTR>(WS_EX_NOACTIVATE));
        }
    }
    if (m_runtimeInitialized) {
        (void)sendHostCmd("setNoActivate", json{{"noActivate", false}});
    }
    if (hwnd && IsWindow(hwnd)) {
        if (!tools3000::core::WinUtils::activateWindowForeground(hwnd)) {
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
    }
}

bool SlintClipboardWindow::captureCurrentBoundsAsFixed() {
    const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (!hwnd || !IsWindow(hwnd) || IsIconic(hwnd)) return false;

    const bool wasMaximized = (IsZoomed(hwnd) != FALSE);
    RECT rc{};
    if (wasMaximized) {
        WINDOWPLACEMENT wp{};
        wp.length = sizeof(wp);
        if (!GetWindowPlacement(hwnd, &wp)) return false;
        rc = wp.rcNormalPosition;
        if ((GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) == 0) {
            const HMONITOR curMon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            MONITORINFO curMi{};
            curMi.cbSize = sizeof(curMi);
            if (curMon && GetMonitorInfoW(curMon, &curMi)) {
                OffsetRect(&rc, curMi.rcWork.left - curMi.rcMonitor.left, curMi.rcWork.top - curMi.rcMonitor.top);
            }
        }
    } else {
        if (!GetWindowRect(hwnd, &rc)) return false;
    }

    const int physW = rc.right - rc.left;
    const int physH = rc.bottom - rc.top;
    if (physW < 200 || physH < 200) return false;

    HMONITOR mon = MonitorFromRect(&rc, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    MONITORINFOEXW mi{};
    mi.cbSize = sizeof(mi);
    if (!mon || !GetMonitorInfoW(mon, &mi)) return false;
    const unsigned dpi = tools3000::core::dpi::effectiveDpiForMonitor(mon);
    const float scale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
    const int dipW = std::clamp(static_cast<int>(std::lround(physW / scale)), ClipboardPopupPolicy::MIN_WINDOW_WIDTH_DIP, 2400);
    const int dipH = std::clamp(static_cast<int>(std::lround(physH / scale)), ClipboardPopupPolicy::MIN_WINDOW_HEIGHT_DIP, 1600);
    const double workW = (std::max)(1.0, static_cast<double>(mi.rcWork.right - mi.rcWork.left - physW));
    const double workH = (std::max)(1.0, static_cast<double>(mi.rcWork.bottom - mi.rcWork.top - physH));

    auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    s.windowPositionMode = "fixed";
    ClipboardPopupPolicy::persistModeWidthDip(s, dipW);
    s.windowHeightDip = dipH;
    s.hasFixedAnchor = true;
    s.fixedX = rc.left;
    s.fixedY = rc.top;
    s.fixedRelX = std::clamp((rc.left - mi.rcWork.left) / workW, 0.0, 1.0);
    s.fixedRelY = std::clamp((rc.top - mi.rcWork.top) / workH, 0.0, 1.0);
    s.fixedMonitorDevice = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
    const bool ok = tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
    pushWindowStateNow();
    LOG_INFO("SlintClipboardWindow: captured fixed bounds x={}, y={}, {}x{} DIP ({}x{} px @ {} dpi) on {} (wasMaximized={})",
             s.fixedX, s.fixedY, s.windowWidthDip, s.windowHeightDip, physW, physH, dpi, s.fixedMonitorDevice, wasMaximized);
    return ok;
}

bool SlintClipboardWindow::toggleFixedPlacement() {
    auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    if (s.windowPositionMode == "fixed") {
        s.windowPositionMode = "follow_mouse";
        const bool ok = tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
        pushWindowStateNow();
        LOG_INFO("SlintClipboardWindow: switched placement mode back to follow_mouse");
        return ok;
    }
    return captureCurrentBoundsAsFixed();
}

void SlintClipboardWindow::resetPlacementToDefault() {
    auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    s.windowPositionMode = "follow_mouse";
    s.windowWidthDip = ClipboardPopupPolicy::DEFAULT_SPLIT_PANE_WIDTH_DIP;
    s.singlePaneWidthDip = ClipboardPopupPolicy::DEFAULT_SINGLE_PANE_WIDTH_DIP;
    s.splitPaneWidthDip = ClipboardPopupPolicy::DEFAULT_SPLIT_PANE_WIDTH_DIP;
    s.windowHeightDip = 560;
    s.hasFixedAnchor = false; s.fixedX = 0; s.fixedY = 0; s.fixedRelX = 0.5; s.fixedRelY = 0.38; s.fixedMonitorDevice.clear();
    s.hasLastAnchor = false; s.lastX = 0; s.lastY = 0; s.lastRelX = 0.5; s.lastRelY = 0.38; s.lastMonitorDevice.clear();
    s.lockWindowBounds = false;
    m_maximized = false;
    (void)tools3000::clipboard::ClipboardManager::instance().updateSettings(s);
    applyPlacementSettingsNow();
}

void SlintClipboardWindow::applyPlacementSettingsNow() {
    if (!m_runtimeInitialized) return;
    if (!isVisible()) {
        pushWindowStateNow();
        return;
    }
    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    float uiScale = 1.0f;
    const auto resolved = resolveLiveClipboardPlacement(cfg, uiScale);
    m_maximized = false;
    (void)sendHostCmd("applyBounds", json{
        {"left", resolved.rect.left},
        {"top", resolved.rect.top},
        {"right", resolved.rect.right},
        {"bottom", resolved.rect.bottom},
        {"maximized", false},
    });
    pushWindowStateNow();
    LOG_INFO("SlintClipboardWindow: applied placement now (mode={}, targetRect=({},{},{}x{}), dpi={}, monitor={}, maximized={})",
             cfg.windowPositionMode, resolved.rect.left, resolved.rect.top,
             resolved.rect.right - resolved.rect.left, resolved.rect.bottom - resolved.rect.top,
             resolved.targetDpi, resolved.targetMonitorDevice, m_maximized);
}

void SlintClipboardWindow::armPasteKeepOpenGrace() noexcept {
    m_lastPasteKeepOpenTick.store(GetTickCount64(), std::memory_order_release);
}

void SlintClipboardWindow::markPasteKeepOpenSession() {
    armPasteKeepOpenGrace();
    if (!m_pinned && m_runtimeInitialized) {
        m_pasteTopmostHold = true;
        (void)sendHostCmd("setTopmost", json{{"topmost", true}});
        cancelPasteTopmostTimer();
        m_pasteTopmostTimer = CreateThreadpoolTimer(&SlintClipboardWindow::pasteTopmostReleaseCallback, this, nullptr);
        if (m_pasteTopmostTimer) {
            FILETIME ft{};
            constexpr int64_t kGraceMs = 1200;
            const int64_t due = -kGraceMs * 10000LL;
            ft.dwLowDateTime = static_cast<DWORD>(due & 0xFFFFFFFFULL);
            ft.dwHighDateTime = static_cast<DWORD>((due >> 32) & 0xFFFFFFFFULL);
            SetThreadpoolTimer(m_pasteTopmostTimer, &ft, 0, 50);
        }
    }
}

void SlintClipboardWindow::pushEventJson(const std::string& envelopeJson) {
    if (envelopeJson.empty() || !m_runtimeInitialized) return;
    if (!m_visible.load(std::memory_order_acquire)) {
        m_dirtyWhileHidden.store(true, std::memory_order_release);
        return;
    }
    const uint64_t gen = m_generation.load();
    tools3000::core::MainThreadDispatcher::instance().post([this, gen, envelopeJson]() {
        if (gen != m_generation.load() || !m_visible.load(std::memory_order_acquire)) return;
        try {
            const auto parsed = json::parse(envelopeJson);
            const std::string ev = parsed.value("event", "");
            if (ev == "clipboard:updated") {
                if (m_trashMode) {
                    pushTrashQueryAsync(m_lastTrashQuery, 0);
                } else {
                    pushGroupsNow();
                    pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, m_lastExcludePinned, 0);
                }
            } else if (ev == "clipboard:queueChanged") {
                pushQueueStateNow();
            } else if (ev == "clipboard:settingsChanged") {
                pushSettingsNow();
                pushWindowStateNow();
            }
        } catch (...) {
        }
    });
}

void SlintClipboardWindow::applyThemeChrome() {
    if (!m_runtimeInitialized) return;
    pushAppearanceNow();
}

std::string SlintClipboardWindow::getDiagnosticsJson() const {
    if (m_runtimeInitialized) {
        (void)sendHostCmd("getDiagnostics");
    }
    std::lock_guard<std::mutex> lock(m_diagMutex);
    return m_lastDiagnosticsJson;
}

void SlintClipboardWindow::pinItemToScreenAt(uint64_t id, bool autoOcr, bool autoTranslate, const POINT* dropCenter) {
    if (id == 0 || !tools3000::core::ConfigManager::instance().get<bool>("/plugins/capture/enabled", true)) return;
    const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    const bool hideAfter = dropCenter
        ? ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(s.hideOnPin, s.keepOpenAfterDrag, m_pinned)
        : ClipboardPopupPolicy::shouldHideClipboardAfterPin(s.hideOnPin, m_pinned, autoOcr, autoTranslate);
    RECT clipRect{0, 0, 0, 0};
    if (!hideAfter) {
        if (const HWND h = m_hwnd.load(std::memory_order_acquire); h && IsWindow(h)) {
            (void)GetWindowRect(h, &clipRect);
        }
    }
    (void)ClipboardPinDragSession::dispatchClipboardPinEvent(id, autoOcr, autoTranslate, hideAfter, clipRect, dropCenter, [&]() {
        if (hideAfter) {
            hide();
            return;
        }
        armPasteKeepOpenGrace();
        if (dropCenter && (m_pinned || s.keepOpenAfterDrag)) {
            m_dragSessionHold = true;
            if (!m_pinned && m_runtimeInitialized) {
                (void)sendHostCmd("setTopmost", json{{"topmost", true}});
            }
        }
        if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
            enterFocusPreservingMode();
        }
    });
}

void SlintClipboardWindow::handleHostEventOnMainThread(
    const std::string& action,
    const json& msg,
    uint64_t actionHoverGen) {
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();

    if (m_visible.load(std::memory_order_acquire) &&
        ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction(action)) {
        m_keyboardNavArmed.store(true, std::memory_order_release);
    }

    if (action == "nativeDragFinished") {
        const uint64_t itemId = msg.value("id", static_cast<uint64_t>(0));
        const bool needSmartPaste = msg.value("needSmartPaste", false);
        bool delivered = msg.value("delivered", false);
        HWND targetRoot = reinterpret_cast<HWND>(msg.value("targetRootHwnd", static_cast<intptr_t>(0)));
        const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
        const POINT dropPt{msg.value("dropX", 0), msg.value("dropY", 0)};

        if (needSmartPaste && itemId != 0) {
            const auto smartOutcome =
                tools3000::clipboard::executeSmartDropPasteForItem(itemId, dropPt, selfHwnd);
            delivered = smartOutcome.delivered();
            if (smartOutcome.targetRootHwnd) {
                targetRoot = smartOutcome.targetRootHwnd;
            }
        }

        m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
        m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().setSuppressed(false);
        ClipboardHoverPreviewWindow::instance().hide();
        m_inNativeDrag.store(false, std::memory_order_release);

        if (!delivered) {
            if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
                enterFocusPreservingMode();
            }
            return;
        }
        if (targetRoot) {
            if (HWND validTarget = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(targetRoot, selfHwnd)) {
                m_previousForegroundHwnd = validTarget;
            }
        }
        const bool keepOpenAfterDrag = mgr.getSettings().keepOpenAfterDrag;
        if (m_pinned || keepOpenAfterDrag) {
            m_dragSessionHold = true;
            if (!m_pinned && m_runtimeInitialized) {
                (void)sendHostCmd("setTopmost", json{{"topmost", true}});
            }
            if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
                enterFocusPreservingMode();
            }
        } else {
            hide();
        }
        return;
    }

    if (action == "pinDragCommitted") {
        const uint64_t itemId = msg.value("id", static_cast<uint64_t>(0));
        const POINT dropPt{msg.value("dropX", 0), msg.value("dropY", 0)};
        m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
        m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().setSuppressed(false);
        ClipboardHoverPreviewWindow::instance().hide();
        m_inNativeDrag.store(false, std::memory_order_release);
        pinItemToScreenAt(itemId, false, false, &dropPt);
        return;
    }

    if (action == "pinDragCancelled") {
        m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
        m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().setSuppressed(false);
        ClipboardHoverPreviewWindow::instance().hide();
        m_inNativeDrag.store(false, std::memory_order_release);
        if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
            enterFocusPreservingMode();
        }
        return;
    }

    if (action == "runtimeExited") {
        LOG_WARN("SlintClipboardWindow: GPUI clipboard role host exited unexpectedly; recycling for next show");
        m_visible.store(false, std::memory_order_release);
        m_runtimeInitialized = false;
        m_loadState.store(RuntimeLoadState::Unloaded, std::memory_order_release);
        return;
    }
    if (action == "windowReady") {
        const auto rawHwnd = msg.value("hwnd", static_cast<intptr_t>(0));
        if (rawHwnd != 0) {
            const HWND hwnd = reinterpret_cast<HWND>(rawHwnd);
            m_hwnd.store(hwnd, std::memory_order_release);
            tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(hwnd);
            if (m_visible.load(std::memory_order_acquire) &&
                tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
                (void)sendHostCmd("setTopmost", json{{"topmost", true}});
                SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            if (m_visible.load(std::memory_order_acquire) &&
                m_focusActivated.load(std::memory_order_acquire) &&
                !isForegroundActive()) {
                const LONG_PTR ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                if ((ex & WS_EX_NOACTIVATE) != 0) {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & ~static_cast<LONG_PTR>(WS_EX_NOACTIVATE));
                }
                if (!tools3000::core::WinUtils::activateWindowForeground(hwnd)) {
                    BringWindowToTop(hwnd);
                    SetForegroundWindow(hwnd);
                }
            }
        }
        return;
    }
    if (action == "windowActivated") {
        const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
        const bool visible = m_visible.load(std::memory_order_acquire);
        const HWND fg = GetForegroundWindow();
        const bool fgMatchesSelf =
            (hwnd != nullptr && IsWindow(hwnd) != FALSE) &&
            (fg == hwnd || (fg != nullptr && IsChild(hwnd, fg) != FALSE));
        const bool hasNoActivate =
            (hwnd != nullptr && IsWindow(hwnd) != FALSE) &&
            ((GetWindowLongPtrW(hwnd, GWL_EXSTYLE) & WS_EX_NOACTIVATE) != 0);
        if (ClipboardPopupPolicy::shouldAcceptWindowActivated(visible, fgMatchesSelf, hasNoActivate)) {
            m_focusActivated.store(true, std::memory_order_release);
            m_keyboardNavArmed.store(true, std::memory_order_release);
        }
        return;
    }
    if (action == "windowDeactivated") {
        const uint64_t reqEpoch = msg.value("showEpoch", static_cast<uint64_t>(0));
        const uint64_t curEpoch = m_showEpoch.load(std::memory_order_acquire);
        if (!ClipboardPopupPolicy::isPopupActionEpochFresh(reqEpoch, curEpoch)) {
            return;
        }
        const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
        const bool hideOnBlur = mgr.getSettings().hideOnBlur;
        if (!m_inSizeMove.load(std::memory_order_acquire) && !m_inNativeDrag.load(std::memory_order_acquire)) {
            const HWND liveFg = GetForegroundWindow();
            if (liveFg && (!selfHwnd || (liveFg != selfHwnd && !IsChild(selfHwnd, liveFg)))) {
                if (HWND validFg = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(liveFg, selfHwnd)) {
                    m_previousForegroundHwnd = validFg;
                }
            }
        }
        const uint64_t nowTick = GetTickCount64();
        const uint64_t lastPasteTick = m_lastPasteKeepOpenTick.load(std::memory_order_acquire);
        if (m_pasteTopmostHold && !m_pinned && !m_dragSessionHold &&
            (lastPasteTick == 0 || nowTick < lastPasteTick || (nowTick - lastPasteTick) >= 1200)) {
            m_pasteTopmostHold = false;
            cancelPasteTopmostTimer();
            if (m_runtimeInitialized) {
                (void)sendHostCmd("setTopmost", json{{"topmost", false}});
            }
        }
        const uint64_t gen = m_generation.load();
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this, gen, curEpoch, hideOnBlur]() {
            if (gen != m_generation.load() || curEpoch != m_showEpoch.load(std::memory_order_acquire)) return;
            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            if (!ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
                    m_visible.load(std::memory_order_acquire),
                    false,
                    m_pinned,
                    m_inSizeMove.load(std::memory_order_acquire),
                    m_inNativeDrag.load(std::memory_order_acquire),
                    GetTickCount64(),
                    m_showTimeTick,
                    m_lastNativeDragEndTick.load(std::memory_order_acquire),
                    m_dragSessionHold,
                    hideOnBlur,
                    m_lastPasteKeepOpenTick.load(std::memory_order_acquire))) {
                return;
            }
            const HWND fg = GetForegroundWindow();
            if (!hwnd || (fg != hwnd && (!fg || !IsChild(hwnd, fg)))) {
                hide();
            }
        });
        return;
    }
    if (action == "maximizeChanged") {
        const bool maxd = msg.value("maximized", false);
        if (m_maximized != maxd) {
            m_maximized = maxd;
            pushWindowStateNow();
        }
        return;
    }
    if (action == "sizeMoveBegin") {
        m_inSizeMove.store(true, std::memory_order_release);
        m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().hide();
        return;
    }
    if (action == "boundsChanged") {
        m_inSizeMove.store(false, std::memory_order_release);
        const bool maxd = msg.value("maximized", false);
        m_maximized = maxd;
        if (!maxd) {
            const int left = msg.value("left", 0);
            const int top = msg.value("top", 0);
            const int right = msg.value("right", 0);
            const int bottom = msg.value("bottom", 0);
            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            HMONITOR mon = hwnd ? MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) : nullptr;
            if (!mon) mon = tools3000::core::dpi::activeMonitor();
            const float scale = mon
                ? tools3000::core::WinUtils::getUiScaleForMonitor(mon)
                : tools3000::core::WinUtils::getUiScaleForDpi(msg.value("dpi", 96u));
            if (right - left >= 300 && bottom - top >= 240) {
                auto s = mgr.getSettings();
                const int dipW = std::clamp(
                    static_cast<int>(std::lround((right - left) / scale)),
                    ClipboardPopupPolicy::MIN_WINDOW_WIDTH_DIP,
                    2400);
                const int dipH = std::clamp(
                    static_cast<int>(std::lround((bottom - top) / scale)),
                    ClipboardPopupPolicy::MIN_WINDOW_HEIGHT_DIP,
                    1600);
                bool hasMonInfo = false;
                double relX = 0.5;
                double relY = 0.38;
                std::string dev;
                if (s.windowPositionMode == "remember_last") {
                    MONITORINFOEXW mi{};
                    mi.cbSize = sizeof(mi);
                    if (mon && GetMonitorInfoW(mon, &mi)) {
                        const double workW = (std::max)(1.0, static_cast<double>(mi.rcWork.right - mi.rcWork.left - (right - left)));
                        const double workH = (std::max)(1.0, static_cast<double>(mi.rcWork.bottom - mi.rcWork.top - (bottom - top)));
                        relX = std::clamp((left - mi.rcWork.left) / workW, 0.0, 1.0);
                        relY = std::clamp((top - mi.rcWork.top) / workH, 0.0, 1.0);
                        dev = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
                        hasMonInfo = true;
                    }
                }
                const auto outcome = ClipboardPopupPolicy::applyBoundsChangedToSettings(
                    s, left, top, dipW, dipH, hasMonInfo, relX, relY, dev);
                if (outcome.settingsChanged) {
                    (void)mgr.updateSettings(s);
                    LOG_INFO("SlintClipboardWindow: updated remember_last anchor x={}, y={}, {}x{} DIP on {}",
                             s.lastX, s.lastY, s.windowWidthDip, s.windowHeightDip, s.lastMonitorDevice);
                }
            }
        }
        return;
    }
    if (action == "splitRatioChanged") {
        tools3000::core::ConfigManager::instance().set(
            "/clipboard/splitRatio", std::clamp(msg.value("ratio", 0.56), 0.34, 0.72));
        return;
    }
    if (action == "requestFocus") { requestInteractiveFocus(); return; }
    if (action == "hideWindow") {
        const uint64_t reqEpoch = msg.value("showEpoch", static_cast<uint64_t>(0));
        if (!ClipboardPopupPolicy::isPopupActionEpochFresh(reqEpoch, m_showEpoch.load(std::memory_order_acquire))) return;
        hide();
        return;
    }
    if (action == "osEndSession") {
        if (msg.value("ending", false)) {
            m_visible.store(false, std::memory_order_release);
            m_pendingShowAfterLoad.store(false, std::memory_order_release);
            const HWND prev = m_hwnd.exchange(nullptr, std::memory_order_acq_rel);
            if (prev && tools3000::clipboard::ClipboardManager::activeClipboardPopupHwnd() == prev) {
                tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(nullptr);
            }
            m_runtimeInitialized = false;
        }
        return;
    }
    if (action == "setWindowPinned") { setPinned(msg.value("pinned", !m_pinned)); return; }
    if (action == "toggleMaximize") { toggleMaximize(); return; }
    if (action == "toggleFixedPlacement") { (void)toggleFixedPlacement(); return; }
    if (action == "setActivePreviewTarget") {
        const uint64_t imgId = msg.value("imageItemId", static_cast<uint64_t>(0));
        setActiveSelectedImageId(imgId);
        probeImageSidecarAsync(imgId);
        return;
    }
    if (action == "query") {
        m_trashMode = false;
        pushQueryAsync(msg.value("query", ""), msg.value("kind", "all"), msg.value("groupId", ""),
                       msg.value("excludePinned", false), msg.value("requestSeq", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "getItem") {
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
        if (id > 0) {
            const std::string raw = mgr.getItemRawJson(id);
            if (!raw.empty()) {
                json parsed = json::parse(raw, nullptr, false);
                if (!parsed.is_discarded()) {
                    (void)sendHostCmd("setItemDetail", json{{"id", id}, {"item", std::move(parsed)}});
                }
            }
        }
        return;
    }
    if (action == "updateHidePinned") {
        auto s = mgr.getSettings();
        s.hidePinnedInOtherCategories = msg.value("hidePinned", false);
        (void)mgr.updateSettings(s);
        return;
    }
    if (action == "setListDensity") {
        const std::string normalized = tools3000::clipboard::ClipboardManager::normalizeListDensity(
            msg.value("density", "comfortable"));
        const std::string category = tools3000::clipboard::ClipboardManager::normalizeDensityCategory(
            msg.value("category", std::string{}));
        auto s = mgr.getSettings();
        bool changed = false;
        if (s.rememberDensityPerCategory && !category.empty()) {
            const auto it = s.listDensityByCategory.find(category);
            if (it == s.listDensityByCategory.end() || it->second != normalized) {
                s.listDensityByCategory[category] = normalized;
                changed = true;
            }
        } else if (s.listDensity != normalized) {
            s.listDensity = normalized;
            changed = true;
        }
        if (changed) (void)mgr.updateSettings(s);
        pushSettingsNow();
        return;
    }
    if (action == "resolveDensityScopeHint") {
        auto s = mgr.getSettings();
        const bool enablePerCat = msg.value("enablePerCategory", false);
        s.densityScopeHintDismissed = true;
        s.rememberDensityPerCategory = enablePerCat;
        if (enablePerCat) {
            const std::string cat = tools3000::clipboard::ClipboardManager::normalizeDensityCategory(
                msg.value("category", std::string{}));
            const std::string den = tools3000::clipboard::ClipboardManager::normalizeListDensity(
                msg.value("density", s.listDensity));
            if (!cat.empty()) s.listDensityByCategory[cat] = den;
        }
        (void)mgr.updateSettings(s);
        pushSettingsNow();
        return;
    }
    auto applyModeAdaptiveResize = [this](const tools3000::clipboard::ClipboardSettings& s, bool wasSingle) {
        const bool nowSingle = ClipboardPopupPolicy::isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        if (wasSingle == nowSingle || m_maximized || s.lockWindowBounds) {
            return;
        }
        RECT nextRc{};
        const HWND hwndNow = m_hwnd.load(std::memory_order_acquire);
        const float uiScale = tools3000::core::WinUtils::getUserUiScaleMultiplier(hwndNow);
        const int targetDipW = ClipboardPopupPolicy::scaleDipByUiMultiplier(
            ClipboardPopupPolicy::effectiveWidthDipForMode(
                s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip),
            uiScale);
        if (ClipboardHoverPreviewWindow::computeAdaptiveModeResizeRectForHwnd(hwndNow, targetDipW, nextRc)) {
            (void)sendHostCmd("applyBounds", json{
                {"left", nextRc.left},
                {"top", nextRc.top},
                {"right", nextRc.right},
                {"bottom", nextRc.bottom},
                {"maximized", false},
            });
        }
    };
    if (action == "setShowPreviewPane") {
        ClipboardHoverPreviewWindow::instance().hide();
        const bool nextShow = msg.value("show", true);
        auto s = mgr.getSettings();
        const bool wasSingle = ClipboardPopupPolicy::isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        if (s.showPreviewPane != nextShow || (nextShow && s.minimalMode)) {
            s.showPreviewPane = nextShow;
            if (nextShow) s.minimalMode = false;
            if (!s.lockWindowBounds) {
                s.windowWidthDip = ClipboardPopupPolicy::effectiveWidthDipForMode(
                    s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip);
            }
            (void)mgr.updateSettings(s);
            applyModeAdaptiveResize(s, wasSingle);
        }
        pushSettingsNow();
        return;
    }
    if (action == "setMinimalMode") {
        ClipboardHoverPreviewWindow::instance().hide();
        const bool nextMinimal = msg.value("minimal", false);
        auto s = mgr.getSettings();
        const bool wasSingle = ClipboardPopupPolicy::isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        if (s.minimalMode != nextMinimal) {
            s.minimalMode = nextMinimal;
            if (!s.lockWindowBounds) {
                s.windowWidthDip = ClipboardPopupPolicy::effectiveWidthDipForMode(
                    s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip);
            }
            (void)mgr.updateSettings(s);
            applyModeAdaptiveResize(s, wasSingle);
        }
        pushSettingsNow();
        return;
    }
    if (action == "hoverPreviewShow") {
        const auto s = mgr.getSettings();
        const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
        const uint64_t itemId = msg.value("id", static_cast<uint64_t>(0));
        const double anchorYDip = msg.value("anchorYDip", 0.0);
        const bool visible = isVisible();
        const bool inSizeMove = m_inSizeMove.load(std::memory_order_acquire);
        const bool inNativeDrag = m_inNativeDrag.load(std::memory_order_acquire);
        const bool policyAllowed = ClipboardPopupPolicy::shouldShowHoverPreview(
            s.hoverPreviewMode, s.showPreviewPane, s.minimalMode);
        const bool cursorOnPopup = visible && ClipboardHoverPreviewWindow::isCursorUnoccludedOnPopup(hwnd);
        const uint64_t curHoverGen = m_hoverPreviewGeneration.load(std::memory_order_acquire);
        if (!ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
                visible, inSizeMove, inNativeDrag, policyAllowed, actionHoverGen, curHoverGen,
                cursorOnPopup, GetTickCount64(), m_lastNativeDragEndTick.load(std::memory_order_acquire))) {
            ClipboardHoverPreviewWindow::instance().hide();
            return;
        }
        ClipboardHoverPreviewWindow::instance().showForItemAtPopupDipY(hwnd, itemId, anchorYDip);
        return;
    }
    if (action == "hoverPreviewHide") { ClipboardHoverPreviewWindow::instance().hide(); return; }

    auto resolveTargetForPaste = [this](bool rustWasFocused) -> HWND {
        const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
        if (rustWasFocused && m_previousForegroundHwnd && IsWindow(m_previousForegroundHwnd) &&
            !IsIconic(m_previousForegroundHwnd)) {
            if (HWND validPrev =
                    ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(m_previousForegroundHwnd, selfHwnd)) {
                return validPrev;
            }
        }
        return resolvePasteTargetHwnd();
    };
    auto handoffForegroundAndHideForPaste = [this](bool hideAfter, bool autoPaste, bool rustWasFocused, HWND target) -> bool {
        const HWND selfHwnd = m_hwnd.load(std::memory_order_acquire);
        const HWND fgNow = GetForegroundWindow();
        const bool selfIsFgNow =
            (selfHwnd != nullptr && fgNow != nullptr && (fgNow == selfHwnd || IsChild(selfHwnd, fgNow) != FALSE));
        const bool heldForeground =
            m_focusActivated.load(std::memory_order_acquire) || rustWasFocused || selfIsFgNow;

        if (heldForeground) {
            AllowSetForegroundWindow(ASFW_ANY);
        }
        if (hideAfter) {
            hide();
        } else if (autoPaste) {
            markPasteKeepOpenSession();
        }
        if (heldForeground && autoPaste && target && IsWindow(target)) {
            AllowSetForegroundWindow(ASFW_ANY);
            if (!tools3000::clipboard::ClipboardManager::isTargetForegroundActive(target)) {
                if (!SetForegroundWindow(target) ||
                    !tools3000::clipboard::ClipboardManager::isTargetForegroundActive(target)) {
                    (void)tools3000::core::WinUtils::activateWindowForeground(target);
                }
            }
        }
        if (!hideAfter && autoPaste && heldForeground && !isForegroundActive()) {
            m_focusActivated.store(false, std::memory_order_release);
        }
        return heldForeground;
    };

    if (action == "pasteItem") {
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
        const auto s = mgr.getSettings();
        const bool plain = msg.value("plainTextOnly", s.plainTextByDefault);
        const bool autoPaste = msg.value("autoPaste", s.autoPaste);
        const bool hideAfter = msg.value("hideAfter", s.hideOnPaste && !m_pinned);
        if (auto& hk = tools3000::core::HotkeyManager::instance(); hk.hasActiveCaptureTextTarget()) {
            const std::wstring wtext = extractTextForCaptureEditor(mgr, {id}, "");
            if (!wtext.empty()) {
                if (hideAfter) hide();
                (void)hk.tryInsertIntoActiveCaptureTextTarget(wtext);
            }
            return;
        }
        const bool rustWasFocused = msg.value("wasFocused", false);
        const HWND target = resolveTargetForPaste(rustWasFocused);
        const bool recoveredFromFocusLoss = handoffForegroundAndHideForPaste(hideAfter, autoPaste, rustWasFocused, target);
        std::thread([id, plain, autoPaste, target, recoveredFromFocusLoss]() {
            if (!tools3000::clipboard::ClipboardManager::instance().activateItem(
                    id, plain, autoPaste, target, recoveredFromFocusLoss)) {
                LOG_WARN("SlintClipboardWindow: activateItem failed (id={}, plain={}, autoPaste={}, target=0x{:X})",
                         id, plain, autoPaste, reinterpret_cast<uintptr_t>(target));
            }
        }).detach();
        return;
    }
    if (action == "pasteItemsBatch") {
        auto ids = extractUint64Array(msg, "ids");
        const auto s = mgr.getSettings();
        const std::string sep = msg.value("separator", "\n");
        const bool autoPaste = msg.value("autoPaste", s.autoPaste);
        const bool hideAfter = msg.value("hideAfter", s.hideOnPaste && !m_pinned);
        if (auto& hk = tools3000::core::HotkeyManager::instance(); hk.hasActiveCaptureTextTarget()) {
            const std::wstring wtext = extractTextForCaptureEditor(mgr, ids, sep);
            if (!wtext.empty()) {
                if (hideAfter) hide();
                (void)hk.tryInsertIntoActiveCaptureTextTarget(wtext);
            }
            return;
        }
        const bool rustWasFocused = msg.value("wasFocused", false);
        const HWND target = resolveTargetForPaste(rustWasFocused);
        const bool recoveredFromFocusLoss =
            handoffForegroundAndHideForPaste(hideAfter, autoPaste, rustWasFocused, target);
        std::thread([ids = std::move(ids), sep, autoPaste, target, recoveredFromFocusLoss]() {
            if (!tools3000::clipboard::ClipboardManager::instance().activateItemsBatch(
                    ids, sep, autoPaste, target, recoveredFromFocusLoss)) {
                LOG_WARN("SlintClipboardWindow: activateItemsBatch failed (count={}, autoPaste={}, target=0x{:X})",
                         ids.size(), autoPaste, reinterpret_cast<uintptr_t>(target));
            }
        }).detach();
        return;
    }
    if (action == "togglePin") { (void)mgr.togglePin(msg.value("id", static_cast<uint64_t>(0))); return; }
    if (action == "movePinnedItem") {
        (void)mgr.movePinnedItem(
            msg.value("id", static_cast<uint64_t>(0)),
            msg.value("moveAction", 0),
            extractUint64Array(msg, "visiblePinnedIds"));
        return;
    }
    if (action == "reorderPinnedItem") {
        (void)mgr.reorderPinnedItem(
            msg.value("dragId", static_cast<uint64_t>(0)),
            msg.value("targetId", static_cast<uint64_t>(0)),
            msg.value("insertAfter", false));
        return;
    }
    if (action == "deleteItem") {
        pushUndoToastIfTrashed(mgr.deleteItemReturningTrashedIds(msg.value("id", static_cast<uint64_t>(0))));
        return;
    }
    if (action == "deleteItems") {
        pushUndoToastIfTrashed(mgr.deleteItemsReturningTrashedIds(
            extractUint64Array(msg, "ids"), msg.value("skipPinned", false)));
        return;
    }
    if (action == "clearHistory") {
        const bool keepPinned = msg.value("keepPinned", true);
        const auto trashed = mgr.clearHistoryReturningTrashedIds(keepPinned);
        pushUndoToastIfTrashed(trashed);
        LOG_INFO("SlintClipboardWindow: cleared history (keepPinned={}, trashed={})", keepPinned, trashed.size());
        return;
    }
    if (action == "queryTrash") {
        m_trashMode = true;
        pushTrashQueryAsync(msg.value("query", ""), msg.value("requestSeq", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "exitTrashMode") {
        m_trashMode = false;
        m_lastTrashQuery.clear();
        pushGroupsNow();
        pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, m_lastExcludePinned,
                       msg.value("requestSeq", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "restoreTrashItems") {
        m_undoToastDeadlineTick.store(0, std::memory_order_release);
        LOG_INFO("SlintClipboardWindow: restored {} items from trash",
                 mgr.restoreTrashItems(extractUint64Array(msg, "ids")));
        return;
    }
    if (action == "restoreAllTrash") {
        m_undoToastDeadlineTick.store(0, std::memory_order_release);
        LOG_INFO("SlintClipboardWindow: restored all {} items from trash", mgr.restoreAllTrash());
        return;
    }
    if (action == "purgeTrashItems") {
        LOG_INFO("SlintClipboardWindow: purged {} items from trash",
                 mgr.purgeTrashItems(extractUint64Array(msg, "ids")));
        return;
    }
    if (action == "emptyTrash") {
        LOG_INFO("SlintClipboardWindow: emptied trash ({} purged)", mgr.emptyTrash());
        return;
    }
    if (action == "undoToastDismissed") { m_undoToastDeadlineTick.store(0, std::memory_order_release); return; }
    if (action == "updateItemText") {
        (void)mgr.updateItemText(msg.value("id", static_cast<uint64_t>(0)), msg.value("text", ""));
        return;
    }
    if (action == "createGroup") {
        const auto created = mgr.createGroup(msg.value("name", ""));
        if (created.is_object() && created.contains("id") && created["id"].is_string()) {
            m_lastGroupId = created["id"].get<std::string>();
            json groupsWithActive = json::parse(mgr.listGroupsRawJson(), nullptr, false);
            if (groupsWithActive.is_object()) {
                groupsWithActive["activeGroupId"] = m_lastGroupId;
                (void)sendHostCmd("setGroups", groupsWithActive);
            } else {
                pushGroupsNow();
            }
            pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, m_lastExcludePinned, 0);
        } else {
            pushGroupsNow();
        }
        return;
    }
    if (action == "renameGroup") { (void)mgr.renameGroup(msg.value("id", ""), msg.value("name", "")); return; }
    if (action == "deleteGroup") {
        const std::string gid = msg.value("id", "");
        if (m_lastGroupId == gid) m_lastGroupId.clear();
        (void)mgr.deleteGroup(gid);
        return;
    }
    if (action == "setItemsGroup") {
        (void)mgr.setItemsGroup(extractUint64Array(msg, "ids"), msg.value("groupId", ""));
        return;
    }
    if (action == "pinItem" || action == "pinImage") {
        pinItemToScreenAt(
            msg.value("id", static_cast<uint64_t>(0)),
            msg.value("autoOcr", false),
            msg.value("autoTranslate", false),
            nullptr);
        return;
    }
    if (action == "editImage") {
        if (!tools3000::core::ConfigManager::instance().get<bool>("/plugins/capture/enabled", true)) return;
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
        const auto blobPath = mgr.resolveImageBlobPath(id);
        std::error_code ec;
        if (blobPath.empty() || !std::filesystem::exists(blobPath, ec)) return;
        const auto item = (id > 0) ? mgr.getItem(id) : nlohmann::json{};
        const std::string srcApp = item.is_object() ? item.value("sourceApp", std::string{}) : std::string{};
        EditImageCallback editCb;
        {
            std::lock_guard<std::mutex> lock(m_sidecarCbMutex);
            editCb = m_editImageCallback;
        }
        if (!editCb) return;
        hide();
        tools3000::core::MainThreadDispatcher::instance().postDeferred(
            [cb = std::move(editCb), p = blobPath.wstring(), srcApp]() {
                cb(p, srcApp, std::string{});
            });
        return;
    }
    if (action == "openImageViewer") {
        ClipboardHoverPreviewWindow::openImageBlobWithViewerPreference(msg.value("id", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "setItemNote") {
        (void)mgr.setItemNote(msg.value("id", static_cast<uint64_t>(0)), msg.value("note", std::string{}), true);
        return;
    }
    if (action == "saveImageAs") {
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
        const uint64_t gen = m_generation.load();
        m_inSizeMove.store(true, std::memory_order_release);
        if (!ClipboardHoverPreviewWindow::saveImageBlobAsAsync(
                m_hwnd.load(std::memory_order_acquire),
                id,
                [this, gen]() {
                    if (gen == m_generation.load()) {
                        m_inSizeMove.store(false, std::memory_order_release);
                    }
                })) {
            m_inSizeMove.store(false, std::memory_order_release);
        }
        return;
    }
    if (action == "openFolder") {
        const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(msg.value("path", ""));
        if (!wpath.empty()) (void)tools3000::core::WinUtils::openFolderAndSelectItem(wpath);
        return;
    }
    if (action == "copyRawText") {
        const std::wstring wtext = tools3000::core::WinUtils::utf8ToWstring(msg.value("text", ""));
        std::thread([wtext]() { (void)writePlainUtf16ToClipboardBypass(wtext); }).detach();
        return;
    }

    // ── 粘贴队列操作全集 ───────────────────────────────────────────────────────
    if (action == "queueToggleRecord") {
        if (mgr.togglePasteQueueRecording() && msg.value("hideAfter", false) && !m_pinned) hide();
        pushQueueStateNow();
        return;
    }
    if (action == "queueEnqueueIds") {
        const bool append = msg.value("append", false);
        if (mgr.enqueueClipboardIds(extractUint64Array(msg, "ids"), append) > 0 &&
            msg.value("hideAfter", !append && !m_pinned) && !m_pinned) {
            hide();
        }
        pushQueueStateNow();
        return;
    }
    if (action == "queueEnqueueSplitLines") {
        const bool append = msg.value("append", false);
        std::string text = msg.value("text", "");
        if (text.empty()) {
            const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
            if (id > 0) {
                const auto item = mgr.getItem(id);
                if (item.is_object()) {
                    text = item.value("text", item.value("preview", ""));
                }
            }
        }
        if (mgr.enqueueSplitLines(text, append) > 0 &&
            msg.value("hideAfter", !append && !m_pinned) && !m_pinned) {
            hide();
        }
        pushQueueStateNow();
        return;
    }
    if (action == "queuePasteNext" || action == "queueAutoFillTab") {
        const bool hideAfter = msg.value("hideAfter", !m_pinned);
        const bool rustWasFocused = msg.value("wasFocused", false);
        const HWND target = resolveTargetForPaste(rustWasFocused);
        (void)handoffForegroundAndHideForPaste(hideAfter && isVisible(), true, rustWasFocused, target);
        if (action == "queuePasteNext") {
            (void)mgr.pasteNextFromQueue(target, false, false);
        } else {
            (void)mgr.startPasteQueueAutoFillTab(target);
        }
        pushQueueStateNow();
        return;
    }
    if (action == "queueStopAutoFill") { mgr.stopPasteQueueAutoFill(); pushQueueStateNow(); return; }
    if (action == "queueStepBack") { (void)mgr.stepBackInQueue(); pushQueueStateNow(); return; }
    if (action == "queueSkipNext") { (void)mgr.skipNextInQueue(); pushQueueStateNow(); return; }
    if (action == "queueJumpTo") { (void)mgr.jumpToInQueue(msg.value("index", static_cast<size_t>(0))); pushQueueStateNow(); return; }
    if (action == "queueRemoveItem") { (void)mgr.removeFromQueue(msg.value("queueItemId", static_cast<uint64_t>(0))); pushQueueStateNow(); return; }
    if (action == "queueMoveItem") {
        (void)mgr.moveItemInQueue(
            msg.value("fromIndex", static_cast<size_t>(0)),
            msg.value("toIndex", static_cast<size_t>(0)));
        pushQueueStateNow();
        return;
    }
    if (action == "queueSetLoopMode") { mgr.setPasteQueueLoopMode(msg.value("loopMode", false)); pushQueueStateNow(); return; }
    if (action == "queueClear") { mgr.clearPasteQueue(); pushQueueStateNow(); return; }
}

void SlintClipboardWindow::probeImageSidecarAsync(uint64_t itemId) {
    const uint64_t epoch = m_sidecarProbeEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    if (itemId == 0 || !m_runtimeInitialized) return;
    HasImageSidecarCallback probeCb;
    {
        std::lock_guard<std::mutex> lock(m_sidecarCbMutex);
        probeCb = m_hasImageSidecarCallback;
    }
    if (!probeCb) return;
    const auto blobPath = tools3000::clipboard::ClipboardManager::instance().resolveImageBlobPath(itemId);
    if (blobPath.empty()) return;
    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    m_sidecarProbeThread.startChained([this, gen, epoch, itemId, blobPath, cb = std::move(probeCb)](std::stop_token st) {
        if (st.stop_requested() || gen != m_generation.load(std::memory_order_acquire) ||
            epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire)) {
            return;
        }
        const bool hasSidecar = cb(blobPath);
        if (st.stop_requested() || gen != m_generation.load(std::memory_order_acquire) ||
            epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire)) {
            return;
        }
        tools3000::core::MainThreadDispatcher::instance().post([this, gen, epoch, itemId, hasSidecar]() {
            if (gen != m_generation.load(std::memory_order_acquire) ||
                epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire) ||
                !m_runtimeInitialized) {
                return;
            }
            (void)sendHostCmd("setItemDetail", json{
                {"id", itemId},
                {"item", {{"id", itemId}, {"kind", "image"}, {"hasSidecar", hasSidecar}}},
            });
        });
    }, /*requestStopPrevious=*/true);
}

}  // namespace tools3000::ui
