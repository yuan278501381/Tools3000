// ─────────────────────────────────────────────────────────────────────────────
// test_capture_detection_stability.inc — 截图自动识别稳定性、抗闪烁与冻屏边缘吸附单测
//
// 覆盖 4 项已验证根因修复的防回退契约：
//   1. 多屏 CaptureOverlay（主/副视口）Z-Order 自排除与覆盖点判定；
//   2. 浏览器/Electron 冻屏视觉边缘精准吸附（B 站卡片偏移回归 + 安全护栏）；
//   3. Chrome/Electron 55ms 竞态消除与部分超时 DFS 防缓存毒化/防大容器闪跳；
//   4. #488 窗口外缘磁性整窗带 10/16 DIP 施密特触发器迟滞与空间死区联动。
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureDetectionMotion.h"
#include "capture/core/ElementHierarchyPolicy.h"
#include "capture/core/FrozenFrameEdgeSnap.h"
#include "capture/core/WindowElementDetector.h"

#include <opencv2/imgproc.hpp>
#include <vector>

TEST(CaptureDetectionStabilityTest, MultiMonitorCaptureOverlaySelfExclusionAndCoveringCheck) {
    using namespace tools3000::capture;

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    ASSERT_GT(vw, 0);
    ASSERT_GT(vh, 0);

    HINSTANCE hInst = GetModuleHandleW(nullptr);
    const wchar_t* kOverlayCls = L"Tools3000_CaptureOverlay";
    const wchar_t* kTargetCls = L"Tools3000_TestTargetUnderOverlayWnd";

    auto ensureClass = [hInst](const wchar_t* name) -> bool {
        WNDCLASSEXW existing{sizeof(existing)};
        if (GetClassInfoExW(hInst, name, &existing) != FALSE) {
            return false;
        }
        WNDCLASSEXW wc{sizeof(wc)};
        wc.lpfnWndProc = DefWindowProcW;
        wc.hInstance = hInst;
        wc.lpszClassName = name;
        return RegisterClassExW(&wc) != 0;
    };
    const bool regOverlay = ensureClass(kOverlayCls);
    const bool regTarget = ensureClass(kTargetCls);
    struct ClassCleanup {
        HINSTANCE inst;
        const wchar_t* c1;
        bool r1;
        const wchar_t* c2;
        bool r2;
        ~ClassCleanup() {
            if (r1) UnregisterClassW(c1, inst);
            if (r2) UnregisterClassW(c2, inst);
        }
    } clsCleanup{hInst, kOverlayCls, regOverlay, kTargetCls, regTarget};

    // 前序高耗时 CPU 测试（如视频编码）未泵送主线程 Win32 消息队列超过 5s 时，
    // win32k 会将本测试线程标记为 Hung 并为新显示的 primaryOverlay/secondaryOverlay 生成 DWM `Ghost` 替身窗；
    // 建窗前与显窗后立即排空消息队列即可恢复健康状态，避免 DWM 鬼窗覆盖 targetWnd。
    auto pumpMainThreadQueue = []() {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    };
    pumpMainThreadQueue();

    const int baseX = vx + 180;
    const int baseY = vy + 140;
    HWND targetWnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kTargetCls, L"UnderlyingApp", WS_POPUP | WS_VISIBLE,
        baseX, baseY, 420, 260, nullptr, nullptr, hInst, nullptr);
    HWND primaryOverlay = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kOverlayCls, L"", WS_POPUP,
        baseX - 20, baseY - 20, 220, 300, nullptr, nullptr, hInst, nullptr);
    HWND secondaryOverlay = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kOverlayCls, L"", WS_POPUP,
        baseX + 200, baseY - 20, 260, 300, nullptr, nullptr, hInst, nullptr);
    ASSERT_NE(targetWnd, nullptr);
    ASSERT_NE(primaryOverlay, nullptr);
    ASSERT_NE(secondaryOverlay, nullptr);

    struct WindowCleanup {
        HWND a, b, c;
        ~WindowCleanup() {
            if (c && IsWindow(c)) DestroyWindow(c);
            if (b && IsWindow(b)) DestroyWindow(b);
            if (a && IsWindow(a)) DestroyWindow(a);
        }
    } wndCleanup{targetWnd, primaryOverlay, secondaryOverlay};

    ShowWindow(targetWnd, SW_SHOWNOACTIVATE);
    ShowWindow(primaryOverlay, SW_HIDE);
    ShowWindow(secondaryOverlay, SW_HIDE);

    const POINT ptPrimary{baseX + 60, baseY + 120};
    const POINT ptSecondary{baseX + 300, baseY + 120};
    const POINT ptOutside{baseX + 520, baseY + 120};

    // 1. 覆盖层隐藏态：isAnyCaptureOverlayCoveringPoint 必须为 false（允许首帧直达通道 1）
    EXPECT_FALSE(isAnyCaptureOverlayCoveringPoint({primaryOverlay, secondaryOverlay}, ptPrimary));
    EXPECT_FALSE(isAnyCaptureOverlayCoveringPoint({primaryOverlay, secondaryOverlay}, ptSecondary));

    // 2. 显示主/副两个 Tools3000_CaptureOverlay 并置于 targetWnd 之上
    ShowWindow(primaryOverlay, SW_SHOWNOACTIVATE);
    ShowWindow(secondaryOverlay, SW_SHOWNOACTIVATE);
    SetWindowPos(primaryOverlay, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SetWindowPos(secondaryOverlay, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    pumpMainThreadQueue();

    // 显式传全量句柄与仅传主句柄（靠类名兜底）均必须准确识别副屏覆盖层遮挡
    EXPECT_TRUE(isAnyCaptureOverlayCoveringPoint({primaryOverlay, secondaryOverlay}, ptPrimary));
    EXPECT_TRUE(isAnyCaptureOverlayCoveringPoint({primaryOverlay, secondaryOverlay}, ptSecondary));
    EXPECT_TRUE(isAnyCaptureOverlayCoveringPoint({primaryOverlay}, ptSecondary));
    EXPECT_FALSE(isAnyCaptureOverlayCoveringPoint({primaryOverlay, secondaryOverlay}, ptOutside));

    auto describeHwnd = [](HWND h) -> std::string {
        if (!h) return "null";
        wchar_t cls[128] = {}, title[128] = {};
        GetClassNameW(h, cls, 128);
        GetWindowTextW(h, title, 128);
        RECT rc{};
        GetWindowRect(h, &rc);
        DWORD pid = 0;
        GetWindowThreadProcessId(h, &pid);
        const LONG_PTR ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        auto w2u = [](const wchar_t* w) {
            std::string s;
            for (; w && *w; ++w) s.push_back((*w < 128) ? static_cast<char>(*w) : '?');
            return s;
        };
        return "cls='" + w2u(cls) + "' title='" + w2u(title) + "' pid=" + std::to_string(pid) +
               " selfPid=" + std::to_string(GetCurrentProcessId()) +
               " ex=0x" + std::to_string(static_cast<unsigned long long>(ex)) +
               " rc=[" + std::to_string(rc.left) + "," + std::to_string(rc.top) + "," +
               std::to_string(rc.right) + "," + std::to_string(rc.bottom) + "]";
    };

    // 3. 无论是否显式传入 secondaryOverlay，WindowElementDetector::beginSession 都必须彻底自排除
    //    全部 Tools3000_CaptureOverlay 窗口，绝不让副屏覆盖层泄漏进 Z-Order 快照
    {
        WindowElementDetector detector;
        detector.beginSession(primaryOverlay, vx, vy, vw, vh, nullptr, nullptr, {secondaryOverlay});
        HWND hitPrimary = nullptr;
        HWND hitSecondary = nullptr;
        (void)detector.querySync(ptPrimary, &hitPrimary);
        (void)detector.querySync(ptSecondary, &hitSecondary);
        EXPECT_NE(hitPrimary, primaryOverlay);
        EXPECT_NE(hitPrimary, secondaryOverlay);
        EXPECT_NE(hitSecondary, primaryOverlay);
        EXPECT_NE(hitSecondary, secondaryOverlay);
        EXPECT_EQ(hitPrimary, targetWnd) << "hitPrimary: " << describeHwnd(hitPrimary) << " vs target: " << describeHwnd(targetWnd);
        EXPECT_EQ(hitSecondary, targetWnd) << "hitSecondary: " << describeHwnd(hitSecondary) << " vs target: " << describeHwnd(targetWnd);
        detector.endSession();
    }
    {
        // 即使调用方仅传 nullptr（不传任何句柄），isIgnoredTopLevelClass 也必须拦截主/副覆盖层
        WindowElementDetector detector;
        detector.beginSession(nullptr, vx, vy, vw, vh, nullptr);
        HWND hitSecondary = nullptr;
        (void)detector.querySync(ptSecondary, &hitSecondary);
        EXPECT_NE(hitSecondary, primaryOverlay);
        EXPECT_NE(hitSecondary, secondaryOverlay);
        EXPECT_EQ(hitSecondary, targetWnd) << "hitSecondary2: " << describeHwnd(hitSecondary) << " vs target: " << describeHwnd(targetWnd);
        detector.endSession();
    }
}

TEST(CaptureDetectionStabilityTest, FrozenFrameVisualEdgeSnapForBrowserUiaRects) {
    using namespace tools3000::capture;

    const RECT topBounds{0, 0, 1280, 720};

    // 构造模拟 B 站网页浅色画布 + 高对比度视频封面卡片（真实区域 [200, 100, 480, 280]，模拟 8px 圆角）
    cv::Mat page(720, 1280, CV_8UC4, cv::Scalar(246, 247, 249, 255));
    const RECT realCard{200, 100, 480, 280};
    cv::rectangle(page, cv::Rect(realCard.left, realCard.top, 280, 180), cv::Scalar(58, 44, 34, 255), cv::FILLED);
    // 削去 4 个 8x8 角区模拟圆角卡片，验证中段 76% 采样完全免疫圆角缺口
    cv::rectangle(page, cv::Rect(200, 100, 8, 8), cv::Scalar(246, 247, 249, 255), cv::FILLED);
    cv::rectangle(page, cv::Rect(472, 100, 8, 8), cv::Scalar(246, 247, 249, 255), cv::FILLED);
    cv::rectangle(page, cv::Rect(200, 272, 8, 8), cv::Scalar(246, 247, 249, 255), cv::FILLED);
    cv::rectangle(page, cv::Rect(472, 272, 8, 8), cv::Scalar(246, 247, 249, 255), cv::FILLED);

    // (a) 典型 B 站悬停动画偏移：UIA 框向左偏 10px、向上偏 4px -> 必须像素级精确吸附回真实卡片
    {
        const RECT shiftedUia{190, 96, 470, 276};
        const POINT cursor{320, 180};
        RECT snapped{};
        ASSERT_TRUE(snapBrowserUiaRectToFrozenEdges(page, shiftedUia, topBounds, cursor, snapped));
        EXPECT_EQ(snapped.left, realCard.left);
        EXPECT_EQ(snapped.top, realCard.top);
        EXPECT_EQ(snapped.right, realCard.right);
        EXPECT_EQ(snapped.bottom, realCard.bottom);
    }

    // (a2) 深色主题下的亮色卡片（反向对比极性）同样支持向右偏 8px、向下偏 6px 精准吸附
    {
        cv::Mat darkPage(720, 1280, CV_8UC3, cv::Scalar(24, 26, 30));
        cv::rectangle(darkPage, cv::Rect(300, 200, 260, 160), cv::Scalar(210, 216, 224), cv::FILLED);
        const RECT shiftedUia{308, 206, 568, 366};
        RECT snapped{};
        ASSERT_TRUE(snapBrowserUiaRectToFrozenEdges(darkPage, shiftedUia, topBounds, POINT{420, 280}, snapped));
        EXPECT_EQ(snapped.left, 300);
        EXPECT_EQ(snapped.top, 200);
        EXPECT_EQ(snapped.right, 560);
        EXPECT_EQ(snapped.bottom, 360);
    }

    // (b) 已精确对齐的卡片：四边已有强对比度，绝不触碰（返回 false）
    {
        RECT snapped{};
        EXPECT_FALSE(snapBrowserUiaRectToFrozenEdges(page, realCard, topBounds, POINT{320, 180}, snapped));
        EXPECT_EQ(snapped.left, realCard.left);
        EXPECT_EQ(snapped.top, realCard.top);
        EXPECT_EQ(snapped.right, realCard.right);
        EXPECT_EQ(snapped.bottom, realCard.bottom);
    }

    // (c) 纯色平坦无卡片背景：绝不凭空编造假边界
    {
        cv::Mat flatBg(720, 1280, CV_8UC4, cv::Scalar(240, 240, 240, 255));
        const RECT uiaRect{200, 120, 480, 300};
        RECT snapped{};
        EXPECT_FALSE(snapBrowserUiaRectToFrozenEdges(flatBg, uiaRect, topBounds, POINT{300, 200}, snapped));
        EXPECT_EQ(snapped.left, uiaRect.left);
        EXPECT_EQ(snapped.top, uiaRect.top);
        EXPECT_EQ(snapped.right, uiaRect.right);
        EXPECT_EQ(snapped.bottom, uiaRect.bottom);
    }

    // (d) 安全护栏校验：
    //   1. 尺寸小于 48x36 不触发
    {
        const RECT tinyRect{194, 98, 234, 128}; // 40x30
        RECT snapped{};
        EXPECT_FALSE(snapBrowserUiaRectToFrozenEdges(page, tinyRect, topBounds, POINT{210, 110}, snapped));
    }
    //   2. 面积 >= 70% 顶层窗口不触发
    {
        const RECT giantRect{40, 20, 1240, 700}; // > 88% of 1280x720
        RECT snapped{};
        EXPECT_FALSE(snapBrowserUiaRectToFrozenEdges(page, giantRect, topBounds, POINT{600, 300}, snapped));
    }
    //   3. 若光标落在新吸附边界之外（例如光标在 x=195，吸附后 left=200 会丢失光标），必须守住光标不越界
    {
        const RECT shiftedUia{190, 96, 470, 276};
        const POINT cursorOutsideRealLeft{195, 180};
        RECT snapped{};
        const bool didSnap = snapBrowserUiaRectToFrozenEdges(page, shiftedUia, topBounds, cursorOutsideRealLeft, snapped);
        if (didSnap) {
            EXPECT_LE(snapped.left, cursorOutsideRealLeft.x);
            EXPECT_GT(snapped.right, cursorOutsideRealLeft.x);
            EXPECT_LE(snapped.top, cursorOutsideRealLeft.y);
            EXPECT_GT(snapped.bottom, cursorOutsideRealLeft.y);
        }
    }
    //   4. 剧烈收缩 > 25% 护栏：60x40 卡片两侧各向内 15px 会导致宽度收缩 50% (> 25%)，必须拒绝超限形变
    {
        cv::Mat narrowPage(720, 1280, CV_8UC4, cv::Scalar(245, 245, 245, 255));
        cv::rectangle(narrowPage, cv::Rect(315, 200, 30, 40), cv::Scalar(30, 30, 30, 255), cv::FILLED);
        const RECT wideUia{300, 200, 360, 240}; // 宽 60，左右各缩 15px 会变 30（-50% > 25%）
        RECT snapped{};
        const bool didSnap = snapBrowserUiaRectToFrozenEdges(narrowPage, wideUia, topBounds, POINT{330, 220}, snapped);
        if (didSnap) {
            const int newW = static_cast<int>(snapped.right - snapped.left);
            EXPECT_GE(newW, 45); // 最多缩 25%
            EXPECT_GE(newW, kEdgeSnapMinResultSidePx);
        }
    }
}

TEST(CaptureDetectionStabilityTest, AsyncRefineRacePreventionAndPartialTimeoutGuard) {
    using namespace tools3000::capture;

    // 1. 3A 常量契约：同窗异步等待宽限必须显著高于 55ms UIA 预算，消除 55ms vs 55ms 竞态闪窗
    EXPECT_EQ(kAsyncRefineAwaitFallbackMs, 260u);
    EXPECT_GT(kAsyncRefineAwaitFallbackMs, 55u);
    EXPECT_GE(kAsyncRefineInFlightMaxWaitMs, kAsyncRefineAwaitFallbackMs);

    // 2. 3A 定时器在途守卫：UIA 仍在途 (gen != 0) + 当前已有精细框 + 待提交为粗框 -> 350ms 内绝不抢闪粗框
    const std::vector<DetectedElementCandidate> coarseOnly{
        {RECT{0, 0, 1920, 1080}, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0},
    };
    const std::vector<DetectedElementCandidate> refinedCard{
        {RECT{200, 150, 520, 360}, L"Card", 5.0f, DetectedCandidateKind::UiaElement, 66, false, uia_control_type::kGroup},
    };
    EXPECT_TRUE(shouldDeferCoarseFallbackWhileAsyncInFlight(42u, true, coarseOnly, 1260.0, 1000.0));
    EXPECT_FALSE(shouldDeferCoarseFallbackWhileAsyncInFlight(42u, true, coarseOnly, 1360.0, 1000.0));
    EXPECT_FALSE(shouldDeferCoarseFallbackWhileAsyncInFlight(0u, true, coarseOnly, 1100.0, 1000.0));
    EXPECT_FALSE(shouldDeferCoarseFallbackWhileAsyncInFlight(42u, false, coarseOnly, 1100.0, 1000.0));
    EXPECT_FALSE(shouldDeferCoarseFallbackWhileAsyncInFlight(42u, true, refinedCard, 1100.0, 1000.0));

    // 3. 3A 停留提交门槛遵守 requiredDwellMs（260ms 兜底绝不被 45ms 默认值提前引爆）
    CursorVelocityTracker idleTracker{};
    idleTracker.update(POINT{500, 500}, 1000.0);
    EXPECT_FALSE(shouldCommitDeferredExpansion(1060.0, 1000.0, idleTracker, kAsyncRefineAwaitFallbackMs));
    EXPECT_TRUE(shouldCommitDeferredExpansion(1265.0, 1000.0, idleTracker, kAsyncRefineAwaitFallbackMs));

    // 4. 3B 部分超时 DFS 防闪大容器守卫
    AsyncRefinedHierarchyResult defaultRes{};
    EXPECT_FALSE(defaultRes.isPartialTimeout);

    const RECT activeFineRect{320, 220, 560, 340}; // 240x120 精细元素
    const std::vector<DetectedElementCandidate> giantContainer{
        {RECT{0, 80, 1920, 1040}, L"Doc", 6.0f, DetectedCandidateKind::UiaElement, 60, true, uia_control_type::kDocument},
    };
    // 同窗 + 活跃精细框 + 部分超时 + 大幅扩张 -> 忽略半成品，稳住当前精细框
    EXPECT_TRUE(shouldIgnorePartialTimeoutExpansion(
        /*isPartialTimeout=*/true, /*sameTopWindow=*/true, /*hasAsyncRefinedActive=*/true,
        /*preferWindowFrame=*/false, activeFineRect, giantContainer, 0));
    // 非超时正常结果 -> 不忽略
    EXPECT_FALSE(shouldIgnorePartialTimeoutExpansion(
        /*isPartialTimeout=*/false, true, true, false, activeFineRect, giantContainer, 0));
    // 跨新窗口 -> 不忽略
    EXPECT_FALSE(shouldIgnorePartialTimeoutExpansion(
        true, /*sameTopWindow=*/false, true, false, activeFineRect, giantContainer, 0));
    // 边缘磁性整窗主动吸附 -> 不忽略
    EXPECT_FALSE(shouldIgnorePartialTimeoutExpansion(
        true, true, true, /*preferWindowFrame=*/true, activeFineRect, giantContainer, 0));
    // 非大幅扩张（返回小控件）-> 不忽略
    EXPECT_FALSE(shouldIgnorePartialTimeoutExpansion(
        true, true, true, false, activeFineRect, refinedCard, 0));
}

TEST(CaptureDetectionStabilityTest, WindowFrameEdgeMagnetSchmittTriggerHysteresisAndDeadzone) {
    using namespace tools3000::capture;

    // 1. 施密特触发器常量契约：10 DIP 进入，16 DIP 退出（6 DIP 迟滞带）
    EXPECT_FLOAT_EQ(kWindowFrameEdgeMagnetDip, 10.0f);
    EXPECT_FLOAT_EQ(kWindowFrameEdgeMagnetExitDip, 16.0f);
    EXPECT_FLOAT_EQ(resolveWindowFrameEdgeMagnetDip(false), 10.0f);
    EXPECT_FLOAT_EQ(resolveWindowFrameEdgeMagnetDip(true), 16.0f);

    // 2. 150% DPI 下 Antigravity 风格外框 [100, 100, 1700, 1100]：
    //    进入带 = 10 DIP = 15px（右缘 x >= 1684）；退出带 = 16 DIP = 24px（右缘 x >= 1675）
    const float dpi150 = 1.5f;
    const RECT frameRc{100, 100, 1700, 1100};
    const RECT innerPaneRc{101, 140, 1699, 1099};
    const RECT displayRc{0, 0, 2560, 1440};
    const std::vector<DetectedElementCandidate> stack{
        {innerPaneRc, L"EditorPane", 5.0f, DetectedCandidateKind::UiaElement, 66, true, uia_control_type::kPane},
        {frameRc, L"Antigravity", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0},
        {displayRc, L"Display", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0},
    };

    // (a) 未吸附态 (wasSnapped = false)：距右缘 16px (x=1683) 不吸；距右缘 15px (x=1684) 进入整窗磁吸
    EXPECT_FALSE(shouldPreferWindowFrameByDefault(stack, ElementDetectGranularity::Standard, POINT{1683, 500}, dpi150, nullptr, false));
    const auto enterTarget = resolveHierarchySelectionTarget(stack, ElementDetectGranularity::Standard, dpi150, POINT{1684, 500}, nullptr, false);
    EXPECT_TRUE(enterTarget.preferWindowFrame);
    EXPECT_EQ(enterTarget.index, 1);

    // (b) 已吸附态 (wasSnapped = true)：光标在 10~16 DIP 迟滞带内 (dist = 16px..24px, x=1683..1675) 反复微抖，
    //     必须稳守整窗框绝不来回跳闪！
    for (int x : {1683, 1680, 1677, 1675}) {
        const auto holdTarget = resolveHierarchySelectionTarget(
            stack, ElementDetectGranularity::Standard, dpi150, POINT{x, 500}, nullptr, /*wasWindowFrameEdgeSnapped=*/true);
        EXPECT_TRUE(holdTarget.preferWindowFrame) << "Must stay snapped at x=" << x;
        EXPECT_EQ(holdTarget.index, 1);
    }

    // (c) 已吸附态跨出 16 DIP 退出带 (dist = 25px, x=1674) -> 干净释放整窗磁吸回到内部面板
    const auto exitTarget = resolveHierarchySelectionTarget(
        stack, ElementDetectGranularity::Standard, dpi150, POINT{1674, 500}, nullptr, /*wasWindowFrameEdgeSnapped=*/true);
    EXPECT_FALSE(exitTarget.preferWindowFrame);
    EXPECT_EQ(exitTarget.index, 0);

    // (d) Fine 模式不受迟滞影响，恒为 index 0
    EXPECT_FALSE(shouldPreferWindowFrameByDefault(stack, ElementDetectGranularity::Fine, POINT{1684, 500}, dpi150, nullptr, true));

    // 3. 空间死区 (4 DIP = 6px @ 150% DPI) 与施密特迟滞联动：
    //    - 未吸附态跨入 10 DIP 进入线 (1683 -> 1685，仅 2px < 6px 死区) -> 立即打破死区
    EXPECT_FALSE(isWithinDetectionSpatialDeadzone(
        POINT{1685, 500}, POINT{1683, 500}, POINT{1685, 500}, innerPaneRc, true, dpi150, &frameRc, /*wasWindowFrameEdgeSnapped=*/false));
    //    - 已吸附态在 10 DIP 线两侧微抖 (1685 -> 1683，仅 2px) -> 都在 16 DIP 退出带内，保持死区零重探！
    EXPECT_TRUE(isWithinDetectionSpatialDeadzone(
        POINT{1683, 500}, POINT{1685, 500}, POINT{1683, 500}, frameRc, true, dpi150, &frameRc, /*wasWindowFrameEdgeSnapped=*/true));
    //    - 已吸附态跨出 16 DIP 退出线 (1675 -> 1673，仅 2px < 6px 死区) -> 立即打破死区释放整窗磁吸！
    EXPECT_FALSE(isWithinDetectionSpatialDeadzone(
        POINT{1673, 500}, POINT{1675, 500}, POINT{1673, 500}, frameRc, true, dpi150, &frameRc, /*wasWindowFrameEdgeSnapped=*/true));
}

TEST(CaptureDetectionStabilityTest, StandardModeCoarseSyncInteriorNeverFalselyTriggersWindowFrameEdgeSnap) {
    using namespace tools3000::capture;

    // 精确复现 Antigravity Electron / Chrome 网页内部在「标准区块 (Standard)」模式下闪烁、
    // 而「精细控件 (Fine)」模式不闪烁的致命回归：
    //   当 querySync 在现代无边框 Electron/Chrome 窗口内部仅返回 [WindowFrame, MonitorDisplay] 时，
    //   baseIdx == frameIdx，但光标位于窗口正中央（远离 10 DIP 外缘带、非标题栏、非非客户区间隙）。
    //   shouldPreferWindowFrameByDefault 必须返回 false，严禁把窗口内部误判为整窗外缘磁吸而击穿
    //   KeepActiveAwaitAsync / 抗抖 / 扩张滞后导致每次移动都在 0ms 秒闪整窗！
    const float dpi150 = 1.5f;
    const RECT frameRc{0, 0, 2304, 1440};
    const RECT displayRc{0, 0, 2304, 1440};
    const std::vector<DetectedElementCandidate> coarseSyncStack{
        {frameRc, L"窗口: Antigravity (2304x1440)", 0.0f, DetectedCandidateKind::WindowFrame, 20, true, 0},
        {displayRc, L"屏幕 (2304x1440)", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0},
    };

    // 1. 窗口正中央 interior 点：Standard 与 Fine 模式的 preferWindowFrame 均必须为 false！
    const POINT centerPt{1152, 720};
    EXPECT_FALSE(shouldPreferWindowFrameByDefault(
        coarseSyncStack, ElementDetectGranularity::Standard, centerPt, dpi150, nullptr, false));
    const auto stdCenter = resolveHierarchySelectionTarget(
        coarseSyncStack, ElementDetectGranularity::Standard, dpi150, centerPt, nullptr, false);
    EXPECT_FALSE(stdCenter.preferWindowFrame);
    EXPECT_FALSE(stdCenter.hitViaOuterSlop);

    // 因此 CaptureInput 同窗粗框决策必须落入 KeepActiveAwaitAsync（稳守当前精细聊天块，绝不 0ms 闪整窗）
    CursorDetectionContext ctx{};
    ctx.allowAsyncRefine = true;
    ctx.hasValidOverlayHwnd = true;
    ctx.hasTopWindow = true;
    ctx.sameTopWindow = true;
    ctx.hasActiveVisualRect = true;
    ctx.hasAsyncRefinedActive = true;
    ctx.syncOnlyCoarseWindow = isCoarseWindowOnlyCandidates(coarseSyncStack);
    EXPECT_TRUE(ctx.syncOnlyCoarseWindow);
    EXPECT_EQ(decideCursorDetectionTransition(ctx), CursorDetectionAction::KeepActiveAwaitAsync);

    // 2. 即使光标移动到窗口真正的外缘 10 DIP 带内 (x = 5 <= 15px @ 150% DPI)，
    //    #488 整窗边缘磁吸依然在 Standard 模式下精准生效，Fine 模式仍保持 false
    const POINT leftEdgePt{5, 720};
    const auto stdEdge = resolveHierarchySelectionTarget(
        coarseSyncStack, ElementDetectGranularity::Standard, dpi150, leftEdgePt, nullptr, false);
    EXPECT_TRUE(stdEdge.preferWindowFrame);
    EXPECT_EQ(stdEdge.index, 0);

    const auto fineEdge = resolveHierarchySelectionTarget(
        coarseSyncStack, ElementDetectGranularity::Fine, dpi150, leftEdgePt, nullptr, false);
    EXPECT_FALSE(fineEdge.preferWindowFrame);

    // 3. 当异步 UIA 真的命中非客户区标题栏控件 (kTitleBar) 时，Standard 模式仍优先吸附 WindowFrame
    const std::vector<DetectedElementCandidate> titleBarStack{
        {RECT{0, 0, 2304, 48}, L"工具栏: TitleBar", 0.0f, DetectedCandidateKind::UiaElement, 66, true, uia_control_type::kTitleBar},
        {frameRc, L"窗口: Antigravity", 0.0f, DetectedCandidateKind::WindowFrame, 20, true, 0},
        {displayRc, L"屏幕", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0},
    };
    const auto stdTitle = resolveHierarchySelectionTarget(
        titleBarStack, ElementDetectGranularity::Standard, dpi150, POINT{800, 36}, nullptr, false);
    EXPECT_TRUE(stdTitle.preferWindowFrame);
    EXPECT_EQ(stdTitle.index, 1);
}
