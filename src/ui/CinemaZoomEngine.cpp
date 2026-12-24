#include "ui/CinemaZoomEngine.h"
#include "ui/CinemaZoomInputPolicy.h"

#include "core/logger/Logger.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/utils/UiThreadJoin.h"

#include <dwmapi.h>

#include <algorithm>
#include <chrono>
#include <cmath>

#pragma comment(lib, "dwmapi.lib")

namespace tools3000::ui {

namespace {

constexpr float kMinZoomLevel = 1.25f;
constexpr float kMaxZoomLevel = 4.0f;
constexpr float kWheelZoomStep = 0.25f;
constexpr double kZoomInOmega = 20.0;       // ~220ms 电影感临界阻尼推近
constexpr double kZoomOutOmega = 24.0;      // ~180ms 利落拉回
constexpr double kPanFollowOmega = 14.5;    // 柔和丝滑镜头平移跟焦
constexpr double kZoomExitEpsilon = 0.004;
constexpr double kMaxDtSec = 0.05;
constexpr double kMinDtSec = 0.001;

// 崩溃兜底静态无锁句柄（绝不在异常处理期申请锁或内存）
std::atomic<BOOL(WINAPI*)(float, int, int)> g_crashResetMagTransform{nullptr};
std::atomic<bool> g_crashZoomEngaged{false};
std::atomic<BOOL(WINAPI*)(BOOL, const LPRECT, const LPRECT)> g_crashResetInputTransform{nullptr};
std::atomic<bool> g_crashInputTransformEngaged{false};
std::atomic<BOOL(WINAPI*)(BOOL)> g_crashShowSystemCursor{nullptr};
std::atomic<bool> g_crashSystemCursorHidden{false};
std::atomic<LPTOP_LEVEL_EXCEPTION_FILTER> g_prevExceptionFilter{nullptr};
std::atomic<bool> g_crashGuardInstalled{false};

void getPrimaryAndVirtualBounds(int& primaryW, int& primaryH, RECT& virtualBounds) noexcept {
    primaryW = (std::max)(1, GetSystemMetrics(SM_CXSCREEN));
    primaryH = (std::max)(1, GetSystemMetrics(SM_CYSCREEN));
    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = (std::max)(primaryW, GetSystemMetrics(SM_CXVIRTUALSCREEN));
    const int vh = (std::max)(primaryH, GetSystemMetrics(SM_CYVIRTUALSCREEN));
    virtualBounds = RECT{vx, vy, vx + vw, vy + vh};
}

}  // namespace

CinemaZoomEngine& CinemaZoomEngine::instance() {
    static CinemaZoomEngine inst;
    return inst;
}

CinemaZoomEngine::~CinemaZoomEngine() {
    shutdown();
}

float CinemaZoomEngine::clampZoomLevel(float level) noexcept {
    if (!std::isfinite(level)) return 2.0f;
    return std::clamp(level, kMinZoomLevel, kMaxZoomLevel);
}

float CinemaZoomEngine::stepZoomWheel(float currentTarget, int wheelDelta) noexcept {
    if (wheelDelta == 0) return clampZoomLevel(currentTarget);
    const double notches = static_cast<double>(wheelDelta) / static_cast<double>(WHEEL_DELTA);
    const double stepped = static_cast<double>(currentTarget) + notches * static_cast<double>(kWheelZoomStep);
    // 吸附至 0.05 倍率刻度，避免浮点尾数漂移
    const double snapped = std::round(stepped * 20.0) / 20.0;
    return clampZoomLevel(static_cast<float>(snapped));
}

CinemaZoomEngine::SpringState CinemaZoomEngine::stepCriticallyDampedSpring(
    const SpringState& state, double target, double omega, double dtSec) noexcept {
    if (!std::isfinite(dtSec) || dtSec <= 0.0 || !std::isfinite(omega) || omega <= 0.0) {
        return state;
    }
    const double dt = std::clamp(dtSec, kMinDtSec, kMaxDtSec);
    const double x0 = state.pos - target;
    const double v0 = state.vel;
    const double e = std::exp(-omega * dt);
    const double c = v0 + omega * x0;
    return SpringState{
        target + (x0 + c * dt) * e,
        (v0 - c * omega * dt) * e
    };
}

CinemaZoomEngine::ViewportOrigin CinemaZoomEngine::computeZoomViewportOrigin(
    double focusX, double focusY, float zoomLevel,
    int primaryW, int primaryH, const RECT& clampBounds) noexcept {
    const double safeZoom = (std::max)(1.0, static_cast<double>(zoomLevel));
    const double safeW = static_cast<double>((std::max)(1, primaryW));
    const double safeH = static_cast<double>((std::max)(1, primaryH));
    const double viewW = safeW / safeZoom;
    const double viewH = safeH / safeZoom;

    const double minX = static_cast<double>(clampBounds.left);
    const double minY = static_cast<double>(clampBounds.top);
    const double maxX = (std::max)(minX, static_cast<double>(clampBounds.right) - viewW);
    const double maxY = (std::max)(minY, static_cast<double>(clampBounds.bottom) - viewH);

    const double rawX = focusX - viewW * 0.5;
    const double rawY = focusY - viewH * 0.5;

    return ViewportOrigin{
        static_cast<int>(std::lround(std::clamp(rawX, minX, maxX))),
        static_cast<int>(std::lround(std::clamp(rawY, minY, maxY)))
    };
}

RECT CinemaZoomEngine::computeZoomVisibleViewportRect(
    int originX, int originY, float zoomLevel,
    int primaryW, int primaryH) noexcept {
    const float z = (std::max)(1.0f, zoomLevel);
    const int safeW = (std::max)(1, primaryW);
    const int safeH = (std::max)(1, primaryH);
    const int viewW = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(safeW) / static_cast<double>(z))));
    const int viewH = (std::max)(1, static_cast<int>(std::lround(static_cast<double>(safeH) / static_cast<double>(z))));
    return RECT{originX, originY, originX + viewW, originY + viewH};
}

