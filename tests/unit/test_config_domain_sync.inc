// ─────────────────────────────────────────────────────────────────────────────
// test_config_domain_sync.inc — ConfigDomainSyncBridge 自动脏域合并同步回归单测
//
// 覆盖范围:
//   1. 全 23 个设置配置前缀（含 screenshot / quickLook / hotCorner 等别名及无前导斜杠）
//      精准映射到标准同步领域 + 内部高频路径（/onboarding/*、/stats/*、/windowPlacement/*、
//      /app/onboardingCompleted、/history/*）与未知键严格忽略；
//   2. 80ms 合并防抖去重：连续写入多个 /capture/*、/screenshot/*、/recording/* 键仅触发
//      一次 scheduleFlush，flushPending() 一次性输出字典序排序去重后的 ["capture", "recording"]；
//   3. 后台零唤醒：isConsumerActive() == false 时严格零调度、零派发；即使调度后消费者断开，
//      flushPending() 也严格拦截不派发；
//   4. 通配符 "*" 收敛派发：普通脏域与 "*" 混入同一合并窗口收敛为单条 ["*"]；
//   5. 端到端闭环：真实 ConfigManager::instance().set("/capture/pinDoubleClickAction", ...)
//      与 set("/recording/fps", ...) 自动驱动 ConfigDomainSyncBridge 脏域合并通知。
// ─────────────────────────────────────────────────────────────────────────────

#include "core/config/ConfigDomainSyncBridge.h"

TEST(ConfigDomainSyncTest, MapsAll23DomainsAliasesAndIgnoresInternalPaths) {
    using tools3000::core::ConfigDomainSyncBridge;

    // 1. 通配符直通
    EXPECT_EQ(ConfigDomainSyncBridge::mapConfigKeyToSyncDomain("*"), "*");

    // 2. 全 25 个配置领域 + 历史/大小写/子模块别名 + 有无前导斜杠
    const std::pair<const char*, const char*> kExpectedMappings[] = {
        {"/capture/afterSelectionAction", "capture"},
        {"capture/pinDoubleClickAction", "capture"},
        {"/screenshot/format", "capture"},
        {"screenshot/quality", "capture"},
        {"/recording/fps", "recording"},
        {"recording/encoder", "recording"},
        {"/ocr/engine", "ocr"},
        {"/translate/provider", "translate"},
        {"/search/maxResults", "search"},
        {"/dialog/enabled", "dialog"},
        {"/clipboard/maxItems", "clipboard"},
        {"/keycast/enabled", "keycast"},
        {"/spotlight/dimOpacity", "spotlight"},
        {"/screenAnnotator/strokeWidth", "screenAnnotator"},
        {"/picasa/contextMenuOpenImage", "picasa"},
        {"/picasa_viewer/smoothZoom", "picasa"},
        {"picasa_viewer/enabled", "picasa"},
        {"/quickLook/contextMenuPreview", "quicklook"},
        {"/quicklook/autoHide", "quicklook"},
        {"quickLook/enabled", "quicklook"},
        {"/hotkeys/screenshot", "hotkeys"},
        {"/general/language", "general"},
        {"/fileLocksmith/contextMenu", "file_locksmith"},
        {"/keyboardRemapper/rules", "keyboard_remapper"},
        {"/capsLayer/enabled", "keyboard_remapper"},
        {"capsLayer/mappings", "keyboard_remapper"},
        {"/mouseRemapper/rules", "mouse_remapper"},
        {"/windowManager/enabled", "window_manager"},
        {"/textExpander/snippets", "text_expander"},
        {"/gesture/enabled", "gesture"},
        {"/hotCorner/topLeft", "hotcorner"},
        {"/hotcorner/bottomRight", "hotcorner"},
        {"hotCorner/delayMs", "hotcorner"},
        {"/remote/port", "remote"},
        {"/remote_boost/quality", "remote"},
        {"remote_boost/enabled", "remote"},
        {"/plugins/enabledList", "plugins"},
        {"/backup/enabled", "backup"},
        {"backup/autoBackupOnExit", "backup"},
        {"/workflows/items", "workflows"},
        {"workflows/enabled", "workflows"},
        {"/superPanel/hiddenBuiltinIds", "workflows"},
        {"superPanel/hiddenBuiltinIds", "workflows"},
    };
    for (const auto& [key, expectedDomain] : kExpectedMappings) {
        EXPECT_EQ(ConfigDomainSyncBridge::mapConfigKeyToSyncDomain(key), expectedDomain)
            << "key=" << key;
    }

    // 3. 内部遥测/向导/窗口位置/历史路径与未识别键严格忽略返回空
    const char* kIgnoredKeys[] = {
        "",
        "/",
        "/onboarding/microGuides/capture_first_run",
        "onboarding/step",
        "/stats/dailyCount",
        "stats/totalCaptures",
        "/windowPlacement/settings",
        "/app/onboardingCompleted",
        "/history/recentItems",
        "/unknownSection/foo",
        "/captureExtra/foo",
    };
    for (const char* ignoredKey : kIgnoredKeys) {
        EXPECT_TRUE(ConfigDomainSyncBridge::mapConfigKeyToSyncDomain(ignoredKey).empty())
            << "ignoredKey=" << ignoredKey;
    }
}

