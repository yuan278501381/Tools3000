// ─────────────────────────────────────────────────────────────────────────────
// GestureTrailOverlay.cpp — 手势轨迹可视化覆盖层实现
//
// 核心原理:
//   1. 创建 WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST 的全屏窗口
//   2. 使用 Direct2D 绘制连续贝塞尔平滑轨迹，带双层霓虹微光流光特效
//   3. 头部绘制发光能量微粒，提升绘制动感
//   4. 手势绘制过程中及手势完成后显示按键回显风格的实时动作名称
//   5. 窗口始终 click-through（WS_EX_TRANSPARENT），不影响用户操作
//   6. 颜色支持独立自定义配置或动态联动系统主题强调色
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/GestureTrailOverlay.h"
#include "core/i18n/UiI18n.h"
#include "gesture/GestureInputPolicy.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteFontUtils.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/TraceId.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/config/ConfigManager.h"
#include "core/accessibility/OverlayAnnouncement.h"
#include "core/accessibility/OverlayUiaProvider.h"

#include <algorithm>
#include <chrono>
#include <memory>
#include <cmath>
#include <utility>
#include <climits>

#include <dcomp.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <dxgi1_3.h>
#include <dwmapi.h>
#include <timeapi.h>
#include <avrt.h>

#pragma comment(lib, "winmm.lib")

using namespace Microsoft::WRL;

namespace tools3000::gesture {

namespace {

void ensurePremultipliedAlpha(void* bits, int width, int height, int pitch) noexcept {
    if (!bits || width <= 0 || height <= 0 || pitch < width * 4) return;
    auto* row = reinterpret_cast<uint8_t*>(bits);
    for (int y = 0; y < height; ++y) {
        auto* px = reinterpret_cast<uint32_t*>(row);
        for (int x = 0; x < width; ++x) {
            const uint32_t val = px[x];
            if (val != 0) {
                const uint8_t a = static_cast<uint8_t>((val >> 24) & 0xFF);
                if (a == 0) {
                    const uint8_t r = static_cast<uint8_t>((val >> 16) & 0xFF);
                    const uint8_t g = static_cast<uint8_t>((val >> 8) & 0xFF);
                    const uint8_t b = static_cast<uint8_t>(val & 0xFF);
                    const uint8_t maxC = (std::max)({r, g, b});
                    px[x] = (static_cast<uint32_t>(maxC) << 24) | (val & 0x00FFFFFF);
                }
            }
        }
        row += pitch;
    }
}

TrailStyle sanitizeTrailStyle(TrailStyle style) noexcept {
    style.lineWidth = std::isfinite(style.lineWidth)
        ? std::clamp(style.lineWidth, 1.0f, 24.0f)
        : 3.0f;
    style.outlineWidth = clampTrailOutlineWidth(
        std::isfinite(style.outlineWidth) ? style.outlineWidth : 2.5f);
    style.startOpacity = std::isfinite(style.startOpacity)
        ? std::clamp(style.startOpacity, 0.1f, 1.0f)
        : 0.9f;
    style.fadeHoldMs = std::isfinite(style.fadeHoldMs)
        ? std::clamp(style.fadeHoldMs, 0.0f, 5000.0f)
        : 150.0f;
    style.fadeOutMs = std::isfinite(style.fadeOutMs)
        ? std::clamp(style.fadeOutMs, 16.0f, 5000.0f)
        : 180.0f;
    style.resultFontSize = std::isfinite(style.resultFontSize)
        ? std::clamp(style.resultFontSize, 12.0f, 96.0f)
        : 24.0f;
    return style;
}

}  // namespace

static constexpr const wchar_t* OVERLAY_CLASS = L"Tools3000_GestureOverlay";
static constexpr UINT WM_GESTURE_ACCESSIBILITY_RESULT = WM_APP + 73;
static constexpr size_t kMaxOverlayTrailPoints = 4096;

GestureTrailOverlay& GestureTrailOverlay::instance() {
    static GestureTrailOverlay inst;
    return inst;
}

// ─────────────────────────────────────────────────────────────────────────────
// 初始化 / 关闭
// ─────────────────────────────────────────────────────────────────────────────

bool GestureTrailOverlay::initialize(HINSTANCE hInstance) {
    tools3000::core::TraceId::Scope scope;
    m_hInstance = hInstance;
    // 仅在手势活跃/淡出期间动态开启 1ms 时钟，待机期间保持系统默认节电节拍
    m_pacer.initialize();

    m_wakeEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
    if (!m_wakeEvent) {
        LOG_ERROR("创建手势渲染唤醒事件失败");
        m_pacer.shutdown();
        return false;
    }

    HANDLE readyEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    if (!readyEvent) {
        LOG_ERROR("创建手势渲染同步事件失败");
        CloseHandle(m_wakeEvent);
        m_wakeEvent = nullptr;
        m_pacer.shutdown();
        return false;
    }

    // 渲染线程自建并独立持有 HWND (m_hwnd 与 m_toastHwnd)，彻底根除跨线程 HWND 亲和性互锁
    m_renderThread = std::jthread([this, readyEvent](std::stop_token st) {
        renderLoop(st, readyEvent);
    });

    if (m_renderThread.native_handle()) {
        SetThreadPriority(m_renderThread.native_handle(), gestureRenderThreadPriority());
    }

    // 等待渲染线程完成窗口与 DirectComposition 设备创建
    WaitForSingleObject(readyEvent, 5000);
    CloseHandle(readyEvent);

    LOG_INFO("手势轨迹覆盖层初始化成功 (专用异步渲染管线已启动)");
    return true;
}

void GestureTrailOverlay::setHighResTimerPeriod(bool active) noexcept {
    if (active) {
        if (!m_timerPeriodActive) {
            m_timerPeriodActive = (timeBeginPeriod(1) == TIMERR_NOERROR);
        }
    } else {
        if (m_timerPeriodActive) {
            timeEndPeriod(1);
            m_timerPeriodActive = false;
        }
    }
}

void GestureTrailOverlay::setStyle(const TrailStyle& style) {
    {
        std::lock_guard lock(m_renderMutex);
        m_style = sanitizeTrailStyle(style);
        m_textScale = 0.0f;
        m_bannerTextScale = 0.0f;
        if (m_dwriteFactory) updateTextFormat(m_dpiScale);
    }
    reloadThemeColors();
}

void GestureTrailOverlay::setDpiScale(float dpiScale) {
    std::lock_guard lock(m_renderMutex);
    const float clamped = std::isfinite(dpiScale)
        ? std::clamp(dpiScale, 0.5f, 4.0f)
        : 1.0f;
    m_dpiScale = clamped;
    m_textScale = 0.0f;
    m_bannerTextScale = 0.0f;
    if (m_dwriteFactory) updateTextFormat(m_dpiScale);
}

void GestureTrailOverlay::reloadThemeColors() {
    m_themeDirty.store(true, std::memory_order_release);
    if (m_screenRecordBannerActive.load(std::memory_order_acquire)) {
        m_screenRecordBannerPresented.store(false, std::memory_order_release);
        m_renderRequested.store(true, std::memory_order_release);
        wakeRender();
        return;
    }
    if (m_visible.load(std::memory_order_relaxed) ||
        m_wantVisible.load(std::memory_order_relaxed) ||
        m_fading.load(std::memory_order_relaxed)) {
        wakeRender();
    }
}

void GestureTrailOverlay::applyThemeColorsLocked() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    const std::string colorMode = cfg.get<std::string>("/gesture/trailColorMode", "auto");
    const std::string customHex = cfg.get<std::string>("/gesture/trailColor", "#3B82F6");
    const float rawTrailWidth = cfg.get<float>("/gesture/trailWidth", 2.5f);
    m_style.lineWidth = std::isfinite(rawTrailWidth)
        ? std::clamp(rawTrailWidth, 1.0f, 24.0f)
        : 2.5f;
    const float rawOutlineWidth = cfg.get<float>("/gesture/trailOutlineWidth", 1.5f);
    m_style.outlineWidth = clampTrailOutlineWidth(
        std::isfinite(rawOutlineWidth) ? rawOutlineWidth : 1.5f);

    const tools3000::core::AccentColorRGB themeRgb =
        tools3000::core::NativeThemePalette::getEffectiveAccentColorRGB();
    m_cachedTrailRgb = resolveGestureTrailRgb(colorMode, customHex, themeRgb);

    // 统一通过 NativeThemePalette 单一事实源判定明暗主题（仅在配置变更或主题刷新时执行，热路径零查询）
    const std::string theme = cfg.get<std::string>("/general/theme", "system");
    const bool systemAppsUseLight = !tools3000::core::WinUtils::isSystemDarkMode();
    m_isLightTheme = gestureTrailUsesLightPalette(theme, systemAppsUseLight);
    m_isDarkTheme = !m_isLightTheme;

    const bool isLight = m_isLightTheme;
    const tools3000::core::AccentColorRGB& trailRgb = m_cachedTrailRgb;

    if (!m_renderTarget) return;

    // 主流光画笔（可自定义或跟随主题）
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 1.0f),
        m_lineBrush.ReleaseAndGetAddressOf()
    );

    // 外部柔光霓虹画笔
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.40f),
        m_glowBrush.ReleaseAndGetAddressOf()
    );

    // 灰色画笔 (未匹配动作时使用)。亮色主题必须足够深，浅银灰叠在白壁纸上等于没有轨迹。
    if (isLight) {
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.28f, 0.31f, 0.38f, 0.96f),
            m_greyLineBrush.ReleaseAndGetAddressOf()
        );
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.40f, 0.44f, 0.52f, 0.40f),
            m_greyGlowBrush.ReleaseAndGetAddressOf()
        );
    } else {
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.60f, 0.65f, 0.75f, 0.85f),
            m_greyLineBrush.ReleaseAndGetAddressOf()
        );
        m_renderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.40f, 0.45f, 0.55f, 0.30f),
            m_greyGlowBrush.ReleaseAndGetAddressOf()
        );
    }

    // 头部发光核心晶体画笔
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
        m_headCoreBrush.ReleaseAndGetAddressOf()
    );
    m_renderTarget->CreateSolidColorBrush(
        D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f),
        m_outlineBrush.ReleaseAndGetAddressOf()
    );
}

void GestureTrailOverlay::shutdown() {
    if (m_renderThread.joinable()) {
        m_renderThread.request_stop();
        wakeRender();
        LOG_DEBUG("Gesture shutdown: waiting for render worker");
        tools3000::core::joinWorkerWhilePumpingSentMessages(m_renderThread);
        LOG_DEBUG("Gesture shutdown: render worker stopped");
    }
    if (m_wakeEvent) {
        CloseHandle(m_wakeEvent);
        m_wakeEvent = nullptr;
    }
    releaseD2DResources();
    m_visible.store(false);
    m_pacer.shutdown();
    setHighResTimerPeriod(false);
    LOG_DEBUG("手势轨迹覆盖层已关闭");
}

void GestureTrailOverlay::wakeRender() noexcept {
    m_wakeRender.store(true, std::memory_order_release);
    if (m_wakeEvent) {
        SetEvent(m_wakeEvent);
    }
}

void GestureTrailOverlay::clearCanvas() {
    std::lock_guard lock(m_renderMutex);
    clearCanvasLocked();
}

