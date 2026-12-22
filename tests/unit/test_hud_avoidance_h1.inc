// ─────────────────────────────────────────────────────────────────────────────
// test_hud_avoidance_h1.inc — 截图快捷键 HUD 智能分级避让与零残影兜底淡出（方案 H1）回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ShortcutHintAvoidanceH1Test, HardStylePopoverForcesEscapeOverLargeSoftSelection) {
    using namespace tools3000::capture;

    const RECT workArea{0, 0, 1920, 1040};
    const int hudW = 420;
    const int hudH = 44;
    const float scale = 1.0f;

    // 模拟真实痛点场景（严格构造成「旧等权算法必原地压死弹窗、方案 H1 必强制逃逸」的防回退铁证）：
    // 1. 大选区本体（Soft）覆盖中上部大片区域 {0, 0, 1920, 950}（不覆盖左下角 y=980..1024，且未覆盖全部 4 角，
    //    故不会被 isGlobalCoverageObstacle 豁免，而是进入 softLocalObstacles）；
    // 2. 样式微面板 stylePopover（Hard）向下弹出至左下角右端 {360, 760, 560, 1024}，
    //    与左下角默认 HUD 仅重叠 ~86x44 px（面积远小于大选区整卡面积 420x44 px）；
    // 3. 底部居中与右下角同样存在 Hard 工具栏/控件占据；
    // 旧算法会把选区和弹窗面积等权相加，认为左上/右上/两侧的重叠面积 (18480) > 左下角 (3784) 而原地躺平压死弹窗；
    // 方案 H1 必须按 (hardCol, softCol, ...) 字典序让 Hard 冲突绝对压倒 Soft 冲突，果断逃离左下角实现零 Hard 碰撞！
    const RECT largeSoftSelection{0, 0, 1920, 950};
    const RECT hardStylePopover{360, 760, 560, 1024};
    const RECT hardBottomCenterToolbar{680, 950, 1280, 1030};
    const RECT hardBottomRightPanel{1420, 950, 1910, 1030};

    const std::vector<ShortcutAvoidObstacle> obstacles = {
        {largeSoftSelection, ShortcutAvoidPriority::Soft},
        {hardStylePopover, ShortcutAvoidPriority::Hard},
        {hardBottomCenterToolbar, ShortcutAvoidPriority::Hard},
        {hardBottomRightPanel, ShortcutAvoidPriority::Hard},
    };

    const POINT chosen = ShortcutHintOverlay::computeOptimalPosition(
        hudW, hudH, workArea, scale, obstacles);
    const RECT chosenRect{chosen.x, chosen.y, chosen.x + hudW, chosen.y + hudH};

    // 1. 必须彻底逃离左下角样式微面板与全部底部 Hard 交互控件，零 Hard 碰撞
    RECT interPopover{};
    RECT interCenterBar{};
    RECT interRightPanel{};
    EXPECT_FALSE(IntersectRect(&interPopover, &chosenRect, &hardStylePopover));
    EXPECT_FALSE(IntersectRect(&interCenterBar, &chosenRect, &hardBottomCenterToolbar));
    EXPECT_FALSE(IntersectRect(&interRightPanel, &chosenRect, &hardBottomRightPanel));

    // 2. 必须停靠在合法工作区边界内
    EXPECT_GE(chosenRect.left, workArea.left);
    EXPECT_GE(chosenRect.top, workArea.top);
    EXPECT_LE(chosenRect.right, workArea.right);
    EXPECT_LE(chosenRect.bottom, workArea.bottom);

    // 3. 即使 Hard 障碍物尺寸覆盖全部 4 个角，也绝不允许被 isGlobalCoverageObstacle 豁免为全局背景：
    //    如果只有左下角额外有另一个 Hard 控件、其余部分仅有一块巨大 Hard 面板覆盖顶部但留出底部空隙，
    //    Hard 冲突必须按实际面积严格最小化，且残余 Hard 重叠必由透明度归零兜底。
    const RECT hugeHardOverlay{0, 0, 1920, 1040};
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  chosenRect, workArea, {ShortcutAvoidObstacle{hugeHardOverlay, ShortcutAvoidPriority::Hard}},
                  POINT{900, 500}, true, scale),
              ShortcutHintOverlay::kHiddenLayeredAlpha);
}

