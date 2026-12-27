// ─────────────────────────────────────────────────────────────────────────────
// test_capture_window_frame_snap.inc — Issue #488 截图“标准区块”模式窗口外缘磁性
//                                       整窗吸附与 4 DIP 外扩宽容吸附防回退单测
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureDetectionMotion.h"
#include "capture/core/ElementHierarchyPolicy.h"
#include "capture/core/WindowElementDetector.h"

#include <limits>
#include <vector>

TEST(CaptureWindowFrameSnap488Test, EdgeMagnetAndOuterSlopDpiScalingAndSymmetry) {
    using namespace tools3000::capture;

    // 1. 自解释常量契约校验（零魔术数 SSOT）
    EXPECT_FLOAT_EQ(kWindowFrameEdgeMagnetDip, 10.0f);
    EXPECT_FLOAT_EQ(kWindowFrameOuterSlopDip, 4.0f);

    // 2. 常见 Windows DPI 缩放因子物理像素换算（100% / 125% / 150% / 200%）
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameEdgeMagnetDip, 1.0f), 10);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameEdgeMagnetDip, 1.25f), 13);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameEdgeMagnetDip, 1.5f), 15);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameEdgeMagnetDip, 2.0f), 20);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameOuterSlopDip, 1.0f), 4);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameOuterSlopDip, 1.25f), 5);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameOuterSlopDip, 1.5f), 6);
    EXPECT_EQ(scaleWindowFrameBandPx(kWindowFrameOuterSlopDip, 2.0f), 8);
    EXPECT_EQ(scaleWindowFrameBandPx(0.0f, 1.5f), 0);

    // 3. 150% DPI 下四条外边严格对称性校验（10 DIP = 15px，4 DIP = 6px）
    const RECT frame{150, 120, 1950, 1320}; // 1800x1200 px (1200x800 DIP @ 150% DPI)
    const float dpi150 = 1.5f;

    // 左边缘带：x in [150, 165] 命中，x = 166 脱离，x = 149 属于窗外
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{150, 600}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{165, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{166, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{149, 600}, dpi150));

    // 右边缘带：半开区间最右有效像素 1949，x in [1934, 1949] 命中，x = 1933 脱离，x = 1950 属于窗外
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{1949, 600}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{1934, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{1933, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{1950, 600}, dpi150));

    // 顶边缘带：y in [120, 135] 命中，y = 136 脱离
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{900, 120}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{900, 135}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{900, 136}, dpi150));

    // 底边缘带：半开区间最底有效像素 1319，y in [1304, 1319] 命中，y = 1303 脱离，y = 1320 属于窗外
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{900, 1319}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameEdgeBand(frame, POINT{900, 1304}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{900, 1303}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(frame, POINT{900, 1320}, dpi150));

    // 4. 机制 B：外扩 4 DIP (6px @ 150% DPI) 阴影宽容吸附带四边及顶角校验
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{500, 500}), 0);
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{500, 500}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{150, 600}, dpi150));

    // 左侧外扩 1..6px 命中，7px 离开
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{149, 600}), 1);
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{144, 600}), 6);
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{143, 600}), 7);
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{149, 600}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{144, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{143, 600}, dpi150));

    // 右侧外扩 1..6px（1950..1955）命中，1956 离开
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{1950, 600}), 1);
    EXPECT_EQ(distanceOutsideHierarchyRectPx(frame, POINT{1955, 600}), 6);
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{1950, 600}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{1955, 600}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{1956, 600}, dpi150));

    // 顶侧/底侧与左上角外扩校验
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{900, 114}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{900, 113}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{900, 1325}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{900, 1326}, dpi150));
    EXPECT_TRUE(isPointInWindowFrameOuterSlop(frame, POINT{144, 114}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(frame, POINT{143, 114}, dpi150));

    // 空矩形安全防崩
    const RECT emptyRc{100, 100, 100, 100};
    EXPECT_EQ(distanceOutsideHierarchyRectPx(emptyRc, POINT{100, 100}), (std::numeric_limits<int>::max)());
    EXPECT_FALSE(isPointInWindowFrameEdgeBand(emptyRc, POINT{100, 100}, dpi150));
    EXPECT_FALSE(isPointInWindowFrameOuterSlop(emptyRc, POINT{100, 100}, dpi150));

    // 5. 机制 B 窗口资格过滤：排除桌面与任务栏，允许资源管理器等普通应用顶层窗
    EXPECT_TRUE(isEligibleForWindowFrameOuterSlop(false, L"CabinetWClass"));
    EXPECT_TRUE(isEligibleForWindowFrameOuterSlop(false, L"Chrome_WidgetWin_1"));
    EXPECT_FALSE(isEligibleForWindowFrameOuterSlop(true, L"Shell_TrayWnd"));
    EXPECT_FALSE(isEligibleForWindowFrameOuterSlop(false, L"Shell_TrayWnd"));
    EXPECT_FALSE(isEligibleForWindowFrameOuterSlop(false, L"Shell_SecondaryTrayWnd"));
    EXPECT_FALSE(isEligibleForWindowFrameOuterSlop(false, L"Progman"));
    EXPECT_FALSE(isEligibleForWindowFrameOuterSlop(false, L"WorkerW"));
}

