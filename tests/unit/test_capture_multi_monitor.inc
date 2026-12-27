// ─────────────────────────────────────────────────────────────────────────────
// test_capture_multi_monitor.inc — 多屏独立覆盖层分窗架构 (#484 方案 B) 防回退单测
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureFrameDirtyBounds.h"
#include "capture/editor/CaptureModelessPinHelper.h"
#include "capture/editor/ModelessCanvasExpandHelper.h"
#include <wincodec.h>

TEST(CaptureMultiMonitorPolicyTest, Issue484TripleHeterogeneousPortraitMonitorsTopologyAndDeadVoidElimination) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    // 真实复现 Issue #484 用户拓扑：
    // 左竖屏 1440x2560 [-1440, -975..0, 1585] + 中主屏 1920x1080 [0, 0..1920, 1080] + 右横屏 1920x1080 [1920, 0..3840, 1080]
    // 外接虚拟桌面：5280 x 2560 (origin = [-1440, -975])
    const RECT virtualBounds{-1440, -975, 3840, 1585};
    const std::vector<RECT> monitors{
        RECT{-1440, -975, 0, 1585},
        RECT{0, 0, 1920, 1080},
        RECT{1920, 0, 3840, 1080},
    };
    const std::vector<float> scales{1.0f, 1.25f, 1.5f};

    // 光标在中主屏时，中主屏作为 PrimaryHost；其余两屏作为副视口
    const auto planCenter = buildCaptureMonitorViewports(virtualBounds, monitors, POINT{960, 540}, scales, true);
    ASSERT_TRUE(planCenter.valid());
    EXPECT_TRUE(planCenter.usePerMonitorWindows);
    ASSERT_EQ(planCenter.viewports.size(), 3u);
    EXPECT_EQ(planCenter.primaryHostIndex, 1u);
    EXPECT_TRUE(planCenter.viewports[1].isPrimaryHost);
    EXPECT_FALSE(planCenter.viewports[0].isPrimaryHost);
    EXPECT_FALSE(planCenter.viewports[2].isPrimaryHost);
    EXPECT_EQ(planCenter.logicalCanvasSize.cx, 5280);
    EXPECT_EQ(planCenter.logicalCanvasSize.cy, 2560);

    // 验证逻辑偏移量与负坐标原点精确映射
    EXPECT_EQ(planCenter.viewports[0].logicalOffsetX, 0);
    EXPECT_EQ(planCenter.viewports[0].logicalOffsetY, 0);
    EXPECT_EQ(planCenter.viewports[1].logicalOffsetX, 1440);
    EXPECT_EQ(planCenter.viewports[1].logicalOffsetY, 975);
    EXPECT_EQ(planCenter.viewports[2].logicalOffsetX, 3360);
    EXPECT_EQ(planCenter.viewports[2].logicalOffsetY, 975);

    // 死区占比应 > 40%（实际为 42.08%）
    const double voidRatio = computeDeadVoidRatio(virtualBounds, planCenter.viewports);
    EXPECT_GT(voidRatio, 0.40);
    EXPECT_LT(voidRatio, 0.45);

    // 按物理屏抓屏切片：跳过 42% 空气死区，仅抓取 3 块真实屏面积 (7,833,600 px vs 13,516,800 px)
    const auto slices = buildFreezeCaptureSlices(virtualBounds, monitors);
    ASSERT_EQ(slices.size(), 3u);
    int64_t totalSlicePixels = 0;
    for (const auto& s : slices) {
        totalSlicePixels += static_cast<int64_t>(s.width) * static_cast<int64_t>(s.height);
    }
    EXPECT_EQ(totalSlicePixels, 1440LL * 2560LL + 1920LL * 1080LL * 2LL);

    // 光标在左竖屏时，左竖屏自动切换为 PrimaryHost
    const auto planLeft = buildCaptureMonitorViewports(virtualBounds, monitors, POINT{-700, -200}, scales, true);
    EXPECT_EQ(planLeft.primaryHostIndex, 0u);
    EXPECT_TRUE(planLeft.viewports[0].isPrimaryHost);

    // 单屏场景自动退化为单视口模式
    const RECT singleBounds{0, 0, 1920, 1080};
    const auto planSingle = buildCaptureMonitorViewports(singleBounds, {singleBounds}, POINT{500, 500}, {1.0f}, true);
    EXPECT_FALSE(planSingle.usePerMonitorWindows);
    ASSERT_EQ(planSingle.viewports.size(), 1u);
    EXPECT_TRUE(planSingle.viewports[0].isPrimaryHost);
}

TEST(CaptureMultiMonitorPolicyTest, CrossMonitorClientToLogicalCoordinateIdentityIncludingNegativeSetCapture) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    const RECT virtualBounds{-1440, -975, 3840, 1585};
    const std::vector<RECT> monitors{
        RECT{-1440, -975, 0, 1585},
        RECT{0, 0, 1920, 1080},
        RECT{1920, 0, 3840, 1080},
    };
    const auto plan = buildCaptureMonitorViewports(virtualBounds, monitors, POINT{960, 540}, {1.0f, 1.0f, 1.0f}, true);
    const auto& leftVp = plan.viewports[0];
    const auto& centerVp = plan.viewports[1];
    const auto& rightVp = plan.viewports[2];

    // 1. 副屏（右屏）局部点 (200, 300) -> 逻辑 (3560, 1275) -> 屏幕 (2120, 300)
    const POINT rightLogical = translateViewportClientToLogical(POINT{200, 300}, rightVp);
    EXPECT_EQ(rightLogical.x, 3560);
    EXPECT_EQ(rightLogical.y, 1275);
    const POINT rightScreen = translateLogicalToScreen(rightLogical, plan.virtualOrigin);
    EXPECT_EQ(rightScreen.x, 2120);
    EXPECT_EQ(rightScreen.y, 300);

    // 2. 拖拽框选时 SetCapture(primaryHwnd=中主屏)，鼠标拖进左竖屏产生负客户端坐标 (-500, -400)：
    // 经 centerVp 平移后仍 100% 精确等于左竖屏上的屏幕坐标 (-500, -400)！
    const POINT capturedDragLogical = translateViewportClientToLogical(POINT{-500, -400}, centerVp);
    const POINT capturedDragScreen = translateLogicalToScreen(capturedDragLogical, plan.virtualOrigin);
    EXPECT_EQ(capturedDragScreen.x, -500);
    EXPECT_EQ(capturedDragScreen.y, -400);

    // 3. 左竖屏直接收到同一点鼠标消息 (940, 575)，换算结果与 SetCapture 拖拽 100% 数学恒等
    const POINT leftDirectLogical = translateViewportClientToLogical(POINT{940, 575}, leftVp);
    EXPECT_EQ(leftDirectLogical.x, capturedDragLogical.x);
    EXPECT_EQ(leftDirectLogical.y, capturedDragLogical.y);

    // 4. 屏幕 -> 逻辑往返恒等
    const POINT roundTrip = translateScreenToLogical(capturedDragScreen, plan.virtualOrigin);
    EXPECT_EQ(roundTrip.x, capturedDragLogical.x);
    EXPECT_EQ(roundTrip.y, capturedDragLogical.y);
}

TEST(CaptureMultiMonitorPolicyTest, PerMonitorDirtyPlannerSkipsUntouchedSecondaryDisplaysZeroRedraw) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    const RECT virtualBounds{-1440, -975, 3840, 1585};
    const std::vector<RECT> monitors{
        RECT{-1440, -975, 0, 1585},  // vp[0]: logical [0..1440, 0..2560]
        RECT{0, 0, 1920, 1080},      // vp[1]: logical [1440..3360, 975..2055]
        RECT{1920, 0, 3840, 1080},   // vp[2]: logical [3360..5280, 975..2055]
    };
    const auto plan = buildCaptureMonitorViewports(virtualBounds, monitors, POINT{960, 540}, {1.0f, 1.0f, 1.0f}, true);

    // 1. 鼠标在中间主屏 (vp[1]) 内部移动：只有 vp[1] 标脏，vp[0] 与 vp[2] 彻底 0 绘制 0 Present！
    CaptureFrameVisualBounds prevFrame{};
    prevFrame.activeRects.push_back(D2D1::RectF(1800.0f, 1200.0f, 2016.0f, 1386.0f)); // 旧放大镜
    prevFrame.activeRects.push_back(D2D1::RectF(1790.0f, 975.0f, 1794.0f, 2055.0f));  // 旧竖十字线（限定在 vp[1]）

    CaptureFrameVisualBounds currFrame{};
    currFrame.activeRects.push_back(D2D1::RectF(1820.0f, 1210.0f, 2036.0f, 1396.0f)); // 新放大镜
    currFrame.activeRects.push_back(D2D1::RectF(1810.0f, 975.0f, 1814.0f, 2055.0f));  // 新竖十字线

    const auto dirtySingle = computePerMonitorDirtyPlans(plan.viewports, prevFrame, currFrame, false);
    ASSERT_EQ(dirtySingle.size(), 3u);
    EXPECT_FALSE(dirtySingle[0].dirty);
    EXPECT_TRUE(dirtySingle[1].dirty);
    EXPECT_FALSE(dirtySingle[1].fullViewport);
    EXPECT_FALSE(dirtySingle[1].presentDirtyRects.empty());
    EXPECT_FALSE(dirtySingle[2].dirty);

    // 2. 鼠标从 vp[1] 跨入左竖屏 vp[0]：vp[1]（清除旧画面）与 vp[0]（绘新画面）标脏，最右侧 vp[2] 仍 0 绘制！
    CaptureFrameVisualBounds crossedToLeft{};
    crossedToLeft.activeRects.push_back(D2D1::RectF(800.0f, 600.0f, 1016.0f, 786.0f));
    const auto dirtyCross = computePerMonitorDirtyPlans(plan.viewports, currFrame, crossedToLeft, false);
    EXPECT_TRUE(dirtyCross[0].dirty);
    EXPECT_TRUE(dirtyCross[1].dirty);
    EXPECT_FALSE(dirtyCross[2].dirty);

    // 3. 跨屏选区横跨 vp[0] 与 vp[1]：vp[2] 依然完全静默不重绘
    CaptureFrameVisualBounds crossSelection{};
    crossSelection.activeRects.push_back(D2D1::RectF(1100.0f, 1100.0f, 1900.0f, 1600.0f));
    const auto dirtyCrossSel = computePerMonitorDirtyPlans(plan.viewports, crossSelection, crossSelection, false);
    EXPECT_TRUE(dirtyCrossSel[0].dirty);
    EXPECT_TRUE(dirtyCrossSel[1].dirty);
    EXPECT_FALSE(dirtyCrossSel[2].dirty);

    // 4. forceAllDirty = true 时全部 3 屏强制全量同步呈现
    const auto dirtyAll = computePerMonitorDirtyPlans(plan.viewports, prevFrame, currFrame, true);
    for (size_t i = 0; i < 3; ++i) {
        EXPECT_TRUE(dirtyAll[i].dirty);
        EXPECT_TRUE(dirtyAll[i].fullViewport);
    }
}

