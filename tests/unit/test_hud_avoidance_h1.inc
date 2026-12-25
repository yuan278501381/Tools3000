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

// ─────────────────────────────────────────────────────────────────────────────
// Issue #509: 悬浮胶囊防多动逃逸与可点击稳定策略回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(HudAvoidanceEngineCursorStabilityTest, InteractiveConfigAndCursorApproachFreezePreventCatAndMouse) {
    using namespace tools3000::capture;

    const D2D1_RECT_F anchor = D2D1::RectF(200.0f, 200.0f, 700.0f, 600.0f);
    const D2D1_SIZE_F surface = D2D1::SizeF(1920.0f, 1080.0f);
    const float hudW = 140.0f;
    const float hudH = 36.0f;

    // 1. 交互式浮层显式配置 avoidCursor = false 时：即使初次放置 (previousEdge = -1) 也不躲避光标
    {
        HudPlacementConfig interactiveCfg;
        interactiveCfg.edgeGap = 16.0f;
        interactiveCfg.avoidCursor = false;

        const D2D1_RECT_F cursorOverTopLeft = D2D1::RectF(210.0f, 140.0f, 266.0f, 196.0f);
        const std::vector<HudObstacle> obs = {
            {cursorOverTopLeft, HudObstacleType::Cursor, 3.0f}
        };
        const auto res = HudAvoidanceEngine::solvePlacement(
            anchor, hudW, hudH, surface, obs, interactiveCfg, 1.0f, -1);
        EXPECT_EQ(res.edge, HudAnchorEdge::TopLeft);
    }

    // 2. isFreeCursorSafetyObstacle 精准区分小型自由光标圈与 216x186 像素取色放大镜 (Loupe)
    {
        const HudObstacle smallCursor{D2D1::RectF(172.0f, 172.0f, 228.0f, 228.0f), HudObstacleType::Cursor, 3.0f};
        const HudObstacle loupeHud{D2D1::RectF(222.0f, 222.0f, 438.0f, 408.0f), HudObstacleType::Cursor, 4.0f};
        const HudObstacle toolbar{D2D1::RectF(200.0f, 150.0f, 250.0f, 200.0f), HudObstacleType::PrimaryToolbar, 2.5f};

        EXPECT_TRUE(HudAvoidanceEngine::isFreeCursorSafetyObstacle(smallCursor, 28.0f, 1.0f));
        EXPECT_FALSE(HudAvoidanceEngine::isFreeCursorSafetyObstacle(loupeHud, 28.0f, 1.0f));
        EXPECT_FALSE(HudAvoidanceEngine::isFreeCursorSafetyObstacle(toolbar, 28.0f, 1.0f));
    }

    // 3. 已停稳尺寸胶囊 (previousEdge = InsideTopLeft 或 TopLeft) 在用户移动光标上前准备点击时：
    //    原地锁定不逃跑，彻底消灭“猫捉老鼠”！
    {
        HudPlacementConfig cfg;
        cfg.edgeGap = 16.0f;
        cfg.cursorSafeRadius = 28.0f;
        cfg.avoidCursor = true;
        cfg.freezeOnCursorApproach = true;

        // 模拟选区锁定后尺寸胶囊已停稳在 TopLeft (y = 200 - 36 - 16 = 148..184, x = 200..340)
        const D2D1_RECT_F approachingCursor = D2D1::RectF(230.0f, 138.0f, 286.0f, 194.0f);
        const std::vector<HudObstacle> cursorOnly = {
            {approachingCursor, HudObstacleType::Cursor, 3.0f}
        };
        EXPECT_TRUE(HudAvoidanceEngine::shouldFreezeAnchorOnCursorApproach(
            anchor, hudW, hudH, surface, cursorOnly, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft)));

        const auto lockedRes = HudAvoidanceEngine::solvePlacement(
            anchor, hudW, hudH, surface, cursorOnly, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft));
        EXPECT_EQ(lockedRes.edge, HudAnchorEdge::TopLeft);

        // 4. 一旦真实实体障碍物（工具栏/放大镜/标注）撞到已停稳锚点，必须立刻解除冻结正常让路！
        const D2D1_RECT_F toolbarOverlap = D2D1::RectF(190.0f, 140.0f, 420.0f, 190.0f);
        const std::vector<HudObstacle> cursorAndToolbar = {
            {approachingCursor, HudObstacleType::Cursor, 3.0f},
            {toolbarOverlap, HudObstacleType::PrimaryToolbar, 2.5f},
        };
        EXPECT_FALSE(HudAvoidanceEngine::shouldFreezeAnchorOnCursorApproach(
            anchor, hudW, hudH, surface, cursorAndToolbar, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft)));

        const auto dodgedRes = HudAvoidanceEngine::solvePlacement(
            anchor, hudW, hudH, surface, cursorAndToolbar, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft));
        EXPECT_NE(dodgedRes.edge, HudAnchorEdge::TopLeft);
        EXPECT_FLOAT_EQ(HudAvoidanceEngine::intersectionArea(dodgedRes.rect, toolbarOverlap), 0.0f);

        // 5. 216x186 像素取色放大镜撞击已停稳锚点时同样解除冻结正常让路
        const D2D1_RECT_F loupeOverlap = D2D1::RectF(190.0f, 100.0f, 406.0f, 286.0f);
        const std::vector<HudObstacle> loupeObs = {
            {loupeOverlap, HudObstacleType::Cursor, 4.0f}
        };
        EXPECT_FALSE(HudAvoidanceEngine::shouldFreezeAnchorOnCursorApproach(
            anchor, hudW, hudH, surface, loupeObs, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft)));
        const auto dodgedLoupe = HudAvoidanceEngine::solvePlacement(
            anchor, hudW, hudH, surface, loupeObs, cfg, 1.0f, static_cast<int>(HudAnchorEdge::TopLeft));
        EXPECT_NE(dodgedLoupe.edge, HudAnchorEdge::TopLeft);
    }
}