TEST(CaptureWindowFrameSnap488Test, Win11Explorer150DpiCabinetWClassFullTopologyAndFineModeIsolation) {
    using namespace tools3000::capture;

    // 1:1 模拟 Win11 Build 26300 (2560x1440 @ 150% DPI) 文件资源管理器 CabinetWClass 拓扑：
    // 子面板/标签栏/导航树/文件列表/状态栏与 XAML 桥接根容器铺满整个窗口，无传统厚边框。
    const float dpi150 = 1.5f;
    const RECT frameRc{150, 120, 1950, 1320};        // 1800x1200 px (1200x800 DIP)
    const RECT uiaRootWinRc{150, 120, 1950, 1320};   // UIA Window 根元素（与 WindowFrame 重合）
    const RECT xamlBridgeRc{151, 121, 1949, 1319};   // XAML Islands 铺满根 Pane（偏差 1px）
    const RECT shellTabRc{151, 181, 1949, 1319};     // ShellTabWindowClass 主容器
    const RECT fileListRc{480, 240, 1949, 1278};     // 右侧文件列表 (紧贴窗口右缘 1px)
    const RECT fileRowRc{490, 540, 1945, 596};       // 单条文件列表项 (紧贴右缘 5px，宽 1455 高 56)
    const RECT navTreeRc{151, 240, 480, 1278};       // 左侧导航树 (紧贴左缘 1px)
    const RECT tabBarRc{151, 121, 1949, 181};        // 顶部标签栏 (紧贴顶缘 1px)
    const RECT statusBarRc{151, 1265, 1949, 1319};   // 底部状态/预览信息栏 (54px = 36 DIP >= 32 DIP，紧贴底缘 1px)
    const RECT displayRc{0, 0, 2560, 1440};

    // 场景 A：光标位于右侧文件列表区域 -> 构造原始未归一化候选栈（含铺满整窗的 UIA Window/Pane 容器）
    std::vector<DetectedElementCandidate> rightRaw;
    rightRaw.push_back({fileRowRc, L"列表: report.pdf", 4.0f, DetectedCandidateKind::UiaElement, 74, false, uia_control_type::kListItem});
    rightRaw.push_back({fileListRc, L"列表: 项目视图", 6.0f, DetectedCandidateKind::UiaElement, 68, true, uia_control_type::kList});
    rightRaw.push_back({shellTabRc, L"控件: ShellTabWindowClass", 5.0f, DetectedCandidateKind::Win32Child, 50, true, 0});
    rightRaw.push_back({xamlBridgeRc, L"控件: XamlRoot", 6.0f, DetectedCandidateKind::UiaElement, 60, true, uia_control_type::kPane});
    rightRaw.push_back({uiaRootWinRc, L"窗口: 文件资源管理器", 8.0f, DetectedCandidateKind::UiaElement, 63, true, uia_control_type::kWindow});
    rightRaw.push_back({frameRc, L"窗口: 文件资源管理器 (1800x1200)", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0});
    rightRaw.push_back({displayRc, L"屏幕 (2560x1440)", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0});

    const auto rightStack = normalizeElementHierarchyWithPolicy(std::move(rightRaw), 2560, 1440, 10);

    // 核心断言 1：铺满整窗的 UIA Window / XAML Pane 绝不得合并吞噬真正的 WindowFrame 锚点与 Win11 圆角！
    const int frameIdx = findWindowFrameCandidateIndex(rightStack);
    ASSERT_GT(frameIdx, 0) << "WindowFrame must survive normalization above internal Explorer panels";
    EXPECT_EQ(rightStack[static_cast<std::size_t>(frameIdx)].kind, DetectedCandidateKind::WindowFrame);
    EXPECT_EQ(rightStack[static_cast<std::size_t>(frameIdx)].rect.left, frameRc.left);
    EXPECT_EQ(rightStack[static_cast<std::size_t>(frameIdx)].rect.right, frameRc.right);
    EXPECT_FLOAT_EQ(rightStack[static_cast<std::size_t>(frameIdx)].cornerRadius, 8.0f);

    // 核心断言 2：光标紧贴资源管理器右边缘内侧 10px（<= 10 DIP = 15px @ 150% DPI），虽落在文件列表行内，
    // Standard 模式默认直接吸附 WindowFrame（整窗最外框），同时保留 0..frameIdx-1 供滚轮向下/Shift+Tab 下钻！
    const POINT rightEdgePt{1940, 565}; // distRight = 1949 - 1940 = 9px <= 15px
    EXPECT_TRUE(shouldPreferWindowFrameByDefault(rightStack, ElementDetectGranularity::Standard, rightEdgePt, dpi150));
    EXPECT_EQ(resolveDefaultHierarchyIndex(rightStack, ElementDetectGranularity::Standard, dpi150, rightEdgePt), frameIdx);
    const auto edgeTarget = resolveHierarchySelectionTarget(
        rightStack, ElementDetectGranularity::Standard, dpi150, rightEdgePt);
    EXPECT_EQ(edgeTarget.index, frameIdx);
    EXPECT_TRUE(edgeTarget.preferWindowFrame);
    EXPECT_FALSE(edgeTarget.hitViaOuterSlop);

    // 窗外 4px 阴影宽容带同样通过 resolveHierarchySelectionTarget 标记 hitViaOuterSlop + preferWindowFrame
    const auto slopTarget = resolveHierarchySelectionTarget(
        rightStack, ElementDetectGranularity::Standard, dpi150, POINT{1953, 565});
    EXPECT_EQ(slopTarget.index, frameIdx);
    EXPECT_TRUE(slopTarget.preferWindowFrame);
    EXPECT_TRUE(slopTarget.hitViaOuterSlop);

    // 滚轮向下 (-1) 可平滑下钻到内部面板与列表项，滚轮向上 (+1) 可扩至显示器全屏
    EXPECT_LT(frameIdx - 1, frameIdx);
    EXPECT_EQ(rightStack[0].uiaControlType, uia_control_type::kListItem);
    EXPECT_EQ(rightStack.back().kind, DetectedCandidateKind::MonitorDisplay);

    // 核心断言 3：Fine 精细模式绝对不受边缘磁性带影响，恒停在最细叶控件 index 0
    EXPECT_FALSE(shouldPreferWindowFrameByDefault(rightStack, ElementDetectGranularity::Fine, rightEdgePt, dpi150));
    EXPECT_EQ(resolveDefaultHierarchyIndex(rightStack, ElementDetectGranularity::Fine, dpi150, rightEdgePt), 0);

    // 核心断言 4：光标移入窗口内部远离外缘（距右边 16px > 15px），Standard 模式自然选中文件行 ListItem 而非整窗
    const POINT rightInteriorPt{1933, 565}; // distRight = 1949 - 1933 = 16px > 15px
    EXPECT_FALSE(shouldPreferWindowFrameByDefault(rightStack, ElementDetectGranularity::Standard, rightInteriorPt, dpi150));
    EXPECT_EQ(resolveDefaultHierarchyIndex(rightStack, ElementDetectGranularity::Standard, dpi150, rightInteriorPt), 0);

    // 核心断言 5：分别验证左侧导航树边缘、顶部标签栏边缘、底部状态栏边缘均在 Standard 模式秒吸整窗 WindowFrame
    auto makeEdgeStack = [&](const RECT& panelRc, long ctrlType) {
        std::vector<DetectedElementCandidate> raw;
        raw.push_back({panelRc, L"Panel", 5.0f, DetectedCandidateKind::UiaElement, 66, true, ctrlType});
        raw.push_back({shellTabRc, L"ShellTab", 5.0f, DetectedCandidateKind::Win32Child, 50, true, 0});
        raw.push_back({frameRc, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0});
        raw.push_back({displayRc, L"Display", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0});
        return normalizeElementHierarchyWithPolicy(std::move(raw), 2560, 1440, 10);
    };

    const auto leftStack = makeEdgeStack(navTreeRc, uia_control_type::kTree);
    const int leftFrameIdx = findWindowFrameCandidateIndex(leftStack);
    ASSERT_GT(leftFrameIdx, 0);
    EXPECT_EQ(resolveDefaultHierarchyIndex(leftStack, ElementDetectGranularity::Standard, dpi150, POINT{158, 600}), leftFrameIdx);
    EXPECT_EQ(resolveDefaultHierarchyIndex(leftStack, ElementDetectGranularity::Standard, dpi150, POINT{260, 600}), 0);

    const auto topStack = makeEdgeStack(tabBarRc, uia_control_type::kTab);
    const int topFrameIdx = findWindowFrameCandidateIndex(topStack);
    ASSERT_GT(topFrameIdx, 0);
    EXPECT_EQ(resolveDefaultHierarchyIndex(topStack, ElementDetectGranularity::Standard, dpi150, POINT{800, 128}), topFrameIdx);
    EXPECT_EQ(resolveDefaultHierarchyIndex(topStack, ElementDetectGranularity::Standard, dpi150, POINT{800, 156}), 0);

    const auto bottomStack = makeEdgeStack(statusBarRc, uia_control_type::kStatusBar);
    const int bottomFrameIdx = findWindowFrameCandidateIndex(bottomStack);
    ASSERT_GT(bottomFrameIdx, 0);
    EXPECT_EQ(resolveDefaultHierarchyIndex(bottomStack, ElementDetectGranularity::Standard, dpi150, POINT{800, 1312}), bottomFrameIdx);
    EXPECT_EQ(resolveDefaultHierarchyIndex(bottomStack, ElementDetectGranularity::Standard, dpi150, POINT{800, 1280}), 0);
}

