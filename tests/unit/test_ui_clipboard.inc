// ─────────────────────────────────────────────────────────────────────────────
// test_ui_clipboard.inc — Issue #472 剪贴板贴图后自动关闭策略 (hideOnPin)、
//                         配置持久化往返与防失焦误关宽限守卫单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ClipboardHideOnPinPolicyTest, ExhaustiveTruthTableForShouldHideClipboardAfterPin) {
    using tools3000::ui::ClipboardPopupPolicy;

    // 穷举 hideOnPin x windowPinned x autoOcr x autoTranslate 全部 16 种真值组合
    int verifiedCases = 0;
    for (const bool hideOnPin : {false, true}) {
        for (const bool windowPinned : {false, true}) {
            for (const bool autoOcr : {false, true}) {
                for (const bool autoTranslate : {false, true}) {
                    const bool actual = ClipboardPopupPolicy::shouldHideClipboardAfterPin(
                        hideOnPin, windowPinned, autoOcr, autoTranslate);
                    bool expected = false;
                    if (windowPinned) {
                        expected = false;
                    } else if (autoOcr || autoTranslate) {
                        expected = true;
                    } else {
                        expected = hideOnPin;
                    }
                    EXPECT_EQ(actual, expected)
                        << "hideOnPin=" << hideOnPin
                        << ", windowPinned=" << windowPinned
                        << ", autoOcr=" << autoOcr
                        << ", autoTranslate=" << autoTranslate;
                    ++verifiedCases;
                }
            }
        }
    }
    EXPECT_EQ(verifiedCases, 16);
}

TEST(ClipboardHideOnPinPolicyTest, KeepOpenAfterPinArmsBlurGraceWindowAgainstHideOnBlur) {
    using tools3000::ui::ClipboardPopupPolicy;

    // 当 hideOnPin=false 且为纯贴图（非 OCR/翻译）时，剪贴板应保持打开
    ASSERT_FALSE(ClipboardPopupPolicy::shouldHideClipboardAfterPin(
        /*hideOnPin=*/false, /*windowPinned=*/false, /*autoOcr=*/false, /*autoTranslate=*/false));

    // 保持打开贴图时武装 lastPasteKeepOpenTick：在 1200ms 宽限期内即使 hideOnBlur=true 也严禁误关
    constexpr uint64_t kShowTick = 1000;
    constexpr uint64_t kPinKeepOpenTick = 5000;
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
        /*visible=*/true, /*pendingReveal=*/false, /*pinned=*/false,
        /*inSizeMove=*/false, /*inNativeDrag=*/false,
        /*nowTick=*/kPinKeepOpenTick, kShowTick, /*lastNativeDragEndTick=*/0,
        /*dragSessionHold=*/false, /*hideOnBlurEnabled=*/true, kPinKeepOpenTick));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
        true, false, false, false, false,
        kPinKeepOpenTick + 500, kShowTick, 0,
        false, /*hideOnBlurEnabled=*/true, kPinKeepOpenTick));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
        true, false, false, false, false,
        kPinKeepOpenTick + ClipboardPopupPolicy::PASTE_KEEP_OPEN_GRACE_MS - 1, kShowTick, 0,
        false, /*hideOnBlurEnabled=*/true, kPinKeepOpenTick));

    // 宽限期满（>= 1200ms）后恢复正常 hideOnBlur 判定
    EXPECT_TRUE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
        true, false, false, false, false,
        kPinKeepOpenTick + ClipboardPopupPolicy::PASTE_KEEP_OPEN_GRACE_MS, kShowTick, 0,
        false, /*hideOnBlurEnabled=*/true, kPinKeepOpenTick));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAutoHideOnDeactivate(
        true, false, false, false, false,
        kPinKeepOpenTick + ClipboardPopupPolicy::PASTE_KEEP_OPEN_GRACE_MS + 100, kShowTick, 0,
        false, /*hideOnBlurEnabled=*/false, kPinKeepOpenTick));
}