void GestureTrailOverlay::clearCanvasLocked() {
    m_accumulatedStrokeDirtyRect = { 0, 0, 0, 0 };
    if (m_compositorReady && m_dcompDevice) {
        // 仅解绑 Visual 内容并提交，无需在退场时额外执行一次 SwapChain Clear/Present 占用帧槽；
        // 下一笔划启动前会先在离屏/未绑定态完成首帧重绘与 Present，再与 SetOffsetX/Y 同事务原子挂回。
        if (m_trailSwapChain) {
            m_trailSwapChainContentBound = false;
        } else if (m_frontCtx.surface && !IsRectEmpty(&m_dirtySurfaceRect)) {
            clearDcompSurfaceLocked(m_frontCtx.surface.Get(), &m_dirtySurfaceRect);
            m_trailSwapChainContentBound = false;
        }
        m_dirtySurfaceRect = { 0, 0, 0, 0 };
        if (m_trailDcompVisual) m_trailDcompVisual->SetContent(nullptr);
        if (m_toastDcompVisual) {
            m_toastDcompVisual->SetContent(nullptr);
        }
        if (m_toastEffectGroup) {
            m_toastEffectGroup->SetOpacity(0.0f);
        }
        m_lastToastOriginX = -9999;
        m_lastToastOriginY = -9999;
        m_lastToastW = 0;
        m_lastToastH = 0;
        m_dcompDevice->Commit();
        return;
    }
    m_dirtySurfaceRect = { 0, 0, 0, 0 };
    if (m_memoryBits && m_height > 0 && m_memoryPitch > 0) {
        std::memset(m_memoryBits, 0, static_cast<size_t>(m_memoryPitch * m_height));
    }
    if (m_hwnd && m_memoryDC && m_width > 0 && m_height > 0) {
        HDC hdcScreen = GetDC(nullptr);
        if (hdcScreen) {
            POINT ptSrc = { 0, 0 };
            SIZE sz = { m_width, m_height };
            POINT ptDst = { m_originX, m_originY };
            BLENDFUNCTION blend = { AC_SRC_OVER, 0, 255, AC_SRC_ALPHA };
            UpdateLayeredWindow(m_hwnd, hdcScreen, &ptDst, &sz, m_memoryDC, &ptSrc, 0, &blend, ULW_ALPHA);
            ReleaseDC(nullptr, hdcScreen);
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 异步渲染核心循环 (在专用高优先级线程运行)
// ─────────────────────────────────────────────────────────────────────────────

void GestureTrailOverlay::renderLoop(std::stop_token stopToken, HANDLE readyEvent) {
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    struct CoGuard { ~CoGuard() { CoUninitialize(); } } coGuard;

    SetThreadPriority(GetCurrentThread(), gestureRenderThreadPriority());
    // 仅在活跃绘制/淡出期动态挂载 MMCSS 调度服务，闲置态 0 占用
    HMODULE hAvrt = LoadLibraryW(L"avrt.dll");
    typedef HANDLE (WINAPI *pfnAvSet)(LPCWSTR, LPDWORD);
    typedef BOOL (WINAPI *pfnAvRevert)(HANDLE);
    typedef BOOL (WINAPI *pfnAvSetPriority)(HANDLE, AVRT_PRIORITY);
    pfnAvSet fnSet = nullptr;
    pfnAvRevert fnRevert = nullptr;
    pfnAvSetPriority fnSetPriority = nullptr;
    if (hAvrt) {
        fnSet = reinterpret_cast<pfnAvSet>(GetProcAddress(hAvrt, "AvSetMmThreadCharacteristicsW"));
        fnRevert = reinterpret_cast<pfnAvRevert>(GetProcAddress(hAvrt, "AvRevertMmThreadCharacteristics"));
        fnSetPriority = reinterpret_cast<pfnAvSetPriority>(GetProcAddress(hAvrt, "AvSetMmThreadPriority"));
    }
    struct ScopedMmcss {
        HMODULE mod = nullptr;
        pfnAvSet setFn = nullptr;
        pfnAvRevert revertFn = nullptr;
        pfnAvSetPriority setPrioFn = nullptr;
        HANDLE handle = nullptr;
        void enter() {
            if (handle || !setFn) return;
            DWORD taskIndex = 0;
            handle = setFn(L"DisplayPostProcessing", &taskIndex);
            if (!handle) {
                taskIndex = 0;
                handle = setFn(L"Games", &taskIndex);
            }
            if (handle && setPrioFn) {
                setPrioFn(handle, AVRT_PRIORITY_HIGH);
            }
        }
        void leave() {
            if (handle && revertFn) {
                revertFn(handle);
                handle = nullptr;
            }
        }
        ~ScopedMmcss() {
            leave();
            if (mod) FreeLibrary(mod);
        }
    } mmcss{ hAvrt, fnSet, fnRevert, fnSetPriority, nullptr };

    D2D1_FACTORY_OPTIONS opt{};
    HRESULT hr = D2D1CreateFactory(
        D2D1_FACTORY_TYPE_MULTI_THREADED,
        __uuidof(ID2D1Factory1),
        &opt,
        reinterpret_cast<void**>(m_d2dFactory1.GetAddressOf()));
    if (SUCCEEDED(hr) && m_d2dFactory1) {
        m_d2dFactory = m_d2dFactory1;
    } else {
        hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, opt, m_d2dFactory.GetAddressOf());
    }
    if (SUCCEEDED(hr) && m_d2dFactory) {
        DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED,
            __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())
        );
        D2D1_STROKE_STYLE_PROPERTIES strokeProps = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND, 10.0f, D2D1_DASH_STYLE_SOLID, 0.0f
        );
        m_d2dFactory->CreateStrokeStyle(strokeProps, nullptr, 0, m_strokeStyle.GetAddressOf());
    }

    m_renderThreadId.store(GetCurrentThreadId(), std::memory_order_release);
    if (!createOverlayWindow(m_hInstance)) {
        m_renderThreadId.store(0, std::memory_order_release);
        LOG_ERROR("渲染线程创建手势覆盖层窗口失败");
        if (readyEvent) SetEvent(readyEvent);
        return;
    }

    // 惰性硬件合成管线：冷启动不急切创建 D3D11/DComp 设备（直省 ~48MB PrivateCommit、~15 驱动线程与共享显存），
    // 首次真正划动手势或展示提示时按需构建，闲置超时后彻底释放。

    if (readyEvent) {
        SetEvent(readyEvent);
    }

    static constexpr auto kIdleSurfaceReleaseDelay = std::chrono::seconds(15);
    const std::unique_ptr<void, decltype(&CloseHandle)> lowMemoryEvent(
        tools3000::core::WinUtils::createLowMemoryNotification(), &CloseHandle);
    std::chrono::steady_clock::time_point idleSurfaceSince{};
    std::chrono::steady_clock::time_point idleCompositorSince{};

    while (!stopToken.stop_requested()) {
        const bool isFading = m_fading.load(std::memory_order_relaxed);
        const bool pendingControl = m_hideRequested.load(std::memory_order_acquire) ||
                                    m_dismissPrevious.load(std::memory_order_acquire) ||
                                    m_idleSurfaceReleaseRequested.load(std::memory_order_acquire);
        const bool bannerStaticIdle =
            m_screenRecordBannerActive.load(std::memory_order_acquire) &&
            m_screenRecordBannerPresented.load(std::memory_order_acquire) &&
            !isFading &&
            !pendingControl &&
            m_pointQueue.empty() &&
            !m_renderRequested.load(std::memory_order_acquire) &&
            !m_strokeSurfaceLive.load(std::memory_order_acquire);
        const bool activeDraw = (!bannerStaticIdle && m_wantVisible.load(std::memory_order_relaxed)) ||
                                (!m_pointQueue.empty()) ||
                                m_renderRequested.load(std::memory_order_relaxed) ||
                                pendingControl;

        // 1. 同步节拍器状态
        if (isFading) {
            if (!m_pacer.isFading()) {
                m_pacer.beginFadeout(0);
            }
        } else if (activeDraw) {
            if (!m_pacer.isActive()) {
                m_pacer.beginStroke();
            }
        } else {
            if (!m_pacer.isIdle()) {
                m_pacer.setIdle();
            }
        }

        // F13: 活跃状态与休眠状态转换控制（双重校验防丢失唤醒）
        if (m_pacer.isIdle()) {
            m_renderLoopActive.store(false, std::memory_order_release);

            // 双重检验：如果在置 false 之前有新点推入、请求渲染或收到隐藏/释放控制指令，立即取消休眠
            const bool bannerStillStatic =
                m_screenRecordBannerActive.load(std::memory_order_acquire) &&
                m_screenRecordBannerPresented.load(std::memory_order_acquire) &&
                !m_strokeSurfaceLive.load(std::memory_order_acquire);
            if (!m_pointQueue.empty() ||
                (!bannerStillStatic && m_wantVisible.load(std::memory_order_acquire)) ||
                m_renderRequested.load(std::memory_order_acquire) ||
                m_fading.load(std::memory_order_acquire) ||
                m_hideRequested.load(std::memory_order_acquire) ||
                m_dismissPrevious.load(std::memory_order_acquire) ||
                m_idleSurfaceReleaseRequested.load(std::memory_order_acquire)) {
                m_renderLoopActive.store(true, std::memory_order_release);
                if (m_fading.load(std::memory_order_relaxed)) {
                    m_pacer.beginFadeout(0);
                } else {
                    m_pacer.beginStroke();
                }
            }
        } else {
            m_renderLoopActive.store(true, std::memory_order_release);
        }

        // 2. 节拍等待与硬件锁步 (Idle 0% CPU 挂起 + 15s 回收表面 + 分级闲置彻底释放 D3D11/DComp 设备)
        bool readyToPresent = false;
        if (m_pacer.isIdle()) {
            mmcss.leave();
            setHighResTimerPeriod(false);
            DWORD waitMs = INFINITE;
            HANDLE idleHandles[2]{};
            DWORD idleHandleCount = 0;
            if (m_wakeEvent) idleHandles[idleHandleCount++] = m_wakeEvent;
            const auto now = std::chrono::steady_clock::now();
            const bool bannerHolding = m_screenRecordBannerActive.load(std::memory_order_acquire);
            if (!bannerHolding && m_hasAllocatedSurfaces.load(std::memory_order_acquire)) {
                if (idleSurfaceSince == std::chrono::steady_clock::time_point{}) {
                    idleSurfaceSince = now;
                }
                const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - idleSurfaceSince);
                const auto limitMs = std::chrono::duration_cast<std::chrono::milliseconds>(kIdleSurfaceReleaseDelay);
                if (elapsedMs >= limitMs) {
                    bool released = false;
                    {
                        std::lock_guard renderLock(m_renderMutex);
                        if (m_pointQueue.empty() &&
                            !m_screenRecordBannerActive.load(std::memory_order_acquire) &&
                            !m_wantVisible.load(std::memory_order_acquire) &&
                            !m_fading.load(std::memory_order_acquire)) {
                            releaseIdleSurfacesLocked();
                            released = true;
                        }
                    }
                    idleSurfaceSince = {};
                    if (released) {
                        LOG_DEBUG("GestureTrailOverlay: released idle full-screen DComp/GDI surfaces and trimmed DXGI memory");
                    }
                } else {
                    const DWORD rem = static_cast<DWORD>((std::max<int64_t>)(1000, (limitMs - elapsedMs).count()));
                    waitMs = (std::min)(waitMs, rem);
                }
            } else {
                idleSurfaceSince = {};
            }

            if (!bannerHolding && m_compositorReadyAtomic.load(std::memory_order_acquire)) {
                if (idleCompositorSince == std::chrono::steady_clock::time_point{}) {
                    idleCompositorSince = now;
                }
                const auto elapsedCompMs = std::chrono::duration_cast<std::chrono::milliseconds>(now - idleCompositorSince);
                // 只在空闲且设备存在时等待压力通知，避免持续低内存时反复唤醒。
                const DWORD pressure = lowMemoryEvent ? WaitForSingleObject(lowMemoryEvent.get(), 0) : WAIT_FAILED;
                const auto compLimitMs = std::chrono::milliseconds(gestureDeviceIdleBudgetMs(
                    tools3000::core::currentAdaptiveResourceBudgets().overlayCompositorIdleReleaseMs,
                    pressure == WAIT_TIMEOUT, pressure == WAIT_OBJECT_0));
                if (elapsedCompMs >= compLimitMs) {
                    bool compReleased = false;
                    {
                        std::lock_guard renderLock(m_renderMutex);
                        if (m_pointQueue.empty() &&
                            !m_screenRecordBannerActive.load(std::memory_order_acquire) &&
                            !m_wantVisible.load(std::memory_order_acquire) &&
                            !m_fading.load(std::memory_order_acquire)) {
                            releaseIdleSurfacesLocked();
                            releaseCompositorLocked();
                            compReleased = true;
                        }
                    }
                    idleCompositorSince = {};
                    idleSurfaceSince = {};
                    if (compReleased) {
                        LOG_DEBUG("GestureTrailOverlay: released idle D3D11/D2D/DComp compositor, lowMemory={}",
                                  pressure == WAIT_OBJECT_0);
                    }
                } else {
                    if (pressure == WAIT_TIMEOUT) idleHandles[idleHandleCount++] = lowMemoryEvent.get();
                    const DWORD remComp = static_cast<DWORD>((std::max<int64_t>)(1000, (compLimitMs - elapsedCompMs).count()));
                    waitMs = (std::min)(waitMs, remComp);
                }
            } else {
                idleCompositorSince = {};
            }

            if (m_displayChangePending.load(std::memory_order_acquire)) {
                waitMs = 0;
            }

            MsgWaitForMultipleObjectsEx(
                idleHandleCount,
                idleHandles,
                waitMs,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE
            );
            m_wakeRender.store(false, std::memory_order_relaxed);
            if (!m_pointQueue.empty() ||
                m_renderRequested.load(std::memory_order_acquire) ||
                (!m_screenRecordBannerActive.load(std::memory_order_acquire) && m_wantVisible.load(std::memory_order_relaxed)) ||
                m_fading.load(std::memory_order_relaxed)) {
                idleSurfaceSince = {};
                idleCompositorSince = {};
                m_renderLoopActive.store(true, std::memory_order_release);
            }
        } else {
            idleSurfaceSince = {};
            idleCompositorSince = {};
            mmcss.enter();
            setHighResTimerPeriod(true);
            readyToPresent = m_pacer.waitOrPace(m_wakeEvent);
            m_wakeRender.store(false, std::memory_order_relaxed);
        }

        if (stopToken.stop_requested()) break;

        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_QUIT) {
                return;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        if (m_displayChangePending.exchange(false, std::memory_order_acq_rel)) {
            handleDisplayChange();
        }

        if (m_zOrderYieldRequested.exchange(false, std::memory_order_acq_rel)) {
            // DirectComposition 管线下 m_hwnd 为 WS_EX_TRANSPARENT | WS_EX_NOACTIVATE 且选窗逻辑自动穿透跳过，
            // 保持 HWND_TOPMOST 避免全屏覆盖层降入普通窗口 Z 序层引发合成闪烁
            if (!m_compositorReady && m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
                SetWindowPos(m_hwnd, HWND_NOTOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }

        if (m_zOrderRaiseRequested.exchange(false, std::memory_order_acq_rel)) {
            if (m_hwnd && IsWindow(m_hwnd) && IsWindowVisible(m_hwnd)) {
                SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
        }

        if (m_hideRequested.exchange(false, std::memory_order_acq_rel)) {
            const uint64_t hideEpoch = m_hideEpoch.load(std::memory_order_acquire);
            if (hideEpoch == m_trailEpoch.load(std::memory_order_acquire)) {
                applyHideOverlayState(hideEpoch);
                if (!m_idleSurfaceReleaseRequested.load(std::memory_order_acquire)) {
                    continue;
                }
            }
        }

        if (m_idleSurfaceReleaseRequested.exchange(false, std::memory_order_acq_rel)) {
            {
                std::lock_guard renderLock(m_renderMutex);
                if (m_pointQueue.empty() &&
                    !m_wantVisible.load(std::memory_order_acquire) &&
                    !m_fading.load(std::memory_order_acquire)) {
                    releaseIdleSurfacesLocked();
                }
            }
            idleSurfaceSince = {};
            m_idleSurfaceReleaseGen.fetch_add(1, std::memory_order_release);
            continue;
        }

        if (m_dismissPrevious.exchange(false, std::memory_order_acq_rel)) {
            if (!m_wantVisible.load(std::memory_order_relaxed) &&
                !m_fading.load(std::memory_order_relaxed) &&
                m_hideEpoch.load(std::memory_order_acquire) == m_trailEpoch.load(std::memory_order_acquire)) {
                {
                    std::lock_guard renderLock(m_renderMutex);
                    clearCanvasLocked();
                }
                if (m_hwnd) ShowWindow(m_hwnd, SW_HIDE);
                hideToastWindow();
                m_visible.store(false, std::memory_order_relaxed);
            }
        }

        m_renderRequested.store(false, std::memory_order_relaxed);

        bool fading = m_fading.load(std::memory_order_acquire);
        if (fading) {
            const uint64_t currentEpoch = m_trailEpoch.load(std::memory_order_acquire);
            const uint64_t fadeEpoch = m_fadeEpoch.load(std::memory_order_acquire);
            if (currentEpoch != fadeEpoch) {
                // 新手势已开始并打断了上一笔淡出，绝不隐藏窗口或释放资源
                m_fading.store(false, std::memory_order_relaxed);
                m_fadeClockStarted.store(false, std::memory_order_relaxed);
                fading = false;
            } else {
                DWORD holdMs = 150;
                DWORD fadeMs = 180;
                if (m_standaloneToastMode.load(std::memory_order_acquire)) {
                    holdMs = m_standaloneToastHoldMs.load(std::memory_order_relaxed);
                    fadeMs = 160;
                } else if (m_excessiveFade.load(std::memory_order_acquire)) {
                    holdMs = kGestureSpeechlessFadeHoldMs;
                    fadeMs = kGestureSpeechlessFadeOutMs;
                } else {
                    std::lock_guard renderLock(m_renderMutex);
                    holdMs = static_cast<DWORD>(std::clamp(m_style.fadeHoldMs, 0.0f, 5000.0f));
                    fadeMs = static_cast<DWORD>(std::clamp(m_style.fadeOutMs, 16.0f, 5000.0f));
                }
                const bool clockStarted = m_fadeClockStarted.load(std::memory_order_acquire);
                const DWORD elapsed = clockStarted
                    ? (GetTickCount() - m_fadeStartTick.load(std::memory_order_relaxed))
                    : 0;
                if (gestureFadeShouldFinish(clockStarted, elapsed, holdMs, fadeMs)) {
                    if (m_trailEpoch.load(std::memory_order_acquire) != m_fadeEpoch.load(std::memory_order_acquire)) {
                        m_fading.store(false, std::memory_order_relaxed);
                        m_standaloneToastMode.store(false, std::memory_order_release);
                        m_fadeClockStarted.store(false, std::memory_order_relaxed);
                        fading = false;
                    } else {
                        m_fading.store(false, std::memory_order_relaxed);
                        m_standaloneToastMode.store(false, std::memory_order_release);
                        m_fadeClockStarted.store(false, std::memory_order_relaxed);
                        m_fadeAlpha.store(0.0f, std::memory_order_relaxed);
                        m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
                        {
                            std::lock_guard trailLock(m_trailMutex);
                            m_points.clear();
                            m_resultText.clear();
                            m_smoothPathGeometry.Reset();
    m_cachedPathPointCount = 0;
                        }
                        m_isRecognized.store(false, std::memory_order_relaxed);
                        m_wantVisible.store(false, std::memory_order_relaxed);
                        m_strokeSurfaceLive.store(false, std::memory_order_relaxed);
                        {
                            std::lock_guard renderLock(m_renderMutex);
                            clearCanvasLocked();
                            resetVisualOpacityLocked();
                        }
                        if (m_hwnd) ShowWindow(m_hwnd, SW_HIDE);
                        hideToastWindow();
                        m_visible.store(false, std::memory_order_relaxed);
                        m_pacer.setIdle();
                        m_renderLoopActive.store(false, std::memory_order_release);
                        continue;
                    }
                } else {
                    const float fadeAlpha = gestureFadeAlpha(clockStarted, elapsed, holdMs, fadeMs);
                    m_fadeAlpha.store(fadeAlpha, std::memory_order_relaxed);
                    const bool isSuccess = m_isRecognized.load(std::memory_order_relaxed);

                    if (m_compositorReady && m_dcompDevice && m_trailDcompVisual) {
                        static thread_local bool s_dcompPostPulseBaked = false;
                        static thread_local uint64_t s_dcompBakedEpoch = 0;
                        if (!clockStarted || s_dcompBakedEpoch != fadeEpoch) {
                            s_dcompPostPulseBaked = false;
                            s_dcompBakedEpoch = fadeEpoch;
                        }

                        const bool standaloneNow = m_standaloneToastMode.load(std::memory_order_acquire);
                        const float pulse = standaloneNow
                            ? 0.0f
                            : gestureSuccessPulseIntensity(true, isSuccess, clockStarted, elapsed);
                        if (!clockStarted || (!standaloneNow && isSuccess && elapsed < 190u)) {
                            // 前 190ms 成功高光脉冲期：逐帧更新脉冲强度与硬件不透明度，保留流光收缩回落质感
                            m_pulseIntensity.store(pulse, std::memory_order_relaxed);
                            const bool presented = render();
                            if (!clockStarted && !presented) {
                                // 首帧无法呈现时立即退出淡出循环，防止僵死残留
                                m_fading.store(false, std::memory_order_relaxed);
                                m_standaloneToastMode.store(false, std::memory_order_release);
                                m_fadeClockStarted.store(false, std::memory_order_relaxed);
                                m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
                                applyHideOverlayState(fadeEpoch);
                                m_pacer.setIdle();
                                m_renderLoopActive.store(false, std::memory_order_release);
                                continue;
                            }
                            {
                                std::lock_guard renderLock(m_renderMutex);
                                applyVisualOpacityLocked(fadeAlpha);
                            }
                            if (!clockStarted && presented) {
                                m_fadeStartTick.store(GetTickCount(), std::memory_order_relaxed);
                                m_fadeClockStarted.store(true, std::memory_order_release);
                                if (standaloneNow) {
                                    s_dcompPostPulseBaked = true;
                                }
                            }
                            m_pacer.advanceDeadline();
                        } else {
                            if (!s_dcompPostPulseBaked) {
                                // 190ms 脉冲结束后固化一帧无脉冲底图，随后切入零重绘纯硬件 Opacity 淡出
                                m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
                                render();
                                s_dcompPostPulseBaked = true;
                            }
                            {
                                std::lock_guard renderLock(m_renderMutex);
                                applyVisualOpacityLocked(fadeAlpha);
                            }
                            m_pacer.advanceDeadline();
                        }
                    } else {
                        m_pulseIntensity.store(gestureSuccessPulseIntensity(true, isSuccess, clockStarted, elapsed), std::memory_order_relaxed);
                        const bool presented = render();
                        if (presented) {
                            if (!clockStarted) {
                                m_fadeStartTick.store(GetTickCount(), std::memory_order_relaxed);
                                m_fadeClockStarted.store(true, std::memory_order_release);
                            }
                            m_pacer.advanceDeadline();
                        } else {
                            // 无法呈现帧（如无轨迹点或表面失效），立即结束淡出并隐藏覆盖层，杜绝死循环与窗口残留
                            m_fading.store(false, std::memory_order_relaxed);
                            m_fadeClockStarted.store(false, std::memory_order_relaxed);
                            m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
                            applyHideOverlayState(fadeEpoch);
                            m_pacer.setIdle();
                            m_renderLoopActive.store(false, std::memory_order_release);
                            continue;
                        }
                    }
                    continue;
                }
            }
        }

        if (!fading && (m_visible.load(std::memory_order_relaxed) ||
                        m_wantVisible.load(std::memory_order_relaxed))) {
            if (readyToPresent) {
                m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
                render();
                m_pacer.advanceDeadline();
            }
        }
    }

    // 渲染线程销毁自身持有的所有 HWND 与 DirectComposition 资源
    m_renderThreadId.store(0, std::memory_order_release);
    m_hideSyncCv.notify_all();
    setHighResTimerPeriod(false);
    if (m_hwnd) {
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
    }
    if (m_helperOwnerHwnd) {
        DestroyWindow(m_helperOwnerHwnd);
        m_helperOwnerHwnd = nullptr;
    }
    releaseCompositorLocked();
}

// ─────────────────────────────────────────────────────────────────────────────
// 轨迹操作：避免同步 I/O；实际耗时应通过 PerformanceMonitor 在目标设备上测量。
// ─────────────────────────────────────────────────────────────────────────────

void GestureTrailOverlay::beginTrail() {
    raiseZOrderForDraw();
    m_trailEpoch.fetch_add(1, std::memory_order_acq_rel);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_excessiveFade.store(false, std::memory_order_release);
    m_hideRequested.store(false, std::memory_order_release);
    m_wantVisible.store(false, std::memory_order_release);
    m_strokeSurfaceLive.store(false, std::memory_order_release);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_lastWakeTick.store(0, std::memory_order_release);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    // 节拍器状态由专用渲染循环根据活跃绘制状态机统一驱动，消除跨线程直接调用
    m_pointQueue.clear();
    {
        std::lock_guard lock(m_trailMutex);
        m_points.clear();
        m_resultText.clear();
        m_smoothPathGeometry.Reset();
    m_cachedPathPointCount = 0;
    }

    const bool bannerActive = m_screenRecordBannerActive.load(std::memory_order_acquire);
    m_isRecognized.store(bannerActive, std::memory_order_relaxed);
    if (bannerActive) {
        m_wantVisible.store(true, std::memory_order_release);
        m_screenRecordBannerPresented.store(false, std::memory_order_release);
        m_renderRequested.store(true, std::memory_order_release);
    }
    m_themeDirty.store(true, std::memory_order_release);
    m_dismissPrevious.store(false, std::memory_order_release);
    // 标记渲染线程在新笔划首帧前重置 Visual Opacity 并清理上一笔残留脏区域，
    // 彻底消除 WH_MOUSE_LL 钩子线程与渲染线程的 m_renderMutex 锁争用及跨线程 DComp 表面访问
    m_strokeResetPending.store(true, std::memory_order_release);

    wakeRender();
}

void GestureTrailOverlay::addPoint(float x, float y) {
    m_pointQueue.push(TrailPoint{x, y, GetTickCount()});

    const bool loopActive = m_renderLoopActive.load(std::memory_order_acquire);
    if (gestureShouldWakeRenderImmediately(m_hwnd != nullptr, loopActive)) {
        m_fading.store(false, std::memory_order_release);
        m_fadeAlpha = 1.0f;
        m_wantVisible.store(true, std::memory_order_release);
        m_renderRequested.store(true, std::memory_order_release);
        // 极致零延迟：点位推入后立即唤醒渲染线程，彻底根除 Windows GetTickCount 15.6ms 粗粒度时钟带来的轨迹跟手延迟
        wakeRender();
    } else {
        // F13 唤醒合并：渲染循环已处于活跃节流周期中，只需标记状态，免除每秒 1000 次内核事件唤醒风暴
        m_fading.store(false, std::memory_order_release);
        m_fadeAlpha = 1.0f;
        m_wantVisible.store(true, std::memory_order_release);
        m_renderRequested.store(true, std::memory_order_release);
    }
}

void GestureTrailOverlay::setLiveAction(const std::string& actionText) {
    const bool bannerActive = m_screenRecordBannerActive.load(std::memory_order_acquire);
    const bool showHint = bannerActive || m_showActionHint.load(std::memory_order_acquire);
    const bool isExcessive = isGestureSpeechlessMarker(actionText);
    const std::string effectiveText = (showHint || isExcessive) ? actionText : std::string();
    bool changed = false;
    {
        std::lock_guard lock(m_trailMutex);
        if (m_resultText != effectiveText) {
            m_resultText = effectiveText;
            changed = true;
        }
    }
    if (!effectiveText.empty()) {
        // 关闭轨迹线仅保留动作提示文字时，由实时动作文本主动激活覆盖层渲染
        m_fading.store(false, std::memory_order_release);
        m_fadeAlpha.store(1.0f, std::memory_order_release);
        m_wantVisible.store(true, std::memory_order_release);
        if (bannerActive) {
            m_screenRecordBannerPresented.store(false, std::memory_order_release);
        }
        if (changed || !m_visible.load(std::memory_order_relaxed)) {
            m_renderRequested.store(true, std::memory_order_release);
            wakeRender();
        }
    } else if (changed && (bannerActive ||
                           m_visible.load(std::memory_order_relaxed) ||
                           m_wantVisible.load(std::memory_order_relaxed))) {
        if (bannerActive) {
            m_screenRecordBannerPresented.store(false, std::memory_order_release);
        }
        m_renderRequested.store(true, std::memory_order_release);
        wakeRender();
    }
}

void GestureTrailOverlay::setRecognized(bool recognized) {
    // 若当前正处于手势松手命中淡出期，锁定最终呈现结果，严禁被并发调用篡改或清空
    if (m_fading.load(std::memory_order_acquire)) {
        return;
    }
    if (m_isRecognized.exchange(recognized) != recognized) {
        if (!recognized) {
            std::lock_guard lock(m_trailMutex);
            if (!isGestureSpeechlessMarker(m_resultText)) {
                m_resultText.clear();
            }
        }
        if (m_visible.load(std::memory_order_relaxed) ||
            m_wantVisible.load(std::memory_order_relaxed)) {
            m_renderRequested.store(true, std::memory_order_release);
            wakeRender();
        }
    }
}

void GestureTrailOverlay::endTrail(const std::string& resultText) {
    const bool showHint = m_showActionHint.load(std::memory_order_acquire);
    const bool fadeEnabled = m_fadeEnabled.load(std::memory_order_acquire);
    const bool drawLine = m_drawTrailLine.load(std::memory_order_acquire);
    const bool isExcessive = isGestureSpeechlessMarker(resultText);
    const std::string effectiveResultText = (showHint || isExcessive) ? resultText : std::string();

    bool hasPoints = false;
    bool hasResultText = false;
    size_t overlayPoints = 0;
    {
        std::lock_guard lock(m_trailMutex);
        if (!showHint && !isExcessive) {
            m_resultText.clear();
        } else if (!effectiveResultText.empty()) {
            m_resultText = effectiveResultText;
        }
        TrailPoint drainedPt;
        while (m_pointQueue.pop(drainedPt)) {
            if (!m_points.empty()) {
                float dx = drainedPt.x - m_points.back().x;
                float dy = drainedPt.y - m_points.back().y;
                const float minimumDelta = (m_points.size() > 120u) ? 2.5f : 1.0f;
                if (dx * dx + dy * dy < minimumDelta * minimumDelta) continue;
            }
            if (m_points.size() < kMaxOverlayTrailPoints) {
                m_points.push_back(drainedPt);
            } else {
                m_points.back() = drainedPt;
            }
        }
        hasPoints = !m_points.empty();
        hasResultText = !m_resultText.empty();
        overlayPoints = m_points.size();
    }
    LOG_DEBUG("手势轨迹结束: overlayPoints={}, label={}", overlayPoints, effectiveResultText);
    // 松手时才命中的短手势（如 U=关闭窗口）过程中方向可能没变过，
    // live setRecognized(true) 没走到：即便关闭动作提示文字，轨迹仍应保留命中主题色。
    const bool recognizedResult = !resultText.empty() && !isExcessive;
    if (recognizedResult) {
        m_isRecognized.store(true, std::memory_order_relaxed);
    }
    if (!effectiveResultText.empty() && !isExcessive) {
        // endTrail may run on the low-level mouse-hook path. Do not synchronously
        // call a window API here; hand the accessibility update to the HWND's
        // owning thread instead.
        if (m_hwnd) {
            PostMessageW(m_hwnd, WM_GESTURE_ACCESSIBILITY_RESULT, 0, 0);
        }
    }
    if (!fadeEnabled && !isExcessive) {
        // 用户关闭手势结束渐隐效果：松手立即 0ms 瞬消画布与提示胶囊，彻底消除视觉拖尾
        hide();
        return;
    }
    const bool hasVisualContent = isExcessive || (drawLine && hasPoints) || (showHint && hasResultText);
    if (hasVisualContent) {
        m_wantVisible.store(true, std::memory_order_release);
    } else {
        // 无轨迹点且无提示文字（如纯滚轮手势），立即隐藏覆盖层表面，绝不进入僵死淡出循环
        hide();
        return;
    }
    m_excessiveFade.store(isExcessive, std::memory_order_release);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_fadeEpoch.store(m_trailEpoch.load(std::memory_order_acquire), std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_fadeStartTick.store(0, std::memory_order_relaxed);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(recognizedResult ? 1.0f : 0.0f, std::memory_order_release);
    m_fading.store(true, std::memory_order_release);
    m_renderRequested.store(true, std::memory_order_release);
    // 节拍器状态由专用渲染循环根据 m_fading 状态机统一驱动进入 Fadeout 态
    wakeRender();
}

void GestureTrailOverlay::showStandaloneToast(const std::string& text, DWORD holdMs) {
    if (text.empty() || !m_hwnd) return;
    raiseZOrderForDraw();
    const uint64_t epoch = m_trailEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_screenRecordBannerActive.store(false, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    m_hideRequested.store(false, std::memory_order_release);
    m_pointQueue.clear();
    {
        std::lock_guard lock(m_trailMutex);
        m_points.clear();
        m_resultText = text;
        m_screenRecordBannerText.clear();
        m_smoothPathGeometry.Reset();
        m_cachedPathPointCount = 0;
    }
    m_isRecognized.store(true, std::memory_order_release);
    m_standaloneToastHoldMs.store(std::clamp<DWORD>(holdMs, 150, 3000), std::memory_order_release);
    m_standaloneToastMode.store(true, std::memory_order_release);
    m_fadeEpoch.store(epoch, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_fadeStartTick.store(0, std::memory_order_relaxed);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_wantVisible.store(true, std::memory_order_release);
    m_fading.store(true, std::memory_order_release);
    m_renderRequested.store(true, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::setScreenRecordBanner(const std::string& bannerText) {
    if (bannerText.empty()) {
        m_screenRecordBannerActive.store(false, std::memory_order_release);
        m_screenRecordBannerPresented.store(false, std::memory_order_release);
        {
            std::lock_guard lock(m_trailMutex);
            m_screenRecordBannerText.clear();
        }
        hide();
        return;
    }
    if (!m_hwnd) return;
    raiseZOrderForDraw();
    m_trailEpoch.fetch_add(1, std::memory_order_acq_rel);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_excessiveFade.store(false, std::memory_order_release);
    m_hideRequested.store(false, std::memory_order_release);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_strokeSurfaceLive.store(false, std::memory_order_release);
    m_pointQueue.clear();
    {
        std::lock_guard lock(m_trailMutex);
        m_points.clear();
        m_resultText.clear();
        m_screenRecordBannerText = bannerText;
        m_smoothPathGeometry.Reset();
        m_cachedPathPointCount = 0;
    }
    m_isRecognized.store(true, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    m_screenRecordBannerActive.store(true, std::memory_order_release);
    m_themeDirty.store(true, std::memory_order_release);
    m_dismissPrevious.store(false, std::memory_order_release);
    m_strokeResetPending.store(true, std::memory_order_release);
    m_wantVisible.store(true, std::memory_order_release);
    m_renderRequested.store(true, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::finishScreenRecordBanner(const std::string& capturedLabel) {
    m_screenRecordBannerActive.store(false, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    bool hasPoints = false;
    {
        std::lock_guard lock(m_trailMutex);
        m_screenRecordBannerText.clear();
        hasPoints = !m_points.empty() || !m_pointQueue.empty();
    }
    if (capturedLabel.empty() || !m_hwnd) {
        hide();
        return;
    }
    if (hasPoints && m_fadeEnabled.load(std::memory_order_acquire) &&
        m_drawTrailLine.load(std::memory_order_acquire) &&
        m_showActionHint.load(std::memory_order_acquire)) {
        endTrail(capturedLabel);
        return;
    }
    showStandaloneToast(capturedLabel, 480);
}

void GestureTrailOverlay::clearTrailForScreenRecord() {
    if (!m_screenRecordBannerActive.load(std::memory_order_acquire)) {
        hide();
        return;
    }
    m_trailEpoch.fetch_add(1, std::memory_order_acq_rel);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_strokeSurfaceLive.store(false, std::memory_order_release);
    m_pointQueue.clear();
    {
        std::lock_guard lock(m_trailMutex);
        m_points.clear();
        m_resultText.clear();
        m_smoothPathGeometry.Reset();
        m_cachedPathPointCount = 0;
    }
    m_isRecognized.store(true, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    m_strokeResetPending.store(true, std::memory_order_release);
    m_wantVisible.store(true, std::memory_order_release);
    m_renderRequested.store(true, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::hide() {
    const uint64_t epoch = m_trailEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_hideEpoch.store(epoch, std::memory_order_release);
    m_screenRecordBannerActive.store(false, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_excessiveFade.store(false, std::memory_order_release);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_wantVisible.store(false, std::memory_order_release);
    m_visible.store(false, std::memory_order_release);
    m_renderRequested.store(false, std::memory_order_release);
    m_hideRequested.store(true, std::memory_order_release);
    // 节拍器状态由专用渲染循环处理 hide 后安全归入 Idle 态并重置活跃标志
    wakeRender();
}

void GestureTrailOverlay::hideImmediateAndSync(DWORD timeoutMs) {
    const uint64_t epoch = m_trailEpoch.fetch_add(1, std::memory_order_acq_rel) + 1;
    m_hideEpoch.store(epoch, std::memory_order_release);
    m_screenRecordBannerActive.store(false, std::memory_order_release);
    m_screenRecordBannerPresented.store(false, std::memory_order_release);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_excessiveFade.store(false, std::memory_order_release);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_wantVisible.store(false, std::memory_order_release);
    m_visible.store(false, std::memory_order_release);
    m_renderRequested.store(false, std::memory_order_release);
    m_hideRequested.store(true, std::memory_order_release);
    wakeRender();

    const DWORD curTid = GetCurrentThreadId();
    const DWORD renderTid = m_renderThreadId.load(std::memory_order_acquire);
    const bool canWaitRenderThread = m_renderThread.joinable() && (renderTid != 0) && (curTid != renderTid);
    if (canWaitRenderThread && timeoutMs > 0) {
        std::unique_lock lock(m_hideSyncMutex);
        m_hideSyncCv.wait_for(lock, std::chrono::milliseconds(timeoutMs), [this, epoch]() {
            return m_appliedHideEpoch >= epoch;
        });
    }
    // 等待 DWM 合成提交一帧完全干净的桌面缓冲，确保紧随其后的 BitBlt/DXGI 抓屏零轨迹残影
    if (m_hwnd && IsWindow(m_hwnd)) {
        DwmFlush();
    }
}

void GestureTrailOverlay::yieldZOrderForInput() {
    m_zOrderYieldRequested.store(true, std::memory_order_release);
    m_zOrderYielded.store(true, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::raiseZOrderForDraw() {
    m_zOrderRaiseRequested.store(true, std::memory_order_release);
    m_zOrderYielded.store(false, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::applyHideOverlayState(uint64_t expectedEpoch) {
    auto isStale = [this, expectedEpoch]() noexcept {
        return m_trailEpoch.load(std::memory_order_acquire) != expectedEpoch;
    };
    if (isStale()) {
        return;
    }
    m_visible.store(false, std::memory_order_release);
    m_wantVisible.store(false, std::memory_order_release);
    m_standaloneToastMode.store(false, std::memory_order_release);
    m_fading.store(false, std::memory_order_release);
    m_fadeClockStarted.store(false, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    {
        std::lock_guard lock{m_renderMutex};
        if (isStale()) return;
        clearCanvasLocked();
        // 保持全屏 DComp 表面在 30s 活跃期内常驻显存，闲置满 30s 后由 renderLoop 自动回收
    }
    if (isStale()) return;
    if (m_hwnd) {
        ShowWindow(m_hwnd, SW_HIDE);
    }
    hideToastWindow();
    if (isStale()) return;
    {
        std::lock_guard lock{m_trailMutex};
        if (isStale()) return;
        m_pointQueue.clear();
        m_points.clear();
        m_resultText.clear();
        m_screenRecordBannerText.clear();
        m_smoothPathGeometry.Reset();
        m_cachedPathPointCount = 0;
    }
    if (isStale()) return;
    m_isRecognized.store(false);
    m_fadeAlpha.store(1.0f, std::memory_order_release);
    m_pulseIntensity.store(0.0f, std::memory_order_release);
    m_strokeSurfaceLive.store(false, std::memory_order_relaxed);
    if (!m_compositorReady) {
        releaseD2DResources();
        m_width = 0;
        m_height = 0;
    }
    {
        std::lock_guard lock(m_hideSyncMutex);
        if (expectedEpoch > m_appliedHideEpoch) {
            m_appliedHideEpoch = expectedEpoch;
        }
    }
    m_hideSyncCv.notify_all();
}

bool GestureTrailOverlay::recreateBitmapLocked(int x, int y, int width, int height) {
    if (width <= 0 || height <= 0 || !m_hwnd) return false;

    HDC hdcScreen = GetDC(nullptr);
    if (!hdcScreen) return false;
    if (!m_memoryDC) {
        m_memoryDC = CreateCompatibleDC(hdcScreen);
    }

    BITMAPINFO bmi{};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP bmp = CreateDIBSection(hdcScreen, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    ReleaseDC(nullptr, hdcScreen);
    if (!m_memoryDC || !bmp || !bits) {
        if (bmp) DeleteObject(bmp);
        return false;
    }
    std::memset(bits, 0, static_cast<size_t>(width * 4 * height));

    HBITMAP selected = static_cast<HBITMAP>(SelectObject(m_memoryDC, bmp));
    if (m_memoryBitmap && selected == m_memoryBitmap) {
        DeleteObject(m_memoryBitmap);
    } else if (selected && selected != HGDI_ERROR && !m_oldBitmap) {
        m_oldBitmap = selected;
    }
    m_memoryBitmap = bmp;
    m_memoryBits = bits;
    m_memoryPitch = width * 4;
    m_originX = x;
    m_originY = y;
    m_width = width;
    m_height = height;
    m_hasAllocatedSurfaces.store(true, std::memory_order_release);

    if (m_renderTarget) {
        m_renderTarget.Reset();
        m_lineBrush.Reset();
        m_glowBrush.Reset();
        m_greyLineBrush.Reset();
        m_greyGlowBrush.Reset();
        m_headCoreBrush.Reset();
        m_outlineBrush.Reset();
    }
    LOG_DEBUG("手势轨迹表面重建: {}x{} at ({},{})", width, height, x, y);
    return true;
}

bool GestureTrailOverlay::presentLayeredLocked(HWND hwnd, HDC memDC, int x, int y,
                                               int width, int height,
                                               bool& outNeedLayeredShow) {
    if (!hwnd || !memDC || width <= 0 || height <= 0) return false;
    HDC hdcScreen = GetDC(nullptr);
    if (!hdcScreen) return false;
    POINT ptSrc = {0, 0};
    POINT ptWin = {x, y};
    SIZE size = {width, height};
    BLENDFUNCTION blend = {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
    const BOOL ok = UpdateLayeredWindow(
        hwnd, hdcScreen, &ptWin, &size, memDC, &ptSrc, 0, &blend, ULW_ALPHA);
    const DWORD err = ok ? 0 : GetLastError();
    ReleaseDC(nullptr, hdcScreen);
    if (!ok) {
        LOG_WARN("手势覆盖层提交失败: {}x{} error={}", width, height, err);
        return false;
    }
    outNeedLayeredShow = true;
    return true;
}

void GestureTrailOverlay::presentLayeredShowUnlocked(HWND hwnd) {
    if (!hwnd || !IsWindow(hwnd)) return;
    // HWND_BOTTOM 沉底后 WS_EX_TOPMOST 位经常还在，旧逻辑会跳过插队，轨迹画在
    // 最大化 Electron / CEF 窗下面。沉底过就必须无条件回到 TOPMOST 组。
    // 严格在释放 m_renderMutex 后调用 SetWindowPos/ShowWindow，避免同步重入 WndProc 触发 EDEADLK。
    const bool yielded = m_zOrderYielded.load(std::memory_order_acquire);
    if (!yielded) {
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0,
                     SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
    if (!IsWindowVisible(hwnd)) {
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    }
}

void GestureTrailOverlay::hideToastWindow() {
    if (m_toastEffectGroup) {
        m_toastEffectGroup->SetOpacity(0.0f);
    }
    if (m_toastDcompVisual) {
        m_toastDcompVisual->SetContent(nullptr);
    }
    m_lastToastOriginX = -9999;
    m_lastToastOriginY = -9999;
    m_lastToastW = 0;
    m_lastToastH = 0;
}

bool GestureTrailOverlay::fitSurface(int left, int top, int right, int bottom,
                                     const std::vector<TrailPoint>& /*points*/,
                                     bool /*isRecognized*/,
                                     bool& alreadyRendered) {
    alreadyRendered = false;
    if (m_virtualW <= 0 || m_virtualH <= 0) {
        m_virtualX = GetSystemMetrics(SM_XVIRTUALSCREEN);
        m_virtualY = GetSystemMetrics(SM_YVIRTUALSCREEN);
        m_virtualW = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CXVIRTUALSCREEN));
        m_virtualH = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CYVIRTUALSCREEN));
        m_originX = m_virtualX;
        m_originY = m_virtualY;
        m_width = m_virtualW;
        m_height = m_virtualH;
    }

    // 1. DirectComposition + 局部滞回 DXGI Flip SwapChain 硬件管线：
    //    视口规划与离屏原子切换统一在 renderTrailAtomicLocked() 内完成，此处不再提前改尺寸或改 Offset。
    if (m_compositorReady && m_dcompDevice && m_trailDcompVisual) {
        alreadyRendered = false;
        return true;
    }

    // 2. GDI 降级管线（调用方已在释放 m_renderMutex 的安全状态下完成 WS_EX_LAYERED 窗口模式切换）
    const int neededW = (std::max)(1, right - left);
    const int neededH = (std::max)(1, bottom - top);
    if (m_strokeSurfaceLive.load(std::memory_order_relaxed)) {
        if (overlaySurfaceContains(left, top, right, bottom,
                                   m_originX, m_originY, m_width, m_height) &&
            m_renderTarget && m_memoryBitmap) {
            return true;
        }

        int expLeft = 0, expTop = 0, expRight = 0, expBottom = 0;
        computeOverlaySurfaceBounds(
            left, top, right, bottom,
            m_originX, m_originY, m_width, m_height,
            true,
            m_virtualX, m_virtualY, m_virtualW, m_virtualH,
            expLeft, expTop, expRight, expBottom);

        const bool ok = recreateBitmapLocked(
            expLeft, expTop, (std::max)(1, expRight - expLeft), (std::max)(1, expBottom - expTop));
        if (ok) m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
        return ok;
    }

    if (overlaySurfaceContains(left, top, right, bottom,
                               m_originX, m_originY, m_width, m_height) &&
        overlayCanReuseSurface(neededW, neededH, m_width, m_height, 4) &&
        m_renderTarget && m_memoryBitmap) {
        m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
        return true;
    }

    int expLeft = 0, expTop = 0, expRight = 0, expBottom = 0;
    computeOverlaySurfaceBounds(
        left, top, right, bottom,
        m_originX, m_originY, m_width, m_height,
        false,
        m_virtualX, m_virtualY, m_virtualW, m_virtualH,
        expLeft, expTop, expRight, expBottom);

    const bool ok = recreateBitmapLocked(expLeft, expTop, (std::max)(1, expRight - expLeft), (std::max)(1, expBottom - expTop));
    if (ok) m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
    return ok;
}

// ─────────────────────────────────────────────────────────────────────────────
// 窗口创建
// ─────────────────────────────────────────────────────────────────────────────

bool GestureTrailOverlay::createOverlayWindow(HINSTANCE hInstance) {
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = 0;
    wc.lpfnWndProc = overlayWndProc;
    wc.hInstance = hInstance;
    wc.lpszClassName = OVERLAY_CLASS;
    RegisterClassExW(&wc);

    // 遵循 FocusAssistAvoidance 与任务栏 Z 序防降级规范：
    // 窗口宽高主动缩减 1 像素 (vw - 1, vh - 1)，物理打破 explorer.exe (CRudeAppManager)
    // 与 SHQueryUserNotificationState 对 rcWindow == rcMonitor 全屏独占窗口的几何匹配，
    // 杜绝手势轨迹弹出时系统将任务栏 (Shell_TrayWnd) 压入 Z 序底层而暴露最大化窗口背后的非最大化窗口。
    m_virtualX = GetSystemMetrics(SM_XVIRTUALSCREEN);
    m_virtualY = GetSystemMetrics(SM_YVIRTUALSCREEN);
    m_virtualW = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CXVIRTUALSCREEN));
    m_virtualH = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CYVIRTUALSCREEN));
    m_originX = m_virtualX;
    m_originY = m_virtualY;
    m_width = m_virtualW;
    m_height = m_virtualH;

    m_helperOwnerHwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        L"STATIC",
        L"Tools3000_GestureTrailHelperOwner",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hInstance, nullptr
    );
    if (m_helperOwnerHwnd) {
        SetPropW(m_helperOwnerHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    }

    // 优先以 WS_EX_NOREDIRECTIONBITMAP 零 GDI 重定向表面创建（4K 屏永久净省 ~30MB 显存）；
    // 若运行于不支持无重定向表面的极老环境，则自动回退传统 WS_EX_LAYERED 分层窗口。
    const DWORD compositorEx = static_cast<DWORD>(normalizeGestureCompositorOverlayExStyle(0));
    m_usingNoRedirectionStyle = true;
    m_hwnd = CreateWindowExW(
        compositorEx,
        OVERLAY_CLASS,
        L"Tools3000 Gesture Trail",
        WS_POPUP,
        m_originX, m_originY, m_width, m_height,
        m_helperOwnerHwnd,
        nullptr,
        hInstance,
        this
    );
    if (!m_hwnd) {
        m_usingNoRedirectionStyle = false;
        const DWORD layeredEx = static_cast<DWORD>(normalizeGestureOverlayExStyle(0));
        m_hwnd = CreateWindowExW(
            layeredEx,
            OVERLAY_CLASS,
            L"Tools3000 Gesture Trail",
            WS_POPUP,
            m_originX, m_originY, m_width, m_height,
            m_helperOwnerHwnd,
            nullptr,
            hInstance,
            this
        );
    }

    if (!m_hwnd) {
        LOG_ERROR("创建手势轨迹窗口失败");
        return false;
    }

    SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
    SetWindowLongPtrW(m_hwnd, GWL_EXSTYLE,
                      m_usingNoRedirectionStyle
                          ? normalizeGestureCompositorOverlayExStyle(GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE))
                          : normalizeGestureOverlayExStyle(GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE)));
    // 显式注入 NonRudeHWND 窗口属性，与 1px 几何缩减构成双保险，彻底阻止 Windows Shell 将手势层判定为全屏独占窗口
    SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
    DwmSetWindowAttribute(m_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE,
                          &noCorners, sizeof(noCorners));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_hwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
    // 预分配全虚拟屏架构：保持 m_width 与 m_height 锁定全屏尺寸，手势划动全程 0 次 SetWindowPos
    ShowWindow(m_hwnd, SW_HIDE);

    LOG_INFO("手势覆盖层初始化完成 (原生分层窗口硬件合成加速管线已就绪)");
    return true;
}

void GestureTrailOverlay::ensureGdiLayeredWindowStyleUnlocked() {
    if (!m_hwnd || !m_usingNoRedirectionStyle) return;
    // WS_EX_NOREDIRECTIONBITMAP 窗口不支持 UpdateLayeredWindow；降级到 GDI 管线时在无锁状态下重建为标准分层窗口
    DestroyWindow(m_hwnd);
    m_hwnd = nullptr;
    m_usingNoRedirectionStyle = false;

    const DWORD layeredEx = static_cast<DWORD>(normalizeGestureOverlayExStyle(0));
    m_hwnd = CreateWindowExW(
        layeredEx,
        OVERLAY_CLASS,
        L"Tools3000 Gesture Trail",
        WS_POPUP,
        m_originX, m_originY, m_width, m_height,
        m_helperOwnerHwnd,
        nullptr,
        m_hInstance,
        this
    );
    if (m_hwnd) {
        SetWindowLongPtrW(m_hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(this));
        SetWindowLongPtrW(m_hwnd, GWL_EXSTYLE,
                          normalizeGestureOverlayExStyle(GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE)));
        SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        const DWM_WINDOW_CORNER_PREFERENCE noCorners = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(m_hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &noCorners, sizeof(noCorners));
        const BOOL disableTransitions = TRUE;
        DwmSetWindowAttribute(m_hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, &disableTransitions, sizeof(disableTransitions));
        SetWindowDisplayAffinity(m_hwnd, WDA_NONE);
        ShowWindow(m_hwnd, SW_HIDE);
    }
}

bool GestureTrailOverlay::ensureCompositorLocked() {
    if (m_compositorReady && m_dcompDevice && m_trailDcompTarget && m_d2dContext) return true;
    releaseCompositorLocked();
    if (!m_hwnd) return false;

    D3D_FEATURE_LEVEL featureLevel = D3D_FEATURE_LEVEL_11_0;
    const D3D_FEATURE_LEVEL levels[] = {
        D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0
    };
    bool isWarp = false;
    Microsoft::WRL::ComPtr<ID3D11Device> d3d;
    HRESULT hr = tools3000::core::gpu::createLowPowerD3D11Device(
        D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        levels, ARRAYSIZE(levels),
        d3d.GetAddressOf(), &featureLevel, nullptr, &isWarp);
    if (FAILED(hr) || !d3d) {
        m_lastCompositorFailTick = GetTickCount64();
        return false;
    }

    Microsoft::WRL::ComPtr<IDXGIDevice> dxgiDevice;
    if (FAILED(d3d.As(&dxgiDevice)) || !dxgiDevice) {
        return false;
    }

    Microsoft::WRL::ComPtr<IDXGIFactory2> dxgiFactory2;
    {
        Microsoft::WRL::ComPtr<IDXGIAdapter> adapter;
        if (SUCCEEDED(dxgiDevice->GetAdapter(adapter.GetAddressOf())) && adapter) {
            adapter->GetParent(IID_PPV_ARGS(dxgiFactory2.GetAddressOf()));
        }
    }

    if (!m_d2dFactory1) {
        if (m_d2dFactory) {
            m_d2dFactory.As(&m_d2dFactory1);
        }
        if (!m_d2dFactory1) {
            D2D1_FACTORY_OPTIONS opt{};
            D2D1CreateFactory(
                D2D1_FACTORY_TYPE_MULTI_THREADED,
                __uuidof(ID2D1Factory1),
                &opt,
                reinterpret_cast<void**>(m_d2dFactory1.GetAddressOf()));
            if (m_d2dFactory1 && !m_d2dFactory) {
                m_d2dFactory = m_d2dFactory1;
            }
        }
    }
    if (!m_d2dFactory1) {
        return false;
    }

    Microsoft::WRL::ComPtr<ID2D1Device> d2dDevice;
    if (FAILED(m_d2dFactory1->CreateDevice(dxgiDevice.Get(), d2dDevice.GetAddressOf())) || !d2dDevice) {
        return false;
    }

    Microsoft::WRL::ComPtr<ID2D1DeviceContext> d2dContext;
    if (FAILED(d2dDevice->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, d2dContext.GetAddressOf())) || !d2dContext) {
        return false;
    }
    d2dContext->SetDpi(96.0f, 96.0f);

    Microsoft::WRL::ComPtr<IDCompositionDevice> dcomp;
    hr = DCompositionCreateDevice(dxgiDevice.Get(), IID_PPV_ARGS(dcomp.GetAddressOf()));
    if (FAILED(hr) || !dcomp) {
        return false;
    }

    Microsoft::WRL::ComPtr<IDCompositionTarget> trailTarget;
    Microsoft::WRL::ComPtr<IDCompositionVisual> rootVisual;
    Microsoft::WRL::ComPtr<IDCompositionVisual> trailVisual;
    Microsoft::WRL::ComPtr<IDCompositionVisual> toastVisual;
    Microsoft::WRL::ComPtr<IDCompositionEffectGroup> trailEffect;
    Microsoft::WRL::ComPtr<IDCompositionEffectGroup> toastEffect;
    if (FAILED(dcomp->CreateTargetForHwnd(m_hwnd, TRUE, trailTarget.GetAddressOf())) ||
        FAILED(dcomp->CreateVisual(rootVisual.GetAddressOf())) ||
        FAILED(dcomp->CreateVisual(trailVisual.GetAddressOf())) ||
        FAILED(dcomp->CreateVisual(toastVisual.GetAddressOf())) ||
        FAILED(rootVisual->AddVisual(trailVisual.Get(), FALSE, nullptr)) ||
        FAILED(rootVisual->AddVisual(toastVisual.Get(), TRUE, trailVisual.Get())) ||
        FAILED(trailTarget->SetRoot(rootVisual.Get()))) {
        return false;
    }

    if (SUCCEEDED(dcomp->CreateEffectGroup(trailEffect.GetAddressOf())) && trailEffect) {
        trailEffect->SetOpacity(1.0f);
        trailVisual->SetEffect(trailEffect.Get());
    }
    if (SUCCEEDED(dcomp->CreateEffectGroup(toastEffect.GetAddressOf())) && toastEffect) {
        toastEffect->SetOpacity(0.0f);
        toastVisual->SetEffect(toastEffect.Get());
    }

    m_d3dDevice = std::move(d3d);
    m_dxgiFactory2 = std::move(dxgiFactory2);
    m_d2dDevice = std::move(d2dDevice);
    m_d2dContext = std::move(d2dContext);
    m_dcompDevice = std::move(dcomp);
    m_trailDcompTarget = std::move(trailTarget);
    m_rootDcompVisual = std::move(rootVisual);
    m_trailDcompVisual = std::move(trailVisual);
    m_toastDcompVisual = std::move(toastVisual);
    m_trailEffectGroup = std::move(trailEffect);
    m_toastEffectGroup = std::move(toastEffect);
    m_isWarpDevice = isWarp;
    m_maxTextureDimension = (featureLevel >= D3D_FEATURE_LEVEL_11_0) ? 16384 : 8192;
    m_compositorReady = true;
    m_compositorReadyAtomic.store(true, std::memory_order_release);
    m_lastCompositorFailTick = 0;

    // 仅保持 D3D11/D2D/DComp 合成器与 Visual 树热就绪，不于冷启动时提前占用显存表面；
    // 首次手势落下时按局部滞回包围盒 (640x640 ≈ 3.28MB) 极速分配，闲置 30 秒后自动回收释放。
    return true;
}

bool GestureTrailOverlay::clearDcompSurfaceLocked(IDCompositionSurface* surface, const RECT* pDirtyRect) {
    if (!surface || !m_d2dContext) return false;
    if (pDirtyRect && IsRectEmpty(pDirtyRect)) return true;

    POINT offset{};
    Microsoft::WRL::ComPtr<IDXGISurface> dxgiSurf;
    HRESULT hr = surface->BeginDraw(pDirtyRect, IID_PPV_ARGS(dxgiSurf.GetAddressOf()), &offset);
    if (FAILED(hr) || !dxgiSurf) {
        return false;
    }

    D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBitmap;
    hr = m_d2dContext->CreateBitmapFromDxgiSurface(dxgiSurf.Get(), &bp, targetBitmap.GetAddressOf());
    if (FAILED(hr) || !targetBitmap) {
        dxgiSurf.Reset();
        surface->EndDraw();
        return false;
    }

    m_d2dContext->SetTarget(targetBitmap.Get());
    m_d2dContext->BeginDraw();
    m_d2dContext->SetTransform(D2D1::Matrix3x2F::Identity());
    if (pDirtyRect) {
        const float dirtyW = static_cast<float>(pDirtyRect->right - pDirtyRect->left);
        const float dirtyH = static_cast<float>(pDirtyRect->bottom - pDirtyRect->top);
        m_d2dContext->PushAxisAlignedClip(
            D2D1::RectF(
                static_cast<float>(offset.x),
                static_cast<float>(offset.y),
                static_cast<float>(offset.x) + dirtyW,
                static_cast<float>(offset.y) + dirtyH),
            D2D1_ANTIALIAS_MODE_ALIASED);
        m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));
        m_d2dContext->PopAxisAlignedClip();
    } else {
        m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));
    }
    hr = m_d2dContext->EndDraw();
    m_d2dContext->SetTarget(nullptr);
    targetBitmap.Reset();
    dxgiSurf.Reset();
    surface->EndDraw();
    return SUCCEEDED(hr);
}

bool GestureTrailOverlay::createOffscreenTrailSwapChainLocked(
    int width,
    int height,
    Microsoft::WRL::ComPtr<IDXGISwapChain1>& outSwapChain,
    HANDLE& outWaitable,
    TrailSurfaceTier& outTier) {
    outSwapChain.Reset();
    outWaitable = nullptr;
    outTier = TrailSurfaceTier::None;
    if (!m_d3dDevice || !m_dxgiFactory2 || width <= 0 || height <= 0) return false;

    const int safeW = (std::min)(width, m_maxTextureDimension);
    const int safeH = (std::min)(height, m_maxTextureDimension);

    auto tryCreate = [&](DXGI_SWAP_EFFECT effect, UINT flags, TrailSurfaceTier tier) -> bool {
        DXGI_SWAP_CHAIN_DESC1 desc{};
        desc.Width = static_cast<UINT>(safeW);
        desc.Height = static_cast<UINT>(safeH);
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.Stereo = FALSE;
        desc.SampleDesc.Count = 1;
        desc.SampleDesc.Quality = 0;
        desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        desc.BufferCount = 2;
        desc.Scaling = DXGI_SCALING_STRETCH;
        desc.SwapEffect = effect;
        desc.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
        desc.Flags = flags;

        Microsoft::WRL::ComPtr<IDXGISwapChain1> sc;
        const HRESULT hr = m_dxgiFactory2->CreateSwapChainForComposition(
            m_d3dDevice.Get(), &desc, nullptr, sc.GetAddressOf());
        if (FAILED(hr) || !sc) return false;

        HANDLE waitable = nullptr;
        if (tier == TrailSurfaceTier::FlipWaitable) {
            Microsoft::WRL::ComPtr<IDXGISwapChain2> sc2;
            if (SUCCEEDED(sc.As(&sc2)) && sc2) {
                sc2->SetMaximumFrameLatency(1);
                waitable = sc2->GetFrameLatencyWaitableObject();
            }
            if (!waitable) {
                tier = TrailSurfaceTier::FlipSequential;
            }
        }

        outSwapChain = std::move(sc);
        outWaitable = waitable;
        outTier = tier;
        return true;
    };

    // 三级硬件降级链中的前两级：Tier1 FlipDiscard+Waitable (Win10/11) -> Tier2 FlipSequential (Server 2016/老驱动)
    return tryCreate(DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, TrailSurfaceTier::FlipWaitable) ||
           tryCreate(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 0u, TrailSurfaceTier::FlipSequential);
}

bool GestureTrailOverlay::renderTrailToSwapChainTargetLocked(
    IDXGISwapChain1* swapChain,
    HANDLE waitable,
    int originX,
    int originY,
    const std::vector<TrailPoint>& points,
    bool isRecognized,
    float fadeAlpha) {
    if (!swapChain || !m_d2dContext) return false;

    // 严格 1:1 配对消费 DXGI WaitableObject 信号量：仅在实际即将 Present 的帧等待（最多 16ms 背压防爆队），
    // 彻底杜绝纯 Opacity 淡出/隐藏/无绘制循环误耗信号量导致下一帧白等 16ms。
    if (waitable != nullptr) {
        WaitForSingleObject(waitable, 16);
    }

    Microsoft::WRL::ComPtr<IDXGISurface> backBuffer;
    HRESULT hr = swapChain->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf()));
    if (FAILED(hr) || !backBuffer) return false;

    D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBitmap;
    hr = m_d2dContext->CreateBitmapFromDxgiSurface(backBuffer.Get(), &bp, targetBitmap.GetAddressOf());
    if (FAILED(hr) || !targetBitmap) return false;

    const tools3000::core::AccentColorRGB& trailRgb = m_cachedTrailRgb;
    const bool isLight = m_isLightTheme;

    D2D1_COLOR_F lineColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.96f * fadeAlpha);
    D2D1_COLOR_F glowColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.28f * fadeAlpha);
    if (!isRecognized && points.size() >= 4) {
        if (isLight) {
            lineColor = D2D1::ColorF(0.28f, 0.31f, 0.38f, 0.96f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.44f, 0.52f, 0.28f * fadeAlpha);
        } else {
            lineColor = D2D1::ColorF(0.60f, 0.65f, 0.75f, 0.85f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.45f, 0.55f, 0.28f * fadeAlpha);
        }
    }
    const D2D1_COLOR_F outlineColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f * fadeAlpha);
    const D2D1_COLOR_F headCoreColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, fadeAlpha);

    if (!m_frontCtx.lineBrush) m_d2dContext->CreateSolidColorBrush(lineColor, m_frontCtx.lineBrush.GetAddressOf());
    else m_frontCtx.lineBrush->SetColor(lineColor);

    if (!m_frontCtx.glowBrush) m_d2dContext->CreateSolidColorBrush(glowColor, m_frontCtx.glowBrush.GetAddressOf());
    else m_frontCtx.glowBrush->SetColor(glowColor);

    if (!m_frontCtx.outlineBrush) m_d2dContext->CreateSolidColorBrush(outlineColor, m_frontCtx.outlineBrush.GetAddressOf());
    else m_frontCtx.outlineBrush->SetColor(outlineColor);

    if (!m_frontCtx.headCoreBrush) m_d2dContext->CreateSolidColorBrush(headCoreColor, m_frontCtx.headCoreBrush.GetAddressOf());
    else m_frontCtx.headCoreBrush->SetColor(headCoreColor);

    m_d2dContext->SetTarget(targetBitmap.Get());
    m_d2dContext->BeginDraw();
    m_d2dContext->SetTransform(D2D1::Matrix3x2F::Identity());
    m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));

    drawTrailGeometryDirect(
        m_d2dContext.Get(),
        m_frontCtx.lineBrush.Get(),
        m_frontCtx.glowBrush.Get(),
        m_frontCtx.outlineBrush.Get(),
        m_frontCtx.headCoreBrush.Get(),
        points,
        isRecognized,
        fadeAlpha,
        originX,
        originY);

    hr = m_d2dContext->EndDraw();
    m_d2dContext->SetTarget(nullptr);
    targetBitmap.Reset();
    backBuffer.Reset();

    if (FAILED(hr)) {
        m_frontCtx.resetBrushes();
        return false;
    }

    return SUCCEEDED(swapChain->Present(0, 0));
}