TEST(CaptureWindowFrameSnap488Test, NonClientTitleBarGapAndThinBorderClientMergePreserveWindowFrame) {
    using namespace tools3000::capture;

    const float dpi150 = 1.5f;
    const RECT frameRc{100, 100, 1300, 900};
    const RECT classicClientRc{108, 152, 1292, 892}; // 顶部 52px 原生标题栏差

    // 1. 栈中同时存在标题栏工具条、WindowClient 与 WindowFrame：光标落在标题栏中部（距顶 28px > 15px，
    //    处于 WindowFrame 与 WindowClient 之间的非客户区间隙）-> Standard 模式优先选中 WindowFrame
    std::vector<DetectedElementCandidate> classicStack;
    classicStack.push_back({RECT{108, 104, 1292, 150}, L"TitleBar", 0.0f, DetectedCandidateKind::UiaElement, 66, true, uia_control_type::kTitleBar});
    classicStack.push_back({classicClientRc, L"Client", 0.0f, DetectedCandidateKind::WindowClient, 30, true, 0});
    classicStack.push_back({frameRc, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0});
    classicStack.push_back({RECT{0, 0, 1920, 1080}, L"Display", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0});

    const POINT titleBarMid{600, 128}; // distTop = 28px > 15px, 但不在 classicClientRc 内
    EXPECT_TRUE(isPointInWindowNonClientGap(frameRc, classicClientRc, titleBarMid));
    EXPECT_TRUE(shouldPreferWindowFrameByDefault(classicStack, ElementDetectGranularity::Standard, titleBarMid, dpi150));
    EXPECT_EQ(resolveDefaultHierarchyIndex(classicStack, ElementDetectGranularity::Standard, dpi150, titleBarMid), 2);
    EXPECT_EQ(resolveDefaultHierarchyIndex(classicStack, ElementDetectGranularity::Fine, dpi150, titleBarMid), 0);

    // 2. 当 querySync 未把 WindowClient 放进栈（因为光标在非客户区）、仅剩 kTitleBar + WindowFrame 时，
    //    Standard 模式同样优先升级到 WindowFrame，而 Fine 模式仍停在 TitleBar
    std::vector<DetectedElementCandidate> titleOnlyStack;
    titleOnlyStack.push_back({RECT{104, 104, 1296, 150}, L"TitleBar", 0.0f, DetectedCandidateKind::UiaElement, 66, true, uia_control_type::kTitleBar});
    titleOnlyStack.push_back({frameRc, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0});
    titleOnlyStack.push_back({RECT{0, 0, 1920, 1080}, L"Display", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0});
    EXPECT_TRUE(shouldPreferWindowFrameByDefault(titleOnlyStack, ElementDetectGranularity::Standard, titleBarMid, dpi150));
    EXPECT_EQ(resolveDefaultHierarchyIndex(titleOnlyStack, ElementDetectGranularity::Standard, dpi150, titleBarMid), 1);
    EXPECT_EQ(resolveDefaultHierarchyIndex(titleOnlyStack, ElementDetectGranularity::Fine, dpi150, titleBarMid), 0);

    // 3. 极薄边框无标题栏差 WindowClient（IoU >= 0.94 且 maxEdgeDelta = 8 < 20）与 WindowFrame 合并时，
    //    必须保留 WindowFrame（保住整窗外框与 Win11 圆角），绝不被 WindowClient 覆盖
    std::vector<DetectedElementCandidate> thinBorderRaw;
    thinBorderRaw.push_back({RECT{108, 108, 1292, 892}, L"ThinClient", 0.0f, DetectedCandidateKind::WindowClient, 30, true, 0});
    thinBorderRaw.push_back({frameRc, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0});
    thinBorderRaw.push_back({RECT{0, 0, 1920, 1080}, L"Display", 0.0f, DetectedCandidateKind::MonitorDisplay, 10, true, 0});
    const auto thinNormalized = normalizeElementHierarchyWithPolicy(std::move(thinBorderRaw), 1920, 1080, 10);
    ASSERT_EQ(thinNormalized.size(), 2u);
    EXPECT_EQ(thinNormalized[0].kind, DetectedCandidateKind::WindowFrame);
    EXPECT_FLOAT_EQ(thinNormalized[0].cornerRadius, 8.0f);
    EXPECT_EQ(thinNormalized[1].kind, DetectedCandidateKind::MonitorDisplay);
}

