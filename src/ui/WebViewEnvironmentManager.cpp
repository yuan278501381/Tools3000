#include "ui/WebViewEnvironmentManager.h"

#include "core/events/MainThreadDispatcher.h"
#include "core/i18n/UiI18n.h"
#include "core/logger/Logger.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtils.h"

#include <wrl.h>
#include <WebView2EnvironmentOptions.h>
#include <algorithm>
#include <atomic>
#include <thread>
#include <vector>

using namespace Microsoft::WRL;

namespace tools3000::ui {

namespace {

constexpr const wchar_t* kWebView2EvergreenDownloadUrl =
    L"https://go.microsoft.com/fwlink/p/?LinkId=2124703";

bool isWebView2RuntimeInstalled() noexcept {
    LPWSTR versionInfo = nullptr;
    const HRESULT hr = GetAvailableCoreWebView2BrowserVersionString(nullptr, &versionInfo);
    if (versionInfo) {
        CoTaskMemFree(versionInfo);
    }
    return SUCCEEDED(hr);
}

bool isAutomatedHeadlessProcess() noexcept {
    const wchar_t* cmdLine = GetCommandLineW();
    if (!cmdLine) return false;
    return wcsstr(cmdLine, L"--lifecycle-test-instance") != nullptr ||
           wcsstr(cmdLine, L"--headless") != nullptr;
}

void promptInstallWebView2RuntimeOnce() {
    if (isAutomatedHeadlessProcess()) return;
    static std::atomic<bool> s_prompted{false};
    if (s_prompted.exchange(true, std::memory_order_acq_rel)) return;

    std::thread([]() {
        const std::wstring title = tools3000::core::UiI18n::trW(
            L"缺少 Microsoft Edge WebView2 运行时",
            L"Microsoft Edge WebView2 Runtime Required");
        const std::wstring body = tools3000::core::UiI18n::trW(
            L"当前 Windows 系统未安装 Microsoft Edge WebView2 运行时，因此设置、搜索与剪贴板界面暂时无法显示。\n\n点击“是”立即打开微软官方页面下载安装，完成后重启 Tools3000 即可正常使用。",
            L"Microsoft Edge WebView2 Runtime is not installed on this Windows system, so Settings, Search, and Clipboard UI cannot be displayed yet.\n\nClick Yes to open the official Microsoft download page, then restart Tools3000 after installation.");
        const int choice = MessageBoxW(
            nullptr, body.c_str(), title.c_str(), MB_YESNO | MB_ICONINFORMATION | MB_TOPMOST);
        if (choice == IDYES) {
            tools3000::core::WinUtils::openUrl(kWebView2EvergreenDownloadUrl);
        }
    }).detach();
}

}  // namespace

WebViewEnvironmentManager& WebViewEnvironmentManager::instance() {
    static WebViewEnvironmentManager s_instance;
    return s_instance;
}

bool WebViewEnvironmentManager::isRuntimeInstalled() noexcept {
    return isWebView2RuntimeInstalled();
}

void WebViewEnvironmentManager::applyReducedGpuFlagIfNeeded(ICoreWebView2* webView) noexcept {
    if (!webView) return;
    if (!tools3000::core::currentWebViewReducedGpuEffects()) return;
    webView->AddScriptToExecuteOnDocumentCreated(
        L"try{document.documentElement.dataset.reducedGpu='1';}catch(_){}", nullptr);
}

WebViewEnvironmentManager::SurfaceLease WebViewEnvironmentManager::acquireSurfaceLease() noexcept {
    m_activeSurfaceCount.fetch_add(1, std::memory_order_acq_rel);
    m_zeroSurfaceSinceTick.store(0, std::memory_order_release);
    return SurfaceLease([]() noexcept {
        WebViewEnvironmentManager::instance().releaseSurfaceLeaseRef();
    });
}

void WebViewEnvironmentManager::releaseSurfaceLeaseRef() noexcept {
    uint32_t cur = m_activeSurfaceCount.load(std::memory_order_acquire);
    while (cur > 0 && !m_activeSurfaceCount.compare_exchange_weak(
                          cur, cur - 1, std::memory_order_acq_rel, std::memory_order_acquire)) {
    }
    if (cur == 1) {
        m_zeroSurfaceSinceTick.store(GetTickCount64(), std::memory_order_release);
    }
}

uint32_t WebViewEnvironmentManager::activeSurfaceCount() const noexcept {
    return m_activeSurfaceCount.load(std::memory_order_acquire);
}

bool WebViewEnvironmentManager::hasLiveEnvironment() const noexcept {
    std::lock_guard lock(m_mutex);
    return m_state == State::Ready && m_environment != nullptr;
}

uint64_t WebViewEnvironmentManager::currentGeneration() const noexcept {
    std::lock_guard lock(m_mutex);
    return m_generation;
}

uint64_t WebViewEnvironmentManager::registerEnvironmentLostListener(EnvironmentLostCallback callback) {
    if (!callback) return 0;
    std::lock_guard lock(m_mutex);
    const uint64_t id = m_nextListenerId++;
    m_envLostListeners.emplace_back(id, std::move(callback));
    return id;
}

void WebViewEnvironmentManager::unregisterEnvironmentLostListener(uint64_t listenerId) {
    if (listenerId == 0) return;
    std::lock_guard lock(m_mutex);
    m_envLostListeners.erase(
        std::remove_if(m_envLostListeners.begin(), m_envLostListeners.end(),
                       [listenerId](const auto& entry) { return entry.first == listenerId; }),
        m_envLostListeners.end());
}

void WebViewEnvironmentManager::detachBrowserExitedHandler(
    ICoreWebView2Environment* env,
    EventRegistrationToken token,
    bool hasToken) noexcept {
    if (!env || !hasToken) return;
    ComPtr<ICoreWebView2Environment5> env5;
    if (SUCCEEDED(env->QueryInterface(IID_PPV_ARGS(&env5))) && env5) {
        (void)env5->remove_BrowserProcessExited(token);
    }
}

bool WebViewEnvironmentManager::invalidateEnvironment(uint64_t expectedGeneration, const char* reason) {
    ComPtr<ICoreWebView2Environment> envToRelease;
    EventRegistrationToken token{};
    bool hasToken = false;
    std::vector<ReadyCallback> pendingCallbacks;
    std::vector<EnvironmentLostCallback> listeners;
    uint64_t lostGeneration = 0;

    {
        std::lock_guard lock(m_mutex);
        if (expectedGeneration != 0 && expectedGeneration != m_generation) {
            return false;
        }
        const bool hasActiveState =
            (m_state != State::Idle) || (m_environment != nullptr) || !m_callbacks.empty();
        if (!hasActiveState && expectedGeneration == 0) {
            // 即使共享环境尚未就绪或已归零，仍允许在显式失效时推进代际并通知监听器清理残留僵尸对象，
            // 但当没有任何监听者且环境为空时直接幂等返回 false 避免日志刷屏。
            if (m_envLostListeners.empty()) {
                return false;
            }
        }
        lostGeneration = m_generation;
        ++m_generation;
        m_state = State::Idle;
        m_initializing.store(false, std::memory_order_release);
        envToRelease = std::move(m_environment);
        token = m_browserExitedToken;
        hasToken = m_hasBrowserExitedToken;
        m_browserExitedToken = {};
        m_hasBrowserExitedToken = false;
        m_profileSlotLease.release();
        m_zeroSurfaceSinceTick.store(0, std::memory_order_release);
        pendingCallbacks.swap(m_callbacks);
        listeners.reserve(m_envLostListeners.size());
        for (const auto& entry : m_envLostListeners) {
            if (entry.second) {
                listeners.push_back(entry.second);
            }
        }
    }

    detachBrowserExitedHandler(envToRelease.Get(), token, hasToken);
    envToRelease.Reset();

    LOG_WARN("WebViewEnvironmentManager: invalidated shared environment (gen={}, reason={}, pendingCallbacks={}, listeners={})",
             lostGeneration, reason ? reason : "unknown", pendingCallbacks.size(), listeners.size());

    const HRESULT invalidHr = HRESULT_FROM_WIN32(ERROR_INVALID_STATE);
    for (auto& cb : pendingCallbacks) {
        try {
            cb(invalidHr, nullptr);
        } catch (...) {
        }
    }

    if (!listeners.empty()) {
        auto notifyAll = [listeners = std::move(listeners), lostGeneration]() {
            for (const auto& listener : listeners) {
                try {
                    listener(lostGeneration);
                } catch (const std::exception& e) {
                    LOG_ERROR("WebViewEnvironmentManager: environment-lost listener exception: {}", e.what());
                } catch (...) {
                    LOG_ERROR("WebViewEnvironmentManager: environment-lost listener unknown exception");
                }
            }
        };
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized() && !dispatcher.isOwnerThread()) {
            dispatcher.post(std::move(notifyAll));
        } else {
            notifyAll();
        }
    }
    return true;
}