TEST(CaptureMultiMonitorPolicyTest, DirectFlipExStyleFramePacingAndAvoidanceThrottleContracts) {
    using namespace tools3000::capture::multi_monitor_policy;

    // 1. 常规全屏截图绝不带 WS_EX_LAYERED（彻底解锁 DirectFlip）；仅非模态逐像素透明贴图启用 WS_EX_LAYERED
    const DWORD opaqueStyle = resolveCaptureOverlayExStyle(false);
    EXPECT_EQ(opaqueStyle & WS_EX_LAYERED, 0u);
    EXPECT_NE(opaqueStyle & WS_EX_TOPMOST, 0u);
    EXPECT_NE(opaqueStyle & WS_EX_TOOLWINDOW, 0u);

    const DWORD layeredStyle = resolveCaptureOverlayExStyle(true);
    EXPECT_NE(layeredStyle & WS_EX_LAYERED, 0u);

    // 2. 刷新率自适应帧步调 (60Hz ~ 240Hz)
    const double p60 = resolveFramePacingIntervalMs(60u);
    const double p144 = resolveFramePacingIntervalMs(144u);
    const double p240 = resolveFramePacingIntervalMs(240u);
    EXPECT_GT(p60, p144);
    EXPECT_GT(p144, p240);
    EXPECT_GE(p240, 1.5);

    // WaitableObject 未就绪 -> 延迟合并；已就绪且超时 -> 立刻呈现；urgentFullSync -> 永不延迟
    EXPECT_TRUE(shouldDeferPresentForPacing(true, false, 100.0, p60, false));
    EXPECT_TRUE(shouldDeferPresentForPacing(true, true, 2.0, p60, false));
    EXPECT_FALSE(shouldDeferPresentForPacing(true, true, p60 + 0.5, p60, false));
    EXPECT_FALSE(shouldDeferPresentForPacing(true, false, 0.1, p60, true));

    // 3. 快捷键避让微抖动节流（<= 2px 忽略，> 2px 或数量变更放行）
    const std::vector<RECT> obsA{RECT{100, 200, 300, 400}};
    const std::vector<RECT> obsJitter{RECT{102, 199, 301, 400}};
    const std::vector<RECT> obsMoved{RECT{110, 200, 310, 400}};
    EXPECT_FALSE(hasMaterialAvoidanceChange(obsA, obsJitter, 2));
    EXPECT_TRUE(hasMaterialAvoidanceChange(obsA, obsMoved, 2));
    EXPECT_TRUE(hasMaterialAvoidanceChange(obsA, {}, 2));
}

TEST(CaptureMultiMonitorPolicyTest, Issue501DirectCompositionExStylePresent1AndPreferenceContracts) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    // 1. DirectComposition 不透明覆盖层必须携带 WS_EX_NOREDIRECTIONBITMAP 且不含 WS_EX_LAYERED，
    //    彻底绕开全屏 HWND DirectFlip / NVIDIA MPO 黑屏并消除黑底 GDI 重定向表面
    const DWORD dcompStyle = resolveCaptureOverlayExStyle(false, true);
    EXPECT_NE(dcompStyle & WS_EX_NOREDIRECTIONBITMAP, 0u);
    EXPECT_EQ(dcompStyle & WS_EX_LAYERED, 0u);
    EXPECT_NE(dcompStyle & WS_EX_TOPMOST, 0u);
    EXPECT_NE(dcompStyle & WS_EX_TOOLWINDOW, 0u);

    // 默认重载（不透明）应与 DirectComposition 策略一致
    EXPECT_EQ(resolveCaptureOverlayExStyle(false), dcompStyle);

    // Software D2D 兼容窗口严禁携带 WS_EX_NOREDIRECTIONBITMAP 或 WS_EX_LAYERED（否则 HwndRenderTarget 透明不可见）
    const DWORD swStyle = resolveCaptureOverlayExStyle(false, false);
    EXPECT_EQ(swStyle & WS_EX_NOREDIRECTIONBITMAP, 0u);
    EXPECT_EQ(swStyle & WS_EX_LAYERED, 0u);
    EXPECT_NE(swStyle & WS_EX_TOPMOST, 0u);

    // 非模态逐像素透明贴图编辑保留 WS_EX_LAYERED，不含 WS_EX_NOREDIRECTIONBITMAP
    const DWORD layeredStyle = resolveCaptureOverlayExStyle(true, true);
    EXPECT_NE(layeredStyle & WS_EX_LAYERED, 0u);
    EXPECT_EQ(layeredStyle & WS_EX_NOREDIRECTIONBITMAP, 0u);

    // 2. DXGI Present1 脏区提交契约硬门禁：严禁对 FLIP_DISCARD 传入 pDirtyRects！
    CaptureViewportDirtyPlan partialPlan{};
    partialPlan.dirty = true;
    partialPlan.fullViewport = false;
    partialPlan.presentDirtyRects.push_back(RECT{10, 10, 200, 180});

    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_DISCARD, true, partialPlan));
    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_DISCARD, true, partialPlan));
    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_SEQUENTIAL, true, partialPlan));
    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, false, partialPlan));

    CaptureViewportDirtyPlan fullPlan = partialPlan;
    fullPlan.fullViewport = true;
    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, true, fullPlan));

    CaptureViewportDirtyPlan emptyPlan{};
    emptyPlan.dirty = true;
    emptyPlan.fullViewport = false;
    EXPECT_FALSE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, true, emptyPlan));

    EXPECT_TRUE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, true, partialPlan));

    // 3. /capture/overlayRenderer 偏好枚举解析与序列化往返恒等
    EXPECT_EQ(parseOverlayRendererPreference("auto"), CaptureOverlayRendererPreference::Auto);
    EXPECT_EQ(parseOverlayRendererPreference("dcomp"), CaptureOverlayRendererPreference::DirectComposition);
    EXPECT_EQ(parseOverlayRendererPreference("directcomp"), CaptureOverlayRendererPreference::DirectComposition);
    EXPECT_EQ(parseOverlayRendererPreference("software"), CaptureOverlayRendererPreference::Software);
    EXPECT_EQ(parseOverlayRendererPreference("software_d2d"), CaptureOverlayRendererPreference::Software);
    EXPECT_EQ(parseOverlayRendererPreference("unknown_invalid"), CaptureOverlayRendererPreference::Auto);
    EXPECT_STREQ(overlayRendererPreferenceToString(CaptureOverlayRendererPreference::Auto), "auto");
    EXPECT_STREQ(overlayRendererPreferenceToString(CaptureOverlayRendererPreference::DirectComposition), "dcomp");
    EXPECT_STREQ(overlayRendererPreferenceToString(CaptureOverlayRendererPreference::Software), "software");

    // 4. DXGI AlphaMode -> D2D1 AlphaMode 严格配对与诊断名称
    EXPECT_EQ(resolveD2DAlphaModeForSwapChain(DXGI_ALPHA_MODE_IGNORE), D2D1_ALPHA_MODE_IGNORE);
    EXPECT_EQ(resolveD2DAlphaModeForSwapChain(DXGI_ALPHA_MODE_PREMULTIPLIED), D2D1_ALPHA_MODE_PREMULTIPLIED);
    EXPECT_STREQ(swapEffectToString(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL), "flip_sequential");
    EXPECT_STREQ(swapEffectToString(DXGI_SWAP_EFFECT_FLIP_DISCARD), "flip_discard");
}

TEST(CaptureMultiMonitorPolicyTest, Issue501RealDirectCompositionAndSoftwareRendererLifecycle) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;
    namespace gpu = tools3000::core::gpu;

    WNDCLASSEXW wc{sizeof(wc)};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = L"Tools3000_TestIssue501Overlay";
    RegisterClassExW(&wc);

    // 1. 验证真实 DirectComposition (WS_EX_NOREDIRECTIONBITMAP + CreateSwapChainForComposition
    //    + FLIP_SEQUENTIAL + ALPHA_MODE_IGNORE + Present + Present1 局部脏区 + Commit) 完整生命周期与零句柄泄漏
    HWND dcompHwnd = CreateWindowExW(
        resolveCaptureOverlayExStyle(false, true),
        wc.lpszClassName, nullptr, WS_POPUP,
        0, 0, 320, 240, nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(dcompHwnd, nullptr);
    EXPECT_NE(GetWindowLongPtrW(dcompHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP, 0);

    {
        Microsoft::WRL::ComPtr<ID3D11Device> d3dDev;
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3dCtx;
        Microsoft::WRL::ComPtr<ID2D1Device> d2dDev;
        Microsoft::WRL::ComPtr<IDXGIFactory2> dxgiFac;
        Microsoft::WRL::ComPtr<IDCompositionDevice> dcompDev;

        if (SUCCEEDED(gpu::acquireSharedD2DDevice(
                d3dDev.GetAddressOf(), d3dCtx.GetAddressOf(),
                d2dDev.GetAddressOf(), dxgiFac.GetAddressOf())) &&
            d3dDev && d2dDev && dxgiFac &&
            SUCCEEDED(gpu::acquireSharedDCompositionDevice(dcompDev.GetAddressOf())) &&
            dcompDev) {
            DXGI_SWAP_CHAIN_DESC1 scd{};
            scd.Width = 320;
            scd.Height = 240;
            scd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            scd.SampleDesc.Count = 1;
            scd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
            scd.BufferCount = 2;
            scd.Scaling = DXGI_SCALING_STRETCH;
            scd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
            scd.AlphaMode = DXGI_ALPHA_MODE_IGNORE;
            scd.Flags = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;

            Microsoft::WRL::ComPtr<IDXGISwapChain1> sc;
            HRESULT hr = dxgiFac->CreateSwapChainForComposition(
                d3dDev.Get(), &scd, nullptr, sc.GetAddressOf());
            if (FAILED(hr)) {
                scd.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;
                scd.Flags = 0;
                hr = dxgiFac->CreateSwapChainForComposition(
                    d3dDev.Get(), &scd, nullptr, sc.ReleaseAndGetAddressOf());
            }
            ASSERT_HRESULT_SUCCEEDED(hr);
            ASSERT_NE(sc.Get(), nullptr);

            Microsoft::WRL::ComPtr<IDCompositionTarget> target;
            Microsoft::WRL::ComPtr<IDCompositionVisual> visual;
            ASSERT_HRESULT_SUCCEEDED(dcompDev->CreateTargetForHwnd(dcompHwnd, TRUE, target.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(dcompDev->CreateVisual(visual.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(visual->SetContent(sc.Get()));
            ASSERT_HRESULT_SUCCEEDED(target->SetRoot(visual.Get()));
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());

            Microsoft::WRL::ComPtr<ID2D1DeviceContext> dc;
            Microsoft::WRL::ComPtr<IDXGISurface> backBuffer;
            Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBmp;
            ASSERT_HRESULT_SUCCEEDED(d2dDev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, dc.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(sc->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf())));
            const D2D1_ALPHA_MODE d2dAlpha = resolveD2DAlphaModeForSwapChain(scd.AlphaMode);
            ASSERT_HRESULT_SUCCEEDED(dc->CreateBitmapFromDxgiSurface(
                backBuffer.Get(),
                D2D1::BitmapProperties1(
                    D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, d2dAlpha),
                    96.0f, 96.0f),
                targetBmp.GetAddressOf()));
            dc->SetTarget(targetBmp.Get());

            // 首帧全量呈现 + Commit
            dc->BeginDraw();
            dc->Clear(D2D1::ColorF(0.18f, 0.36f, 0.62f, 1.0f));
            ASSERT_HRESULT_SUCCEEDED(dc->EndDraw());
            HRESULT hrPresent0 = sc->Present(0, 0);
            EXPECT_TRUE(SUCCEEDED(hrPresent0) || hrPresent0 == DXGI_STATUS_OCCLUDED);
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());

            // 第二帧：通过 canUsePartialPresent1 合法执行 FLIP_SEQUENTIAL 局部脏区 Present1 + Commit
            CaptureViewportDirtyPlan partialPlan{};
            partialPlan.dirty = true;
            partialPlan.fullViewport = false;
            partialPlan.presentDirtyRects.push_back(RECT{16, 16, 128, 96});
            ASSERT_TRUE(canUsePartialPresent1(scd.SwapEffect, true, partialPlan));

            dc->BeginDraw();
            dc->Clear(D2D1::ColorF(0.22f, 0.42f, 0.70f, 1.0f));
            ASSERT_HRESULT_SUCCEEDED(dc->EndDraw());
            DXGI_PRESENT_PARAMETERS pp{};
            pp.DirtyRectsCount = 1;
            pp.pDirtyRects = partialPlan.presentDirtyRects.data();
            HRESULT hrPresent1 = sc->Present1(0, 0, &pp);
            EXPECT_TRUE(SUCCEEDED(hrPresent1) || hrPresent1 == DXGI_STATUS_OCCLUDED);
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());

            // 干净摘除 Visual 树并提交，释放共享资源缓存
            dc->SetTarget(nullptr);
            (void)visual->SetContent(nullptr);
            (void)target->SetRoot(nullptr);
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());
            gpu::trimSharedGpuDevice();
        }
    }
    DestroyWindow(dcompHwnd);

    // 2. 验证 Software D2D 兼容模式（标准无 WS_EX_NOREDIRECTIONBITMAP 窗口 + D2D1_RENDER_TARGET_TYPE_SOFTWARE）
    HWND swHwnd = CreateWindowExW(
        resolveCaptureOverlayExStyle(false, false),
        wc.lpszClassName, nullptr, WS_POPUP,
        0, 0, 320, 240, nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(swHwnd, nullptr);
    EXPECT_EQ(GetWindowLongPtrW(swHwnd, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP, 0);

    {
        Microsoft::WRL::ComPtr<ID2D1Factory1> d2dFac;
        ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DFactory(d2dFac.GetAddressOf()));
        ASSERT_NE(d2dFac.Get(), nullptr);

        Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> swRt;
        const auto swProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
        const auto hwndProps = D2D1::HwndRenderTargetProperties(
            swHwnd, D2D1::SizeU(320u, 240u), D2D1_PRESENT_OPTIONS_IMMEDIATELY);
        ASSERT_HRESULT_SUCCEEDED(d2dFac->CreateHwndRenderTarget(swProps, hwndProps, swRt.GetAddressOf()));
        ASSERT_NE(swRt.Get(), nullptr);

        swRt->BeginDraw();
        swRt->Clear(D2D1::ColorF(0.12f, 0.24f, 0.40f, 1.0f));
        ASSERT_HRESULT_SUCCEEDED(swRt->EndDraw());
    }
    DestroyWindow(swHwnd);
}