TEST(ClipboardManagerHideOnPinTest, DefaultsTrueAndRoundTripsThroughConfigAndSettingsJson) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::clipboard::ClipboardSettings;

    // 1. 默认值必须为 true（100% 向后兼容）
    const ClipboardSettings defaultSettings{};
    EXPECT_TRUE(defaultSettings.hideOnPin);
    EXPECT_TRUE(ClipboardManager::settingsToJson(defaultSettings).value("hideOnPin", false));

    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    const auto tempDir = std::filesystem::temp_directory_path() /
                         (L"tools3000_clip_hide_on_pin_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);
    ASSERT_TRUE(cfg.initialize(tempDir));

    auto& mgr = ClipboardManager::instance();
    const auto originalSettings = mgr.getSettings();

    struct CleanupGuard {
        ClipboardSettings orig;
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~CleanupGuard() {
            (void)ClipboardManager::instance().updateSettings(orig);
            if (!prevPath.empty()) {
                (void)tools3000::core::ConfigManager::instance().initialize(prevPath.parent_path());
            } else {
                tools3000::core::ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } guard{originalSettings, prevCfgPath, tempDir};

    // 2. 缺省配置加载时 hideOnPin 默认 true
    EXPECT_TRUE(mgr.loadSettings().hideOnPin);

    // 3. 关闭 hideOnPin 持久化往返，且不串扰 hideOnPaste / hideOnBlur
    auto next = originalSettings;
    next.hideOnPaste = true;
    next.hideOnBlur = true;
    next.hideOnPin = false;
    ASSERT_TRUE(mgr.updateSettings(next));
    EXPECT_FALSE(mgr.getSettings().hideOnPin);
    EXPECT_FALSE(mgr.getSettingsJson().value("hideOnPin", true));
    EXPECT_FALSE(cfg.get<bool>("/clipboard/hideOnPin", true));
    const auto reloadedOff = mgr.loadSettings();
    EXPECT_FALSE(reloadedOff.hideOnPin);
    EXPECT_TRUE(reloadedOff.hideOnPaste);
    EXPECT_TRUE(reloadedOff.hideOnBlur);

    // 4. 切回 true 持久化往返
    next.hideOnPin = true;
    ASSERT_TRUE(mgr.updateSettings(next));
    EXPECT_TRUE(mgr.getSettings().hideOnPin);
    EXPECT_TRUE(mgr.getSettingsJson().value("hideOnPin", false));
    EXPECT_TRUE(cfg.get<bool>("/clipboard/hideOnPin", false));
    EXPECT_TRUE(mgr.loadSettings().hideOnPin);
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #521 + #518：剪贴板 4 种定位模式（跟随光标 / 屏幕居中 / 记住上次 / 固定坐标）
// 与固定弹出宽高策略回归单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ClipboardPlacementPolicyTest, FollowMouseAnchorsNearCursorAndClampsEdgesWithoutTaskbarOverlapIssue521) {
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> singleMon = {
        {R"(\\.\DISPLAY1)", {0, 0, 1920, 1040}, 96, true},
    };

    // 1. 单屏模式：跟随光标不再始终居中，而是随实时光标坐标在右下方展开
    ClipboardPopupPolicy::PlacementInput nearTopLeft{};
    nearTopLeft.mode = "follow_mouse";
    nearTopLeft.widthDip = 760;
    nearTopLeft.heightDip = 560;
    nearTopLeft.hasCursorPos = true;
    nearTopLeft.cursorX = 300;
    nearTopLeft.cursorY = 200;
    const auto p1 = ClipboardPopupPolicy::resolveTargetPlacement(nearTopLeft, singleMon, R"(\\.\DISPLAY1)");
    EXPECT_EQ(p1.rect.left, 312);
    EXPECT_EQ(p1.rect.top, 216);
    EXPECT_EQ(p1.rect.right - p1.rect.left, 760);
    EXPECT_EQ(p1.rect.bottom - p1.rect.top, 560);

    // 2. 光标移至另一区域：弹窗位置真实跟随移动，绝不钉死在同一中心位
    ClipboardPopupPolicy::PlacementInput nearMid = nearTopLeft;
    nearMid.cursorX = 900;
    nearMid.cursorY = 320;
    const auto p2 = ClipboardPopupPolicy::resolveTargetPlacement(nearMid, singleMon, R"(\\.\DISPLAY1)");
    EXPECT_EQ(p2.rect.left, 912);
    EXPECT_EQ(p2.rect.top, 336);
    EXPECT_NE(p1.rect.left, p2.rect.left);
    EXPECT_NE(p1.rect.top, p2.rect.top);

    // 3. 光标贴近右下角：智能向左上方翻转，严格落在工作区内绝不溢出屏幕或遮挡任务栏
    ClipboardPopupPolicy::PlacementInput bottomRight = nearTopLeft;
    bottomRight.cursorX = 1880;
    bottomRight.cursorY = 1010;
    const auto pBr = ClipboardPopupPolicy::resolveTargetPlacement(bottomRight, singleMon, R"(\\.\DISPLAY1)");
    EXPECT_GE(pBr.rect.left, 0);
    EXPECT_GE(pBr.rect.top, 0);
    EXPECT_LE(pBr.rect.right, 1920);
    EXPECT_LE(pBr.rect.bottom, 1040);
    EXPECT_LT(pBr.rect.right, bottomRight.cursorX);
    EXPECT_LT(pBr.rect.bottom, bottomRight.cursorY);

    // 4. 光标位于底部任务栏区（超出 workArea.bottom）：严格钳制回工作区底边以内
    ClipboardPopupPolicy::PlacementInput onTaskbar = nearTopLeft;
    onTaskbar.cursorX = 500;
    onTaskbar.cursorY = 1065;
    const auto pTb = ClipboardPopupPolicy::resolveTargetPlacement(onTaskbar, singleMon, R"(\\.\DISPLAY1)");
    EXPECT_GE(pTb.rect.left, 0);
    EXPECT_GE(pTb.rect.top, 0);
    EXPECT_LE(pTb.rect.right, 1920);
    EXPECT_LE(pTb.rect.bottom, 1040);

    // 5. 多屏混合 DPI（含左侧负坐标副屏）：即便前景窗活动屏为 DISPLAY1，仍按实时光标命中光标所在屏与对应 DPI
    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> multiMons = {
        {R"(\\.\DISPLAY3)", {-1920, 0, 0, 1040}, 96, false},
        {R"(\\.\DISPLAY1)", {0, 0, 3840, 2100}, 144, true},
        {R"(\\.\DISPLAY2)", {3840, 0, 5760, 1040}, 96, false},
    };
    ClipboardPopupPolicy::PlacementInput onRightMon = nearTopLeft;
    onRightMon.cursorX = 4100;
    onRightMon.cursorY = 260;
    const auto pRight = ClipboardPopupPolicy::resolveTargetPlacement(onRightMon, multiMons, R"(\\.\DISPLAY1)");
    EXPECT_EQ(pRight.targetMonitorDevice, R"(\\.\DISPLAY2)");
    EXPECT_EQ(pRight.targetDpi, 96u);
    EXPECT_EQ(pRight.rect.left, 4112);
    EXPECT_EQ(pRight.rect.top, 276);

    ClipboardPopupPolicy::PlacementInput onLeftNegMon = nearTopLeft;
    onLeftNegMon.cursorX = -1700;
    onLeftNegMon.cursorY = 200;
    const auto pNeg = ClipboardPopupPolicy::resolveTargetPlacement(onLeftNegMon, multiMons, R"(\\.\DISPLAY1)");
    EXPECT_EQ(pNeg.targetMonitorDevice, R"(\\.\DISPLAY3)");
    EXPECT_EQ(pNeg.rect.left, -1688);
    EXPECT_EQ(pNeg.rect.top, 216);
    EXPECT_GE(pNeg.rect.left, -1920);
    EXPECT_LE(pNeg.rect.right, 0);
}

TEST(ClipboardPlacementPolicyTest, CenterModeAlwaysCentersOnActiveMonitorIgnoringCursorAndPersistsIssue521) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> monitors = {
        {R"(\\.\DISPLAY1)", {0, 0, 1920, 1040}, 96, true},
        {R"(\\.\DISPLAY2)", {1920, 0, 3840, 1040}, 96, false},
    };

    ClipboardSettings s{};
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"windowPositionMode", "center"}, {"windowWidthDip", 760}, {"windowHeightDip", 560}}));
    EXPECT_EQ(s.windowPositionMode, "center");

    auto pin = ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f);
    pin.hasCursorPos = true;
    pin.cursorX = 120;
    pin.cursorY = 80;
    const auto placed = ClipboardPopupPolicy::resolveTargetPlacement(pin, monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placed.targetMonitorDevice, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placed.rect.left, (1920 - 760) / 2);
    EXPECT_EQ(placed.rect.top, static_cast<int>((1040 - 560) * 0.38));
    EXPECT_EQ(placed.rect.right - placed.rect.left, 760);
    EXPECT_EQ(placed.rect.bottom - placed.rect.top, 560);

    // 归一化白名单覆盖全部 4 种模式，非法值安全兜底 follow_mouse
    EXPECT_EQ(ClipboardManager::normalizeWindowPositionMode("follow_mouse"), "follow_mouse");
    EXPECT_EQ(ClipboardManager::normalizeWindowPositionMode("center"), "center");
    EXPECT_EQ(ClipboardManager::normalizeWindowPositionMode("remember_last"), "remember_last");
    EXPECT_EQ(ClipboardManager::normalizeWindowPositionMode("fixed"), "fixed");
    EXPECT_EQ(ClipboardManager::normalizeWindowPositionMode("unknown_mode"), "follow_mouse");

    // 配置持久化往返校验 center 模式不退化为 follow_mouse
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    const auto tempDir = std::filesystem::temp_directory_path() /
                         (L"tools3000_clip_center_mode_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);
    ASSERT_TRUE(cfg.initialize(tempDir));

    auto& mgr = ClipboardManager::instance();
    const auto orig = mgr.getSettings();
    struct CenterCleanupGuard {
        ClipboardSettings origSettings;
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~CenterCleanupGuard() {
            (void)ClipboardManager::instance().updateSettings(origSettings);
            if (!prevPath.empty()) {
                (void)tools3000::core::ConfigManager::instance().initialize(prevPath.parent_path());
            } else {
                tools3000::core::ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } guard{orig, prevCfgPath, tempDir};

    auto next = orig;
    next.windowPositionMode = "center";
    ASSERT_TRUE(mgr.updateSettings(next));
    EXPECT_EQ(mgr.getSettings().windowPositionMode, "center");
    EXPECT_EQ(mgr.loadSettings().windowPositionMode, "center");
}

TEST(ClipboardPlacementPolicyTest, RememberLastCentersBeforeFirstDragThenFollowsSavedAnchorAndRespectsSizeLockIssue521) {
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> monitors = {
        {R"(\\.\DISPLAY1)", {0, 0, 1920, 1040}, 96, true},
    };

    ClipboardSettings s{};
    s.windowPositionMode = "remember_last";
    s.windowWidthDip = 760;
    s.splitPaneWidthDip = 760;
    s.windowHeightDip = 560;
    s.hasLastAnchor = false;
    s.hasFixedAnchor = false;

    // 1. 首次尚未拖动前：安全居中（即使传入了边角光标坐标也不误跟随）
    auto firstPin = ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f);
    firstPin.hasCursorPos = true;
    firstPin.cursorX = 100;
    firstPin.cursorY = 100;
    const auto firstPlace = ClipboardPopupPolicy::resolveTargetPlacement(firstPin, monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(firstPlace.rect.left, (1920 - 760) / 2);
    EXPECT_EQ(firstPlace.rect.top, static_cast<int>((1040 - 560) * 0.38));

    // 2. 拖动后自动写入 last* 锚点，下次呼出精准回到上次位置
    const auto dragged = ClipboardPopupPolicy::applyBoundsChangedToSettings(
        s, 140, 96, 760, 560, true, 0.12, 0.20, R"(\\.\DISPLAY1)");
    EXPECT_TRUE(dragged.settingsChanged);
    EXPECT_TRUE(dragged.lastAnchorUpdated);
    EXPECT_TRUE(s.hasLastAnchor);

    const auto secondPlace = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(secondPlace.rect.left, 140);
    EXPECT_EQ(secondPlace.rect.top, 96);

    // 3. 开启 lockWindowBounds 后在 remember_last 模式拖动并尝试改大小：位置锚点照常更新，但宽高严格锁死不漂移
    s.lockWindowBounds = true;
    const auto draggedLockedSize = ClipboardPopupPolicy::applyBoundsChangedToSettings(
        s, 320, 160, 940, 700, true, 0.28, 0.33, R"(\\.\DISPLAY1)");
    EXPECT_TRUE(draggedLockedSize.settingsChanged);
    EXPECT_TRUE(draggedLockedSize.lastAnchorUpdated);
    EXPECT_FALSE(draggedLockedSize.sizeUpdated);
    EXPECT_EQ(s.lastX, 320);
    EXPECT_EQ(s.lastY, 160);
    EXPECT_EQ(s.windowWidthDip, 760);
    EXPECT_EQ(s.windowHeightDip, 560);
}

TEST(ClipboardPlacementPolicyTest, FixedModeSettingsEditAutoEnablesAnchorAndClearsStaleMonitorIssue521) {
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> monitors = {
        {R"(\\.\DISPLAY1)", {0, 0, 1920, 1040}, 96, true},
        {R"(\\.\DISPLAY2)", {1920, 0, 3840, 1040}, 96, false},
    };

    // 1. 初始 hasFixedAnchor == false，在设置页切到 fixed 并编辑 fixedX/fixedY 后必须立即生效，绝不退回屏幕居中
    ClipboardSettings s{};
    ASSERT_FALSE(s.hasFixedAnchor);
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"windowPositionMode", "fixed"}, {"fixedX", 180}, {"fixedY", 140}}));
    EXPECT_TRUE(s.hasFixedAnchor);
    EXPECT_EQ(s.fixedX, 180);
    EXPECT_EQ(s.fixedY, 140);

    const auto placed1 = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placed1.targetMonitorDevice, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placed1.rect.left, 180);
    EXPECT_EQ(placed1.rect.top, 140);

    // 2. 曾捕获在 DISPLAY2 的旧设备名，之后在设置页手动改 fixedX=220（位于 DISPLAY1）时应自动解除旧屏绑定并落位 DISPLAY1
    s.fixedMonitorDevice = R"(\\.\DISPLAY2)";
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(s, nlohmann::json{{"fixedX", 220}}));
    EXPECT_TRUE(s.fixedMonitorDevice.empty());
    EXPECT_TRUE(s.hasFixedAnchor);

    const auto placed2 = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY2)");
    EXPECT_EQ(placed2.targetMonitorDevice, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placed2.rect.left, 220);
    EXPECT_EQ(placed2.rect.top, 140);

    // 3. 手填贴边/任务栏区坐标（无 fixedMonitorDevice）：吸附最近显示器边界而非意外跳回居中
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"fixedX", 1900}, {"fixedY", 1060}}));
    const auto placedEdge = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placedEdge.targetMonitorDevice, R"(\\.\DISPLAY1)");
    EXPECT_EQ(placedEdge.rect.right, 1920);
    EXPECT_EQ(placedEdge.rect.bottom, 1040);
}