bool WebViewEnvironmentManager::releaseEnvironmentIfIdle(uint64_t graceMs) {
    if (m_activeSurfaceCount.load(std::memory_order_acquire) != 0) {
        return false;
    }
    const uint64_t zeroSince = m_zeroSurfaceSinceTick.load(std::memory_order_acquire);
    if (zeroSince == 0) {
        return false;
    }
    const uint64_t now = GetTickCount64();
    if (now < zeroSince || (now - zeroSince) < graceMs) {
        return false;
    }

    ComPtr<ICoreWebView2Environment> envToRelease;
    EventRegistrationToken token{};
    bool hasToken = false;
    {
        std::lock_guard lock(m_mutex);
        if (m_activeSurfaceCount.load(std::memory_order_acquire) != 0 ||
            m_state != State::Ready ||
            !m_environment ||
            !m_callbacks.empty()) {
            return false;
        }
        ++m_generation;
        m_state = State::Idle;
        m_initializing.store(false, std::memory_order_release);
        envToRelease = std::move(m_environment);
        token = m_browserExitedToken;
        hasToken = m_hasBrowserExitedToken;
        m_browserExitedToken = {};
        m_hasBrowserExitedToken = false;
        m_profileSlotLease.release();
        m_zeroSurfaceSinceTick.store(0, std::memory_order_release);
    }
    detachBrowserExitedHandler(envToRelease.Get(), token, hasToken);
    envToRelease.Reset();
    LOG_INFO("WebViewEnvironmentManager: released idle shared WebView2 environment (0 active surfaces)");
    tools3000::core::WinUtils::scheduleQuietIdleTrim(2500);
    return true;
}