TEST(CaptureMultiMonitorPolicyTest, TransparentDirectCompositionHitRegionAndExpandFramePerformance) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    // 1. 校验透明非模态硬件/软件样式策略单一事实源
    const DWORD hwTransparentEx = resolveTransparentOverlayExStyle(true);
    EXPECT_NE(hwTransparentEx & WS_EX_NOREDIRECTIONBITMAP, 0u);
    EXPECT_EQ(hwTransparentEx & WS_EX_LAYERED, 0u);
    const DWORD swTransparentEx = resolveTransparentOverlayExStyle(false);
    EXPECT_NE(swTransparentEx & WS_EX_LAYERED, 0u);
    EXPECT_EQ(swTransparentEx & WS_EX_NOREDIRECTIONBITMAP, 0u);

    // 2. 校验交互区矩形收集与连续拖拽解锁判定
    CaptureState state{};
    state.enterModelessPinEditSession({}, {200, 160});
    state.state = OverlayState::Selected;
    state.dpiScale = 1.0f;
    state.dragStart = {200, 160};
    state.dragEnd = {560, 420};
    state.primaryToolbarRect = D2D1::RectF(180.0f, 440.0f, 780.0f, 484.0f);
    state.sizeHudRect = D2D1::RectF(200.0f, 118.0f, 340.0f, 148.0f);
    EXPECT_FALSE(modeless_pin_helper::shouldRelaxModelessHitRegion(state));

    const auto idleRects = modeless_pin_helper::collectModelessInteractiveRects(state, 1920, 1080);
    ASSERT_GE(idleRects.size(), 3u);
    state.isAdjustingSelection = true;
    EXPECT_TRUE(modeless_pin_helper::shouldRelaxModelessHitRegion(state));
    state.isAdjustingSelection = false;

    // 3. 实机 GPU DirectComposition PREMULTIPLIED 透明合成窗验证：
    //    静止态复合 HRGN 跨进程穿透 + 拖拽态解锁全窗 + 60 帧大选区外扩棋盘格 GPU 硬件微基准
    WNDCLASSW wc{};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = L"Tools3000_TestModelessTransparentDcomp";
    RegisterClassW(&wc);

    HWND hwnd = CreateWindowExW(
        hwTransparentEx,
        wc.lpszClassName, nullptr, WS_POPUP,
        0, 0, 1600, 900, nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);

    auto applyInteractiveRgn = [](HWND targetHwnd, const std::vector<RECT>& rects) -> bool {
        if (rects.empty()) return false;
        HRGN combined = CreateRectRgn(rects[0].left, rects[0].top, rects[0].right, rects[0].bottom);
        if (!combined) return false;
        for (size_t i = 1; i < rects.size(); ++i) {
            HRGN part = CreateRectRgn(rects[i].left, rects[i].top, rects[i].right, rects[i].bottom);
            if (part) {
                CombineRgn(combined, combined, part, RGN_OR);
                DeleteObject(part);
            }
        }
        if (SetWindowRgn(targetHwnd, combined, FALSE) != 0) return true;
        DeleteObject(combined);
        return false;
    };

    {
        Microsoft::WRL::ComPtr<ID3D11Device> d3dDev;
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> d3dCtx;
        Microsoft::WRL::ComPtr<ID2D1Device> d2dDev;
        Microsoft::WRL::ComPtr<IDXGIFactory2> dxgiFac;
        Microsoft::WRL::ComPtr<IDCompositionDevice> dcompDev;
        if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DDevice(
                d3dDev.GetAddressOf(), d3dCtx.GetAddressOf(),
                d2dDev.GetAddressOf(), dxgiFac.GetAddressOf())) &&
            d3dDev && d2dDev && dxgiFac &&
            SUCCEEDED(tools3000::core::gpu::acquireSharedDCompositionDevice(dcompDev.GetAddressOf())) &&
            dcompDev) {
            DXGI_SWAP_CHAIN_DESC1 scd{};
            scd.Width = 1600;
            scd.Height = 900;
            scd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
            scd.SampleDesc.Count = 1;
            scd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
            scd.BufferCount = 2;
            scd.Scaling = DXGI_SCALING_STRETCH;
            scd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
            scd.AlphaMode = DXGI_ALPHA_MODE_PREMULTIPLIED;

            Microsoft::WRL::ComPtr<IDXGISwapChain1> sc;
            HRESULT hr = dxgiFac->CreateSwapChainForComposition(d3dDev.Get(), &scd, nullptr, sc.GetAddressOf());
            if (FAILED(hr)) {
                scd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
                hr = dxgiFac->CreateSwapChainForComposition(d3dDev.Get(), &scd, nullptr, sc.ReleaseAndGetAddressOf());
            }
            ASSERT_HRESULT_SUCCEEDED(hr);
            ASSERT_NE(sc.Get(), nullptr);

            Microsoft::WRL::ComPtr<IDCompositionTarget> target;
            Microsoft::WRL::ComPtr<IDCompositionVisual> visual;
            Microsoft::WRL::ComPtr<ID2D1DeviceContext> dc;
            Microsoft::WRL::ComPtr<IDXGISurface> backBuffer;
            Microsoft::WRL::ComPtr<ID2D1Bitmap1> targetBmp;
            ASSERT_HRESULT_SUCCEEDED(dcompDev->CreateTargetForHwnd(hwnd, TRUE, target.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(dcompDev->CreateVisual(visual.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(visual->SetContent(sc.Get()));
            ASSERT_HRESULT_SUCCEEDED(target->SetRoot(visual.Get()));
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());
            ASSERT_HRESULT_SUCCEEDED(d2dDev->CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE, dc.GetAddressOf()));
            ASSERT_HRESULT_SUCCEEDED(sc->GetBuffer(0, IID_PPV_ARGS(backBuffer.GetAddressOf())));
            ASSERT_HRESULT_SUCCEEDED(dc->CreateBitmapFromDxgiSurface(
                backBuffer.Get(),
                D2D1::BitmapProperties1(
                    D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
                    96.0f, 96.0f),
                targetBmp.GetAddressOf()));
            dc->SetTarget(targetBmp.Get());

            Microsoft::WRL::ComPtr<ID2D1Bitmap> tileBmp;
            Microsoft::WRL::ComPtr<ID2D1BitmapBrush> checkerBrush;
            ASSERT_TRUE(modeless_canvas_expand::createCheckerboardBrush(dc.Get(), false, tileBmp, checkerBrush));

            ASSERT_TRUE(applyInteractiveRgn(hwnd, idleRects));
            HRGN applied = CreateRectRgn(0, 0, 0, 0);
            EXPECT_NE(GetWindowRgn(hwnd, applied), ERROR);
            EXPECT_TRUE(PtInRegion(applied, 300, 260) != 0);
            EXPECT_TRUE(PtInRegion(applied, 1550, 50) == 0);
            DeleteObject(applied);

            state.isAdjustingSelection = true;
            ASSERT_TRUE(modeless_pin_helper::shouldRelaxModelessHitRegion(state));
            SetWindowRgn(hwnd, nullptr, FALSE);
            HRGN dragRgn = CreateRectRgn(0, 0, 0, 0);
            EXPECT_EQ(GetWindowRgn(hwnd, dragRgn), ERROR);
            DeleteObject(dragRgn);

            LARGE_INTEGER freq{}, t0{}, t1{};
            QueryPerformanceFrequency(&freq);
            QueryPerformanceCounter(&t0);
            for (int f = 0; f < 60; ++f) {
                const D2D1_RECT_F selRect = D2D1::RectF(
                    200.0f, 160.0f, 560.0f + static_cast<float>(f * 13), 420.0f + static_cast<float>(f * 5));
                dc->BeginDraw();
                dc->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
                modeless_canvas_expand::drawD2DCheckerboardBackdropWithBrush(dc.Get(), checkerBrush.Get(), selRect, 8.0f);
                ASSERT_HRESULT_SUCCEEDED(dc->EndDraw());
                const HRESULT hrP = sc->Present(0, 0);
                EXPECT_TRUE(SUCCEEDED(hrP) || hrP == DXGI_STATUS_OCCLUDED);
                ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());
            }
            QueryPerformanceCounter(&t1);
            const double avgMs = (freq.QuadPart > 0)
                ? (static_cast<double>(t1.QuadPart - t0.QuadPart) * 1000.0 / (60.0 * static_cast<double>(freq.QuadPart)))
                : 0.0;
            EXPECT_LT(avgMs, 20.0) << "GPU DirectComposition transparent expand avg frame ms=" << avgMs;

            state.isAdjustingSelection = false;
            state.dragEnd = {560 + 59 * 13, 420 + 59 * 5};
            const auto afterRects = modeless_pin_helper::collectModelessInteractiveRects(state, 1600, 900);
            ASSERT_TRUE(applyInteractiveRgn(hwnd, afterRects));
            HRGN afterRgn = CreateRectRgn(0, 0, 0, 0);
            EXPECT_NE(GetWindowRgn(hwnd, afterRgn), ERROR);
            EXPECT_TRUE(PtInRegion(afterRgn, 1100, 620) != 0);
            EXPECT_TRUE(PtInRegion(afterRgn, 10, 10) == 0);
            DeleteObject(afterRgn);

            dc->SetTarget(nullptr);
            (void)visual->SetContent(nullptr);
            (void)target->SetRoot(nullptr);
            ASSERT_HRESULT_SUCCEEDED(dcompDev->Commit());
            tools3000::core::gpu::trimSharedGpuDevice();
        }
    }
    DestroyWindow(hwnd);
}