bool GestureTrailOverlay::renderTrailAtomicLocked(
    int left,
    int top,
    int right,
    int bottom,
    const std::vector<TrailPoint>& points,
    bool isRecognized,
    float fadeAlpha,
    bool& outDcompTreeDirty,
    DeferredTrailCleanup& outDeferredCleanup) {
    if (!m_compositorReady || !m_dcompDevice || !m_trailDcompVisual || !m_d2dContext) return false;

    if (m_virtualW <= 0 || m_virtualH <= 0) {
        m_virtualX = GetSystemMetrics(SM_XVIRTUALSCREEN);
        m_virtualY = GetSystemMetrics(SM_YVIRTUALSCREEN);
        m_virtualW = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CXVIRTUALSCREEN));
        m_virtualH = computeFullscreenAvoidanceSpan(GetSystemMetrics(SM_CYVIRTUALSCREEN));
    }

    const bool hasAnySurface = (m_trailSwapChain != nullptr) || (m_frontCtx.surface != nullptr);
    const bool liveStroke = m_strokeSurfaceLive.load(std::memory_order_relaxed);
    const LocalTrailViewportPlan plan = planLocalTrailViewport(
        left, top, right, bottom,
        m_trailViewportX, m_trailViewportY, m_trailViewportW, m_trailViewportH,
        hasAnySurface,
        m_trailSwapChainContentBound,
        liveStroke,
        m_virtualX, m_virtualY, m_virtualW, m_virtualH,
        m_maxTextureDimension);

    const RECT currentBox = computeTrailDirtyRect(points, plan.x, plan.y, plan.width, plan.height);

    // ── 分支 A：需要新建或替换表面（首次分配 / 活态越界扩容 / 已绑定态跨区平移）──
    // 铁律：严禁原地 ResizeBuffers() 或在新帧 Present 前改 SetOffsetX/Y！
    // 严格顺序：离屏创建新表面 -> 在新坐标系 (plan.x, plan.y) 完成完整首帧绘制与 Present ->
    // 同一次 DComp 事务原子更新 SetOffsetX/Y + SetContent -> Commit 之后再释放旧表面。
    if (plan.requiresSurfaceReplace) {
        if (m_dxgiFactory2) {
            Microsoft::WRL::ComPtr<IDXGISwapChain1> newSc;
            HANDLE newWaitable = nullptr;
            TrailSurfaceTier newTier = TrailSurfaceTier::None;
            if (createOffscreenTrailSwapChainLocked(plan.width, plan.height, newSc, newWaitable, newTier)) {
                if (renderTrailToSwapChainTargetLocked(newSc.Get(), newWaitable, plan.x, plan.y, points, isRecognized, fadeAlpha)) {
                    outDeferredCleanup.oldSwapChain = std::move(m_trailSwapChain);
                    outDeferredCleanup.oldWaitable = m_trailFrameLatencyWaitable;
                    outDeferredCleanup.oldDcompSurface = std::move(m_frontCtx.surface);
                    m_trailDcompSurface.Reset();
                    m_trailDcompW = 0;
                    m_trailDcompH = 0;

                    m_trailSwapChain = std::move(newSc);
                    m_trailFrameLatencyWaitable = newWaitable;
                    m_trailSurfaceTier = newTier;
                    m_trailViewportX = plan.x;
                    m_trailViewportY = plan.y;
                    m_trailViewportW = plan.width;
                    m_trailViewportH = plan.height;

                    m_trailDcompVisual->SetOffsetX(static_cast<float>(plan.x - m_virtualX));
                    m_trailDcompVisual->SetOffsetY(static_cast<float>(plan.y - m_virtualY));
                    m_trailDcompVisual->SetContent(m_trailSwapChain.Get());
                    m_trailSwapChainContentBound = true;
                    outDcompTreeDirty = true;

                    m_accumulatedStrokeDirtyRect = currentBox;
                    m_dirtySurfaceRect = {0, 0, 0, 0};
                    m_allocatedTrailSurfaceW.store(plan.width, std::memory_order_release);
                    m_allocatedTrailSurfaceH.store(plan.height, std::memory_order_release);
                    m_trailViewportOriginXAtomic.store(plan.x, std::memory_order_release);
                    m_trailViewportOriginYAtomic.store(plan.y, std::memory_order_release);
                    m_trailSurfaceTierAtomic.store(static_cast<int>(newTier), std::memory_order_release);
                    m_atomicSurfaceReplaceCount.fetch_add(1, std::memory_order_relaxed);
                    m_hasAllocatedSurfaces.store(true, std::memory_order_release);
                    m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
                    return true;
                }
                if (newWaitable) {
                    CloseHandle(newWaitable);
                }
            }
        }

        // Tier 3 兼容降级：离屏创建新 IDCompositionSurface，直接绘完完整首帧再原子换绑（绝不提前 Commit 透明空图）
        Microsoft::WRL::ComPtr<IDCompositionSurface> newFront;
        const HRESULT hr = m_dcompDevice->CreateSurface(
            static_cast<UINT>(plan.width), static_cast<UINT>(plan.height),
            DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED,
            newFront.GetAddressOf());
        if (FAILED(hr) || !newFront) {
            LOG_WARN("创建 DirectComposition 前台轨迹表面失败: {}x{}, hr=0x{:X}", plan.width, plan.height, hr);
            return false;
        }

        GpuSurfaceContext newCtx;
        newCtx.surface = newFront;
        if (!renderTrailToSurfaceLocked(newCtx, points, isRecognized, fadeAlpha, plan.x, plan.y, nullptr)) {
            return false;
        }

        outDeferredCleanup.oldSwapChain = std::move(m_trailSwapChain);
        outDeferredCleanup.oldWaitable = m_trailFrameLatencyWaitable;
        m_trailFrameLatencyWaitable = nullptr;
        outDeferredCleanup.oldDcompSurface = std::move(m_frontCtx.surface);

        m_frontCtx = std::move(newCtx);
        m_trailDcompSurface = m_frontCtx.surface;
        m_trailDcompW = plan.width;
        m_trailDcompH = plan.height;
        m_trailViewportX = plan.x;
        m_trailViewportY = plan.y;
        m_trailViewportW = plan.width;
        m_trailViewportH = plan.height;
        m_trailSurfaceTier = TrailSurfaceTier::DcompSurface;

        m_trailDcompVisual->SetOffsetX(static_cast<float>(plan.x - m_virtualX));
        m_trailDcompVisual->SetOffsetY(static_cast<float>(plan.y - m_virtualY));
        m_trailDcompVisual->SetContent(m_frontCtx.surface.Get());
        m_trailSwapChainContentBound = true;
        outDcompTreeDirty = true;

        m_accumulatedStrokeDirtyRect = currentBox;
        m_dirtySurfaceRect = currentBox;
        m_allocatedTrailSurfaceW.store(plan.width, std::memory_order_release);
        m_allocatedTrailSurfaceH.store(plan.height, std::memory_order_release);
        m_trailViewportOriginXAtomic.store(plan.x, std::memory_order_release);
        m_trailViewportOriginYAtomic.store(plan.y, std::memory_order_release);
        m_trailSurfaceTierAtomic.store(static_cast<int>(TrailSurfaceTier::DcompSurface), std::memory_order_release);
        m_atomicSurfaceReplaceCount.fetch_add(1, std::memory_order_relaxed);
        m_hasAllocatedSurfaces.store(true, std::memory_order_release);
        m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
        return true;
    }

    // ── 分支 B：稳态零重建复用（99%+ 热路径，或已解绑轻量表面零重建瞬移复用）──
    if (m_trailSwapChain) {
        if (!renderTrailToSwapChainTargetLocked(
                m_trailSwapChain.Get(), m_trailFrameLatencyWaitable, plan.x, plan.y, points, isRecognized, fadeAlpha)) {
            return false;
        }
        if (plan.requiresOffsetOrBindCommit) {
            m_trailViewportX = plan.x;
            m_trailViewportY = plan.y;
            m_trailDcompVisual->SetOffsetX(static_cast<float>(plan.x - m_virtualX));
            m_trailDcompVisual->SetOffsetY(static_cast<float>(plan.y - m_virtualY));
            m_trailDcompVisual->SetContent(m_trailSwapChain.Get());
            m_trailSwapChainContentBound = true;
            m_trailViewportOriginXAtomic.store(plan.x, std::memory_order_release);
            m_trailViewportOriginYAtomic.store(plan.y, std::memory_order_release);
            outDcompTreeDirty = true;
        }
        m_accumulatedStrokeDirtyRect = liveStroke
            ? unionAndClampStrokeDirtyRect(m_accumulatedStrokeDirtyRect, currentBox, plan.width, plan.height)
            : currentBox;
        m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
        return true;
    }

    if (m_frontCtx.surface) {
        const bool needFullRedraw = !liveStroke || plan.requiresOffsetOrBindCommit;
        RECT dirtyRect = needFullRedraw
            ? currentBox
            : unionAndClampStrokeDirtyRect(m_accumulatedStrokeDirtyRect, currentBox, m_trailDcompW, m_trailDcompH);
        if (!renderTrailToSurfaceLocked(
                m_frontCtx, points, isRecognized, fadeAlpha, plan.x, plan.y,
                needFullRedraw ? nullptr : &dirtyRect)) {
            return false;
        }
        if (plan.requiresOffsetOrBindCommit) {
            m_trailViewportX = plan.x;
            m_trailViewportY = plan.y;
            m_trailDcompVisual->SetOffsetX(static_cast<float>(plan.x - m_virtualX));
            m_trailDcompVisual->SetOffsetY(static_cast<float>(plan.y - m_virtualY));
            m_trailDcompVisual->SetContent(m_frontCtx.surface.Get());
            m_trailSwapChainContentBound = true;
            m_trailViewportOriginXAtomic.store(plan.x, std::memory_order_release);
            m_trailViewportOriginYAtomic.store(plan.y, std::memory_order_release);
        }
        m_accumulatedStrokeDirtyRect = dirtyRect;
        m_dirtySurfaceRect = needFullRedraw
            ? dirtyRect
            : unionAndClampStrokeDirtyRect(m_dirtySurfaceRect, dirtyRect, m_trailDcompW, m_trailDcompH);
        outDcompTreeDirty = true;
        m_strokeSurfaceLive.store(true, std::memory_order_relaxed);
        return true;
    }

    return false;
}