std::pair<double, double> CinemaZoomEngine::applyCursorDeadzone(
    double currentCenterX, double currentCenterY,
    double cursorX, double cursorY,
    float zoomLevel, int primaryW, int primaryH,
    const RECT& clampBounds, double deadzoneRatio) noexcept {
    const double safeZoom = (std::max)(1.0, static_cast<double>(zoomLevel));
    const double viewW = static_cast<double>((std::max)(1, primaryW)) / safeZoom;
    const double viewH = static_cast<double>((std::max)(1, primaryH)) / safeZoom;

    const double ratio = std::clamp(deadzoneRatio, 0.0, 0.85);
    const double deadHalfW = (viewW * 0.5) * ratio;
    const double deadHalfH = (viewH * 0.5) * ratio;

    double targetX = currentCenterX;
    double targetY = currentCenterY;

    const double dx = cursorX - currentCenterX;
    if (dx > deadHalfW) {
        targetX = cursorX - deadHalfW;
    } else if (dx < -deadHalfW) {
        targetX = cursorX + deadHalfW;
    }

    const double dy = cursorY - currentCenterY;
    if (dy > deadHalfH) {
        targetY = cursorY - deadHalfH;
    } else if (dy < -deadHalfH) {
        targetY = cursorY + deadHalfH;
    }

    const double minCenterX = static_cast<double>(clampBounds.left) + viewW * 0.5;
    const double maxCenterX = (std::max)(minCenterX, static_cast<double>(clampBounds.right) - viewW * 0.5);
    const double minCenterY = static_cast<double>(clampBounds.top) + viewH * 0.5;
    const double maxCenterY = (std::max)(minCenterY, static_cast<double>(clampBounds.bottom) - viewH * 0.5);

    return {
        std::clamp(targetX, minCenterX, maxCenterX),
        std::clamp(targetY, minCenterY, maxCenterY)
    };
}

LONG WINAPI CinemaZoomEngine::crashResetFilter(EXCEPTION_POINTERS* ep) {
    if (g_crashInputTransformEngaged.exchange(false, std::memory_order_acq_rel)) {
        if (auto fn = g_crashResetInputTransform.load(std::memory_order_acquire)) {
            RECT emptyRect{};
            fn(FALSE, &emptyRect, &emptyRect);
        }
    }
    if (g_crashSystemCursorHidden.exchange(false, std::memory_order_acq_rel)) {
        if (auto fn = g_crashShowSystemCursor.load(std::memory_order_acquire)) {
            fn(TRUE);
        }
    }
    if (g_crashZoomEngaged.exchange(false, std::memory_order_acq_rel)) {
        if (auto fn = g_crashResetMagTransform.load(std::memory_order_acquire)) {
            fn(1.0f, 0, 0);
        }
    }
    if (auto prev = g_prevExceptionFilter.load(std::memory_order_acquire)) {
        return prev(ep);
    }
    return EXCEPTION_CONTINUE_SEARCH;
}