const wchar_t* WebViewEnvironmentManager::evergreenDownloadUrl() noexcept {
    return kWebView2EvergreenDownloadUrl;
}

void WebViewEnvironmentManager::acquire(ReadyCallback callback) {
    if (!callback) return;

    ComPtr<ICoreWebView2Environment> readyEnvironment;
    bool shouldInitialize = false;
    uint64_t generation = 0;

    {
        std::lock_guard lock(m_mutex);
        if (m_state == State::Ready && m_environment) {
            readyEnvironment = m_environment;
        } else {
            m_callbacks.push_back(std::move(callback));
            if (m_state == State::Idle) {
                m_state = State::Initializing;
                m_initializing.store(true, std::memory_order_release);
                shouldInitialize = true;
                generation = ++m_generation;
            }
        }
    }

    if (readyEnvironment) {
        try {
            callback(S_OK, readyEnvironment.Get());
        } catch (const std::exception& e) {
            LOG_ERROR("WebView2 环境获取回调异常: {}", e.what());
        } catch (...) {
            LOG_ERROR("WebView2 环境获取回调未知异常");
        }
        return;
    }
    if (!shouldInitialize) return;

    std::wstring userDataPath;
    int acquiredSlot = -1;
    {
        auto lease = tools3000::core::SessionIsolation::acquireWebViewProfileSlot(
            tools3000::core::WinUtils::getAppDataDirectory());
        userDataPath = lease.dataDirectory().wstring();
        acquiredSlot = lease.slotIndex();
        std::lock_guard lock(m_mutex);
        if (generation != m_generation || m_state != State::Initializing) {
            return;
        }
        m_profileSlotLease = std::move(lease);
    }
    if (acquiredSlot > 0) {
        LOG_INFO("WebView2 multi-session isolation active: sessionId={}, slot={}, dataDir={}",
                 tools3000::core::SessionIsolation::currentSessionId(),
                 acquiredSlot,
                 tools3000::core::WinUtils::wstringToUtf8(userDataPath));
    }
    auto options = Make<CoreWebView2EnvironmentOptions>();
    if (options) {
        options->put_AdditionalBrowserArguments(
            L"--no-sandbox "
            L"--js-flags=--optimize-for-size "
            L"--disk-cache-size=33554432 "
            L"--media-cache-size=16777216 "
            L"--enable-features=OverlayScrollbar,ResourcePriorityPolicy "
            L"--disable-features=RendererCodeIntegrity,Translate,InterestFeedContentSuggestions "
            L"--disable-background-networking "
            L"--disable-component-update "
            L"--disable-backgrounding-occluded-windows "
            L"--allow-no-sandbox-job");
    }

    const HRESULT startResult = CreateCoreWebView2EnvironmentWithOptions(
        nullptr, userDataPath.c_str(), options.Get(),
        Callback<ICoreWebView2CreateCoreWebView2EnvironmentCompletedHandler>(
            [this, generation](HRESULT result, ICoreWebView2Environment* environment) -> HRESULT {
                completeInitialization(generation, result, environment);
                return S_OK;
            }).Get());
    if (FAILED(startResult)) completeInitialization(generation, startResult, nullptr);
}