void GestureTrailOverlay::releaseCompositorSurfacesLocked() {
    if (m_trailDcompVisual) {
        m_trailDcompVisual->SetContent(nullptr);
        m_trailDcompVisual->SetOffsetX(0.0f);
        m_trailDcompVisual->SetOffsetY(0.0f);
    }
    if (m_toastDcompVisual) m_toastDcompVisual->SetContent(nullptr);
    if (m_toastEffectGroup) m_toastEffectGroup->SetOpacity(0.0f);
    if (m_d2dContext) m_d2dContext->SetTarget(nullptr);
    if (m_trailFrameLatencyWaitable) {
        CloseHandle(m_trailFrameLatencyWaitable);
        m_trailFrameLatencyWaitable = nullptr;
    }
    m_trailSwapChain.Reset();
    m_trailSwapChainContentBound = false;
    m_trailSurfaceTier = TrailSurfaceTier::None;
    m_trailViewportX = 0;
    m_trailViewportY = 0;
    m_trailViewportW = 0;
    m_trailViewportH = 0;
    m_allocatedTrailSurfaceW.store(0, std::memory_order_release);
    m_allocatedTrailSurfaceH.store(0, std::memory_order_release);
    m_trailViewportOriginXAtomic.store(0, std::memory_order_release);
    m_trailViewportOriginYAtomic.store(0, std::memory_order_release);
    m_trailSurfaceTierAtomic.store(0, std::memory_order_release);
    m_frontCtx.reset();
    m_toastFrontCtx.reset();
    m_toastBackCtx.reset();
    m_trailDcompSurface.Reset();
    m_toastDcompSurface.Reset();
    m_trailDcompW = 0;
    m_trailDcompH = 0;
    m_toastDcompW = 0;
    m_toastDcompH = 0;
    m_lastToastOriginX = -9999;
    m_lastToastOriginY = -9999;
    m_lastToastW = 0;
    m_lastToastH = 0;
    m_accumulatedStrokeDirtyRect = { 0, 0, 0, 0 };
    m_dirtySurfaceRect = { 0, 0, 0, 0 };
    if (!m_memoryBitmap) {
        m_hasAllocatedSurfaces.store(false, std::memory_order_release);
    }
}