TEST(CaptureWindowFrameSnap488Test, MotionStabilizersAllowZeroLatencyWindowFrameSnapWithoutBreakingCardGuard) {
    using namespace tools3000::capture;

    const float dpi150 = 1.5f;
    const std::uintptr_t explorerKey = 0x4880u;
    const RECT frameRc{150, 120, 1950, 1320};
    const RECT shellTabRc{151, 181, 1949, 1319}; // 与 WindowFrame IoU ≈ 0.947 (> 0.85!)
    const RECT fileListRc{480, 240, 1949, 1278};

    // 1. 像素空间死区 (4 DIP = 6px @ 150% DPI)：
    //    - 远离外缘的内部微移 3px 仍命中死区；
    //    - 从距右缘 17px（边缘带外）微移仅 3px 到距右缘 14px（进入 15px 边缘带）必须立刻解除死区！
    EXPECT_TRUE(isWithinDetectionSpatialDeadzone(
        POINT{1003, 600}, POINT{1000, 600}, POINT{1003, 600}, fileListRc, true, dpi150, &frameRc));
    EXPECT_FALSE(isWithinDetectionSpatialDeadzone(
        POINT{1935, 600}, POINT{1932, 600}, POINT{1935, 600}, fileListRc, true, dpi150, &frameRc));
    // 反向从边缘带内（1935）微移 3px 离开边缘带（1932）同样立刻解除死区
    EXPECT_FALSE(isWithinDetectionSpatialDeadzone(
        POINT{1932, 600}, POINT{1935, 600}, POINT{1932, 600}, frameRc, true, dpi150, &frameRc));

    // 2. 扩张滞后决策 (decideRefinedCandidateCommit)：
    //    普通缝隙从内部列表大幅扩张至 WindowFrame 走 DeferExpansionDwell；
    //    命中窗口外缘磁性带 (bypassExpansionDwell = true) 必须 0ms ApplyImmediately！
    std::vector<DetectedElementCandidate> edgeStack{
        {fileListRc, L"FileList", 5.0f, DetectedCandidateKind::UiaElement, 66, true, uia_control_type::kList},
        {frameRc, L"Window", 8.0f, DetectedCandidateKind::WindowFrame, 20, true, 0},
    };
    const RECT smallItemRc{1800, 500, 1940, 550};
    EXPECT_EQ(decideRefinedCandidateCommit(true, smallItemRc, edgeStack, 1, /*bypassExpansionDwell=*/false),
              RefinedCandidateDecision::DeferExpansionDwell);
    EXPECT_EQ(decideRefinedCandidateCommit(true, smallItemRc, edgeStack, 1, /*bypassExpansionDwell=*/true),
              RefinedCandidateDecision::ApplyImmediately);

    // 3. 多层级边界迟滞抗抖状态机 (DetectionOscillationFilter)：
    //    - 即使当前选中的 ShellTabWindow 与 WindowFrame 的 IoU > 0.94 且在 150ms 内，
    //      贴近窗口边缘带 (isWindowFrameEdgeSnap = true) 必须 0ms Accept，彻底解决规则 B/C 吞掉整窗框！
    DetectionOscillationFilter filter{};
    filter.recordCommit(explorerKey, fileListRc, POINT{1800, 600}, 1000.0, false, false);
    filter.recordCommit(explorerKey, shellTabRc, POINT{1920, 600}, 1080.0, false, false);

    {
        // 30ms 后滑到右边缘 10px 处切至 WindowFrame（与 shellTabRc 的 IoU ≈ 0.947 > 0.85 且 < 150ms）
        OscillationFilterInput snapEdge{};
        snapEdge.topHwndKey = explorerKey;
        snapEdge.candidateRect = frameRc;
        snapEdge.cursorClientPt = POINT{1940, 600};
        snapEdge.cursorScreenPt = POINT{1940, 600};
        snapEdge.dpiScale = dpi150;
        snapEdge.nowMs = 1110.0;
        snapEdge.isWindowFrameEdgeSnap = true;
        EXPECT_EQ(filter.evaluate(snapEdge), OscillationFilterDecision::Accept);
        filter.recordCommit(explorerKey, frameRc, POINT{1940, 600}, 1110.0, false, true);
    }

    {
        // 反向退出：40ms 后鼠标移回窗口内部（脱离边缘带），从 WindowFrame 退回高重合 ShellTabWindow
        // 必须 0ms Accept 释放磁吸，绝不被 IoU > 0.85 规则 B 永久锁死在整窗框！
        OscillationFilterInput leaveEdge{};
        leaveEdge.topHwndKey = explorerKey;
        leaveEdge.candidateRect = shellTabRc;
        leaveEdge.cursorClientPt = POINT{1900, 600};
        leaveEdge.cursorScreenPt = POINT{1900, 600};
        leaveEdge.dpiScale = dpi150;
        leaveEdge.nowMs = 1150.0;
        leaveEdge.isWindowFrameEdgeSnap = false;
        EXPECT_EQ(filter.evaluate(leaveEdge), OscillationFilterDecision::Accept);
        filter.recordCommit(explorerKey, shellTabRc, POINT{1900, 600}, 1150.0, false, false);
    }

    {
        // 回归守护 (#476)：回到普通内部态后，视频卡片内近重合悬浮遮罩（IoU > 0.85，非边缘磁吸）
        // 仍必须被规则 B 拦截 HoldCurrent，绝不削弱已有防闪烁保护！
        const std::uintptr_t browserKey = 0x9001u;
        const RECT coverRc{200, 200, 480, 360};
        const RECT overlayMaskRc{202, 202, 478, 358};
        filter.recordCommit(browserKey, coverRc, POINT{300, 260}, 2000.0, false, false);
        OscillationFilterInput maskJitter{};
        maskJitter.topHwndKey = browserKey;
        maskJitter.candidateRect = overlayMaskRc;
        maskJitter.cursorClientPt = POINT{302, 262};
        maskJitter.cursorScreenPt = POINT{302, 262};
        maskJitter.dpiScale = 1.0f;
        maskJitter.nowMs = 2300.0;
        maskJitter.isWindowFrameEdgeSnap = false;
        EXPECT_EQ(filter.evaluate(maskJitter), OscillationFilterDecision::HoldCurrent);
    }
}