void CinemaZoomEngine::installCrashGuardOnce() noexcept {
    bool expected = false;
    if (g_crashGuardInstalled.compare_exchange_strong(expected, true, std::memory_order_acq_rel)) {
        LPTOP_LEVEL_EXCEPTION_FILTER prev = SetUnhandledExceptionFilter(&CinemaZoomEngine::crashResetFilter);
        g_prevExceptionFilter.store(prev, std::memory_order_release);
    }
}

bool CinemaZoomEngine::ensureMagnificationApiLoaded() noexcept {
    if (m_magInitialize && m_magUninitialize && m_magSetFullscreenTransform) {
        return true;
    }
    if (m_magLoadAttempted) {
        return false;
    }
    m_magLoadAttempted = true;

    HMODULE mod = LoadLibraryW(L"Magnification.dll");
    if (!mod) {
        LOG_WARN("[CinemaZoom] Failed to load Magnification.dll: error={}", GetLastError());
        return false;
    }

    auto initFn = reinterpret_cast<MagInitializeFn>(GetProcAddress(mod, "MagInitialize"));
    auto uninitFn = reinterpret_cast<MagUninitializeFn>(GetProcAddress(mod, "MagUninitialize"));
    auto setFn = reinterpret_cast<MagSetFullscreenTransformFn>(GetProcAddress(mod, "MagSetFullscreenTransform"));
    if (!initFn || !uninitFn || !setFn) {
        LOG_WARN("[CinemaZoom] Magnification.dll missing required fullscreen transform exports");
        FreeLibrary(mod);
        return false;
    }

    auto setInputFn = reinterpret_cast<MagSetInputTransformFn>(GetProcAddress(mod, "MagSetInputTransform"));
    auto showCursorFn = reinterpret_cast<MagShowSystemCursorFn>(GetProcAddress(mod, "MagShowSystemCursor"));
    auto setSmoothingFn = reinterpret_cast<MagSetFullscreenUseBitmapSmoothingFn>(
        GetProcAddress(mod, "MagSetFullscreenUseBitmapSmoothing"));

    m_magModule = mod;
    m_magInitialize = initFn;
    m_magUninitialize = uninitFn;
    m_magSetFullscreenTransform = setFn;
    m_magSetInputTransform = setInputFn;
    m_magShowSystemCursor = showCursorFn;
    m_magSetFullscreenUseBitmapSmoothing = setSmoothingFn;
    g_crashResetMagTransform.store(setFn, std::memory_order_release);
    g_crashResetInputTransform.store(setInputFn, std::memory_order_release);
    g_crashShowSystemCursor.store(showCursorFn, std::memory_order_release);
    installCrashGuardOnce();
    return true;
}

bool CinemaZoomEngine::toggle(POINT anchorPt, const CinemaZoomConfig& config) {
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if (phase == Phase::ZoomingIn || phase == Phase::Active) {
        dismiss(false);
        return false;
    }
    return activate(anchorPt, config);
}

bool CinemaZoomEngine::activate(POINT anchorPt, const CinemaZoomConfig& config) {
    {
        std::lock_guard lock(m_mutex);
        if (!ensureMagnificationApiLoaded()) {
            return false;
        }

        m_config = config;
        m_config.targetZoom = clampZoomLevel(config.targetZoom);
        m_configuredBaseZoom = m_config.targetZoom;
        m_targetZoom = m_config.targetZoom;
        m_anchorPt = anchorPt;
        m_immediateReset.store(false, std::memory_order_release);

        if (m_workerRunning) {
            // 正在拉回动画途中再次触发：平滑无缝切回推近，零卡顿、不重建 Magnification 上下文
            m_phase.store(static_cast<uint8_t>(Phase::ZoomingIn), std::memory_order_release);
            m_active.store(true, std::memory_order_release);
            m_wheelAdjustActive.store(m_config.wheelAdjust, std::memory_order_release);
            m_cv.notify_all();
            LOG_INFO("[CinemaZoom] Re-engaged zoom-in smoothly: target={}x, anchor=({},{})",
                     m_targetZoom, anchorPt.x, anchorPt.y);
            return true;
        }

        m_workerRunning = true;
        m_phase.store(static_cast<uint8_t>(Phase::ZoomingIn), std::memory_order_release);
        m_active.store(true, std::memory_order_release);
        m_wheelAdjustActive.store(m_config.wheelAdjust, std::memory_order_release);
    }

    (void)m_workerThread.joinWhilePumpingSentMessages(1500);

    {
        std::lock_guard lock(m_mutex);
        const std::string traceId = tools3000::core::TraceId::current();
        m_workerThread.startChained([this, anchorPt, traceId]() {
            workerLoop(anchorPt, traceId);
        });
    }

    LOG_INFO("[CinemaZoom] Activated cinema zoom: target={}x, follow={}, wheel={}, anchor=({},{})",
             m_targetZoom, config.followCursor, config.wheelAdjust, anchorPt.x, anchorPt.y);
    return true;
}

