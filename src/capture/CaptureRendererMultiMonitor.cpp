// ─────────────────────────────────────────────────────────────────────────────
// CaptureRendererMultiMonitor.cpp — 多屏独立不透明覆盖层渲染、按屏脏区调度与零分配热路径
//
// 职责:
//   1. 为每块物理显示器维护独立无 WS_EX_LAYERED 的 DXGI Flip-Model SwapChain 与单屏尺寸纹理；
//   2. 一次性在 GPU 上预烘焙每块物理屏的静态暗化底图 (dimmedScreenBitmap) 与放大镜像素网格纹理；
//   3. 按「上一帧 ∪ 本帧」逻辑动态影响包络计算每块物理屏的脏区掩码，未受影响副屏 0 绘制 0 Present；
//   4. 接入 DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT 与刷新率自适应帧步调，
//      高回报率鼠标下永不灌爆 GPU/DWM 呈现队列；
//   5. 提供跨视口无损子区域纹理拼接 (drawScreenSubRegion)，确保跨屏接缝放大镜/选区零黑边。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureRendererInternal.h"
#include "capture/CaptureFrameDirtyBounds.h"
#include "capture/CaptureHudPalette.h"
#include "core/logger/Logger.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/RuntimeCapabilities.h"
#include "core/utils/SharedGpuContext.h"
#include <algorithm>
#include <cmath>
#include <utility>

using namespace Microsoft::WRL;

namespace tools3000::capture {

using namespace tools3000::capture::renderer_detail;

D2D1_SIZE_F CaptureRenderer::logicalCanvasSize() const noexcept {
    if (m_logicalCanvasW > 0.5f && m_logicalCanvasH > 0.5f) {
        return D2D1::SizeF(m_logicalCanvasW, m_logicalCanvasH);
    }
    if (m_renderTarget) {
        return m_renderTarget->GetSize();
    }
    return D2D1::SizeF(0.0f, 0.0f);
}

void CaptureRenderer::setDisplayRefreshHz(uint32_t hz) noexcept {
    if (hz >= 30u && hz <= 480u) {
        m_displayRefreshHz = hz;
    }
}

void CaptureRenderer::markAllViewportsDirty() noexcept {
    m_allViewportsDirty = true;
    m_hasPrevFrameVisualBounds = false;
    for (auto& vp : m_viewports) {
        vp.dirty = true;
    }
}

void CaptureRenderer::invalidateToolbarDragSceneCache() noexcept {
    m_singleToolbarDragSceneCache.Reset();
    m_singleToolbarDragSceneCacheKey = {};
    for (auto& vp : m_viewports) {
        vp.toolbarDragSceneCache.Reset();
        vp.toolbarDragSceneCacheKey = {};
    }
}

void CaptureRenderer::releaseViewportSurfaces() noexcept {
    if (m_d2dDeviceContext) {
        m_d2dDeviceContext->SetTarget(nullptr);
    }
    bool detachedAnyVisual = false;
    for (auto& vp : m_viewports) {
        if (vp.dcompVisual && vp.dcompVisualAttached) {
            (void)vp.dcompVisual->SetContent(nullptr);
            vp.dcompVisualAttached = false;
            detachedAnyVisual = true;
        }
        if (vp.dcompTarget) {
            (void)vp.dcompTarget->SetRoot(nullptr);
            detachedAnyVisual = true;
        }
        vp.toolbarDragSceneCache.Reset();
        vp.toolbarDragSceneCacheKey = {};
        vp.dimmedScreenBitmap.Reset();
        vp.screenBitmap.Reset();
        vp.screenTiles.clear();
        vp.screenTilesW = 0;
        vp.screenTilesH = 0;
        vp.targetBitmap.Reset();
        vp.swapChain.Reset();
        vp.dcompVisual.Reset();
        vp.dcompTarget.Reset();
        if (vp.frameLatencyWaitableObject) {
            CloseHandle(vp.frameLatencyWaitableObject);
            vp.frameLatencyWaitableObject = nullptr;
        }
        vp.hwnd = nullptr;
    }
    if (detachedAnyVisual && m_dcompDevice) {
        (void)m_dcompDevice->Commit();
    }
    m_viewports.clear();
    m_viewportSpecsCache.clear();
    m_debugDirtyStrokeBrush.Reset();
    m_debugDirtyFillBrush.Reset();
    m_logicalCanvasW = 0.0f;
    m_logicalCanvasH = 0.0f;
    m_logicalOrigin = {0, 0};
    m_hasPrevFrameVisualBounds = false;
    m_prevFrameVisualBounds = {};
    m_allViewportsDirty = true;
    m_framePacingTimerPending = false;
    m_lastPresentQpc = 0;
    m_lastShortcutAvoidRects.clear();
    m_hasLastShortcutAvoidRects = false;
    m_lastShortcutAvoidQpc = 0;
}

void CaptureRenderer::createSharedHotBrushes() {
    if (!m_renderTarget) return;
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), m_whiteBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.94f), m_blackBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSelectionSoftHalo, m_selSoftHaloBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSelectionOuterFrame, m_selOuterEdgeBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSelectionInnerFrame, m_selInnerCrystalBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleShadow, m_selHandleShadowBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleFill, m_selHandleFillBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleBorder, m_selHandleRingBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kHandleBorderHover, m_selHandleRingHoverBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupeInfoBg, m_loupeInfoBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupePrimaryText, m_loupePrimaryTextBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupeSecondaryText, m_loupeSecondaryTextBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupeCrosshairBand, m_loupeCrosshairBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.16f), m_loupeSeamBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupeKeycapBg, m_loupeKeycapBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kLoupeKeycapText, m_loupeKeycapTextBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.08f), m_loupeShadowOuterBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.14f), m_loupeShadowInnerBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.22f), m_crossShadowBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.28f), m_winOutlineShadowBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f), m_loupeTagBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.28f), m_loupeTagBorderBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.42f), m_loupeSwatchBorderBrush.ReleaseAndGetAddressOf());
}