TEST(ClipboardFixedSizePolicyTest, SettingsWidthHeightApplyImmediatelyInSingleAndSplitPaneAndLockPreventsDriftIssue518) {
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> monitors = {
        {R"(\\.\DISPLAY1)", {0, 0, 2560, 1400}, 96, true},
    };

    // 1. 双栏模式下通过设置页修改宽高：立即同步 splitPaneWidthDip 与 windowWidthDip 并在弹窗生效
    ClipboardSettings s{};
    s.showPreviewPane = true;
    s.minimalMode = false;
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"windowWidthDip", 920}, {"windowHeightDip", 680}}));
    EXPECT_EQ(s.windowWidthDip, 920);
    EXPECT_EQ(s.splitPaneWidthDip, 920);
    EXPECT_EQ(s.windowHeightDip, 680);
    const auto splitPlaced = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(splitPlaced.rect.right - splitPlaced.rect.left, 920);
    EXPECT_EQ(splitPlaced.rect.bottom - splitPlaced.rect.top, 680);

    // 双栏模式下用户在设置页显式拉窄到 480px（低于 560 传统双栏软下限）：不得被吞成 560px
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(s, nlohmann::json{{"windowWidthDip", 480}}));
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(s), 480);

    // 2. 单栏模式下通过设置页修改宽高：立即同步 singlePaneWidthDip 并生效
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"showPreviewPane", false}}));
    EXPECT_EQ(s.windowWidthDip, ClipboardPopupPolicy::DEFAULT_SINGLE_PANE_WIDTH_DIP);
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        s, nlohmann::json{{"windowWidthDip", 520}, {"windowHeightDip", 440}}));
    EXPECT_EQ(s.windowWidthDip, 520);
    EXPECT_EQ(s.singlePaneWidthDip, 520);
    const auto singlePlaced = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(singlePlaced.rect.right - singlePlaced.rect.left, 520);
    EXPECT_EQ(singlePlaced.rect.bottom - singlePlaced.rect.top, 440);

    // 单栏模式下显式设宽至 1360px（高于 1200 单栏软上限）：同样立即生效不丢值
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(s, nlohmann::json{{"windowWidthDip", 1360}}));
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(s), 1360);

    // 3. 直接修改 ClipboardSettings::windowWidthDip（未显式改 splitPaneWidthDip）：buildScaledPlacementInput 仍准确读取
    ClipboardSettings directEdit{};
    directEdit.windowWidthDip = 880;
    directEdit.windowHeightDip = 610;
    const auto directPin = ClipboardPopupPolicy::buildScaledPlacementInput(directEdit, 1.0f);
    EXPECT_EQ(directPin.widthDip, 880);
    EXPECT_EQ(directPin.heightDip, 610);

    // 4. 开启 lockWindowBounds（固定弹窗尺寸）：
    //    - 切换单栏/双栏/极简模式后宽高严格保持锁定值 640x480 零漂移；
    //    - 在 follow_mouse / center / fixed 三种模式下，任何边界缩放事件均 0 改写尺寸！
    ClipboardSettings locked{};
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
        locked, nlohmann::json{{"windowWidthDip", 640}, {"windowHeightDip", 480}, {"lockWindowBounds", true}}));
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(locked), 640);

    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(locked, nlohmann::json{{"showPreviewPane", false}}));
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(locked), 640);
    ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(locked, nlohmann::json{{"minimalMode", true}}));
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(locked), 640);

    for (const char* mode : {"follow_mouse", "center", "fixed"}) {
        locked.windowPositionMode = mode;
        const auto res = ClipboardPopupPolicy::applyBoundsChangedToSettings(
            locked, 200, 200, 980, 720, true, 0.3, 0.3, R"(\\.\DISPLAY1)");
        EXPECT_FALSE(res.settingsChanged) << "mode=" << mode;
        EXPECT_FALSE(res.sizeUpdated) << "mode=" << mode;
        EXPECT_EQ(locked.windowWidthDip, 640) << "mode=" << mode;
        EXPECT_EQ(locked.windowHeightDip, 480) << "mode=" << mode;
    }

    // 5. #553 策略 1（零新开关）：center / follow_mouse / fixed 模式下未锁定时，日常拖拽缩放仅在当前可见会话临时调整视野，
    //    严禁自动回写覆写设置页预设宽高，也不写入任何位置锚点
    ClipboardSettings centerUnlocked{};
    centerUnlocked.windowPositionMode = "center";
    centerUnlocked.lockWindowBounds = false;
    const auto centerResize = ClipboardPopupPolicy::applyBoundsChangedToSettings(
        centerUnlocked, 300, 220, 840, 620, true, 0.25, 0.25, R"(\\.\DISPLAY1)");
    EXPECT_FALSE(centerResize.settingsChanged);
    EXPECT_FALSE(centerResize.sizeUpdated);
    EXPECT_FALSE(centerResize.lastAnchorUpdated);
    EXPECT_EQ(centerUnlocked.windowWidthDip, 760);
    EXPECT_EQ(centerUnlocked.splitPaneWidthDip, 760);
    EXPECT_EQ(centerUnlocked.windowHeightDip, 560);
    EXPECT_FALSE(centerUnlocked.hasLastAnchor);
    EXPECT_FALSE(centerUnlocked.hasFixedAnchor);
}