TEST(CaptureMultiMonitorPolicyTest, Issue541PopupDirtyBoundsCoverToolbarCustomizerOpenAndCloseTransition) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    const RECT singleBounds{0, 0, 1920, 1080};
    const auto plan = buildCaptureMonitorViewports(
        singleBounds, {singleBounds}, POINT{600, 400}, {1.0f}, true);
    ASSERT_EQ(plan.viewports.size(), 1u);

    const D2D1_SIZE_F canvas = D2D1::SizeF(1920.0f, 1080.0f);
    const D2D1_RECT_F monRect = D2D1::RectF(0.0f, 0.0f, 1920.0f, 1080.0f);

    CaptureState state{};
    state.state = OverlayState::Selected;
    state.dpiScale = 1.0f;
    state.dragStart = {220, 140};
    state.dragEnd = {720, 420};
    state.primaryToolbarRect = D2D1::RectF(220.0f, 430.0f, 760.0f, 474.0f);
    state.sizeHudRect = D2D1::RectF(220.0f, 96.0f, 360.0f, 130.0f);

    // 帧 0：未展开任何弹层
    const auto boundsIdle = collectDynamicHudBounds(state, canvas, monRect, monRect, nullptr);

    // 帧 1：展开「更多工具」/「自定义工具栏」弹层，右下角远远超出主工具栏与选区右/下边界
    auto& cz = state.openOrReplacePopupChecked<ToolbarCustomizerPopoverState>();
    cz.more = true;
    cz.scale = 1.0f;
    cz.panelRect = D2D1::RectF(740.0f, 482.0f, 1240.0f, 840.0f);
    state.lastTooltipRect = D2D1::RectF(1260.0f, 440.0f, 1410.0f, 466.0f);

    // 1. 校验 isPointBlockedByCapturePopup 通过同一 SSOT 精准拦截自定义浮卡
    EXPECT_TRUE(state.isPointBlockedByCapturePopup(POINT{1200, 820}));
    EXPECT_FALSE(state.isPointBlockedByCapturePopup(POINT{100, 100}));

    // 2. 校验展开过渡帧（Idle -> Open）在 FLIP_SEQUENTIAL 下走局部脏区且完整包覆 panelRect + 阴影外扩 + Tooltip
    const auto boundsOpen = collectDynamicHudBounds(state, canvas, monRect, monRect, nullptr);
    const auto plansOpen = computePerMonitorDirtyPlans(plan.viewports, boundsIdle, boundsOpen, false);
    ASSERT_EQ(plansOpen.size(), 1u);
    EXPECT_TRUE(plansOpen[0].dirty);
    EXPECT_TRUE(canUsePartialPresent1(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, true, plansOpen[0]));

    auto isPointCoveredByPlan = [](const CaptureViewportDirtyPlan& vpPlan, LONG x, LONG y) noexcept {
        if (vpPlan.fullViewport) return true;
        for (const auto& rc : vpPlan.presentDirtyRects) {
            if (x >= rc.left && x < rc.right && y >= rc.top && y < rc.bottom) {
                return true;
            }
        }
        return false;
    };

    // 弹层右下角（1239, 839）、底部阴影最外缘（1240 + 20, 840 + 35）及 Tooltip 右下角必须 100% 落入脏区
    EXPECT_TRUE(isPointCoveredByPlan(plansOpen[0], 1239, 839));
    EXPECT_TRUE(isPointCoveredByPlan(plansOpen[0], 1260, 875));
    EXPECT_TRUE(isPointCoveredByPlan(plansOpen[0], 1409, 465));

    // 3. 校验关闭过渡帧（Open -> Closed）：上一帧的 panelRect（含阴影）仍在脏区并集中被刷回暗幕，零残影！
    closeToolbarCustomizerPopover(state);
    state.lastTooltipRect = {};
    EXPECT_FALSE(state.isPointBlockedByCapturePopup(POINT{1200, 820}));

    const auto boundsClosed = collectDynamicHudBounds(state, canvas, monRect, monRect, nullptr);
    const auto plansClosed = computePerMonitorDirtyPlans(plan.viewports, boundsOpen, boundsClosed, false);
    ASSERT_EQ(plansClosed.size(), 1u);
    EXPECT_TRUE(plansClosed[0].dirty);
    EXPECT_TRUE(isPointCoveredByPlan(plansClosed[0], 1239, 839));
    EXPECT_TRUE(isPointCoveredByPlan(plansClosed[0], 1260, 875));

    // 4. 校验其他悬浮弹层（sizeMenu / stylePopover / dropdownMenu+childMenu / firstRunGuide）均经 SSOT 进入脏区
    auto* sizePopup = openSizeMenuPopup(state, D2D1::RectF(1400.0f, 120.0f, 1620.0f, 340.0f));
    ASSERT_NE(sizePopup, nullptr);
    state.firstRunGuide.activeInSession = true;
    state.firstRunGuide.panelRect = D2D1::RectF(500.0f, 16.0f, 1380.0f, 56.0f);
    EXPECT_TRUE(state.isPointBlockedByCapturePopup(POINT{1500, 200}));

    const auto boundsExtras = collectDynamicHudBounds(state, canvas, monRect, monRect, nullptr);
    const auto plansExtras = computePerMonitorDirtyPlans(plan.viewports, boundsClosed, boundsExtras, false);
    ASSERT_EQ(plansExtras.size(), 1u);
    EXPECT_TRUE(isPointCoveredByPlan(plansExtras[0], 1619, 339));
    EXPECT_TRUE(isPointCoveredByPlan(plansExtras[0], 1379, 55));

    // 5. 校验非模态分层透明窗 computeLayeredDirtyRect 同步覆盖 toolbarCustomizer.panelRect + 底影与关闭过渡帧
    CaptureState modelessState{};
    modelessState.enterModelessPinEditSession({}, {});
    modelessState.state = OverlayState::Selected;
    modelessState.dpiScale = 1.0f;
    modelessState.dragStart = {200, 160};
    modelessState.dragEnd = {520, 380};
    modelessState.primaryToolbarRect = D2D1::RectF(200.0f, 390.0f, 700.0f, 434.0f);
    auto& mcz = modelessState.openOrReplacePopupChecked<ToolbarCustomizerPopoverState>();
    mcz.panelRect = D2D1::RectF(680.0f, 442.0f, 1180.0f, 760.0f);
    modelessState.lastTooltipRect = D2D1::RectF(1200.0f, 400.0f, 1320.0f, 426.0f);

    RECT openBoundsLayered{};
    const RECT openDirtyLayered = modeless_pin_helper::computeLayeredDirtyRect(
        modelessState, 1920, 1080, RECT{}, false, nullptr, &openBoundsLayered);
    EXPECT_GE(openDirtyLayered.right, 1180 + static_cast<LONG>(kGlassShadowPadSideDip));
    EXPECT_GE(openDirtyLayered.bottom, 760 + static_cast<LONG>(kGlassShadowPadBottomDip));
    EXPECT_GE(openDirtyLayered.right, 1320);

    closeToolbarCustomizerPopover(modelessState);
    modelessState.lastTooltipRect = {};
    RECT closedBoundsLayered{};
    const RECT closedDirtyLayered = modeless_pin_helper::computeLayeredDirtyRect(
        modelessState, 1920, 1080, openBoundsLayered, true, nullptr, &closedBoundsLayered);
    // 关闭帧脏矩形必须包含上一帧自定义浮卡的完整右下角区域以彻底清零残影
    EXPECT_GE(closedDirtyLayered.right, 1180 + static_cast<LONG>(kGlassShadowPadSideDip));
    EXPECT_GE(closedDirtyLayered.bottom, 760 + static_cast<LONG>(kGlassShadowPadBottomDip));
    // 而本帧当前包围盒本身已收缩回主工具栏/选区，不再长期携带已关闭弹层面积
    EXPECT_LT(closedBoundsLayered.right, 1100);
}