void CinemaZoomEngine::dismiss(bool immediate) {
    std::lock_guard lock(m_mutex);
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if (!m_workerRunning && phase == Phase::Idle) {
        m_active.store(false, std::memory_order_release);
        m_wheelAdjustActive.store(false, std::memory_order_release);
        return;
    }

    m_wheelAdjustActive.store(false, std::memory_order_release);
    if (immediate || phase == Phase::ZoomingOut) {
        m_immediateReset.store(true, std::memory_order_release);
    }
    m_phase.store(static_cast<uint8_t>(Phase::ZoomingOut), std::memory_order_release);
    m_cv.notify_all();
    LOG_INFO("[CinemaZoom] Dismiss requested (immediate={})", immediate || phase == Phase::ZoomingOut);
}

void CinemaZoomEngine::updateConfig(const CinemaZoomConfig& config) {
    std::lock_guard lock(m_mutex);
    m_config = config;
    m_config.targetZoom = clampZoomLevel(config.targetZoom);
    m_configuredBaseZoom = m_config.targetZoom;
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if (phase == Phase::ZoomingIn || phase == Phase::Active) {
        m_targetZoom = m_config.targetZoom;
        m_wheelAdjustActive.store(m_config.wheelAdjust, std::memory_order_release);
    }
}

void CinemaZoomEngine::adjustZoomByWheel(int wheelDelta) {
    std::lock_guard lock(m_mutex);
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if ((phase != Phase::ZoomingIn && phase != Phase::Active) || !m_config.wheelAdjust) {
        return;
    }
    m_targetZoom = stepZoomWheel(m_targetZoom, wheelDelta);
    m_phase.store(static_cast<uint8_t>(Phase::ZoomingIn), std::memory_order_release);
    m_cv.notify_all();
}

void CinemaZoomEngine::adjustZoomByStep(float delta) {
    std::lock_guard lock(m_mutex);
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if (phase != Phase::ZoomingIn && phase != Phase::Active) {
        return;
    }
    m_targetZoom = clampZoomLevel(m_targetZoom + delta);
    m_phase.store(static_cast<uint8_t>(Phase::ZoomingIn), std::memory_order_release);
    m_cv.notify_all();
}

void CinemaZoomEngine::resetZoomToConfigured() {
    std::lock_guard lock(m_mutex);
    const auto phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
    if (phase != Phase::ZoomingIn && phase != Phase::Active) {
        return;
    }
    m_targetZoom = clampZoomLevel(m_configuredBaseZoom);
    m_phase.store(static_cast<uint8_t>(Phase::ZoomingIn), std::memory_order_release);
    m_cv.notify_all();
}

void CinemaZoomEngine::notifyCursorMoved() noexcept {
    if (!m_active.load(std::memory_order_relaxed)) return;
    if (m_followCursorPaused.load(std::memory_order_acquire)) return;
    if (m_isSettled.load(std::memory_order_acquire)) {
        m_cursorMovedWake.store(true, std::memory_order_release);
        m_cv.notify_one();
    }
}

void CinemaZoomEngine::setFollowCursorPaused(bool paused) noexcept {
    const bool prev = m_followCursorPaused.exchange(paused, std::memory_order_acq_rel);
    if (prev && !paused && m_active.load(std::memory_order_acquire)) {
        m_cursorMovedWake.store(true, std::memory_order_release);
        m_cv.notify_one();
    }
}

bool CinemaZoomEngine::isFollowCursorPaused() const noexcept {
    return m_followCursorPaused.load(std::memory_order_acquire);
}

bool CinemaZoomEngine::getCurrentVisibleViewport(RECT& outRect, float& outZoom) const noexcept {
    if (!m_active.load(std::memory_order_acquire)) return false;
    std::lock_guard lock(m_viewportMutex);
    if (!m_hasVisibleViewport || m_visibleZoom <= 1.01f) return false;
    outRect = m_visibleViewport;
    outZoom = m_visibleZoom;
    return true;
}

bool CinemaZoomEngine::isActive() const noexcept {
    return m_active.load(std::memory_order_acquire);
}

bool CinemaZoomEngine::isWheelAdjustActive() const noexcept {
    return m_wheelAdjustActive.load(std::memory_order_acquire);
}