TEST(ClipboardFixedSizePolicyTest, Issue553SettingsWidthOverridesStaleSplitPaneAndStrategyOneProtectsPresetSize) {
    using tools3000::clipboard::ClipboardManager;
    using tools3000::clipboard::ClipboardSettings;
    using tools3000::ui::ClipboardPopupPolicy;

    const std::vector<ClipboardPopupPolicy::MonitorLayoutTarget> monitors = {
        {R"(\\.\DISPLAY1)", {0, 0, 1920, 1040}, 96, true},
    };

    // 1. 纯策略矩阵：shouldPersistInteractiveResize 仅在 remember_last && !lockWindowBounds 返回 true
    EXPECT_TRUE(ClipboardPopupPolicy::shouldPersistInteractiveResize("remember_last", false));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldPersistInteractiveResize("remember_last", true));
    for (const char* mode : {"fixed", "follow_mouse", "center"}) {
        EXPECT_FALSE(ClipboardPopupPolicy::shouldPersistInteractiveResize(mode, false)) << "mode=" << mode;
        EXPECT_FALSE(ClipboardPopupPolicy::shouldPersistInteractiveResize(mode, true)) << "mode=" << mode;
    }

    // 2. 用户案例精确复现：旧配置曾将 splitPaneWidthDip 改为 920，随后在设置页改固定坐标 + 650 x 590，
    //    无论通过 applyPlacementSettingsPatch、ClipboardManager::updateSettings 或未同步的旧结构体，
    //    resolveEffectiveWidthDip 与定位求解器均必须精确输出 650 x 590（绝不被旧 920 吞掉）
    ClipboardSettings stale{};
    stale.showPreviewPane = true;
    stale.minimalMode = false;
    stale.windowPositionMode = "fixed";
    stale.hasFixedAnchor = true;
    stale.fixedX = 200;
    stale.fixedY = 120;
    stale.splitPaneWidthDip = 920;
    stale.windowWidthDip = 650;
    stale.windowHeightDip = 590;
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(stale), 650);
    const auto stalePlaced = ClipboardPopupPolicy::resolveTargetPlacement(
        ClipboardPopupPolicy::buildScaledPlacementInput(stale, 1.0f), monitors, R"(\\.\DISPLAY1)");
    EXPECT_EQ(stalePlaced.rect.left, 200);
    EXPECT_EQ(stalePlaced.rect.top, 120);
    EXPECT_EQ(stalePlaced.rect.right - stalePlaced.rect.left, 650);
    EXPECT_EQ(stalePlaced.rect.bottom - stalePlaced.rect.top, 590);

    // 3. 通过 applyPlacementSettingsPatch 在 4 种定位模式下均精确应用 650 x 590
    for (const char* mode : {"fixed", "follow_mouse", "center", "remember_last"}) {
        ClipboardSettings s{};
        s.showPreviewPane = true;
        s.splitPaneWidthDip = 920;
        s.windowWidthDip = 920;
        s.windowHeightDip = 700;
        ASSERT_TRUE(ClipboardPopupPolicy::applyPlacementSettingsPatch(
            s, nlohmann::json{{"windowPositionMode", mode}, {"windowWidthDip", 650}, {"windowHeightDip", 590}, {"fixedX", 180}, {"fixedY", 110}}));
        EXPECT_EQ(s.windowWidthDip, 650) << "mode=" << mode;
        EXPECT_EQ(s.splitPaneWidthDip, 650) << "mode=" << mode;
        EXPECT_EQ(s.windowHeightDip, 590) << "mode=" << mode;
        EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(s), 650) << "mode=" << mode;

        auto pin = ClipboardPopupPolicy::buildScaledPlacementInput(s, 1.0f);
        pin.hasCursorPos = true;
        pin.cursorX = 400;
        pin.cursorY = 260;
        const auto placed = ClipboardPopupPolicy::resolveTargetPlacement(pin, monitors, R"(\\.\DISPLAY1)");
        EXPECT_EQ(placed.rect.right - placed.rect.left, 650) << "mode=" << mode;
        EXPECT_EQ(placed.rect.bottom - placed.rect.top, 590) << "mode=" << mode;
    }

    // 4. 策略 1 实证：fixed / follow_mouse / center 模式下用户日常拖拽缩放成 980x720，绝不覆写预设的 650x590
    for (const char* mode : {"fixed", "follow_mouse", "center"}) {
        ClipboardSettings s{};
        s.windowPositionMode = mode;
        s.lockWindowBounds = false;
        s.windowWidthDip = 650;
        s.splitPaneWidthDip = 650;
        s.windowHeightDip = 590;
        s.hasFixedAnchor = true;
        s.fixedX = 180;
        s.fixedY = 110;
        const auto outcome = ClipboardPopupPolicy::applyBoundsChangedToSettings(
            s, 360, 220, 980, 720, true, 0.3, 0.3, R"(\\.\DISPLAY1)");
        EXPECT_FALSE(outcome.settingsChanged) << "mode=" << mode;
        EXPECT_FALSE(outcome.sizeUpdated) << "mode=" << mode;
        EXPECT_EQ(s.windowWidthDip, 650) << "mode=" << mode;
        EXPECT_EQ(s.splitPaneWidthDip, 650) << "mode=" << mode;
        EXPECT_EQ(s.windowHeightDip, 590) << "mode=" << mode;
    }

    // 5. ClipboardManager::updateSettings 直接修改 windowWidthDip 时，自动同步当前有效栏位宽度
    auto& cfg = tools3000::core::ConfigManager::instance();
    const auto prevCfgPath = cfg.configFilePath();
    const auto tempDir = std::filesystem::temp_directory_path() /
                         (L"tools3000_clip_issue553_test_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);
    ASSERT_TRUE(cfg.initialize(tempDir));

    auto& mgr = ClipboardManager::instance();
    const auto orig = mgr.getSettings();
    struct Issue553CleanupGuard {
        ClipboardSettings origSettings;
        std::filesystem::path prevPath;
        std::filesystem::path tmpDir;
        ~Issue553CleanupGuard() {
            (void)ClipboardManager::instance().updateSettings(origSettings);
            if (!prevPath.empty()) {
                (void)tools3000::core::ConfigManager::instance().initialize(prevPath.parent_path());
            } else {
                tools3000::core::ConfigManager::instance().shutdown();
            }
            std::error_code rmEc;
            std::filesystem::remove_all(tmpDir, rmEc);
        }
    } guard{orig, prevCfgPath, tempDir};

    auto step1 = orig;
    step1.showPreviewPane = true;
    step1.minimalMode = false;
    step1.windowPositionMode = "fixed";
    step1.windowWidthDip = 920;
    step1.splitPaneWidthDip = 920;
    step1.windowHeightDip = 700;
    ASSERT_TRUE(mgr.updateSettings(step1));

    // 调用方仅改 windowWidthDip=650 & windowHeightDip=590（未显式改 splitPaneWidthDip）
    auto step2 = mgr.getSettings();
    step2.windowWidthDip = 650;
    step2.windowHeightDip = 590;
    ASSERT_TRUE(mgr.updateSettings(step2));
    const auto afterUpdate = mgr.getSettings();
    EXPECT_EQ(afterUpdate.windowWidthDip, 650);
    EXPECT_EQ(afterUpdate.splitPaneWidthDip, 650);
    EXPECT_EQ(afterUpdate.windowHeightDip, 590);
    EXPECT_EQ(ClipboardPopupPolicy::resolveEffectiveWidthDip(afterUpdate), 650);
    const auto reloaded = mgr.loadSettings();
    EXPECT_EQ(reloaded.windowWidthDip, 650);
    EXPECT_EQ(reloaded.splitPaneWidthDip, 650);
    EXPECT_EQ(reloaded.windowHeightDip, 590);
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #560：剪贴板纯键盘钩子礼貌退让门闩防回退单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(ClipboardOverlayKeyboardNavLatchTest, ArmedOnShowInterceptsNavAndYieldsAllKeysAfterOutsideClick) {
    using tools3000::ui::ClipboardPopupPolicy;

    // 1. 呼出即武装：正常拦截 ↓ / ↑ / PageDown / Enter / Esc / Ctrl+F / Alt+1
    bool armed = true;
    std::unordered_set<DWORD> consumedVks;

    auto press = [&](DWORD vk, bool ctrl = false, bool alt = false, bool shift = false,
                     bool win = false, bool pinned = false, bool undoActive = false) {
        const auto d = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
            vk, ctrl, alt, shift, win, pinned, undoActive, armed);
        armed = d.nextArmed;
        if (d.consume) {
            consumedVks.insert(vk);
        }
        return d;
    };

    const auto downRes = press(VK_DOWN);
    EXPECT_TRUE(downRes.consume);
    EXPECT_TRUE(armed);
    ASSERT_TRUE(downRes.command.valid());
    EXPECT_STREQ(downRes.command.navKey, "ArrowDown");

    const auto enterRes = press(VK_RETURN);
    EXPECT_TRUE(enterRes.consume);
    EXPECT_TRUE(armed);
    ASSERT_TRUE(enterRes.command.valid());
    EXPECT_STREQ(enterRes.command.navKey, "Enter");

    EXPECT_TRUE(ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(VK_RETURN, consumedVks));
    EXPECT_FALSE(ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(VK_RETURN, consumedVks));

    // 2. 窗外鼠标点击（未在拖放/缩放中）立即礼貌退让 -> 后续 Enter / ↑ / ↓ / PageUp / PageDown / Esc 全部放行
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            /*visible=*/true, /*isMouseButtonDown=*/true, /*pointInside=*/false,
            /*inNativeDrag=*/false, /*inSizeMove=*/false),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Disarm);
    armed = false;

    // 退让后仍对退让前已按下的旧导航键 (VK_DOWN) 成对清理 KEYUP，绝不残留卡键；未消费键的 KEYUP 返回 false
    EXPECT_TRUE(ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(VK_DOWN, consumedVks));
    EXPECT_FALSE(ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(VK_DOWN, consumedVks));
    EXPECT_FALSE(ClipboardPopupPolicy::consumeTrackedOverlayNavKeyUp(VK_UP, consumedVks));

    for (const DWORD vk : {DWORD{VK_RETURN}, DWORD{VK_UP}, DWORD{VK_DOWN},
                           DWORD{VK_PRIOR}, DWORD{VK_NEXT}, DWORD{VK_ESCAPE}, DWORD{VK_F2}}) {
        const auto res = press(vk, false, false, false, false, /*pinned=*/true);
        EXPECT_FALSE(res.consume) << "disarmed latch must pass through vk=" << vk;
        EXPECT_FALSE(armed);
    }
    EXPECT_FALSE(press('F', /*ctrl=*/true).consume);
    EXPECT_FALSE(press('P', /*ctrl=*/true).consume);
    EXPECT_FALSE(press('1', /*ctrl=*/false, /*alt=*/true).consume);

    // 3. 窗内重新点击立即恢复武装 -> 导航键再次生效
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            /*visible=*/true, /*isMouseButtonDown=*/true, /*pointInside=*/true,
            /*inNativeDrag=*/false, /*inSizeMove=*/false),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Arm);
    armed = true;

    const auto resumedDown = press(VK_DOWN, false, false, false, false, /*pinned=*/true);
    EXPECT_TRUE(resumedDown.consume);
    EXPECT_TRUE(armed);
    EXPECT_STREQ(resumedDown.command.navKey, "ArrowDown");

    // 4. 不可见、非按下、原生拖放或缩放期间的鼠标事件保持原态不误切换
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            false, true, false, false, false),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep);
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            true, false, false, false, false),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep);
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            true, true, false, /*inNativeDrag=*/true, false),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep);
    EXPECT_EQ(
        ClipboardPopupPolicy::resolveOverlayKeyboardNavTransitionOnMouseDown(
            true, true, false, false, /*inSizeMove=*/true),
        ClipboardPopupPolicy::OverlayKeyboardNavArmTransition::Keep);
}