TEST(CaptureMultiMonitorPolicyTest, Issue547WarpAdapterDetectionAndFastGlassModePolicy) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    // 1. DXGI WARP / Microsoft Basic Render Driver (0x1414:0x008C) 与软件标志精确识别
    EXPECT_TRUE(isSoftwareDxgiAdapter(0x1414u, 0x008Cu, 0u));
    EXPECT_TRUE(isSoftwareDxgiAdapter(0x1414u, 0x008Cu, DXGI_ADAPTER_FLAG_SOFTWARE));
    EXPECT_TRUE(isSoftwareDxgiAdapter(0x8086u, 0x1234u, DXGI_ADAPTER_FLAG_SOFTWARE));
    EXPECT_FALSE(isSoftwareDxgiAdapter(0x10DEu, 0x2704u, 0u)); // NVIDIA 独显
    EXPECT_FALSE(isSoftwareDxgiAdapter(0x1002u, 0x744Cu, 0u)); // AMD 显卡
    EXPECT_FALSE(isSoftwareDxgiAdapter(0x8086u, 0x9A49u, 0u)); // Intel 核显

    // 2. 适配器描述字符串识别（兼容诊断日志与离线判定）
    EXPECT_TRUE(isSoftwareAdapterDescription("Microsoft Basic Render Driver (0x1414:0x008C)"));
    EXPECT_TRUE(isSoftwareAdapterDescription("Microsoft Basic Render Driver (0x1414:0x008C) [WARP]"));
    EXPECT_TRUE(isSoftwareAdapterDescription("software"));
    EXPECT_FALSE(isSoftwareAdapterDescription("NVIDIA GeForce RTX 4070 (0x10DE:0x2704)"));
    EXPECT_FALSE(isSoftwareAdapterDescription("Intel(R) Iris(R) Xe Graphics (0x8086:0x9A49)"));

    // 3. 硬件 GPU 拖动工具栏保持完整光学毛玻璃零跳变；仅纯 CPU WARP/软件光栅化启用轻量投影收敛
    EXPECT_FALSE(shouldUseFastGlassMode(false, false));
    EXPECT_FALSE(shouldUseFastGlassMode(true, false));
    EXPECT_TRUE(shouldUseFastGlassMode(false, true));
    EXPECT_TRUE(shouldUseFastGlassMode(true, true));

    // 4. FloatingGlassBar 渲染管线策略：ID2D1BitmapBrush 零离屏层直绘下，
    //    无论 fastInteractiveMode 为 false 还是 true，只要存在有效背板，useLiveBackdropLayer 恒为 true
    const auto fullPlan = FloatingGlassBar::resolveGlassPanelRenderPlan(
        /*fullSurfaceWindowMode=*/false, /*hasLiveBackdrop=*/true, /*fastInteractiveMode=*/false);
    EXPECT_EQ(fullPlan.shadowLayerCount, 7u);
    EXPECT_TRUE(fullPlan.useLiveBackdropLayer);
    EXPECT_TRUE(fullPlan.useBodyGradient);
    EXPECT_TRUE(fullPlan.useRimGradient);

    const auto fastPlan = FloatingGlassBar::resolveGlassPanelRenderPlan(
        /*fullSurfaceWindowMode=*/false, /*hasLiveBackdrop=*/true, /*fastInteractiveMode=*/true);
    EXPECT_EQ(fastPlan.shadowLayerCount, 2u);
    EXPECT_TRUE(fastPlan.useLiveBackdropLayer);
    EXPECT_FALSE(fastPlan.useBodyGradient);
    EXPECT_FALSE(fastPlan.useRimGradient);

    const auto fullWindowWithBackdropPlan = FloatingGlassBar::resolveGlassPanelRenderPlan(
        /*fullSurfaceWindowMode=*/true, /*hasLiveBackdrop=*/true, /*fastInteractiveMode=*/true);
    EXPECT_EQ(fullWindowWithBackdropPlan.shadowLayerCount, 0u);
    EXPECT_TRUE(fullWindowWithBackdropPlan.useLiveBackdropLayer);

    const auto fullWindowNoBackdropPlan = FloatingGlassBar::resolveGlassPanelRenderPlan(
        /*fullSurfaceWindowMode=*/true, /*hasLiveBackdrop=*/false, /*fastInteractiveMode=*/true);
    EXPECT_EQ(fullWindowNoBackdropPlan.shadowLayerCount, 0u);
    EXPECT_FALSE(fullWindowNoBackdropPlan.useLiveBackdropLayer);

    // 5. ScopedFastInteractiveMode RAII 嵌套作用域自动隔离与还原
    EXPECT_FALSE(FloatingGlassBar::isFastInteractiveModeActive());
    {
        FloatingGlassBar::ScopedFastInteractiveMode outer(true);
        EXPECT_TRUE(FloatingGlassBar::isFastInteractiveModeActive());
        {
            FloatingGlassBar::ScopedFastInteractiveMode inner(false);
            EXPECT_FALSE(FloatingGlassBar::isFastInteractiveModeActive());
        }
        EXPECT_TRUE(FloatingGlassBar::isFastInteractiveModeActive());
    }
    EXPECT_FALSE(FloatingGlassBar::isFastInteractiveModeActive());

    // 6. 实机软件 D2D 渲染验证 FloatingGlassBar::drawGlassPanel 常规路径与 fastInteractiveMode 快速路径均无异常
    Microsoft::WRL::ComPtr<ID2D1Factory1> d2dFac;
    if (SUCCEEDED(tools3000::core::gpu::acquireSharedD2DFactory(d2dFac.GetAddressOf())) && d2dFac) {
        WNDCLASSEXW wc{sizeof(wc)};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.lpszClassName = L"Tools3000_TestFastGlassPanel";
        RegisterClassExW(&wc);
        HWND swHwnd = CreateWindowExW(
            resolveCaptureOverlayExStyle(false, false),
            wc.lpszClassName, nullptr, WS_POPUP,
            0, 0, 320, 120, nullptr, nullptr, wc.hInstance, nullptr);
        if (swHwnd) {
            Microsoft::WRL::ComPtr<ID2D1HwndRenderTarget> swRt;
            const auto swProps = D2D1::RenderTargetProperties(
                D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED));
            const auto hwndProps = D2D1::HwndRenderTargetProperties(
                swHwnd, D2D1::SizeU(320u, 120u), D2D1_PRESENT_OPTIONS_IMMEDIATELY);
            if (SUCCEEDED(d2dFac->CreateHwndRenderTarget(swProps, hwndProps, swRt.GetAddressOf())) && swRt) {
                const D2D1_RECT_F barRect = D2D1::RectF(32.0f, 24.0f, 288.0f, 68.0f);
                swRt->BeginDraw();
                swRt->Clear(D2D1::ColorF(0.10f, 0.14f, 0.22f, 1.0f));
                FloatingGlassBar::drawGlassPanel(
                    swRt.Get(), barRect, 12.0f, FloatingGlassBar::StyleOptions{false, 1.0f, false});
                FloatingGlassBar::drawGlassPanel(
                    swRt.Get(), barRect, 12.0f, FloatingGlassBar::StyleOptions{true, 1.0f, true});
                EXPECT_HRESULT_SUCCEEDED(swRt->EndDraw());
            }
            DestroyWindow(swHwnd);
        }
    }
}

TEST(CaptureMultiMonitorPolicyTest, Issue547ToolbarDragSceneCachePolicyInvalidationAndDirtyUnion) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::multi_monitor_policy;

    CaptureState state{};
    state.state = OverlayState::Selected;
    state.dpiScale = 1.25f;
    state.dragStart = {180, 120};
    state.dragEnd = {980, 640};
    state.cornerRadius = 12.0f;
    state.isDraggingToolbar = false;

    // 1. 仅在选中/标注态拖动工具栏且底图/选区/标注静止时启用静态场景缓存
    EXPECT_FALSE(canUseToolbarDragSceneCache(state));

    state.isDraggingToolbar = true;
    EXPECT_TRUE(canUseToolbarDragSceneCache(state));

    // 松手 / 选区调整 / 标注绘制 / 非模态贴图 / 长图 / 编辑文字期间一律禁用（驱动缓存即时释放）
    state.isAdjustingSelection = true;
    EXPECT_FALSE(canUseToolbarDragSceneCache(state));
    state.isAdjustingSelection = false;

    state.enterModelessPinEditSession({}, {});
    EXPECT_FALSE(canUseToolbarDragSceneCache(state));
    state.enterLiveScreenshotSession();

    state.longCanvas.active = true;
    state.longCanvas.docWidth = 800;
    state.longCanvas.docHeight = 3200;
    EXPECT_FALSE(canUseToolbarDragSceneCache(state));
    state.longCanvas.reset();

    state.state = OverlayState::Selecting;
    EXPECT_FALSE(canUseToolbarDragSceneCache(state));
    state.state = OverlayState::Selected;
    ASSERT_TRUE(canUseToolbarDragSceneCache(state));

    // 2. 缓存指纹稳定性与精准失效：仅拖动工具栏位置时 100% 命中缓存；选区/圆角/美化/标注/DPI 变更立即失效
    const auto baseKey = buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, /*markupRevision=*/3u);
    state.hasCustomToolbarPos = true;
    state.customToolbarOrigin = D2D1::Point2F(620.0f, 700.0f);
    state.primaryToolbarRect = D2D1::RectF(620.0f, 700.0f, 1180.0f, 744.0f);
    const auto movedToolbarKey = buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, /*markupRevision=*/3u);
    EXPECT_EQ(baseKey, movedToolbarKey);
    EXPECT_TRUE(isToolbarDragSceneCacheValid(true, baseKey, movedToolbarKey, /*markupCacheDirty=*/false));
    EXPECT_FALSE(isToolbarDragSceneCacheValid(false, baseKey, movedToolbarKey, false));
    EXPECT_FALSE(isToolbarDragSceneCacheValid(true, baseKey, movedToolbarKey, /*markupCacheDirty=*/true));

    // 选区变更 -> 失效
    state.dragEnd.x = 1020;
    EXPECT_FALSE(isToolbarDragSceneCacheValid(
        true, baseKey, buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, 3u), false));
    state.dragEnd.x = 980;

    // 圆角变更 -> 失效
    state.cornerRadius = 24.0f;
    EXPECT_FALSE(isToolbarDragSceneCacheValid(
        true, baseKey, buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, 3u), false));
    state.cornerRadius = 12.0f;

    // 美化外壳开关变更 -> 失效
    state.beautyShell.enabled = true;
    EXPECT_FALSE(isToolbarDragSceneCacheValid(
        true, baseKey, buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, 3u), false));
    state.beautyShell.enabled = false;

    // 标注修订号递增（markMarkupDirty）-> 失效
    EXPECT_FALSE(isToolbarDragSceneCacheValid(
        true, baseKey, buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, 4u), false));

    // 跨异构 DPI 屏拖动导致 dpiScale 变化 -> 失效
    state.dpiScale = 1.5f;
    EXPECT_FALSE(isToolbarDragSceneCacheValid(
        true, baseKey, buildToolbarDragSceneCacheKey(state, 3115, 1920, 0, 0, 3u), false));
    state.dpiScale = 1.25f;

    // 3. 拖动工具栏跨帧脏区并集：旧工具栏位置与预测新工具栏位置均被覆盖，无拖影残留
    const RECT virtualBounds{0, 0, 3840, 1080};
    const std::vector<RECT> dualMonitors{RECT{0, 0, 1920, 1080}, RECT{1920, 0, 3840, 1080}};
    const auto dualPlan = buildCaptureMonitorViewports(
        virtualBounds, dualMonitors, POINT{600, 400}, {1.0f, 1.0f}, true);
    ASSERT_EQ(dualPlan.viewports.size(), 2u);

    CaptureState dragState{};
    dragState.state = OverlayState::Selected;
    dragState.dpiScale = 1.0f;
    dragState.dragStart = {200, 140};
    dragState.dragEnd = {700, 420};
    dragState.isDraggingToolbar = true;
    dragState.primaryToolbarRect = D2D1::RectF(200.0f, 440.0f, 760.0f, 484.0f);
    const D2D1_SIZE_F dualCanvas = D2D1::SizeF(3840.0f, 1080.0f);
    const D2D1_RECT_F leftMon = D2D1::RectF(0.0f, 0.0f, 1920.0f, 1080.0f);
    const auto prevDragBounds = collectDynamicHudBounds(dragState, dualCanvas, leftMon, leftMon, nullptr);

    // 下一帧拖动工具栏向右跨入副屏（主工具栏布局尚未重建时即通过 customToolbarOrigin 预标脏副屏）
    dragState.hasCustomToolbarPos = true;
    dragState.customToolbarOrigin = D2D1::Point2F(2100.0f, 520.0f);
    const auto nextDragBounds = collectDynamicHudBounds(dragState, dualCanvas, leftMon, leftMon, nullptr);
    const auto dragPlans = computePerMonitorDirtyPlans(dualPlan.viewports, prevDragBounds, nextDragBounds, false);
    ASSERT_EQ(dragPlans.size(), 2u);
    EXPECT_TRUE(dragPlans[0].dirty); // 左屏清理旧工具栏
    EXPECT_TRUE(dragPlans[1].dirty); // 右屏立即绘制新工具栏
}

