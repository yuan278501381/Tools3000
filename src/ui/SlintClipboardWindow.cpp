// ─────────────────────────────────────────────────────────────────────────────
// SlintClipboardWindow.cpp — 进程内原生 Rust/Slint 剪贴板悬浮面板宿主控制器实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/SlintClipboardWindow.h"
#include "ui/ClipboardHoverPreviewWindow.h"
#include "ui/ClipboardPinDragSession.h"
#include "ui/ClipboardPopupPolicy.h"
#include "clipboard/ClipboardManager.h"
#include "core/stats/StatsManager.h"
#include "clipboard/ClipboardNativeDrag.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/i18n/UiI18n.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/VirtualDesktopController.h"
#include "core/utils/WinUtils.h"

#include <nlohmann/json.hpp>

#include <dwmapi.h>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstdlib>
#include <cwctype>
#include <memory>
#include <thread>

using json = nlohmann::json;

namespace tools3000::ui {

namespace {

constexpr const wchar_t* kClipboardUiDllName = L"Tools3000_ClipboardUi.dll";
constexpr uint32_t kSlintQueryLimit = 5000;
constexpr uint32_t kSlintFirstPaintLimit = 48;

inline std::vector<uint64_t> extractUint64Array(const json& msg, const char* key) {
    return ClipboardPopupPolicy::extractJsonUint64Array(msg, key);
}

std::wstring extractTextForCaptureEditor(
    tools3000::clipboard::ClipboardManager& mgr, const std::vector<uint64_t>& ids, const std::string& sep) {
    std::string combined; size_t added = 0;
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

struct PendingLoadedRuntime {
    ClipboardUiDllApi api{};
    bool loadedOk = false;
    bool adopted = false;

    ~PendingLoadedRuntime() {
        if (!adopted && api.module) {
            if (api.setNativeDragHandler) api.setNativeDragHandler(nullptr, nullptr);
            if (api.setPinDragHandler) api.setPinDragHandler(nullptr, nullptr);
            if (api.shutdown) api.shutdown();
            api.unload();
        }
    }
};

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
        ? tools3000::core::dpi::monitorAtPoint(cursorPt) : tools3000::core::dpi::activeMonitor();
    outUiScale = tools3000::core::WinUtils::getUserUiScaleMultiplierForMonitor(mon);
    auto pin = ClipboardPopupPolicy::buildScaledPlacementInput(cfg, outUiScale);
    pin.hasCursorPos = hasCursor; pin.cursorX = cursorPt.x; pin.cursorY = cursorPt.y;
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
// 全局多态宿主入口 (IClipboardPopupHost.h 实现 — 唯一原生 Slint 后端)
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
    const auto exeDir = tools3000::core::WinUtils::getExeDirectory();
    std::error_code ec;

    // 1. 正式部署与标准同目录路径：<exeDir>\Tools3000_ClipboardUi.dll
    const auto besideExe = exeDir / kClipboardUiDllName;
    if (std::filesystem::is_regular_file(besideExe, ec)) {
        return besideExe;
    }

    // 2. 本地研发态直接从 build/bin/Release 寻址仓库 Rust 产物
#if defined(_M_ARM64)
    constexpr const wchar_t* kTargetTriple = L"aarch64-pc-windows-msvc";
#else
    constexpr const wchar_t* kTargetTriple = L"x86_64-pc-windows-msvc";
#endif
    std::filesystem::path cur = exeDir;
    for (int depth = 0; depth < 5; ++depth) {
        const auto relCandidate =
            cur / L"src" / L"clipboard_ui" / L"target" / kTargetTriple / L"release" / kClipboardUiDllName;
        if (std::filesystem::is_regular_file(relCandidate, ec)) {
            return relCandidate;
        }
        const auto dbgCandidate =
            cur / L"src" / L"clipboard_ui" / L"target" / kTargetTriple / L"debug" / kClipboardUiDllName;
        if (std::filesystem::is_regular_file(dbgCandidate, ec)) {
            return dbgCandidate;
        }
        if (!cur.has_parent_path() || cur.parent_path() == cur) break;
        cur = cur.parent_path();
    }
    return {};
}

bool SlintClipboardWindow::isDllAvailable() {
    return !resolveDllPath().empty();
}

tools3000::core::DiskAwarePopupPolicy SlintClipboardWindow::resolveActivePolicy() const noexcept {
    return tools3000::core::currentDiskAwarePopupPolicy(
        tools3000::clipboard::ClipboardManager::instance().getDataDir());
}

void SlintClipboardWindow::prefetchRuntimeAssetsToOsCache(const std::atomic<bool>& cancelled) const noexcept {
    if (cancelled.load(std::memory_order_acquire)) return;
    const auto dllPath = resolveDllPath();
    if (!dllPath.empty()) {
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(dllPath, 32ULL * 1024ULL * 1024ULL);
    }
    if (cancelled.load(std::memory_order_acquire)) return;
    const auto fontPath = locateNotoFontWoff2BesideExe();
    if (!fontPath.empty()) {
        (void)tools3000::core::WinUtils::prefetchFileToOsCache(fontPath, 4ULL * 1024ULL * 1024ULL);
    }
}

void SlintClipboardWindow::scheduleStartupWarmupIfEnabled() {
    // 独立功能开关门控（零连坐）：剪贴板关闭时绝对 0 触盘、0 DLL 加载、0 预热
    if (!tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
        cancelStartupWarmup();
        return;
    }
    if (!isDllAvailable()) {
        return;
    }
    if (m_loadState.load(std::memory_order_acquire) == RuntimeLoadState::Ready) {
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
            // 第 1 步：顺序预读 DLL 与思源黑体 WOFF2 进 OS 页缓存（0 进程私有内存增量，压缩 HDD 随机寻道）
            prefetchRuntimeAssetsToOsCache(cancelled);

            if (mode == tools3000::core::DiskAwarePrewarmMode::PrefetchAndWarmRuntime &&
                !cancelled.load(std::memory_order_acquire) &&
                gen == m_generation.load(std::memory_order_acquire) &&
                tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
                // 第 2 步：在主线程发起低优先级单飞异步运行时预初始化（不创建 HWND，仅预热轻线程与字体缓存）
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

void SlintClipboardWindow::adoptLoadedRuntimeOnMainThread(
    const ClipboardUiDllApi& loadedApi,
    const std::filesystem::path& dllPath) {
    m_api = loadedApi;
    m_runtimeInitialized = true;
    m_loadState.store(RuntimeLoadState::Ready, std::memory_order_release);

    const auto policy = resolveActivePolicy();
    if (m_api.configureCacheBudget) {
        m_api.configureCacheBudget(policy.maxThumbEntries);
    }

    registerEventPushers();
    pushAppearanceNow();
    pushSettingsNow();
    pushGroupsNow();
    pushQueueStateNow();

    // 为 HDD 长保活与所有档位兜底注册内核低内存监听（0 轮询线程；仅隐藏态响应瘦身，零连坐）
    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    (void)m_lowMemoryObserver.start(
        [this, gen]() {
            if (gen != m_generation.load(std::memory_order_acquire)) return;
            cleanupIdleWindowResources(IdleCleanupStage::LowMemory);
        },
        60'000u);

    LOG_INFO(
        "SlintClipboardWindow: native Slint runtime initialized from {} (maxThumbs={}, hdd={}, purgeIdleMs={})",
        tools3000::core::WinUtils::wstringToUtf8(dllPath.wstring()),
        policy.maxThumbEntries,
        policy.effectiveRotationalStorage,
        policy.windowPurgeIdleMs);
}

bool SlintClipboardWindow::ensureRuntimeLoadedSync() {
    if (m_runtimeInitialized && m_api.isLoaded()) {
        m_loadState.store(RuntimeLoadState::Ready, std::memory_order_release);
        return true;
    }
    const auto dllPath = resolveDllPath();
    if (dllPath.empty()) {
        LOG_WARN("SlintClipboardWindow: Tools3000_ClipboardUi.dll not found");
        m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
        return false;
    }
    ClipboardUiDllApi api{};
    if (!api.load(dllPath.c_str())) {
        LOG_ERROR("SlintClipboardWindow: LoadLibraryW failed for {} (err={})",
                  tools3000::core::WinUtils::wstringToUtf8(dllPath.wstring()),
                  GetLastError());
        m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
        return false;
    }

    const std::string appDirUtf8 =
        tools3000::core::WinUtils::pathToUtf8(tools3000::core::WinUtils::getExeDirectory());
    const std::string blobsDirUtf8 = tools3000::core::WinUtils::pathToUtf8(
        tools3000::clipboard::ClipboardManager::instance().getBlobsDir());

    if (api.init(appDirUtf8.c_str(), blobsDirUtf8.c_str(), &SlintClipboardWindow::onUiActionTrampoline, this) == 0) {
        LOG_ERROR("SlintClipboardWindow: t3k_clip_ui_init failed");
        api.unload();
        m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
        return false;
    }
    if (api.setNativeDragHandler) {
        api.setNativeDragHandler(&SlintClipboardWindow::onNativeDragExecTrampoline, this);
    }
    if (api.setPinDragHandler) {
        api.setPinDragHandler(&SlintClipboardWindow::onPinDragExecTrampoline, this);
    }

    adoptLoadedRuntimeOnMainThread(api, dllPath);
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
            return;  // 已在 Loading 或 Ready，单飞去重
        }
    }

    joinAsyncLoadThread();

    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    const auto dllPath = resolveDllPath();
    const std::string appDirUtf8 =
        tools3000::core::WinUtils::pathToUtf8(tools3000::core::WinUtils::getExeDirectory());
    const std::string blobsDirUtf8 = tools3000::core::WinUtils::pathToUtf8(
        tools3000::clipboard::ClipboardManager::instance().getBlobsDir());

    m_loadThread.start([this, gen, dllPath, appDirUtf8, blobsDirUtf8, lowPriorityIo]() {
        auto pending = std::make_shared<PendingLoadedRuntime>();
        DWORD lastErr = 0;
        if (!dllPath.empty()) {
            {
                // 仅对顺序预读文件进 OS 页缓存启用后台低 I/O 优先级；
                // 严禁在 THREAD_MODE_BACKGROUND_BEGIN 下调用 LoadLibraryW / init，
                // 防止低优先级线程持有 LdrpLoaderLock 阻塞主线程或钩子线程造成优先级反转死锁。
                tools3000::core::ScopedBackgroundIoPriority bgIo(lowPriorityIo);
                (void)tools3000::core::WinUtils::prefetchFileToOsCache(dllPath, 32ULL * 1024ULL * 1024ULL);
            }
            if (gen == m_generation.load(std::memory_order_acquire)) {
                if (pending->api.load(dllPath.c_str())) {
                    if (pending->api.init(
                            appDirUtf8.c_str(),
                            blobsDirUtf8.c_str(),
                            &SlintClipboardWindow::onUiActionTrampoline,
                            this) != 0) {
                        if (pending->api.setNativeDragHandler) {
                            pending->api.setNativeDragHandler(
                                &SlintClipboardWindow::onNativeDragExecTrampoline, this);
                        }
                        if (pending->api.setPinDragHandler) {
                            pending->api.setPinDragHandler(
                                &SlintClipboardWindow::onPinDragExecTrampoline, this);
                        }
                        pending->loadedOk = true;
                    } else {
                        pending->api.unload();
                    }
                } else {
                    lastErr = GetLastError();
                }
            }
        }

        if (gen != m_generation.load(std::memory_order_acquire)) {
            return;  // 宿主已销毁，PendingLoadedRuntime 析构自动清理
        }

        const bool posted = tools3000::core::MainThreadDispatcher::instance().post(
            [this, gen, pending, dllPath, lastErr]() {
                if (gen != m_generation.load(std::memory_order_acquire)) {
                    return;
                }
                if (!pending->loadedOk) {
                    m_loadState.store(RuntimeLoadState::Failed, std::memory_order_release);
                    LOG_ERROR(
                        "SlintClipboardWindow: async runtime load failed (dll={}, err={})",
                        tools3000::core::WinUtils::wstringToUtf8(dllPath.wstring()),
                        lastErr);
                    if (m_pendingShowAfterLoad.exchange(false, std::memory_order_acq_rel) &&
                        tools3000::clipboard::ClipboardManager::instance().isEnabled()) {
                        notifyClipboardRuntimeMissingToast();
                    }
                    return;
                }

                adoptLoadedRuntimeOnMainThread(pending->api, dllPath);
                pending->adopted = true;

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
            // clipboard:queueChanged 已由 ClipboardManager::m_changeNotifier 定向路由至 pushEventJson，
            // 此处不再重复订阅，避免单次队列更新触发两次全量刷表。
        });
}

void SlintClipboardWindow::unregisterEventPushers() {
    if (!m_eventPusherRegistered) return;
    tools3000::core::MessageBridge::instance().unregisterEventPusher("slint_clipboard_window");
    m_eventPusherRegistered = false;
}

void SlintClipboardWindow::pushAppearanceNow() {
    if (!m_runtimeInitialized || !m_api.setAppearance) return;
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
    const std::string dumped = payload.dump(-1, ' ', false, json::error_handler_t::replace);
    m_api.setAppearance(dumped.c_str());
}

void SlintClipboardWindow::pushSettingsNow() {
    if (!m_runtimeInitialized || !m_api.setSettings) return;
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
        {"listDensity", s.listDensity}, {"rememberDensityPerCategory", s.rememberDensityPerCategory},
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
    const std::string dumped = payload.dump(-1, ' ', false, json::error_handler_t::replace);
    m_api.setSettings(dumped.c_str());
}

void SlintClipboardWindow::pushGroupsNow() {
    if (!m_runtimeInitialized || !m_api.setGroups) return;
    const std::string raw = tools3000::clipboard::ClipboardManager::instance().listGroupsRawJson();
    m_api.setGroups(raw.c_str());
}

void SlintClipboardWindow::pushQueueStateNow() {
    if (!m_runtimeInitialized || !m_api.setQueueState) return;
    const auto q = tools3000::clipboard::ClipboardManager::instance().getPasteQueueStateJson();
    const std::string dumped = q.dump(-1, ' ', false, json::error_handler_t::replace);
    m_api.setQueueState(dumped.c_str());
}

void SlintClipboardWindow::pushWindowStateNow() {
    if (!m_runtimeInitialized || !m_api.setWindowState) return;
    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    const bool fixedMode = (cfg.windowPositionMode == "fixed");
    json payload = {
        {"pinned", m_pinned}, {"maximized", m_maximized}, {"positionMode", cfg.windowPositionMode},
        {"fixedLocked", fixedMode}, {"lockBounds", fixedMode && cfg.lockWindowBounds}, {"sizeLocked", cfg.lockWindowBounds},
    };
    const std::string dumped = payload.dump(-1, ' ', false, json::error_handler_t::replace);
    m_api.setWindowState(dumped.c_str());
}

void SlintClipboardWindow::pushIncrementalAppMeta(
    const std::vector<std::string>& rawSourceApps,
    size_t maxMissingExtractPerCall) {
    if (!m_runtimeInitialized || !m_api.upsertAppMeta || rawSourceApps.empty()) return;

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
        const std::string dumped = map.dump(-1, ' ', false, json::error_handler_t::replace);
        m_api.upsertAppMeta(dumped.c_str());
    }
}

void SlintClipboardWindow::pushQueryAsync(
    const std::string& query,
    const std::string& kind,
    const std::string& groupId,
    bool excludePinned,
    uint64_t reqSeq) {
    if (!m_runtimeInitialized || !m_api.setItemsSnapshot) return;
    m_lastQuery = query;
    m_lastKind = kind;
    m_lastGroupId = groupId;
    m_lastExcludePinned = excludePinned;
    if (reqSeq != 0) m_lastQuerySeq = reqSeq;

    const uint64_t dispatchEpoch = m_queryDispatchEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    if (!mgr.isStoreReady()) {
        // 后台异步加载 history.t3k 尚未完成时绝不阻塞主线程：展示轻量加载态，就绪后由 clipboard:updated 自动刷新
        if (m_api.setLoading) {
            m_api.setLoading(1);
        }
        mgr.triggerDeferredStoreLoad();
        return;
    }

    // 阶段 1（首屏瞬亮快路径）：先查询前 48 条极小 JSON 直推 Slint（< 0.15ms），0 卡顿点亮首屏
    const std::string firstRaw = mgr.queryItemsRawJson(
        query, kind, kSlintFirstPaintLimit, 0, groupId, excludePinned);
    m_api.setItemsSnapshot(firstRaw.c_str(), reqSeq);

    const uint64_t matchedCount = ClipboardPopupPolicy::extractJsonUnsignedFieldFast(firstRaw, "\"matched\":");
    const bool needStage2Full = (matchedCount > kSlintFirstPaintLimit);
    const auto policy = resolveActivePolicy();
    const size_t appMetaLimit = policy.appMetaBatchLimit;
    const uint64_t gen = m_generation.load(std::memory_order_acquire);

    // 后台低 I/O 优先级线程：先提取首屏可见条目的来源应用图标，再按需异步补齐 5000 条全量快照与剩余图标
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
            query, kind, kSlintQueryLimit, 0, groupId, excludePinned);
        if (gen != m_generation.load(std::memory_order_acquire) ||
            dispatchEpoch != m_queryDispatchEpoch.load(std::memory_order_acquire) ||
            !m_runtimeInitialized) {
            return;
        }
        if (m_api.setItemsSnapshot) {
            m_api.setItemsSnapshot(fullRaw.c_str(), reqSeq);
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
    if (!m_runtimeInitialized || !m_api.setTrashSnapshot) return;
    m_lastTrashQuery = query;
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    if (!mgr.isStoreReady()) {
        if (m_api.setLoading) m_api.setLoading(1);
        mgr.triggerDeferredStoreLoad();
        return;
    }
    const std::string trashRaw = mgr.queryTrashRawJson(
        query, 0, static_cast<uint32_t>(tools3000::clipboard::kDefaultClipboardTrashMaxItems));
    m_api.setTrashSnapshot(trashRaw.c_str(), reqSeq);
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
        } catch (...) {}
    }).detach();
}

void SlintClipboardWindow::pushUndoToastIfTrashed(const std::vector<uint64_t>& trashedIds) {
    if (trashedIds.empty() || !m_runtimeInitialized || !m_api.showUndoToast) return;
    constexpr uint64_t kUndoToastDurationMs = 5000;
    m_undoToastDeadlineTick.store(GetTickCount64() + kUndoToastDurationMs, std::memory_order_release);
    const std::string dumped = json({{"ids", trashedIds}, {"count", trashedIds.size()}}).dump();
    m_api.showUndoToast(dumped.c_str());
}

bool SlintClipboardWindow::isVisible() const noexcept {
    if (!m_visible.load(std::memory_order_acquire) || !m_runtimeInitialized ||
        !m_api.isVisible || m_api.isVisible() == 0) {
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
    // 绑定于剪贴板窗口可见生命周期（覆盖初始无焦点保护态以及钉住后切走焦点的可见态）：
    // 彻底绕开 Windows「悬停非活动窗口滚动(MouseWheelRouting=0)」关闭、第三方鼠标驱动接管与远程桌面限制，
    // 保持零抢焦点且绝不触发双倍滚动或误滚背后应用。
    tools3000::core::InputArbitrator::instance().setMouseSlot(
        tools3000::core::MouseSlotId::OverlayWheel,
        [this](int, WPARAM wParam, const MSLLHOOKSTRUCT& data) -> bool {
            if (wParam != WM_MOUSEWHEEL && wParam != WM_MOUSEHWHEEL) {
                return false;
            }
            const bool visible = m_visible.load(std::memory_order_acquire);
            if (!visible) {
                return false;
            }
            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            if (!hwnd || !IsWindow(hwnd)) {
                return false;
            }
            const bool inSizeMove = m_inSizeMove.load(std::memory_order_acquire);
            const bool inNativeDrag = m_inNativeDrag.load(std::memory_order_acquire);
            if (inSizeMove || inNativeDrag) {
                return false;
            }

            // O(1) 快速边界剪枝：光标不在剪贴板窗口范围内时立即零开销放行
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
    tools3000::core::InputArbitrator::instance().clearMouseSlot(
        tools3000::core::MouseSlotId::OverlayWheel);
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
    if (m_runtimeInitialized && m_api.setNoActivate) {
        m_api.setNoActivate(1);
    }

    (void)tools3000::core::KeyboardHook::instance().install();
    tools3000::core::InputArbitrator::instance().setKeyboardSlot(
        tools3000::core::KeyboardSlotId::OverlayNav,
        [this](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey mods) -> bool {
            const DWORD vk = data.vkCode;
            if (!m_visible.load(std::memory_order_acquire)) {
                return false;
            }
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
                if (fgMatchesSelf) {
                    return false;
                }
                // Issue #317: m_focusActivated 残留为 true 但真实前台已不在本窗（如前景锁拒绝、
                // 拖放结束或非关窗粘贴归焦），立即自愈回无焦点态并按无焦点路径继续路由导航与回车键
                m_focusActivated.store(false, std::memory_order_release);
                selfHealedFocusDrift = true;
            } else if (fgMatchesSelf) {
                // 窗口实际已位于前台获焦时交由窗口原生 WM_KEYDOWN + Slint + WM_CLIP_ENTER_FALLBACK 链路处理，绝不双触发
                return false;
            }

            // Issue #560: 纯键盘钩子礼貌退让门闩 —— 已退让态 100% 放行所有按键给外部前台窗口
            const bool armedNow = m_keyboardNavArmed.load(std::memory_order_acquire);
            if (!armedNow) return false;

            const UINT rawMods = static_cast<UINT>(mods);
            const bool ctrl = (rawMods & MOD_CONTROL) != 0, alt = (rawMods & MOD_ALT) != 0;
            const bool shift = (rawMods & MOD_SHIFT) != 0, winDown = (rawMods & MOD_WIN) != 0;
            const uint64_t undoDeadline = m_undoToastDeadlineTick.load(std::memory_order_acquire);
            const auto decision = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
                vk, ctrl, alt, shift, winDown, m_pinned, (undoDeadline > 0 && GetTickCount64() < undoDeadline), armedNow);
            if (!decision.nextArmed) m_keyboardNavArmed.store(false, std::memory_order_release);
            if (!decision.consume) return false;
            const ClipboardPopupPolicy::OverlayNavCommand& cmd = decision.command;
            if (cmd.suppressAltMenu) {
                // 关键修复：无焦点态 Alt+1..9 速贴消费数字键的同时中和 Alt 菜单激活，
                // 彻底防止松开 Alt 时激活底层目标应用菜单栏并吞掉后续自动 Ctrl+V！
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
            const std::string dumped = payload.dump();
            tools3000::core::MainThreadDispatcher::instance().postDeferred(
                [this, gen, dumped, needInteractiveFocus, isEscapeKey, selfHealedFocusDrift]() {
                    if (gen != m_generation.load() || !m_visible.load(std::memory_order_acquire)) {
                        return;
                    }
                    if (needInteractiveFocus) {
                        requestInteractiveFocus();
                    } else if (selfHealedFocusDrift && !isForegroundActive() &&
                               m_runtimeInitialized && m_api.setNoActivate) {
                        m_api.setNoActivate(1);
                    }
                    if (m_runtimeInitialized && m_api.dispatchNavKey) {
                        m_api.dispatchNavKey(dumped.c_str());
                    } else if (isEscapeKey) {
                        hide();
                    }
                });
            return true;
        });

    if (m_outsideClickSubId == 0) {
        m_outsideClickSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::MouseActivityEvent>(
            [this](const tools3000::core::MouseActivityEvent& e) {
                const bool isMouseDown = (e.button >= 0);  // 仅响应鼠标按键按下，忽略移动
                const bool visible = m_visible.load(std::memory_order_acquire);
                if (!visible || !isMouseDown) return;

                const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
                if (!hwnd || !IsWindow(hwnd)) return;

                RECT rc{};
                const POINT pt{e.x, e.y};
                const bool pointInside = (GetWindowRect(hwnd, &rc) != FALSE) && (PtInRect(&rc, pt) != FALSE);
                // Issue #560: 窗内按下重新武装；窗外按下立即礼貌退让（不影响失焦隐藏逻辑）
                const auto navTransition = ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
                    visible, isMouseDown, pointInside,
                    m_inNativeDrag.load(std::memory_order_acquire), m_inSizeMove.load(std::memory_order_acquire));
                if (navTransition != ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep) {
                    m_keyboardNavArmed.store(navTransition == ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Arm, std::memory_order_release);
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
    tools3000::core::InputArbitrator::instance().clearKeyboardSlot(
        tools3000::core::KeyboardSlotId::OverlayNav);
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

    // 第 1 阶段（15~45s）：仅清除占大头的 4K 预览大图与详情文本，100% 保留轻量列表缩略图
    if (policy.previewTrimIdleMs > 0) {
        m_previewTrimTimer = CreateThreadpoolTimer(&SlintClipboardWindow::previewTrimTimerCallback, this, nullptr);
        if (m_previewTrimTimer) {
            FILETIME ft{};
            const int64_t due = -static_cast<int64_t>(policy.previewTrimIdleMs) * 10'000LL;
            ft.dwLowDateTime = static_cast<DWORD>(due & 0xFFFFFFFFULL);
            ft.dwHighDateTime = static_cast<DWORD>((due >> 32) & 0xFFFFFFFFULL);
            SetThreadpoolTimer(m_previewTrimTimer, &ft, 0, 1000);
        }
    }

    // 第 2 阶段（3~30min）：按 HDD/RAM 分级收缩列表缩略图至热点配额并紧缩堆
    if (policy.thumbTrimIdleMs > 0) {
        m_thumbTrimTimer = CreateThreadpoolTimer(&SlintClipboardWindow::thumbTrimTimerCallback, this, nullptr);
        if (m_thumbTrimTimer) {
            FILETIME ft{};
            const int64_t due = -static_cast<int64_t>(policy.thumbTrimIdleMs) * 10'000LL;
            ft.dwLowDateTime = static_cast<DWORD>(due & 0xFFFFFFFFULL);
            ft.dwHighDateTime = static_cast<DWORD>((due >> 32) & 0xFFFFFFFFULL);
            SetThreadpoolTimer(m_thumbTrimTimer, &ft, 0, 5000);
        }
    }

    // 第 3 阶段（仅 SSD 长闲置启用；HDD 下 windowPurgeIdleMs == 0 严禁主动销毁轻热窗防硬缺页，由内核低内存通知兜底）
    if (policy.windowPurgeIdleMs > 0) {
        m_purgeTimer = CreateThreadpoolTimer(&SlintClipboardWindow::idlePurgeTimerCallback, this, nullptr);
        if (m_purgeTimer) {
            FILETIME ft{};
            const int64_t due = -static_cast<int64_t>(policy.windowPurgeIdleMs) * 10'000LL;
            ft.dwLowDateTime = static_cast<DWORD>(due & 0xFFFFFFFFULL);
            ft.dwHighDateTime = static_cast<DWORD>((due >> 32) & 0xFFFFFFFFULL);
            SetThreadpoolTimer(m_purgeTimer, &ft, 0, 5000);
        }
    }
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
            if (self->m_runtimeInitialized && self->m_api.setTopmost) {
                self->m_api.setTopmost(0);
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
                if (m_api.trimCachesTiered) {
                    m_api.trimCachesTiered(1, -1);  // 只释放 4K 大预览图，保留缩略图
                }
                break;

            case IdleCleanupStage::TrimThumbs:
                if (m_api.trimCachesTiered) {
                    m_api.trimCachesTiered(1, static_cast<int32_t>(policy.keepHotThumbsOnTrim));
                } else if (m_api.trimCaches) {
                    m_api.trimCaches();
                }
                tools3000::core::WinUtils::compactProcessHeaps();
                break;

            case IdleCleanupStage::PurgeWindow:
            case IdleCleanupStage::LowMemory: {
                // 若窗口壳已被清理或尚未创建（m_hwnd == nullptr），直接短路返回，
                // 避免系统持续低内存事件期间反复执行无意义的 purgeWindow + 锁堆紧缩 + 工作集清空。
                if (m_hwnd.load(std::memory_order_acquire) == nullptr) {
                    break;
                }
                if (m_api.trimCachesTiered) {
                    m_api.trimCachesTiered(1, 0);
                } else if (m_api.trimCaches) {
                    m_api.trimCaches();
                }
                if (m_api.purgeWindow) m_api.purgeWindow();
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
    // 若正在后台异步冷加载等待弹出，用户再次按热键视作取消弹出，绝不延迟乱弹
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
        // 每次呼出同步刷新为实时前台判定结果（有效则锁定新目标含编辑态桌面，无效则清空陈旧僵尸句柄防误串后台窗）
        m_previousForegroundHwnd = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(fg, selfHwnd);
    }

    if (!m_runtimeInitialized || !m_api.isLoaded()) {
        if (tools3000::core::MainThreadDispatcher::instance().isInitialized()) {
            // 主线程 0ms 阻塞：登记待弹意向并启动/复用单飞后台异步加载，就绪瞬间自动弹出
            m_pendingShowAfterLoad.store(true, std::memory_order_release);
            beginAsyncRuntimeLoad(false);
            return;
        }
        // 无消息循环的同步单测兜底路径
        if (!ensureRuntimeLoadedSync()) {
            notifyClipboardRuntimeMissingToast();
            return;
        }
    }

    m_pendingShowAfterLoad.store(false, std::memory_order_release);
    completeShowOnMainThread();
}

void SlintClipboardWindow::completeShowOnMainThread() {
    if (!m_runtimeInitialized || !m_api.isLoaded()) {
        return;
    }

    cancelIdleTimers();
    cancelPasteTopmostTimer();
    m_showTimeTick = GetTickCount64();
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_trashMode = false; m_lastTrashQuery.clear(); m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    m_keyboardNavArmed.store(true, std::memory_order_release);
    m_visible.store(true, std::memory_order_release);
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_clp");

    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    float uiScale = 1.0f;
    const auto resolved = resolveLiveClipboardPlacement(cfg, uiScale);
    const float splitRatio = static_cast<float>(tools3000::core::ConfigManager::instance().get<double>("/clipboard/splitRatio", 0.56));
    const bool fixedMode = (cfg.windowPositionMode == "fixed"), lockBounds = fixedMode && cfg.lockWindowBounds;
    const bool autoFocusSearch = cfg.autoFocusSearchOnShow, preserveFocus = !autoFocusSearch;
    const uint64_t showEpoch = m_showEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    tools3000::clipboard::ClipboardManager::instance().notifyPopupVisibilityHint(true, showEpoch);
    json showPayload = {
        {"rect", {{"left", resolved.rect.left}, {"top", resolved.rect.top}, {"right", resolved.rect.right}, {"bottom", resolved.rect.bottom}}},
        {"dpi", resolved.targetDpi}, {"preserveFocus", preserveFocus}, {"autoFocusSearch", autoFocusSearch},
        {"pinned", m_pinned}, {"maximized", m_maximized}, {"positionMode", cfg.windowPositionMode},
        {"fixedLocked", fixedMode}, {"lockBounds", lockBounds}, {"sizeLocked", cfg.lockWindowBounds},
        {"splitRatio", splitRatio}, {"showEpoch", showEpoch}, {"uiScale", uiScale},
    };
    // 首帧前同步推入外观/配置/分组/队列与首屏 48 条数据（<0.15ms），全量 5000 条与应用图标后台低优补齐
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

    const std::string dumped = showPayload.dump();
    int32_t shown = m_api.show(dumped.c_str());
    if (shown == 0) {
        // 故障自愈防线 (#119)：若 Slint UI 线程曾因极端异常退出，自动无感卸载并重建运行时重试一次，杜绝永久变砖
        LOG_WARN("SlintClipboardWindow: show failed on current runtime; attempting one-shot self-heal reload");
        destroy();
        if (ensureRuntimeLoadedSync() && m_api.isLoaded()) {
            m_visible.store(true, std::memory_order_release);
            m_focusActivated.store(false, std::memory_order_release);
            m_showTimeTick = GetTickCount64();
            pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, excludePinned, 0);
            m_dirtyWhileHidden.store(false, std::memory_order_release);
            shown = m_api.show(dumped.c_str());
        }
    }
    if (shown == 0) {
        LOG_ERROR("SlintClipboardWindow: show failed even after self-heal reload");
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

    enterFocusPreservingMode(); installOverlayWheelInterceptor(); installForegroundTracker();
    if (tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
        if (m_api.setTopmost) m_api.setTopmost(1);
        if (HWND selfHwnd = m_hwnd.load(std::memory_order_acquire); selfHwnd && IsWindow(selfHwnd))
            SetWindowPos(selfHwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    if (autoFocusSearch) {
        requestInteractiveFocus();
        if (m_runtimeInitialized && m_api.focusSearch) {
            m_api.focusSearch();
        }
    }
    LOG_INFO(
        "SlintClipboardWindow: show initiated (pinned={}, maximized={}, mode={}, targetRect=({},{},{}x{}), dpi={}, monitor={}, fallback={})",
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
    m_trashMode = false; m_lastTrashQuery.clear(); m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    m_lastPasteKeepOpenTick.store(0, std::memory_order_release);
    m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
    ClipboardHoverPreviewWindow::instance().hide();
    leaveFocusPreservingMode();
    uninstallOverlayWheelInterceptor();
    uninstallForegroundTracker();

    if (m_runtimeInitialized && m_api.hide) {
        m_api.hide();
        scheduleIdleTimers();
    }
    if (wasVisible) {
        LOG_INFO("SlintClipboardWindow: hidden (pinned={})", m_pinned);
        if (tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
            if (!m_pinned && m_api.setTopmost) m_api.setTopmost(0);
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
    leaveFocusPreservingMode();
    uninstallOverlayWheelInterceptor();
    uninstallForegroundTracker();
    joinAsyncLoadThread();
    m_sidecarProbeThread.requestStop(); m_sidecarProbeThread.join();
    m_visible.store(false, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    m_keyboardNavArmed.store(false, std::memory_order_release);
    m_activeSelectedImageId.store(0, std::memory_order_release);
    m_inNativeDrag.store(false, std::memory_order_release);
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_trashMode = false; m_lastTrashQuery.clear(); m_undoToastDeadlineTick.store(0, std::memory_order_release);
    m_inSizeMove.store(false, std::memory_order_release);
    ClipboardHoverPreviewWindow::instance().destroy();
    PinWindowDropRelocator::instance().shutdown();

    const HWND prev = m_hwnd.exchange(nullptr, std::memory_order_acq_rel);
    if (prev && tools3000::clipboard::ClipboardManager::activeClipboardPopupHwnd() == prev) {
        tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(nullptr);
    }

    if (m_runtimeInitialized && m_api.setNativeDragHandler) {
        m_api.setNativeDragHandler(nullptr, nullptr);
    }
    if (m_runtimeInitialized && m_api.setPinDragHandler) {
        m_api.setPinDragHandler(nullptr, nullptr);
    }
    if (m_runtimeInitialized && m_api.shutdown) {
        m_api.shutdown();
    }
    m_runtimeInitialized = false;
    m_loadState.store(RuntimeLoadState::Unloaded, std::memory_order_release);
    m_api.unload();
    {
        std::lock_guard<std::mutex> lock(m_sentAppsMutex);
        m_sentAppKeys.clear();
    }
}

void SlintClipboardWindow::setPinned(bool pinned) {
    m_pinned = pinned;
    if (!m_pinned) {
        m_dragSessionHold = false;
        m_pasteTopmostHold = false;
        cancelPasteTopmostTimer();
    }
    if (m_runtimeInitialized && m_api.setTopmost) {
        m_api.setTopmost(m_pinned || !m_focusActivated.load(std::memory_order_acquire) ? 1 : 0);
    }
    pushWindowStateNow();
}

void SlintClipboardWindow::toggleMaximize() {
    m_maximized = !m_maximized;
    pushWindowStateNow();
}

void SlintClipboardWindow::requestInteractiveFocus() {
    if (!m_visible.load(std::memory_order_acquire)) return;
    // 保留 overlayNavInterceptor 与 m_outsideClickSubId 直至 hide()/destroy()：
    // 窗口真实处于前台时钩子 O(1) 放行零干扰；若焦点因前景锁拒绝或拖放发生漂移，钩子可即时自愈兜底不丢回车。
    m_focusActivated.store(true, std::memory_order_release);
    m_keyboardNavArmed.store(true, std::memory_order_release);
    // 直接同步摘除 WS_EX_NOACTIVATE 并通知 Slint 侧状态同步，消除跨线程异步竞态（特别是 Ctrl+F 路径）
    const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
    if (hwnd && IsWindow(hwnd)) {
        const LONG_PTR ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if ((ex & WS_EX_NOACTIVATE) != 0) {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & ~static_cast<LONG_PTR>(WS_EX_NOACTIVATE));
        }
    }
    if (m_runtimeInitialized && m_api.setNoActivate) {
        m_api.setNoActivate(0);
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
        // Win32 规范：不含 WS_EX_TOOLWINDOW 的顶层窗 rcNormalPosition 为工作区坐标，需换算回屏幕坐标；
        // 含 WS_EX_TOOLWINDOW（本窗默认态）本身即为屏幕坐标。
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
        // 保留用户的 lockWindowBounds 偏好（与 ClipboardWindow::toggleFixedPlacement 一致）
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
    if (!isVisible() || !m_api.applyBounds) {
        pushWindowStateNow();
        return;
    }
    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    float uiScale = 1.0f;
    const auto resolved = resolveLiveClipboardPlacement(cfg, uiScale);
    m_maximized = false;
    m_api.applyBounds(resolved.rect.left, resolved.rect.top, resolved.rect.right, resolved.rect.bottom, 0);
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
    if (!m_pinned && m_runtimeInitialized && m_api.setTopmost) {
        m_pasteTopmostHold = true;
        m_api.setTopmost(1);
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
    // 隐藏态零唤醒铁律：绝不唤醒 Slint UI 线程，仅置脏位待下次 show() 毫秒直刷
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
    if (!m_runtimeInitialized || !m_api.getDiagnosticsJson || !m_api.freeString) {
        return "{}";
    }
    char* raw = m_api.getDiagnosticsJson();
    if (!raw) return "{}";
    std::string out(raw);
    m_api.freeString(raw);
    return out;
}

int32_t SlintClipboardWindow::onNativeDragExecTrampoline(
    void* userData,
    uint64_t itemId,
    intptr_t sourceHwndRaw,
    intptr_t* outTargetRootHwnd) {
    if (outTargetRootHwnd) *outTargetRootHwnd = 0;
    auto* self = static_cast<SlintClipboardWindow*>(userData);
    if (!self || itemId == 0) {
        return static_cast<int32_t>(tools3000::clipboard::NativeDragStatus::FailedOrSkipped);
    }
    if (self->m_inNativeDrag.exchange(true, std::memory_order_acq_rel)) {
        return static_cast<int32_t>(tools3000::clipboard::NativeDragStatus::FailedOrSkipped);
    }
    self->m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
    ClipboardHoverPreviewWindow::instance().setSuppressed(true);
    const HWND sourceHwnd = sourceHwndRaw != 0
        ? reinterpret_cast<HWND>(sourceHwndRaw)
        : self->m_hwnd.load(std::memory_order_acquire);

    struct DragFlagGuard {
        SlintClipboardWindow* owner;
        ~DragFlagGuard() {
            owner->m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
            owner->m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
            ClipboardHoverPreviewWindow::instance().cancelAndHideAsync();
            ClipboardHoverPreviewWindow::instance().setSuppressed(false);
            owner->m_inNativeDrag.store(false, std::memory_order_release);
        }
    } guard{self};

    // 关键架构保障：在拥有 Slint HWND 且刚刚接收 WM_LBUTTONDOWN 的同一线程 (Tools3000-ClipSlint)
    // 同步执行混合双引擎 DoDragDrop，彻底根绝跨线程 SetCapture 死锁且 0ms 阻塞 C++ 主线程！
    const uint64_t dragStartTick = GetTickCount64();
    const auto outcome = tools3000::clipboard::startNativeDragForItem(itemId, sourceHwnd);
    const uint64_t dragElapsedMs = GetTickCount64() - dragStartTick;
    LOG_INFO("SlintClipboardWindow: same-thread native drag finished (item={}, status={}, elapsedMs={})",
             itemId,
             static_cast<int>(outcome.status),
             dragElapsedMs);
    if (outTargetRootHwnd) {
        *outTargetRootHwnd = reinterpret_cast<intptr_t>(outcome.targetRootHwnd);
    }

    const uint64_t gen = self->m_generation.load();
    const bool delivered = outcome.delivered();
    const HWND targetRoot = outcome.targetRootHwnd;
    tools3000::core::MainThreadDispatcher::instance().post([self, gen, delivered, targetRoot, sourceHwnd]() {
        if (gen != self->m_generation.load()) return;
        self->m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
        self->m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().hide();
        if (!delivered) {
            if (self->m_visible.load(std::memory_order_acquire) && !self->isForegroundActive()) {
                self->enterFocusPreservingMode();
            }
            return;
        }
        if (targetRoot) {
            if (HWND validTarget = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(targetRoot, sourceHwnd)) {
                self->m_previousForegroundHwnd = validTarget;
            }
        }
        const bool keepOpenAfterDrag =
            tools3000::clipboard::ClipboardManager::instance().getSettings().keepOpenAfterDrag;
        if (self->m_pinned || keepOpenAfterDrag) {
            self->m_dragSessionHold = true;
            if (!self->m_pinned && self->m_runtimeInitialized && self->m_api.setTopmost) {
                self->m_api.setTopmost(1);
            }
            if (self->m_visible.load(std::memory_order_acquire) && !self->isForegroundActive()) {
                self->enterFocusPreservingMode();
            }
        } else {
            self->hide();
        }
    });

    return static_cast<int32_t>(outcome.status);
}

int32_t SlintClipboardWindow::onPinDragExecTrampoline(
    void* userData, uint64_t itemId, intptr_t sourceHwndRaw, uint32_t triggerKindRaw,
    int32_t* outDropX, int32_t* outDropY) {
    if (outDropX) *outDropX = 0;
    if (outDropY) *outDropY = 0;
    auto* self = static_cast<SlintClipboardWindow*>(userData);
    const auto trigger = ClipboardPinDragPolicy::parseTriggerKind(triggerKindRaw);
    if (!self || itemId == 0 || trigger == PinDragTriggerKind::Unknown) {
        return static_cast<int32_t>(PinDragStatus::CancelledByEarlyRelease);
    }
    const HWND srcHwnd = sourceHwndRaw ? reinterpret_cast<HWND>(sourceHwndRaw) : self->m_hwnd.load(std::memory_order_acquire);
    const auto outcome = ClipboardPinDragSession::runGuardedModalSession(
        srcHwnd, trigger, self->m_inNativeDrag, self->m_hoverPreviewGeneration, self->m_lastNativeDragEndTick);
    if (outDropX) *outDropX = outcome.dropPoint.x;
    if (outDropY) *outDropY = outcome.dropPoint.y;
    const uint64_t gen = self->m_generation.load();
    tools3000::core::MainThreadDispatcher::instance().post([self, gen, itemId, outcome]() {
        if (gen != self->m_generation.load()) return;
        self->m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
        self->m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
        ClipboardHoverPreviewWindow::instance().hide();
        if (outcome.committed()) self->pinItemToScreenAt(itemId, false, false, &outcome.dropPoint);
        else if (self->m_visible.load(std::memory_order_acquire) && !self->isForegroundActive()) self->enterFocusPreservingMode();
    });
    return static_cast<int32_t>(outcome.status);
}

void SlintClipboardWindow::pinItemToScreenAt(uint64_t id, bool autoOcr, bool autoTranslate, const POINT* dropCenter) {
    if (id == 0 || !tools3000::core::ConfigManager::instance().get<bool>("/plugins/capture/enabled", true)) return;
    const auto s = tools3000::clipboard::ClipboardManager::instance().getSettings();
    const bool hideAfter = dropCenter
        ? ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(s.hideOnPin, s.keepOpenAfterDrag, m_pinned)
        : ClipboardPopupPolicy::shouldHideClipboardAfterPin(s.hideOnPin, m_pinned, autoOcr, autoTranslate);
    RECT clipRect{0, 0, 0, 0};
    if (!hideAfter) { if (const HWND h = m_hwnd.load(std::memory_order_acquire); h && IsWindow(h)) (void)GetWindowRect(h, &clipRect); }
    (void)ClipboardPinDragSession::dispatchClipboardPinEvent(id, autoOcr, autoTranslate, hideAfter, clipRect, dropCenter, [&]() {
        if (hideAfter) { hide(); return; }
        armPasteKeepOpenGrace();
        if (dropCenter && (m_pinned || s.keepOpenAfterDrag)) { m_dragSessionHold = true; if (!m_pinned && m_runtimeInitialized && m_api.setTopmost) m_api.setTopmost(1); }
        if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) enterFocusPreservingMode();
    });
}

void SlintClipboardWindow::onUiActionTrampoline(void* userData, const char* actionJsonUtf8) {
    auto* self = static_cast<SlintClipboardWindow*>(userData);
    if (!self || !actionJsonUtf8 || !*actionJsonUtf8) return;
    std::string payload(actionJsonUtf8);
    const uint64_t gen = self->m_generation.load();
    const uint64_t hoverGen = self->m_hoverPreviewGeneration.load(std::memory_order_acquire);
    tools3000::core::MainThreadDispatcher::instance().post([self, gen, hoverGen, payload = std::move(payload)]() {
        if (gen != self->m_generation.load()) return;
        self->handleUiActionOnMainThread(payload, hoverGen);
    });
}

void SlintClipboardWindow::handleUiActionOnMainThread(const std::string& actionJson, uint64_t actionHoverGen) {
    json msg;
    try {
        msg = json::parse(actionJson);
    } catch (...) {
        return;
    }
    if (!msg.is_object()) return;
    const std::string action = msg.value("action", "");
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();

    if (m_visible.load(std::memory_order_acquire) &&
        ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction(action)) {
        m_keyboardNavArmed.store(true, std::memory_order_release);
    }

    if (action == "runtimeExited") {
        LOG_WARN("SlintClipboardWindow: Slint UI runtime thread exited unexpectedly; recycling runtime for next show");
        destroy();
        return;
    }
    if (action == "windowReady") {
        const auto rawHwnd = msg.value("hwnd", static_cast<intptr_t>(0));
        if (rawHwnd != 0) {
            const HWND hwnd = reinterpret_cast<HWND>(rawHwnd);
            m_hwnd.store(hwnd, std::memory_order_release);
            tools3000::clipboard::ClipboardManager::setActiveClipboardPopupHwnd(hwnd);
            if (m_visible.load(std::memory_order_acquire) && tools3000::core::HotkeyManager::instance().hasActiveCaptureTextTarget()) {
                if (m_api.setTopmost) m_api.setTopmost(1);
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
        // 严格核验真实 Win32 前台归属且已摘除 WS_EX_NOACTIVATE，杜绝 winit::show() 瞬态激活误退出无焦点态；
        // 保留 overlayNavInterceptor 与 m_outsideClickSubId 直至 hide()/destroy()，真实获焦时钩子 O(1) 放行，失步时可即时自愈。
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
            return;  // 丢弃旧显示代际的延迟失焦通知，彻底防止关窗后连按呼出被反手藏掉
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
            if (m_runtimeInitialized && m_api.setTopmost) {
                m_api.setTopmost(0);
            }
        }
        // 延迟一拍二次核验前台窗口与 showEpoch，避免 IME 候选窗、子控件切焦或旧关闭态误关刚重开的新窗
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
                bool hasMonInfo = false; double relX = 0.5, relY = 0.38; std::string dev;
                if (s.windowPositionMode == "remember_last") {
                    MONITORINFOEXW mi{}; mi.cbSize = sizeof(mi);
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
        tools3000::core::ConfigManager::instance().set("/clipboard/splitRatio", std::clamp(msg.value("ratio", 0.56), 0.34, 0.72));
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
    if (action == "setActivePreviewTarget") { const uint64_t imgId = msg.value("imageItemId", static_cast<uint64_t>(0)); setActiveSelectedImageId(imgId); probeImageSidecarAsync(imgId); return; }
    if (action == "query") {
        m_trashMode = false;
        pushQueryAsync(msg.value("query", ""), msg.value("kind", "all"), msg.value("groupId", ""),
                       msg.value("excludePinned", false), msg.value("requestSeq", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "getItem") {
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0));
        if (id > 0 && m_api.setItemDetail) {
            const std::string raw = mgr.getItemRawJson(id);
            if (!raw.empty()) m_api.setItemDetail(id, raw.c_str());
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
        const std::string normalized = tools3000::clipboard::ClipboardManager::normalizeListDensity(msg.value("density", "comfortable"));
        const std::string category = tools3000::clipboard::ClipboardManager::normalizeDensityCategory(msg.value("category", std::string{}));
        auto s = mgr.getSettings();
        bool changed = false;
        if (s.rememberDensityPerCategory && !category.empty()) {
            const auto it = s.listDensityByCategory.find(category);
            if (it == s.listDensityByCategory.end() || it->second != normalized) { s.listDensityByCategory[category] = normalized; changed = true; }
        } else if (s.listDensity != normalized) {
            s.listDensity = normalized; changed = true;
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
            const std::string cat = tools3000::clipboard::ClipboardManager::normalizeDensityCategory(msg.value("category", std::string{}));
            const std::string den = tools3000::clipboard::ClipboardManager::normalizeListDensity(msg.value("density", s.listDensity));
            if (!cat.empty()) s.listDensityByCategory[cat] = den;
        }
        (void)mgr.updateSettings(s);
        pushSettingsNow();
        return;
    }
    auto applyModeAdaptiveResize = [this](const tools3000::clipboard::ClipboardSettings& s, bool wasSingle) {
        const bool nowSingle = ClipboardPopupPolicy::isEffectiveSinglePaneMode(s.showPreviewPane, s.minimalMode);
        if (wasSingle == nowSingle || m_maximized || s.lockWindowBounds || !m_api.applyBounds) {
            return;
        }
        RECT nextRc{};
        const HWND hwndNow = m_hwnd.load(std::memory_order_acquire);
        const float uiScale = tools3000::core::WinUtils::getUserUiScaleMultiplier(hwndNow);
        const int targetDipW = ClipboardPopupPolicy::scaleDipByUiMultiplier(
            ClipboardPopupPolicy::effectiveWidthDipForMode(
                s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip),
            uiScale);
        if (ClipboardHoverPreviewWindow::computeAdaptiveModeResizeRectForHwnd(
                hwndNow, targetDipW, nextRc)) {
            m_api.applyBounds(nextRc.left, nextRc.top, nextRc.right, nextRc.bottom, 0);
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
            if (!s.lockWindowBounds) s.windowWidthDip = ClipboardPopupPolicy::effectiveWidthDipForMode(s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip);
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
            if (!s.lockWindowBounds) s.windowWidthDip = ClipboardPopupPolicy::effectiveWidthDipForMode(s.showPreviewPane, s.minimalMode, s.singlePaneWidthDip, s.splitPaneWidthDip);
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
            LOG_DEBUG("SlintClipboardWindow: hoverPreviewShow suppressed id={} visible={} inSizeMove={} inNativeDrag={} policyAllowed={} cursorOnPopup={} reqGen={} curGen={}",
                      itemId, visible, inSizeMove, inNativeDrag, policyAllowed, cursorOnPopup, actionHoverGen, curHoverGen);
            ClipboardHoverPreviewWindow::instance().hide();
            return;
        }
        LOG_DEBUG("SlintClipboardWindow: hoverPreviewShow dispatch id={} anchorYDip={:.1f}", itemId, anchorYDip);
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

        // Issue #153：当本窗持有前台权时，必须在隐藏前后显式解除 Windows 前景锁并可靠移交前台给目标窗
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
            // 不关窗自动粘贴归焦目标窗后，Rust 侧已恢复 WS_EX_NOACTIVATE，同步清除 m_focusActivated 防止后续回车失灵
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
            if (!wtext.empty()) { if (hideAfter) hide(); (void)hk.tryInsertIntoActiveCaptureTextTarget(wtext); }
            return;
        }
        const bool rustWasFocused = msg.value("wasFocused", false);
        const HWND target = resolveTargetForPaste(rustWasFocused);
        const bool recoveredFromFocusLoss = handoffForegroundAndHideForPaste(hideAfter, autoPaste, rustWasFocused, target);
        std::thread([id, plain, autoPaste, target, recoveredFromFocusLoss]() {
            if (!tools3000::clipboard::ClipboardManager::instance().activateItem(id, plain, autoPaste, target, recoveredFromFocusLoss))
                LOG_WARN("SlintClipboardWindow: activateItem failed (id={}, plain={}, autoPaste={}, target=0x{:X})", id, plain, autoPaste, reinterpret_cast<uintptr_t>(target));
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
            if (!wtext.empty()) { if (hideAfter) hide(); (void)hk.tryInsertIntoActiveCaptureTextTarget(wtext); }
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
    if (action == "movePinnedItem") { (void)mgr.movePinnedItem(msg.value("id", static_cast<uint64_t>(0)), msg.value("moveAction", 0), extractUint64Array(msg, "visiblePinnedIds")); return; }
    if (action == "reorderPinnedItem") { (void)mgr.reorderPinnedItem(msg.value("dragId", static_cast<uint64_t>(0)), msg.value("targetId", static_cast<uint64_t>(0)), msg.value("insertAfter", false)); return; }
    if (action == "deleteItem") { pushUndoToastIfTrashed(mgr.deleteItemReturningTrashedIds(msg.value("id", static_cast<uint64_t>(0)))); return; }
    if (action == "deleteItems") { pushUndoToastIfTrashed(mgr.deleteItemsReturningTrashedIds(extractUint64Array(msg, "ids"), msg.value("skipPinned", false))); return; }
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
        pushQueryAsync(m_lastQuery, m_lastKind, m_lastGroupId, m_lastExcludePinned, msg.value("requestSeq", static_cast<uint64_t>(0)));
        return;
    }
    if (action == "restoreTrashItems") {
        m_undoToastDeadlineTick.store(0, std::memory_order_release);
        LOG_INFO("SlintClipboardWindow: restored {} items from trash", mgr.restoreTrashItems(extractUint64Array(msg, "ids")));
        return;
    }
    if (action == "restoreAllTrash") {
        m_undoToastDeadlineTick.store(0, std::memory_order_release);
        LOG_INFO("SlintClipboardWindow: restored all {} items from trash", mgr.restoreAllTrash());
        return;
    }
    if (action == "purgeTrashItems") {
        LOG_INFO("SlintClipboardWindow: purged {} items from trash", mgr.purgeTrashItems(extractUint64Array(msg, "ids")));
        return;
    }
    if (action == "emptyTrash") {
        LOG_INFO("SlintClipboardWindow: emptied trash ({} purged)", mgr.emptyTrash());
        return;
    }
    if (action == "undoToastDismissed") { m_undoToastDeadlineTick.store(0, std::memory_order_release); return; }
    if (action == "updateItemText") { (void)mgr.updateItemText(msg.value("id", static_cast<uint64_t>(0)), msg.value("text", "")); return; }
    if (action == "createGroup") {
        const auto created = mgr.createGroup(msg.value("name", ""));
        if (created.is_object() && created.contains("id") && created["id"].is_string()) {
            m_lastGroupId = created["id"].get<std::string>();
            // 将新创建分组同步推回 Rust（activeGroupId 与最新分组列表），再刷新该分组下的条目
            json groupsWithActive = json::parse(mgr.listGroupsRawJson(), nullptr, false);
            if (groupsWithActive.is_object()) {
                groupsWithActive["activeGroupId"] = m_lastGroupId;
                const std::string dumped = groupsWithActive.dump(-1, ' ', false, json::error_handler_t::replace);
                if (m_api.setGroups) m_api.setGroups(dumped.c_str());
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
    if (action == "setItemsGroup") { (void)mgr.setItemsGroup(extractUint64Array(msg, "ids"), msg.value("groupId", "")); return; }
    if (action == "pinItem" || action == "pinImage") {
        pinItemToScreenAt(msg.value("id", static_cast<uint64_t>(0)), msg.value("autoOcr", false), msg.value("autoTranslate", false), nullptr);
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
        EditImageCallback editCb; { std::lock_guard<std::mutex> lock(m_sidecarCbMutex); editCb = m_editImageCallback; }
        if (!editCb) return;
        hide();
        tools3000::core::MainThreadDispatcher::instance().postDeferred([cb = std::move(editCb), p = blobPath.wstring(), srcApp]() { cb(p, srcApp, std::string{}); });
        return;
    }
    if (action == "openImageViewer") { ClipboardHoverPreviewWindow::openImageBlobWithViewerPreference(msg.value("id", static_cast<uint64_t>(0))); return; }
    if (action == "setItemNote") { (void)mgr.setItemNote(msg.value("id", static_cast<uint64_t>(0)), msg.value("note", std::string{}), /*broadcastSync=*/true); return; }
    if (action == "saveImageAs") {
        const uint64_t id = msg.value("id", static_cast<uint64_t>(0)), gen = m_generation.load();
        m_inSizeMove.store(true, std::memory_order_release);
        if (!ClipboardHoverPreviewWindow::saveImageBlobAsAsync(m_hwnd.load(std::memory_order_acquire), id, [this, gen]() { if (gen == m_generation.load()) m_inSizeMove.store(false, std::memory_order_release); })) {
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
    if (action == "startNativeDrag") {
        const uint64_t itemId = msg.value("id", static_cast<uint64_t>(0));
        const uint64_t gen = m_generation.load();
        if (itemId == 0 || m_inNativeDrag.load(std::memory_order_acquire)) return;
        tools3000::core::MainThreadDispatcher::instance().postDeferred([this, gen, itemId]() {
            const HWND hwnd = m_hwnd.load(std::memory_order_acquire);
            if (gen != m_generation.load() || !hwnd || !IsWindow(hwnd)) return;
            if (m_inNativeDrag.exchange(true, std::memory_order_acq_rel)) return;
            m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
            ClipboardHoverPreviewWindow::instance().setSuppressed(true);
            ClipboardHoverPreviewWindow::instance().hide();
            struct NativeDragGuard {
                SlintClipboardWindow* owner;
                ~NativeDragGuard() {
                    owner->m_lastNativeDragEndTick.store(GetTickCount64(), std::memory_order_release);
                    owner->m_hoverPreviewGeneration.fetch_add(1, std::memory_order_acq_rel);
                    ClipboardHoverPreviewWindow::instance().setSuppressed(false);
                    ClipboardHoverPreviewWindow::instance().hide();
                    owner->m_inNativeDrag.store(false, std::memory_order_release);
                    if (owner->m_runtimeInitialized && owner->m_api.notifyDragEnded) {
                        owner->m_api.notifyDragEnded();
                    }
                }
            } dragGuard{this};

            const auto outcome = tools3000::clipboard::startNativeDragForItem(itemId, hwnd);
            if (gen == m_generation.load()) {
                if (outcome.delivered()) {
                    if (outcome.targetRootHwnd) {
                        if (HWND validTarget = ClipboardPopupPolicy::resolveValidTargetForegroundHwnd(outcome.targetRootHwnd, hwnd)) {
                            m_previousForegroundHwnd = validTarget;
                        }
                    }
                    const bool keepOpenAfterDrag =
                        tools3000::clipboard::ClipboardManager::instance().getSettings().keepOpenAfterDrag;
                    if (m_pinned || keepOpenAfterDrag) {
                        m_dragSessionHold = true;
                        if (!m_pinned && m_api.setTopmost) {
                            m_api.setTopmost(1);
                        }
                        if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
                            enterFocusPreservingMode();
                        }
                    } else {
                        hide();
                    }
                } else if (m_visible.load(std::memory_order_acquire) && !isForegroundActive()) {
                    enterFocusPreservingMode();
                }
            }
        });
        return;
    }

    // ── 粘贴队列操作全集（含 queueStepBack & queueMoveItem）──
    if (action == "queueToggleRecord") { if (mgr.togglePasteQueueRecording() && msg.value("hideAfter", false) && !m_pinned) hide(); pushQueueStateNow(); return; }
    if (action == "queueEnqueueIds") {
        const bool append = msg.value("append", false);
        if (mgr.enqueueClipboardIds(extractUint64Array(msg, "ids"), append) > 0 && msg.value("hideAfter", !append && !m_pinned) && !m_pinned) hide();
        pushQueueStateNow(); return;
    }
    if (action == "queueEnqueueSplitLines") {
        const bool append = msg.value("append", false);
        if (mgr.enqueueSplitLines(msg.value("text", ""), append) > 0 && msg.value("hideAfter", !append && !m_pinned) && !m_pinned) hide();
        pushQueueStateNow(); return;
    }
    if (action == "queuePasteNext" || action == "queueAutoFillTab") {
        const bool hideAfter = msg.value("hideAfter", !m_pinned), rustWasFocused = msg.value("wasFocused", false);
        const HWND target = resolveTargetForPaste(rustWasFocused);
        (void)handoffForegroundAndHideForPaste(hideAfter && isVisible(), true, rustWasFocused, target);
        if (action == "queuePasteNext") (void)mgr.pasteNextFromQueue(target, false, false); else (void)mgr.startPasteQueueAutoFillTab(target);
        pushQueueStateNow(); return;
    }
    if (action == "queueStopAutoFill") { mgr.stopPasteQueueAutoFill(); pushQueueStateNow(); return; }
    if (action == "queueStepBack") { (void)mgr.stepBackInQueue(); pushQueueStateNow(); return; }
    if (action == "queueSkipNext") { (void)mgr.skipNextInQueue(); pushQueueStateNow(); return; }
    if (action == "queueJumpTo") { (void)mgr.jumpToInQueue(msg.value("index", static_cast<size_t>(0))); pushQueueStateNow(); return; }
    if (action == "queueRemoveItem") { (void)mgr.removeFromQueue(msg.value("queueItemId", static_cast<uint64_t>(0))); pushQueueStateNow(); return; }
    if (action == "queueMoveItem") { (void)mgr.moveItemInQueue(msg.value("fromIndex", static_cast<size_t>(0)), msg.value("toIndex", static_cast<size_t>(0))); pushQueueStateNow(); return; }
    if (action == "queueSetLoopMode") { mgr.setPasteQueueLoopMode(msg.value("loopMode", false)); pushQueueStateNow(); return; }
    if (action == "queueClear") { mgr.clearPasteQueue(); pushQueueStateNow(); return; }
}

void SlintClipboardWindow::probeImageSidecarAsync(uint64_t itemId) {
    const uint64_t epoch = m_sidecarProbeEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    if (itemId == 0 || !m_runtimeInitialized || !m_api.setItemDetail) return;
    HasImageSidecarCallback probeCb;
    { std::lock_guard<std::mutex> lock(m_sidecarCbMutex); probeCb = m_hasImageSidecarCallback; }
    if (!probeCb) return;
    const auto blobPath = tools3000::clipboard::ClipboardManager::instance().resolveImageBlobPath(itemId);
    if (blobPath.empty()) return;
    const uint64_t gen = m_generation.load(std::memory_order_acquire);
    m_sidecarProbeThread.startChained([this, gen, epoch, itemId, blobPath, cb = std::move(probeCb)](std::stop_token st) {
        if (st.stop_requested() || gen != m_generation.load(std::memory_order_acquire) || epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire)) return;
        const bool hasSidecar = cb(blobPath);
        if (st.stop_requested() || gen != m_generation.load(std::memory_order_acquire) || epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire)) return;
        tools3000::core::MainThreadDispatcher::instance().post([this, gen, epoch, itemId, hasSidecar]() {
            if (gen != m_generation.load(std::memory_order_acquire) || epoch != m_sidecarProbeEpoch.load(std::memory_order_acquire) || !m_runtimeInitialized || !m_api.setItemDetail) return;
            const std::string payload = json{{"id", itemId}, {"kind", "image"}, {"hasSidecar", hasSidecar}}.dump(-1, ' ', false, json::error_handler_t::replace);
            m_api.setItemDetail(itemId, payload.c_str());
        });
    }, /*requestStopPrevious=*/true);
}

}  // namespace tools3000::ui
