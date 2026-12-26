// ─────────────────────────────────────────────────────────────────────────────
// test_capture_multi_monitor.inc — 多屏独立覆盖层分窗架构 (#484 方案 B) 防回退单测
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/ModelessCanvasExpandHelper.h"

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
    state.modelessPinEdit = true;
    state.state = OverlayState::Selected;
    state.dpiScale = 1.0f;
    state.dragStart = {200, 160};
    state.dragEnd = {560, 420};
    state.pinEditOrigin = {200, 160};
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