TEST(CaptureMultiMonitorPolicyTest, FloatingGlassBarBitmapBrushZeroLayerPixelAndDragContinuity) {
    using namespace tools3000::capture;

    // 1. 仿射变换矩阵 SSOT 数学精度校验：标准降采样、非零 canvasOrigin 与负坐标副屏 100% 精确映射
    {
        struct MappingCase {
            D2D1_POINT_2F origin;
            D2D1_SIZE_F canvasSize;
            D2D1_SIZE_F bmpSize;
            D2D1_POINT_2F sampleLogical;
        };
        const MappingCase cases[] = {
            {{0.0f, 0.0f},       {3840.0f, 2160.0f}, {1280.0f, 720.0f},  {1920.0f, 1080.0f}},
            {{40.0f, 16.0f},     {640.0f, 88.0f},    {400.0f, 44.0f},    {200.0f, 60.0f}},
            {{-1920.0f, -400.0f},{5280.0f, 2560.0f}, {1280.0f, 620.0f},  {-1200.0f, 540.0f}},
        };
        for (const auto& c : cases) {
            const D2D1_MATRIX_3X2_F rawMat = FloatingGlassBar::computeBackdropBrushTransform(
                c.origin, c.canvasSize, c.bmpSize);
            const D2D1::Matrix3x2F mat = *D2D1::Matrix3x2F::ReinterpretBaseType(&rawMat);
            D2D1::Matrix3x2F invMat = mat;
            ASSERT_TRUE(invMat.Invert());

            const D2D1_POINT_2F mappedBmp = invMat.TransformPoint(c.sampleLogical);
            const float expectedU = ((c.sampleLogical.x - c.origin.x) / c.canvasSize.width) * c.bmpSize.width;
            const float expectedV = ((c.sampleLogical.y - c.origin.y) / c.canvasSize.height) * c.bmpSize.height;
            EXPECT_NEAR(mappedBmp.x, expectedU, 1e-3f);
            EXPECT_NEAR(mappedBmp.y, expectedV, 1e-3f);

            const D2D1_POINT_2F roundTrip = mat.TransformPoint(D2D1::Point2F(expectedU, expectedV));
            EXPECT_NEAR(roundTrip.x, c.sampleLogical.x, 1e-3f);
            EXPECT_NEAR(roundTrip.y, c.sampleLogical.y, 1e-3f);
        }
    }

    // 2. 真实 Direct2D 离屏 WIC RenderTarget 像素验证：
    //    验证 ID2D1BitmapBrush 零层圆角直绘在常规模式、WARP 快速模式、拖动平移、边缘越界与多屏偏移下
    //    均真实折射底层红/蓝彩色背板且圆角外四角保持绝对透明无越界污染。
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_glass_bitmap_brush_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    struct CfgRestoreGuard {
        std::filesystem::path prev;
        std::filesystem::path tmp;
        ~CfgRestoreGuard() {
            auto& c = tools3000::core::ConfigManager::instance();
            c.shutdown();
            if (!prev.empty()) (void)c.initialize(prev.parent_path(), prev.filename().string());
            std::error_code rmEc;
            std::filesystem::remove_all(tmp, rmEc);
        }
    } cfgGuard{prevCfgPath, tempCfgDir};

    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));
    cfg.set<std::string>("/general/surfaceMaterial", "mica");
    cfg.set<std::string>("/capture/floatingOverlayStyle", "frosted");

    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool comOwned = (comHr == S_OK || comHr == S_FALSE);
    struct ComGuard {
        bool owned = false;
        ~ComGuard() { if (owned) CoUninitialize(); }
    } comGuard{comOwned};

    Microsoft::WRL::ComPtr<IWICImagingFactory> wicFactory;
    ASSERT_HRESULT_SUCCEEDED(CoCreateInstance(
        CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(wicFactory.GetAddressOf())));
    ASSERT_NE(wicFactory, nullptr);

    constexpr UINT kCanvasW = 400u;
    constexpr UINT kCanvasH = 200u;
    Microsoft::WRL::ComPtr<IWICBitmap> wicTargetBmp;
    ASSERT_HRESULT_SUCCEEDED(wicFactory->CreateBitmap(
        kCanvasW, kCanvasH, GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad, wicTargetBmp.GetAddressOf()));
    ASSERT_NE(wicTargetBmp, nullptr);

    Microsoft::WRL::ComPtr<ID2D1Factory> d2dFactory;
    ASSERT_HRESULT_SUCCEEDED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, d2dFactory.GetAddressOf()));
    ASSERT_NE(d2dFactory, nullptr);

    Microsoft::WRL::ComPtr<ID2D1RenderTarget> wicRt;
    const auto rtProps = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_SOFTWARE,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    ASSERT_HRESULT_SUCCEEDED(d2dFactory->CreateWicBitmapRenderTarget(
        wicTargetBmp.Get(), rtProps, wicRt.GetAddressOf()));
    ASSERT_NE(wicRt, nullptr);

    // 刻意构造 1/2 降采样背板位图 (200x100 -> 映射到 400x200 逻辑画布)：左半鲜红，右半鲜蓝
    constexpr int kBmpW = 200;
    constexpr int kBmpH = 100;
    cv::Mat blurredBackdrop(kBmpH, kBmpW, CV_8UC4, cv::Scalar(245, 20, 20, 255)); // 右半鲜蓝 (BGRA)
    blurredBackdrop(cv::Rect(0, 0, kBmpW / 2, kBmpH)).setTo(cv::Scalar(20, 20, 245, 255)); // 左半鲜红 (BGRA)

    Microsoft::WRL::ComPtr<ID2D1Bitmap> blurBmp;
    ASSERT_TRUE(FloatingGlassBar::createBackdropBitmap(wicRt.Get(), blurredBackdrop, blurBmp.GetAddressOf()));
    ASSERT_NE(blurBmp, nullptr);

    auto readWicPixel = [&](UINT x, UINT y) -> cv::Vec4b {
        WICRect lockRect{static_cast<INT>(x), static_cast<INT>(y), 1, 1};
        Microsoft::WRL::ComPtr<IWICBitmapLock> lock;
        EXPECT_HRESULT_SUCCEEDED(wicTargetBmp->Lock(&lockRect, WICBitmapLockRead, lock.GetAddressOf()));
        if (!lock) return cv::Vec4b(0, 0, 0, 0);
        UINT bufSize = 0;
        WICInProcPointer ptr = nullptr;
        EXPECT_HRESULT_SUCCEEDED(lock->GetDataPointer(&bufSize, &ptr));
        if (!ptr || bufSize < 4u) return cv::Vec4b(0, 0, 0, 0);
        return cv::Vec4b(ptr[0], ptr[1], ptr[2], ptr[3]);
    };

    // 刻意将 GlassBackdropContext::factory 置 nullptr，同时验证新管线彻底零 Geometry / 零 Layer 依赖
    const FloatingGlassBar::GlassBackdropContext backdropCtx{
        nullptr,
        blurBmp.Get(),
        D2D1::SizeF(static_cast<float>(kCanvasW), static_cast<float>(kCanvasH)),
        D2D1::Point2F(0.0f, 0.0f),
    };
    const FloatingGlassBar::ScopedGlassBackdrop backdropScope(&backdropCtx);

    for (bool isDark : {false, true}) {
        const auto pal = FloatingGlassBar::resolveThemePaletteForState(
            isDark, /*highContrast=*/false, "mica", "blue");
        const FloatingGlassBar::ScopedDisplayPalette palScope(&pal);

        cv::Vec4b fullLeftPx{}, fastLeftPx{};
        cv::Vec4b fullRightPx{}, fastRightPx{};

        // 2a. 横跨红/蓝边界的浮岛：fastInteractiveMode = false 与 true 均真实透出底层红/蓝折射
        for (bool fastMode : {false, true}) {
            const FloatingGlassBar::ScopedFastInteractiveMode fastScope(fastMode);
            wicRt->BeginDraw();
            wicRt->SetTransform(D2D1::Matrix3x2F::Identity());
            wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
            FloatingGlassBar::drawGlassPanel(
                wicRt.Get(),
                D2D1::RectF(40.0f, 40.0f, 360.0f, 100.0f),
                16.0f,
                FloatingGlassBar::StyleOptions{isDark, 1.0f, fastMode});
            ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());

            const cv::Vec4b leftPx = readWicPixel(100u, 70u);
            const cv::Vec4b rightPx = readWicPixel(300u, 70u);
            const cv::Vec4b farCornerPx = readWicPixel(2u, 2u);
            EXPECT_GT(static_cast<int>(leftPx[2]), static_cast<int>(leftPx[0]) + 45)
                << "isDark=" << isDark << " fastMode=" << fastMode << " left half must refract red backdrop";
            EXPECT_GT(static_cast<int>(rightPx[0]), static_cast<int>(rightPx[2]) + 45)
                << "isDark=" << isDark << " fastMode=" << fastMode << " right half must refract blue backdrop";
            EXPECT_EQ(farCornerPx[3], 0)
                << "isDark=" << isDark << " fastMode=" << fastMode << " outside canvas must stay transparent";

            if (fastMode) {
                fastLeftPx = leftPx;
                fastRightPx = rightPx;
            } else {
                fullLeftPx = leftPx;
                fullRightPx = rightPx;
            }
        }

        // 常规模式与轻量模式核心折射色彩平滑一致（无“灭灯变白板”断层跳变）
        EXPECT_LE(std::abs(static_cast<int>(fullLeftPx[2]) - static_cast<int>(fastLeftPx[2])), 24);
        EXPECT_LE(std::abs(static_cast<int>(fullRightPx[0]) - static_cast<int>(fastRightPx[0])), 24);

        // 2b. fullSurfaceWindowMode 圆角裁剪精确性校验：四角外部严格 Alpha == 0，内部真实透光
        for (bool fastMode : {false, true}) {
            wicRt->BeginDraw();
            wicRt->SetTransform(D2D1::Matrix3x2F::Identity());
            FloatingGlassBar::drawGlassPanel(
                wicRt.Get(),
                D2D1::RectF(0.0f, 0.0f, static_cast<float>(kCanvasW), static_cast<float>(kCanvasH)),
                24.0f,
                FloatingGlassBar::StyleOptions{isDark, 1.0f, fastMode});
            ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());

            EXPECT_GT(static_cast<int>(readWicPixel(80u, 100u)[2]),
                      static_cast<int>(readWicPixel(80u, 100u)[0]) + 45);
            EXPECT_GT(static_cast<int>(readWicPixel(320u, 100u)[0]),
                      static_cast<int>(readWicPixel(320u, 100u)[2]) + 45);
            EXPECT_EQ(readWicPixel(0u, 0u)[3], 0);
            EXPECT_EQ(readWicPixel(kCanvasW - 1u, 0u)[3], 0);
            EXPECT_EQ(readWicPixel(0u, kCanvasH - 1u)[3], 0);
            EXPECT_EQ(readWicPixel(kCanvasW - 1u, kCanvasH - 1u)[3], 0);
        }

        // 2c. 模拟拖动平移工具栏：从左侧红区拖到右侧蓝区，玻璃色斑实时跟随位置流动
        for (bool fastMode : {false, true}) {
            wicRt->BeginDraw();
            wicRt->SetTransform(D2D1::Matrix3x2F::Identity());
            wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
            FloatingGlassBar::drawGlassPanel(
                wicRt.Get(), D2D1::RectF(20.0f, 40.0f, 160.0f, 100.0f), 14.0f,
                FloatingGlassBar::StyleOptions{isDark, 1.0f, fastMode});
            ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());
            const cv::Vec4b posAPx = readWicPixel(90u, 70u);
            EXPECT_GT(static_cast<int>(posAPx[2]), static_cast<int>(posAPx[0]) + 45);

            wicRt->BeginDraw();
            wicRt->SetTransform(D2D1::Matrix3x2F::Identity());
            wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
            FloatingGlassBar::drawGlassPanel(
                wicRt.Get(), D2D1::RectF(240.0f, 40.0f, 380.0f, 100.0f), 14.0f,
                FloatingGlassBar::StyleOptions{isDark, 1.0f, fastMode});
            ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());
            const cv::Vec4b posBPx = readWicPixel(310u, 70u);
            EXPECT_GT(static_cast<int>(posBPx[0]), static_cast<int>(posBPx[2]) + 45);
        }
    }

    // 2d. 贴边轻微越界防“断电”校验：面板向左越出画布边缘 18px，D2D1_EXTEND_MODE_CLAMP 持续保持毛玻璃折射
    {
        const auto pal = FloatingGlassBar::resolveThemePaletteForState(false, false, "mica", "blue");
        const FloatingGlassBar::ScopedDisplayPalette palScope(&pal);
        wicRt->BeginDraw();
        wicRt->SetTransform(D2D1::Matrix3x2F::Identity());
        wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
        FloatingGlassBar::drawGlassPanel(
            wicRt.Get(), D2D1::RectF(-18.0f, 40.0f, 140.0f, 100.0f), 14.0f,
            FloatingGlassBar::StyleOptions{false, 1.0f, false});
        ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());
        const cv::Vec4b edgePx = readWicPixel(40u, 70u);
        EXPECT_GT(static_cast<int>(edgePx[2]), static_cast<int>(edgePx[0]) + 45);
    }

    // 2e. 多屏副视口平移变换校验：rt 挂载 Translation(-200, 0) 后，
    //     逻辑坐标 (240..380) 精确落在副屏局部 (40..180) 且采样到逻辑画布右半蓝色背景
    {
        const auto pal = FloatingGlassBar::resolveThemePaletteForState(false, false, "mica", "blue");
        const FloatingGlassBar::ScopedDisplayPalette palScope(&pal);
        wicRt->BeginDraw();
        wicRt->SetTransform(D2D1::Matrix3x2F::Translation(-200.0f, 0.0f));
        wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.0f));
        FloatingGlassBar::drawGlassPanel(
            wicRt.Get(), D2D1::RectF(240.0f, 40.0f, 380.0f, 100.0f), 14.0f,
            FloatingGlassBar::StyleOptions{false, 1.0f, false});
        ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());
        const cv::Vec4b vp2Px = readWicPixel(110u, 70u);
        EXPECT_GT(static_cast<int>(vp2Px[0]), static_cast<int>(vp2Px[2]) + 45);
    }
}