TEST(ClipboardOverlayKeyboardNavLatchTest, ExternalTypingDisarmsWhilePureModifiersAndCtrlVPreserveArm) {
    using tools3000::ui::ClipboardPopupPolicy;

    // 1. 纯修饰键与锁定键绝不误退让（防止按 Alt+1 / Ctrl+F / Shift+Enter 前缀时提前退让）
    for (const DWORD modVk : {DWORD{VK_SHIFT}, DWORD{VK_LSHIFT}, DWORD{VK_RSHIFT},
                              DWORD{VK_CONTROL}, DWORD{VK_LCONTROL}, DWORD{VK_RCONTROL},
                              DWORD{VK_MENU}, DWORD{VK_LMENU}, DWORD{VK_RMENU},
                              DWORD{VK_LWIN}, DWORD{VK_RWIN},
                              DWORD{VK_CAPITAL}, DWORD{VK_NUMLOCK}, DWORD{VK_SCROLL}}) {
        EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown(
            modVk, false, false, false))
            << "modifier/lock key must not disarm vk=" << modVk;
        const auto d = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
            modVk, false, false, false, false, /*pinned=*/false, /*undoActive=*/false, /*armed=*/true);
        EXPECT_FALSE(d.consume);
        EXPECT_TRUE(d.nextArmed) << "armed must remain true after modifier vk=" << modVk;
    }

    // 2. 合成/快捷键 Ctrl+V（不关窗连续粘贴）与 Alt/Win 组合绝不误退让
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown('V', true, false, false));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown('A', false, true, false));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown('D', false, false, true));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown(VK_VOLUME_UP, false, false, false));
    const auto ctrlVRes = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
        'V', /*ctrl=*/true, false, false, false, /*pinned=*/true, false, /*armed=*/true);
    EXPECT_FALSE(ctrlVRes.consume);
    EXPECT_TRUE(ctrlVRes.nextArmed);

    // 3. 外部窗口打字输入（字母/数字/空格/退格/Tab/OEM标点/左右方向键/小键盘/IME）立即礼貌退让并放行
    for (const DWORD typingVk : {DWORD{'A'}, DWORD{'Z'}, DWORD{'0'}, DWORD{'9'},
                                 DWORD{VK_SPACE}, DWORD{VK_BACK}, DWORD{VK_TAB},
                                 DWORD{VK_LEFT}, DWORD{VK_RIGHT},
                                 DWORD{VK_OEM_1}, DWORD{VK_OEM_COMMA}, DWORD{VK_OEM_PERIOD},
                                 DWORD{VK_OEM_MINUS}, DWORD{VK_OEM_PLUS}, DWORD{VK_OEM_2},
                                 DWORD{VK_OEM_4}, DWORD{VK_OEM_6}, DWORD{VK_OEM_7},
                                 DWORD{VK_NUMPAD5}, DWORD{VK_ADD}, DWORD{VK_PROCESSKEY}, DWORD{VK_PACKET}}) {
        EXPECT_TRUE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnKeyDown(
            typingVk, false, false, false))
            << "typing/editing key should disarm vk=" << typingVk;

        // 模拟用户在外部窗口开始打字 -> 立刻退让 -> 紧接着按 Enter 必须放行给外部窗口
        const auto firstKey = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
            typingVk, false, false, /*shift=*/true, false, /*pinned=*/true, false, /*armed=*/true);
        EXPECT_FALSE(firstKey.consume);
        EXPECT_FALSE(firstKey.nextArmed);

        const auto followEnter = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
            VK_RETURN, false, false, false, false, /*pinned=*/true, false, firstKey.nextArmed);
        EXPECT_FALSE(followEnter.consume);
        EXPECT_FALSE(followEnter.nextArmed);
    }

    // 4. 置顶模式下 Delete/Home/End 放行给外部编辑并自动退让；未置顶模式下仍作为剪贴板命令消费且保持武装
    const auto pinnedDel = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
        VK_DELETE, false, false, false, false, /*pinned=*/true, false, /*armed=*/true);
    EXPECT_FALSE(pinnedDel.consume);
    EXPECT_FALSE(pinnedDel.nextArmed);

    const auto unpinnedDel = ClipboardPopupPolicy::evaluateOverlayNavKeyDown(
        VK_DELETE, false, false, false, false, /*pinned=*/false, false, /*armed=*/true);
    EXPECT_TRUE(unpinnedDel.consume);
    EXPECT_TRUE(unpinnedDel.nextArmed);
    EXPECT_STREQ(unpinnedDel.command.navKey, "Delete");
}