bool CaptureRenderer::initializeViewports(
    HWND primaryHwnd,
    const std::vector<std::pair<HWND, CaptureMonitorViewportSpec>>& viewports,
    const CaptureMultiMonitorPlan& plan,
    CaptureState& state,
    bool useLayeredPerPixelAlpha,
    bool useTransparentComposition) {
    releaseWindowResources();
    m_hwnd = primaryHwnd;
    m_useLayeredDcTarget = useLayeredPerPixelAlpha;
    m_transparentComposition = (!useLayeredPerPixelAlpha && useTransparentComposition);
    m_logicalOrigin = plan.virtualOrigin;
    m_logicalCanvasW = static_cast<float>(plan.logicalCanvasSize.cx);
    m_logicalCanvasH = static_cast<float>(plan.logicalCanvasSize.cy);
    m_displayRefreshHz = queryMonitorRefreshHz(primaryHwnd);

    if (useLayeredPerPixelAlpha || useTransparentComposition || viewports.empty() ||
        m_rendererPreference == CaptureOverlayRendererPreference::Software) {
        if (createRenderResources(state)) {
            createSharedHotBrushes();
            return true;
        }
        releaseWindowResources();
        return false;
    }

    if (createMultiViewportTargets(viewports, state)) {
        createSharedHotBrushes();
        return true;
    }

    // DirectComposition 不可用时，若窗口仍带有 WS_EX_NOREDIRECTIONBITMAP 则直接返回 false，
    // 由外层 CaptureOverlay 销毁并重建为不带 WS_EX_NOREDIRECTIONBITMAP 的标准窗后再降级 Software D2D，
    // 彻底杜绝把 ID2D1HwndRenderTarget 建在无重定向位图窗口上导致透明不可见！
    const bool hasNoRedir = primaryHwnd &&
        ((GetWindowLongPtrW(primaryHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) != 0);
    if (hasNoRedir) {
        releaseWindowResources();
        return false;
    }

    releaseViewportSurfaces();
    m_logicalOrigin = plan.virtualOrigin;
    m_logicalCanvasW = static_cast<float>(plan.logicalCanvasSize.cx);
    m_logicalCanvasH = static_cast<float>(plan.logicalCanvasSize.cy);
    if (createRenderResources(state)) {
        createSharedHotBrushes();
        return true;
    }
    releaseWindowResources();
    return false;
}

bool CaptureRenderer::createMultiViewportTargets(
    const std::vector<std::pair<HWND, CaptureMonitorViewportSpec>>& viewports,
    CaptureState& state) {
    if (m_rendererPreference == CaptureOverlayRendererPreference::Software) {
        return false;
    }

    HRESULT hr = S_OK;
    if (!m_d2dFactory) {
        hr = tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf());
        if (FAILED(hr) || !m_d2dFactory) return false;
    }
    if (!m_dwriteFactory) {
        hr = DWriteCreateFactory(
            DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
            reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf()));
        if (FAILED(hr) || !m_dwriteFactory) return false;
    }
    if (!updateDpiScale(state.dpiScale)) return false;

    ComPtr<ID3D11Device> d3dDev;
    ComPtr<ID3D11DeviceContext> d3dCtx;
    ComPtr<ID2D1Device> d2dDev;
    ComPtr<IDXGIFactory2> dxgiFac;
    ComPtr<IDCompositionDevice> dcompDev;
    if (FAILED(tools3000::core::gpu::acquireSharedD2DDevice(
            d3dDev.GetAddressOf(), d3dCtx.GetAddressOf(),
            d2dDev.GetAddressOf(), dxgiFac.GetAddressOf())) ||
        !d3dDev || !d2dDev || !dxgiFac) {
        return false;
    }
    if (FAILED(tools3000::core::gpu::acquireSharedDCompositionDevice(dcompDev.GetAddressOf())) ||
        !dcompDev) {
        LOG_WARN("CaptureRenderer: IDCompositionDevice unavailable, requesting software D2D fallback");
        return false;
    }

    ComPtr<ID2D1DeviceContext> dc;
    if (FAILED(d2dDev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, dc.GetAddressOf())) || !dc) {
        return false;
    }
    dc->SetDpi(96.0f, 96.0f);

    std::vector<MonitorViewportSurface> created;
    created.reserve(viewports.size());
    std::vector<CaptureMonitorViewportSpec> specsCache;
    specsCache.reserve(viewports.size());
    bool anyPremultiplied = false;

    auto rollbackCreated = [&]() noexcept {
        bool detached = false;
        for (auto& c : created) {
            if (c.dcompVisual && c.dcompVisualAttached) {
                (void)c.dcompVisual->SetContent(nullptr);
                detached = true;
            }
            if (c.dcompTarget) {
                (void)c.dcompTarget->SetRoot(nullptr);
                detached = true;
            }
            if (c.frameLatencyWaitableObject) {
                CloseHandle(c.frameLatencyWaitableObject);
                c.frameLatencyWaitableObject = nullptr;
            }
        }
        if (detached && dcompDev) {
            (void)dcompDev->Commit();
        }
    };

    for (const auto& [vpHwnd, spec] : viewports) {
        if (!vpHwnd || !IsWindow(vpHwnd) || spec.width <= 0 || spec.height <= 0 ||
            (GetWindowLongPtrW(vpHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP) == 0) {
            rollbackCreated();
            return false;
        }

        // DirectComposition 硬件合成管线（与 Win11 Snipping Tool 同源）：
        // 1. 彻底告别裸全屏 CreateSwapChainForHwnd(FLIP_DISCARD)，100% 免疫 Win11 26H2 + NVIDIA DirectFlip/MPO 黑屏；
        // 2. 首选 DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL + DXGI_ALPHA_MODE_IGNORE（兼顾合法 Present1 脏区提交与不透明零混合开销）；
        // 3. 阶梯兼容回退仅在 Composition 交换链内部降级，绝不回落至有黑屏风险的裸 HWND FLIP_DISCARD。
        struct CompositionAttempt {
            DXGI_SWAP_EFFECT swapEffect;
            DXGI_ALPHA_MODE alphaMode;
            UINT flags;
        };
        constexpr CompositionAttempt kAttempts[] = {
            {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_IGNORE,        DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT},
            {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_IGNORE,        0u},
            {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT},
            {DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_ALPHA_MODE_PREMULTIPLIED, 0u},
            {DXGI_SWAP_EFFECT_FLIP_DISCARD,    DXGI_ALPHA_MODE_PREMULTIPLIED, 0u},
        };

        ComPtr<IDXGISwapChain1> sc;
        DXGI_SWAP_CHAIN_DESC1 chosenDesc{};
        hr = E_FAIL;
        for (const auto& attempt : kAttempts) {
            DXGI_SWAP_CHAIN_DESC1 scd{};
            scd.Width = static_cast<UINT>(spec.width);
            scd.Height = static_cast<UINT>(spec.height);
            scd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            scd.Stereo = FALSE;
            scd.SampleDesc.Count = 1;
            scd.SampleDesc.Quality = 0;
            scd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
            scd.BufferCount = 2;
            scd.Scaling = DXGI_SCALING_STRETCH;
            scd.SwapEffect = attempt.swapEffect;
            scd.AlphaMode = attempt.alphaMode;
            scd.Flags = attempt.flags;

            hr = dxgiFac->CreateSwapChainForComposition(d3dDev.Get(), &scd, nullptr, sc.ReleaseAndGetAddressOf());
            if (SUCCEEDED(hr) && sc) {
                chosenDesc = scd;
                break;
            }
        }
        if (FAILED(hr) || !sc) {
            LOG_WARN("CaptureRenderer: CreateSwapChainForComposition failed for viewport {}x{} (hr=0x{:08X})",
                     spec.width, spec.height, static_cast<unsigned>(hr));
            rollbackCreated();
            return false;
        }

        ComPtr<IDCompositionTarget> dcompTarget;
        ComPtr<IDCompositionVisual> dcompVisual;
        if (FAILED(hr = dcompDev->CreateTargetForHwnd(vpHwnd, TRUE, dcompTarget.GetAddressOf())) || !dcompTarget ||
            FAILED(hr = dcompDev->CreateVisual(dcompVisual.GetAddressOf())) || !dcompVisual ||
            FAILED(hr = dcompVisual->SetContent(sc.Get())) ||
            FAILED(hr = dcompTarget->SetRoot(dcompVisual.Get()))) {
            LOG_WARN("CaptureRenderer: DirectComposition visual binding failed for viewport {}x{} (hr=0x{:08X})",
                     spec.width, spec.height, static_cast<unsigned>(hr));
            rollbackCreated();
            return false;
        }

        HANDLE waitableObj = nullptr;
        if ((chosenDesc.Flags & DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT) != 0) {
            ComPtr<IDXGISwapChain2> sc2;
            if (SUCCEEDED(sc.As(&sc2)) && sc2) {
                (void)sc2->SetMaximumFrameLatency(1);
                waitableObj = sc2->GetFrameLatencyWaitableObject();
            }
        }

        const D2D1_ALPHA_MODE d2dAlpha = multi_monitor_policy::resolveD2DAlphaModeForSwapChain(chosenDesc.AlphaMode);
        if (d2dAlpha == D2D1_ALPHA_MODE_PREMULTIPLIED) {
            anyPremultiplied = true;
        }

        ComPtr<IDXGISurface> backBuffer;
        ComPtr<ID2D1Bitmap1> targetBmp;
        if (FAILED(hr = sc->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf()))) || !backBuffer ||
            FAILED(hr = dc->CreateBitmapFromDxgiSurface(
                backBuffer.Get(),
                D2D1::BitmapProperties1(
                    D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, d2dAlpha),
                    96.0f, 96.0f),
                targetBmp.GetAddressOf())) || !targetBmp) {
            LOG_WARN("CaptureRenderer: CreateBitmapFromDxgiSurface failed for viewport {}x{} (hr=0x{:08X})",
                     spec.width, spec.height, static_cast<unsigned>(hr));
            if (waitableObj) CloseHandle(waitableObj);
            (void)dcompVisual->SetContent(nullptr);
            (void)dcompTarget->SetRoot(nullptr);
            rollbackCreated();
            return false;
        }

        MonitorViewportSurface surf{};
        surf.hwnd = vpHwnd;
        surf.spec = spec;
        surf.swapChain = std::move(sc);
        surf.dcompTarget = std::move(dcompTarget);
        surf.dcompVisual = std::move(dcompVisual);
        surf.swapEffect = chosenDesc.SwapEffect;
        surf.alphaMode = chosenDesc.AlphaMode;
        surf.dcompVisualAttached = true;
        surf.frameLatencyWaitableObject = waitableObj;
        surf.targetBitmap = std::move(targetBmp);
        surf.hasPresentedOnce = false;
        surf.dirty = true;
        created.push_back(std::move(surf));
        specsCache.push_back(spec);
    }

    if (created.empty()) return false;
    if (FAILED(hr = dcompDev->Commit())) {
        LOG_WARN("CaptureRenderer: initial DirectComposition Commit failed (hr=0x{:08X})",
                 static_cast<unsigned>(hr));
        rollbackCreated();
        return false;
    }

    // 预乘透明表面统一使用灰度抗锯齿，杜绝 ClearType 写 0-alpha 破洞；不透明 IGNORE 表面保留清晰默认渲染
    dc->SetTextAntialiasMode(
        anyPremultiplied ? D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE : D2D1_TEXT_ANTIALIAS_MODE_DEFAULT);

    // 绑定主宿主视口作为默认活跃目标，使初始化阶段的画刷/位图创建无缝复用单一 ID2D1DeviceContext
    size_t primaryIdx = 0;
    for (size_t i = 0; i < created.size(); ++i) {
        if (created[i].hwnd == m_hwnd || created[i].spec.isPrimaryHost) {
            primaryIdx = i;
            break;
        }
    }
    dc->SetTarget(created[primaryIdx].targetBitmap.Get());
    m_dcompDevice = std::move(dcompDev);
    m_d2dDeviceContext = std::move(dc);
    m_swapChain = created[primaryIdx].swapChain;
    m_swapChainTarget = created[primaryIdx].targetBitmap;
    m_renderTarget = m_d2dDeviceContext;
    m_debugDirtyStrokeBrush.Reset();
    m_debugDirtyFillBrush.Reset();
    const bool hwIsSoftware = renderer_detail::detectSoftwareAdapterFromD3D11Device(d3dDev.Get());
    tools3000::core::RuntimeCapabilities::instance().updateDetectedSoftwareAdapter(hwIsSoftware);
    m_isSoftwareAdapter = hwIsSoftware ||
        (tools3000::core::RuntimeCapabilities::instance().snapshot().renderTier ==
         tools3000::core::RenderTier::SoftwareWarp);
    m_activeBackendName = (created[primaryIdx].swapEffect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL)
        ? "dcomp_flip_seq"
        : "dcomp_flip_discard";
    m_firstPresentLogged = false;
    m_viewports = std::move(created);
    m_viewportSpecsCache = std::move(specsCache);
    m_allViewportsDirty = true;

    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(0, 0, 0, 0.5f), m_dimBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kSizeHudBg, m_infoBgBrush.ReleaseAndGetAddressOf());
    m_renderTarget->CreateSolidColorBrush(CaptureHudPalette::kPrimaryText, m_infoTextBrush.ReleaseAndGetAddressOf());
    applyThemeColors();
    return true;
}