TEST(CaptureMultiMonitorPolicyTest, FloatingOverlayStylePolicy) {
    using namespace tools3000::capture;

    // 1. 纯策略枚举解析：空串与未知值安全回退 Solid；仅 frosted（大小写不敏感）解析为 Frosted
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle(""), FloatingOverlayStyle::Solid);
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle("solid"), FloatingOverlayStyle::Solid);
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle("SOLID"), FloatingOverlayStyle::Solid);
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle("unknown_mode"), FloatingOverlayStyle::Solid);
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle("frosted"), FloatingOverlayStyle::Frosted);
    EXPECT_EQ(FloatingGlassBar::parseFloatingOverlayStyle(" Frosted "), FloatingOverlayStyle::Frosted);

    // 2. 背板启用裁决矩阵：默认 solid 永不抓屏；仅 frosted + 非 solid 材质 + 非高对比 + 开启透明时返回 true
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("solid", "mica", false, true));
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("solid", "acrylic", false, true));
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("", "mica", false, true));
    EXPECT_TRUE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "mica", false, true));
    EXPECT_TRUE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "mica_alt", false, true));
    EXPECT_TRUE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "acrylic", false, true));
    EXPECT_TRUE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "warm", false, true));
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "solid", false, true));
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "mica", true, true));
    EXPECT_FALSE(FloatingGlassBar::shouldUseFrostedBackdrop("frosted", "mica", false, false));

    // 3. 隔离配置环境验证默认读取值与 BackdropCache 零抓屏、零显存契约
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_overlay_style_policy_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempCfgDir, ec);
    std::filesystem::create_directories(tempCfgDir, ec);

    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    struct CfgRestoreGuard {
        std::filesystem::path prev;
        std::filesystem::path tmp;
        ~CfgRestoreGuard() {
            auto& c = tools3000::core::ConfigManager::instance();
            c.shutdown();
            if (!prev.empty()) (void)c.initialize(prev.parent_path(), prev.filename().string());
            std::error_code rmEc;
            std::filesystem::remove_all(tmp, rmEc);
        }
    } cfgGuard{prevCfgPath, tempCfgDir};

    cfg.shutdown();
    ASSERT_TRUE(cfg.initialize(tempCfgDir, "config.json"));

    // 未配置 /capture/floatingOverlayStyle 时默认纯净实底
    EXPECT_EQ(FloatingGlassBar::currentFloatingOverlayStyle(), FloatingOverlayStyle::Solid);

    cfg.set<std::string>("/capture/floatingOverlayStyle", "frosted");
    EXPECT_EQ(FloatingGlassBar::currentFloatingOverlayStyle(), FloatingOverlayStyle::Frosted);

    cfg.set<std::string>("/capture/floatingOverlayStyle", "solid");
    cfg.set<std::string>("/general/surfaceMaterial", "mica");
    EXPECT_EQ(FloatingGlassBar::currentFloatingOverlayStyle(), FloatingOverlayStyle::Solid);

    Microsoft::WRL::ComPtr<ID2D1Factory> factory;
    ASSERT_HRESULT_SUCCEEDED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, factory.GetAddressOf()));
    Microsoft::WRL::ComPtr<ID2D1DCRenderTarget> dcRt;
    const auto rtProps = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f);
    ASSERT_HRESULT_SUCCEEDED(factory->CreateDCRenderTarget(&rtProps, dcRt.GetAddressOf()));

    FloatingGlassBar::BackdropCache cache;
    EXPECT_FALSE(cache.ensureForScreenRect(dcRt.Get(), RECT{0, 0, 160, 48}, /*windowVisible=*/false));
    EXPECT_FALSE(cache.valid);
    EXPECT_EQ(cache.bitmap, nullptr);
}