TEST(ShortcutHintAvoidanceH1Test, FreeMovingCursorDoesNotTeleportCapsuleAndUsesProximityFade) {
    using namespace tools3000::capture;

    const RECT workArea{0, 0, 1920, 1040};
    const int hudW = 420;
    const int hudH = 44;
    const float scale = 1.5f;
    const POINT cursor{180, 990};
    const LONG pad = static_cast<LONG>(std::lround(72.0f * scale));

    // 1. 构造渲染端夹带的自由鼠标合成安全框 + 真实 Hard 工具栏 + 216x186 放大镜 + Soft 选区
    const ShortcutAvoidObstacle syntheticCursor{
        RECT{cursor.x - pad, cursor.y - pad, cursor.x + pad, cursor.y + pad},
        ShortcutAvoidPriority::Hard
    };
    const ShortcutAvoidObstacle realToolbar{
        RECT{680, 960, 1280, 1030},
        ShortcutAvoidPriority::Hard
    };
    const ShortcutAvoidObstacle realLoupe{
        RECT{cursor.x + 360, cursor.y - 360, cursor.x + 360 + 324, cursor.y - 360 + 279},
        ShortcutAvoidPriority::Hard
    };
    const ShortcutAvoidObstacle softSelection{
        RECT{0, 0, 1920, 1040},
        ShortcutAvoidPriority::Soft
    };

    EXPECT_TRUE(ShortcutHintOverlay::isSyntheticCursorAvoidObstacle(syntheticCursor, cursor, true, scale));
    EXPECT_FALSE(ShortcutHintOverlay::isSyntheticCursorAvoidObstacle(realToolbar, cursor, true, scale));
    EXPECT_FALSE(ShortcutHintOverlay::isSyntheticCursorAvoidObstacle(realLoupe, cursor, true, scale));
    EXPECT_FALSE(ShortcutHintOverlay::isSyntheticCursorAvoidObstacle(softSelection, cursor, true, scale));

    const auto filtered = ShortcutHintOverlay::filterPositionAvoidObstacles(
        {syntheticCursor, realToolbar, realLoupe, softSelection}, cursor, true, scale);
    ASSERT_EQ(filtered.size(), 3u);

    // 2. 过滤自由光标框后，默认左下角稳固不动（不再满屏乱跳），且光标近场仅柔和淡隐至 kGhostLayeredAlpha (30) 而非硬灭 0
    const POINT stablePos = ShortcutHintOverlay::computeOptimalPosition(hudW, hudH, workArea, scale, filtered);
    const int margin = static_cast<int>(ShortcutHintStyle::BaseScreenMargin * scale);
    EXPECT_EQ(stablePos.x, workArea.left + margin);
    EXPECT_EQ(stablePos.y, workArea.bottom - hudH - margin);

    const RECT stableBounds{stablePos.x, stablePos.y, stablePos.x + hudW, stablePos.y + hudH};
    EXPECT_EQ(ShortcutHintOverlay::computeTargetAlpha(stableBounds, workArea, filtered, cursor, true, scale),
              ShortcutHintOverlay::kGhostLayeredAlpha);
}

TEST(RecordingIndicatorStabilityTest, ResizeHoverFreezeAndCompletedAutoDismissGuard) {
    using namespace tools3000::capture;

    // 1. 拖拽中一律禁止改变宽度或居中平移
    EXPECT_FALSE(shouldAllowRecordingBarResize(true, false, false, 380, 420));
    EXPECT_FALSE(shouldRecenterRecordingBarOnResize(true, false, false));

    // 2. 鼠标悬停或按压按钮时：严禁收缩、严禁水平居中平移（确保暂停/停止按钮在光标下绝不移位）
    EXPECT_FALSE(shouldAllowRecordingBarResize(false, true, false, 380, 320));
    EXPECT_FALSE(shouldAllowRecordingBarResize(false, false, true, 380, 320));
    EXPECT_FALSE(shouldRecenterRecordingBarOnResize(false, true, false));
    EXPECT_FALSE(shouldRecenterRecordingBarOnResize(false, false, true));

    //    悬停时若文本极长必须扩容防最右侧停止按钮被裁，允许原地向右扩容但禁止水平平移
    EXPECT_TRUE(shouldAllowRecordingBarResize(false, true, false, 380, 412));

    // 3. 非悬停时小幅收缩 (< 24 DIP) 被迟滞抑制防抽搐；显著收缩 (>= 24 DIP) 与扩容正常执行并允许居中
    EXPECT_FALSE(shouldAllowRecordingBarResize(false, false, false, 380, 368));
    EXPECT_TRUE(shouldAllowRecordingBarResize(false, false, false, 380, 350));
    EXPECT_TRUE(shouldAllowRecordingBarResize(false, false, false, 380, 404));
    EXPECT_TRUE(shouldRecenterRecordingBarOnResize(false, false, false));

    // 4. 完成态快捷浮岛：悬停或按压期间绝不超时自动消失
    EXPECT_FALSE(shouldAutoDismissCompletedIndicator(7500u, 8000u, false, false));
    EXPECT_TRUE(shouldAutoDismissCompletedIndicator(8500u, 8000u, false, false));
    EXPECT_FALSE(shouldAutoDismissCompletedIndicator(15000u, 8000u, true, false));
    EXPECT_FALSE(shouldAutoDismissCompletedIndicator(15000u, 8000u, false, true));
}