void GestureTrailOverlay::releaseIdleSurfacesLocked() {
    releaseCompositorSurfacesLocked();
    if (m_dcompDevice) {
        m_dcompDevice->Commit();
    }
    releaseD2DResourcesLocked();
    if (m_d3dDevice) {
        Microsoft::WRL::ComPtr<IDXGIDevice3> dxgi3;
        if (SUCCEEDED(m_d3dDevice.As(&dxgi3)) && dxgi3) {
            dxgi3->Trim();
        }
    }
    m_hasAllocatedSurfaces.store(false, std::memory_order_release);
}

void GestureTrailOverlay::releaseIdleSurfacesNow() {
    if (!m_renderThread.joinable()) {
        std::lock_guard lock(m_renderMutex);
        releaseIdleSurfacesLocked();
        return;
    }
    const uint64_t prevGen = m_idleSurfaceReleaseGen.load(std::memory_order_acquire);
    m_idleSurfaceReleaseRequested.store(true, std::memory_order_release);
    wakeRender();
    const auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(1500);
    while (m_idleSurfaceReleaseGen.load(std::memory_order_acquire) == prevGen &&
           std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(std::chrono::milliseconds(1));
    }
}

void GestureTrailOverlay::releaseCompositorLocked() {
    releaseCompositorSurfacesLocked();
    if (m_dcompDevice) {
        m_dcompDevice->Commit();
    }
    m_d2dContext.Reset();
    if (m_d2dDevice) {
        m_d2dDevice->ClearResources(0);
    }
    m_d2dDevice.Reset();
    m_rootDcompVisual.Reset();
    m_trailDcompVisual.Reset();
    m_toastDcompVisual.Reset();
    m_trailEffectGroup.Reset();
    m_toastEffectGroup.Reset();
    m_trailDcompTarget.Reset();
    m_dcompDevice.Reset();
    if (m_d3dDevice) {
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> immediateContext;
        m_d3dDevice->GetImmediateContext(&immediateContext);
        if (immediateContext) {
            immediateContext->ClearState();
            immediateContext->Flush();
        }
        Microsoft::WRL::ComPtr<IDXGIDevice3> dxgi3;
        if (SUCCEEDED(m_d3dDevice.As(&dxgi3)) && dxgi3) {
            dxgi3->Trim();
        }
    }
    m_d3dDevice.Reset();
    m_dxgiFactory2.Reset();
    m_isWarpDevice = false;
    m_compositorReady = false;
    m_compositorReadyAtomic.store(false, std::memory_order_release);
}



// ─────────────────────────────────────────────────────────────────────────────
// Direct2D 资源管理
// ─────────────────────────────────────────────────────────────────────────────

bool GestureTrailOverlay::ensureStrokeStyleLocked() {
    if (m_strokeStyle) return true;
    if (!m_d2dFactory) {
        D2D1_FACTORY_OPTIONS options{};
        HRESULT hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, options, m_d2dFactory.GetAddressOf());
        if (FAILED(hr) || !m_d2dFactory) return false;
    }
    D2D1_STROKE_STYLE_PROPERTIES strokeProps = D2D1::StrokeStyleProperties(
        D2D1_CAP_STYLE_ROUND,
        D2D1_CAP_STYLE_ROUND,
        D2D1_CAP_STYLE_ROUND,
        D2D1_LINE_JOIN_ROUND,
        10.0f,
        D2D1_DASH_STYLE_SOLID,
        0.0f
    );
    HRESULT hr = m_d2dFactory->CreateStrokeStyle(strokeProps, nullptr, 0, m_strokeStyle.GetAddressOf());
    return SUCCEEDED(hr) && m_strokeStyle;
}

bool GestureTrailOverlay::createD2DResources() {
    if (m_renderTarget && m_memoryDC && m_memoryBitmap && m_lineBrush) return true;

    auto fail = [this]() {
        releaseD2DResourcesLocked();
        return false;
    };

    HRESULT hr = S_OK;

    // D2D 工厂
    if (!m_d2dFactory) {
        D2D1_FACTORY_OPTIONS options{};
        hr = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, options, m_d2dFactory.GetAddressOf());
        if (FAILED(hr)) return fail();
    }

    // DirectWrite 工厂
    if (!m_dwriteFactory) {
        hr = DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED,
            __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())
        );
        if (FAILED(hr)) return fail();
    }

    if (!updateTextFormat(m_dpiScale)) return fail();

    // 渲染目标
    D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        0.0f, 0.0f,
        D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE
    );

    hr = m_d2dFactory->CreateDCRenderTarget(&rtProps, m_renderTarget.GetAddressOf());
    if (FAILED(hr)) return fail();

    if (!m_memoryDC) {
        HDC hdcScreen = GetDC(nullptr);
        if (!hdcScreen) return fail();
        m_memoryDC = CreateCompatibleDC(hdcScreen);
        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = m_width;
        bmi.bmiHeader.biHeight = -m_height; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        void* pBits = nullptr;
        m_memoryBitmap = CreateDIBSection(hdcScreen, &bmi, DIB_RGB_COLORS, &pBits, nullptr, 0);
        ReleaseDC(nullptr, hdcScreen);
        if (!m_memoryDC || !m_memoryBitmap || !pBits) return fail();
        m_oldBitmap = (HBITMAP)SelectObject(m_memoryDC, m_memoryBitmap);
        m_hasAllocatedSurfaces.store(true, std::memory_order_release);
    }
    
    RECT memRect = { 0, 0, m_width, m_height };
    if (FAILED(m_renderTarget->BindDC(m_memoryDC, &memRect))) return fail();

    m_renderTarget->SetDpi(96.0f, 96.0f);

    // 笔触样式 (使线段更平滑，具有圆润笔头与圆角拐弯)
    if (!ensureStrokeStyleLocked()) return fail();

    applyThemeColorsLocked();
    m_themeDirty.store(false, std::memory_order_release);

    if (!m_lineBrush || !m_headCoreBrush) return fail();
    return true;
}

bool GestureTrailOverlay::updateTextFormat(float dpiScale) {
    dpiScale = std::clamp(dpiScale,
                          tools3000::core::dpi::MinUserUiScale,
                          tools3000::core::dpi::MaxEffectiveUiScale);
    if (m_textFormat && std::abs(m_textScale - dpiScale) < 0.01f) return true;
    if (!m_dwriteFactory) {
        DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED,
            __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()));
    }
    if (!m_dwriteFactory) return false;

    const wchar_t* fontFamily = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
    ComPtr<IDWriteTextFormat> format;
    const HRESULT hr = m_dwriteFactory->CreateTextFormat(
        fontFamily,
        nullptr,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        m_style.resultFontSize * dpiScale,
        localeName,
        format.GetAddressOf()
    );
    if (FAILED(hr) || !format) return false;
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    format->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(format.Get());
    ComPtr<IDWriteInlineObject> ellipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(format.Get(), ellipsis.GetAddressOf())) && ellipsis) {
        DWRITE_TRIMMING trimming{};
        trimming.granularity = DWRITE_TRIMMING_GRANULARITY_CHARACTER;
        format->SetTrimming(&trimming, ellipsis.Get());
    }
    m_textFormat = std::move(format);
    m_textScale = dpiScale;
    return true;
}

bool GestureTrailOverlay::updateBannerTextFormat(float dpiScale) {
    dpiScale = std::clamp(dpiScale,
                          tools3000::core::dpi::MinUserUiScale,
                          tools3000::core::dpi::MaxEffectiveUiScale);
    if (m_bannerTextFormat && std::abs(m_bannerTextScale - dpiScale) < 0.01f) return true;
    if (!m_dwriteFactory) {
        DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED,
            __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()));
    }
    if (!m_dwriteFactory) return false;

    const wchar_t* fontFamily = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();
    ComPtr<IDWriteTextFormat> format;
    const HRESULT hr = m_dwriteFactory->CreateTextFormat(
        fontFamily,
        nullptr,
        DWRITE_FONT_WEIGHT_SEMI_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        15.5f * dpiScale,
        localeName,
        format.GetAddressOf()
    );
    if (FAILED(hr) || !format) return false;
    format->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    format->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    format->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(format.Get());
    ComPtr<IDWriteInlineObject> ellipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(format.Get(), ellipsis.GetAddressOf())) && ellipsis) {
        DWRITE_TRIMMING trimming{};
        trimming.granularity = DWRITE_TRIMMING_GRANULARITY_CHARACTER;
        format->SetTrimming(&trimming, ellipsis.Get());
    }
    m_bannerTextFormat = std::move(format);
    m_bannerTextScale = dpiScale;
    return true;
}

void GestureTrailOverlay::releaseD2DResources() {
    std::lock_guard lock(m_renderMutex);
    releaseD2DResourcesLocked();
}

