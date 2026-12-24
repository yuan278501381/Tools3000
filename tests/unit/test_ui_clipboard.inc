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