TEST(ConfigDomainSyncTest, CoalescesDedupesSortsAndRespectsConsumerActivityAndWildcard) {
    using tools3000::core::ConfigDomainSyncBridge;

    auto& bridge = ConfigDomainSyncBridge::instance();
    struct BridgeGuard {
        ConfigDomainSyncBridge& ref;
        ~BridgeGuard() { ref.stop(); }
    } guard{bridge};

    std::atomic<bool> consumerActive{true};
    int scheduleCount = 0;
    std::vector<std::vector<std::string>> emittedBatches;

    bridge.start(
        [&]() { ++scheduleCount; },
        [&]() { return consumerActive.load(std::memory_order_acquire); },
        [&](const std::vector<std::string>& domains) { emittedBatches.push_back(domains); });

    // 1. 同一合并窗口连续写入多个 capture / screenshot / recording 及噪声键 -> 仅触发 1 次 scheduleFlush
    bridge.onConfigKeyChanged("/recording/fps");
    bridge.onConfigKeyChanged("/capture/afterSelectionAction");
    bridge.onConfigKeyChanged("/screenshot/format");
    bridge.onConfigKeyChanged("/onboarding/microGuides/capture_first_run");
    bridge.onConfigKeyChanged("/stats/useCount");
    bridge.onConfigKeyChanged("/capture/pinDoubleClickAction");
    bridge.onConfigKeyChanged("recording/audioEnabled");

    EXPECT_EQ(scheduleCount, 1);
    EXPECT_TRUE(emittedBatches.empty());

    // flushPending() 一次性输出字典序排序去重后的 ["capture", "recording"]
    bridge.flushPending();
    ASSERT_EQ(emittedBatches.size(), 1u);
    const std::vector<std::string> expectedFirst = {"capture", "recording"};
    EXPECT_EQ(emittedBatches[0], expectedFirst);

    // 无新脏域时再次 flush 不产生多余派发
    bridge.flushPending();
    EXPECT_EQ(emittedBatches.size(), 1u);

    // 2. 消费者不活跃（GPUI 未连接）时严格零调度、零派发
    consumerActive.store(false, std::memory_order_release);
    bridge.onConfigKeyChanged("/capture/format");
    bridge.onConfigKeyChanged("/general/theme");
    bridge.onConfigKeyChanged("*");
    EXPECT_EQ(scheduleCount, 1);
    bridge.flushPending();
    EXPECT_EQ(emittedBatches.size(), 1u);

    // 2b. 调度时活跃，但在 80ms 到期前消费者断开 -> flushPending() 同样严守零派发
    consumerActive.store(true, std::memory_order_release);
    bridge.onConfigKeyChanged("/ocr/engine");
    EXPECT_EQ(scheduleCount, 2);
    consumerActive.store(false, std::memory_order_release);
    bridge.flushPending();
    EXPECT_EQ(emittedBatches.size(), 1u);

    // 3. 通配符 "*" 与普通域混入同一窗口时收敛为单条 ["*"]
    consumerActive.store(true, std::memory_order_release);
    bridge.onConfigKeyChanged("/capture/quality");
    bridge.onConfigKeyChanged("*");
    bridge.onConfigKeyChanged("/recording/bitrate");
    EXPECT_EQ(scheduleCount, 3);

    bridge.flushPending();
    ASSERT_EQ(emittedBatches.size(), 2u);
    const std::vector<std::string> expectedWildcard = {"*"};
    EXPECT_EQ(emittedBatches[1], expectedWildcard);
}

TEST(ConfigDomainSyncTest, RealConfigManagerWritesTriggerCoalescedDirtyDomainNotifications) {
    using tools3000::core::ConfigDomainSyncBridge;
    using tools3000::core::ConfigManager;

    std::error_code ec;
    const auto tempDir = std::filesystem::temp_directory_path(ec) /
        (L"Tools3000_ConfigDomainSyncTest_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    ASSERT_TRUE(std::filesystem::create_directories(tempDir, ec));

    auto& cfg = ConfigManager::instance();
    auto& bridge = ConfigDomainSyncBridge::instance();
    struct EndToEndGuard {
        ConfigDomainSyncBridge& bridgeRef;
        ConfigManager& cfgRef;
        std::filesystem::path dir;
        ~EndToEndGuard() {
            bridgeRef.stop();
            cfgRef.shutdown();
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{bridge, cfg, tempDir};

    ASSERT_TRUE(cfg.initialize(tempDir, "config.json"));

    std::atomic<int> scheduleCount{0};
    std::vector<std::vector<std::string>> emittedBatches;
    bridge.start(
        [&]() { scheduleCount.fetch_add(1, std::memory_order_relaxed); },
        []() { return true; },
        [&](const std::vector<std::string>& domains) { emittedBatches.push_back(domains); });

    ASSERT_TRUE(cfg.set<std::string>("/capture/pinDoubleClickAction", "close"));
    ASSERT_TRUE(cfg.set<int>("/recording/fps", 60));
    ASSERT_TRUE(cfg.set<int>("/stats/ignoredCounter", 42));

    EXPECT_EQ(scheduleCount.load(std::memory_order_relaxed), 1);
    bridge.flushPending();

    ASSERT_EQ(emittedBatches.size(), 1u);
    const std::vector<std::string> expectedDomains = {"capture", "recording"};
    EXPECT_EQ(emittedBatches[0], expectedDomains);

    // 停止桥接后再次写入配置绝不再触发回调或调度
    bridge.stop();
    ASSERT_TRUE(cfg.set<int>("/recording/fps", 30));
    EXPECT_EQ(scheduleCount.load(std::memory_order_relaxed), 1);
    bridge.flushPending();
    EXPECT_EQ(emittedBatches.size(), 1u);
}