bool CinemaZoomEngine::isNativeInputTransformActive() const noexcept {
    return m_active.load(std::memory_order_acquire) &&
           m_inputTransformActive.load(std::memory_order_acquire);
}

bool CinemaZoomEngine::isVirtualCursorSyncActive() const noexcept {
    return m_active.load(std::memory_order_acquire) &&
           m_systemCursorHidden.load(std::memory_order_acquire);
}

float CinemaZoomEngine::currentVisibleZoom() const noexcept {
    if (!m_active.load(std::memory_order_acquire)) {
        return 1.0f;
    }
    const float z = m_currentVisibleZoom.load(std::memory_order_acquire);
    return (std::isfinite(z) && z >= 1.0f) ? z : 1.0f;
}

void CinemaZoomEngine::setOnSessionEndedCallback(std::function<void()> cb) {
    std::lock_guard lock(m_callbackMutex);
    m_onSessionEnded = std::move(cb);
}

void CinemaZoomEngine::setOnTransformUpdatedCallback(std::function<void()> cb) {
    std::lock_guard lock(m_callbackMutex);
    m_onTransformUpdated = std::move(cb);
}

void CinemaZoomEngine::handleSystemInterruption(const char* reason) {
    if (!isActive()) return;
    LOG_INFO("[CinemaZoom] Emergency reset due to system interruption: {}", reason ? reason : "unknown");
    dismiss(true);
}

void CinemaZoomEngine::shutdown() {
    {
        std::lock_guard lock(m_mutex);
        m_wheelAdjustActive.store(false, std::memory_order_release);
        m_immediateReset.store(true, std::memory_order_release);
        m_phase.store(static_cast<uint8_t>(Phase::ZoomingOut), std::memory_order_release);
        m_cv.notify_all();
    }

    (void)m_workerThread.joinWhilePumpingSentMessages(2500);

    // 二重兜底：若系统曾处于放大/输入变换/隐藏光标态，无条件确保复位
    if (g_crashInputTransformEngaged.exchange(false, std::memory_order_acq_rel) ||
        m_inputTransformActive.exchange(false, std::memory_order_acq_rel)) {
        if (m_magSetInputTransform) {
            RECT emptyRect{};
            m_magSetInputTransform(FALSE, &emptyRect, &emptyRect);
        }
    }
    if (g_crashSystemCursorHidden.exchange(false, std::memory_order_acq_rel) ||
        m_systemCursorHidden.exchange(false, std::memory_order_acq_rel)) {
        if (m_magShowSystemCursor) {
            m_magShowSystemCursor(TRUE);
        }
    }
    if (g_crashZoomEngaged.exchange(false, std::memory_order_acq_rel)) {
        if (m_magSetFullscreenTransform) {
            m_magSetFullscreenTransform(1.0f, 0, 0);
        }
    }

    {
        std::lock_guard vLock(m_viewportMutex);
        m_visibleViewport = RECT{};
        m_visibleZoom = 1.0f;
        m_hasVisibleViewport = false;
    }
    m_currentVisibleZoom.store(1.0f, std::memory_order_release);
    m_followCursorPaused.store(false, std::memory_order_release);

    {
        std::lock_guard lock(m_mutex);
        m_workerRunning = false;
        m_active.store(false, std::memory_order_release);
        m_wheelAdjustActive.store(false, std::memory_order_release);
        m_phase.store(static_cast<uint8_t>(Phase::Idle), std::memory_order_release);
    }
}