TEST(CaptureWindowFrameSnap488Test, QuerySyncOuterSlopLiveWindowFallbackWhenUncovered) {
    using namespace tools3000::capture;

    const int vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
    const int vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
    const int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN);
    const int vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
    ASSERT_GT(vw, 0);
    ASSERT_GT(vh, 0);

    // 注册一次性轻量化测试顶层窗口类
    const wchar_t* kClsName = L"Tools3000_Test488OuterSlopWnd";
    WNDCLASSEXW wc{sizeof(wc)};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = kClsName;
    const ATOM atom = RegisterClassExW(&wc);
    struct ClassGuard {
        const wchar_t* name;
        HINSTANCE inst;
        bool registered;
        ~ClassGuard() {
            if (registered) UnregisterClassW(name, inst);
        }
    } clsGuard{kClsName, wc.hInstance, atom != 0};

    const int winX = vx + 160;
    const int winY = vy + 140;
    const int winW = 360;
    const int winH = 260;

    // 先在目标外侧点检查桌面底图是否恰好空旷（避免开发机存在全屏最大化背景窗时产生环境耦合假阴性）
    const POINT probeOutsideLeft{winX - 2, winY + winH / 2};
    WindowElementDetector preCheckDetector;
    preCheckDetector.beginSession(nullptr, vx, vy, vw, vh, nullptr);
    HWND preHitHwnd = nullptr;
    (void)preCheckDetector.querySync(probeOutsideLeft, &preHitHwnd);
    preCheckDetector.endSession();

    HWND testHwnd = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kClsName,
        L"Test488Window",
        WS_POPUP | WS_VISIBLE,
        winX, winY, winW, winH,
        nullptr, nullptr, wc.hInstance, nullptr);
    ASSERT_NE(testHwnd, nullptr);
    struct WindowGuard {
        HWND hwnd;
        ~WindowGuard() {
            if (hwnd && IsWindow(hwnd)) DestroyWindow(hwnd);
        }
    } winGuard{testHwnd};
    ShowWindow(testHwnd, SW_SHOWNOACTIVATE);
    UpdateWindow(testHwnd);

    WindowElementDetector detector;
    detector.beginSession(nullptr, vx, vy, vw, vh, nullptr);

    // 1. 精确命中窗口内侧边缘带：必须命中 testHwnd 并产出 WindowFrame
    HWND insideHitHwnd = nullptr;
    const POINT probeInsideEdge{winX + 3, winY + winH / 2};
    const auto insideCands = detector.querySync(probeInsideEdge, &insideHitHwnd);
    EXPECT_EQ(insideHitHwnd, testHwnd);
    const int insideFrameIdx = findWindowFrameCandidateIndex(insideCands);
    ASSERT_GE(insideFrameIdx, 0);
    const POINT localInside{probeInsideEdge.x - vx, probeInsideEdge.y - vy};
    EXPECT_EQ(resolveDefaultHierarchyIndex(insideCands, ElementDetectGranularity::Standard, 1.5f, localInside),
              insideFrameIdx);

    // 2. 若左侧 2px 外扩点未被其他底层桌面窗占据，严格验证机制 B 4 DIP 阴影宽容吸附命中 testHwnd！
    if (preHitHwnd == nullptr) {
        HWND slopHitHwnd = nullptr;
        const auto slopCands = detector.querySync(probeOutsideLeft, &slopHitHwnd);
        EXPECT_EQ(slopHitHwnd, testHwnd);
        ASSERT_FALSE(slopCands.empty());
        EXPECT_EQ(slopCands.front().kind, DetectedCandidateKind::WindowFrame);

        // 偏出远超 4 DIP（即使在 500% DPI 上 4 DIP = 20px，40px 必越界）应脱离宽容带不再命中 testHwnd
        HWND farHitHwnd = nullptr;
        const POINT probeFarOutside{winX - 40, winY + winH / 2};
        (void)detector.querySync(probeFarOutside, &farHitHwnd);
        EXPECT_NE(farHitHwnd, testHwnd);
    }

    detector.endSession();
}