TEST(ClipboardOverlayKeyboardNavLatchTest, ForegroundSwitchAndUiActionRearmBoundaries) {
    using tools3000::ui::ClipboardPopupPolicy;

    const HWND hwndChrome = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x1001));
    const HWND hwndWeChat = reinterpret_cast<HWND>(static_cast<uintptr_t>(0x2002));

    // 切换到不同的外部软件窗口 -> 立即退让
    EXPECT_TRUE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnForegroundChange(hwndWeChat, hwndChrome));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnForegroundChange(hwndChrome, nullptr));
    // 切回同一原目标窗口（如不关窗粘贴归焦）或无效空句柄 -> 不误退让
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnForegroundChange(hwndChrome, hwndChrome));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldDisarmOverlayKeyboardNavOnForegroundChange(nullptr, hwndChrome));

    // 用户显式面板交互动作允许重新武装
    EXPECT_TRUE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("requestFocus"));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("pasteItem"));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("togglePin"));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("deleteItem"));
    EXPECT_TRUE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("pinItem"));

    // 后台被动刷新与窗口生命周期回告严禁误武装（防止外部 Ctrl+C 刷新列表偷偷截胡 Enter）
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("setActivePreviewTarget"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("getItem"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("query"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("windowReady"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("windowDeactivated"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("hoverPreviewShow"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("hoverPreviewHide"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("hideWindow"));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldRearmOverlayKeyboardNavOnUiAction("boundsChanged"));
}

#include "ui/ClipboardHoverPreviewWindow.h"

TEST(ClipboardHoverPreviewDragRaceTest, SuppressesStalePostDragAndOutsideCursorPreviewIssue567) {
    using tools3000::ui::ClipboardHoverPreviewPolicy;
    using tools3000::ui::ClipboardPopupPolicy;

    constexpr uint64_t kDragEndTick = 50000;
    constexpr uint64_t kAfterGuardTick = kDragEndTick + ClipboardPopupPolicy::HOVER_PREVIEW_POST_DRAG_GUARD_MS;

    // 1. 正常悬停在剪贴板窗内且代际匹配、无拖拽冷却 -> 允许弹出预览
    EXPECT_TRUE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        /*visible=*/true, /*inSizeMove=*/false, /*inNativeDrag=*/false, /*policyAllowed=*/true,
        /*requestHoverGen=*/5, /*currentHoverGen=*/5, /*cursorUnoccludedOnPopup=*/true,
        /*nowTick=*/kAfterGuardTick, /*lastNativeDragEndTick=*/kDragEndTick));

    // 2. 拖拽前排队晚到的旧 hoverPreviewShow (requestHoverGen < currentHoverGen) -> 必须拦截
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, false, true,
        /*requestHoverGen=*/4, /*currentHoverGen=*/5, true,
        kAfterGuardTick, kDragEndTick));

    // 3. 拖图到外部反馈窗口松手后：物理光标不在剪贴板窗内或被外部窗口遮挡 -> 必须拦截
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, false, true,
        5, 5, /*cursorUnoccludedOnPopup=*/false,
        kAfterGuardTick + 1000, kDragEndTick));

    // 4. 原生拖拽进行中 / 拖放刚结束的极短冷却窗口内 -> 必须拦截（阻断 DoDragDrop 吞掉 WM_MOUSELEAVE 后重派幽灵预览）
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, /*inNativeDrag=*/true, true,
        5, 5, true, kAfterGuardTick, kDragEndTick));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, false, true,
        5, 5, true, kDragEndTick + 50, kDragEndTick));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, false, true,
        5, 5, true, kAfterGuardTick - 1, kDragEndTick));

    // 5. 窗口不可见 / 正在移动缩放 / 策略关闭 -> 必须拦截
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        false, false, false, true, 5, 5, true, kAfterGuardTick, 0));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, true, false, true, 5, 5, true, kAfterGuardTick, 0));
    EXPECT_FALSE(ClipboardPopupPolicy::shouldAcceptHoverPreviewShow(
        true, false, false, false, 5, 5, true, kAfterGuardTick, 0));

    // 6. ClipboardHoverPreviewWindow 自身看门狗自愈裁决：仅当宿主可见、未被拖拽抑制、且光标仍在剪贴板主窗内无遮挡时保持存活
    EXPECT_TRUE(ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(true, false, true));
    EXPECT_FALSE(ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(false, false, true));
    EXPECT_FALSE(ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(true, true, true));
    EXPECT_FALSE(ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive(true, false, false));
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #561-B：零手势冲突三入口剪贴板拖出贴图（多屏负坐标落点居中钳制、
//               窗内/Esc/反键取消、单张本地图片路径安全校验与关窗策略）
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ClipboardPinDragSession.h"