void GestureTrailOverlay::releaseD2DResourcesLocked() {
    if (m_d2dContext) m_d2dContext->SetTarget(nullptr);
    m_frontCtx.reset();
    m_toastFrontCtx.reset();
    m_toastBackCtx.reset();
    m_smoothPathGeometry.Reset();
    m_cachedPathPointCount = 0;
    m_accumulatedStrokeDirtyRect = { 0, 0, 0, 0 };
    m_dirtySurfaceRect = { 0, 0, 0, 0 };
    m_headCoreBrush.Reset();
    m_outlineBrush.Reset();
    m_glowBrush.Reset();
    m_greyGlowBrush.Reset();
    m_greyLineBrush.Reset();
    m_lineBrush.Reset();
    m_textFormat.Reset();
    m_textScale = 0.0f;
    m_bannerTextFormat.Reset();
    m_bannerTextScale = 0.0f;
    // Note: m_strokeStyle is a factory-created device-independent resource and is preserved
    m_renderTarget.Reset();
    // Factories are preserved across memory trims for zero-recreation failure
    
    if (m_memoryDC && m_oldBitmap) {
        SelectObject(m_memoryDC, m_oldBitmap);
    }
    m_oldBitmap = nullptr;
    if (m_memoryBitmap) {
        DeleteObject(m_memoryBitmap);
        m_memoryBitmap = nullptr;
    }
    m_memoryBits = nullptr;
    m_memoryPitch = 0;
    if (m_memoryDC) {
        DeleteDC(m_memoryDC);
        m_memoryDC = nullptr;
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 渲染核心与硬件合成管线
// ─────────────────────────────────────────────────────────────────────────────

RECT GestureTrailOverlay::computeTrailDirtyRect(
    const std::vector<TrailPoint>& points,
    int originX,
    int originY,
    int surfaceW,
    int surfaceH) const noexcept {
    return computeTrailPointsBoundingBox(
        points, originX, originY, surfaceW, surfaceH, m_style.lineWidth, m_dpiScale);
}

bool GestureTrailOverlay::renderTrailToSurfaceLocked(
    GpuSurfaceContext& ctx,
    const std::vector<TrailPoint>& points,
    bool isRecognized,
    float fadeAlpha,
    int originX,
    int originY,
    const RECT* pDirtyRect) {
    if (!ctx.surface || !m_dcompDevice || !m_d2dContext) return false;

    POINT offset{};
    Microsoft::WRL::ComPtr<IDXGISurface> dxgiSurf;
    HRESULT hr = ctx.surface->BeginDraw(pDirtyRect, IID_PPV_ARGS(dxgiSurf.GetAddressOf()), &offset);
    if (FAILED(hr) || !dxgiSurf) {
        LOG_WARN("DirectComposition 表面 BeginDraw 失败: hr=0x{:X}", hr);
        return false;
    }

    D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBitmap;
    hr = m_d2dContext->CreateBitmapFromDxgiSurface(dxgiSurf.Get(), &bp, targetBitmap.GetAddressOf());
    if (FAILED(hr) || !targetBitmap) {
        dxgiSurf.Reset();
        ctx.surface->EndDraw();
        return false;
    }

    const tools3000::core::AccentColorRGB& trailRgb = m_cachedTrailRgb;
    const bool isLight = m_isLightTheme;

    D2D1_COLOR_F lineColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.96f * fadeAlpha);
    D2D1_COLOR_F glowColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.28f * fadeAlpha);
    if (!isRecognized && points.size() >= 4) {
        if (isLight) {
            lineColor = D2D1::ColorF(0.28f, 0.31f, 0.38f, 0.96f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.44f, 0.52f, 0.28f * fadeAlpha);
        } else {
            lineColor = D2D1::ColorF(0.60f, 0.65f, 0.75f, 0.85f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.45f, 0.55f, 0.28f * fadeAlpha);
        }
    }
    const D2D1_COLOR_F outlineColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f * fadeAlpha);
    const D2D1_COLOR_F headCoreColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, fadeAlpha);

    // 画刷直接绑定于持久 m_d2dContext，跨帧 100% 复用（仅更新常量缓冲颜色），且绝不在 EndDraw 后持有 IDXGISurface
    if (!ctx.lineBrush) m_d2dContext->CreateSolidColorBrush(lineColor, ctx.lineBrush.GetAddressOf());
    else ctx.lineBrush->SetColor(lineColor);

    if (!ctx.glowBrush) m_d2dContext->CreateSolidColorBrush(glowColor, ctx.glowBrush.GetAddressOf());
    else ctx.glowBrush->SetColor(glowColor);

    if (!ctx.outlineBrush) m_d2dContext->CreateSolidColorBrush(outlineColor, ctx.outlineBrush.GetAddressOf());
    else ctx.outlineBrush->SetColor(outlineColor);

    if (!ctx.headCoreBrush) m_d2dContext->CreateSolidColorBrush(headCoreColor, ctx.headCoreBrush.GetAddressOf());
    else ctx.headCoreBrush->SetColor(headCoreColor);

    m_d2dContext->SetTarget(targetBitmap.Get());
    m_d2dContext->BeginDraw();
    if (pDirtyRect) {
        const float dirtyW = static_cast<float>(pDirtyRect->right - pDirtyRect->left);
        const float dirtyH = static_cast<float>(pDirtyRect->bottom - pDirtyRect->top);
        m_d2dContext->SetTransform(D2D1::Matrix3x2F::Identity());
        m_d2dContext->PushAxisAlignedClip(
            D2D1::RectF(
                static_cast<float>(offset.x),
                static_cast<float>(offset.y),
                static_cast<float>(offset.x) + dirtyW,
                static_cast<float>(offset.y) + dirtyH),
            D2D1_ANTIALIAS_MODE_ALIASED);
        m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));
        const float tx = static_cast<float>(offset.x - pDirtyRect->left);
        const float ty = static_cast<float>(offset.y - pDirtyRect->top);
        m_d2dContext->SetTransform(D2D1::Matrix3x2F::Translation(tx, ty));
    } else {
        m_d2dContext->SetTransform(D2D1::Matrix3x2F::Translation(static_cast<float>(offset.x), static_cast<float>(offset.y)));
        m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));
    }

    drawTrailGeometryDirect(
        m_d2dContext.Get(),
        ctx.lineBrush.Get(),
        ctx.glowBrush.Get(),
        ctx.outlineBrush.Get(),
        ctx.headCoreBrush.Get(),
        points,
        isRecognized,
        fadeAlpha,
        originX,
        originY);

    if (pDirtyRect) {
        m_d2dContext->PopAxisAlignedClip();
    }

    hr = m_d2dContext->EndDraw();
    m_d2dContext->SetTarget(nullptr);
    targetBitmap.Reset();
    dxgiSurf.Reset();
    ctx.surface->EndDraw();

    if (FAILED(hr)) {
        ctx.resetBrushes();
        return false;
    }
    return true;
}

bool GestureTrailOverlay::renderToastToSurfaceLocked(
    GpuSurfaceContext& ctx,
    const std::string& resultText,
    bool isRecognized,
    bool excessive,
    int toastW,
    int toastH,
    float toastScale,
    float fadeAlpha,
    float pulseIntensity,
    bool isBannerMode) {
    if (!ctx.surface || !m_dcompDevice || !m_d2dContext) return false;

    POINT offset{};
    Microsoft::WRL::ComPtr<IDXGISurface> dxgiSurf;
    HRESULT hr = ctx.surface->BeginDraw(nullptr, IID_PPV_ARGS(dxgiSurf.GetAddressOf()), &offset);
    if (FAILED(hr) || !dxgiSurf) {
        LOG_WARN("DirectComposition 表面 BeginDraw 失败: hr=0x{:X}", hr);
        return false;
    }

    D2D1_BITMAP_PROPERTIES1 bp = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
    Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBitmap;
    hr = m_d2dContext->CreateBitmapFromDxgiSurface(dxgiSurf.Get(), &bp, targetBitmap.GetAddressOf());
    if (FAILED(hr) || !targetBitmap) {
        dxgiSurf.Reset();
        ctx.surface->EndDraw();
        return false;
    }

    m_d2dContext->SetTarget(targetBitmap.Get());
    m_d2dContext->BeginDraw();
    m_d2dContext->SetTransform(D2D1::Matrix3x2F::Translation(static_cast<float>(offset.x), static_cast<float>(offset.y)));
    m_d2dContext->Clear(D2D1::ColorF(0, 0, 0, 0));

    drawToastContentDirect(
        m_d2dContext.Get(),
        ctx,
        resultText,
        isRecognized,
        excessive,
        toastW,
        toastH,
        toastScale,
        fadeAlpha,
        pulseIntensity,
        isBannerMode);

    hr = m_d2dContext->EndDraw();
    m_d2dContext->SetTarget(nullptr);
    targetBitmap.Reset();
    dxgiSurf.Reset();
    ctx.surface->EndDraw();

    if (FAILED(hr)) {
        ctx.resetBrushes();
        return false;
    }
    return true;
}

void GestureTrailOverlay::drawToastContentDirect(
    ID2D1RenderTarget* rt,
    GpuSurfaceContext& ctx,
    const std::string& resultText,
    bool isRecognized,
    bool excessive,
    int toastW,
    int toastH,
    float toastScale,
    float fadeAlpha,
    float pulseIntensity,
    bool isBannerMode) {
    if (!rt) return;

    const tools3000::core::AccentColorRGB& trailRgb = m_cachedTrailRgb;
    const bool isLight = m_isLightTheme;

    const float resultScale = toastScale;
    const bool useBannerFmt = isBannerMode && !excessive;
    const bool hasTextFormat = useBannerFmt ? updateBannerTextFormat(resultScale) : updateTextFormat(resultScale);
    IDWriteTextFormat* activeTextFormat = useBannerFmt ? m_bannerTextFormat.Get() : m_textFormat.Get();
    const float centerX = static_cast<float>(toastW) * 0.5f;
    const float centerY = static_cast<float>(toastH) * 0.5f;

    if (excessive) {
        D2D1_COLOR_F bgColor = isLight
            ? D2D1::ColorF(0.90f, 0.16f, 0.24f, 0.95f * fadeAlpha)
            : D2D1::ColorF(0.84f, 0.14f, 0.22f, 0.94f * fadeAlpha);
        D2D1_COLOR_F borderColor = isLight
            ? D2D1::ColorF(0.74f, 0.08f, 0.15f, 0.88f * fadeAlpha)
            : D2D1::ColorF(1.0f, 0.42f, 0.48f, 0.86f * fadeAlpha);
        D2D1_COLOR_F dotColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, fadeAlpha);

        if (!ctx.bgBrush) rt->CreateSolidColorBrush(bgColor, ctx.bgBrush.GetAddressOf());
        else ctx.bgBrush->SetColor(bgColor);

        if (!ctx.borderBrush) rt->CreateSolidColorBrush(borderColor, ctx.borderBrush.GetAddressOf());
        else ctx.borderBrush->SetColor(borderColor);

        if (!ctx.excDotBrush) rt->CreateSolidColorBrush(dotColor, ctx.excDotBrush.GetAddressOf());
        else ctx.excDotBrush->SetColor(dotColor);

        float boxW = 128.0f * resultScale;
        float boxH = 58.0f * resultScale;
        D2D1_ROUNDED_RECT rrect = D2D1::RoundedRect(
            D2D1::RectF(centerX - boxW / 2.0f, centerY - boxH / 2.0f,
                        centerX + boxW / 2.0f, centerY + boxH / 2.0f),
            18.0f * resultScale, 18.0f * resultScale);
        if (ctx.bgBrush) rt->FillRoundedRectangle(&rrect, ctx.bgBrush.Get());
        if (ctx.borderBrush) rt->DrawRoundedRectangle(&rrect, ctx.borderBrush.Get(), 1.5f * resultScale);
        if (ctx.excDotBrush) {
            const float dotRadius = 6.5f * resultScale;
            const float dotSpacing = 22.0f * resultScale;
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(centerX - dotSpacing, centerY), dotRadius, dotRadius), ctx.excDotBrush.Get());
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(centerX, centerY), dotRadius, dotRadius), ctx.excDotBrush.Get());
            rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(centerX + dotSpacing, centerY), dotRadius, dotRadius), ctx.excDotBrush.Get());
        }
    } else {
        const std::wstring wText = hasTextFormat
            ? tools3000::core::WinUtils::utf8ToWstring(resultText) : std::wstring{};
        if (hasTextFormat && activeTextFormat && !wText.empty() && m_dwriteFactory) {
            ComPtr<IDWriteTextLayout> layout;
            m_dwriteFactory->CreateTextLayout(
                wText.c_str(), static_cast<UINT32>(wText.length()),
                activeTextFormat,
                10000.0f, 1000.0f,
                layout.GetAddressOf());

            const float dotAreaW = useBannerFmt ? (22.0f * resultScale) : 0.0f;
            float boxW = (useBannerFmt ? 240.0f : 140.0f) * resultScale;
            float boxH = (useBannerFmt ? 44.0f : 58.0f) * resultScale;
            if (layout) {
                layout->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                layout->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
                layout->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
                DWRITE_TEXT_METRICS metrics{};
                if (SUCCEEDED(layout->GetMetrics(&metrics))) {
                    const float paddingX = (useBannerFmt ? 24.0f : 36.0f) * resultScale;
                    const float paddingY = (useBannerFmt ? 11.0f : 16.0f) * resultScale;
                    boxW = (std::max)(std::ceil(metrics.width) + paddingX * 2.0f + dotAreaW,
                                      (useBannerFmt ? 220.0f : 136.0f) * resultScale);
                    boxH = (std::max)(std::ceil(metrics.height) + paddingY * 2.0f,
                                      (useBannerFmt ? 44.0f : 58.0f) * resultScale);
                }
            }
            const float maxSafeBoxW = (std::max)(136.0f * resultScale, static_cast<float>(toastW) - 12.0f * resultScale);
            boxW = (std::min)(boxW, maxSafeBoxW);

            const float cornerRadius = useBannerFmt ? (boxH * 0.5f) : (16.0f * resultScale);
            D2D1_ROUNDED_RECT rrect = D2D1::RoundedRect(
                D2D1::RectF(centerX - boxW / 2.0f, centerY - boxH / 2.0f,
                            centerX + boxW / 2.0f, centerY + boxH / 2.0f),
                cornerRadius, cornerRadius);

            const bool isFading = m_fading.load(std::memory_order_relaxed);
            const bool isSuccess = (isRecognized || m_isRecognized.load(std::memory_order_relaxed));

            D2D1_COLOR_F bgColor;
            D2D1_COLOR_F borderColor;
            D2D1_COLOR_F textColor;
            if (useBannerFmt) {
                if (m_isLightTheme) {
                    bgColor = D2D1::ColorF(0.98f, 0.99f, 1.0f, 0.95f * fadeAlpha);
                    borderColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.72f * fadeAlpha);
                    textColor = D2D1::ColorF(0.08f, 0.10f, 0.15f, 0.98f * fadeAlpha);
                } else {
                    bgColor = D2D1::ColorF(0.09f, 0.11f, 0.15f, 0.92f * fadeAlpha);
                    borderColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.78f * fadeAlpha);
                    textColor = D2D1::ColorF(0.97f, 0.98f, 1.0f, 0.98f * fadeAlpha);
                }
            } else if (isFading && isSuccess) {
                const auto pulseBg = computeSuccessPulseBgColor(trailRgb, pulseIntensity);
                const float bgAlpha = (0.95f + 0.03f * pulseIntensity) * fadeAlpha;
                bgColor = D2D1::ColorF(pulseBg.r, pulseBg.g, pulseBg.b, bgAlpha);
                borderColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, (0.38f + 0.50f * pulseIntensity) * fadeAlpha);
                textColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f * fadeAlpha);
            } else if (m_isLightTheme) {
                bgColor = D2D1::ColorF(0.97f, 0.98f, 0.99f, 0.94f * fadeAlpha);
                borderColor = isSuccess
                    ? D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.55f * fadeAlpha)
                    : D2D1::ColorF(0.10f, 0.12f, 0.18f, 0.18f * fadeAlpha);
                textColor = D2D1::ColorF(0.09f, 0.11f, 0.16f, 0.98f * fadeAlpha);
            } else {
                bgColor = D2D1::ColorF(0.12f, 0.14f, 0.18f, 0.88f * fadeAlpha);
                borderColor = isSuccess
                    ? D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.62f * fadeAlpha)
                    : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f * fadeAlpha);
                textColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f * fadeAlpha);
            }

            if (!ctx.bgBrush) rt->CreateSolidColorBrush(bgColor, ctx.bgBrush.GetAddressOf());
            else ctx.bgBrush->SetColor(bgColor);

            if (!ctx.borderBrush) rt->CreateSolidColorBrush(borderColor, ctx.borderBrush.GetAddressOf());
            else ctx.borderBrush->SetColor(borderColor);

            if (!ctx.textBrush) rt->CreateSolidColorBrush(textColor, ctx.textBrush.GetAddressOf());
            else ctx.textBrush->SetColor(textColor);

            const float flashAlpha = (!useBannerFmt && isFading && isSuccess)
                ? computeSuccessPulseFlashAlpha(pulseIntensity, fadeAlpha) : 0.0f;
            if (flashAlpha > 0.005f) {
                D2D1_COLOR_F flashColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, flashAlpha);
                if (!ctx.flashBrush) rt->CreateSolidColorBrush(flashColor, ctx.flashBrush.GetAddressOf());
                else ctx.flashBrush->SetColor(flashColor);
            }

            if (ctx.bgBrush) rt->FillRoundedRectangle(&rrect, ctx.bgBrush.Get());
            if (flashAlpha > 0.005f && ctx.flashBrush) {
                rt->FillRoundedRectangle(&rrect, ctx.flashBrush.Get());
            }
            const float borderWidth = useBannerFmt
                ? (1.5f * resultScale)
                : ((isFading && isSuccess)
                    ? computeSuccessPulseBorderWidth(1.2f, pulseIntensity, resultScale)
                    : 1.2f * resultScale);
            if (ctx.borderBrush) rt->DrawRoundedRectangle(&rrect, ctx.borderBrush.Get(), borderWidth);

            if (useBannerFmt) {
                // 纯矢量 Direct2D 录制态指示圆点（零 Emoji）
                const float dotCx = centerX - boxW / 2.0f + 22.0f * resultScale;
                const float haloR = 7.5f * resultScale;
                const float coreR = 4.2f * resultScale;
                const D2D1_COLOR_F haloColor = D2D1::ColorF(0.94f, 0.27f, 0.27f, 0.26f * fadeAlpha);
                const D2D1_COLOR_F coreColor = D2D1::ColorF(0.94f, 0.27f, 0.27f, 0.98f * fadeAlpha);
                if (!ctx.excDotBrush) rt->CreateSolidColorBrush(haloColor, ctx.excDotBrush.GetAddressOf());
                else ctx.excDotBrush->SetColor(haloColor);
                if (ctx.excDotBrush) {
                    rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotCx, centerY), haloR, haloR), ctx.excDotBrush.Get());
                    ctx.excDotBrush->SetColor(coreColor);
                    rt->FillEllipse(D2D1::Ellipse(D2D1::Point2F(dotCx, centerY), coreR, coreR), ctx.excDotBrush.Get());
                }
            }

            if (ctx.textBrush && activeTextFormat) {
                const float textPadLeft = (useBannerFmt ? 34.0f : 14.0f) * resultScale;
                const float textPadRight = (useBannerFmt ? 18.0f : 14.0f) * resultScale;
                rt->DrawText(
                    wText.c_str(),
                    static_cast<UINT32>(wText.size()),
                    activeTextFormat,
                    D2D1::RectF(centerX - boxW / 2.0f + textPadLeft, centerY - boxH / 2.0f,
                                centerX + boxW / 2.0f - textPadRight, centerY + boxH / 2.0f),
                    ctx.textBrush.Get(),
                    D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
        }
    }
}

void GestureTrailOverlay::drawTrailGeometryDirect(
    ID2D1RenderTarget* rt,
    ID2D1SolidColorBrush* lineBrush,
    ID2D1SolidColorBrush* glowBrush,
    ID2D1SolidColorBrush* outlineBrush,
    ID2D1SolidColorBrush* headCoreBrush,
    const std::vector<TrailPoint>& points,
    bool isRecognized,
    float fadeAlpha,
    int originX,
    int originY) {
    if (!rt || points.empty()) return;

    auto getPt = [&](size_t idx) -> D2D1_POINT_2F {
        return D2D1::Point2F(points[idx].x - originX, points[idx].y - originY);
    };

    ensureStrokeStyleLocked();

    if (points.size() >= 2 && m_d2dFactory) {
        // 路径几何缓存：淡出高光脉冲、色态切换或静止刷新时 100% 复用已构建平滑贝塞尔 PathGeometry
        const bool pathCacheHit =
            m_smoothPathGeometry &&
            m_cachedPathPointCount == points.size() &&
            m_cachedPathOriginX == originX &&
            m_cachedPathOriginY == originY &&
            m_cachedPathFirstX == points.front().x &&
            m_cachedPathFirstY == points.front().y &&
            m_cachedPathLastX == points.back().x &&
            m_cachedPathLastY == points.back().y;

        ComPtr<ID2D1PathGeometry> linePath = pathCacheHit ? m_smoothPathGeometry : nullptr;
        if (!linePath) {
            ComPtr<ID2D1PathGeometry> rebuilt;
            if (SUCCEEDED(m_d2dFactory->CreatePathGeometry(rebuilt.GetAddressOf())) && rebuilt) {
                ComPtr<ID2D1GeometrySink> sink;
                if (SUCCEEDED(rebuilt->Open(sink.GetAddressOf())) && sink) {
                    sink->BeginFigure(getPt(0), D2D1_FIGURE_BEGIN_HOLLOW);
                    if (points.size() == 2) {
                        sink->AddLine(getPt(1));
                    } else {
                        // C1 连续二次贝塞尔中点平滑算法 (Smooth Quadratic Bezier Spline)
                        const D2D1_POINT_2F p0 = getPt(0);
                        const D2D1_POINT_2F p1 = getPt(1);
                        sink->AddLine(D2D1::Point2F((p0.x + p1.x) * 0.5f, (p0.y + p1.y) * 0.5f));
                        for (size_t i = 1; i < points.size() - 1; ++i) {
                            const D2D1_POINT_2F pi = getPt(i);
                            const D2D1_POINT_2F pi1 = getPt(i + 1);
                            const D2D1_POINT_2F mid = D2D1::Point2F((pi.x + pi1.x) * 0.5f, (pi.y + pi1.y) * 0.5f);
                            sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(pi, mid));
                        }
                        sink->AddLine(getPt(points.size() - 1));
                    }
                    sink->EndFigure(D2D1_FIGURE_END_OPEN);
                    if (SUCCEEDED(sink->Close())) {
                        linePath = rebuilt;
                        m_smoothPathGeometry = rebuilt;
                        m_cachedPathPointCount = points.size();
                        m_cachedPathOriginX = originX;
                        m_cachedPathOriginY = originY;
                        m_cachedPathFirstX = points.front().x;
                        m_cachedPathFirstY = points.front().y;
                        m_cachedPathLastX = points.back().x;
                        m_cachedPathLastY = points.back().y;
                    }
                }
            }
        }

        if (linePath) {
            const float coreW = (std::max)(m_style.lineWidth * m_dpiScale, 4.0f);
            const float outlineW = clampTrailOutlineWidth(m_style.outlineWidth) * m_dpiScale;
            const float whiteW = trailOutlineWidenWidth(coreW, outlineW);
            if (whiteW > 0.0f && outlineBrush) {
                rt->DrawGeometry(linePath.Get(), outlineBrush, whiteW, m_strokeStyle.Get());
                if (glowBrush) {
                    glowBrush->SetOpacity(0.22f * fadeAlpha);
                    rt->DrawGeometry(linePath.Get(), glowBrush, coreW * 1.35f, m_strokeStyle.Get());
                }
            } else if (glowBrush) {
                glowBrush->SetOpacity(0.28f * fadeAlpha);
                rt->DrawGeometry(linePath.Get(), glowBrush, coreW * 2.4f, m_strokeStyle.Get());
            }
            if (lineBrush) {
                rt->DrawGeometry(linePath.Get(), lineBrush, coreW, m_strokeStyle.Get());
            }
        }

        // 起点圆头笔刷与发光增强 (Start Cap & Glow)，彻底消除起点平整直角裁切
        const float startR = (std::max)(m_style.lineWidth * m_dpiScale * 0.55f, 3.0f);
        const float outlineW = clampTrailOutlineWidth(m_style.outlineWidth) * m_dpiScale;
        if (glowBrush) {
            glowBrush->SetOpacity(0.25f * fadeAlpha);
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR * 2.2f, startR * 2.2f),
                glowBrush);
        }
        if (outlineBrush && outlineW > 0.0f) {
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR + outlineW, startR + outlineW),
                outlineBrush);
        }
        if (lineBrush) {
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR, startR),
                lineBrush);
        }

        // 终点头部能量晶体 (End Head Crystal)
        ID2D1SolidColorBrush* activeHead = (isRecognized || points.size() < 4)
            ? headCoreBrush
            : lineBrush;
        if (activeHead) {
            const float headR = (std::max)(m_style.lineWidth * m_dpiScale * 0.55f, 3.0f);
            if (outlineBrush && outlineW > 0.0f) {
                rt->FillEllipse(
                    D2D1::Ellipse(getPt(points.size() - 1), headR + outlineW, headR + outlineW),
                    outlineBrush);
            }
            rt->FillEllipse(
                D2D1::Ellipse(getPt(points.size() - 1), headR, headR), activeHead);
        }
    } else if (points.size() == 1) {
        // 单点起始能量点渲染：按下瞬间即刻呈现圆润微光，杜绝白板延迟与直角切面
        const float startR = (std::max)(m_style.lineWidth * m_dpiScale * 0.55f, 3.0f);
        const float outlineW = clampTrailOutlineWidth(m_style.outlineWidth) * m_dpiScale;
        if (glowBrush) {
            glowBrush->SetOpacity(0.28f * fadeAlpha);
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR * 2.2f, startR * 2.2f),
                glowBrush);
        }
        if (outlineBrush && outlineW > 0.0f) {
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR + outlineW, startR + outlineW),
                outlineBrush);
        }
        if (lineBrush) {
            rt->FillEllipse(
                D2D1::Ellipse(getPt(0), startR, startR),
                lineBrush);
        }
    }
}