TEST(ShortcutHintAvoidanceH1Test, ZeroGhostFogFadeOutOnUnavoidableHardOverlapAndRecovery) {
    using namespace tools3000::capture;

    // 极端窄屏：工作区 640x480，HUD 宽 420x44，全部 8 个锚点与动态位都被 Hard 弹窗/工具栏覆盖
    const RECT tinyWorkArea{0, 0, 640, 480};
    const int hudW = 420;
    const int hudH = 44;
    const float scale = 1.0f;

    const RECT hardTopBand{0, 0, 640, 250};
    const RECT hardBottomBand{0, 230, 640, 480};
    const std::vector<ShortcutAvoidObstacle> fullHardBlock = {
        {hardTopBand, ShortcutAvoidPriority::Hard},
        {hardBottomBand, ShortcutAvoidPriority::Hard},
    };

    const POINT pos = ShortcutHintOverlay::computeOptimalPosition(
        hudW, hudH, tinyWorkArea, scale, fullHardBlock);
    const RECT hudBounds{pos.x, pos.y, pos.x + hudW, pos.y + hudH};

    // 1. 与 Hard 障碍物发生不可避免的残余相交时，必须彻底透明淡出 (alpha == 0)，绝不留 alpha=30 脏灰雾
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, tinyWorkArea, fullHardBlock, POINT{300, 300}, true, scale),
              ShortcutHintOverlay::kHiddenLayeredAlpha);

    // 2. 即使光标同时位于 HUD 24px 近场缓冲带内（用户正点击弹窗底部滑块），Hard 碰撞仍必须优先返回 0 而非 30
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, tinyWorkArea, fullHardBlock,
                  POINT{hudBounds.left + 10, hudBounds.top + 10}, true, scale),
              ShortcutHintOverlay::kHiddenLayeredAlpha);

    // 3. Hard 障碍物移走后，立即恢复 255 满清晰
    const std::vector<ShortcutAvoidObstacle> clearedObstacles = {};
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, tinyWorkArea, clearedObstacles, POINT{300, 10}, true, scale),
              ShortcutHintOverlay::kOpaqueLayeredAlpha);

    // 4. 实机窗口闭环验证：遇到不可避让 Hard 障碍物时平滑淡出到 0，移除后平滑恢复到 255
    auto& hint = ShortcutHintOverlay::instance();
    struct CleanupGuard {
        ~CleanupGuard() {
            ShortcutHintOverlay::instance().setOwnerActiveChecker(nullptr);
            ShortcutHintOverlay::instance().hide();
        }
    } guard;

    hint.hide();
    hint.setOwnerActiveChecker([](ShortcutHintContext) { return true; });
    POINT anchor{200, 200};
    HMONITOR mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{sizeof(mi)};
    ASSERT_TRUE(GetMonitorInfoW(mon, &mi));

    hint.show(ShortcutHintContext::CaptureSelected, anchor, {});
    ASSERT_TRUE(hint.isVisible());
    EXPECT_EQ(hint.targetLayeredAlpha(), ShortcutHintOverlay::kOpaqueLayeredAlpha);

    const std::vector<ShortcutAvoidObstacle> coverAllHard = {
        {mi.rcWork, ShortcutAvoidPriority::Hard}
    };
    hint.updateAvoidance(coverAllHard);
    EXPECT_EQ(hint.targetLayeredAlpha(), ShortcutHintOverlay::kHiddenLayeredAlpha);
    for (int step = 0; step < 80 && hint.isAnimating(); ++step) {
        hint.stepAnimationForTest(0.016f);
    }
    EXPECT_FALSE(hint.isAnimating());
    EXPECT_EQ(hint.currentLayeredAlpha(), ShortcutHintOverlay::kHiddenLayeredAlpha);

    // 障碍物消失后平滑淡回 255 满清晰
    hint.updateAvoidance(std::vector<ShortcutAvoidObstacle>{});
    EXPECT_EQ(hint.targetLayeredAlpha(), ShortcutHintOverlay::kOpaqueLayeredAlpha);
    for (int step = 0; step < 80 && hint.isAnimating(); ++step) {
        hint.stepAnimationForTest(0.016f);
    }
    EXPECT_FALSE(hint.isAnimating());
    EXPECT_EQ(hint.currentLayeredAlpha(), ShortcutHintOverlay::kOpaqueLayeredAlpha);
}