TEST(CaptureMultiMonitorPolicyTest, LuminosityCorridorAndContrast) {
    using namespace tools3000::capture;

    auto srgbToLinear = [](double c01) -> double {
        return (c01 <= 0.04045) ? (c01 / 12.92) : std::pow((c01 + 0.055) / 1.055, 2.4);
    };
    auto relLumColor = [&](const D2D1_COLOR_F& c) -> double {
        return 0.2126 * srgbToLinear(c.r) + 0.7152 * srgbToLinear(c.g) + 0.0722 * srgbToLinear(c.b);
    };
    auto wcagCr = [&](const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) -> double {
        const double la = relLumColor(a);
        const double lb = relLumColor(b);
        return ((std::max)(la, lb) + 0.05) / ((std::min)(la, lb) + 0.05);
    };
    auto pixelLuma = [](const cv::Vec4b& px) -> double {
        return 0.0722 * static_cast<double>(px[0])
             + 0.7152 * static_cast<double>(px[1])
             + 0.2126 * static_cast<double>(px[2]);
    };

    // 1. 纯像素 Luminosity 亮度走廊边界校验
    const cv::Vec4b lightFromBlack = FloatingGlassBar::remapPixelToLuminosityCorridor(cv::Vec4b(0, 0, 0, 255), false);
    const cv::Vec4b lightFromWhite = FloatingGlassBar::remapPixelToLuminosityCorridor(cv::Vec4b(255, 255, 255, 255), false);
    EXPECT_GE(pixelLuma(lightFromBlack), 214.0);
    EXPECT_LE(pixelLuma(lightFromWhite), 255.0);
    EXPECT_EQ(lightFromBlack[3], 255u);

    const cv::Vec4b darkFromWhite = FloatingGlassBar::remapPixelToLuminosityCorridor(cv::Vec4b(255, 255, 255, 255), true);
    const cv::Vec4b darkFromBlack = FloatingGlassBar::remapPixelToLuminosityCorridor(cv::Vec4b(0, 0, 0, 255), true);
    EXPECT_LE(pixelLuma(darkFromWhite), 62.0);
    EXPECT_GE(pixelLuma(darkFromBlack), 14.0);
    EXPECT_EQ(darkFromWhite[3], 255u);

    // 2. 全流程 buildBlurredVibrancyBackdrop 亮度安全走廊校验（纯黑浅色 >= 214，纯白深色 <= 62）
    {
        cv::Mat pureBlack(60, 200, CV_8UC4, cv::Scalar(0, 0, 0, 255));
        const cv::Mat lightBackdrop = FloatingGlassBar::buildBlurredVibrancyBackdrop(pureBlack, /*isDark=*/false, 1280);
        ASSERT_FALSE(lightBackdrop.empty());
        EXPECT_EQ(lightBackdrop.cols, 200);
        EXPECT_EQ(lightBackdrop.rows, 60);
        EXPECT_GE(pixelLuma(lightBackdrop.at<cv::Vec4b>(30, 100)), 214.0);
        EXPECT_EQ(lightBackdrop.at<cv::Vec4b>(30, 100)[3], 255u);

        cv::Mat pureWhite(60, 200, CV_8UC4, cv::Scalar(255, 255, 255, 255));
        const cv::Mat darkBackdrop = FloatingGlassBar::buildBlurredVibrancyBackdrop(pureWhite, /*isDark=*/true, 1280);
        ASSERT_FALSE(darkBackdrop.empty());
        EXPECT_EQ(darkBackdrop.cols, 200);
        EXPECT_EQ(darkBackdrop.rows, 60);
        EXPECT_LE(pixelLuma(darkBackdrop.at<cv::Vec4b>(30, 100)), 62.0);
        EXPECT_EQ(darkBackdrop.at<cv::Vec4b>(30, 100)[3], 255u);
    }

    // 3. 硬黑白竖直边界宽核柔焦校验：跨 x=200 硬切线必须平滑过渡，无竖直硬切跳变
    {
        cv::Mat hardEdge(60, 400, CV_8UC4, cv::Scalar(255, 255, 255, 255));
        hardEdge(cv::Rect(0, 0, 200, 60)).setTo(cv::Scalar(0, 0, 0, 255));

        for (bool isDark : {false, true}) {
            const cv::Mat smoothed = FloatingGlassBar::buildBlurredVibrancyBackdrop(hardEdge, isDark, 1280);
            ASSERT_EQ(smoothed.cols, 400);
            ASSERT_EQ(smoothed.rows, 60);

            double maxAdjacentStep = 0.0;
            for (int x = 185; x <= 215; ++x) {
                const double l0 = pixelLuma(smoothed.at<cv::Vec4b>(30, x));
                const double l1 = pixelLuma(smoothed.at<cv::Vec4b>(30, x + 1));
                maxAdjacentStep = (std::max)(maxAdjacentStep, std::abs(l1 - l0));
            }
            EXPECT_LE(maxAdjacentStep, 2.5) << "isDark=" << isDark << " hard black-white seam must dissolve smoothly";
            // 左右远端仍保留单调递增的柔和明暗呼吸层次
            EXPECT_GT(pixelLuma(smoothed.at<cv::Vec4b>(30, 360)),
                      pixelLuma(smoothed.at<cv::Vec4b>(30, 40)) + 20.0)
                << "isDark=" << isDark;
        }
    }

    // 4. 浅色实底与前景色对比度提纯校验（纯白 #FFFFFF 底 + 墨黑 iconDefault 对比度 >= 14:1）
    {
        const auto lightSolid = FloatingGlassBar::resolveThemePaletteForState(false, false, "solid", "blue");
        EXPECT_FLOAT_EQ(lightSolid.panelBg.r, 1.0f);
        EXPECT_FLOAT_EQ(lightSolid.panelBg.g, 1.0f);
        EXPECT_FLOAT_EQ(lightSolid.panelBg.b, 1.0f);
        EXPECT_FLOAT_EQ(lightSolid.panelBg.a, 1.0f);

        const D2D1_COLOR_F pureWhite = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        EXPECT_GE(wcagCr(lightSolid.iconDefault, pureWhite), 14.0);
        EXPECT_GE(wcagCr(lightSolid.primaryText, pureWhite), 16.0);
        EXPECT_GE(wcagCr(lightSolid.secondaryText, pureWhite), 9.0);

        const auto darkSolid = FloatingGlassBar::resolveThemePaletteForState(true, false, "solid", "blue");
        EXPECT_FLOAT_EQ(darkSolid.panelBg.a, 1.0f);
        EXPECT_GE(wcagCr(darkSolid.iconDefault, darkSolid.panelBg), 12.0);
    }

    // 5. 强调文字 WCAG >= 5.5:1 自适应保底校验（覆盖青色、琥珀、亮蓝、薄荷与深色高饱和色）
    {
        const D2D1_COLOR_F lightBg = D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        const D2D1_COLOR_F darkBg = D2D1::ColorF(0x181A20u, 1.0f);

        const D2D1_COLOR_F lightAccents[] = {
            D2D1::ColorF(0x06B6D4u, 1.0f), // 极光青
            D2D1::ColorF(0xF59E0Bu, 1.0f), // 琥珀金
            D2D1::ColorF(0x3B82F6u, 1.0f), // 亮海蓝
            D2D1::ColorF(0x10B981u, 1.0f), // 薄荷绿
            D2D1::ColorF(0xFACC15u, 1.0f), // 亮柠黄
        };
        for (const auto& acc : lightAccents) {
            const D2D1_COLOR_F safe = FloatingGlassBar::ensureAccessibleAccentText(acc, lightBg, false, 5.5f);
            EXPECT_GE(wcagCr(safe, lightBg), 5.5);
        }

        const D2D1_COLOR_F darkAccents[] = {
            D2D1::ColorF(0x1D4ED8u, 1.0f), // 深蓝
            D2D1::ColorF(0x5B21B6u, 1.0f), // 深紫
            D2D1::ColorF(0x312E81u, 1.0f), // 暗靛蓝
        };
        for (const auto& acc : darkAccents) {
            const D2D1_COLOR_F safe = FloatingGlassBar::ensureAccessibleAccentText(acc, darkBg, true, 5.5f);
            EXPECT_GE(wcagCr(safe, darkBg), 5.5);
        }

        const D2D1_COLOR_F lightCorridorWorst = D2D1::ColorF(0xE6E9EEu, 1.0f);
        const D2D1_COLOR_F darkCorridorWorst = D2D1::ColorF(0x282B33u, 1.0f);
        for (bool isDark : {false, true}) {
            const D2D1_COLOR_F worstBg = isDark ? darkCorridorWorst : lightCorridorWorst;
            for (const char* accentName : {"blue", "cyan", "amber", "mint", "coral", "violet"}) {
                const auto pal = FloatingGlassBar::resolveThemePaletteForState(isDark, false, "solid", accentName);
                EXPECT_GE(wcagCr(pal.accentText, pal.panelBg), 5.5)
                    << "isDark=" << isDark << " accent=" << accentName;
                EXPECT_GE(wcagCr(pal.accentText, worstBg), 5.5)
                    << "worstCorridor isDark=" << isDark << " accent=" << accentName;
            }
        }
        // 深色模式次要提示/快捷键字在压纯白网页毛玻璃最亮上界 #282B33 时仍保持 >= 5.5:1 清晰度
        const auto darkPal = FloatingGlassBar::resolveThemePaletteForState(true, false, "acrylic", "blue");
        const float ma = darkPal.mutedText.a;
        const D2D1_COLOR_F compositedDarkMuted = D2D1::ColorF(
            darkPal.mutedText.r * ma + darkCorridorWorst.r * (1.0f - ma),
            darkPal.mutedText.g * ma + darkCorridorWorst.g * (1.0f - ma),
            darkPal.mutedText.b * ma + darkCorridorWorst.b * (1.0f - ma),
            1.0f);
        EXPECT_GE(wcagCr(compositedDarkMuted, darkCorridorWorst), 5.5);
    }

    // 6. 实机 Direct2D 离屏像素验证：浅色纯净实底在纯黑幕布上 100% 纯白 #FFFFFF 零漏黑且无发毛外白光环
    {
        const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        const bool comOwned = (comHr == S_OK || comHr == S_FALSE);
        struct ComGuard {
            bool owned = false;
            ~ComGuard() { if (owned) CoUninitialize(); }
        } comGuard{comOwned};

        Microsoft::WRL::ComPtr<IWICImagingFactory> wicFactory;
        ASSERT_HRESULT_SUCCEEDED(CoCreateInstance(
            CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(wicFactory.GetAddressOf())));
        constexpr UINT kW = 320u;
        constexpr UINT kH = 120u;
        Microsoft::WRL::ComPtr<IWICBitmap> wicBmp;
        ASSERT_HRESULT_SUCCEEDED(wicFactory->CreateBitmap(
            kW, kH, GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad, wicBmp.GetAddressOf()));

        Microsoft::WRL::ComPtr<ID2D1Factory> d2dFactory;
        ASSERT_HRESULT_SUCCEEDED(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, d2dFactory.GetAddressOf()));
        Microsoft::WRL::ComPtr<ID2D1RenderTarget> wicRt;
        const auto rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f);
        ASSERT_HRESULT_SUCCEEDED(d2dFactory->CreateWicBitmapRenderTarget(
            wicBmp.Get(), rtProps, wicRt.GetAddressOf()));

        auto readPx = [&](UINT x, UINT y) -> cv::Vec4b {
            WICRect lr{static_cast<INT>(x), static_cast<INT>(y), 1, 1};
            Microsoft::WRL::ComPtr<IWICBitmapLock> lock;
            EXPECT_HRESULT_SUCCEEDED(wicBmp->Lock(&lr, WICBitmapLockRead, lock.GetAddressOf()));
            if (!lock) return cv::Vec4b(0, 0, 0, 0);
            UINT sz = 0;
            WICInProcPointer ptr = nullptr;
            EXPECT_HRESULT_SUCCEEDED(lock->GetDataPointer(&sz, &ptr));
            return (ptr && sz >= 4u) ? cv::Vec4b(ptr[0], ptr[1], ptr[2], ptr[3]) : cv::Vec4b(0, 0, 0, 0);
        };

        const auto lightPal = FloatingGlassBar::resolveThemePaletteForState(false, false, "mica", "blue");
        const FloatingGlassBar::ScopedDisplayPalette palScope(&lightPal);
        const FloatingGlassBar::ScopedGlassBackdrop noBackdrop(nullptr);

        wicRt->BeginDraw();
        wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
        FloatingGlassBar::drawGlassPanel(
            wicRt.Get(), D2D1::RectF(40.0f, 36.0f, 280.0f, 84.0f), 12.0f,
            FloatingGlassBar::StyleOptions{false, 1.0f, false});
        ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());

        // 面板中轴上下全部为 100% 不透明极净纯白 #FFFFFF，绝无冷蓝灰渐变与漏黑
        const cv::Vec4b topInner = readPx(160u, 46u);
        const cv::Vec4b botInner = readPx(160u, 74u);
        EXPECT_EQ(topInner, cv::Vec4b(255, 255, 255, 255));
        EXPECT_EQ(botInner, cv::Vec4b(255, 255, 255, 255));

        // 顶边正外侧 2px (y=34) 绝不出现旧版发毛白光环
        const cv::Vec4b outerTop = readPx(160u, 34u);
        EXPECT_LE(static_cast<int>(outerTop[0]) + outerTop[1] + outerTop[2], 6);

        // 即使挂载了鲜红残留模糊背板，在 solid 模式下 drawGlassPanel 仍须强守 100% 纯白零透底
        cv::Mat redBackdrop(kH, kW, CV_8UC4, cv::Scalar(10, 10, 240, 255));
        Microsoft::WRL::ComPtr<ID2D1Bitmap> redBmp;
        ASSERT_TRUE(FloatingGlassBar::createBackdropBitmap(wicRt.Get(), redBackdrop, redBmp.GetAddressOf()));
        const FloatingGlassBar::GlassBackdropContext staleCtx{
            nullptr, redBmp.Get(), D2D1::SizeF(static_cast<float>(kW), static_cast<float>(kH)), D2D1::Point2F(0.0f, 0.0f)};
        auto& cfg = tools3000::core::ConfigManager::instance();
        const std::string prevStyle = cfg.get<std::string>("/capture/floatingOverlayStyle", "solid");
        cfg.set<std::string>("/capture/floatingOverlayStyle", "solid");
        {
            const FloatingGlassBar::ScopedGlassBackdrop staleScope(&staleCtx);
            wicRt->BeginDraw();
            wicRt->Clear(D2D1::ColorF(0.0f, 0.0f, 0.0f, 1.0f));
            FloatingGlassBar::drawGlassPanel(
                wicRt.Get(), D2D1::RectF(40.0f, 36.0f, 280.0f, 84.0f), 12.0f,
                FloatingGlassBar::StyleOptions{false, 1.0f, false});
            ASSERT_HRESULT_SUCCEEDED(wicRt->EndDraw());
        }
        cfg.set<std::string>("/capture/floatingOverlayStyle", prevStyle);
        EXPECT_EQ(readPx(160u, 60u), cv::Vec4b(255, 255, 255, 255));
    }
}