TEST(ClipboardPinDragSessionPolicyTest, CenteredClampingHandlesPrimaryEdgesNegativeSecondaryAndOversized) {
    using tools3000::ui::ClipboardPinDragPolicy;

    // 1. 主屏中央：以松手点为几何中心精确定位
    const RECT primaryWork{0, 0, 1920, 1040};
    const POINT mid = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{800, 500}, 400, 300, primaryWork);
    EXPECT_EQ(mid.x, 600);
    EXPECT_EQ(mid.y, 350);

    // 2. 主屏左上角与右下角贴边钳制（严防越界或压住任务栏）
    const POINT topLeft = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{40, 30}, 400, 300, primaryWork);
    EXPECT_EQ(topLeft.x, 0);
    EXPECT_EQ(topLeft.y, 0);

    const POINT bottomRight = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{1890, 1020}, 400, 300, primaryWork);
    EXPECT_EQ(bottomRight.x, 1520);
    EXPECT_EQ(bottomRight.y, 740);

    // 3. 左侧+上方负坐标副屏（混合 DPI / 负坐标全覆盖）
    const RECT negWork{-1920, -240, 0, 840};
    const POINT negMid = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{-1000, 200}, 400, 300, negWork);
    EXPECT_EQ(negMid.x, -1200);
    EXPECT_EQ(negMid.y, 50);

    const POINT negTopLeft = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{-1900, -220}, 400, 300, negWork);
    EXPECT_EQ(negTopLeft.x, -1920);
    EXPECT_EQ(negTopLeft.y, -240);

    const POINT negBottomRight = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{-20, 820}, 400, 300, negWork);
    EXPECT_EQ(negBottomRight.x, -400);
    EXPECT_EQ(negBottomRight.y, 540);

    // 4. 超大贴图宽/高超过工作区：安全锚定工作区左上角，绝不出现 clamp 上下界反转
    const POINT oversized = ClipboardPinDragPolicy::computeCenteredClampedOrigin(POINT{-900, 100}, 2600, 1400, negWork);
    EXPECT_EQ(oversized.x, -1920);
    EXPECT_EQ(oversized.y, -240);
}