TEST(ShortcutHintAvoidanceH1Test, CursorProximityGhostAndFullScreenSoftExemption) {
    using namespace tools3000::capture;

    const RECT workArea{0, 0, 1920, 1040};
    const RECT hudBounds{24, 960, 480, 1012};
    const float scale = 1.0f;

    // 1. 全屏 Soft 选区且无 Hard 碰撞、光标远离 -> 保持 255 满清晰
    const std::vector<ShortcutAvoidObstacle> fullSoft = {
        {workArea, ShortcutAvoidPriority::Soft}
    };
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, workArea, fullSoft, POINT{960, 300}, true, scale),
              ShortcutHintOverlay::kOpaqueLayeredAlpha);

    // 2. 无 Hard 碰撞且鼠标进入 24px 近场缓冲带 -> 保留 kGhostLayeredAlpha (30) 轻透视感
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, workArea, fullSoft, POINT{200, 940}, true, scale),
              ShortcutHintOverlay::kGhostLayeredAlpha);

    // 3. 鼠标移出 24px 近场缓冲带（960 - 25 = 935）且无 Hard 碰撞 -> 恢复 255 满清晰
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, workArea, fullSoft, POINT{200, 935}, true, scale),
              ShortcutHintOverlay::kOpaqueLayeredAlpha);

    // 4. 局部（非全屏）Soft 选区残余相交且无 Hard 碰撞 -> 保持 kGhostLayeredAlpha (30) 轻透视
    const std::vector<ShortcutAvoidObstacle> localSoft = {
        {RECT{100, 950, 340, 1020}, ShortcutAvoidPriority::Soft}
    };
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(
                  hudBounds, workArea, localSoft, POINT{960, 300}, true, scale),
              ShortcutHintOverlay::kGhostLayeredAlpha);
}

TEST(ShortcutHintAvoidanceH1Test, LegacyRectVectorOverloadsRemainBackwardCompatible) {
    using namespace tools3000::capture;

    const RECT workArea{0, 0, 1920, 1040};
    const int cardW = 240;
    const int cardH = 260;
    const int margin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * 1.0f);

    // 1. 空初始化列表 `{}` 零二义性调用
    const POINT defaultPos = ShortcutHintOverlay::computeOptimalPosition(cardW, cardH, workArea, 1.0f, {});
    EXPECT_EQ(defaultPos.x, workArea.left + margin);
    EXPECT_EQ(defaultPos.y, workArea.bottom - cardH - margin);

    // 2. 最大化窗口矩形在旧版 std::vector<RECT> 接口中继续享受全局覆盖豁免，稳守左下角
    const RECT maximizedWindow{0, 32, 1920, 1040};
    const POINT posMax = ShortcutHintOverlay::computeOptimalPosition(cardW, cardH, workArea, 1.0f, {maximizedWindow});
    EXPECT_EQ(posMax.x, workArea.left + margin);
    EXPECT_EQ(posMax.y, workArea.bottom - cardH - margin);

    // 3. 左下角局部障碍物正常触发避让
    const RECT bottomLeftBlock{0, 740, 360, 1040};
    const POINT avoidedPos = ShortcutHintOverlay::computeOptimalPosition(
        cardW, cardH, workArea, 1.0f, {bottomLeftBlock});
    const RECT avoidedRect{avoidedPos.x, avoidedPos.y, avoidedPos.x + cardW, avoidedPos.y + cardH};
    RECT inter{};
    EXPECT_FALSE(IntersectRect(&inter, &avoidedRect, &bottomLeftBlock));

    // 4. 旧版 computeTargetAlpha 重载保持既有契约（全屏 255 / 局部重叠 30 / 光标近场 30 / 空列表 255）
    const RECT hudRc{24, 960, 480, 1012};
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(hudRc, workArea, {}, POINT{900, 200}, true, 1.0f),
              ShortcutHintOverlay::kOpaqueLayeredAlpha);
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(hudRc, workArea, {workArea}, POINT{900, 200}, true, 1.0f),
              ShortcutHintOverlay::kOpaqueLayeredAlpha);
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(hudRc, workArea, {RECT{100, 950, 320, 1020}}, POINT{900, 200}, true, 1.0f),
              ShortcutHintOverlay::kGhostLayeredAlpha);
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(hudRc, workArea, {}, POINT{200, 940}, true, 1.0f),
              ShortcutHintOverlay::kGhostLayeredAlpha);
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(hudRc, {RECT{100, 950, 320, 1020}}, POINT{900, 200}, true, 1.0f),
              ShortcutHintOverlay::kGhostLayeredAlpha);
}