void GestureTrailOverlay::drawTrailGeometry(ID2D1RenderTarget* rt,
                                           const std::vector<TrailPoint>& points,
                                           bool isRecognized,
                                           float fadeAlpha) {
    if (!rt || points.empty()) return;

    const tools3000::core::AccentColorRGB& trailRgb = m_cachedTrailRgb;
    const bool isLight = m_isLightTheme;

    D2D1_COLOR_F lineColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.96f * fadeAlpha);
    D2D1_COLOR_F glowColor = D2D1::ColorF(trailRgb.r, trailRgb.g, trailRgb.b, 0.28f * fadeAlpha);
    if (!isRecognized && points.size() >= 4) {
        if (isLight) {
            lineColor = D2D1::ColorF(0.28f, 0.31f, 0.38f, 0.96f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.44f, 0.52f, 0.28f * fadeAlpha);
        } else {
            lineColor = D2D1::ColorF(0.60f, 0.65f, 0.75f, 0.85f * fadeAlpha);
            glowColor = D2D1::ColorF(0.40f, 0.45f, 0.55f, 0.28f * fadeAlpha);
        }
    }
    const D2D1_COLOR_F outlineColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.96f * fadeAlpha);
    const D2D1_COLOR_F headCoreColor = D2D1::ColorF(1.0f, 1.0f, 1.0f, fadeAlpha);

    if (rt == m_renderTarget.Get() && m_lineBrush && m_glowBrush && m_outlineBrush && m_headCoreBrush) {
        m_lineBrush->SetColor(lineColor);
        m_glowBrush->SetColor(glowColor);
        m_outlineBrush->SetColor(outlineColor);
        m_headCoreBrush->SetColor(headCoreColor);
        drawTrailGeometryDirect(
            rt,
            m_lineBrush.Get(),
            m_glowBrush.Get(),
            m_outlineBrush.Get(),
            m_headCoreBrush.Get(),
            points,
            isRecognized,
            fadeAlpha,
            m_originX,
            m_originY);
        return;
    }

    ComPtr<ID2D1SolidColorBrush> lineBrush;
    ComPtr<ID2D1SolidColorBrush> glowBrush;
    ComPtr<ID2D1SolidColorBrush> outlineBrush;
    ComPtr<ID2D1SolidColorBrush> headCoreBrush;
    rt->CreateSolidColorBrush(lineColor, lineBrush.GetAddressOf());
    rt->CreateSolidColorBrush(glowColor, glowBrush.GetAddressOf());
    rt->CreateSolidColorBrush(outlineColor, outlineBrush.GetAddressOf());
    rt->CreateSolidColorBrush(headCoreColor, headCoreBrush.GetAddressOf());

    drawTrailGeometryDirect(
        rt,
        lineBrush.Get(),
        glowBrush.Get(),
        outlineBrush.Get(),
        headCoreBrush.Get(),
        points,
        isRecognized,
        fadeAlpha,
        m_originX,
        m_originY);
}

void GestureTrailOverlay::applyVisualOpacityLocked(float alpha) {
    if (m_compositorReady && m_dcompDevice) {
        if (m_trailEffectGroup) {
            m_trailEffectGroup->SetOpacity(alpha);
        }
        if (m_toastEffectGroup) {
            m_toastEffectGroup->SetOpacity(alpha);
        }
        m_dcompDevice->Commit();
    }
}

void GestureTrailOverlay::resetVisualOpacityLocked() {
    if (m_compositorReady && m_dcompDevice) {
        if (m_trailEffectGroup) {
            m_trailEffectGroup->SetOpacity(1.0f);
        }
        if (m_toastEffectGroup) {
            m_toastEffectGroup->SetOpacity(0.0f);
        }
        if (m_toastDcompVisual) {
            m_toastDcompVisual->SetContent(nullptr);
        }
        m_dcompDevice->Commit();
    }
}

bool GestureTrailOverlay::render() {
    std::unique_lock<std::mutex> lock(m_renderMutex);
    bool postHideWindow = false;
    bool postShowDcompTopmost = false;
    bool postPresentLayeredShow = false;
    HWND postActionHwnd = nullptr;

    auto runDeferredWindowActions = [&]() {
        if (lock.owns_lock()) {
            lock.unlock();
        }
        if (!postActionHwnd || !IsWindow(postActionHwnd)) return;
        if (postHideWindow) {
            if (IsWindowVisible(postActionHwnd)) {
                ShowWindow(postActionHwnd, SW_HIDE);
            }
            return;
        }
        if (postShowDcompTopmost) {
            if (!IsWindowVisible(postActionHwnd)) {
                SetWindowPos(postActionHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                             SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
            }
        } else if (postPresentLayeredShow) {
            presentLayeredShowUnlocked(postActionHwnd);
        }
    };

    auto ensureGdiWindowReady = [&]() {
        if (!m_compositorReady && m_usingNoRedirectionStyle) {
            lock.unlock();
            ensureGdiLayeredWindowStyleUnlocked();
            lock.lock();
        }
    };

    if (!m_fading.load(std::memory_order_relaxed)) {
        m_fadeAlpha.store(1.0f, std::memory_order_relaxed);
        m_pulseIntensity.store(0.0f, std::memory_order_relaxed);
    }

    if (m_themeDirty.exchange(false, std::memory_order_acq_rel)) {
        applyThemeColorsLocked();
    }

    bool dcompTreeDirty = false;
    DeferredTrailCleanup deferredCleanup;

    if (m_compositorReady && m_dcompDevice) {
        if (m_strokeResetPending.exchange(false, std::memory_order_acq_rel)) {
            // 新笔划重置：不在首帧画完前提前清空或提前 Commit 透明帧，
            // 仅在视觉树暂存 Opacity 复位与旧 Toast 解绑，待本帧新轨迹完成离屏/首帧绘制后同事务单次 Commit。
            if (m_frontCtx.surface &&
                m_dirtySurfaceRect.right > m_dirtySurfaceRect.left &&
                m_dirtySurfaceRect.bottom > m_dirtySurfaceRect.top) {
                clearDcompSurfaceLocked(m_frontCtx.surface.Get(), &m_dirtySurfaceRect);
            }
            m_dirtySurfaceRect = {0, 0, 0, 0};
            m_accumulatedStrokeDirtyRect = {0, 0, 0, 0};
            m_cachedPathPointCount = 0;
            if (m_trailEffectGroup) {
                m_trailEffectGroup->SetOpacity(1.0f);
            }
            if (m_toastEffectGroup) {
                m_toastEffectGroup->SetOpacity(0.0f);
            }
            if (m_toastDcompVisual) {
                m_toastDcompVisual->SetContent(nullptr);
            }
            m_lastToastOriginX = -9999;
            m_lastToastOriginY = -9999;
            m_lastToastW = 0;
            m_lastToastH = 0;
            dcompTreeDirty = true;
        }
    }

    std::vector<TrailPoint> points;
    const bool standaloneToast = m_standaloneToastMode.load(std::memory_order_acquire);
    const bool bannerMode = !standaloneToast && m_screenRecordBannerActive.load(std::memory_order_acquire);
    const bool drawLine = !standaloneToast && (bannerMode || m_drawTrailLine.load(std::memory_order_acquire));
    const bool showHint = standaloneToast || bannerMode || m_showActionHint.load(std::memory_order_acquire);
    std::string resultText;
    std::string bannerText;
    const bool isRecognized = bannerMode ? true : m_isRecognized.load(std::memory_order_relaxed);
    {
        std::lock_guard trailLock(m_trailMutex);
        // 消费无锁 SPSC 环形队列中由输入线程推入的新轨迹点 (必须在持有 m_trailMutex 保护下修改 m_points，彻底杜绝数据竞态)
        TrailPoint drainedPt;
        while (m_pointQueue.pop(drainedPt)) {
            if (!m_points.empty()) {
                float dx = drainedPt.x - m_points.back().x;
                float dy = drainedPt.y - m_points.back().y;
                const float minimumDelta = (m_points.size() > 120u) ? 2.5f : 1.0f;
                if (dx * dx + dy * dy < minimumDelta * minimumDelta) continue;
            }
            if (m_points.size() < kMaxOverlayTrailPoints) {
                m_points.push_back(drainedPt);
            } else {
                m_points.back() = drainedPt;
            }
        }

        if (drawLine && m_points.empty() && !showHint) return false;
        points = m_points;
        resultText = m_resultText;
        bannerText = m_screenRecordBannerText;
    }
    if (bannerMode && resultText.empty()) {
        resultText = bannerText;
    }

    POINT cursor{};
    const bool hasCursorPos = (GetCursorPos(&cursor) != FALSE);
    const POINT pacingAnchor = hasCursorPos
        ? cursor
        : (!points.empty()
               ? POINT{static_cast<LONG>(points.back().x), static_cast<LONG>(points.back().y)}
               : POINT{m_virtualX + m_virtualW / 2, m_virtualY + m_virtualH / 2});
    const DisplayPacingInfo pacing = m_pacer.getPacingForPoint(pacingAnchor);
    m_dpiScale = pacing.dpiScale;

    // 毫秒级跟手：仅在 GetCursorPos 成功采样到有效物理光标且非淡出态时，才原子补入轨迹尾部，
    // 既抹平输入队列投递与 DWM 表面合成间的采样相位差，又杜绝 GetCursorPos 失败时向 (0,0) 甩出幽灵飞线。
    if (drawLine && !points.empty() && hasCursorPos) {
        const float lastPtX = points.back().x;
        const float lastPtY = points.back().y;
        if (gestureShouldInterpolateCursorTip(m_fading.load(std::memory_order_relaxed), true,
                                              static_cast<float>(cursor.x), static_cast<float>(cursor.y),
                                              lastPtX, lastPtY)) {
            points.push_back({static_cast<float>(cursor.x), static_cast<float>(cursor.y), GetTickCount()});
        }
    }
    const RECT toastWork = pacing.rcWork;
    const float toastScale = tools3000::core::WinUtils::getUiScaleAtPoint(pacingAnchor);
    const GestureHudPosition hudPos = m_hudPosition.load(std::memory_order_acquire);
    const int defaultHudBoxW = static_cast<int>(std::ceil(240.0f * toastScale));
    const int defaultHudBoxH = static_cast<int>(std::ceil(104.0f * toastScale));
    const POINT resolvedHudCenter = bannerMode
        ? POINT{(toastWork.left + toastWork.right) / 2,
                toastWork.top + static_cast<int>(std::lround(44.0f * toastScale))}
        : computeGestureHudCenter(hudPos, toastWork, pacingAnchor, defaultHudBoxW, defaultHudBoxH, toastScale);
    const int toastCenterX = resolvedHudCenter.x;
    const int toastCenterY = resolvedHudCenter.y;

    const bool isExcessive = isGestureSpeechlessMarker(resultText);
    const bool shouldShowToast = isExcessive ||
        (showHint &&
         (standaloneToast || (bannerMode && !resultText.empty()) ||
          shouldShowGestureResultToast(isRecognized, !resultText.empty(), false)));

    // 惰性按需拉起 DirectComposition 硬件合成管线（仅在真正绘制轨迹或轻提示时构建，失败退避 5s 优雅回退 GDI）
    if (!m_compositorReady && (shouldShowToast || (drawLine && !points.empty()))) {
        const ULONGLONG nowTick = GetTickCount64();
        if (m_lastCompositorFailTick == 0 || (nowTick - m_lastCompositorFailTick) >= 5000ULL) {
            const auto started = std::chrono::steady_clock::now();
            const bool ready = ensureCompositorLocked();
            LOG_DEBUG("GestureTrailOverlay: cold compositor ready={}, elapsed={} us", ready,
                      std::chrono::duration_cast<std::chrono::microseconds>(
                          std::chrono::steady_clock::now() - started).count());
        }
    }

    // 纯文字轻提示模式（独立亮度 OSD、全屏录制顶部横幅等待态，或用户关闭轨迹线但保留手势提示文字）
    if (!drawLine || points.empty()) {
        if (!shouldShowToast) {
            hideToastWindow();
            if (m_compositorReady && m_dcompDevice) {
                if (m_trailDcompVisual) m_trailDcompVisual->SetContent(nullptr);
                m_trailSwapChainContentBound = false;
                m_dcompDevice->Commit();
            }
            if (!m_fading.load(std::memory_order_relaxed)) {
                postActionHwnd = m_hwnd;
                postHideWindow = true;
                m_wantVisible.store(false, std::memory_order_release);
                m_visible.store(false, std::memory_order_release);
            }
            runDeferredWindowActions();
            return false;
        }
        if (m_themeDirty.exchange(false, std::memory_order_acq_rel)) {
            applyThemeColorsLocked();
        }
        if (m_compositorReady && m_trailDcompVisual) {
            m_trailDcompVisual->SetContent(nullptr);
            m_trailSwapChainContentBound = false;
        }
        if (m_strokeSurfaceLive.exchange(false, std::memory_order_acq_rel)) {
            clearCanvasLocked();
        }
        if (!m_compositorReady) {
            ensureGdiWindowReady();
            int estW = static_cast<int>(std::ceil((bannerMode ? 760.0f : 420.0f) * toastScale));
            int estH = static_cast<int>(std::ceil(120.0f * toastScale));
            const bool fmtReady = bannerMode ? updateBannerTextFormat(toastScale) : updateTextFormat(toastScale);
            IDWriteTextFormat* measureFmt = bannerMode ? m_bannerTextFormat.Get() : m_textFormat.Get();
            if (!isExcessive && !resultText.empty() && fmtReady && measureFmt && m_dwriteFactory) {
                const std::wstring wText = tools3000::core::WinUtils::utf8ToWstring(resultText);
                ComPtr<IDWriteTextLayout> layout;
                if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                        wText.c_str(), static_cast<UINT32>(wText.length()),
                        measureFmt, 10000.0f, 1000.0f, layout.GetAddressOf())) && layout) {
                    layout->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                    DWRITE_TEXT_METRICS tm{};
                    if (SUCCEEDED(layout->GetMetrics(&tm))) {
                        const int maxWorkW = (std::max)(240, static_cast<int>(toastWork.right - toastWork.left) - 32);
                        estW = (std::min)(maxWorkW, static_cast<int>(std::ceil(tm.width + 120.0f * toastScale)));
                        estH = (std::max)(estH, static_cast<int>(std::ceil(tm.height + 56.0f * toastScale)));
                    }
                }
            }
            const POINT gdiCenter = bannerMode
                ? POINT{toastCenterX, toastCenterY}
                : computeGestureHudCenter(hudPos, toastWork, pacingAnchor, estW, estH, toastScale);
            bool dummyAlready = false;
            if (!fitSurface(gdiCenter.x - estW / 2, gdiCenter.y - estH / 2,
                            gdiCenter.x + estW / 2, gdiCenter.y + estH / 2,
                            points, true, dummyAlready)) {
                return false;
            }
            if (!m_renderTarget && !createD2DResources()) {
                return false;
            }
            if (m_memoryBits && m_height > 0 && m_memoryPitch > 0) {
                std::memset(m_memoryBits, 0, static_cast<size_t>(m_memoryPitch * m_height));
            }
        }
        const bool toastOk = presentToastLocked(
            resultText, true, isExcessive,
            toastCenterX, toastCenterY, toastScale,
            (standaloneToast || bannerMode) ? 0.0f : m_pulseIntensity.load(std::memory_order_relaxed),
            postPresentLayeredShow,
            bannerMode,
            &toastWork,
            &pacingAnchor);
        if (m_compositorReady && m_dcompDevice && m_toastFrontCtx.surface) {
            m_dcompDevice->Commit();
            if (toastOk && m_hwnd) {
                postActionHwnd = m_hwnd;
                postShowDcompTopmost = true;
            }
        } else if (postPresentLayeredShow) {
            postActionHwnd = m_hwnd;
        }
        if (toastOk) {
            m_visible.store(true, std::memory_order_release);
            if (bannerMode) {
                m_screenRecordBannerPresented.store(true, std::memory_order_release);
            }
        }
        runDeferredWindowActions();
        return toastOk;
    }

    const int safetyMargin = (std::max)(48, computeTrailDirtyMargin(m_style.lineWidth, m_dpiScale));
    int left = INT_MAX, top = INT_MAX, right = INT_MIN, bottom = INT_MIN;
    for (const auto& p : points) {
        left = (std::min)(left, static_cast<int>(p.x) - safetyMargin);
        top = (std::min)(top, static_cast<int>(p.y) - safetyMargin);
        right = (std::max)(right, static_cast<int>(p.x) + 1 + safetyMargin);
        bottom = (std::max)(bottom, static_cast<int>(p.y) + 1 + safetyMargin);
    }
    if (!m_compositorReady && shouldShowToast) {
        int estW = static_cast<int>(std::ceil((bannerMode ? 760.0f : 360.0f) * toastScale));
        int estH = static_cast<int>(std::ceil(110.0f * toastScale));
        const bool fmtReady = bannerMode ? updateBannerTextFormat(toastScale) : updateTextFormat(toastScale);
        IDWriteTextFormat* measureFmt = bannerMode ? m_bannerTextFormat.Get() : m_textFormat.Get();
        if (!isExcessive && !resultText.empty() && fmtReady && measureFmt && m_dwriteFactory) {
            const std::wstring wText = tools3000::core::WinUtils::utf8ToWstring(resultText);
            ComPtr<IDWriteTextLayout> layout;
            if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                    wText.c_str(), static_cast<UINT32>(wText.length()),
                    measureFmt, 10000.0f, 1000.0f, layout.GetAddressOf())) && layout) {
                layout->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
                DWRITE_TEXT_METRICS tm{};
                if (SUCCEEDED(layout->GetMetrics(&tm))) {
                    const int maxWorkW = (std::max)(240, static_cast<int>(toastWork.right - toastWork.left) - 32);
                    estW = (std::min)(maxWorkW, static_cast<int>(std::ceil(tm.width + 120.0f * toastScale)));
                    estH = (std::max)(estH, static_cast<int>(std::ceil(tm.height + 56.0f * toastScale)));
                }
            }
        }
        const POINT gdiCenter = bannerMode
            ? POINT{toastCenterX, toastCenterY}
            : computeGestureHudCenter(hudPos, toastWork, pacingAnchor, estW, estH, toastScale);
        left = (std::min)(left, static_cast<int>(gdiCenter.x) - estW / 2);
        top = (std::min)(top, static_cast<int>(gdiCenter.y) - estH / 2);
        right = (std::max)(right, static_cast<int>(gdiCenter.x) + estW / 2);
        bottom = (std::max)(bottom, static_cast<int>(gdiCenter.y) + estH / 2);
    }
    bool alreadyRendered = false;
    bool renderedOk = false;
    bool dcompUsed = false;

    if (m_compositorReady && m_dcompDevice && m_trailDcompVisual) {
        bool trailDrawn = renderTrailAtomicLocked(
            left, top, right, bottom, points, isRecognized, 1.0f, dcompTreeDirty, deferredCleanup);
        if (!trailDrawn) {
            // D3D11/DXGI 设备丢失自愈重建
            deferredCleanup.release();
            releaseCompositorLocked();
            if (ensureCompositorLocked()) {
                trailDrawn = renderTrailAtomicLocked(
                    left, top, right, bottom, points, isRecognized, 1.0f, dcompTreeDirty, deferredCleanup);
            }
        }
        if (trailDrawn) {
            m_visible.store(true, std::memory_order_release);
            renderedOk = true;
            dcompUsed = true;
        } else {
            LOG_WARN("手势轨迹 SwapChain 渲染失败，降级兼容管线");
            deferredCleanup.release();
            releaseCompositorLocked();
            ensureGdiWindowReady();
            if (!fitSurface(left, top, right, bottom, points, isRecognized, alreadyRendered)) {
                return false;
            }
        }
    } else {
        ensureGdiWindowReady();
        if (!fitSurface(left, top, right, bottom, points, isRecognized, alreadyRendered)) {
            return false;
        }
    }

    if (!renderedOk) {
        if (!m_renderTarget || !m_lineBrush) {
            if (!createD2DResources()) return false;
        }
        if (m_themeDirty.exchange(false, std::memory_order_acq_rel)) {
            applyThemeColorsLocked();
        }
        if (!m_renderTarget || !m_lineBrush || !m_memoryDC) return false;

        RECT memRect = {0, 0, m_width, m_height};
        if (FAILED(m_renderTarget->BindDC(m_memoryDC, &memRect))) return false;

        m_renderTarget->BeginDraw();
        m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));
        drawTrailGeometry(m_renderTarget.Get(), points, isRecognized, m_fadeAlpha);
        if (FAILED(m_renderTarget->EndDraw())) {
            LOG_WARN("手势轨迹 Direct2D 帧提交失败");
            return false;
        }

        ensurePremultipliedAlpha(m_memoryBits, m_width, m_height, m_memoryPitch);

        if (!presentLayeredLocked(m_hwnd, m_memoryDC, m_originX, m_originY, m_width, m_height,
                                  postPresentLayeredShow)) {
            return false;
        }
        postActionHwnd = m_hwnd;
        m_visible.store(true, std::memory_order_release);
        renderedOk = true;
    }

    bool toastOk = true;
    if (shouldShowToast) {
        toastOk = presentToastLocked(resultText, isRecognized, isExcessive,
                                     toastCenterX, toastCenterY, toastScale,
                                     bannerMode ? 0.0f : m_pulseIntensity.load(std::memory_order_relaxed),
                                     postPresentLayeredShow,
                                     bannerMode,
                                     &toastWork,
                                     &pacingAnchor);
        if (m_compositorReady && m_toastFrontCtx.surface) {
            dcompTreeDirty = true;
        }
    } else if (m_lastToastOriginX != -9999 || m_lastToastW != 0) {
        hideToastWindow();
        if (m_compositorReady && m_dcompDevice) {
            dcompTreeDirty = true;
        }
    }

    if (m_compositorReady && m_dcompDevice && dcompTreeDirty) {
        m_dcompDevice->Commit();
    }
    // 严格在 DComp::Commit() 之后释放被原子替换下来的旧 SwapChain / Waitable / Surface
    deferredCleanup.release();

    if (dcompUsed && m_hwnd) {
        postActionHwnd = m_hwnd;
        postShowDcompTopmost = true;
    } else if (postPresentLayeredShow && m_hwnd) {
        postActionHwnd = m_hwnd;
    }

    const uint64_t epoch = m_trailEpoch.load(std::memory_order_relaxed);
    if (m_loggedPresentEpoch != epoch) {
        m_loggedPresentEpoch = epoch;
        LOG_DEBUG("手势轨迹已提交: points={}, {}x{}, dcomp={}", points.size(), m_width, m_height, m_compositorReady);
    }
    const bool frameReady = gestureFrameReadyToFade(true, shouldShowToast, toastOk);
    runDeferredWindowActions();
    return frameReady;
}