bool CaptureRenderer::bakeViewportDimmedBitmap(MonitorViewportSurface& vp) {
    vp.dimmedScreenBitmap.Reset();
    if (!m_d2dDeviceContext || !m_dimBrush || vp.spec.width <= 0 || vp.spec.height <= 0) {
        return false;
    }
    if (!vp.screenBitmap && vp.screenTiles.empty()) {
        return false;
    }

    ComPtr<ID2D1Bitmap1> dimmed;
    const auto props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    if (FAILED(m_d2dDeviceContext->CreateBitmap(
            D2D1::SizeU(static_cast<UINT32>(vp.spec.width), static_cast<UINT32>(vp.spec.height)),
            nullptr, 0, props, dimmed.GetAddressOf())) || !dimmed) {
        return false;
    }

    ComPtr<ID2D1Image> prevTarget;
    m_d2dDeviceContext->GetTarget(prevTarget.GetAddressOf());
    m_d2dDeviceContext->SetTarget(dimmed.Get());
    m_d2dDeviceContext->BeginDraw();
    m_d2dDeviceContext->SetTransform(D2D1::Matrix3x2F::Identity());
    const D2D1_RECT_F fullLocal = D2D1::RectF(
        0.0f, 0.0f, static_cast<float>(vp.spec.width), static_cast<float>(vp.spec.height));
    if (vp.screenBitmap) {
        m_d2dDeviceContext->DrawBitmap(vp.screenBitmap.Get(), fullLocal, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
    } else if (!vp.screenTiles.empty()) {
        drawTiledRegion(vp.screenTiles, vp.screenTilesW, vp.screenTilesH,
                        fullLocal, fullLocal, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
    }
    m_d2dDeviceContext->FillRectangle(fullLocal, m_dimBrush.Get());
    const HRESULT hr = m_d2dDeviceContext->EndDraw();
    m_d2dDeviceContext->SetTarget(prevTarget.Get());
    if (FAILED(hr)) {
        return false;
    }
    vp.dimmedScreenBitmap = std::move(dimmed);
    return true;
}

bool CaptureRenderer::uploadMultiViewportBitmaps(const cv::Mat& bgra, D2D1_ALPHA_MODE alphaMode) {
    if (m_viewports.empty() || !m_renderTarget || bgra.empty() || bgra.channels() != 4) {
        return false;
    }
    const UINT32 hwMaxSize = m_renderTarget->GetMaximumBitmapSize();
    const UINT32 safeMaxBmp = (hwMaxSize > 0) ? (std::min)(hwMaxSize, 16384u) : 4096u;
    const auto props = D2D1::BitmapProperties(
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode));

    for (auto& vp : m_viewports) {
        vp.screenBitmap.Reset();
        vp.dimmedScreenBitmap.Reset();
        vp.screenTiles.clear();
        vp.screenTilesW = 0;
        vp.screenTilesH = 0;

        const cv::Rect roi = cv::Rect(vp.spec.logicalOffsetX, vp.spec.logicalOffsetY, vp.spec.width, vp.spec.height) &
                             cv::Rect(0, 0, bgra.cols, bgra.rows);
        if (roi.width <= 0 || roi.height <= 0) {
            return false;
        }
        cv::Mat slice = bgra(roi);
        if (static_cast<UINT32>(slice.cols) <= safeMaxBmp &&
            static_cast<UINT32>(slice.rows) <= safeMaxBmp) {
            const HRESULT hr = m_renderTarget->CreateBitmap(
                D2D1::SizeU(static_cast<UINT32>(slice.cols), static_cast<UINT32>(slice.rows)),
                slice.data, static_cast<UINT32>(slice.step[0]), props, vp.screenBitmap.GetAddressOf());
            if (FAILED(hr) || !vp.screenBitmap) {
                vp.screenBitmap.Reset();
                if (!rebuildBitmapTiles(slice, alphaMode, vp.screenTiles, vp.screenTilesW, vp.screenTilesH)) {
                    return false;
                }
            } else {
                vp.screenTilesW = slice.cols;
                vp.screenTilesH = slice.rows;
            }
        } else {
            if (!rebuildBitmapTiles(slice, alphaMode, vp.screenTiles, vp.screenTilesW, vp.screenTilesH)) {
                return false;
            }
        }
        (void)bakeViewportDimmedBitmap(vp);
        vp.dirty = true;
    }

    // 单视口模式同步镜像 m_screenBitmap，确保内部既有单纹理判断无缝工作；
    // 多视口模式下彻底释放巨型 54MB 单纹理，仅保留按物理屏裁剪的轻量化单屏纹理。
    if (m_viewports.size() == 1) {
        m_screenBitmap = m_viewports.front().screenBitmap;
        m_screenTiles = m_viewports.front().screenTiles;
        m_screenTilesW = m_viewports.front().screenTilesW;
        m_screenTilesH = m_viewports.front().screenTilesH;
    } else {
        m_screenBitmap.Reset();
        m_screenTiles.clear();
        m_screenTilesW = bgra.cols;
        m_screenTilesH = bgra.rows;
    }

    if (!m_useLayeredDcTarget) {
        rebuildBlurredBackdropBitmap(bgra);
    }
    markAllViewportsDirty();
    invalidate(true);
    return true;
}

void CaptureRenderer::ensureLoupeGridBitmap(float scale) {
    if (!m_d2dDeviceContext) return;
    if (m_loupeGridBitmap && std::abs(m_loupeGridScale - scale) < 0.01f) return;

    m_loupeGridBitmap.Reset();
    constexpr float zoom = 8.0f;
    constexpr int gridCountX = 27;
    constexpr int gridCountY = 13;
    const float wF = gridCountX * zoom * scale;
    const float hF = gridCountY * zoom * scale;
    const UINT32 bmpW = (std::max)(1u, static_cast<UINT32>(std::ceil(wF)));
    const UINT32 bmpH = (std::max)(1u, static_cast<UINT32>(std::ceil(hF)));

    ComPtr<ID2D1Bitmap1> gridBmp;
    const auto props = D2D1::BitmapProperties1(
        D2D1_BITMAP_OPTIONS_TARGET,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    if (FAILED(m_d2dDeviceContext->CreateBitmap(D2D1::SizeU(bmpW, bmpH), nullptr, 0, props, gridBmp.GetAddressOf())) ||
        !gridBmp) {
        return;
    }

    ComPtr<ID2D1SolidColorBrush> gridBrush;
    if (FAILED(m_d2dDeviceContext->CreateSolidColorBrush(
            D2D1::ColorF(0.76f, 0.80f, 0.86f, 0.24f), gridBrush.GetAddressOf())) || !gridBrush) {
        return;
    }

    ComPtr<ID2D1Image> prevTarget;
    m_d2dDeviceContext->GetTarget(prevTarget.GetAddressOf());
    m_d2dDeviceContext->SetTarget(gridBmp.Get());
    m_d2dDeviceContext->BeginDraw();
    m_d2dDeviceContext->SetTransform(D2D1::Matrix3x2F::Identity());
    m_d2dDeviceContext->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
    for (int i = 0; i <= gridCountY; ++i) {
        const float yOff = i * zoom * scale;
        m_d2dDeviceContext->DrawLine(D2D1::Point2F(0.0f, yOff), D2D1::Point2F(wF, yOff), gridBrush.Get(), 0.75f);
    }
    for (int i = 0; i <= gridCountX; ++i) {
        const float xOff = i * zoom * scale;
        m_d2dDeviceContext->DrawLine(D2D1::Point2F(xOff, 0.0f), D2D1::Point2F(xOff, hF), gridBrush.Get(), 0.75f);
    }
    const HRESULT hr = m_d2dDeviceContext->EndDraw();
    m_d2dDeviceContext->SetTarget(prevTarget.Get());
    if (SUCCEEDED(hr)) {
        m_loupeGridBitmap = std::move(gridBmp);
        m_loupeGridScale = scale;
    }
}

void CaptureRenderer::drawViewportScreenBase(const MonitorViewportSurface* vp, bool dimmed) {
    if (!m_renderTarget) return;
    if (vp) {
        const D2D1_RECT_F localFull = D2D1::RectF(
            0.0f, 0.0f, static_cast<float>(vp->spec.width), static_cast<float>(vp->spec.height));
        if (dimmed && vp->dimmedScreenBitmap) {
            m_renderTarget->DrawBitmap(
                vp->dimmedScreenBitmap.Get(), localFull, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
            return;
        }
        if (vp->screenBitmap) {
            m_renderTarget->DrawBitmap(
                vp->screenBitmap.Get(), localFull, 1.0f, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
        } else if (!vp->screenTiles.empty() && vp->screenTilesW > 0 && vp->screenTilesH > 0) {
            drawTiledRegion(vp->screenTiles, vp->screenTilesW, vp->screenTilesH,
                            localFull, localFull, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR);
        }
        if (dimmed && m_dimBrush) {
            m_renderTarget->FillRectangle(localFull, m_dimBrush.Get());
        }
        return;
    }

    const auto sz = logicalCanvasSize();
    const D2D1_RECT_F full = D2D1::RectF(0.0f, 0.0f, sz.width, sz.height);
    if (m_screenBitmap) {
        m_renderTarget->DrawBitmap(m_screenBitmap.Get(), full);
    } else if (!m_screenTiles.empty() && m_screenTilesW > 0 && m_screenTilesH > 0) {
        const D2D1_RECT_F fullSrc = D2D1::RectF(
            0.0f, 0.0f, static_cast<float>(m_screenTilesW), static_cast<float>(m_screenTilesH));
        drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH,
                        full, fullSrc, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
    }
    if (dimmed && m_dimBrush) {
        m_renderTarget->FillRectangle(full, m_dimBrush.Get());
    }
}

void CaptureRenderer::drawScreenSubRegion(
    const D2D1_RECT_F& dstLogical,
    const D2D1_RECT_F& srcLogical,
    D2D1_BITMAP_INTERPOLATION_MODE interp,
    bool highQualityCubic) {
    if (!m_renderTarget) return;
    const float srcW = srcLogical.right - srcLogical.left;
    const float srcH = srcLogical.bottom - srcLogical.top;
    const float dstW = dstLogical.right - dstLogical.left;
    const float dstH = dstLogical.bottom - dstLogical.top;
    if (srcW <= 0.001f || srcH <= 0.001f || dstW <= 0.001f || dstH <= 0.001f) return;

    // 多视口跨屏无缝拼接路径（单视口与多视口均可零拷贝命中对应物理屏纹理）
    if (!m_viewports.empty()) {
        const float scaleX = dstW / srcW;
        const float scaleY = dstH / srcH;
        ComPtr<ID2D1DeviceContext> dc;
        if (highQualityCubic) {
            m_renderTarget.As(&dc);
        }
        for (const auto& vp : m_viewports) {
            if (!vp.screenBitmap && vp.screenTiles.empty()) continue;
            const float vx0 = static_cast<float>(vp.spec.logicalOffsetX);
            const float vy0 = static_cast<float>(vp.spec.logicalOffsetY);
            const float vx1 = vx0 + static_cast<float>(vp.spec.width);
            const float vy1 = vy0 + static_cast<float>(vp.spec.height);

            const float ix0 = (std::max)(srcLogical.left, vx0);
            const float iy0 = (std::max)(srcLogical.top, vy0);
            const float ix1 = (std::min)(srcLogical.right, vx1);
            const float iy1 = (std::min)(srcLogical.bottom, vy1);
            if (ix1 <= ix0 || iy1 <= iy0) continue;

            const D2D1_RECT_F localSrc = D2D1::RectF(ix0 - vx0, iy0 - vy0, ix1 - vx0, iy1 - vy0);
            const D2D1_RECT_F subDst = D2D1::RectF(
                dstLogical.left + (ix0 - srcLogical.left) * scaleX,
                dstLogical.top + (iy0 - srcLogical.top) * scaleY,
                dstLogical.left + (ix1 - srcLogical.left) * scaleX,
                dstLogical.top + (iy1 - srcLogical.top) * scaleY);

            if (vp.screenBitmap) {
                if (dc) {
                    dc->DrawBitmap(vp.screenBitmap.Get(), &subDst, 1.0f,
                                   D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, &localSrc, nullptr);
                } else {
                    m_renderTarget->DrawBitmap(vp.screenBitmap.Get(), subDst, 1.0f, interp, localSrc);
                }
            } else {
                drawTiledRegion(vp.screenTiles, vp.screenTilesW, vp.screenTilesH,
                                subDst, localSrc, interp, highQualityCubic);
            }
        }
        return;
    }

    if (m_screenBitmap) {
        ComPtr<ID2D1DeviceContext> dc;
        if (highQualityCubic && SUCCEEDED(m_renderTarget.As(&dc)) && dc) {
            dc->DrawBitmap(m_screenBitmap.Get(), &dstLogical, 1.0f,
                           D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, &srcLogical, nullptr);
        } else {
            m_renderTarget->DrawBitmap(m_screenBitmap.Get(), dstLogical, 1.0f, interp, srcLogical);
        }
    } else if (!m_screenTiles.empty() && m_screenTilesW > 0 && m_screenTilesH > 0) {
        drawTiledRegion(m_screenTiles, m_screenTilesW, m_screenTilesH,
                        dstLogical, srcLogical, interp, highQualityCubic);
    }
}

CaptureFrameVisualBounds CaptureRenderer::collectFrameVisualBounds(const CaptureState& state) const {
    const D2D1_SIZE_F canvas = logicalCanvasSize();
    const float curFx = static_cast<float>(state.currentCursor.x);
    const float curFy = static_cast<float>(state.currentCursor.y);
    D2D1_RECT_F curMon{}, curWork{};
    resolveMonitorBoundsInCanvas(curFx, curFy, canvas, curMon, curWork);
    return collectDynamicHudBounds(state, canvas, curMon, curWork, &m_lastFloatingToastRect);
}

void CaptureRenderer::drawDebugDirtyRectsOverlay(
    const CaptureViewportDirtyPlan& dirtyPlan,
    int viewportW,
    int viewportH) noexcept {
    if (!m_d2dDeviceContext || viewportW <= 0 || viewportH <= 0) {
        return;
    }

    constexpr D2D1_COLOR_F kDirtyStrokeColor = {1.0f, 48.0f / 255.0f, 48.0f / 255.0f, 0.85f};
    constexpr D2D1_COLOR_F kDirtyFillColor = {1.0f, 48.0f / 255.0f, 48.0f / 255.0f, 0.08f};
    constexpr float kDirtyStrokeWidthPx = 2.0f;
    constexpr float kDirtyStrokeInsetPx = 1.0f;

    if (!m_debugDirtyStrokeBrush) {
        (void)m_d2dDeviceContext->CreateSolidColorBrush(
            kDirtyStrokeColor, m_debugDirtyStrokeBrush.ReleaseAndGetAddressOf());
    }
    if (!m_debugDirtyFillBrush) {
        (void)m_d2dDeviceContext->CreateSolidColorBrush(
            kDirtyFillColor, m_debugDirtyFillBrush.ReleaseAndGetAddressOf());
    }
    if (!m_debugDirtyStrokeBrush || !m_debugDirtyFillBrush) {
        return;
    }

    auto drawOneRect = [&](const RECT& rawRect) noexcept {
        const float maxW = static_cast<float>(viewportW);
        const float maxH = static_cast<float>(viewportH);
        const float l = std::clamp(static_cast<float>(rawRect.left), 0.0f, maxW);
        const float t = std::clamp(static_cast<float>(rawRect.top), 0.0f, maxH);
        const float r = std::clamp(static_cast<float>(rawRect.right), 0.0f, maxW);
        const float b = std::clamp(static_cast<float>(rawRect.bottom), 0.0f, maxH);
        if (r <= l || b <= t) {
            return;
        }
        const D2D1_RECT_F fillRect = D2D1::RectF(l, t, r, b);
        m_d2dDeviceContext->FillRectangle(fillRect, m_debugDirtyFillBrush.Get());

        const float insetX = (r - l > kDirtyStrokeWidthPx) ? kDirtyStrokeInsetPx : 0.0f;
        const float insetY = (b - t > kDirtyStrokeWidthPx) ? kDirtyStrokeInsetPx : 0.0f;
        const D2D1_RECT_F strokeRect = D2D1::RectF(
            l + insetX, t + insetY, r - insetX, b - insetY);
        if (strokeRect.right > strokeRect.left && strokeRect.bottom > strokeRect.top) {
            m_d2dDeviceContext->DrawRectangle(
                strokeRect, m_debugDirtyStrokeBrush.Get(), kDirtyStrokeWidthPx);
        }
    };

    if (!dirtyPlan.presentDirtyRects.empty()) {
        for (const RECT& rc : dirtyPlan.presentDirtyRects) {
            drawOneRect(rc);
        }
    } else if (dirtyPlan.fullViewport) {
        drawOneRect(RECT{0, 0, viewportW, viewportH});
    }
}

HRESULT CaptureRenderer::presentViewportSwapChain(
    MonitorViewportSurface& vp,
    const CaptureViewportDirtyPlan& dirtyPlan) noexcept {
    if (!vp.swapChain) return S_OK;
    HRESULT hr = S_OK;
    // 严格遵守 DXGI 契约：仅 FLIP_SEQUENTIAL 允许携带 pDirtyRects 局部提交，FLIP_DISCARD 强制全帧 Present(0, 0)
    if (multi_monitor_policy::canUsePartialPresent1(vp.swapEffect, vp.hasPresentedOnce, dirtyPlan)) {
        DXGI_PRESENT_PARAMETERS pp{};
        pp.DirtyRectsCount = static_cast<UINT>(dirtyPlan.presentDirtyRects.size());
        pp.pDirtyRects = const_cast<RECT*>(dirtyPlan.presentDirtyRects.data());
        pp.pScrollRect = nullptr;
        pp.pScrollOffset = nullptr;
        hr = vp.swapChain->Present1(0, 0, &pp);
        if (hr == DXGI_ERROR_INVALID_CALL) {
            hr = vp.swapChain->Present(0, 0);
        }
    } else {
        hr = vp.swapChain->Present(0, 0);
    }
    if (hr == DXGI_STATUS_OCCLUDED) {
        hr = S_OK;
    }
    if (!m_firstPresentLogged) {
        m_firstPresentLogged = true;
        if (SUCCEEDED(hr)) {
            LOG_INFO(
                "CaptureOverlay first frame presented: backend={}, pref={}, adapter={}, swapEffect={}, viewports={}, hr=0x{:08X}",
                m_activeBackendName.empty() ? "dcomp" : m_activeBackendName,
                multi_monitor_policy::overlayRendererPreferenceToString(m_rendererPreference),
                tools3000::core::gpu::describeSharedGpuAdapter(),
                multi_monitor_policy::swapEffectToString(vp.swapEffect),
                m_viewports.size(),
                static_cast<uint32_t>(hr));
        } else {
            LOG_WARN(
                "CaptureOverlay first frame present failed: backend={}, pref={}, adapter={}, swapEffect={}, viewports={}, hr=0x{:08X}",
                m_activeBackendName.empty() ? "dcomp" : m_activeBackendName,
                multi_monitor_policy::overlayRendererPreferenceToString(m_rendererPreference),
                tools3000::core::gpu::describeSharedGpuAdapter(),
                multi_monitor_policy::swapEffectToString(vp.swapEffect),
                m_viewports.size(),
                static_cast<uint32_t>(hr));
        }
    }
    if (SUCCEEDED(hr)) {
        vp.hasPresentedOnce = true;
    }
    return hr;
}

void CaptureRenderer::invalidate(bool urgent) {
    m_needsRender = true;
    if (!m_hwnd) return;
    if (m_useLayeredDcTarget) {
        // 分层透明窗同样接入纯 QPC 刷新率步调合并（urgent == false 时），
        // 避免 1000Hz 高回报率鼠标在消息队列无限轰炸 UpdateLayeredWindowIndirect，且挂接尾帧定时器绝不丢尾帧。
        if (!urgent) {
            const double elapsedMs = (m_lastPresentQpc > 0)
                ? qpcElapsedMs(m_lastPresentQpc, queryQpcNow())
                : 1e6;
            const double pacingMs = multi_monitor_policy::resolveFramePacingIntervalMs(m_displayRefreshHz);
            if (multi_monitor_policy::shouldDeferInvalidateForPacing(
                    elapsedMs, pacingMs, /*urgentFullSync=*/false)) {
                if (!m_framePacingTimerPending && IsWindow(m_hwnd)) {
                    m_framePacingTimerPending = true;
                    const UINT delayMs = multi_monitor_policy::resolveRemainingPacingDelayMs(elapsedMs, pacingMs);
                    SetTimer(m_hwnd, kFramePacingTimerId, delayMs, nullptr);
                }
                return;
            }
        }
        if (m_framePacingTimerPending && IsWindow(m_hwnd)) {
            KillTimer(m_hwnd, kFramePacingTimerId);
            m_framePacingTimerPending = false;
        }
        if (!m_layeredPresentPosted) {
            m_layeredPresentPosted = true;
            PostMessageW(m_hwnd, kLayeredPresentMsg, 0, 0);
        }
        return;
    }

    if (!urgent && (!m_viewports.empty() || m_swapChain != nullptr)) {
        // 纯 QPC 刷新率自适应步调（#506 / #513 / #514）：
        // 严禁在此轮询 WaitForSingleObject(vp.frameLatencyWaitableObject, 0)！
        // DXGI FrameLatencyWaitableObject 是信号量，在 invalidate() 中轮询会永久耗尽未呈现副屏信号量并提前耗尽当前屏令牌，
        // 迫使拖框落入粗粒度 SetTimer (15.6~31.2ms)。此处仅依据 QPC 间隔节拍：
        // - 越过步调间隔后立刻撤除尾帧定时器并 InvalidateRect，连续拖拽实现真 60~240Hz 丝滑跟手；
        // - 步调窗口内合并高回报率鼠标冗余事件，并挂接尾帧定时器确保停手后最后位置 100% 呈现。
        const double elapsedMs = (m_lastPresentQpc > 0)
            ? qpcElapsedMs(m_lastPresentQpc, queryQpcNow())
            : 1e6;
        const double pacingMs = multi_monitor_policy::resolveFramePacingIntervalMs(m_displayRefreshHz);
        if (multi_monitor_policy::shouldDeferInvalidateForPacing(
                elapsedMs, pacingMs, /*urgentFullSync=*/false)) {
            if (!m_framePacingTimerPending && IsWindow(m_hwnd)) {
                m_framePacingTimerPending = true;
                const UINT delayMs = multi_monitor_policy::resolveRemainingPacingDelayMs(elapsedMs, pacingMs);
                SetTimer(m_hwnd, kFramePacingTimerId, delayMs, nullptr);
            }
            return;
        }
    }

    if (m_framePacingTimerPending && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kFramePacingTimerId);
        m_framePacingTimerPending = false;
    }
    InvalidateRect(m_hwnd, nullptr, FALSE);
}

void CaptureRenderer::flushPendingPacedRender(CaptureState& state) {
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, kFramePacingTimerId);
    }
    m_framePacingTimerPending = false;
    m_layeredPresentPosted = false;
    if (m_needsRender && state.state.load() != OverlayState::Idle) {
        render(state, nullptr);
    }
}

void CaptureRenderer::renderAllDirtyViewports(CaptureState& state, HWND onlyViewportHwnd) {
    if (m_viewports.empty() || !m_d2dDeviceContext) return;

    const auto recoverFromDeviceLoss = [this](HRESULT hr) {
        if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
            LOG_WARN("CaptureRenderer: multi-viewport device lost (hr=0x{:08X}), invalidating shared GPU device",
                     static_cast<uint32_t>(hr));
            tools3000::core::gpu::invalidateSharedD2DDevice();
            m_markupCacheDirty = true;
            m_needsRender = true;
            markAllViewportsDirty();
        }
    };

    applyThemeColors();
    const bool useDragSceneCache = canUseToolbarDragSceneCache(state);
    if (!useDragSceneCache) {
        invalidateToolbarDragSceneCache();
    }

    const FloatingGlassBar::ScopedDisplayPalette scopedPalette(&m_cachedThemePalette);
    const bool fastGlassMode = multi_monitor_policy::shouldUseFastGlassMode(
        state.isDraggingToolbar, m_isSoftwareAdapter);
    const FloatingGlassBar::ScopedFastInteractiveMode fastGlassScope(fastGlassMode);
    const FloatingGlassBar::GlassBackdropContext glassBackdropCtx{
        m_d2dFactory.Get(),
        m_blurredBackdropBitmap.Get(),
        logicalCanvasSize(),
    };
    const FloatingGlassBar::ScopedGlassBackdrop glassBackdropScope(
        (!fastGlassMode && m_blurredBackdropBitmap) ? &glassBackdropCtx : nullptr);

    // 若指定单副屏曝光补绘（如系统 WM_PAINT），仅补画那一块物理屏；
    // 否则按「上一帧 ∪ 本帧」视觉影响包络精确过滤脏视口，无关副屏 0 绘制 0 Present！
    std::vector<CaptureViewportDirtyPlan> dirtyPlans;
    CaptureFrameVisualBounds currBounds{};
    bool forceAll = false;
    if (onlyViewportHwnd != nullptr) {
        dirtyPlans.resize(m_viewports.size());
        for (size_t i = 0; i < m_viewports.size(); ++i) {
            if (m_viewports[i].hwnd == onlyViewportHwnd) {
                dirtyPlans[i].dirty = true;
                dirtyPlans[i].fullViewport = true;
                break;
            }
        }
    } else {
        currBounds = collectFrameVisualBounds(state);
        forceAll = m_allViewportsDirty || !m_hasPrevFrameVisualBounds;
        dirtyPlans = multi_monitor_policy::computePerMonitorDirtyPlans(
            m_viewportSpecsCache, m_prevFrameVisualBounds, currBounds, forceAll);
        for (size_t i = 0; i < m_viewports.size(); ++i) {
            if (m_viewports[i].dirty || !m_viewports[i].hasPresentedOnce) {
                dirtyPlans[i].dirty = true;
                dirtyPlans[i].fullViewport = true;
            }
        }
    }

    // 记录是否需要以主渲染结果更新一次快捷键避让（只需每逻辑帧同步 1 次，避免 N 块屏重复执行 N 次）
    const bool debugDirtyRects = tools3000::core::RuntimeCapabilities::instance().isDebugDirtyRectsEnabled();
    bool renderedAny = false;
    bool deviceLost = false;
    std::vector<bool> renderedVp(m_viewports.size(), false);
    m_lastFloatingToastRect = {};

    constexpr DWORD kFrameLatencyWaitTimeoutMs = 8u;
    auto renderAndPresentViewport = [&](size_t idx, CaptureViewportDirtyPlan& plan, bool refineAfterRender) -> bool {
        auto& vp = m_viewports[idx];
        if (!vp.targetBitmap || !vp.swapChain) return true;

        // 拖拽工具栏静态场景缓存：必须在 BeginDraw() 之前按需烘焙，杜绝在 BeginDraw 内切换 D2D Target
        if (useDragSceneCache) {
            (void)ensureViewportToolbarDragSceneCache(state, vp);
        }

        // 严格 1:1 配对等待：仅对本帧真正标脏且即将 Present 的视口执行短超时等待，
        // 每次消耗的信号量令牌立即由随后同一视口的 Present 归还，未触及副屏零损耗。
        if (multi_monitor_policy::shouldWaitForFrameLatencyBeforePresent(
                vp.frameLatencyWaitableObject != nullptr,
                plan.dirty,
                vp.swapChain != nullptr)) {
            (void)WaitForSingleObject(vp.frameLatencyWaitableObject, kFrameLatencyWaitTimeoutMs);
        }

        m_d2dDeviceContext->SetTarget(vp.targetBitmap.Get());
        m_d2dDeviceContext->BeginDraw();
        m_d2dDeviceContext->SetTransform(D2D1::Matrix3x2F::Identity());

        // 1. 按当前模式一次性绘制本屏画面（Selecting 态贴预烘焙暗底；拖工具栏态直贴静态场景缓存）
        renderLogicalScene(state, &vp);

        // 2. 渲染后二次采集最新弹层/Tooltip/Toast/工具栏新位置矩形并入 Present1 脏区，
        //    彻底根治 FLIP_SEQUENTIAL 在展开「更多工具」/下拉菜单/Tooltip/拖动工具栏首帧被旧脏区截断！
        //    在 EndDraw() 前完成纯 CPU 脏区精炼，使调试红框与最终提交给 Present1 的脏区 100% 对齐。
        if (refineAfterRender && onlyViewportHwnd == nullptr && !plan.fullViewport) {
            CaptureFrameVisualBounds mergedCurr = collectFrameVisualBounds(state);
            mergedCurr.fullRedrawAllMonitors =
                mergedCurr.fullRedrawAllMonitors || currBounds.fullRedrawAllMonitors;
            mergedCurr.activeRects.insert(
                mergedCurr.activeRects.end(),
                currBounds.activeRects.begin(),
                currBounds.activeRects.end());
            const auto refinedPlans = multi_monitor_policy::computePerMonitorDirtyPlans(
                m_viewportSpecsCache, m_prevFrameVisualBounds, mergedCurr, forceAll);
            if (idx < refinedPlans.size()) {
                plan = refinedPlans[idx];
            }
            if (vp.dirty || !vp.hasPresentedOnce) {
                plan.dirty = true;
                plan.fullViewport = true;
            }
        }

        m_d2dDeviceContext->SetTransform(D2D1::Matrix3x2F::Identity());
        if (debugDirtyRects) {
            drawDebugDirtyRectsOverlay(plan, vp.spec.width, vp.spec.height);
        }
        HRESULT hr = m_d2dDeviceContext->EndDraw();
        if (SUCCEEDED(hr)) {
            hr = presentViewportSwapChain(vp, plan);
        }
        if (FAILED(hr)) {
            recoverFromDeviceLoss(hr);
            deviceLost = true;
            return false;
        }
        vp.dirty = false;
        renderedVp[idx] = true;
        renderedAny = true;
        return true;
    };

    for (size_t i = 0; i < m_viewports.size(); ++i) {
        if (!dirtyPlans[i].dirty) continue;
        if (!renderAndPresentViewport(i, dirtyPlans[i], /*refineAfterRender=*/true)) {
            break;
        }
    }

    if (onlyViewportHwnd == nullptr && !deviceLost) {
        // 渲染后二次捕获最终计算出的精确 loupeHudRect / sizeHudRect / toolbarRect / 所有展开弹层，
        // 若某新展开浮层或被拖动的工具栏跨入此前未标脏的副屏，立即补绘并 Present 该副屏！
        CaptureFrameVisualBounds postBounds = collectFrameVisualBounds(state);
        auto postPlans = multi_monitor_policy::computePerMonitorDirtyPlans(
            m_viewportSpecsCache, m_prevFrameVisualBounds, postBounds, forceAll);
        for (size_t j = 0; j < m_viewports.size(); ++j) {
            if (renderedVp[j] || !postPlans[j].dirty) continue;
            if (m_viewports[j].dirty || !m_viewports[j].hasPresentedOnce) {
                postPlans[j].fullViewport = true;
            }
            if (!renderAndPresentViewport(j, postPlans[j], /*refineAfterRender=*/false)) {
                break;
            }
        }
        m_prevFrameVisualBounds = std::move(postBounds);
        m_hasPrevFrameVisualBounds = true;
        m_allViewportsDirty = false;
        updateShortcutHintAvoidance(state);
    }

    if (renderedAny) {
        if (m_dcompDevice) {
            (void)m_dcompDevice->Commit();
        }
        m_lastPresentQpc = queryQpcNow();
        m_needsRender = false;
    }
}

} // namespace tools3000::capture