TEST(ShortcutHintAvoidanceH1Test, TieredHysteresisBlocksBounceBackNearHardAndYieldsOnHardIntrusion) {
    using namespace tools3000::capture;

    auto& hint = ShortcutHintOverlay::instance();
    struct CleanupGuard {
        ~CleanupGuard() {
            ShortcutHintOverlay::instance().setOwnerActiveChecker(nullptr);
            ShortcutHintOverlay::instance().hide();
        }
    } guard;

    hint.hide();
    hint.setOwnerActiveChecker([](ShortcutHintContext) { return true; });
    POINT anchor{200, 200};
    HMONITOR mon = MonitorFromPoint(anchor, MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{sizeof(mi)};
    ASSERT_TRUE(GetMonitorInfoW(mon, &mi));

    // 1. 初始左下角有一个 Hard 弹窗迫使 HUD 逃往其他角
    const float uiScale = tools3000::core::WinUtils::getUiScaleForMonitor(mon);
    const LONG workH = mi.rcWork.bottom - mi.rcWork.top;
    const LONG obsH = (std::min<LONG>)(static_cast<LONG>(std::lround(320.0f * uiScale)),
                                       (std::max<LONG>)(120L, workH / 2 - 60L));
    const LONG obsW = static_cast<LONG>(std::lround(440.0f * uiScale));
    const RECT initialHard{
        mi.rcWork.left,
        mi.rcWork.bottom - obsH,
        mi.rcWork.left + obsW,
        mi.rcWork.bottom
    };
    hint.show(ShortcutHintContext::CaptureSelected, anchor,
              std::vector<ShortcutAvoidObstacle>{{initialHard, ShortcutAvoidPriority::Hard}});
    ASSERT_TRUE(hint.isVisible());
    const RECT displacedBounds = hint.getBounds();
    RECT interInit{};
    EXPECT_FALSE(IntersectRect(&interInit, &displacedBounds, &initialHard));

    // 2. Hard 障碍物刚退至默认左下角边缘 16px*scale 处（迟滞带 28px*scale 内）且当前停靠位仅与 Soft 选区重叠：
    //    因为默认位仍受 Hard 近场侵入，迟滞守卫必须阻止 HUD 弹回危险左下角
    const int cardW = displacedBounds.right - displacedBounds.left;
    const int cardH = displacedBounds.bottom - displacedBounds.top;
    const int monMargin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * uiScale);
    const int gapOutsidePad = (std::max)(12, static_cast<int>(std::lround(16.0f * uiScale)));
    const RECT nearDefaultHard{
        mi.rcWork.left + monMargin + cardW + gapOutsidePad,
        mi.rcWork.bottom - monMargin - cardH,
        mi.rcWork.left + monMargin + cardW + gapOutsidePad + 80,
        mi.rcWork.bottom - monMargin
    };
    const std::vector<ShortcutAvoidObstacle> nearHardAndSoftAtStay = {
        {nearDefaultHard, ShortcutAvoidPriority::Hard},
        {displacedBounds, ShortcutAvoidPriority::Soft},
    };
    hint.updateAvoidance(nearHardAndSoftAtStay);
    const RECT stayedBounds = hint.getBounds();
    EXPECT_EQ(stayedBounds.left, displacedBounds.left);
    EXPECT_EQ(stayedBounds.top, displacedBounds.top);

    // 3. 一旦当前停靠位遭遇 Hard 障碍物直接入侵，必须立即解除迟滞并逃离至零硬冲突位
    const std::vector<ShortcutAvoidObstacle> intrudeCurrentStayWithHard = {
        {nearDefaultHard, ShortcutAvoidPriority::Hard},
        {displacedBounds, ShortcutAvoidPriority::Hard},
    };
    hint.updateAvoidance(intrudeCurrentStayWithHard);
    const RECT escapedBounds = hint.getBounds();
    RECT interEscaped{};
    EXPECT_FALSE(IntersectRect(&interEscaped, &escapedBounds, &displacedBounds));
}