void CinemaZoomEngine::workerLoop(POINT anchorPt, std::string traceId) {
    if (!traceId.empty()) {
        tools3000::core::TraceId::setCurrent(traceId);
    }
    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);

    int primaryW = 1920;
    int primaryH = 1080;
    RECT virtualBounds{0, 0, 1920, 1080};
    getPrimaryAndVirtualBounds(primaryW, primaryH, virtualBounds);

    const bool magOk = (m_magInitialize && m_magInitialize() != FALSE);
    if (!magOk) {
        LOG_WARN("[CinemaZoom] MagInitialize failed on worker thread: error={}, primary={}x{}, virtual=({},{})-({},{})",
                 GetLastError(), primaryW, primaryH,
                 virtualBounds.left, virtualBounds.top, virtualBounds.right, virtualBounds.bottom);
        {
            std::lock_guard lock(m_mutex);
            m_workerRunning = false;
            m_active.store(false, std::memory_order_release);
            m_wheelAdjustActive.store(false, std::memory_order_release);
            m_phase.store(static_cast<uint8_t>(Phase::Idle), std::memory_order_release);
        }
        std::function<void()> endedCb;
        {
            std::lock_guard lock(m_callbackMutex);
            endedCb = m_onSessionEnded;
        }
        if (endedCb) {
            auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
            if (dispatcher.isInitialized()) {
                dispatcher.postDeferred(std::move(endedCb));
            } else {
                endedCb();
            }
        }
        return;
    }

    g_crashZoomEngaged.store(true, std::memory_order_release);
    if (m_magSetFullscreenUseBitmapSmoothing) {
        (void)m_magSetFullscreenUseBitmapSmoothing(TRUE);
    }

    bool loggedNonDeniedInputErr = false;
    bool loggedHideCursorErr = false;

    auto notifyTransformUpdated = [this]() {
        std::function<void()> cb;
        {
            std::lock_guard lock(m_callbackMutex);
            cb = m_onTransformUpdated;
        }
        if (cb) {
            cb();
        }
    };

    auto disarmInputAndCursorSync = [this]() {
        if (m_inputTransformActive.exchange(false, std::memory_order_acq_rel) ||
            g_crashInputTransformEngaged.exchange(false, std::memory_order_acq_rel)) {
            if (m_magSetInputTransform) {
                RECT emptyRect{};
                (void)m_magSetInputTransform(FALSE, &emptyRect, &emptyRect);
            }
        }
        if (m_systemCursorHidden.exchange(false, std::memory_order_acq_rel) ||
            g_crashSystemCursorHidden.exchange(false, std::memory_order_acq_rel)) {
            if (m_magShowSystemCursor) {
                (void)m_magShowSystemCursor(TRUE);
            }
        }
    };

    SpringState zoomSpring{1.0, 0.0};
    SpringState centerXSpring{static_cast<double>(anchorPt.x), 0.0};
    SpringState centerYSpring{static_cast<double>(anchorPt.y), 0.0};
    double desiredCenterX = static_cast<double>(anchorPt.x);
    double desiredCenterY = static_cast<double>(anchorPt.y);

    float lastAppliedZoom = 1.0f;
    int lastAppliedX = 0;
    int lastAppliedY = 0;

    auto lastFrame = std::chrono::steady_clock::now();

    while (true) {
        if (m_immediateReset.load(std::memory_order_acquire)) {
            break;
        }

        const auto now = std::chrono::steady_clock::now();
        double dtSec = std::chrono::duration<double>(now - lastFrame).count();
        lastFrame = now;
        if (!std::isfinite(dtSec) || dtSec <= 0.0) {
            dtSec = 1.0 / 60.0;
        }

        // 实时同步显示器几何（兼容热插拔/缩放切换）
        getPrimaryAndVirtualBounds(primaryW, primaryH, virtualBounds);

        Phase phase = Phase::Idle;
        float targetZoom = 1.0f;
        bool followCursor = true;
        {
            std::lock_guard lock(m_mutex);
            phase = static_cast<Phase>(m_phase.load(std::memory_order_acquire));
            targetZoom = (phase == Phase::ZoomingOut) ? 1.0f : m_targetZoom;
            followCursor = m_config.followCursor;
        }

        const bool zoomingOut = (phase == Phase::ZoomingOut);
        const double zoomOmega = zoomingOut ? kZoomOutOmega : kZoomInOmega;

        // 活跃期间跟踪光标位置并通过中心柔和死区平滑跟焦（落笔画圈/屏幕画图期间自动锁镜防抖）
        const bool followNow = followCursor && !m_followCursorPaused.load(std::memory_order_acquire);
        if (!zoomingOut && followNow) {
            POINT curPt{};
            if (GetCursorPos(&curPt)) {
                const float refZoom = (std::max)(1.05f, static_cast<float>(zoomSpring.pos));
                const auto [nextTargetX, nextTargetY] = applyCursorDeadzone(
                    desiredCenterX, desiredCenterY,
                    static_cast<double>(curPt.x), static_cast<double>(curPt.y),
                    refZoom, primaryW, primaryH, virtualBounds, 0.24);
                desiredCenterX = nextTargetX;
                desiredCenterY = nextTargetY;
            }
        }

        zoomSpring = stepCriticallyDampedSpring(zoomSpring, static_cast<double>(targetZoom), zoomOmega, dtSec);
        centerXSpring = stepCriticallyDampedSpring(centerXSpring, desiredCenterX, kPanFollowOmega, dtSec);
        centerYSpring = stepCriticallyDampedSpring(centerYSpring, desiredCenterY, kPanFollowOmega, dtSec);

        const float curZoom = static_cast<float>(std::clamp(zoomSpring.pos, 1.0, static_cast<double>(kMaxZoomLevel)));

        if (zoomingOut && std::abs(curZoom - 1.0f) <= kZoomExitEpsilon) {
            break;
        }

        if (!zoomingOut && phase == Phase::ZoomingIn && std::abs(curZoom - targetZoom) <= 0.003f) {
            m_phase.store(static_cast<uint8_t>(Phase::Active), std::memory_order_release);
        }

        const auto origin = computeZoomViewportOrigin(
            centerXSpring.pos, centerYSpring.pos, curZoom, primaryW, primaryH, virtualBounds);

        const bool changed =
            (std::abs(curZoom - lastAppliedZoom) >= 0.0005f) ||
            (origin.x != lastAppliedX) ||
            (origin.y != lastAppliedY);

        if (changed && m_magSetFullscreenTransform) {
            if (!m_magSetFullscreenTransform(curZoom, origin.x, origin.y)) {
                LOG_WARN("[CinemaZoom] MagSetFullscreenTransform failed: zoom={:.3f}, offset=({},{}), primary={}x{}, virtual=({},{})-({},{}), err={}",
                         curZoom, origin.x, origin.y, primaryW, primaryH,
                         virtualBounds.left, virtualBounds.top, virtualBounds.right, virtualBounds.bottom,
                         GetLastError());
                break;
            }
            lastAppliedZoom = curZoom;
            lastAppliedX = origin.x;
            lastAppliedY = origin.y;
            m_currentVisibleZoom.store(curZoom, std::memory_order_release);
            {
                std::lock_guard vLock(m_viewportMutex);
                m_visibleViewport = computeZoomVisibleViewportRect(origin.x, origin.y, curZoom, primaryW, primaryH);
                m_visibleZoom = curZoom;
                m_hasVisibleViewport = (curZoom > CinemaZoomInputPolicy::kActiveZoomThreshold);
            }

            const bool zoomEngaged = (curZoom > CinemaZoomInputPolicy::kActiveZoomThreshold);
            bool syncVisualStateChanged = false;
            if (zoomEngaged) {
                bool nativeSucceeded = false;
                if (m_magSetInputTransform &&
                    !m_inputTransformAccessDenied.load(std::memory_order_acquire)) {
                    const auto rects = CinemaZoomInputPolicy::computeInputTransformRects(
                        origin.x, origin.y, curZoom, primaryW, primaryH);
                    if (rects.valid) {
                        RECT src = rects.srcRect;
                        RECT dst = rects.destRect;
                        if (m_magSetInputTransform(TRUE, &src, &dst) != FALSE) {
                            nativeSucceeded = true;
                            if (!m_inputTransformActive.exchange(true, std::memory_order_acq_rel)) {
                                LOG_INFO("[CinemaZoom] Engaged Track 1 native OS MagSetInputTransform");
                                syncVisualStateChanged = true;
                            }
                            g_crashInputTransformEngaged.store(true, std::memory_order_release);
                            // Track 1 成功时确保不隐藏系统硬件光标，杜绝双光标/无光标
                            if (m_systemCursorHidden.exchange(false, std::memory_order_acq_rel)) {
                                g_crashSystemCursorHidden.store(false, std::memory_order_release);
                                if (m_magShowSystemCursor) {
                                    (void)m_magShowSystemCursor(TRUE);
                                }
                                syncVisualStateChanged = true;
                            }
                        } else {
                            const DWORD err = GetLastError();
                            m_inputTransformActive.store(false, std::memory_order_release);
                            g_crashInputTransformEngaged.store(false, std::memory_order_release);
                            if (err == ERROR_ACCESS_DENIED) {
                                if (!m_inputTransformAccessDenied.exchange(true, std::memory_order_acq_rel)) {
                                    LOG_INFO("[CinemaZoom] MagSetInputTransform denied (err=5, UIAccess unavailable); engaging Track 2 synchronized virtual cursor");
                                }
                            } else if (!loggedNonDeniedInputErr) {
                                loggedNonDeniedInputErr = true;
                                LOG_WARN("[CinemaZoom] MagSetInputTransform failed (err={}); falling back to Track 2 virtual cursor", err);
                            }
                        }
                    }
                }

                const auto decision = CinemaZoomInputPolicy::resolveInputTrackPolicy(
                    /*zoomEngaged=*/true,
                    m_magSetInputTransform != nullptr,
                    m_inputTransformAccessDenied.load(std::memory_order_acquire),
                    nativeSucceeded,
                    m_magShowSystemCursor != nullptr);

                if (decision.shouldHideSystemCursor && m_magShowSystemCursor) {
                    if (!m_systemCursorHidden.load(std::memory_order_acquire)) {
                        if (m_magShowSystemCursor(FALSE) != FALSE) {
                            m_systemCursorHidden.store(true, std::memory_order_release);
                            g_crashSystemCursorHidden.store(true, std::memory_order_release);
                            syncVisualStateChanged = true;
                        } else if (!loggedHideCursorErr) {
                            loggedHideCursorErr = true;
                            LOG_WARN("[CinemaZoom] MagShowSystemCursor(FALSE) failed: err={}", GetLastError());
                        }
                    }
                }
            } else {
                const bool wasHidden = m_systemCursorHidden.load(std::memory_order_acquire);
                disarmInputAndCursorSync();
                if (wasHidden) {
                    syncVisualStateChanged = true;
                }
            }

            if (syncVisualStateChanged || m_systemCursorHidden.load(std::memory_order_acquire)) {
                notifyTransformUpdated();
            }
        }

        // VSync 节拍同步：紧贴显示器刷新率 (60/120/144/240Hz) 零撕裂推进；
        // 当完全静止且已稳定在目标倍率且不跟随光标或光标静止时仍以温和节奏唤醒保持响应
        const bool isSettled =
            (!zoomingOut) &&
            (std::abs(zoomSpring.pos - targetZoom) < 0.001) &&
            (std::abs(zoomSpring.vel) < 0.005) &&
            (std::abs(centerXSpring.pos - desiredCenterX) < 0.3) &&
            (std::abs(centerYSpring.pos - desiredCenterY) < 0.3);

        if (isSettled) {
            m_isSettled.store(true, std::memory_order_release);
            std::unique_lock lk(m_mutex);
            m_cv.wait_for(lk, std::chrono::milliseconds(followCursor ? 16 : 33), [this]() {
                return m_immediateReset.load(std::memory_order_acquire) ||
                       m_cursorMovedWake.exchange(false, std::memory_order_acq_rel) ||
                       static_cast<Phase>(m_phase.load(std::memory_order_acquire)) != Phase::Active;
            });
            m_isSettled.store(false, std::memory_order_release);
        } else {
            m_isSettled.store(false, std::memory_order_release);
            const auto flushStart = std::chrono::steady_clock::now();
            const HRESULT flushHr = DwmFlush();
            const auto flushUs = std::chrono::duration_cast<std::chrono::microseconds>(
                std::chrono::steady_clock::now() - flushStart).count();
            if (FAILED(flushHr) || flushUs < 2000) {
                // RDP / Server 2016 异常 DwmFlush 瞬时返回兜底，严防空转
                std::this_thread::sleep_for(std::chrono::milliseconds(8));
            }
        }
    }

    // 铁甲收尾：先解除输入变换与恢复硬件系统光标，再归零 1.0x 并释放 Magnification 上下文，确保闲置零占用
    disarmInputAndCursorSync();
    if (m_magSetFullscreenTransform) {
        m_magSetFullscreenTransform(1.0f, 0, 0);
    }
    g_crashZoomEngaged.store(false, std::memory_order_release);
    if (m_magUninitialize) {
        m_magUninitialize();
    }

    {
        std::lock_guard vLock(m_viewportMutex);
        m_visibleViewport = RECT{};
        m_visibleZoom = 1.0f;
        m_hasVisibleViewport = false;
    }
    m_currentVisibleZoom.store(1.0f, std::memory_order_release);
    m_followCursorPaused.store(false, std::memory_order_release);

    {
        std::lock_guard lock(m_mutex);
        m_workerRunning = false;
        m_active.store(false, std::memory_order_release);
        m_wheelAdjustActive.store(false, std::memory_order_release);
        m_immediateReset.store(false, std::memory_order_release);
        m_phase.store(static_cast<uint8_t>(Phase::Idle), std::memory_order_release);
    }

    LOG_INFO("[CinemaZoom] Session ended and reset to 1.0x cleanly");
    notifyTransformUpdated();

    std::function<void()> endedCb;
    {
        std::lock_guard lock(m_callbackMutex);
        endedCb = m_onSessionEnded;
    }
    if (endedCb) {
        auto& dispatcher = tools3000::core::MainThreadDispatcher::instance();
        if (dispatcher.isInitialized()) {
            dispatcher.postDeferred(std::move(endedCb));
        } else {
            endedCb();
        }
    }
}

}  // namespace tools3000::ui