TEST(ClipboardPinDragSessionPolicyTest, TrackingStepArbitratesDropInsideOutsideEscapeAndOppositeButton) {
    using tools3000::ui::ClipboardPinDragPolicy;
    using tools3000::ui::PinDragStatus;

    const RECT popup{200, 150, 960, 710};

    // 1. 按住起拖键移动中（无论窗内还是窗外）：持续追踪
    EXPECT_FALSE(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, /*activeButtonDown=*/true, false, true, POINT{500, 400}, popup).has_value());
    EXPECT_FALSE(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, /*activeButtonDown=*/true, false, true, POINT{1200, 400}, popup).has_value());

    // 2. 窗外松手：精确提交 Committed（含半开右/底边界视为窗外）
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, false, false, true, POINT{1200, 400}, popup), PinDragStatus::Committed);
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, false, false, true, POINT{960, 400}, popup), PinDragStatus::Committed);
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, false, false, true, POINT{500, 710}, popup), PinDragStatus::Committed);

    // 3. 窗内松手：安全取消 CancelledInsidePopup（含左/顶闭边界视为窗内）
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, false, false, true, POINT{500, 400}, popup), PinDragStatus::CancelledInsidePopup);
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, false, false, true, POINT{200, 150}, popup), PinDragStatus::CancelledInsidePopup);

    // 4. Esc 具有最高取消优先级（即便同时松手于窗外也必须取消）
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        /*escDown=*/true, false, false, true, POINT{1200, 400}, popup), PinDragStatus::CancelledByEscape);

    // 5. 反键按下取消与源窗消失取消
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, true, /*oppositeEdge=*/true, true, POINT{1200, 400}, popup), PinDragStatus::CancelledByOppositeButton);
    EXPECT_EQ(ClipboardPinDragPolicy::evaluateTrackingStep(
        false, true, false, /*popupStillValid=*/false, POINT{1200, 400}, popup), PinDragStatus::CancelledByWindowLost);
}

TEST(ClipboardPinDragSessionPolicyTest, CapsulePositionFlipsNearScreenEdgesAndSingleImageFileFilter) {
    using tools3000::ui::ClipboardPinDragPolicy;
    using tools3000::ui::PinDragTriggerKind;

    // 1. 胶囊在右下边缘智能翻折到光标左上方且不越界
    const RECT work{0, 0, 1920, 1040};
    const POINT capBr = ClipboardPinDragPolicy::computeCapsulePosition(POINT{1880, 1010}, 200, 36, work, 1.0f);
    EXPECT_LE(capBr.x + 200, 1920);
    EXPECT_LE(capBr.y + 36, 1040);
    EXPECT_LT(capBr.x, 1880);
    EXPECT_LT(capBr.y, 1010);

    // 2. 触发源编码映射与按键路由
    EXPECT_EQ(ClipboardPinDragPolicy::parseTriggerKind(1), PinDragTriggerKind::InlinePinButton);
    EXPECT_EQ(ClipboardPinDragPolicy::parseTriggerKind(2), PinDragTriggerKind::CardMiddleButton);
    EXPECT_EQ(ClipboardPinDragPolicy::parseTriggerKind(3), PinDragTriggerKind::CardAltLeft);
    EXPECT_EQ(ClipboardPinDragPolicy::parseTriggerKind(9), PinDragTriggerKind::Unknown);
    EXPECT_FALSE(ClipboardPinDragPolicy::usesMiddleButton(PinDragTriggerKind::InlinePinButton));
    EXPECT_TRUE(ClipboardPinDragPolicy::usesMiddleButton(PinDragTriggerKind::CardMiddleButton));
    EXPECT_FALSE(ClipboardPinDragPolicy::usesMiddleButton(PinDragTriggerKind::CardAltLeft));

    // 3. 单张本地图片文件路径白名单与 UNC/多文件防护
    std::string cleaned;
    EXPECT_TRUE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("  \"C:\\Pics\\demo.PNG\"\r\n", &cleaned));
    EXPECT_EQ(cleaned, "C:\\Pics\\demo.PNG");
    EXPECT_TRUE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("D:\\assets\\cover.webp"));
    EXPECT_TRUE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("\\\\?\\C:\\long\\a.jpg"));
    EXPECT_FALSE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("C:\\a.png\nC:\\b.png"));
    EXPECT_FALSE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("C:\\docs\\spec.pdf"));
    EXPECT_FALSE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("\\\\192.168.1.2\\share\\a.png"));
    EXPECT_FALSE(ClipboardPinDragPolicy::isSupportedLocalImageFileString("\\\\?\\UNC\\server\\share\\a.png"));

    // 4. 拖出贴图关窗策略融合 keepOpenAfterDrag + hideOnPin + windowPinned
    EXPECT_TRUE(ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(/*hideOnPin=*/true, /*keepOpenAfterDrag=*/false, /*pinned=*/false));
    EXPECT_FALSE(ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(true, /*keepOpenAfterDrag=*/true, false));
    EXPECT_FALSE(ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(/*hideOnPin=*/false, false, false));
    EXPECT_FALSE(ClipboardPinDragPolicy::shouldHideClipboardAfterPinDrag(true, false, /*pinned=*/true));
}