bool GestureTrailOverlay::presentToastLocked(const std::string& resultText, bool recognized,
                                             bool excessive, int toastCenterX, int toastCenterY,
                                             float toastScale, float pulseIntensity,
                                             bool& outNeedLayeredShow,
                                             bool isBannerMode,
                                             const RECT* workArea,
                                             const POINT* cursorAnchor) {
    const bool useBannerFmt = isBannerMode && !excessive;
    int toastW = static_cast<int>(std::ceil((useBannerFmt ? 280.0f : 220.0f) * toastScale));
    int toastH = static_cast<int>(std::ceil((useBannerFmt ? 76.0f : 104.0f) * toastScale));
    const bool fmtOk = useBannerFmt ? updateBannerTextFormat(toastScale) : updateTextFormat(toastScale);
    IDWriteTextFormat* measureFmt = useBannerFmt ? m_bannerTextFormat.Get() : m_textFormat.Get();
    if (!excessive && !resultText.empty() && fmtOk && measureFmt && m_dwriteFactory) {
        const std::wstring wText = tools3000::core::WinUtils::utf8ToWstring(resultText);
        ComPtr<IDWriteTextLayout> layout;
        if (SUCCEEDED(m_dwriteFactory->CreateTextLayout(
                wText.c_str(), static_cast<UINT32>(wText.length()),
                measureFmt, 10000.0f, 1000.0f, layout.GetAddressOf())) && layout) {
            layout->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            DWRITE_TEXT_METRICS metrics{};
            if (SUCCEEDED(layout->GetMetrics(&metrics))) {
                const float extraPadW = useBannerFmt ? (74.0f * toastScale) : (72.0f * toastScale);
                const float extraPadH = useBannerFmt ? (22.0f * toastScale) : (32.0f * toastScale);
                const float minBoxW = useBannerFmt ? (220.0f * toastScale) : (136.0f * toastScale);
                const float minBoxH = useBannerFmt ? (44.0f * toastScale) : (58.0f * toastScale);
                const float desiredBoxW = (std::max)(std::ceil(metrics.width) + extraPadW, minBoxW);
                const float desiredBoxH = (std::max)(std::ceil(metrics.height) + extraPadH, minBoxH);
                int reqW = static_cast<int>(std::ceil(desiredBoxW + 28.0f * toastScale));
                int reqH = static_cast<int>(std::ceil(desiredBoxH + 28.0f * toastScale));
                reqW = ((reqW + 63) / 64) * 64;
                reqH = ((reqH + 31) / 32) * 32;

                HMONITOR hMon = MonitorFromPoint(POINT{toastCenterX, toastCenterY}, MONITOR_DEFAULTTONEAREST);
                MONITORINFO mi{sizeof(mi)};
                int maxWorkW = 1600;
                if (hMon && GetMonitorInfoW(hMon, &mi)) {
                    maxWorkW = (std::max)(240, static_cast<int>(mi.rcWork.right - mi.rcWork.left) - 32);
                }
                toastW = std::clamp(reqW, toastW, maxWorkW);
                toastH = (std::max)(toastH, reqH);
            }
        }
    }

    if (m_compositorReady && m_toastDcompVisual && m_dcompDevice) {
        if (!m_toastFrontCtx.surface || !m_toastBackCtx.surface ||
            m_toastDcompW < toastW || m_toastDcompH < toastH) {
            const int allocW = (std::max)(m_toastDcompW, toastW);
            const int allocH = (std::max)(m_toastDcompH, toastH);
            m_toastFrontCtx.reset();
            m_toastBackCtx.reset();
            HRESULT hr1 = m_dcompDevice->CreateSurface(
                static_cast<UINT>(allocW), static_cast<UINT>(allocH),
                DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED,
                m_toastFrontCtx.surface.GetAddressOf());
            HRESULT hr2 = m_dcompDevice->CreateSurface(
                static_cast<UINT>(allocW), static_cast<UINT>(allocH),
                DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED,
                m_toastBackCtx.surface.GetAddressOf());
            if (FAILED(hr1) || FAILED(hr2) || !m_toastFrontCtx.surface || !m_toastBackCtx.surface) {
                LOG_WARN("创建 DirectComposition Toast 双表面失败: hr1=0x{:X}, hr2=0x{:X}", hr1, hr2);
                return false;
            }
            clearDcompSurfaceLocked(m_toastFrontCtx.surface.Get(), nullptr);
            clearDcompSurfaceLocked(m_toastBackCtx.surface.Get(), nullptr);
            m_toastDcompW = allocW;
            m_toastDcompH = allocH;
            m_hasAllocatedSurfaces.store(true, std::memory_order_release);
        }

        const int surfaceW = m_toastDcompW;
        const int surfaceH = m_toastDcompH;
        int finalCenterX = toastCenterX;
        int finalCenterY = toastCenterY;
        if (!isBannerMode && workArea != nullptr) {
            const POINT anchor = cursorAnchor ? *cursorAnchor : POINT{toastCenterX, toastCenterY};
            const POINT clamped = computeGestureHudCenter(
                m_hudPosition.load(std::memory_order_acquire),
                *workArea, anchor, toastW, toastH, toastScale);
            finalCenterX = clamped.x;
            finalCenterY = clamped.y;
        }
        m_toastOriginX = finalCenterX - surfaceW / 2;
        m_toastOriginY = finalCenterY - surfaceH / 2;

        if (renderToastToSurfaceLocked(m_toastBackCtx, resultText, recognized, excessive, surfaceW, surfaceH, toastScale, 1.0f, pulseIntensity, useBannerFmt)) {
            m_toastDcompVisual->SetContent(m_toastBackCtx.surface.Get());
            std::swap(m_toastFrontCtx, m_toastBackCtx);
            m_toastDcompSurface = m_toastFrontCtx.surface;

            // 硬件级绝对零开销位移：直接通过 DComp Visual SetOffsetX/Y 实现，
            // 彻底消除 Win32 SetWindowPos、USER32 窗口树互斥锁与跨进程同步
            const float localX = static_cast<float>(m_toastOriginX - m_virtualX);
            const float localY = static_cast<float>(m_toastOriginY - m_virtualY);
            if (m_lastToastOriginX != m_toastOriginX || m_lastToastOriginY != m_toastOriginY) {
                m_lastToastOriginX = m_toastOriginX;
                m_lastToastOriginY = m_toastOriginY;
                m_toastDcompVisual->SetOffsetX(localX);
                m_toastDcompVisual->SetOffsetY(localY);
            }
            m_lastToastW = surfaceW;
            m_lastToastH = surfaceH;

            // 硬件级不透明度控制与淡出
            if (m_toastEffectGroup) {
                m_toastEffectGroup->SetOpacity(m_fadeAlpha.load(std::memory_order_relaxed));
            }
            return true;
        }
    }

    // GDI 兼容回退分支（!m_dcompDevice 或 DComp 不可用）：直接叠加绘制到兼容渲染目标并保护淡出时钟
    int gdiFinalCenterX = toastCenterX;
    int gdiFinalCenterY = toastCenterY;
    if (!isBannerMode && workArea != nullptr) {
        const POINT anchor = cursorAnchor ? *cursorAnchor : POINT{toastCenterX, toastCenterY};
        const POINT clamped = computeGestureHudCenter(
            m_hudPosition.load(std::memory_order_acquire),
            *workArea, anchor, toastW, toastH, toastScale);
        gdiFinalCenterX = clamped.x;
        gdiFinalCenterY = clamped.y;
    }
    m_toastOriginX = gdiFinalCenterX - toastW / 2;
    m_toastOriginY = gdiFinalCenterY - toastH / 2;
    if (m_renderTarget && m_memoryDC && m_memoryBits && m_width > 0 && m_height > 0) {
        RECT memRect = {0, 0, m_width, m_height};
        if (SUCCEEDED(m_renderTarget->BindDC(m_memoryDC, &memRect))) {
            GpuSurfaceContext gdiToastCtx;
            m_renderTarget->BeginDraw();
            m_renderTarget->SetTransform(D2D1::Matrix3x2F::Translation(
                static_cast<float>(m_toastOriginX - m_originX),
                static_cast<float>(m_toastOriginY - m_originY)));
            drawToastContentDirect(
                m_renderTarget.Get(),
                gdiToastCtx,
                resultText,
                recognized,
                excessive,
                toastW,
                toastH,
                toastScale,
                m_fadeAlpha,
                pulseIntensity,
                useBannerFmt);
            m_renderTarget->SetTransform(D2D1::Matrix3x2F::Identity());
            if (SUCCEEDED(m_renderTarget->EndDraw())) {
                ensurePremultipliedAlpha(m_memoryBits, m_width, m_height, m_memoryPitch);
                presentLayeredLocked(m_hwnd, m_memoryDC, m_originX, m_originY, m_width, m_height,
                                     outNeedLayeredShow);
            }
        }
        return true;
    }

    return false;
}

// ─────────────────────────────────────────────────────────────────────────────
// 窗口过程
// ─────────────────────────────────────────────────────────────────────────────

LRESULT CALLBACK GestureTrailOverlay::overlayWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "GestureTrailOverlay::overlayWndProc", hwnd, msg, wParam, lParam,
        [&]() -> LRESULT {
            auto* self = reinterpret_cast<GestureTrailOverlay*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));

            switch (msg) {
                case WM_ERASEBKGND:
                    return 1;

                case WM_PAINT: {
                    PAINTSTRUCT ps{};
                    BeginPaint(hwnd, &ps);
                    EndPaint(hwnd, &ps);
                    return 0;
                }

                case WM_GETOBJECT:
                    return tools3000::core::accessibility::respondToOverlayUiaGetObject(
                        hwnd, wParam, lParam,
                        {L"Tools3000.GestureTrail", L"Mouse gesture trail",
                         tools3000::core::accessibility::OverlayUiaRole::Pane, false});

                case WM_GESTURE_ACCESSIBILITY_RESULT:
                    if (self) {
                        std::string result;
                        {
                            std::lock_guard lock(self->m_trailMutex);
                            result = self->m_resultText;
                        }
                        if (!result.empty()) {
                            tools3000::core::accessibility::announceOverlay(
                                hwnd, tools3000::core::WinUtils::utf8ToWstring(result));
                        }
                    }
                    return 0;

                case WM_DISPLAYCHANGE:
                case WM_DPICHANGED: {
                    if (self) {
                        self->m_pacer.invalidateCache();
                        self->requestDisplayTopologySync(msg == WM_DPICHANGED);
                    }
                    return 0;
                }

                case WM_SETTINGCHANGE: {
                    if (self) {
                        self->m_pacer.invalidateCache();
                        self->reloadThemeColors();
                    }
                    return 0;
                }

                case WM_NCHITTEST:
                    return HTTRANSPARENT;

                case WM_NCDESTROY:
                    tools3000::core::accessibility::disconnectOverlayUiaProvider(hwnd);
                    return DefWindowProcW(hwnd, msg, wParam, lParam);

                default:
                    return DefWindowProcW(hwnd, msg, wParam, lParam);
            }
        });
}

void GestureTrailOverlay::requestDisplayTopologySync(bool dpiChanged) noexcept {
    if (dpiChanged) {
        m_displayDpiChangedPending.store(true, std::memory_order_release);
    }
    // 自身 handleDisplayChange() 锁外执行 SetWindowPos 同步触发的 WM_DPICHANGED：
    // 仅记录 DPI 变化，不再二次排入冗余 SetWindowPos。
    if (m_applyingDisplayGeometry) {
        return;
    }
    m_displayChangePending.store(true, std::memory_order_release);
    wakeRender();
}

void GestureTrailOverlay::handleDisplayChange() {
    const bool dpiChanged = m_displayDpiChangedPending.exchange(false, std::memory_order_acq_rel);
    const int rawVx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int rawVy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int rawVw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int rawVh = GetSystemMetrics(SM_CYVIRTUALSCREEN);

    DisplayChangePlan plan{};
    HWND hwnd = nullptr;
    {
        std::lock_guard lock(m_renderMutex);
        const DisplayTopologyGeometry current{m_virtualX, m_virtualY, m_virtualW, m_virtualH};
        const bool hasLiveSurface =
            m_compositorReady && m_dcompDevice && (m_trailSwapChain || m_frontCtx.surface);
        plan = planGestureDisplayTopologyUpdate(
            rawVx, rawVy, rawVw, rawVh, current, hasLiveSurface, false);

        if (plan.ignoreInvalidDisplay) {
            LOG_DEBUG("Display topology unavailable during sleep/screen-off ({}x{}), keeping ({},{}) {}x{}",
                      rawVw, rawVh, m_virtualX, m_virtualY, m_virtualW, m_virtualH);
            m_displayChangeAppliedCount.fetch_add(1, std::memory_order_release);
            return;
        }

        if (dpiChanged) {
            m_textScale = 0.0f;
            m_bannerTextScale = 0.0f;
        }

        if (plan.geometryChanged) {
            m_virtualX = plan.nextGeometry.virtualX;
            m_virtualY = plan.nextGeometry.virtualY;
            m_virtualW = plan.nextGeometry.virtualW;
            m_virtualH = plan.nextGeometry.virtualH;
            m_originX = m_virtualX;
            m_originY = m_virtualY;
            m_width = m_virtualW;
            m_height = m_virtualH;
        }

        if (plan.needSurfaceRelease && m_compositorReady && m_dcompDevice) {
            releaseCompositorSurfacesLocked();
            m_dcompDevice->Commit();
        }
        hwnd = m_hwnd;
    }

    // 严禁在持有 m_renderMutex 期间调用 SetWindowPos：
    // SetWindowPos 可能同步回调 WM_DPICHANGED 重入 overlayWndProc；锁外执行彻底消除 EDEADLK -> 0xC000041D。
    if (plan.needWindowReposition && hwnd && IsWindow(hwnd)) {
        tools3000::core::ScopedFlagGuard applyingGuard(m_applyingDisplayGeometry);
        SetWindowPos(hwnd, nullptr,
                     plan.nextGeometry.virtualX, plan.nextGeometry.virtualY,
                     plan.nextGeometry.virtualW, plan.nextGeometry.virtualH,
                     SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }

    if (m_displayDpiChangedPending.exchange(false, std::memory_order_acq_rel)) {
        std::lock_guard lock(m_renderMutex);
        m_textScale = 0.0f;
        m_bannerTextScale = 0.0f;
    }
    if (m_screenRecordBannerActive.load(std::memory_order_acquire)) {
        m_screenRecordBannerPresented.store(false, std::memory_order_release);
        m_renderRequested.store(true, std::memory_order_release);
        wakeRender();
    }

    m_displayChangeAppliedCount.fetch_add(1, std::memory_order_release);
    if (plan.geometryChanged || plan.needSurfaceRelease) {
        LOG_INFO("Display topology change adapted: virtual screen ({},{}) {}x{}",
                 plan.nextGeometry.virtualX, plan.nextGeometry.virtualY,
                 plan.nextGeometry.virtualW, plan.nextGeometry.virtualH);
    }
}

}  // namespace tools3000::gesture