bool WebViewEnvironmentManager::isInitializing() const noexcept {
    return m_initializing.load(std::memory_order_acquire);
}

void WebViewEnvironmentManager::shutdown() {
    ComPtr<ICoreWebView2Environment> envToRelease;
    EventRegistrationToken token{};
    bool hasToken = false;
    std::vector<ReadyCallback> pending;
    {
        std::lock_guard lock(m_mutex);
        ++m_generation;
        m_state = State::Idle;
        m_initializing.store(false, std::memory_order_release);
        envToRelease = std::move(m_environment);
        token = m_browserExitedToken;
        hasToken = m_hasBrowserExitedToken;
        m_browserExitedToken = {};
        m_hasBrowserExitedToken = false;
        m_profileSlotLease.release();
        pending.swap(m_callbacks);
        m_envLostListeners.clear();
    }
    detachBrowserExitedHandler(envToRelease.Get(), token, hasToken);
    envToRelease.Reset();
    for (auto& cb : pending) {
        try {
            cb(E_ABORT, nullptr);
        } catch (...) {
        }
    }
}

void WebViewEnvironmentManager::completeInitialization(
    uint64_t generation, HRESULT result, ICoreWebView2Environment* environment) {
    std::vector<ReadyCallback> callbacks;
    ComPtr<ICoreWebView2Environment> readyEnv;
    {
        std::lock_guard lock(m_mutex);
        if (generation != m_generation || m_state != State::Initializing) return;
        if (SUCCEEDED(result) && environment) {
            m_environment = environment;
            readyEnv = m_environment;
            m_state = State::Ready;
        } else {
            m_environment.Reset();
            m_browserExitedToken = {};
            m_hasBrowserExitedToken = false;
            m_profileSlotLease.release();
            m_state = State::Idle;
        }
        m_initializing.store(false, std::memory_order_release);
        callbacks.swap(m_callbacks);
    }

    if (readyEnv) {
        ComPtr<ICoreWebView2Environment5> env5;
        if (SUCCEEDED(readyEnv.As(&env5)) && env5) {
            EventRegistrationToken token{};
            const HRESULT regHr = env5->add_BrowserProcessExited(
                Callback<ICoreWebView2BrowserProcessExitedEventHandler>(
                    [this, generation](ICoreWebView2Environment*,
                                       ICoreWebView2BrowserProcessExitedEventArgs* args) -> HRESULT {
                        UINT32 browserPid = 0;
                        COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND exitKind =
                            COREWEBVIEW2_BROWSER_PROCESS_EXIT_KIND_NORMAL;
                        if (args) {
                            (void)args->get_BrowserProcessId(&browserPid);
                            (void)args->get_BrowserProcessExitKind(&exitKind);
                        }
                        LOG_WARN("WebViewEnvironmentManager: browser process exited unexpectedly (gen={}, pid={}, kind={})",
                                 generation, browserPid, static_cast<int>(exitKind));
                        (void)invalidateEnvironment(generation, "browser_process_exited");
                        return S_OK;
                    }).Get(),
                &token);
            if (SUCCEEDED(regHr)) {
                bool stillSameGeneration = false;
                {
                    std::lock_guard lock(m_mutex);
                    if (generation == m_generation && m_state == State::Ready &&
                        m_environment.Get() == readyEnv.Get()) {
                        m_browserExitedToken = token;
                        m_hasBrowserExitedToken = true;
                        stillSameGeneration = true;
                    }
                }
                if (!stillSameGeneration) {
                    (void)env5->remove_BrowserProcessExited(token);
                }
            } else {
                LOG_DEBUG("WebViewEnvironmentManager: add_BrowserProcessExited unavailable, hr=0x{:08X}",
                          static_cast<unsigned>(regHr));
            }
        }
    }

    if (FAILED(result) || !environment) {
        LOG_ERROR("共享 WebView2 环境创建失败, hr=0x{:08X}", static_cast<unsigned>(result));
        if (!isWebView2RuntimeInstalled()) {
            LOG_WARN("WebView2 Runtime is missing on this Windows machine; prompting official Evergreen installer");
            promptInstallWebView2RuntimeOnce();
        }
    } else {
        LOG_INFO("共享 WebView2 环境已就绪");
    }
    for (auto& callback : callbacks) {
        try {
            callback(result, environment);
        } catch (const std::exception& e) {
            LOG_ERROR("WebView2 环境就绪回调异常: {}", e.what());
        } catch (...) {
            LOG_ERROR("WebView2 环境就绪回调未知异常");
        }
    }
}

}  // namespace tools3000::ui
